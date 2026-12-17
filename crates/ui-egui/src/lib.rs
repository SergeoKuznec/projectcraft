//! ProjectCraft front end: the Gantt Chart view, a task sheet with its bars on the right.
//!
//! The UI is thin: it reads [`Session`] and changes it only through [`Session::run`].
//! Colours come from [`theme::Tokens`] and text goes through [`tl!`] ([`i18n`]).
//!
//! The sheet works like a spreadsheet: click, Shift-click and Ctrl-click select rows; the arrows
//! move the focused cell (Shift extends the selection); typing or F2 edits the focused cell and
//! Enter commits and moves down, Escape cancels; Insert inserts a task above, Delete deletes the
//! selected rows, Alt+Shift+→/← indent or outdent them.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use egui::{Key, Modifiers, RichText, Sense, Stroke, Vec2};
use projectcraft_engine::model::{
    Column, Columns, MAX_WORKING_TIMES, Outline, ResourceId, ResourceType, SheetText, TaskId, TaskType, WorkingTime, check_working_times, clock,
    parse_clock,
};
use projectcraft_engine::{Session, WEEKDAYS, time::Date};
use serde_json::{Value, json};

/// An English UI string in the current interface language ([`i18n::t`]).
#[macro_export]
macro_rules! tl {
    ($s:expr) => {
        $crate::i18n::t($s)
    };
}

pub mod i18n;
pub mod theme;
pub mod timescale;

use theme::Tokens;
mod assign;
mod chart;
use chart::Bar;
mod browser;
mod files;
mod import_report;
mod options;
mod plan;
pub use files::{EXTENSION, FileRequest, IMPORT_EXTENSIONS, MAX_RECENT, is_import, parse_recent, push_recent, recent_text};
mod recovery;
mod resource_sheet;
mod resource_usage;
mod selection;
pub use recovery::{AUTOSAVE_EVERY, RECOVERY_EVERY, UNTITLED_RECOVERY, recovery_path};
use selection::Selection;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    Name,
    Duration,
    /// The task's work, from its assignments; typed, it is shared among them (`task.setWork`).
    Work,
    Start,
    Finish,
    Preds,
    Resources,
    /// Read-only: the task's cost, its assignments' plus its fixed cost (and its subtasks').
    Cost,
    FixedCost,
    Deadline,
    /// Fixed Units, Fixed Duration or Fixed Work.
    Type,
    /// Yes or No.
    EffortDriven,
    /// 0 to 1000: how much levelling may move the task.
    Priority,
    /// Working time its start is put off by; Level All sets it.
    LevelingDelay,
}

/// The columns, left to right: each field, its heading and its width.
const COLUMNS: [(Field, &str, f32); 14] = [
    (Field::Name, "Task Name", NAME_W),
    (Field::Duration, "Duration", 60.0),
    (Field::Work, "Work", 60.0),
    (Field::Start, "Start", 80.0),
    (Field::Finish, "Finish", 80.0),
    (Field::Preds, "Predecessors", 100.0),
    (Field::Resources, "Resource Names", 170.0),
    (Field::Cost, "Cost", 84.0),
    (Field::FixedCost, "Fixed Cost", 84.0),
    (Field::Deadline, "Deadline", 80.0),
    (Field::Type, "Type", 100.0),
    (Field::EffortDriven, "Effort Driven", 90.0),
    (Field::Priority, "Priority", 60.0),
    (Field::LevelingDelay, "Leveling Delay", 100.0),
];

impl Field {
    /// The cell field a hideable column shows.
    fn of(c: Column) -> Field {
        match c {
            Column::Duration => Field::Duration,
            Column::Work => Field::Work,
            Column::Start => Field::Start,
            Column::Finish => Field::Finish,
            Column::Predecessors => Field::Preds,
            Column::ResourceNames => Field::Resources,
            Column::Cost => Field::Cost,
            Column::FixedCost => Field::FixedCost,
            Column::Deadline => Field::Deadline,
            Column::Type => Field::Type,
            Column::EffortDriven => Field::EffortDriven,
            Column::Priority => Field::Priority,
            Column::LevelingDelay => Field::LevelingDelay,
        }
    }

    /// The hideable column it shows; `None` for Task Name.
    fn hideable(self) -> Option<Column> {
        Column::ALL.into_iter().find(|c| Field::of(*c) == self)
    }

    /// Its heading and width.
    fn column(self) -> (&'static str, f32) {
        COLUMNS.iter().find(|c| c.0 == self).map_or(("", 80.0), |c| (c.1, c.2))
    }
}

/// The columns the sheet shows, left to right: Task Name, then the project's columns. The cursor
/// moves across these.
fn shown_fields(columns: &Columns) -> Vec<Field> {
    std::iter::once(Field::Name).chain(columns.shown().iter().map(|c| Field::of(*c))).collect()
}

/// A cell of a row (0-based) as the sheet shows it, from the project's own sheet text
/// ([`SheetText`], which a CSV export writes too) in the interface language, and whether it can be
/// typed in.
fn shown_cell(sheet: &SheetText, row: usize, field: Field) -> (String, bool) {
    match field.hideable() {
        None => (sheet.name(row).to_owned(), true),
        Some(c) => {
            let text = sheet.cell(row, c);
            let text = if matches!(c, Column::Type | Column::EffortDriven) { tl!(text.as_str()).to_owned() } else { text };
            (text, sheet.editable(row, c))
        }
    }
}

/// Typed Effort Driven text: yes or no (or the start of either, or true, false, 1, 0), any case.
fn typed_yes_no(text: &str) -> Option<bool> {
    let t = text.trim().to_lowercase();
    match t.as_str() {
        "" => None,
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ if "yes".starts_with(&t) => Some(true),
        _ if "no".starts_with(&t) => Some(false),
        _ => None,
    }
}

/// The command a typed Start or Finish issues: Start No Earlier Than or Finish No Earlier Than
/// that date. The cell keeps showing the scheduler's date, as in Microsoft Project. A typed
/// Deadline sets the deadline; an empty one clears it.
/// A typed date as the commands read it: `16.12.2026` (day first) becomes `2026-12-16`; anything
/// else is passed on as typed, for the command to read or refuse.
fn iso_date(text: &str) -> String {
    let text = text.trim();
    let digits = |s: &str, len: std::ops::RangeInclusive<usize>| len.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    let mut parts = text.split('.');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(d), Some(m), Some(y), None) if digits(d, 1..=2) && digits(m, 1..=2) && digits(y, 4..=4) => format!("{y}-{m:0>2}-{d:0>2}"),
        _ => text.to_owned(),
    }
}

fn typed_date(field: Field, id: TaskId, text: &str) -> Option<(&'static str, Value)> {
    let ty = match field {
        Field::Start => "SNET",
        Field::Finish => "FNET",
        Field::Deadline if text.trim().is_empty() => return Some(("task.setDeadline", json!({"id": id.0}))),
        Field::Deadline => return Some(("task.setDeadline", json!({"id": id.0, "date": iso_date(text)}))),
        _ => return None,
    };
    Some(("task.setConstraint", json!({"id": id.0, "type": ty, "date": iso_date(text)})))
}

/// The command Alt+Shift+→ (indent) or Alt+Shift+← (outdent) issues for the selected rows.
fn outline_key(ids: &[TaskId], indent: bool, outdent: bool) -> Option<(&'static str, Value)> {
    let cmd = match (indent, outdent) {
        _ if ids.is_empty() => return None,
        (true, false) => "task.indent",
        (false, true) => "task.outdent",
        _ => return None,
    };
    Some((cmd, json!({"ids": ids.iter().map(|t| t.0).collect::<Vec<_>>()})))
}

/// The sheet keys pressed this frame, when no cell is being edited.
#[derive(Default)]
struct SheetKeys {
    /// Rows to move the cursor (negative is up), and whether Shift extends the selection.
    rows: isize,
    extend: bool,
    /// Columns to move the cursor.
    cols: isize,
    edit: bool,
    insert: bool,
    delete: bool,
    /// Text typed into the focused cell, which starts editing it.
    typed: String,
}

/// Which view fills the window, as Microsoft Project's View menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum View {
    /// The simplified task plan for everyday planning.
    #[default]
    Plan,
    /// The task sheet with its bars.
    GanttChart,
    ResourceSheet,
    /// Resources with their assignments and their work on the timescale.
    ResourceUsage,
}

/// The Change Working Time dialog's own state: the calendar picked, the weekday's working times
/// and the exception being typed. Everything else it shows is that calendar, and every change it
/// makes is a `calendar.*` command.
#[derive(Default)]
struct WorkingTimeForm {
    /// The work resource whose calendar is shown; `None` for the project calendar.
    resource: Option<ResourceId>,
    date: String,
    working: bool,
    /// The exception's own hours; blank for the default.
    from: String,
    to: String,
    /// The weekday whose working times are shown (0 is Monday), and its from/to rows as typed.
    day: usize,
    rows: Vec<(String, String)>,
    /// The weekday (and calendar) `rows` were read from; `None` reads them again.
    loaded: Option<(usize, Option<ResourceId>)>,
}

/// Weekday names for the working-times picker, Monday first.
const DAY_NAMES: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// From/to rows as typed, blank rows skipped, as working times for a command (`8:00-12:00`); or
/// why they can't be.
fn typed_times(rows: &[(String, String)]) -> Result<Vec<String>, &'static str> {
    let mut times = Vec::new();
    for (from, to) in rows.iter().filter(|(f, t)| !(f.trim().is_empty() && t.trim().is_empty())) {
        let (Ok(f), Ok(t)) = (parse_clock(from), parse_clock(to)) else {
            return Err(tl!("Enter times as H:MM, such as 8:00 or 17:30."));
        };
        times.push(WorkingTime::new(f, t).map_err(|_| tl!("Each working time must end after it starts."))?);
    }
    check_working_times(&times).map_err(|_| tl!("Working times must be in order and must not overlap."))?;
    Ok(times.iter().map(ToString::to_string).collect())
}

/// Working times as the dialog lists them: `9:00–13:00, 14:00–16:00`.
fn times_text(times: &[WorkingTime]) -> String {
    times.iter().map(|w| format!("{}–{}", clock(w.from), clock(w.to))).collect::<Vec<_>>().join(", ")
}

/// What to tell the owner about a project just opened: work resources whose calendar leaves them
/// no working weekday (a file can hold that, the commands can't make it), which are scheduled on
/// the project calendar instead.
fn calendar_notice(project: &projectcraft_engine::model::Project) -> Option<String> {
    match project.resources_on_the_project_calendar().as_slice() {
        [] => None,
        names => Some(i18n::fmt(
            tl!("{names}: no working weekday on their own calendar, so scheduled on the project calendar"),
            &[("names", &names.join(", "))],
        )),
    }
}

pub struct App {
    pub session: Session,
    /// Where Save writes, if anywhere.
    pub path: Option<std::path::PathBuf>,
    /// The cell being typed in and its text; committed as one command when editing ends.
    editing: Option<(TaskId, Field, String)>,
    /// The editor opened this frame and wants the keyboard focus.
    focus_editor: bool,
    /// Enter ended the edit: the cursor moves down once it's committed.
    down_after_edit: bool,
    /// The selected rows and the focused cell's row; `field` is its column.
    sel: Selection,
    field: Field,
    /// A click on a cell this frame: its row, its column (none for the ID column), the modifiers, and whether it was a double click.
    clicked: Option<(TaskId, Option<Field>, Modifiers, bool)>,
    status: String,
    /// Light, dark or the system's; put into egui on the next frame.
    pub appearance: egui::ThemePreference,
    themed: Option<egui::ThemePreference>,
    /// The project as last opened or saved; differing from it means unsaved changes.
    saved: projectcraft_engine::model::Project,
    /// Recently opened or saved files, newest first (the shell loads and persists it).
    pub recent: Vec<std::path::PathBuf>,
    recent_changed: bool,
    /// A dialog for the shell to show.
    file_request: Option<FileRequest>,
    /// The unsaved-changes prompt, and what follows it.
    prompt: Option<files::Then>,
    /// What follows a Save As started from the prompt.
    after_save: Option<files::Then>,
    /// The owner chose to close; the window closes.
    closing: bool,
    title: String,
    /// Autosave and the recovery copy; `None` keeps nothing (the sample, screenshots).
    keeper: Option<recovery::Keeper>,
    /// The Change Working Time dialog, while it is open.
    working_time: Option<WorkingTimeForm>,
    /// The Project Options dialog, while it is open.
    options: Option<options::OptionsForm>,
    /// The built-in file browser, while it is open (when the system dialog can't be shown).
    browser: Option<Box<browser::FileBrowser>>,
    /// The folder the built-in browser showed last; it opens there next time.
    browser_dir: Option<std::path::PathBuf>,
    /// The Gantt Chart's day width in points: view state, not saved and not undone.
    day_w: f32,
    /// The day supplied by the desktop shell; UI code never reads the clock.
    pub today: Option<Date>,
    /// The task sheet's width beside the chart, once its divider has been dragged: view state.
    table_w: Option<f32>,
    /// How far down the task sheet and the chart are scrolled, together.
    sheet_y: f32,
    /// The task the full sheet's chart last scrolled to; `None` until it has found the work.
    sheet_shown: Option<Option<TaskId>>,
    /// How far below the sheet's top the chart's was drawn in the last frame.
    #[cfg(test)]
    pane_gap: f32,
    /// The Resource Usage view's day width in points, likewise.
    usage_day_w: f32,
    /// The view showing: view state, not saved and not undone.
    pub view: View,
    /// The Plan view's editor state.
    pub(crate) plan: plan::State,
    /// The Resource Sheet's selection and editing.
    resources: resource_sheet::ResourceSheet,
    /// The Assign Resources dialog, while it is open.
    assign: Option<assign::AssignForm>,
    /// The Columns dialog is open.
    columns_open: bool,
    /// The project was imported and hasn't been saved as a `.projectcraft` yet.
    unsaved_import: bool,
    /// The shell persists this preference; the project itself stays language-neutral.
    language: i18n::Lang,
    language_changed: Option<i18n::Lang>,
    /// The import report, while it shows: the imported file's name and the report.
    import_report: Option<(String, projectcraft_engine::interchange::ImportReport)>,
    /// A Microsoft Project binary import running away from egui's UI thread.
    #[cfg(not(target_arch = "wasm32"))]
    import_job: Option<files::ImportJob>,
}

const ROW_H: f32 = 22.0;

fn keep_sheet_row_visible(scroll_y: f32, row: usize, viewport_h: f32) -> f32 {
    let top = row as f32 * ROW_H;
    if top < scroll_y {
        top
    } else if top + ROW_H > scroll_y + viewport_h {
        (top + ROW_H - viewport_h).max(0.0)
    } else {
        scroll_y
    }
}
/// The ID column: room for five digits.
const ID_W: f32 = 40.0;
/// The indicators column: room for two indicators side by side.
const IND_W: f32 = 36.0;
/// How far each outline level indents a task name.
const INDENT_W: f32 = 16.0;
const NAME_W: f32 = 220.0;
/// The divider between the task sheet and the chart, and the narrowest either side gets.
const DIVIDER_W: f32 = 6.0;
const MIN_PANE_W: f32 = 160.0;

impl App {
    pub fn new(session: Session, path: Option<std::path::PathBuf>) -> Self {
        let saved = session.project.clone();
        let status = calendar_notice(&session.project).unwrap_or_default();
        // Existing sheet kittest fixtures explicitly exercise the Gantt view; the shipped app
        // opens the simpler Plan view. Keeping the fixture default isolated avoids changing their
        // labels and click coordinates while preserving the product default in every build.
        #[cfg(test)]
        let default_view = View::GanttChart;
        #[cfg(not(test))]
        let default_view = View::Plan;
        App {
            session,
            path,
            editing: None,
            focus_editor: false,
            down_after_edit: false,
            sel: Selection::default(),
            field: Field::Name,
            clicked: None,
            status,
            appearance: egui::ThemePreference::System,
            themed: None,
            saved,
            recent: Vec::new(),
            recent_changed: false,
            file_request: None,
            prompt: None,
            after_save: None,
            closing: false,
            title: String::new(),
            keeper: None,
            working_time: None,
            options: None,
            browser: None,
            browser_dir: None,
            day_w: timescale::Preset::Days.day_w(),
            today: None,
            table_w: None,
            sheet_y: 0.0,
            sheet_shown: None,
            #[cfg(test)]
            pane_gap: 0.0,
            usage_day_w: resource_usage::day_w(timescale::Preset::Days),
            view: default_view,
            plan: plan::State::default(),
            resources: resource_sheet::ResourceSheet::default(),
            assign: None,
            columns_open: false,
            unsaved_import: false,
            language: i18n::current(),
            language_changed: None,
            import_report: None,
            #[cfg(not(target_arch = "wasm32"))]
            import_job: None,
        }
    }

    /// The status bar's message, if any (the last error, or what Open or Save did).
    pub fn status(&self) -> &str {
        &self.status
    }

    /// Applies a language immediately. The desktop shell consumes the changed value and stores
    /// it next to the other app settings; keeping the write outside this crate also keeps headless
    /// tests and the web build free of filesystem assumptions.
    pub fn set_language(&mut self, lang: i18n::Lang) {
        if lang == i18n::Lang::Pseudo || lang == self.language {
            return;
        }
        self.language = lang;
        i18n::set_current(lang);
        self.language_changed = Some(lang);
    }

    pub fn take_language_changed(&mut self) -> Option<i18n::Lang> {
        self.language_changed.take()
    }

    /// Supplies the shell-owned calendar day used by the Plan timeline's today marker.
    pub fn set_today(&mut self, today: Option<Date>) {
        self.today = today;
    }

    /// Runs a command; an error goes to the status bar. True when it ran.
    fn run(&mut self, id: &str, params: Value) -> bool {
        self.status = match self.session.run(id, &params) {
            Ok(()) => String::new(),
            Err(e) => e.to_string(),
        };
        self.status.is_empty()
    }

    /// Every row's Unique ID, top to bottom.
    fn order(&self) -> Vec<TaskId> {
        self.session.project.tasks.iter().map(|t| t.id).collect()
    }

    /// The timescale preset (from the View menu) of the view showing: the Gantt Chart's or
    /// Resource Usage's.
    pub fn set_timescale(&mut self, preset: timescale::Preset) {
        if self.view == View::ResourceUsage {
            self.usage_day_w = resource_usage::day_w(preset);
        } else {
            self.day_w = preset.day_w();
        }
    }

    /// One zoom step in (wider days) or out, of the view showing.
    pub fn zoom(&mut self, zoom_in: bool) {
        let w = self.timescale_w();
        let w = if zoom_in { timescale::zoom_in(w) } else { timescale::zoom_out(w) };
        if self.view == View::ResourceUsage {
            self.usage_day_w = w;
        } else {
            self.day_w = w;
        }
    }

    /// The day width of the view showing.
    fn timescale_w(&self) -> f32 {
        if self.view == View::ResourceUsage { self.usage_day_w } else { self.day_w }
    }

    /// Opens the Change Working Time dialog on the project calendar.
    pub fn open_change_working_time(&mut self) {
        self.working_time = Some(WorkingTimeForm::default());
        self.status.clear();
    }

    /// Each frame before [`App::ui`], and also while the window is minimized or hidden, when `ui`
    /// does not run: the window's close request, held back while there are unsaved changes.
    pub fn logic(&mut self, ctx: &egui::Context) {
        self.intercept_close(ctx);
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if self.themed != Some(self.appearance) {
            theme::apply(&ctx, self.appearance);
            self.themed = Some(self.appearance);
        }
        self.poll_import(&ctx);
        if self.import_running() {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.35);
                    ui.heading(tl!("Reading the file…"));
                    ui.label(tl!("Please wait"));
                });
            });
            self.update_title(&ctx);
            return;
        }
        self.file_keys(&ctx);
        let (undo, redo) = ctx.input_mut(|i| (i.consume_key(egui::Modifiers::COMMAND, Key::Z), i.consume_key(egui::Modifiers::COMMAND, Key::Y)));
        let (zoom_in, zoom_out) = ctx.input_mut(|i| {
            let zoom_in = i.consume_key(egui::Modifiers::COMMAND, Key::Equals) | i.consume_key(egui::Modifiers::COMMAND, Key::Plus);
            (zoom_in, i.consume_key(egui::Modifiers::COMMAND, Key::Minus))
        });
        if zoom_in {
            self.zoom(true);
        }
        if zoom_out {
            self.zoom(false);
        }
        if undo {
            self.run("edit.undo", json!({}));
        }
        if redo {
            self.run("edit.redo", json!({}));
        }
        // Alt+F10: Assign Resources, as in Microsoft Project.
        if self.view == View::GanttChart && ctx.input_mut(|i| i.consume_key(Modifiers::ALT, Key::F10)) {
            self.open_assign_resources();
        }
        if self.assign.as_ref().is_some_and(|f| self.session.project.task(f.task).is_err()) {
            self.assign = None;
        }
        // Undo, redo or a file opened can take rows away.
        let order = self.order();
        self.sel.prune(&order, None);
        let resource_order = self.resource_order();
        self.resources.sel.prune(&resource_order, None);
        if self.resources.editing.as_ref().is_some_and(|(id, _, _)| !resource_order.contains(id)) {
            self.resources.editing = None;
        }
        // Undo, redo or a file opened can hide the focused column.
        let fields = shown_fields(&self.session.project.columns);
        if !fields.contains(&self.field) {
            self.field = Field::Name;
        }
        if self.editing.as_ref().is_some_and(|(_, f, _)| !fields.contains(f)) {
            self.editing = None;
        }
        self.sheet_keys(&ctx);

        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                self.file_menu(ui);
                ui.menu_button(tl!("Project"), |ui| {
                    if ui.button(tl!("Change Working Time…")).clicked() {
                        self.open_change_working_time();
                    }
                    if ui.button(tl!("Options…")).clicked() {
                        self.open_project_options();
                    }
                });
                self.view_menu(ui);
                self.resource_menu(ui);
                ui.menu_button(tl!("More"), |ui| {
                    if ui.button(tl!("Change Working Time…")).clicked() {
                        self.open_change_working_time();
                        ui.close();
                    }
                    if ui.button(tl!("Options…")).clicked() {
                        self.open_project_options();
                        ui.close();
                    }
                    let columns = egui::Button::new(tl!("Columns…"));
                    if ui.add_enabled(self.view == View::GanttChart, columns).clicked() {
                        self.open_columns();
                        ui.close();
                    }
                    if ui.button(tl!("Level All")).clicked() {
                        self.level_all();
                        ui.close();
                    }
                    if ui.button(tl!("Clear Leveling")).clicked() {
                        self.run("project.clearLeveling", json!({}));
                        ui.close();
                    }
                });
                // The plan has its own title and buttons.
                if self.view != View::Plan {
                    ui.separator();
                    ui.heading(&self.session.project.name);
                    ui.separator();
                    if self.view == View::ResourceSheet {
                        if ui.button(tl!("New Resource")).clicked() {
                            self.insert_resource();
                        }
                    } else {
                        if ui.button(tl!("New Task")).clicked() {
                            self.run("task.add", json!({}));
                        }
                        let can = self.sel.cursor.is_some();
                        if ui
                            .add_enabled(can, egui::Button::new(tl!("Assign Resources…")))
                            .on_hover_text(tl!("Assign resources to the selected tasks (Alt+F10)"))
                            .clicked()
                        {
                            self.open_assign_resources();
                        }
                    }
                    if ui.add_enabled(self.session.can_undo(), egui::Button::new(tl!("Undo"))).clicked() {
                        self.run("edit.undo", json!({}));
                    }
                    if ui.add_enabled(self.session.can_redo(), egui::Button::new(tl!("Redo"))).clicked() {
                        self.run("edit.redo", json!({}));
                    }
                }
                if ui.button(tl!("Open")).clicked() {
                    self.request(files::Then::Open(None));
                }
                if ui.button(tl!("Save")).clicked() {
                    self.save();
                }
                ui.separator();
                ui.label(tl!("Language"));
                for lang in i18n::Lang::ALL {
                    if ui.selectable_label(self.language == lang, lang.code()).clicked() {
                        self.set_language(lang);
                    }
                }
                // Zoom belongs to a view with a timescale.
                if self.view != View::ResourceSheet && self.view != View::Plan {
                    ui.separator();
                    self.zoom_control(ui);
                }
            });
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            let text = match &self.session.schedule {
                Err(e) => i18n::fmt(tl!("Can't schedule: {error}"), &[("error", &e.to_string())]),
                Ok(s) if self.status.is_empty() => {
                    let p = &self.session.project;
                    i18n::fmt(
                        tl!("Start {start} · Finish {finish} · Cost {cost}"),
                        &[("start", &p.start.to_string()), ("finish", &s.finish.to_string()), ("cost", &p.currency.format(p.total_cost()))],
                    )
                }
                Ok(_) => self.status.clone(),
            };
            ui.label(text);
        });
        egui::CentralPanel::default().show(ui, |ui| match self.view {
            View::Plan => self.plan_view(ui),
            View::GanttChart => self.sheet(ui),
            View::ResourceSheet => {
                egui::ScrollArea::both().show(ui, |ui| self.resource_sheet(ui));
            }
            View::ResourceUsage => {
                egui::ScrollArea::both().show(ui, |ui| self.resource_usage(ui));
            }
        });
        self.change_working_time(&ctx);
        self.project_options(&ctx);
        self.assign_resources(&ctx);
        self.columns_dialog(&ctx);
        self.retype_prompt(&ctx);
        self.delete_resources_prompt(&ctx);
        self.unsaved_prompt(&ctx);
        self.import_report_dialog(&ctx);
        self.recovery_prompt(&ctx);
        self.file_browser(&ctx);
        self.update_title(&ctx);
    }

    /// The sheet's keyboard: Alt+Shift+→/← always; the rest only while no cell is being edited
    /// and no other text field has the keyboard.
    fn sheet_keys(&mut self, ctx: &egui::Context) {
        let order = self.order();
        let modal = self.prompt.is_some()
            || self.working_time.is_some()
            || self.options.is_some()
            || self.assign.is_some()
            || self.columns_open
            || self.resources.retype.is_some()
            || self.resources.delete.is_some()
            || self.browser.is_some()
            || self.import_report.is_some()
            || self.keeper.as_ref().is_some_and(|k| k.offer.is_some());
        if self.view == View::ResourceSheet {
            if self.resources.editing.is_some() || ctx.text_edit_focused() || modal {
                return;
            }
            let k = read_sheet_keys(ctx, self.resources.sel.cursor.is_some());
            self.resource_keys(k);
            return;
        }
        if self.view == View::Plan {
            return;
        }
        if self.view == View::ResourceUsage {
            return;
        }
        let alt_shift = Modifiers::ALT | Modifiers::SHIFT;
        let (indent, outdent) = ctx.input_mut(|i| (i.consume_key(alt_shift, Key::ArrowRight), i.consume_key(alt_shift, Key::ArrowLeft)));
        let ids = match &self.editing {
            Some((id, _, _)) => vec![*id],
            None => self.sel.ids(&order),
        };
        if let Some((cmd, params)) = outline_key(&ids, indent, outdent) {
            self.run(cmd, params);
        }
        if self.editing.is_some() || ctx.text_edit_focused() || modal {
            return;
        }
        let k = read_sheet_keys(ctx, self.sel.cursor.is_some());
        if k.rows != 0 {
            self.sel.step(&order, k.rows, k.extend);
        }
        if k.cols != 0 {
            let fields = shown_fields(&self.session.project.columns);
            let at = fields.iter().position(|f| *f == self.field).unwrap_or(0);
            self.field = fields.get(at.saturating_add_signed(k.cols)).copied().unwrap_or(self.field);
            if self.sel.cursor.is_none() {
                self.sel.step(&order, 0, false);
            }
        }
        if k.edit || !k.typed.trim().is_empty() {
            self.begin_edit((!k.typed.is_empty()).then_some(k.typed));
        }
        if k.insert {
            self.insert_row();
        }
        if k.delete {
            self.delete_rows();
        }
    }

    /// Switches the view. An edit in progress is committed first, as a click elsewhere would.
    pub fn set_view(&mut self, view: View) {
        if let Some((id, field, text)) = self.editing.take() {
            self.commit(id, field, text);
        }
        if let Some((id, field, text)) = self.plan.editing.take() {
            self.plan_commit(id, field, text);
        }
        if let Some((id, field, text)) = self.resources.editing.take() {
            self.commit_resource(id, field, text);
        }
        self.view = view;
    }
}

/// The sheet keys pressed this frame (either sheet). `typing`: a cell has the focus, so typed
/// text starts editing it and is taken out of the input.
fn read_sheet_keys(ctx: &egui::Context, typing: bool) -> SheetKeys {
    ctx.input_mut(|i| {
        let mut k = SheetKeys::default();
        // Shift+arrow first: a plain-arrow shortcut would match it too.
        for (key, by) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1)] {
            if i.consume_key(Modifiers::SHIFT, key) {
                (k.rows, k.extend) = (by, true);
            } else if i.consume_key(Modifiers::NONE, key) {
                k.rows = by;
            }
        }
        if i.consume_key(Modifiers::NONE, Key::Enter) {
            k.rows = 1;
        }
        for (key, by) in [(Key::ArrowLeft, -1), (Key::ArrowRight, 1), (Key::Tab, 1)] {
            if i.consume_key(Modifiers::NONE, key) {
                k.cols = by;
            }
        }
        k.edit = i.consume_key(Modifiers::NONE, Key::F2);
        k.insert = i.consume_key(Modifiers::NONE, Key::Insert);
        k.delete = i.consume_key(Modifiers::NONE, Key::Delete);
        if typing && !i.modifiers.command && !i.modifiers.alt {
            // Taken out of the input, so the editor this starts doesn't type it a second time.
            i.events.retain(|e| match e {
                egui::Event::Text(t) => {
                    k.typed.push_str(t);
                    false
                }
                _ => true,
            });
        }
        k
    })
}

impl App {
    /// Starts editing the focused cell, with `typed` replacing its text, or (F2) its text as it is.
    /// Says why a task doesn't start on the day just typed, so that the edit doesn't look lost.
    fn explain_start(&mut self, id: TaskId, typed: &str) {
        let Ok(wanted) = typed.parse::<Date>() else { return };
        let Some(start) = self.session.schedule.as_ref().ok().and_then(|s| s.tasks.get(&id)).map(|d| d.start) else { return };
        if start == wanted {
            return;
        }
        let project = self.session.project.start;
        self.status = if wanted < project {
            i18n::fmt(
                tl!("Starts {start}: the project starts {project}. Change that in Project › Options."),
                &[("start", &start.to_string()), ("project", &project.to_string())],
            )
        } else {
            i18n::fmt(tl!("Starts {start}: a link or a non-working day puts it there."), &[("start", &start.to_string())])
        };
    }

    fn begin_edit(&mut self, typed: Option<String>) {
        let Some(id) = self.sel.cursor else { return };
        let Some(text) = self.cell_text(id, self.field) else { return };
        self.editing = Some((id, self.field, typed.unwrap_or(text)));
        self.focus_editor = true;
    }

    /// Insert: a new task above the focused row (at the end with none), which takes the focus.
    fn insert_row(&mut self) {
        let next = TaskId(self.session.project.next_id.max(1));
        let params = match self.sel.cursor {
            Some(c) => json!({"before": c.0}),
            None => json!({}),
        };
        if self.run("task.insert", params) && self.session.project.row_of(next).is_some() {
            self.sel.select_only(next);
            self.field = Field::Name;
        }
    }

    /// Delete: the selected rows (each with its subtasks). The focus stays on the same row number.
    fn delete_rows(&mut self) {
        let order = self.order();
        let ids = self.sel.ids(&order);
        if ids.is_empty() {
            return;
        }
        let at = self.sel.cursor.and_then(|c| order.iter().position(|t| *t == c));
        if self.run("task.delete", json!({"ids": ids.iter().map(|t| t.0).collect::<Vec<_>>()})) {
            self.sel.prune(&self.order(), at);
        }
    }

    /// A cell's text as the sheet shows it; `None` where it can't be edited: the cost, and a
    /// summary's duration, work, type and effort-driven setting, which follow its subtasks.
    fn cell_text(&self, id: TaskId, field: Field) -> Option<String> {
        let p = &self.session.project;
        let row = p.tasks.iter().position(|t| t.id == id)?;
        let sheet = SheetText::new(p, self.session.schedule.as_ref().ok());
        let (text, editable) = shown_cell(&sheet, row, field);
        editable.then_some(text)
    }

    /// Issues the command for a cell's new text.
    fn commit(&mut self, id: TaskId, field: Field, text: String) {
        if self.cell_text(id, field).as_deref() == Some(text.as_str()) {
            return;
        }
        match field {
            Field::Name => {
                self.run("task.rename", json!({"id": id.0, "name": text}));
            }
            Field::Duration => {
                // The text as typed: the command reads its unit, and keeps it for display.
                self.run("task.setDuration", json!({"id": id.0, "duration": text.trim()}));
            }
            Field::Start | Field::Finish | Field::Deadline => {
                if let Some((cmd, params)) = typed_date(field, id, &text)
                    && self.run(cmd, params)
                    && field == Field::Start
                {
                    self.explain_start(id, &iso_date(&text));
                }
            }
            // Row IDs become Unique IDs; each lag goes as typed, so it keeps its unit and value.
            Field::Preds => match self.session.project.preds_rows_to_ids(&text) {
                Ok(by_id) => {
                    self.run("task.setPredecessors", json!({"id": id.0, "text": by_id}));
                }
                Err(e) => self.status = e.to_string(),
            },
            // Names as typed; a new name makes a work resource, and the status line says so.
            Field::Resources => {
                let before = self.session.project.clone();
                if self.run("task.setResourceNames", json!({"id": id.0, "text": text})) {
                    self.status = assign::created_message(&before, &self.session.project).unwrap_or_default();
                }
            }
            // Read in the project currency; the command takes whole minor units.
            Field::FixedCost => match self.session.project.currency.parse(&text) {
                Ok(amount) => {
                    self.run("task.setFixedCost", json!({"id": id.0, "amount": amount}));
                }
                Err(e) => self.status = e.to_string(),
            },
            Field::Cost => {}
            // Hours when no unit is typed; shared among the work resources as the type says.
            Field::Work => {
                self.run("task.setWork", json!({"id": id.0, "work": text.trim()}));
            }
            Field::Type => match TaskType::from_name(&text) {
                Ok(ty) => {
                    self.run("task.setType", json!({"id": id.0, "type": ty.name()}));
                }
                Err(_) => self.status = tl!("Type Fixed Units, Fixed Duration or Fixed Work.").to_owned(),
            },
            Field::EffortDriven => match typed_yes_no(&text) {
                Some(on) => {
                    self.run("task.setType", json!({"id": id.0, "effortDriven": on}));
                }
                None => self.status = tl!("Type Yes or No.").to_owned(),
            },
            Field::Priority => match text.trim().parse::<i64>() {
                Ok(n) => {
                    self.run("task.setPriority", json!({"id": id.0, "priority": n}));
                }
                Err(_) => self.status = tl!("Type a priority from 0 to 1000.").to_owned(),
            },
            // As typed, in days when no unit is given; empty clears it.
            Field::LevelingDelay => {
                let text = if text.trim().is_empty() { "0" } else { text.trim() };
                self.run("task.setLevelingDelay", json!({"id": id.0, "delay": text}));
            }
        }
    }

    /// Resource: Assign Resources, and levelling: Level All delays tasks until no resource is
    /// overallocated (the status bar says what it did); Clear Leveling takes the delays away.
    /// Each is one undo step.
    fn resource_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(tl!("Resource"), |ui| {
            let can = self.view == View::GanttChart && self.sel.cursor.is_some();
            if ui.add_enabled(can, egui::Button::new(tl!("Assign Resources…")).shortcut_text("Alt+F10")).clicked() {
                self.open_assign_resources();
                ui.close();
            }
            ui.separator();
            if ui.button(tl!("Level All")).on_hover_text(tl!("Delay tasks until no resource is overallocated, day by day")).clicked() {
                self.level_all();
                ui.close();
            }
            let levelled = self.session.project.tasks.iter().any(|t| t.leveling_delay > 0);
            let clear = egui::Button::new(tl!("Clear Leveling"));
            if ui.add_enabled(levelled, clear).on_hover_text(tl!("Take away every levelling delay")).clicked() {
                self.run("project.clearLeveling", json!({}));
                ui.close();
            }
        });
    }

    /// The small Plan view delegates drawing to its own module and applies the returned row
    /// actions here, keeping all project mutations behind engine commands.
    fn plan_view(&mut self, ui: &mut egui::Ui) {
        let actions = plan::show(ui, self);
        let acted = !actions.is_empty();
        if acted {
            self.status.clear();
        }
        for action in actions {
            match action {
                plan::Action::Commit(id, field, text) => self.plan_commit(id, field, text),
                plan::Action::View(view) => self.set_view(view),
                plan::Action::Currency(code) => {
                    self.run("project.setOptions", json!({"currency": code}));
                }
                plan::Action::PlanColumns(hidden) => {
                    self.run("view.setPlanColumns", json!({"hidden": hidden}));
                }
                plan::Action::ColumnSave(id, name) => {
                    let (command, params) = match id {
                        Some(column) => ("column.rename", json!({"column": column.0, "name": name})),
                        None => ("column.add", json!({"name": name})),
                    };
                    self.run(command, params);
                }
                plan::Action::ColumnDelete(column) => {
                    self.run("column.delete", json!({"column": column.0}));
                }
                plan::Action::RememberBaseline(replace) => {
                    self.run("baseline.remember", json!({"replace": replace}));
                }
                plan::Action::ForgetBaseline => {
                    self.run("baseline.clear", json!({}));
                }
                plan::Action::ToggleCollapsed(id) => {
                    if self.plan.collapsed.contains(&id) {
                        self.plan.collapsed.remove(&id);
                    } else {
                        self.plan.collapsed.insert(id);
                    }
                }
                plan::Action::CollapseAll => {
                    let outline = Outline::of(&self.session.project);
                    self.plan.collapsed =
                        self.session.project.tasks.iter().enumerate().filter_map(|(row, task)| outline.is_summary(row).then_some(task.id)).collect();
                }
                plan::Action::ExpandAll => {
                    self.plan.collapsed.clear();
                }
                plan::Action::Done(id, done) => {
                    self.run("task.setDone", json!({"id": id.0, "done": done}));
                }
                plan::Action::Indent | plan::Action::Outdent => {
                    let ids = self.sel.ids(&self.order());
                    let cmd = if matches!(action, plan::Action::Indent) { "task.indent" } else { "task.outdent" };
                    self.run(cmd, json!({"ids": ids.iter().map(|id| id.0).collect::<Vec<_>>() }));
                }
                plan::Action::Link | plan::Action::Unlink => {
                    let ids: Vec<u32> = self.sel.ids(&self.order()).iter().map(|id| id.0).collect();
                    let cmd = if matches!(action, plan::Action::Link) { "task.link" } else { "task.unlink" };
                    self.run(cmd, json!({"ids": ids}));
                }
                plan::Action::Delete => self.delete_rows(),
                plan::Action::Undo => {
                    self.run("edit.undo", json!({}));
                }
                plan::Action::Add => {
                    if self.run("task.add", json!({"name": tl!("New task")}))
                        && let Some(id) = self.session.project.tasks.last().map(|task| task.id)
                    {
                        self.sel.select_only(id);
                        self.plan.editing = Some((id, plan::Field::Name, tl!("New task").to_owned()));
                        self.plan.focus_editor = true;
                    }
                }
            }
        }
        if acted {
            self.plan.notice = self.status.clone();
        }
    }

    fn plan_commit(&mut self, id: TaskId, field: plan::Field, text: String) {
        let summary = self.session.project.is_summary(id);
        if summary
            && matches!(field, plan::Field::Start | plan::Field::Finish | plan::Field::Estimate | plan::Field::Accounting | plan::Field::Percent)
        {
            self.status = tl!("A summary task is rolled up from its subtasks and cannot be edited").to_owned();
            return;
        }
        match field {
            plan::Field::Name => {
                if self.session.project.task(id).is_ok_and(|task| task.name == text) {
                    return;
                }
                self.run("task.rename", json!({"id": id.0, "name": text}));
            }
            plan::Field::Resources => {
                if self.session.project.resource_names(id) != text.trim() {
                    let before = self.session.project.clone();
                    if self.run("task.setResourceNames", json!({"id": id.0, "text": text})) {
                        self.status = assign::created_message(&before, &self.session.project).unwrap_or_default();
                    }
                }
            }
            plan::Field::Percent => match text.trim().parse::<i64>() {
                Ok(percent) => {
                    self.run("task.setPercentComplete", json!({"id": id.0, "percent": percent}));
                }
                Err(_) => self.status = tl!("Type a whole percent from 0 to 100.").to_owned(),
            },
            plan::Field::Start | plan::Field::Finish => {
                let iso = iso_date(&text);
                let Ok(day) = iso.parse::<Date>() else {
                    self.status = tl!("Type the date as DD.MM.YYYY").to_owned();
                    return;
                };
                let Some(dates) = self.session.schedule.as_ref().ok().and_then(|s| s.tasks.get(&id)) else { return };
                let (start, finish) = (dates.start, dates.finish);
                if field == plan::Field::Start {
                    if day != start && self.run("task.setStart", json!({"id": id.0, "date": iso})) {
                        self.explain_start(id, &iso);
                    }
                } else if day < start {
                    self.status = tl!("The finish can't be before the start").to_owned();
                } else if day != finish && self.run("task.setFinish", json!({"id": id.0, "date": iso})) {
                    let ended = self.session.schedule.as_ref().ok().and_then(|s| s.tasks.get(&id)).map(|d| d.finish);
                    if ended != Some(day) {
                        self.status = tl!("That is not a working day: the task ends on the working day before").to_owned();
                    }
                }
            }
            plan::Field::Estimate | plan::Field::Accounting => match self.session.project.currency.parse(&text) {
                Ok(amount) => {
                    let current = self
                        .session
                        .project
                        .task(id)
                        .ok()
                        .map_or(0, |task| if field == plan::Field::Estimate { task.fixed_cost } else { task.accounting });
                    if amount != current {
                        let command = if field == plan::Field::Estimate { "task.setFixedCost" } else { "task.setAccounting" };
                        self.run(command, json!({"id": id.0, "amount": amount}));
                    }
                }
                Err(_) => self.status = tl!("Type an amount in the project's currency").to_owned(),
            },
            plan::Field::PlannedFinish | plan::Field::LateDays => {}
            plan::Field::Custom(column) => {
                let current =
                    self.session.project.task(id).ok().and_then(|task| task.custom_values.get(&column)).map(String::as_str).unwrap_or_default();
                if current != text {
                    self.run("task.setCustomValue", json!({"id": id.0, "column": column.0, "value": text}));
                }
            }
        }
    }

    /// Level All, with what it did in the status bar.
    pub fn level_all(&mut self) {
        if self.run("project.level", json!({})) {
            self.status = self.session.level_report().map(|r| r.text(&self.session.project)).unwrap_or_default();
        }
    }

    /// View: the timescale presets and zoom.
    fn view_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(tl!("View"), |ui| {
            for (view, label) in [
                (View::Plan, "Plan"),
                (View::GanttChart, "Gantt Chart"),
                (View::ResourceSheet, "Resource Sheet"),
                (View::ResourceUsage, "Resource Usage"),
            ] {
                if ui.radio(self.view == view, tl!(label)).clicked() {
                    self.set_view(view);
                    ui.close();
                }
            }
            let columns = egui::Button::new(tl!("Columns…"));
            if ui.add_enabled(self.view == View::GanttChart, columns).on_hover_text(tl!("Show or hide the task sheet's columns")).clicked() {
                self.open_columns();
                ui.close();
            }
            ui.separator();
            ui.label(RichText::new(tl!("Timescale")).color(Tokens::get(ui.ctx()).text_dim));
            let current = timescale::Preset::of(self.timescale_w());
            for preset in timescale::Preset::ALL {
                if ui.radio(current == preset, tl!(preset.label())).clicked() {
                    self.set_timescale(preset);
                    ui.close();
                }
            }
            ui.separator();
            // "Ctrl+=" rather than egui's "Ctrl+Equals".
            let shortcut = |key: Key, sign: &str| {
                ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key)).replace(key.name(), sign)
            };
            let (in_keys, out_keys) = (shortcut(Key::Equals, "="), shortcut(Key::Minus, "-"));
            let (w, timed) = (self.timescale_w(), self.view != View::ResourceSheet);
            if ui.add_enabled(timed && w < timescale::MAX_DAY_W, egui::Button::new(tl!("Zoom In")).shortcut_text(in_keys)).clicked() {
                self.zoom(true);
            }
            if ui.add_enabled(timed && w > timescale::MIN_DAY_W, egui::Button::new(tl!("Zoom Out")).shortcut_text(out_keys)).clicked() {
                self.zoom(false);
            }
        });
    }

    /// Opens the Columns dialog. An edit in progress is committed first, as its column may go.
    pub fn open_columns(&mut self) {
        if let Some((id, field, text)) = self.editing.take() {
            self.commit(id, field, text);
        }
        self.columns_open = true;
    }

    /// The Columns dialog: a checkbox for each task sheet column. Each tick shows or hides its
    /// column at once (`view.setColumns`, one undo step); ID and Task Name always show.
    fn columns_dialog(&mut self, ctx: &egui::Context) {
        if !self.columns_open {
            return;
        }
        let t = Tokens::get(ctx);
        let current = self.session.project.columns.clone();
        let mut chosen: Option<Columns> = None;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("columns")).show(ctx, |ui| {
            ui.set_width(260.0);
            ui.heading(tl!("Columns"));
            ui.label(RichText::new(tl!("The task sheet's columns; saved with the project")).color(t.text_dim));
            ui.add_space(8.0);
            for always in ["ID", "Task Name"] {
                ui.add_enabled(false, egui::Checkbox::new(&mut true, tl!(always))).on_disabled_hover_text(tl!("Always shown"));
            }
            for c in Column::ALL {
                let mut on = current.contains(c);
                if ui.checkbox(&mut on, tl!(c.name())).changed() {
                    chosen = Some(current.with(c, on));
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(current != Columns::all(), egui::Button::new(tl!("Show All"))).clicked() {
                    chosen = Some(Columns::all());
                }
                if ui.button(tl!("Close")).clicked() {
                    close = true;
                }
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if let Some(cols) = chosen {
            let names: Vec<&str> = cols.shown().iter().map(|c| c.name()).collect();
            self.run("view.setColumns", json!({"columns": names}));
        }
        if close || modal.should_close() {
            self.columns_open = false;
        }
    }

    /// The toolbar's zoom control: out, the preset showing, in.
    fn zoom_control(&mut self, ui: &mut egui::Ui) {
        let w = self.timescale_w();
        if ui.add_enabled(w > timescale::MIN_DAY_W, egui::Button::new("−")).on_hover_text(tl!("Zoom Out")).clicked() {
            self.zoom(false);
        }
        let current = timescale::Preset::of(w);
        egui::ComboBox::from_id_salt("timescale").selected_text(tl!(current.label())).width(72.0).show_ui(ui, |ui| {
            for preset in timescale::Preset::ALL {
                if ui.selectable_label(current == preset, tl!(preset.label())).clicked() {
                    self.set_timescale(preset);
                }
            }
        });
        if ui.add_enabled(w < timescale::MAX_DAY_W, egui::Button::new("+")).on_hover_text(tl!("Zoom In")).clicked() {
            self.zoom(true);
        }
    }

    /// Change Working Time: tick the working weekdays, set each weekday's working times, add and
    /// remove exceptions (a working one with its own times). Every change is a command, so each is
    /// one undo step and a refused one (no working weekday, overlapping times) changes nothing.
    fn change_working_time(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.working_time.take() else { return };
        let project = &self.session.project;
        // A resource deleted or made a material since (by undo, say): back to the project calendar.
        if form.resource.is_some_and(|r| project.resource(r).map_or(true, |r| r.kind != ResourceType::Work)) {
            form.resource = None;
        }
        // Borrowed, never copied: the project calendar, and the resource's own days if one is shown.
        let base = &project.calendar;
        let picked = form.resource.and_then(|r| project.resource(r).ok());
        let own = picked.map(|r| &r.calendar);
        // Each weekday's times as set: a resource's own, or the project calendar's.
        let set_times = |i: usize| match own {
            Some(c) => c.weekday_times(base, i),
            None => base.weekday_times(i),
        };
        let set_working: [bool; 7] = std::array::from_fn(|i| !set_times(i).is_empty());
        if form.loaded != Some((form.day, form.resource)) {
            form.rows = set_times(form.day).iter().map(|w| (clock(w.from), clock(w.to))).collect();
            form.loaded = Some((form.day, form.resource));
        }
        // Each command names the calendar it changes: the one shown as this frame began.
        let shown_resource = form.resource;
        let on = |mut params: Value| {
            if let (Some(r), Some(m)) = (shown_resource, params.as_object_mut()) {
                m.insert("resource".into(), json!(r.0));
            }
            params
        };
        let error = self.status.clone();
        let t = Tokens::get(ctx);
        let mut commands: Vec<(&'static str, Value)> = Vec::new();
        let mut invalid: Option<&'static str> = None;
        let (mut add, mut close) = (false, false);
        let modal = egui::Modal::new(egui::Id::new("change_working_time")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading(tl!("Change Working Time"));
            ui.horizontal(|ui| {
                let label = ui.label(tl!("For calendar"));
                let shown = picked.map_or_else(|| tl!("Project calendar").to_owned(), |r| r.name.clone());
                egui::ComboBox::from_id_salt("working_time_calendar")
                    .selected_text(shown)
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut form.resource, None, tl!("Project calendar"));
                        // Listed only while open, and only the rows in view drawn: a plan may
                        // have thousands of people.
                        let people: Vec<(ResourceId, &str)> =
                            project.resources.iter().filter(|r| r.kind == ResourceType::Work).map(|r| (r.id, r.name.as_str())).collect();
                        let row_h = ui.spacing().interact_size.y;
                        egui::ScrollArea::vertical().max_height(row_h * 12.0).show_rows(ui, row_h, people.len(), |ui, range| {
                            for (id, name) in people.get(range).into_iter().flatten() {
                                ui.selectable_value(&mut form.resource, Some(*id), *name);
                            }
                        });
                    })
                    .response
                    .labelled_by(label.id);
            });
            if form.resource.is_some() {
                ui.label(RichText::new(tl!("Based on the project calendar: only what differs is its own.")).color(t.text_dim));
            }
            ui.add_space(10.0);

            ui.label(RichText::new(tl!("Working days")).strong());
            let mut working = set_working;
            ui.horizontal(|ui| {
                for (w, name) in working.iter_mut().zip(WEEKDAYS) {
                    ui.checkbox(w, tl!(name));
                }
            });
            if working != set_working {
                let weekdays: Vec<&str> = WEEKDAYS.iter().zip(working).filter(|(_, w)| *w).map(|(n, _)| *n).collect();
                commands.push(("calendar.setWorking", on(json!({ "weekdays": weekdays }))));
            }
            ui.add_space(10.0);

            ui.horizontal(|ui| {
                ui.label(RichText::new(tl!("Working times for")).strong());
                let shown = DAY_NAMES.get(form.day).copied().unwrap_or("");
                egui::ComboBox::from_id_salt("working_times_day").selected_text(tl!(shown)).show_ui(ui, |ui| {
                    for (i, name) in DAY_NAMES.iter().enumerate() {
                        ui.selectable_value(&mut form.day, i, tl!(name));
                    }
                });
                if let Some(c) = &own {
                    let mine = c.week.get(form.day).is_some_and(Option::is_some);
                    ui.label(RichText::new(if mine { tl!("its own") } else { tl!("as the project calendar") }).color(t.text_dim));
                }
            });
            if form.rows.is_empty() {
                ui.label(RichText::new(tl!("Non-working: add working times to work this day.")).color(t.text_dim));
            }
            let mut remove = None;
            for (i, (from, to)) in form.rows.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(tl!("From"));
                    ui.add(egui::TextEdit::singleline(from).hint_text("8:00").desired_width(56.0));
                    ui.label(tl!("To"));
                    ui.add(egui::TextEdit::singleline(to).hint_text("12:00").desired_width(56.0));
                    if ui.small_button(tl!("Delete")).on_hover_text(tl!("Delete these working times")).clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                form.rows.remove(i);
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(form.rows.len() < MAX_WORKING_TIMES, egui::Button::new(tl!("Add Times"))).clicked() {
                    form.rows.push((String::new(), String::new()));
                }
                if ui.button(tl!("Apply")).clicked() {
                    match typed_times(&form.rows) {
                        Ok(times) => {
                            let weekday = WEEKDAYS.get(form.day).copied().unwrap_or("Mon");
                            commands.push(("calendar.setWorkingTimes", on(json!({"weekday": weekday, "times": times}))));
                        }
                        Err(why) => invalid = Some(why),
                    }
                }
                let mine = own.as_ref().is_some_and(|c| c.week.get(form.day).is_some_and(Option::is_some));
                if mine && ui.button(tl!("Use Project Times")).on_hover_text(tl!("This weekday follows the project calendar again")).clicked() {
                    let weekday = WEEKDAYS.get(form.day).copied().unwrap_or("Mon");
                    commands.push(("calendar.setWorkingTimes", on(json!({"weekday": weekday, "fromProject": true}))));
                }
            });
            ui.add_space(10.0);

            ui.label(RichText::new(tl!("Exceptions")).strong());
            // A resource lists its own; the project calendar's apply to it too. Only the rows in
            // view are drawn.
            if own.is_some() {
                ui.label(RichText::new(tl!("The project calendar's exceptions apply too, except on a day with one of its own.")).color(t.text_dim));
            }
            let count = own.map_or(base.exceptions.len(), |c| c.exceptions.len());
            if count == 0 {
                ui.label(RichText::new(tl!("None: every day follows its weekday.")).color(t.text_dim));
            } else {
                let row_h = ui.spacing().interact_size.y;
                egui::ScrollArea::vertical().max_height(180.0).show_rows(ui, row_h, count, |ui, range| {
                    // Each row: its date and its working times.
                    let rows: Vec<(Date, Vec<WorkingTime>)> = match own {
                        Some(c) => c.exceptions.iter().skip(range.start).take(range.len()).map(|(d, set)| (*d, set.clone())).collect(),
                        None => base.exceptions.keys().skip(range.start).take(range.len()).map(|d| (*d, base.times_on(*d).to_vec())).collect(),
                    };
                    egui::Grid::new("exceptions").striped(true).num_columns(5).spacing([16.0, 4.0]).show(ui, |ui| {
                        for (date, set) in &rows {
                            ui.label(date.to_string());
                            let weekday = WEEKDAYS.get(usize::from(date.weekday())).copied().unwrap_or("");
                            ui.label(RichText::new(tl!(weekday)).color(t.text_dim));
                            ui.label(if set.is_empty() { tl!("Non-working") } else { tl!("Working") });
                            ui.label(RichText::new(times_text(set)).color(t.text_dim));
                            if ui.small_button(tl!("Remove")).clicked() {
                                commands.push(("calendar.removeException", on(json!({"date": date.to_string()}))));
                            }
                            ui.end_row();
                        }
                    });
                });
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let label = ui.label(tl!("Date"));
                let r = ui.add(egui::TextEdit::singleline(&mut form.date).hint_text(tl!("YYYY-MM-DD")).desired_width(96.0)).labelled_by(label.id);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.radio_value(&mut form.working, false, tl!("Non-working"));
                ui.radio_value(&mut form.working, true, tl!("Working"));
                let typed = !form.date.trim().is_empty();
                if (ui.add_enabled(typed, egui::Button::new(tl!("Add Exception"))).clicked() || enter) && typed {
                    let mut params = json!({"date": form.date.trim(), "working": form.working});
                    let row = [(form.from.clone(), form.to.clone())];
                    match typed_times(if form.working { &row[..] } else { &[] }) {
                        Ok(times) if !times.is_empty() => params["times"] = json!(times),
                        Ok(_) => {}
                        Err(why) => invalid = Some(why),
                    }
                    if invalid.is_none() {
                        commands.push(("calendar.addException", on(params)));
                        add = true;
                    }
                }
            });
            if form.working {
                ui.horizontal(|ui| {
                    ui.label(tl!("Exception hours"));
                    ui.label(tl!("From"));
                    ui.add(egui::TextEdit::singleline(&mut form.from).hint_text("9:00").desired_width(56.0));
                    ui.label(tl!("To"));
                    ui.add(egui::TextEdit::singleline(&mut form.to).hint_text("13:00").desired_width(56.0));
                    ui.label(RichText::new(tl!("Blank: the default hours")).color(t.text_dim));
                });
            }

            if !error.is_empty() {
                ui.add_space(6.0);
                ui.label(error.as_str());
            }
            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tl!("Close")).clicked() {
                    close = true;
                }
            });
        });
        let mut ran = true;
        let changed = !commands.is_empty();
        for (id, params) in commands {
            ran &= self.run(id, params);
        }
        if let Some(why) = invalid {
            self.status = why.to_owned();
        } else if changed && ran {
            // Show the calendar as it now is.
            form.loaded = None;
            if add {
                form.date.clear();
                form.from.clear();
                form.to.clear();
            }
        }
        if !(close || modal.should_close()) {
            self.working_time = Some(form);
        }
    }

    /// The Gantt Chart view: the task sheet and the chart side by side, parted by a divider that
    /// drags. They scroll down together and sideways each on its own.
    fn sheet(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        let header_h = timescale::TIER_H * 2.0;
        let room = (area.width() - DIVIDER_W).max(0.0);
        let widest = (room - MIN_PANE_W).max(0.0);
        // In a window too narrow for two full panes, neither vanishes: they share what there is.
        let half = room / 2.0;
        let table_w = self.table_w.unwrap_or(half).clamp(MIN_PANE_W.min(half), widest.max(half));
        let split = area.left() + table_w;
        let left = egui::Rect::from_min_max(area.min, egui::pos2(split, area.bottom()));
        let divider = egui::Rect::from_min_max(egui::pos2(split, area.top()), egui::pos2(split + DIVIDER_W, area.bottom()));
        let right = egui::Rect::from_min_max(egui::pos2(divider.right(), area.top()), area.max);
        let mut edits: Vec<(TaskId, Field, String)> = Vec::new();

        let body_h = (area.height() - header_h).max(0.0);
        if let Some(cursor) = self.sel.cursor
            && let Some(row) = self.order().iter().position(|id| *id == cursor)
        {
            self.sheet_y = keep_sheet_row_visible(self.sheet_y, row, body_h);
        }
        let y = self.sheet_y;
        let left_body = egui::Rect::from_min_max(egui::pos2(left.left(), left.top() + header_h), left.max);
        let mut pane = ui.new_child(egui::UiBuilder::new().max_rect(left_body));
        pane.set_clip_rect(left_body.intersect(ui.clip_rect()));
        let out = egui::ScrollArea::both()
            .id_salt("task-sheet")
            .auto_shrink([false, false])
            .vertical_scroll_offset(y)
            .show(&mut pane, |ui| self.task_table(ui, &mut edits));
        let table_y = out.state.offset.y;
        let (rows, height, table_top) = out.inner;
        let table_header = egui::Rect::from_min_size(left.min, egui::Vec2::new(left.width(), header_h));
        ui.painter().rect_filled(table_header, 0.0, Tokens::get(ui.ctx()).window);
        let mut table_header_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(table_header.translate(egui::Vec2::new(-out.state.offset.x, 0.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        table_header_ui.set_clip_rect(table_header.intersect(ui.clip_rect()));
        self.task_header(&mut table_header_ui);

        let scale = timescale::Scale::for_project(self.session.project.start, self.day_w);
        let finish = self.session.schedule.as_ref().map_or(self.session.project.start, |s| s.finish);
        // The chart reaches past the last deadline it can draw, too.
        let finish = self.session.project.tasks.iter().filter_map(|t| t.deadline).filter(|d| timescale::in_range(scale, *d)).fold(finish, Date::max);
        // At least as wide as its pane, so the shading reaches its right edge.
        let chart_w = timescale::chart_width(scale, finish, right.width());
        let right_body = egui::Rect::from_min_max(egui::pos2(right.left(), right.top() + header_h), right.max);
        let mut pane = ui.new_child(egui::UiBuilder::new().max_rect(right_body));
        pane.set_clip_rect(right_body.intersect(ui.clip_rect()));
        // Both panes are drawn from the same offset: a wheel or a scroll bar moves a pane only
        // after it has drawn, so the two stay level within the frame.
        let mut chart_scroll = egui::ScrollArea::both().id_salt("gantt-chart").auto_shrink([false, false]).vertical_scroll_offset(y);
        // Opened on the work, not on the project's first day, and then on whichever task is picked.
        let picked = self.sel.cursor;
        if self.sheet_shown != Some(picked) {
            let project = &self.session.project;
            let schedule = self.session.schedule.as_ref().ok();
            let id = egui::Id::new("sheet-chart-x");
            let at: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
            let offset = match (self.sheet_shown, picked, schedule) {
                (None, _, _) => Some(plan::initial_timeline_offset(project, schedule, self.today, scale, right.width())),
                (Some(_), Some(task), Some(schedule)) => plan::task_x_range(project, schedule, &Outline::of(project), task, scale)
                    .map(|range| plan::reveal_offset(range, at, right.width(), chart_w)),
                _ => None,
            };
            if let Some(offset) = offset {
                chart_scroll = chart_scroll.horizontal_scroll_offset(offset);
            }
            self.sheet_shown = Some(picked);
        }
        let out = chart_scroll.show(&mut pane, |ui| chart::show(ui, scale, chart_w, height, &self.session.project, &rows));
        ui.data_mut(|d| d.insert_temp(egui::Id::new("sheet-chart-x"), out.state.offset.x));
        #[cfg(test)]
        {
            self.pane_gap = out.inner - table_top;
        }
        let chart_header = egui::Rect::from_min_size(right.min, egui::Vec2::new(right.width(), header_h));
        ui.painter().rect_filled(chart_header, 0.0, Tokens::get(ui.ctx()).window);
        let mut chart_header_ui = ui.new_child(egui::UiBuilder::new().max_rect(chart_header.translate(egui::Vec2::new(-out.state.offset.x, 0.0))));
        chart_header_ui.set_clip_rect(chart_header.intersect(ui.clip_rect()));
        let header_min = chart_header_ui.min_rect().min;
        chart::header(&mut chart_header_ui, egui::Rect::from_min_size(header_min, egui::Vec2::new(chart_w, header_h)), scale);
        let _ = table_top;
        // Whichever pane moved leads the next frame, however little it moved.
        let y_next = if table_y != y { table_y } else { out.state.offset.y };
        if y_next != y {
            ui.ctx().request_repaint();
        }
        self.sheet_y = y_next;

        let r = ui.interact(divider, ui.id().with("divider"), Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ResizeHandle, true, tl!("Resize task sheet")));
        if r.hovered() || r.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if let Some(at) = r.interact_pointer_pos().filter(|_| r.dragged()) {
            self.table_w = Some((at.x - area.left() - DIVIDER_W / 2.0).clamp(0.0, widest));
        }
        if r.double_clicked() {
            self.table_w = None;
        }
        let t = Tokens::get(ui.ctx());
        let colour = if r.hovered() || r.dragged() { t.accent } else { t.border_strong };
        ui.painter().vline(divider.center().x, divider.y_range(), Stroke::new(1.0, colour));
        for (id, field, text) in edits {
            self.commit(id, field, text);
        }
        if std::mem::take(&mut self.down_after_edit) {
            self.sel.step(&self.order(), 1, false);
        }
        if let Some((id, field, mods, double)) = self.clicked.take() {
            // A click elsewhere ends an edit: commit it first.
            if let Some((eid, efield, text)) = self.editing.take_if(|(e, f, _)| (*e, Some(*f)) != (id, field)) {
                self.commit(eid, efield, text);
            }
            self.sel.click(id, &self.order(), mods.shift, mods.command);
            if let Some(f) = field {
                self.field = f;
                if double {
                    self.begin_edit(None);
                }
            }
        }
    }

    /// The fixed task-sheet heading. Its parent child is translated by the body horizontal
    /// offset, so column titles move with their columns while remaining above the row viewport.
    fn task_header(&mut self, ui: &mut egui::Ui) {
        let t = Tokens::get(ui.ctx());
        let header_h = timescale::TIER_H * 2.0;
        ui.add_sized([ID_W, header_h], egui::Label::new(RichText::new(tl!("ID")).strong()));
        ui.add_sized([IND_W, header_h], egui::Label::new(""));
        for &field in &shown_fields(&self.session.project.columns) {
            let (h, width) = field.column();
            if matches!(field, Field::Cost | Field::FixedCost) {
                let text = tl!(h);
                let (rect, r) = ui.allocate_exact_size(Vec2::new(width, header_h), Sense::hover());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text));
                let font = egui::TextStyle::Body.resolve(ui.style());
                ui.painter().with_clip_rect(rect).text(rect.right_center() - Vec2::new(4.0, 0.0), egui::Align2::RIGHT_CENTER, text, font, t.text);
            } else {
                ui.add_sized([width, header_h], egui::Label::new(RichText::new(tl!(h)).strong()));
            }
        }
    }

    /// The task sheet's grid. Returns where each of its rows landed, for the chart to draw
    /// level with them, and the grid's height.
    fn task_table(&mut self, ui: &mut egui::Ui, edits: &mut Vec<(TaskId, Field, String)>) -> (Vec<chart::Row>, f32, f32) {
        let order = self.order();
        let t = Tokens::get(ui.ctx());
        let picked: Vec<bool> = order.iter().map(|id| self.sel.is_selected(*id)).collect();
        let row_colour = move |row: usize, _: &egui::Style| match picked.get(row) {
            Some(true) => Some(t.row_selected),
            _ if row % 2 == 1 => Some(t.stripe),
            _ => None,
        };
        let mut rows: Vec<chart::Row> = Vec::with_capacity(order.len());
        let top = ui.cursor().top();
        let grid = egui::Grid::new("sheet").with_row_color(row_colour).min_row_height(ROW_H).min_col_width(0.0).show(ui, |ui| {
            let fields = shown_fields(&self.session.project.columns);
            let outline = Outline::of(&self.session.project);
            let progress = self.session.project.percent_complete_rollup();
            // Every row's cells, read in one pass over the project: what a CSV export writes too.
            let cells: Vec<Vec<(String, bool)>> = {
                let sheet = SheetText::new(&self.session.project, self.session.schedule.as_ref().ok());
                (0..order.len()).map(|i| fields.iter().map(|&f| shown_cell(&sheet, i, f)).collect()).collect()
            };
            let overallocated = self.session.usage().map(|u| u.overallocated_tasks()).unwrap_or_default();
            // The ID column is the row number; commands get Unique IDs.
            for (i, id) in order.iter().copied().enumerate() {
                let dates = self.session.schedule.as_ref().ok().and_then(|s| s.tasks.get(&id).copied());
                let summary = outline.is_summary(i);
                // By row, not by searching for the id: a long plan is drawn every frame.
                let (duration, deadline) = self.session.project.tasks.get(i).map_or((0, None), |t| (t.duration, t.deadline));
                let row_id = i.saturating_add(1).to_string();
                // Laid out as the other cells are, so the row number sits on their baseline.
                let r = ui
                    .horizontal(|ui| {
                        let (rect, r) = ui.allocate_exact_size(Vec2::new(ID_W, ROW_H), Sense::click());
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, &row_id, egui::TextStyle::Body.resolve(ui.style()), t.text);
                        r
                    })
                    .inner;
                r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &row_id));
                self.take_click(ui, &r, id, None);
                indicator(ui, dates, overallocated.contains(&id));
                let indent = (outline.level(i).saturating_sub(1).min(20) as f32) * INDENT_W;
                for (k, &field) in fields.iter().enumerate() {
                    let width = field.column().1;
                    let lead = if field == Field::Name { indent } else { 0.0 };
                    let (shown, editable) = cells.get(i).and_then(|r| r.get(k)).cloned().unwrap_or_default();
                    let inner = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(lead);
                        self.cell(ui, id, field, &shown, width - lead, editable)
                    });
                    if let Some(text) = inner.inner {
                        edits.push((id, field, text));
                    }
                }
                let shape = match (summary, duration) {
                    (true, _) => Bar::Summary,
                    (false, 0) => Bar::Milestone,
                    (false, _) => Bar::Task,
                };
                let fill = match (self.sel.is_selected(id), (i + 1) % 2) {
                    (true, _) => Some(t.row_selected),
                    (false, 1) => Some(t.stripe),
                    _ => None,
                };
                rows.push(chart::Row {
                    id,
                    top: r.rect.center().y - top - ROW_H / 2.0,
                    height: ROW_H,
                    fill,
                    dates,
                    shape,
                    deadline,
                    names: self.session.project.resource_names(id),
                    progress: progress.get(&id).copied().unwrap_or(0),
                });
                ui.end_row();
            }
        });
        (rows, grid.response.rect.bottom() - top, top)
    }

    /// Notes a click on a cell, for the sheet to act on once it's drawn. Cells never keep egui's
    /// keyboard focus, so the arrows, Enter and Space stay the sheet's.
    fn take_click(&mut self, ui: &egui::Ui, r: &egui::Response, id: TaskId, field: Option<Field>) {
        if r.has_focus() {
            r.surrender_focus();
        }
        if r.clicked() || r.double_clicked() {
            self.clicked = Some((id, field, ui.input(|i| i.modifiers), r.double_clicked()));
        }
    }

    /// A cell: its text, outlined when it has the focus; an editor while it's being edited, which
    /// returns the new text once when editing ends (Escape cancels).
    fn cell(&mut self, ui: &mut egui::Ui, id: TaskId, field: Field, value: &str, width: f32, editable: bool) -> Option<String> {
        if let Some((_, _, text)) = self.editing.as_mut().filter(|(i, f, _)| *i == id && *f == field) {
            // `min_size`: a grid cell offers only last frame's column width, which `desired_width` would shrink to.
            let r = ui.add(egui::TextEdit::singleline(text).desired_width(width).min_size(Vec2::new(width, 0.0)));
            let text = text.clone();
            if std::mem::take(&mut self.focus_editor) {
                r.request_focus();
                return None;
            }
            let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
            if enter || escape || r.lost_focus() || !r.has_focus() {
                self.editing = None;
                r.surrender_focus();
                self.down_after_edit = enter;
                return (!escape).then_some(text);
            }
            return None;
        }
        let (rect, r) = ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, value));
        let t = Tokens::get(ui.ctx());
        let colour = if editable { t.text } else { t.text_dim };
        let font = egui::TextStyle::Body.resolve(ui.style());
        // Amounts sit on the right, so their digits line up.
        let painter = ui.painter().with_clip_rect(rect);
        if matches!(field, Field::Cost | Field::FixedCost) {
            painter.text(rect.right_center() - Vec2::new(4.0, 0.0), egui::Align2::RIGHT_CENTER, value, font, colour);
        } else {
            painter.text(rect.left_center() + Vec2::new(4.0, 0.0), egui::Align2::LEFT_CENTER, value, font, colour);
        }
        if self.sel.cursor == Some(id) && self.field == field {
            ui.painter().rect_stroke(rect.shrink(1.0), 2.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
        }
        let r = match field {
            Field::Work => r.on_hover_text(assign::work_lines(&self.session.project, id)),
            Field::Cost => r.on_hover_text(assign::cost_lines(&self.session.project, id)),
            Field::Type | Field::EffortDriven if !editable => {
                r.on_hover_text(tl!("A summary task is scheduled as Fixed Duration and is never effort-driven"))
            }
            Field::LevelingDelay if !editable => r.on_hover_text(tl!("Levelling delays a summary task's subtasks, never the summary")),
            _ if !editable => r.on_hover_text(tl!("A summary task's duration is rolled up from its subtasks")),
            _ => r,
        };
        self.take_click(ui, &r, id, Some(field));
        None
    }
}

/// The indicator cell, drawn in code, left to right: a warning triangle when a constraint
/// overrides one of the task's links, else a round "!" badge when the task finishes after its
/// deadline; then a red person when one of its resources is overallocated while working on it.
/// The tooltip names every indicator that applies.
fn indicator(ui: &mut egui::Ui, dates: Option<projectcraft_engine::model::TaskDates>, overallocated: bool) {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(IND_W, ROW_H), Sense::hover());
    let conflict = dates.is_some_and(|d| d.constraint_conflict);
    let missed = dates.is_some_and(|d| d.deadline_missed);
    if !(conflict || missed || overallocated) {
        return;
    }
    let t = Tokens::get(ui.ctx());
    let r = ROW_H * 0.34;
    let slot = IND_W / 2.0;
    let mut c = egui::pos2(rect.left() + slot / 2.0, rect.center().y);
    let p = ui.painter();
    let mut tips = Vec::new();
    if conflict {
        p.add(egui::Shape::convex_polygon(
            vec![c + Vec2::new(0.0, -r), c + Vec2::new(r, r * 0.8), c + Vec2::new(-r, r * 0.8)],
            t.warning,
            Stroke::NONE,
        ));
        p.text(c + Vec2::new(0.0, r * 0.2), egui::Align2::CENTER_CENTER, "!", egui::FontId::proportional(ROW_H * 0.42), t.surface);
        tips.push(tl!("Constraint conflict: a link can't be honoured, so this task keeps its constraint date and has negative slack."));
        c.x += slot;
    } else if missed {
        p.circle_filled(c, r * 0.85, t.deadline_missed);
        p.text(c, egui::Align2::CENTER_CENTER, "!", egui::FontId::proportional(ROW_H * 0.42), t.surface);
        c.x += slot;
    }
    if missed {
        tips.push(tl!("Missed deadline: this task finishes after its deadline, so it has negative slack."));
    }
    if overallocated {
        person(p, c, r, &t);
        tips.push(tl!("Overallocated: a resource on this task has more work than its Max Units allow on a day it works on it."));
    }
    response.on_hover_text(tips.join("\n"));
}

/// A person, drawn in code in the overallocated colour: a round head over rounded shoulders, `r`
/// tall either side of `c`.
fn person(p: &egui::Painter, c: egui::Pos2, r: f32, t: &Tokens) {
    let colour = t.overallocated;
    p.circle_filled(c + Vec2::new(0.0, -r * 0.45), r * 0.4, colour);
    // The shoulders: the top half of a flattened circle.
    let (centre, radius) = (c + Vec2::new(0.0, r), r * 0.8);
    let points: Vec<egui::Pos2> = (0..=12)
        .map(|k| {
            let a = std::f32::consts::PI * (1.0 + k as f32 / 12.0);
            centre + Vec2::new(a.cos() * radius, a.sin() * radius * 0.9)
        })
        .collect();
    p.add(egui::Shape::convex_polygon(points, colour, Stroke::NONE));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Colours live in `theme.rs` only: every other source file takes them from `Tokens`.
    #[test]
    fn no_colours_outside_the_token_set() {
        for (file, src) in [
            ("lib.rs", include_str!("lib.rs")),
            ("i18n.rs", include_str!("i18n.rs")),
            ("files.rs", include_str!("files.rs")),
            ("recovery.rs", include_str!("recovery.rs")),
            ("timescale.rs", include_str!("timescale.rs")),
            ("selection.rs", include_str!("selection.rs")),
            ("resource_sheet.rs", include_str!("resource_sheet.rs")),
            ("resource_usage.rs", include_str!("resource_usage.rs")),
            ("options.rs", include_str!("options.rs")),
            ("assign.rs", include_str!("assign.rs")),
            ("chart.rs", include_str!("chart.rs")),
        ] {
            let code = src.split("#[cfg(test)]").next().unwrap_or(src);
            for needle in ["Color32", "Colour::", "from_rgb", "from_gray", "from_black_alpha", "from_white_alpha"] {
                assert!(!code.contains(needle), "{file} names a colour ({needle}); add a token in theme.rs");
            }
        }
    }

    /// The Change Working Time dialog changes the calendar only through commands: ticking a
    /// weekday, adding and removing an exception are each one undo step; unticking the last
    /// working weekday is refused, says why, and leaves the dialog open.
    #[test]
    fn change_working_time_edits_the_calendar_through_commands() {
        use egui_kittest::kittest::Queryable;
        let mut app = App::new(projectcraft_engine::sample(), None);
        app.open_change_working_time();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        h.get_by_label("Sat").click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.calendar.working, [true, true, true, true, true, true, false]);

        h.get_by_label("Date").focus();
        h.run_steps(1);
        h.get_by_label("Date").type_text("2026-11-04");
        h.run_steps(2);
        h.get_by_label("Add Exception").click();
        h.run_steps(3);
        let d = Date::from_ymd(2026, 11, 4).unwrap();
        assert_eq!(h.state().session.project.calendar.exceptions.get(&d), Some(&false));
        h.get_by_label("Remove").click();
        h.run_steps(3);
        assert!(h.state().session.project.calendar.exceptions.is_empty());

        h.state_mut().session.run("calendar.setWorking", &json!({"weekdays": ["Mon"]})).unwrap();
        h.run_steps(2);
        let before = h.state().session.project.clone();
        h.get_by_label("Mon").click();
        h.run_steps(3);
        assert_eq!(h.state().session.project, before);
        assert!(h.state().status.contains("at least one working weekday"), "{}", h.state().status);
        assert!(h.state().working_time.is_some());
        h.get_by_label("Close").click();
        h.run_steps(2);
        assert!(h.state().working_time.is_none());
    }

    /// The calendar picker: a work resource's own calendar is edited through the same commands,
    /// naming the resource; the project calendar is left as it was, and the resource's tasks move.
    #[test]
    fn change_working_time_picks_a_resource_calendar() {
        use egui_kittest::kittest::Queryable;
        use projectcraft_engine::model::ResourceId;
        let priya = ResourceId(1);
        let mut app = App::new(projectcraft_engine::sample(), None);
        app.open_change_working_time();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        let project_calendar = h.state().session.project.calendar.clone();
        h.get_by_label("For calendar").click();
        h.run_steps(3);
        assert!(h.query_by_label("Packing boxes").is_none() && h.query_by_label("Travel").is_none(), "only work resources have calendars");
        // The sheet behind shows her name too; the list is drawn last, on top.
        h.query_all_by_label("Priya Shah").last().unwrap().click();
        h.run_steps(3);
        assert_eq!(h.state().working_time.as_ref().unwrap().resource, Some(priya));
        assert!(h.query_by_label("Based on the project calendar: only what differs is its own.").is_some());
        // Fridays off for Priya alone.
        h.get_by_label("Fri").click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.resource_calendar(priya).unwrap().working, [true, true, true, true, false, false, false]);
        assert_eq!(h.state().session.project.calendar, project_calendar);
        // Saturdays too, though the project doesn't work them: worked, with no note saying otherwise.
        h.get_by_label("Sat").click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.resource_calendar(priya).unwrap().working, [true, true, true, true, false, true, false]);
        assert!(h.query_by_label("Not worked: the project calendar doesn't work then").is_none());
        h.get_by_label("Sat").click();
        h.run_steps(3);
        // Leave on Tuesday 3 November: Agree the brief (Priya, 2 days from Monday) finishes Wednesday.
        let finish = |h: &Harness<'static, App>| h.state().session.schedule.as_ref().unwrap().tasks[&TaskId(1)].finish;
        assert_eq!(finish(&h), Date::from_ymd(2026, 11, 3).unwrap());
        h.get_by_label("Date").focus();
        h.run_steps(1);
        h.get_by_label("Date").type_text("2026-11-03");
        h.run_steps(2);
        h.get_by_label("Add Exception").click();
        h.run_steps(3);
        assert_eq!(finish(&h), Date::from_ymd(2026, 11, 4).unwrap());
        assert!(h.state().session.project.calendar.exceptions.is_empty(), "the project calendar has none");
        // Friday back to the project's times, and the leave removed.
        h.state_mut().working_time.as_mut().unwrap().day = 4;
        h.run_steps(3);
        h.get_by_label("Use Project Times").click();
        h.run_steps(3);
        h.get_by_label("Remove").click();
        h.run_steps(3);
        assert!(h.state().session.project.resource(priya).unwrap().calendar.is_empty());
        assert_eq!(finish(&h), Date::from_ymd(2026, 11, 3).unwrap());
        // Undo, step by step, back to where it started; back on the project calendar, no Use
        // Project Times.
        while h.state().session.can_undo() {
            h.state_mut().session.run("edit.undo", &json!({})).unwrap();
        }
        h.state_mut().working_time.as_mut().unwrap().resource = None;
        h.run_steps(3);
        assert!(h.query_by_label("Use Project Times").is_none());
    }

    /// A file whose resource has no working weekday left (the commands refuse that) opens with
    /// that resource on the project calendar, and the status line says so, by name.
    #[test]
    fn a_resource_on_the_project_calendar_is_named_on_open() {
        let mut s = projectcraft_engine::sample();
        for day in ["Tue", "Wed", "Thu", "Fri"] {
            s.run("calendar.setWorkingTimes", &json!({"weekday": day, "times": [], "resource": 1})).unwrap();
        }
        assert!(calendar_notice(&s.project).is_none());
        let mut v: Value = serde_json::from_str(&s.save_json().unwrap()).unwrap();
        v["calendar"]["times"] = json!([[], [{"from": 480, "to": 1020}], [{"from": 480, "to": 1020}], [], [], [], []]);
        let opened = Session::load_json(&v.to_string()).unwrap();
        assert!(opened.schedule.is_ok());
        let app = App::new(opened, None);
        assert_eq!(app.status, "Priya Shah: no working weekday on their own calendar, so scheduled on the project calendar");
    }

    /// Working times are edited as from/to rows: Apply sets the weekday's times in one command;
    /// times that aren't H:MM, run backwards or overlap are refused with a message and change
    /// nothing. A working exception takes its own hours.
    #[test]
    fn change_working_time_edits_working_times_and_exception_hours() {
        use egui_kittest::kittest::Queryable;
        use projectcraft_engine::model::parse_working_time;
        let mut app = App::new(projectcraft_engine::sample(), None);
        app.open_change_working_time();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        // Monday shows the default rows.
        let form = h.state().working_time.as_ref().unwrap();
        assert_eq!(form.rows, vec![("8:00".into(), "12:00".into()), ("13:00".into(), "17:00".into())]);
        // A short Monday: delete the afternoon, apply.
        h.get_all_by_label("Delete").nth(1).unwrap().click();
        h.run_steps(2);
        h.get_by_label("Apply").click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.calendar.weekday_times(0), &[parse_working_time("8:00-12:00").unwrap()]);
        assert!(h.state().session.can_undo());
        // Typed nonsense and overlaps are refused with a message; the calendar is unchanged.
        for rows in [
            vec![("8".into(), "noon".into())],
            vec![("13:00".into(), "9:00".into())],
            vec![("8:00".into(), "13:00".into()), ("12:00".into(), "17:00".into())],
        ] {
            let before = h.state().session.project.clone();
            h.state_mut().working_time.as_mut().unwrap().rows = rows;
            h.get_by_label("Apply").click();
            h.run_steps(3);
            assert_eq!(h.state().session.project, before);
            assert!(!h.state().status.is_empty());
        }
        // A worked Saturday, 9:00–13:00.
        h.get_by_label("Date").focus();
        h.run_steps(1);
        h.get_by_label("Date").type_text("2026-11-07");
        h.get_by_label("Working").click();
        h.run_steps(2);
        let form = h.state_mut().working_time.as_mut().unwrap();
        (form.from, form.to) = ("9:00".into(), "13:00".into());
        h.get_by_label("Add Exception").click();
        h.run_steps(3);
        let sat = Date::from_ymd(2026, 11, 7).unwrap();
        assert_eq!(h.state().session.project.calendar.times_on(sat), &[parse_working_time("9:00-13:00").unwrap()], "{}", h.state().status);
        h.get_by_label("9:00–13:00");
    }

    /// Zoom is view state: Ctrl+= and Ctrl+- and the View menu change the timescale, never the
    /// project or its undo history.
    #[test]
    /// Resource Usage lists each resource with its assignments; an overallocated one's days over
    /// Max Units are red. Its timescale zooms on its own, leaving the Gantt Chart's alone, and
    /// at Weeks a week's cell adds up its days. Showing it changes nothing.
    fn resource_usage_shows_work_on_its_own_timescale() {
        use egui_kittest::kittest::Queryable;
        let app = App::new(projectcraft_engine::sample(), None);
        let before = app.session.project.clone();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(2);
        for label in ["View", "Resource Usage"] {
            h.get_by_label(label).click();
            h.run_steps(3);
        }
        assert_eq!(h.state().view, View::ResourceUsage);
        assert!(h.query_by_label("Network cabling").is_some(), "Tom Okafor's assignment is listed");
        assert!(h.state().session.usage().unwrap().is_overallocated(ResourceId(1)));
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Minus);
        h.run_steps(2);
        assert_eq!(h.state().usage_day_w, timescale::zoom_out(resource_usage::day_w(timescale::Preset::Days)));
        assert_eq!(h.state().day_w, timescale::Preset::Days.day_w(), "the Gantt Chart's zoom is its own");
        h.get_by_label("View").click();
        h.run_steps(2);
        h.get_by_label("Weeks").click();
        h.run_steps(3);
        assert_eq!(timescale::Preset::of(h.state().usage_day_w), timescale::Preset::Weeks);
        assert_eq!(h.state().session.project, before);
    }

    #[test]
    fn zoom_and_timescale_presets_are_view_state() {
        use egui_kittest::kittest::Queryable;
        let app = App::new(projectcraft_engine::sample(), None);
        let before = app.session.project.clone();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(2);
        assert_eq!(h.state().day_w, timescale::Preset::Days.day_w());
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Equals);
        h.run_steps(2);
        assert_eq!(h.state().day_w, timescale::zoom_in(timescale::Preset::Days.day_w()));
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Minus);
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Minus);
        h.run_steps(2);
        assert_eq!(h.state().day_w, timescale::zoom_out(timescale::Preset::Days.day_w()));
        h.get_by_label("View").click();
        h.run_steps(2);
        h.get_by_label("Months").click();
        h.run_steps(2);
        assert_eq!(timescale::Preset::of(h.state().day_w), timescale::Preset::Months);
        assert_eq!(h.state().session.project, before);
        assert!(!h.state().session.can_undo());
    }

    /// Worked example 15 (sheet side): a typed Start sets SNET, a typed Finish FNET. The
    /// scheduling side is `crates/engine/tests/constraints.rs`.
    #[test]
    fn typing_a_start_or_finish_issues_snet_or_fnet() {
        let mut s = projectcraft_engine::sample();
        let (cmd, params) = typed_date(Field::Start, TaskId(5), " 2026-12-07 ").unwrap();
        assert_eq!(params, json!({"id": 5, "type": "SNET", "date": "2026-12-07"}));
        s.run(cmd, &params).unwrap();
        assert_eq!(s.schedule.as_ref().unwrap().tasks[&TaskId(5)].start.to_string(), "2026-12-07");
        let (_, params) = typed_date(Field::Finish, TaskId(5), "2026-12-18").unwrap();
        assert_eq!(params["type"], "FNET");
        assert!(typed_date(Field::Name, TaskId(5), "x").is_none());
        assert!(s.run(cmd, &typed_date(Field::Start, TaskId(5), "next week").unwrap().1).is_err());
    }

    /// Dates may be typed day first with dots; a start before the project's says why it stays.
    #[test]
    fn dotted_dates_are_read_and_a_held_start_says_why() {
        for (typed, read) in
            [("16.12.2026", "2026-12-16"), (" 1.2.2027 ", "2027-02-01"), ("2026-12-16", "2026-12-16"), ("1.2", "1.2"), ("a.b.cccc", "a.b.cccc")]
        {
            assert_eq!(iso_date(typed), read);
        }
        let mut app = App::new(projectcraft_engine::sample(), None);
        app.commit(TaskId(1), Field::Start, "10.11.2026".into());
        assert_eq!(app.session.schedule.as_ref().unwrap().tasks[&TaskId(1)].start.to_string(), "2026-11-10");
        assert!(app.status().is_empty(), "{}", app.status());
        app.commit(TaskId(1), Field::Start, "20.10.2026".into());
        assert!(app.status().contains("Project › Options"), "{}", app.status());
    }

    /// A typed Deadline sets it; clearing the cell clears it. Nothing moves either way.
    #[test]
    fn typing_a_deadline_sets_or_clears_it() {
        let mut s = projectcraft_engine::sample();
        let before = s.schedule.as_ref().unwrap().tasks[&TaskId(4)];
        let (cmd, params) = typed_date(Field::Deadline, TaskId(4), " 2026-11-13 ").unwrap();
        assert_eq!((cmd, &params), ("task.setDeadline", &json!({"id": 4, "date": "2026-11-13"})));
        s.run(cmd, &params).unwrap();
        let after = s.schedule.as_ref().unwrap().tasks[&TaskId(4)];
        assert!(after.deadline_missed);
        assert_eq!((after.start, after.finish), (before.start, before.finish));
        let (cmd, params) = typed_date(Field::Deadline, TaskId(4), "  ").unwrap();
        assert_eq!(params, json!({"id": 4}));
        s.run(cmd, &params).unwrap();
        assert_eq!(s.project.task(TaskId(4)).unwrap().deadline, None);
    }

    /// Alt+Shift+→ / ← indent or outdent the selected rows; with none selected the keys do nothing.
    #[test]
    fn alt_shift_arrows_indent_and_outdent_the_selected_rows() {
        let ids = [TaskId(3), TaskId(4)];
        assert_eq!(outline_key(&ids, true, false), Some(("task.indent", json!({"ids": [3, 4]}))));
        assert_eq!(outline_key(&ids[..1], false, true), Some(("task.outdent", json!({"ids": [3]}))));
        assert_eq!(outline_key(&[], true, false), None);
        assert_eq!(outline_key(&ids, false, false), None);
        assert_eq!(outline_key(&ids, true, true), None);
    }

    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn sheet(session: Session) -> Harness<'static, App> {
        let mut app = App::new(session, None);
        // Most tests click the sheet's far columns: give it all the room the chart leaves.
        app.table_w = Some(f32::MAX);
        let mut h = Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        h
    }

    fn click(h: &mut Harness<'static, App>, label: &str, mods: Modifiers) {
        h.get_by_label(label).click_modifiers(mods);
        h.run_steps(3);
    }

    fn key(h: &mut Harness<'static, App>, mods: Modifiers, k: Key) {
        h.key_press_modifiers(mods, k);
        h.run_steps(3);
    }

    fn typed(h: &mut Harness<'static, App>, text: &str) {
        h.event(egui::Event::Text(text.into()));
        h.run_steps(3);
    }

    fn order(h: &Harness<'static, App>) -> Vec<u32> {
        h.state().order().iter().map(|t| t.0).collect()
    }

    fn picked(h: &Harness<'static, App>) -> Vec<u32> {
        let app = h.state();
        app.sel.ids(&app.order()).iter().map(|t| t.0).collect()
    }

    /// The divider drags, stays within the window, and a double click puts it back; the sheet and
    /// the chart scroll down together, whichever of the two the wheel is over.
    #[test]
    fn the_divider_drags_and_both_panes_scroll_together() {
        let mut session = projectcraft_engine::sample();
        for _ in 0..60 {
            session.run("task.add", &json!({"name": "More", "duration": 1})).unwrap();
        }
        let mut h = Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(session, None));
        h.run_steps(3);
        let at = h.get_by_label("Resize task sheet").rect().center();
        for (to, expect) in [(400.0, 400.0), (-500.0, MIN_PANE_W), (5000.0, 1280.0)] {
            let from = h.get_by_label("Resize task sheet").rect().center();
            h.drag_at(from);
            h.run_steps(2);
            h.hover_at(egui::pos2(to, at.y));
            h.run_steps(2);
            h.drop_at(egui::pos2(to, at.y));
            h.run_steps(3);
            let x = h.get_by_label("Resize task sheet").rect().center().x;
            assert!(if expect == 1280.0 { x > 900.0 && x < 1280.0 - MIN_PANE_W } else { (x - expect).abs() < 20.0 }, "{to} -> {x}");
        }
        h.state_mut().table_w = None;
        h.run_steps(3);
        for over in [egui::pos2(200.0, 400.0), egui::pos2(1000.0, 400.0)] {
            let before = h.state().sheet_y;
            h.hover_at(over);
            h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -200.0),
                phase: egui::TouchPhase::Move,
                modifiers: Modifiers::NONE,
            });
            h.run_steps(60);
            let after = h.state().sheet_y;
            assert!(after > before + 100.0, "wheel over {over:?}: {before} -> {after}");
            // And it stays there: the other pane doesn't pull it back.
            h.run_steps(10);
            assert!((h.state().sheet_y - after).abs() < 1.0);
        }
    }

    /// A trackpad's small steps scroll too, and the two panes are level in every frame, whichever
    /// one the wheel is over.
    #[test]
    fn small_scroll_steps_count_and_the_panes_stay_level() {
        let mut session = projectcraft_engine::sample();
        for _ in 0..60 {
            session.run("task.add", &json!({"name": "More", "duration": 1})).unwrap();
        }
        let mut h = Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(session, None));
        h.run_steps(3);
        for over in [egui::pos2(200.0, 400.0), egui::pos2(1000.0, 400.0)] {
            let before = h.state().sheet_y;
            h.hover_at(over);
            for delta in [-0.4; 40].into_iter().chain([-7.0; 10]) {
                h.event(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, delta),
                    phase: egui::TouchPhase::Move,
                    modifiers: Modifiers::NONE,
                });
                h.step();
                assert!(h.state().pane_gap.abs() < 0.6, "over {over:?}: {}", h.state().pane_gap);
            }
            h.run_steps(30);
            let moved = h.state().sheet_y - before;
            assert!(moved > 60.0, "over {over:?}: {moved}");
        }
    }

    #[test]
    fn keyboard_navigation_keeps_the_selected_row_out_from_under_the_fixed_header() {
        let viewport = 100.0;
        assert_eq!(keep_sheet_row_visible(44.0, 1, viewport), 22.0);
        assert_eq!(keep_sheet_row_visible(44.0, 0, viewport), 0.0);
        assert_eq!(keep_sheet_row_visible(44.0, 6, viewport), 54.0);
    }

    #[test]
    fn click_shift_click_ctrl_click_and_delete_the_selection() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Survey the new floor", Modifiers::NONE);
        assert_eq!(picked(&h), [2]);
        click(&mut h, "Network cabling", Modifiers::SHIFT);
        assert_eq!(picked(&h), [2, 3, 4, 5]);
        click(&mut h, "Order furniture", Modifiers::COMMAND);
        assert_eq!(picked(&h), [2, 4, 5]);
        key(&mut h, Modifiers::NONE, Key::Delete);
        assert_eq!(order(&h), [1, 3, 6, 7, 8]);
        // The focus stays on row 2, now Order furniture.
        assert_eq!(picked(&h), [3]);
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(order(&h), [1, 2, 3, 4, 5, 6, 7, 8], "one undo step brings all three back");
    }

    #[test]
    fn arrows_move_the_focus_and_shift_extends_the_selection() {
        let mut h = sheet(projectcraft_engine::sample());
        key(&mut h, Modifiers::NONE, Key::ArrowDown);
        assert_eq!(picked(&h), [1], "no focus yet: the first row");
        key(&mut h, Modifiers::NONE, Key::ArrowDown);
        key(&mut h, Modifiers::SHIFT, Key::ArrowDown);
        key(&mut h, Modifiers::SHIFT, Key::ArrowDown);
        assert_eq!(picked(&h), [2, 3, 4]);
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        assert_eq!(picked(&h), [3]);
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        assert_eq!(h.state().field, Field::Start);
        key(&mut h, Modifiers::NONE, Key::ArrowLeft);
        assert_eq!(h.state().field, Field::Work);
        key(&mut h, Modifiers::NONE, Key::F2);
        assert!(h.state().editing.is_some(), "the work is typed into");
        key(&mut h, Modifiers::NONE, Key::Escape);
        assert!(h.state().editing.is_none());
        assert!(!h.state().session.can_undo(), "moving about changes nothing");
    }

    #[test]
    fn the_deadline_column_is_reached_by_the_arrows_and_typed_into() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Order furniture", Modifiers::NONE);
        for _ in 0..9 {
            key(&mut h, Modifiers::NONE, Key::ArrowRight);
        }
        assert_eq!(h.state().field, Field::Deadline);
        typed(&mut h, "2026-11-13");
        key(&mut h, Modifiers::NONE, Key::Enter);
        let d = h.state().session.project.task(TaskId(3)).unwrap().deadline;
        assert_eq!(d.map(|d| d.to_string()).as_deref(), Some("2026-11-13"));
        assert_eq!(picked(&h), [4]);
    }

    /// Fixed Cost is typed in the project currency; Cost is read-only and adds it to the
    /// assignments' costs; the status bar shows the project total.
    #[test]
    fn fixed_cost_is_typed_and_cost_rolls_it_up() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Furniture delivered", Modifiers::NONE);
        for _ in 0..7 {
            key(&mut h, Modifiers::NONE, Key::ArrowRight);
        }
        assert_eq!(h.state().field, Field::Cost);
        assert_eq!(h.state().cell_text(TaskId(4), Field::Cost), None, "the cost is read-only");
        key(&mut h, Modifiers::NONE, Key::F2);
        assert!(h.state().editing.is_none());
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        typed(&mut h, "£1,099.50");
        key(&mut h, Modifiers::NONE, Key::Enter);
        let p = &h.state().session.project;
        assert_eq!(p.task(TaskId(4)).unwrap().fixed_cost, 109_950);
        assert_eq!(p.cost_by_task()[&TaskId(4)], 109_950);
        assert_eq!(h.state().cell_text(TaskId(4), Field::FixedCost).as_deref(), Some("£1,099.50"));
        assert_eq!(assign::cost_lines(p, TaskId(4)), "Fixed cost: £1,099.50");
        assert_eq!(assign::cost_lines(p, TaskId(7)), "Removals crew: £1,062.00\nPriya Shah: £360.00\nTravel: £150.00\nTotal: £1,572.00");
        assert_eq!(assign::cost_lines(p, TaskId(8)), "No costs");
        assert!(h.query_all_by_label_contains("Cost £13,467.50").next().is_some(), "the project total in the status bar");
        // Back up to task 4 and type something that isn't money: nothing changes, the status says why.
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        let before = h.state().session.project.clone();
        typed(&mut h, "-5");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project, before);
        assert!(h.state().status.contains("not an amount of money"), "{}", h.state().status);
    }

    /// Type and Effort Driven are typed into like any cell (the start of a name will do), and
    /// typed Work, in hours, is shared as the task type says: Agree the brief, made Fixed Work,
    /// takes 3 days for 24 hours of Priya's time at 100%. A summary's are not its own.
    #[test]
    fn type_effort_driven_and_work_are_typed_into_the_sheet() {
        use projectcraft_engine::model::TaskType;
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        click(&mut h, "Agree the brief", Modifiers::NONE);
        for _ in 0..12 {
            key(&mut h, Modifiers::NONE, Key::ArrowRight);
        }
        assert_eq!(h.state().field, Field::EffortDriven, "the last column, and no further");
        assert_eq!(h.state().cell_text(TaskId(1), Field::EffortDriven).as_deref(), Some("No"));
        typed(&mut h, "y");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert!(h.state().session.project.task(TaskId(1)).unwrap().effort_driven);
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        key(&mut h, Modifiers::NONE, Key::ArrowLeft);
        typed(&mut h, "fixed work");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.task(TaskId(1)).unwrap().task_type, TaskType::FixedWork);
        assert_eq!(h.state().cell_text(TaskId(1), Field::Type).as_deref(), Some("Fixed Work"));
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        for _ in 0..8 {
            key(&mut h, Modifiers::NONE, Key::ArrowLeft);
        }
        assert_eq!(h.state().field, Field::Work);
        assert_eq!(h.state().cell_text(TaskId(1), Field::Work).as_deref(), Some("16h"));
        typed(&mut h, "24");
        key(&mut h, Modifiers::NONE, Key::Enter);
        let p = &h.state().session.project;
        assert_eq!((p.task_work(TaskId(1)), p.task(TaskId(1)).unwrap().duration), (24 * 60, 3 * 480));
        // Text that doesn't read says why and changes nothing.
        let after = h.state().session.project.clone();
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        for (field, bad, why) in [(Field::Type, "Fixed Cost", "Type Fixed Units"), (Field::EffortDriven, "maybe", "Type Yes or No")] {
            h.state_mut().field = field;
            typed(&mut h, bad);
            key(&mut h, Modifiers::NONE, Key::Enter);
            assert!(h.state().status.contains(why), "{}", h.state().status);
            assert_eq!(h.state().session.project, after);
            key(&mut h, Modifiers::NONE, Key::ArrowUp);
        }
        // A summary's type, effort-driven setting and work can't be typed.
        for _ in 0..2 {
            h.state_mut().session.run("task.add", &json!({})).unwrap();
        }
        h.state_mut().session.run("task.indent", &json!({"ids": [10]})).unwrap();
        for field in [Field::Type, Field::EffortDriven, Field::Work] {
            assert_eq!(h.state().cell_text(TaskId(9), field), None);
        }
        while h.state().session.can_undo() {
            h.state_mut().session.run("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(h.state().session.project, before);
    }

    #[test]
    fn f2_or_typing_edits_the_focused_cell_enter_commits_and_moves_down_escape_cancels() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Agree the brief", Modifiers::NONE);
        key(&mut h, Modifiers::NONE, Key::F2);
        assert!(h.state().editing.is_some());
        typed(&mut h, " today");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.tasks[0].name, "Agree the brief today");
        assert_eq!(picked(&h), [2], "Enter moves down");
        // Typing replaces the cell's text.
        typed(&mut h, "Survey");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.tasks[1].name, "Survey");
        assert_eq!(picked(&h), [3]);
        typed(&mut h, "Nothing");
        key(&mut h, Modifiers::NONE, Key::Escape);
        assert!(h.state().editing.is_none());
        assert_eq!(h.state().session.project.tasks[2].name, "Order furniture");
        assert_eq!(picked(&h), [3]);
        // The Duration column.
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        typed(&mut h, "2w");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.tasks[2].duration, 10 * 480, "ten 8-hour days, in working minutes");
        assert_eq!(h.state().cell_text(TaskId(3), Field::Duration).as_deref(), Some("2w"), "shown in the unit typed");
        // Part-day durations and lags keep their unit.
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        typed(&mut h, "1.5d");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.tasks[2].duration, 720);
        assert_eq!(h.state().cell_text(TaskId(3), Field::Duration).as_deref(), Some("1.5d"));
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        typed(&mut h, "4h");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().cell_text(TaskId(3), Field::Duration).as_deref(), Some("4h"));
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        typed(&mut h, "3ed");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert!(h.state().status.contains("elapsed durations aren't supported yet"), "{}", h.state().status);
        assert_eq!(h.state().cell_text(TaskId(3), Field::Duration).as_deref(), Some("4h"));
        // Enter alone moves down too.
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(picked(&h), [5]);
    }

    #[test]
    fn insert_puts_a_task_above_the_focused_row() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Network cabling", Modifiers::NONE);
        key(&mut h, Modifiers::NONE, Key::Insert);
        assert_eq!(order(&h), [1, 2, 3, 4, 9, 5, 6, 7, 8]);
        assert_eq!(picked(&h), [9], "the new task takes the focus");
        assert_eq!(h.state().field, Field::Name);
        typed(&mut h, "Book the lift");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.tasks[4].name, "Book the lift");
    }

    #[test]
    fn alt_shift_arrows_indent_the_selection() {
        let mut s = Session::new(projectcraft_engine::model::Project::new("t", Date::EPOCH));
        for n in ["Phase", "A", "B"] {
            s.run("task.add", &json!({"name": n})).unwrap();
        }
        let mut h = sheet(s);
        click(&mut h, "A", Modifiers::NONE);
        click(&mut h, "B", Modifiers::SHIFT);
        key(&mut h, Modifiers::ALT | Modifiers::SHIFT, Key::ArrowRight);
        let levels: Vec<u32> = h.state().session.project.tasks.iter().map(|t| t.outline_level).collect();
        assert_eq!(levels, [1, 2, 2]);
        key(&mut h, Modifiers::ALT | Modifiers::SHIFT, Key::ArrowLeft);
        let levels: Vec<u32> = h.state().session.project.tasks.iter().map(|t| t.outline_level).collect();
        assert_eq!(levels, [1, 1, 1]);
        assert_eq!(picked(&h), [2, 3], "the selection stays");
    }

    fn resource_ids(h: &Harness<'static, App>) -> Vec<u32> {
        h.state().session.project.resources.iter().map(|r| r.id.0).collect()
    }

    /// The Resource Sheet, from the View menu, edits like the task sheet: typing into the focused
    /// cell, Enter to commit and move down, Tab across, Insert and Delete; each change one undo
    /// step. Switching views changes nothing in the project.
    #[test]
    fn the_resource_sheet_edits_resources_through_commands() {
        use projectcraft_engine::model::ResourceId;
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        click(&mut h, "View", Modifiers::NONE);
        click(&mut h, "Resource Sheet", Modifiers::NONE);
        assert_eq!(h.state().view, View::ResourceSheet);
        assert_eq!(h.state().session.project, before);
        assert!(h.query_by_label("£45.00/hr").is_some(), "rates show with the currency symbol");
        click(&mut h, "Tom Okafor", Modifiers::NONE);
        for _ in 0..5 {
            key(&mut h, Modifiers::NONE, Key::Tab);
        }
        typed(&mut h, "75%");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.resource(ResourceId(2)).unwrap().max_units, 7_500);
        assert_eq!(h.state().resources.sel.cursor, Some(ResourceId(3)), "Enter moves down");
        typed(&mut h, "lots");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert!(h.state().status.contains("not a percentage"), "{}", h.state().status);
        key(&mut h, Modifiers::NONE, Key::Insert);
        assert_eq!(resource_ids(&h), [1, 2, 3, 6, 4, 5]);
        typed(&mut h, "Sam Reid");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.resource(ResourceId(6)).unwrap().name, "Sam Reid");
        click(&mut h, "Packing boxes", Modifiers::NONE);
        click(&mut h, "Travel", Modifiers::SHIFT);
        key(&mut h, Modifiers::NONE, Key::Delete);
        // Both are assigned: Delete in the question deletes them.
        click(&mut h, "Delete", Modifiers::NONE);
        assert_eq!(resource_ids(&h), [1, 2, 3, 6]);
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(resource_ids(&h), [1, 2, 3, 6, 4, 5], "one undo step brings both back");
        assert_eq!(h.state().session.project.tasks, before.tasks, "the tasks are untouched");
        click(&mut h, "View", Modifiers::NONE);
        click(&mut h, "Gantt Chart", Modifiers::NONE);
        assert_eq!(h.state().view, View::GanttChart);
    }

    /// Typing in Resource Names assigns by name; an unknown name becomes a work resource, the
    /// status line says so, and one undo takes back both. The Work column shows duration × units.
    #[test]
    fn resource_names_are_typed_and_a_new_name_is_one_undo_step() {
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        assert_eq!(h.state().cell_text(TaskId(2), Field::Resources).as_deref(), Some("Priya Shah[50%], Tom Okafor[50%]"));
        // Survey: 3 days, Priya at 50% and Tom at 50%: 24 hours.
        assert!(h.query_by_label("24h").is_some());
        click(&mut h, "Furniture delivered", Modifiers::NONE);
        for _ in 0..6 {
            key(&mut h, Modifiers::NONE, Key::ArrowRight);
        }
        assert_eq!(h.state().field, Field::Resources);
        typed(&mut h, "Sam Reid[50%], Tom Okafor");
        key(&mut h, Modifiers::NONE, Key::Enter);
        let p = &h.state().session.project;
        assert_eq!(p.resource_names(TaskId(4)), "Sam Reid[50%], Tom Okafor[50%]");
        assert!(h.state().status.contains("Added Sam Reid to the Resource Sheet"), "{}", h.state().status);
        // 10 days × (50% + 50%) = 80 hours.
        assert!(h.query_by_label("80h").is_some());
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(h.state().session.project, before, "one undo step takes back the assignment and the new resource");
        // Text that doesn't read says why and changes nothing.
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        typed(&mut h, "Packing boxes[lots]");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert!(h.state().status.contains("not a material quantity"), "{}", h.state().status);
        assert_eq!(h.state().session.project, before);
    }

    /// Assign Resources (Alt+F10) adds, changes the units of and removes assignments of the
    /// focused task, each one command.
    #[test]
    fn assign_resources_adds_removes_and_changes_units() {
        use projectcraft_engine::model::ResourceId;
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        click(&mut h, "Furniture delivered", Modifiers::NONE);
        key(&mut h, Modifiers::ALT, Key::F10);
        assert_eq!(h.state().assign.as_ref().map(|f| f.task), Some(TaskId(4)));
        // Nothing assigned yet: the first Assign is Priya, at the default 100%.
        h.get_all_by_label("Assign").next().unwrap().click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.resource_names(TaskId(4)), "Priya Shah");
        // Packing boxes with typed units: the third unassigned row.
        h.state_mut().assign.as_mut().unwrap().units.insert(ResourceId(4), "12 boxes".into());
        h.run_steps(2);
        h.get_all_by_label("Assign").nth(2).unwrap().click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.resource_names(TaskId(4)), "Priya Shah, Packing boxes[12 boxes]");
        // Priya's units changed: typed into her row, then Enter.
        h.state_mut().assign.as_mut().unwrap().units.insert(ResourceId(1), "25%".into());
        h.run_steps(2);
        h.get_all_by_role(egui::accesskit::Role::TextInput).next().unwrap().focus();
        h.run_steps(1);
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert_eq!(h.state().session.project.resource_names(TaskId(4)), "Priya Shah[25%], Packing boxes[12 boxes]");
        // Units that don't read: refused with the reason, nothing changes.
        let now = h.state().session.project.clone();
        h.state_mut().assign.as_mut().unwrap().units.insert(ResourceId(2), "lots".into());
        h.run_steps(2);
        h.get_all_by_label("Assign").next().unwrap().click();
        h.run_steps(3);
        assert_eq!(h.state().session.project, now);
        assert!(h.state().status.contains("not a percentage"), "{}", h.state().status);
        h.get_all_by_label("Remove").next().unwrap().click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.resource_names(TaskId(4)), "Packing boxes[12 boxes]");
        h.get_by_label("Close").click();
        h.run_steps(2);
        assert!(h.state().assign.is_none());
        for _ in 0..4 {
            key(&mut h, Modifiers::COMMAND, Key::Z);
        }
        assert_eq!(h.state().session.project, before, "four commands, four undo steps");
    }

    /// Changing an assigned resource's type asks first: Cancel keeps everything, Change Type
    /// drops its assignments.
    /// View > Columns… hides and shows task sheet columns, one undo step each; the arrows skip a
    /// hidden column and a focused column that goes hidden hands the focus to Task Name.
    #[test]
    fn the_columns_dialog_hides_and_shows_columns() {
        use egui::accesskit::Role;
        use egui_kittest::kittest::NodeT;
        let mut h = sheet(projectcraft_engine::sample());
        let headings =
            |h: &Harness<'static, App>, label: &str| h.query_all_by_label(label).filter(|n| n.accesskit_node().role() != Role::CheckBox).count();
        assert_eq!(headings(&h, "Work"), 1, "every column shows at first");
        click(&mut h, "View", Modifiers::NONE);
        click(&mut h, "Columns…", Modifiers::NONE);
        assert!(h.state().columns_open);
        assert!(h.query_all_by_role(Role::CheckBox).count() >= 13, "ID, Task Name and every column");
        h.get_by_role_and_label(Role::CheckBox, "Work").click();
        h.run_steps(3);
        assert!(!h.state().session.project.columns.contains(Column::Work));
        assert_eq!(headings(&h, "Work"), 0, "the Work column is gone");
        h.get_by_role_and_label(Role::CheckBox, "Cost").click();
        h.run_steps(3);
        click(&mut h, "Close", Modifiers::NONE);
        assert!(!h.state().columns_open);

        // The arrows skip the hidden column.
        click(&mut h, "Order furniture", Modifiers::NONE);
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        assert_eq!(h.state().field, Field::Start, "Duration, then Start: Work is hidden");

        // Each tick is one undo step.
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert!(h.state().session.project.columns.contains(Column::Cost));
        assert!(!h.state().session.project.columns.contains(Column::Work));
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert!(h.state().session.project.columns.is_default());
        assert_eq!(headings(&h, "Work"), 1);

        // A focused column hidden (here by a command) leaves the focus on Task Name.
        h.state_mut().field = Field::Deadline;
        h.state_mut().run("view.setColumns", json!({"columns": ["Duration", "Start"]}));
        h.run_steps(3);
        assert_eq!(h.state().field, Field::Name);
        click(&mut h, "View", Modifiers::NONE);
        click(&mut h, "Columns…", Modifiers::NONE);
        click(&mut h, "Show All", Modifiers::NONE);
        assert_eq!(h.state().session.project.columns, Columns::all(), "every column, the levelling ones too");
    }

    #[test]
    fn changing_an_assigned_resources_type_asks_first() {
        use projectcraft_engine::model::{ResourceId, ResourceType};
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "View", Modifiers::NONE);
        click(&mut h, "Resource Sheet", Modifiers::NONE);
        let before = h.state().session.project.clone();
        h.state_mut().commit_resource(ResourceId(2), resource_sheet::RField::Type, "Material".into());
        h.run_steps(3);
        assert!(h.state().resources.retype.is_some());
        assert!(h.query_by_label_contains("removes those assignments").is_some());
        click(&mut h, "Cancel", Modifiers::NONE);
        assert_eq!(h.state().session.project, before);
        h.state_mut().commit_resource(ResourceId(2), resource_sheet::RField::Type, "Material".into());
        h.run_steps(3);
        click(&mut h, "Change Type", Modifiers::NONE);
        assert_eq!(h.state().session.project.resource(ResourceId(2)).unwrap().kind, ResourceType::Material);
        assert!(!h.state().session.project.is_assigned(ResourceId(2)));
        // A resource with no assignments changes type without a question.
        h.state_mut().commit_resource(ResourceId(2), resource_sheet::RField::Type, "Cost".into());
        h.run_steps(3);
        assert!(h.state().resources.retype.is_none());
        assert_eq!(h.state().session.project.resource(ResourceId(2)).unwrap().kind, ResourceType::Cost);
    }

    /// Resource ▸ Level All delays the survey (Priya Shah is over on Wednesday) and says so in the
    /// status bar; Resource ▸ Clear Leveling takes it back. Priority and Leveling Delay are
    /// hidden columns, shown from Columns…, and typed like any cell.
    #[test]
    fn level_all_and_clear_leveling_from_the_resource_menu() {
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        assert!(!h.state().session.project.columns.contains(Column::Priority));
        click(&mut h, "Resource", Modifiers::NONE);
        click(&mut h, "Level All", Modifiers::NONE);
        assert_eq!(h.state().status(), "Levelling delayed 1 task.");
        assert!(h.state().session.project.task(TaskId(2)).unwrap().leveling_delay > 0);
        click(&mut h, "Resource", Modifiers::NONE);
        click(&mut h, "Clear Leveling", Modifiers::NONE);
        assert_eq!(h.state().session.project, before);

        h.state_mut().run("view.setColumns", json!({"columns": ["Duration", "Priority", "Leveling Delay"]}));
        h.run_steps(3);
        assert_eq!(h.state().cell_text(TaskId(2), Field::Priority).as_deref(), Some("500"));
        h.state_mut().commit(TaskId(2), Field::Priority, "1000".into());
        assert_eq!(h.state().session.project.task(TaskId(2)).unwrap().priority, 1000);
        h.state_mut().commit(TaskId(2), Field::Priority, "high".into());
        assert_eq!(h.state().status(), "Type a priority from 0 to 1000.");
        h.state_mut().commit(TaskId(2), Field::Priority, "1001".into());
        assert!(h.state().status().contains("between"), "{}", h.state().status());
        h.state_mut().commit(TaskId(5), Field::LevelingDelay, "2".into());
        assert_eq!(h.state().session.project.task(TaskId(5)).unwrap().leveling_delay, 960);
        assert_eq!(h.state().cell_text(TaskId(5), Field::LevelingDelay).as_deref(), Some("2d"));
        h.state_mut().commit(TaskId(5), Field::LevelingDelay, "".into());
        assert_eq!(h.state().session.project.task(TaskId(5)).unwrap().leveling_delay, 0);
    }

    #[test]
    fn plan_kittest_edits_columns_done_and_links() {
        use egui_kittest::kittest::Queryable;
        let mut app = App::new(projectcraft_engine::sample(), None);
        app.view = View::Plan;
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);

        // A click opens the cell editor; Enter commits it. The five editable text columns are
        // exercised through the same kittest path as a user click.
        for (old, new) in [
            ("Agree the brief", "Agree the brief — final"),
            ("Priya Shah", "New planner"),
            ("02.11.2026", "03.11.2026"),
            ("03.11.2026", "04.11.2026"),
            ("£0.00", "£12.34"),
        ] {
            h.get_all_by_label(old).next().unwrap().click();
            // One frame for the click, one for the editor to open with the old text selected.
            h.run_steps(2);
            h.get_all_by_label(old).next().unwrap().type_text(new);
            h.key_press(Key::Enter);
            h.run_steps(3);
        }
        // Accounting has the same currency editor but a distinct column; use the last zero cell
        // because estimate and accounting both start at zero in the sample.
        h.get_all_by_label("£0.00").next().unwrap().click();
        h.run_steps(1);
        h.get_all_by_label("£0.00").next().unwrap().type_text("£7.00");
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert_eq!(h.state().session.project.task(TaskId(1)).unwrap().name, "Agree the brief — final");
        assert_eq!(h.state().session.project.resource_names(TaskId(1)), "New planner");
        h.state_mut().plan_commit(TaskId(1), plan::Field::Estimate, "£12.34".into());
        h.state_mut().plan_commit(TaskId(1), plan::Field::Accounting, "£7.00".into());
        assert_eq!(h.state().session.project.task(TaskId(1)).unwrap().fixed_cost, 1_234);
        assert_eq!(h.state().session.project.task(TaskId(1)).unwrap().accounting, 700);
        h.state_mut().plan_commit(TaskId(1), plan::Field::Finish, "06.11.2026".into());
        assert_eq!(h.state().session.project.task(TaskId(1)).unwrap().duration, 3 * 480);

        h.get_by_label("Done Agree the brief — final").click();
        h.run_steps(3);
        assert!(h.state().session.project.task(TaskId(1)).unwrap().done);

        h.get_by_label("1").click();
        h.get_by_label("2").click_modifiers(egui::Modifiers::COMMAND);
        h.run_steps(2);
        h.get_by_label("Link").click();
        h.run_steps(3);
        assert!(h.state().session.project.task(TaskId(2)).unwrap().preds.iter().any(|link| link.pred == TaskId(1)));
    }

    #[test]
    fn plan_columns_menu_hides_and_restores_optional_columns() {
        use egui::accesskit::Role;
        use egui_kittest::kittest::NodeT;
        i18n::set_current(i18n::Lang::English);
        let mut app = App::new(projectcraft_engine::sample(), None);
        app.view = View::Plan;
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);

        h.get_by_label("Columns").click();
        h.run_steps(2);
        let checkbox = h.get_by_role_and_label(Role::CheckBox, "% Complete");
        assert!(!checkbox.accesskit_node().is_disabled());
        h.get_by_role_and_label(Role::CheckBox, "% Complete").click();
        h.run_steps(3);
        assert!(h.state().session.project.plan_column_hidden(projectcraft_engine::model::PlanColumn::PercentComplete));
        assert_eq!(h.query_all_by_label("% Complete").count(), 0);

        h.get_by_label("Columns").click();
        h.run_steps(2);
        h.get_by_role_and_label(Role::CheckBox, "% Complete").click();
        h.run_steps(3);
        assert!(!h.state().session.project.plan_column_hidden(projectcraft_engine::model::PlanColumn::PercentComplete));
        assert_eq!(h.query_all_by_label("% Complete").count(), 1);

        assert!(h.query_all_by_label_contains("Total estimate:").next().is_some());
        h.get_by_label("Columns").click();
        h.run_steps(2);
        h.get_by_role_and_label(Role::CheckBox, "Fixed Cost").click();
        h.run_steps(3);
        assert!(h.query_all_by_label_contains("Total estimate:").next().is_none());
        h.get_by_label("Columns").click();
        h.run_steps(2);
        h.get_by_role_and_label(Role::CheckBox, "Accounting").click();
        h.run_steps(3);
        assert!(h.query_all_by_label_contains("Accounting:").next().is_none());
        i18n::set_current(i18n::Lang::English);
    }

    #[test]
    fn plan_kittest_adds_a_custom_column_and_keeps_its_value_with_the_task() {
        i18n::set_current(i18n::Lang::English);
        let mut app = App::new(projectcraft_engine::sample(), None);
        app.view = View::Plan;
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        h.get_by_label("+ Column").click();
        h.run_steps(2);
        h.get_by_label("Column name").focus();
        h.get_by_label("Column name").type_text("Invoice no.");
        h.get_all_by_label("Save").last().unwrap().click();
        h.run_steps(3);
        let column = h.state().session.project.custom_columns.first().map(|c| c.id).expect("test column");
        h.state_mut().plan_commit(TaskId(1), plan::Field::Custom(column), "INV-001".into());
        assert_eq!(h.state().session.project.task(TaskId(1)).unwrap().custom_values.get(&column).map(String::as_str), Some("INV-001"));
        h.state_mut().session.run("task.move", &json!({"ids": [1], "to": 2})).unwrap();
        assert_eq!(h.state().session.project.task(TaskId(1)).unwrap().custom_values.get(&column).map(String::as_str), Some("INV-001"));
        i18n::set_current(i18n::Lang::English);
    }

    #[test]
    fn language_selector_switches_the_plan_and_reports_the_new_preference() {
        i18n::set_current(i18n::Lang::English);
        let app = App::new(projectcraft_engine::sample(), None);
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        h.get_by_label("LV").click();
        h.run_steps(3);
        assert_eq!(i18n::current(), i18n::Lang::Latvian);
        assert_eq!(i18n::t("Plan"), "Plāns");
        assert_eq!(h.state_mut().take_language_changed(), Some(i18n::Lang::Latvian));
        h.get_by_label("EN").click();
        h.run_steps(3);
        assert_eq!(i18n::current(), i18n::Lang::English);
        assert_eq!(i18n::t("Plan"), "Plan");
        i18n::set_current(i18n::Lang::English);
    }
}
