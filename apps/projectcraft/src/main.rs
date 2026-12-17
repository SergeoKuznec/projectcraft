//! ProjectCraft desktop app. `projectcraft [file.projectcraft | plan.xml | plan.csv] [--sample]`;
//! a `.xml` (Microsoft Project XML) or `.csv` is imported as a new, untitled project.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use projectcraft_engine::Session;
use projectcraft_ui_egui::App;

mod dialogs;
mod quit;
mod settings;

struct Shell {
    app: App,
    dialogs: dialogs::Dialogs,
    /// The only clock the app reads for autosave and the recovery copy ([`App::tick`]).
    started: std::time::Instant,
    /// Held while the window is open: see [`claim_recovery_dir`].
    _recovery_lock: Option<std::fs::File>,
}

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut eframe::egui::Ui, frame: &mut eframe::Frame) {
        match self.dialogs.answer() {
            Some((request, dialogs::Answer::Picked(path))) => self.app.file_picked(request, path),
            Some((request, dialogs::Answer::Unavailable)) => self.app.file_unavailable(request),
            None => {}
        }
        self.app.tick(self.started.elapsed());
        // Wake now and then so autosave and the recovery copy run while the window is idle.
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(5));
        self.app.ui(ui);
        if !self.dialogs.busy()
            && let Some(request) = self.app.take_file_request()
        {
            self.dialogs.show(request, &self.app, frame, ui.ctx());
        }
        if let Some(recent) = self.app.take_recent_changed() {
            settings::save_recent(recent);
        }
        if let Some(on) = self.app.take_autosave_changed() {
            settings::save_autosave(on);
        }
        if let Some(lang) = self.app.take_language_changed() {
            settings::save_language(lang);
        }
    }

    /// Runs before `ui`, and also while the window is minimized or hidden, when `ui` does not:
    /// the unsaved-changes check first, then the platform quit.
    fn logic(&mut self, ctx: &eframe::egui::Context, _frame: &mut eframe::Frame) {
        self.app.logic(ctx);
        quit::finish_frame(ctx);
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.iter().find(|a| !a.starts_with("--")).map(std::path::PathBuf::from);
    let sample = args.iter().any(|a| a == "--sample");
    // Microsoft Project XML and CSV are imported as a new, untitled project; the window opens on its report.
    let (import, path) = match path {
        Some(p) if projectcraft_ui_egui::is_import(&p) && !sample => (Some(p), None),
        other => (None, other),
    };
    let session = match &path {
        _ if sample => in_euros(projectcraft_engine::sample()),
        Some(p) if p.exists() => match Session::open(p) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("{}: {e}", p.display());
                std::process::exit(1);
            }
        },
        _ => in_euros(Session::new(projectcraft_engine::model::Project::new("New project", today()))),
    };
    let lang = settings::load_language();
    projectcraft_ui_egui::i18n::set_current(lang);
    let mut app = App::new(session, if sample { None } else { path.clone() });
    app.set_today(Some(today()));
    app.recent = settings::load_recent();
    // `--sample` keeps nothing: no autosave, no recovery copy.
    let mut recovery_lock = None;
    if !sample {
        let (dir, lock) = claim_recovery_dir(settings::recovery_dir());
        recovery_lock = lock;
        app.keep_recovery(dir, settings::load_autosave());
    }
    if let Some(p) = path.filter(|p| !sample && p.exists()) {
        projectcraft_ui_egui::push_recent(&mut app.recent, &p);
        settings::save_recent(&app.recent);
    }
    if let Some(p) = import {
        app.import_path(&p);
        let binary_import = p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("mpp") || e.eq_ignore_ascii_case("mpt"));
        if !binary_import && app.shown_import_report().is_none() {
            eprintln!("{}: {}", p.display(), app.status());
            std::process::exit(1);
        }
    }
    eframe::run_native(
        "ProjectCraft",
        // A plan is wide: the window opens filling the screen, and at a comfortable size when
        // restored from there.
        eframe::NativeOptions {
            viewport: eframe::egui::ViewportBuilder::default().with_inner_size([1400.0, 900.0]).with_maximized(true),
            ..Default::default()
        },
        Box::new(|cc| {
            // macOS: an app menu whose Quit (Cmd+Q) asks about unsaved changes first; nothing
            // elsewhere. Without it Cmd+Q still quits, only without asking, so the app runs on.
            if let Err(e) = craft_quit::install_app_menu(&cc.egui_ctx, "ProjectCraft") {
                eprintln!("app menu: {e}");
            }
            Ok(Box::new(Shell { app, dialogs: dialogs::Dialogs::default(), started: std::time::Instant::now(), _recovery_lock: recovery_lock }))
        }),
    )
}

/// A recovery folder of this copy's own for untitled projects: several copies run at once (one
/// per file opened from the file manager), and each must leave the others' recovery copy alone.
/// The first free folder is taken, so after a crash the next start finds what was left there. The
/// lock goes with the process, however it ends.
fn claim_recovery_dir(base: Option<std::path::PathBuf>) -> (Option<std::path::PathBuf>, Option<std::fs::File>) {
    let Some(base) = base else { return (None, None) };
    for slot in 0..16 {
        let dir = if slot == 0 { base.clone() } else { base.join(slot.to_string()) };
        if projectcraft_engine::create_private_dir_all(&dir).is_err() {
            break;
        }
        let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("instance.lock"));
        if let Ok(lock) = lock
            && lock.try_lock().is_ok()
        {
            return (Some(dir), Some(lock));
        }
    }
    // Locking isn't possible here: one shared folder, as with a single copy.
    (Some(base), None)
}

/// A new project's amounts are in euros; Project › Options picks another currency. Set before
/// the window opens, so it is not an edit to undo or save.
fn in_euros(mut session: Session) -> Session {
    if let Ok(euro) = projectcraft_engine::model::Currency::new("EUR", None, None) {
        session.project.currency = euro;
    }
    session
}

fn today() -> projectcraft_engine::time::Date {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400);
    projectcraft_engine::time::Date::EPOCH.add_days(days as i64).unwrap_or(projectcraft_engine::time::Date::EPOCH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_copies_running_get_their_own_recovery_folder() {
        let base = std::env::temp_dir().join(format!("projectcraft-slots-{}", std::process::id()));
        let (first, first_lock) = claim_recovery_dir(Some(base.clone()));
        let (second, _second_lock) = claim_recovery_dir(Some(base.clone()));
        assert_eq!(first.as_deref(), Some(base.as_path()));
        assert_eq!(second, Some(base.join("1")));
        drop(first_lock);
        assert_eq!(claim_recovery_dir(Some(base.clone())).0.as_deref(), Some(base.as_path()));
        let _ = std::fs::remove_dir_all(&base);
    }
}
