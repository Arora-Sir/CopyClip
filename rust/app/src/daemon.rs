//! Builds the hub from a validated config and runs it with the push listener and the control API. A port of copyclip.build_hub and tray.main.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use copyclip_core::activity::ActivityLog;
use copyclip_core::baseline::BaselineStore;
use copyclip_core::config::{self, Settings};
use copyclip_core::dedup::RecentClips;
use copyclip_core::domain::SyncDomain;
use copyclip_core::hub::{laptop_storage, Hub, HubOptions, HubParts};
use copyclip_core::node::ClipboardNode;
use copyclip_core::outbox::Outbox;
use copyclip_core::policy::Policy;
use serde_json::json;

use crate::android::{AndroidNode, AndroidSettings};
use crate::api::ControlServer;
use crate::push::PushListener;
use crate::service::{Hooks, Service};
use crate::transport::{AdbTransport, TcpTransport, Transport, TransportFactory};

const LOG: &str = "copyclip";

pub struct Options {
    pub config: PathBuf,
    pub logs_dir: PathBuf,
    pub instance: String,
    pub headless: bool,
    pub no_clipboard: bool,
    pub replace: bool,
    pub open_ui: bool,
    pub log_level: Option<String>,
    /// The arguments to pass to a replacement process on restart.
    pub passthrough: Vec<String>,
    /// Started by the supervisor with --worker. A restart then exits with RESTART_CODE and the supervisor starts a fresh worker.
    pub supervised: bool,
}

pub fn key_hex(settings: &Settings) -> String {
    config::read_key_file(&settings.path("key_file"), 32).map(|k| String::from_utf8_lossy(&k).into_owned()).unwrap_or_default()
}

/// The helper dex: the configured path when that file exists, else the copy the installer puts beside the exe.
fn dex_path(settings: &Settings) -> PathBuf {
    let configured = settings.path("dex");
    if configured.is_file() {
        return configured;
    }
    let bundled = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("clipbridge.dex")));
    match bundled {
        Some(b) if b.is_file() => b,
        _ => configured,
    }
}

pub fn build_hub(settings: &Settings, no_clipboard: bool) -> Arc<Hub> {
    let raw = &settings.raw;
    let storage = laptop_storage(raw);
    let laptop: Arc<dyn ClipboardNode> = if no_clipboard { crate::laptop::MemoryNode::new(storage) } else { crate::laptop::WindowsNode::new(storage) };
    let key = key_hex(settings);
    let hub_ip = config::resolve_hub_ip(raw);
    let android_cfg = AndroidSettings {
        reconnect_min_s: settings.number("reconnect_min_s"),
        reconnect_max_s: settings.number("reconnect_max_s"),
        idle_ping_s: settings.number("idle_ping_s"),
        ack_timeout_s: settings.number("ack_timeout_s"),
        max_image_bytes: settings.integer("max_image_bytes"),
        image_chunk_bytes: settings.integer("image_chunk_bytes") as usize,
        allow_sensitive: settings.flag("allow_sensitive"),
        sensitive_wipe_s: settings.number("sensitive_wipe_s"),
        camera_backup: settings.flag("camera_backup"),
        key_hex: key.clone(),
        hub_host: hub_ip,
        push_port: settings.integer("push_port") as u16,
        always_available: true,
    };
    let mut nodes: Vec<Arc<dyn ClipboardNode>> = vec![laptop];
    let mut android: Vec<Arc<AndroidNode>> = Vec::new();
    for dev in &settings.devices {
        if !dev.enabled {
            log::info!(target: LOG, "device {} disabled in config, skipping", dev.name);
            continue;
        }
        let factory: TransportFactory = if dev.transport == "tcp" {
            let host = dev.tcp_host.clone().unwrap_or_else(|| dev.device.split(':').next().unwrap_or("").to_string());
            let port = dev.tcp_port.unwrap_or(8385);
            let k = key.clone().into_bytes();
            Arc::new(move || Box::new(TcpTransport::new(&host, port, k.clone())) as Box<dyn Transport>)
        } else {
            let (device, dex, adb) = (dev.device.clone(), dex_path(settings), settings.text("adb").to_string());
            Arc::new(move || Box::new(AdbTransport::new(&device, dex.clone(), &adb)) as Box<dyn Transport>)
        };
        let mut dev_cfg = android_cfg.clone();
        dev_cfg.always_available = dev.availability != "occasional";
        let node = AndroidNode::new(&dev.name, factory, dev_cfg);
        android.push(node.clone());
        nodes.push(node);
    }
    let mut domains = Vec::new();
    for spec in &settings.domains {
        let members: Vec<Arc<dyn ClipboardNode>> =
            spec.members.iter().filter_map(|m| android.iter().find(|n| n.name() == m).map(|n| n.clone() as Arc<dyn ClipboardNode>)).collect();
        if members.is_empty() {
            log::warn!(target: LOG, "domain {} has no enabled members, skipping", spec.name);
            continue;
        }
        domains.push(Arc::new(SyncDomain::new(&spec.name, members, spec.grace_s, spec.fail_threshold)));
    }
    let mut policy = Policy::default();
    policy.max_chars = settings.integer("max_chars");
    policy.allow_non_text = settings.flag("allow_non_text");
    policy.allow_sensitive = settings.flag("allow_sensitive");
    policy.allow_images = settings.flag("allow_images");
    policy.max_image_bytes = settings.integer("max_image_bytes");
    let _ = policy.set_denylist(&settings.denylist());
    let state = settings.state_dir();
    Hub::new(HubParts {
        nodes,
        domains,
        policy,
        outbox: Outbox::open(state.join("outbox.json")),
        dedup: RecentClips::new(settings.number("dedup_ttl_s")),
        baseline: Some(BaselineStore::open(state.join("baseline.json"))),
        activity: ActivityLog::new(500, settings.flag("activity_previews"))
            .with_archive(Box::new(crate::activity_store::ActivityStore::open(state.join("activity/history.sqlite3"), settings.flag("activity_previews")))),
        options: HubOptions {
            adopt_on_connect: settings.flag("adopt_on_connect"),
            filter_previews: settings.flag("filter_screenshot_previews"),
            direct_password_sync: settings.flag("direct_password_sync"),
            allow_recopy: settings.flag("allow_recopy"),
            ..Default::default()
        },
    })
}

pub fn load_settings(path: &Path) -> Result<Settings, config::ConfigError> {
    let raw = config::load_config(path, true)?;
    let base = path.parent().map(Path::to_path_buf).unwrap_or_default();
    Ok(Settings::new(raw, base))
}

/// The HKCU Run value `CopyClip`. Only an installed build may claim it, never a development build from `target`, because during parallel running that value starts the Python tray.
pub fn apply_autostart(enabled: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let path = exe.to_string_lossy().to_lowercase();
    if path.contains("\\target\\") {
        log::info!(target: "copyclip.tray", "autostart left alone: this is a development build");
        return;
    }
    let result = if enabled {
        copyclip_platform::shell::set_autostart("CopyClip", Some(&format!("\"{}\"", exe.display())))
    } else {
        copyclip_platform::shell::set_autostart("CopyClip", None)
    };
    match result {
        Ok(()) => log::info!(target: "copyclip.tray", "autostart {}", if enabled { "registered" } else { "removed" }),
        Err(e) => log::error!(target: "copyclip.tray", "could not update autostart (sync still runs this session): {e}"),
    }
}

/// Ask a running instance to open its window, through its control API.
fn forward_open_ui(state_dir: &Path) {
    let Ok(text) = std::fs::read_to_string(state_dir.join("control.json")) else { return };
    let ctl: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let (port, token) = (ctl["port"].as_u64().unwrap_or(0), ctl["token"].as_str().unwrap_or("").to_string());
    let body = r#"{"route": "overview"}"#;
    let _ = (|| -> std::io::Result<()> {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port as u16))?;
        write!(s, "POST /api/ui/open HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-CopyClip-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())?;
        let mut sink = Vec::new();
        s.read_to_end(&mut sink)?;
        Ok(())
    })();
}

/// Run the daemon until /api/quit. Returns the process exit code.
pub fn run(opts: Options) -> i32 {
    let settings = match load_settings(&opts.config) {
        Ok(s) => s,
        Err(e) => {
            let message = format!("config.json has problems:\n{}", e.0.iter().map(|p| format!("  - {p}")).collect::<Vec<_>>().join("\n"));
            eprintln!("{message}");
            if !opts.headless {
                copyclip_platform::shell::error_box("CopyClip cannot start", &format!("{message}\n\nFile: {}", opts.config.display()));
            }
            return 2;
        }
    };
    crate::logging::setup(opts.log_level.as_deref().unwrap_or(settings.text("log_level")), &opts.logs_dir, opts.headless);
    let state_dir = settings.state_dir();
    let mutex = if opts.instance.is_empty() {
        copyclip_platform::instance::MUTEX_NAME.to_string()
    } else {
        format!("{}-{}", copyclip_platform::instance::MUTEX_NAME, opts.instance)
    };
    let mut guard = copyclip_platform::instance::SingleInstance::new(state_dir.join("copyclip.pid"), &mutex);
    if let Err(e) = guard.acquire(opts.replace) {
        log::debug!(target: LOG, "{e} Yielding.");
        let quiet = std::env::var(crate::supervisor::SUPERVISED_ENV).is_ok_and(|v| v == "restart");
        if !opts.headless && !quiet {
            // A second launch from the Start menu or a shortcut opens the running instance's window instead.
            forward_open_ui(&state_dir);
        } else {
            eprintln!("{e} Use --replace to take over.");
        }
        return 0;
    }
    crate::logging::install_crash_diagnostics(&opts.logs_dir, &state_dir, opts.replace);

    // The mesh key inherits the drive's ACL, which lets every local account read it.
    copyclip_platform::shell::restrict_to_current_user(&settings.path("key_file"));
    let hub = build_hub(&settings, opts.no_clipboard);
    let push = match config::read_key_file(&settings.path("key_file"), 32) {
        Ok(key) => {
            let p = Arc::new(PushListener::new(settings.integer("push_port") as u16, key, hub.clone()));
            match p.start() {
                Ok(()) => Some(p),
                Err(e) => {
                    log::error!(target: LOG, "push listener could not start: {e}");
                    None
                }
            }
        }
        Err(e) => {
            log::warn!(target: "copyclip", "push listener disabled: {e}");
            None
        }
    };
    hub.start();
    let names: Vec<&str> = settings.devices.iter().filter(|d| d.enabled).map(|d| d.name.as_str()).collect();
    log::info!(target: "copyclip.tray", "CopyClip starting (pid {}, devices: {}, rust {})", std::process::id(), names.join(", "), crate::VERSION);

    let stop = Arc::new((Mutex::new(false), Condvar::new()));
    let quitting = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    let q2 = quitting.clone();
    let passthrough = opts.passthrough.clone();
    let headless = opts.headless;
    let supervised = opts.supervised;
    let restart_requested = Arc::new(AtomicBool::new(false));
    let r2 = restart_requested.clone();
    let s3 = stop.clone();
    let hooks = Hooks {
        open_window: if headless { None } else { Some(Box::new(|route: &str| crate::gui::open_window(route))) },
        quit: Some(Box::new(move || {
            q2.store(true, Ordering::Relaxed);
            *s2.0.lock().unwrap() = true;
            s2.1.notify_all();
            if !headless {
                crate::gui::quit();
            }
        })),
        restart: Some(Box::new(move || {
            if supervised {
                r2.store(true, Ordering::Relaxed);
                *s3.0.lock().unwrap() = true;
                s3.1.notify_all();
                crate::gui::quit();
                return;
            }
            if let Ok(exe) = std::env::current_exe() {
                let mut args = passthrough.clone();
                args.push("--replace".into());
                if !headless {
                    args.push("--open-ui".into());
                }
                let _ = std::process::Command::new(exe).args(args).spawn();
            }
        })),
        pick_folder: if headless { None } else { Some(Box::new(copyclip_platform::shell::pick_folder)) },
        pick_file: if headless { None } else { Some(Box::new(copyclip_platform::shell::pick_backup_file)) },
        autostart: if headless { None } else { Some(Box::new(apply_autostart)) },
    };
    if !headless {
        apply_autostart(settings.flag("autostart"));
    }
    let service = Service::new(hub.clone(), opts.config.clone(), opts.logs_dir.clone(), settings.path("key_file"), state_dir.clone(), push.clone(), hooks);
    let control_file = state_dir.join("control.json");
    let server = match ControlServer::start(service.clone()) {
        Ok(s) => {
            let body = json!({"port": s.port, "token": s.token, "pid": std::process::id()}).to_string();
            // The token goes into a temp file that is locked down while still empty, then renamed over control.json, so readers never see a partial file.
            // NOTE: A rename on the same volume keeps the temp file's own (non-inherited) ACL.
            let tmp = control_file.with_extension("json.tmp");
            let written = std::fs::write(&tmp, b"").and_then(|()| {
                copyclip_platform::shell::restrict_to_current_user(&tmp);
                std::fs::write(&tmp, body.as_bytes())?;
                std::fs::rename(&tmp, &control_file)
            });
            if let Err(e) = written {
                log::error!(target: LOG, "could not write control.json: {e}");
            }
            Some(Arc::new(s))
        }
        Err(e) => {
            log::error!(target: LOG, "control API could not start; the window and --status are unavailable: {e}");
            None
        }
    };
    if opts.headless {
        log::info!(target: "copyclip.tray", "headless: no tray icon or window, stop with POST /api/quit");
    }

    // NOTE: A Windows shutdown or restart never returns here, because the window library exits the process from inside its Exit event (BUG-036).
    let shutdown: Arc<dyn Fn()> = {
        let (server, push, hub, control_file, state_dir) = (server.clone(), push.clone(), hub.clone(), control_file.clone(), state_dir.clone());
        let once = std::sync::Once::new();
        Arc::new(move || {
            once.call_once(|| {
                if let Some(s) = &server {
                    s.stop();
                }
                let _ = std::fs::remove_file(&control_file);
                if let Some(p) = &push {
                    p.stop();
                }
                hub.stop();
                crate::logging::mark_clean_exit(&state_dir);
            });
        })
    };

    match (&server, headless) {
        (Some(s), false) => {
            let shell = crate::gui::Shell { service: service.clone(), base_url: s.url(), token: s.token.clone(), open_ui: opts.open_ui };
            crate::gui::run(shell, shutdown.clone());
        }
        _ => {
            let (lock, cv) = &*stop;
            let mut done = lock.lock().unwrap();
            while !*done {
                done = cv.wait(done).unwrap();
            }
        }
    }

    shutdown();
    guard.release();
    if restart_requested.load(Ordering::Relaxed) {
        crate::supervisor::RESTART_CODE
    } else {
        0
    }
}
