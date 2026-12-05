//! The supervisor: `CopyClip.exe` without `--worker` runs the real app as a child and restarts it if it dies (ADR 0004).
//!
//! NOTE: The worker runs in a kill-on-close job object, so it never outlives the supervisor.
//! NOTE: Exit code 0 is Quit, 3 asks for an immediate restart with the window open, anything else is a crash.
//! NOTE: A crash waits 500 ms before the restart, and more than 5 crashes in 60 s stop the restarts so a crash loop cannot burn the CPU.

use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

pub const RESTART_CODE: i32 = 3;
/// The worker exits with 2 when config.json is invalid. A restart cannot fix that, so the supervisor stops.
pub const CONFIG_ERROR_CODE: i32 = 2;
pub const SUPERVISED_ENV: &str = "COPYCLIP_SUPERVISED";
const SUPERVISOR_MUTEX: &str = r"Local\CopyClipSupervisor";

fn log_line(logs_dir: &Path, msg: &str) {
    let _ = std::fs::create_dir_all(logs_dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(logs_dir.join("supervisor.log")) {
        let _ = writeln!(f, "{} {msg}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    }
}

/// Returns the exit code for this process.
pub fn run(worker_args: Vec<String>, logs_dir: &Path, open_ui: bool) -> i32 {
    let name = match worker_args.iter().position(|a| a == "--instance") {
        Some(i) => format!("{SUPERVISOR_MUTEX}-{}", worker_args.get(i + 1).cloned().unwrap_or_default()),
        None => SUPERVISOR_MUTEX.to_string(),
    };
    let mut guard = copyclip_platform::instance::SingleInstance::new(std::env::temp_dir().join("copyclip-supervisor.pid"), &name);
    if guard.acquire(false).is_err() {
        // Already supervised: let the worker's own single-instance path forward the window request.
        let exe = std::env::current_exe().unwrap_or_default();
        let _ = Command::new(exe).arg("--worker").args(&worker_args).arg("--open-ui").status();
        return 0;
    }
    let Some(job) = copyclip_platform::shell::KillOnCloseJob::new() else {
        log_line(logs_dir, "could not create the job object; running the worker unsupervised");
        return 1;
    };
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            log_line(logs_dir, &format!("cannot find own executable: {e}"));
            return 1;
        }
    };
    let mut crashes: Vec<Instant> = Vec::new();
    let mut first = true;
    let mut with_window = open_ui;
    loop {
        let mut cmd = Command::new(&exe);
        cmd.arg("--worker").args(&worker_args);
        if with_window {
            cmd.arg("--open-ui");
        }
        if !first {
            cmd.env(SUPERVISED_ENV, "restart");
        }
        first = false;
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                log_line(logs_dir, &format!("could not start the worker: {e}"));
                return 1;
            }
        };
        job.assign(child.id());
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
        match code {
            0 => {
                log_line(logs_dir, "worker exited cleanly; supervisor stopping");
                return 0;
            }
            RESTART_CODE => {
                log_line(logs_dir, "worker asked for a restart");
                with_window = true;
                continue;
            }
            CONFIG_ERROR_CODE => {
                log_line(logs_dir, "worker refused to start: config.json has problems (shown to the user); not restarting");
                return CONFIG_ERROR_CODE;
            }
            _ => {}
        }
        let now = Instant::now();
        crashes.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        crashes.push(now);
        log_line(logs_dir, &format!("worker ended with code {code}; crash {} in the last 60 s", crashes.len()));
        if crashes.len() > 5 {
            log_line(logs_dir, "more than 5 crashes in 60 s; not restarting again. See logs/crash.log");
            return 1;
        }
        with_window = false;
        std::thread::sleep(Duration::from_millis(500));
    }
}
