//! CopyClip: one clipboard across a Windows PC and Android devices over Tailscale.
//!
//! NOTE: The black-box tier and the device scripts drive the daemon through these flags, so keep their names stable.
//! NOTE: GUI subsystem, so a start from Explorer, the Run key or the supervisor never opens a console window that kills the worker when closed.

#![windows_subsystem = "windows"]

mod activity_store;
mod android;
mod api;
mod daemon;
mod gui;
mod hotkeys;
mod laptop;
mod logging;
mod push;
mod service;
mod supervisor;
mod transport;

use std::path::PathBuf;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str =
    "usage: copyclip [--config FILE] [--logs-dir DIR] [--instance NAME] [--headless] [--no-clipboard] [--replace] [--open-ui] [--log-level LEVEL] [--status]";

fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("CopyClip")
}

fn main() {
    if wants_console(std::env::args().skip(1)) {
        copyclip_platform::shell::attach_parent_console();
    }
    std::process::exit(real_main());
}

/// True for runs that print to a terminal (status, version, help, import, headless, a bad argument).
/// NOTE: The tray and worker never attach, because closing a terminal they were attached to would end them.
fn wants_console(args: impl Iterator<Item = String>) -> bool {
    let mut args = args;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--config" | "--logs-dir" | "--instance" | "--log-level" => {
                args.next();
            }
            "--worker" | "--open-ui" | "--replace" | "--no-clipboard" => {}
            _ => return true,
        }
    }
    false
}

fn real_main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut config = data_dir().join("config.json");
    let mut logs_dir: Option<PathBuf> = None;
    let mut instance = String::new();
    let (mut headless, mut no_clipboard, mut replace, mut open_ui, mut status, mut worker) = (false, false, false, false, false, false);
    let mut log_level = None;
    let mut passthrough = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| -> Option<String> {
            let v = it.next().cloned();
            if v.is_none() {
                eprintln!("{name} needs a value\n{USAGE}");
            }
            v
        };
        match a.as_str() {
            "--config" => match value("--config") {
                Some(v) => {
                    config = PathBuf::from(&v);
                    passthrough.extend(["--config".into(), v]);
                }
                None => return 2,
            },
            "--logs-dir" => match value("--logs-dir") {
                Some(v) => {
                    logs_dir = Some(PathBuf::from(&v));
                    passthrough.extend(["--logs-dir".into(), v]);
                }
                None => return 2,
            },
            "--instance" => match value("--instance") {
                Some(v) => {
                    if !copyclip_core::config::valid_name(&v) {
                        eprintln!("--instance must be 1-32 letters, digits, hyphens or underscores");
                        return 2;
                    }
                    passthrough.extend(["--instance".into(), v.clone()]);
                    instance = v;
                }
                None => return 2,
            },
            "--log-level" => match value("--log-level") {
                Some(v) => {
                    passthrough.extend(["--log-level".into(), v.clone()]);
                    log_level = Some(v);
                }
                None => return 2,
            },
            "--headless" => {
                headless = true;
                passthrough.push(a.clone());
            }
            "--no-clipboard" => {
                no_clipboard = true;
                passthrough.push(a.clone());
            }
            "--replace" => replace = true,
            "--worker" => worker = true,
            "--open-ui" => open_ui = true,
            "--status" => status = true,
            "--import" => {
                let Some(src) = value("--import") else { return 2 };
                return import(&PathBuf::from(src), &config);
            }
            "--version" => {
                println!("CopyClip {VERSION}");
                return 0;
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return 0;
            }
            other => {
                eprintln!("unknown argument {other:?}\n{USAGE}");
                return 2;
            }
        }
    }
    let config = std::path::absolute(&config).unwrap_or(config);
    let logs_dir = logs_dir.unwrap_or_else(|| config.parent().map(|p| p.join("logs")).unwrap_or_else(|| PathBuf::from("logs")));
    if status {
        return print_status(&config);
    }
    if !worker && !headless {
        // The plain exe is the supervisor. It restarts the worker after a crash (ADR 0004).
        let mut args = passthrough.clone();
        if replace {
            args.push("--replace".into());
        }
        return supervisor::run(args, &logs_dir, open_ui);
    }
    daemon::run(daemon::Options { config, logs_dir, instance, headless, no_clipboard, replace, open_ui, log_level, passthrough, supervised: worker })
}

/// Copy config.json, the key file and state/ from a Python checkout into the data folder, once (ADR 0008).
/// NOTE: Relative paths in the old config pointed into the checkout, so `dex` becomes absolute and `key_file` and `state_dir` become local names.
fn import(source: &std::path::Path, target_config: &std::path::Path) -> i32 {
    let src_cfg = source.join("config.json");
    let mut cfg = match copyclip_core::config::load_config(&src_cfg, true) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cannot import {}: {e}", src_cfg.display());
            return 2;
        }
    };
    if target_config.exists() {
        eprintln!("{} already exists. Move it away first, nothing was changed.", target_config.display());
        return 2;
    }
    let dest = target_config.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
    let text = |k: &str| cfg.get(k).and_then(serde_json::Value::as_str).unwrap_or("").to_string();
    let key_src = source.join(text("key_file"));
    let state_src = source.join(text("state_dir"));
    let dex_src = source.join(text("dex"));
    let result = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(&dest)?;
        if key_src.is_file() {
            std::fs::copy(&key_src, dest.join("copyclip.key"))?;
        }
        if state_src.is_dir() {
            let state_dest = dest.join("state");
            std::fs::create_dir_all(state_dest.join("outbox"))?;
            for name in ["outbox.json", "baseline.json", "paused_devices.json"] {
                if state_src.join(name).is_file() {
                    std::fs::copy(state_src.join(name), state_dest.join(name))?;
                }
            }
            if let Ok(entries) = std::fs::read_dir(state_src.join("outbox")) {
                for e in entries.flatten() {
                    std::fs::copy(e.path(), state_dest.join("outbox").join(e.file_name()))?;
                }
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        eprintln!("import failed: {e}");
        return 1;
    }
    cfg.insert("key_file".into(), "copyclip.key".into());
    cfg.insert("state_dir".into(), "state".into());
    if dex_src.is_file() {
        cfg.insert("dex".into(), dex_src.to_string_lossy().into_owned().into());
    }
    if let Err(e) = copyclip_core::config::save_config(target_config, &cfg) {
        eprintln!("could not write {}: {e}", target_config.display());
        return 1;
    }
    println!("Imported config, key and state from {} into {}", source.display(), dest.display());
    0
}

/// Report from the running daemon's control API.
fn print_status(config: &std::path::Path) -> i32 {
    let settings = match daemon::load_settings(config) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("config.json has problems: {e}");
            return 2;
        }
    };
    let ctl = settings.state_dir().join("control.json");
    let Ok(text) = std::fs::read_to_string(&ctl) else {
        println!("daemon  : not running");
        return 1;
    };
    let ctl: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let port = ctl["port"].as_u64().unwrap_or(0);
    let token = ctl["token"].as_str().unwrap_or("");
    let body = (|| -> std::io::Result<String> {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port as u16))?;
        write!(s, "GET /api/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-CopyClip-Token: {token}\r\nConnection: close\r\n\r\n")?;
        let mut out = String::new();
        s.read_to_string(&mut out)?;
        Ok(out.split_once("\r\n\r\n").map(|x| x.1.to_string()).unwrap_or_default())
    })();
    let status: serde_json::Value = match body.ok().and_then(|b| serde_json::from_str(&b).ok()) {
        Some(v) => v,
        None => {
            println!("CopyClip is running (control file present) but its control API did not answer");
            return 1;
        }
    };
    println!("daemon  : running, pid {}, up {} s, v{}", status["pid"], status["uptime_s"], status["version"].as_str().unwrap_or(""));
    println!("sync    : {}", if status["paused"] == true { "PAUSED" } else { "active" });
    let mut bad = 0;
    if let Some(nodes) = status["nodes"].as_object() {
        for (name, info) in nodes.iter().filter(|(n, _)| *n != "laptop") {
            let state = if info["paused"] == true {
                "paused"
            } else if info["available"] == true {
                "connected"
            } else {
                "UNREACHABLE"
            };
            if state == "UNREACHABLE" {
                bad += 1;
            }
            let locked = if info["locked"] == true { " (locked)" } else { "" };
            let err = info["last_error"].as_str().filter(|_| state == "UNREACHABLE").map(|e| format!("  {e}")).unwrap_or_default();
            println!("{name:<8}: {state}{locked}{err}");
        }
    }
    if bad > 0 {
        1
    } else {
        0
    }
}
