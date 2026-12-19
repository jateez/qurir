//! A small log file, so problems can be looked at after the fact:
//! `%LOCALAPPDATA%\qurir\qurir.log` on Windows, `~/.local/share/qurir/qurir.log`
//! on Linux.
//!
//! It records warnings and errors (qurir's and GPUI's) and panics, which
//! otherwise vanish: a release build has no console. Nothing secret goes in:
//! messages from the app are masked before they are logged, and request and
//! response bodies are never logged.
//!
//! The file is capped: past [`MAX_BYTES`] at startup it is moved to
//! `qurir.old.log`, so at most two files of that size exist.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use log::{Level, LevelFilter, Log, Metadata, Record};

const MAX_BYTES: u64 = 1024 * 1024;

struct FileLog {
    file: Mutex<File>,
}

impl Log for FileLog {
    fn enabled(&self, meta: &Metadata) -> bool {
        meta.level() <= Level::Warn || meta.target().starts_with("qurir")
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!("{} {:<5} {}: {}\n", timestamp(), record.level(), record.target(), record.args());
        if let Ok(mut file) = self.file.lock() {
            let _ = file.write_all(line.as_bytes());
        }
    }

    fn flush(&self) {
        if let Ok(mut file) = self.file.lock() {
            let _ = file.flush();
        }
    }
}

/// Where the log lives; `None` if there is no data folder.
pub fn path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("qurir").join("qurir.log"))
}

/// Start logging to the file, and log panics. Logging is best effort: if the
/// file can't be opened the app still runs, just without a log.
pub fn init() {
    let Some(path) = path() else { return };
    let Some(file) = open(&path) else { return };
    let logger = Box::leak(Box::new(FileLog { file: Mutex::new(file) })); // lives for the whole process
    if log::set_logger(logger).is_err() {
        return; // already set (tests)
    }
    log::set_max_level(LevelFilter::Info);

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        log::error!(target: "qurir::panic", "{info}\n{backtrace}");
        log::logger().flush();
        default_hook(info);
    }));
    log::info!(target: "qurir", "started qurir {}", env!("CARGO_PKG_VERSION"));
}

fn open(path: &PathBuf) -> Option<File> {
    fs::create_dir_all(path.parent()?).ok()?;
    if fs::metadata(path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = fs::rename(path, path.with_extension("old.log"));
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// `2026-12-18 22:59:24Z`, in UTC (no time-zone database needed).
fn timestamp() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86_400, secs % 86_400);
    let (y, m, d) = civil_from_days(days as i64);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Days since 1970-01-01 to a calendar date (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_right() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(civil_from_days(20_805), (2026, 12, 18));
    }
}
