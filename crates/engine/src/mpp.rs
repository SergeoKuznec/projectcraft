//! Microsoft Project `.mpp` files, read through the MPXJ library: a small Java converter in an
//! `mpxj` folder beside the program turns the file into Microsoft Project XML, which is then
//! imported as any other. The file is only read.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(60);
const MAX_MPP_INPUT_BYTES: u64 = 300 * 1024 * 1024;
const MPP_TEMP_PREFIX: &str = "projectcraft-mpp-";
const STALE_MPP_TEMP: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_MPP_TEMP_ENTRIES: usize = 10_000;

pub(crate) fn is_mpp(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("mpp") || e.eq_ignore_ascii_case("mpt"))
}

/// The converter's folder: `PROJECTCRAFT_MPXJ`, else `mpxj` beside the program or above it.
fn folder() -> Option<PathBuf> {
    if let Some(at) = std::env::var_os("PROJECTCRAFT_MPXJ") {
        return Some(PathBuf::from(at));
    }
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().skip(1).take(3).map(|a| a.join("mpxj")).find(|d| d.join("Convert.class").is_file())
}

fn java() -> PathBuf {
    if let Some(at) = std::env::var_os("PROJECTCRAFT_JAVA") {
        return PathBuf::from(at);
    }
    // macOS has a `java` of its own that only says to install one: Homebrew's comes first.
    ["/opt/homebrew/opt/openjdk/bin/java", "/usr/local/opt/openjdk/bin/java"]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("java"))
}

/// The Microsoft Project XML of the `.mpp` at `path`, or why there is none.
pub(crate) fn to_xml(path: &Path, most: u64) -> Result<Vec<u8>, String> {
    let input = fs::metadata(path).map_err(|e| e.to_string())?;
    if input.len() > MAX_MPP_INPUT_BYTES {
        return Err(format!("the .mpp file is larger than {} MB", MAX_MPP_INPUT_BYTES / 1024 / 1024));
    }
    remove_stale_work_dirs();
    let folder = folder().ok_or("opening .mpp files needs the mpxj folder beside the executable or up to two levels above it")?;
    // A folder of this call's own, which must not exist yet.
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let work = std::env::temp_dir().join(format!("projectcraft-mpp-{}-{nanos}", std::process::id()));
    crate::file::create_private_dir_all(&work).map_err(|e| e.to_string())?;
    let out = work.join("converted.xml");
    let result = run(&folder, path, &out, most).and_then(|()| {
        use std::io::Read;
        let mut bytes = Vec::new();
        fs::File::open(&out).and_then(|f| f.take(most.saturating_add(1)).read_to_end(&mut bytes)).map_err(|e| e.to_string())?;
        Ok(bytes)
    });
    let _ = fs::remove_dir_all(&work);
    result
}

fn run(folder: &Path, input: &Path, out: &Path, most: u64) -> Result<(), String> {
    // Convert.class must win class loading before MPXJ's dependency glob.
    let classes = classpath(folder)?;
    let mut child = Command::new(java())
        .args(["-Djava.awt.headless=true", "-Xmx1g", "-cp"])
        .arg(classes)
        .arg("Convert")
        .arg(input)
        .arg(out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Java could not be started: {e}"))?;
    let started = Instant::now();
    loop {
        if fs::metadata(out).is_ok_and(|m| m.is_file() && m.len() > most) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("the converted XML is larger than {} MB", most / 1024 / 1024));
        }
        match child.try_wait() {
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string());
            }
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err("the .mpp file could not be read: it may be damaged or protected by a password".to_owned()),
            Ok(None) if started.elapsed() > PATIENCE => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("reading the .mpp file took too long".to_owned());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn classpath(folder: &Path) -> Result<std::ffi::OsString, String> {
    std::env::join_paths([folder.to_path_buf(), folder.join("lib").join("*")]).map_err(|e| e.to_string())
}

/// Removes only directories made by this converter, and only after a full day. A symlink with
/// the same name is never followed or removed.
fn remove_stale_work_dirs() {
    let root = std::env::temp_dir();
    let Ok(entries) = fs::read_dir(root) else { return };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten().take(MAX_MPP_TEMP_ENTRIES) {
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
        if !name.starts_with(MPP_TEMP_PREFIX) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if !meta.is_dir() {
            continue;
        }
        let Some(age) = meta.modified().ok().and_then(|modified| now.duration_since(modified).ok()) else { continue };
        if age >= STALE_MPP_TEMP {
            let _ = fs::remove_dir_all(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classpath_loads_convert_folder_before_dependencies() {
        let folder = PathBuf::from("/projectcraft/mpxj");
        let entries: Vec<_> = std::env::split_paths(&classpath(&folder).unwrap()).collect();
        assert_eq!(entries, [folder.clone(), folder.join("lib").join("*")]);
    }

    #[test]
    fn oversized_mpp_is_refused_before_converter_lookup() {
        let path = std::env::temp_dir().join(format!("projectcraft-mpp-limit-{}", std::process::id()));
        let file = fs::File::create(&path).unwrap();
        file.set_len(MAX_MPP_INPUT_BYTES + 1).unwrap();
        let error = to_xml(&path, 100).unwrap_err();
        assert!(error.contains("larger than 300 MB"), "{error}");
        fs::remove_file(path).unwrap();
    }
}
