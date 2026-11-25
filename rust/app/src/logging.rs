//! Logging in the Python format, so the window's log parser and the device tests read both builds alike.
//!
//! NOTE: Line format `YYYY-MM-DD HH:MM:SS LEVEL   logger: message`, level padded to 7, Python level names.
//! NOTE: Identical consecutive records fold within 60 s (core::fold), the file rotates at 2,000,000 bytes with 3 backups.
//! NOTE: A panic anywhere is logged and appended to crash.log, and a run marker tells the next start whether this run ended cleanly.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use copyclip_core::fold::{Folder, Record};

pub const MAX_BYTES: u64 = 2_000_000;
pub const BACKUPS: u32 = 3;

struct Sink {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    folder: Folder,
    console: bool,
}

pub struct Logger {
    level: log::LevelFilter,
    start: Instant,
    sink: Mutex<Sink>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

pub fn level_name(level: log::Level) -> &'static str {
    match level {
        log::Level::Error => "ERROR",
        log::Level::Warn => "WARNING",
        log::Level::Info => "INFO",
        log::Level::Debug | log::Level::Trace => "DEBUG",
    }
}

pub fn parse_level(text: &str) -> log::LevelFilter {
    match text.to_uppercase().as_str() {
        "DEBUG" => log::LevelFilter::Debug,
        "WARNING" | "WARN" => log::LevelFilter::Warn,
        "ERROR" | "CRITICAL" => log::LevelFilter::Error,
        _ => log::LevelFilter::Info,
    }
}

pub fn format_line(level: &str, logger: &str, message: &str) -> String {
    format!("{} {:<7} {}: {}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), level, logger, message)
}

impl Sink {
    fn open(&mut self) {
        if self.file.is_none() {
            if let Some(dir) = self.path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            self.file = OpenOptions::new().create(true).append(true).open(&self.path).ok();
            self.size = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        }
    }

    fn rollover(&mut self) {
        self.file = None;
        let name = |i: u32| PathBuf::from(format!("{}.{i}", self.path.display()));
        let _ = std::fs::remove_file(name(BACKUPS));
        for i in (1..BACKUPS).rev() {
            let _ = std::fs::rename(name(i), name(i + 1));
        }
        let _ = std::fs::rename(&self.path, name(1));
        self.size = 0;
        self.open();
    }

    fn write(&mut self, rec: &Record) {
        let line = format_line(&rec.level, &rec.logger, &rec.message);
        self.open();
        if self.size > 0 && self.size + line.len() as u64 > MAX_BYTES {
            self.rollover();
        }
        if let Some(f) = self.file.as_mut() {
            if f.write_all(line.as_bytes()).is_ok() {
                self.size += line.len() as u64;
            }
            let _ = f.flush();
        }
        if self.console {
            print!("{line}");
        }
    }
}

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= self.level && !is_noise(m.target())
    }

    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let rec = Record {
            logger: logger_name(r.target()),
            level: level_name(r.level()).into(),
            message: r.args().to_string(),
            exc: String::new(),
        };
        let now = self.start.elapsed().as_secs_f64();
        let mut sink = self.sink.lock().unwrap_or_else(|e| e.into_inner());
        for out in sink.folder.push(rec, now) {
            sink.write(&out);
        }
    }

    fn flush(&self) {
        let mut sink = self.sink.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(summary) = sink.folder.flush() {
            sink.write(&summary);
        }
    }
}

/// Crates log under their module path. Ours use explicit `copyclip.*` names, others keep theirs.
fn logger_name(target: &str) -> String {
    target.replace("::", ".")
}

fn is_noise(target: &str) -> bool {
    target.starts_with("tiny_http") || target.starts_with("tao") || target.starts_with("wry") || target.starts_with("tracing")
}

pub fn setup(level: &str, logs_dir: &Path, console: bool) {
    let logger = Logger {
        level: parse_level(level),
        start: Instant::now(),
        sink: Mutex::new(Sink { path: logs_dir.join("copyclip.log"), file: None, size: 0, folder: Folder::new(60.0), console }),
    };
    if LOGGER.set(logger).is_ok() {
        let l = LOGGER.get().unwrap();
        let _ = log::set_logger(l);
        log::set_max_level(l.level);
    }
}

/// Archive the current log as copyclip.log.1 and start a fresh one.
pub fn rollover() {
    if let Some(l) = LOGGER.get() {
        l.sink.lock().unwrap_or_else(|e| e.into_inner()).rollover();
    }
}

pub fn flush() {
    log::logger().flush();
}

/// Run marker and panic capture. Returns true when the previous run did not exit cleanly.
pub fn install_crash_diagnostics(logs_dir: &Path, state_dir: &Path, replaced_old: bool) -> bool {
    let _ = std::fs::create_dir_all(logs_dir);
    let _ = std::fs::create_dir_all(state_dir);
    let marker = state_dir.join("running.marker");
    let abrupt = marker.exists() && !replaced_old;
    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let _ = std::fs::write(&marker, format!("{} {stamp}", std::process::id()));
    if abrupt {
        log::warn!(target: "copyclip.crash", "the previous run ended without a clean shutdown (crash, kill or power loss); see logs/crash.log for a native crash trace");
    }
    let crash_path = logs_dir.join("crash.log");
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&crash_path) {
        let _ = writeln!(f, "\n--- run started {stamp} pid {} ---", std::process::id());
    }
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let bt = std::backtrace::Backtrace::force_capture();
        log::error!(target: "copyclip.crash", "unhandled panic in thread {thread}: {info}");
        flush();
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&crash_path) {
            let _ = writeln!(f, "panic in thread {thread}: {info}\n{bt}");
        }
        default_hook(info);
    }));
    abrupt
}

pub fn mark_clean_exit(state_dir: &Path) {
    let _ = std::fs::remove_file(state_dir.join("running.marker"));
    log::info!(target: "copyclip.crash", "clean shutdown");
    flush();
}
