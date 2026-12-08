//! Minimal file logger: no external crates, console + file.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static SINK: OnceLock<Mutex<File>> = OnceLock::new();
static PATH: OnceLock<PathBuf> = OnceLock::new();

pub fn log_path() -> Option<&'static PathBuf> {
    PATH.get()
}

/// Create `%LOCALAPPDATA%\DismCleaner\logs\dism-cleaner.log`.
pub fn init() -> Result<PathBuf, String> {
    // Try the user profile first, then next to the executable, then TEMP:
    // a locked-down environment may forbid the first two.
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join("DismCleaner").join("logs"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("logs"));
        }
    }
    candidates.push(std::env::temp_dir().join("DismCleaner-logs"));

    let mut chosen: Option<(PathBuf, File)> = None;
    let mut last_err = String::new();
    for dir in candidates {
        if std::fs::create_dir_all(&dir).is_err() {
            last_err = dism_rules::tf!("каталог логов недоступен: {0}", format!("{:}", dir.display()));
            continue;
        }
        let path = dir.join("dism-cleaner.log");
        match OpenOptions::new().create(true).append(true).open(&path) {
            Ok(f) => {
                chosen = Some((path, f));
                break;
            }
            Err(e) => last_err = dism_rules::tf!("файл лога {0}: {1}", format!("{:}", path.display()), format!("{:}", e)),
        }
    }
    let Some((path, file)) = chosen else {
        return Err(last_err);
    };
    let _ = SINK.set(Mutex::new(file));
    let _ = PATH.set(path.clone());
    write_line("INFO", dism_rules::tr!("=== старт Dism+++ ==="));
    Ok(path)
}

fn write_line(level: &str, msg: &str) {
    let stamp = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_secs(),
        Err(_) => 0,
    };
    let line = format!("[{stamp}] {level:<5} {msg}");
    eprintln!("{line}");
    if let Some(sink) = SINK.get() {
        if let Ok(mut f) = sink.lock() {
            let _ = writeln!(f, "{line}");
            let _ = f.flush();
        }
    }
}

pub fn info(msg: impl AsRef<str>) {
    write_line("INFO", msg.as_ref());
}

pub fn warn(msg: impl AsRef<str>) {
    write_line("WARN", msg.as_ref());
}

pub fn error(msg: impl AsRef<str>) {
    write_line("ERROR", msg.as_ref());
}
