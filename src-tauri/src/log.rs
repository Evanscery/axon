//! The app's own log: one file in the data directory, started over when it has grown
//! large. On a phone there is no console to look at; the advanced settings show the end
//! of this file instead.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static FILE: OnceLock<PathBuf> = OnceLock::new();
const LIMIT: u64 = 512 * 1024;

/// Starts logging into `<dir>/axon.log`. Later calls do nothing.
pub fn start(dir: &Path) {
    if FILE.get().is_some() {
        return;
    }
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join("axon.log");
    if std::fs::metadata(&path).map(|m| m.len() > LIMIT).unwrap_or(false) {
        let _ = std::fs::rename(&path, dir.join("axon.log.old"));
    }
    let Ok(file) = OpenOptions::new().create(true).append(true).open(&path) else { return };
    if FILE.set(path).is_err() {
        return;
    }
    let _ = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .with_writer(Mutex::new(file))
        .try_init();
    std::panic::set_hook(Box::new(|info| tracing::error!("panic: {info}")));
}

/// The last `lines` lines of the log.
pub fn tail(lines: usize) -> String {
    let Some(path) = FILE.get() else { return String::new() };
    let text = std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}
