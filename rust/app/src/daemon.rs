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
}

pub fn key_hex(settings: &Settings) -> String {
    config::read_key_file(&settings.path("key_file"), 32).map(|k| String::from_utf8_lossy(&k).into_owned()).unwrap_or_default()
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
            let (device, dex, adb) = (dev.device.clone(), settings.path("dex"), settings.text("adb").to_string());
            Arc::new(move || Box::new(AdbTransport::new(&device, dex.clone(), &adb)) as Box<dyn Transport>)
        };
        let node = AndroidNode::new(&dev.name, factory, android_cfg.clone());
        android.push(node.clone());
        nodes.push(node);
    }
    let mut domains = Vec::new();
    for spec in &settings.domains {
        let members: Vec<Arc<dyn ClipboardNode>> = spec.members.iter().filter_map(|m| android.iter().find(|n| n.name() == m).map(|n| n.clone() as Arc<dyn ClipboardNode>)).collect();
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
        activity: ActivityLog::new(500, settings.flag("activity_previews")),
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

/// Run the daemon until /api/quit. Returns the process exit code.
pub fn run(opts: Options) -> i32 {
    let settings = match load_settings(&opts.config) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("config.json has problems:");
            for p in &e.0 {
                eprintln!("  - {p}");
            }
            return 2;
        }
    };
    crate::logging::setup(opts.log_level.as_deref().unwrap_or(settings.text("log_level")), &opts.logs_dir, opts.headless);
    let state_dir = settings.state_dir();
    let mutex = if opts.instance.is_empty() { copyclip_platform::instance::MUTEX_NAME.to_string() } else { format!("{}-{}", copyclip_platform::instance::MUTEX_NAME, opts.instance) };
    let mut guard = copyclip_platform::instance::SingleInstance::new(state_dir.join("copyclip.pid"), &mutex);
    if let Err(e) = guard.acquire(opts.replace) {
        log::debug!(target: LOG, "{e} Yielding.");
        eprintln!("{e} Use --replace to take over.");
        return 0;
    }
    crate::logging::install_crash_diagnostics(&opts.logs_dir, &state_dir, opts.replace);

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
    let hooks = Hooks {
        open_window: None,
        quit: Some(Box::new(move || {
            q2.store(true, Ordering::Relaxed);
            *s2.0.lock().unwrap() = true;
            s2.1.notify_all();
        })),
        restart: Some(Box::new(move || {
            if let Ok(exe) = std::env::current_exe() {
                let mut args = passthrough.clone();
                args.push("--replace".into());
                let _ = std::process::Command::new(exe).args(args).spawn();
            }
        })),
        pick_folder: None,
        autostart: None,
    };
    let service = Service::new(hub.clone(), opts.config.clone(), opts.logs_dir.clone(), settings.path("key_file"), state_dir.clone(), settings.base.clone(), push.clone(), hooks);
    let control_file = state_dir.join("control.json");
    let server = match ControlServer::start(service.clone()) {
        Ok(s) => {
            let body = json!({"port": s.port, "token": s.token, "pid": std::process::id()}).to_string();
            if let Err(e) = copyclip_core::fsutil::write_atomic(&control_file, ".control-", body.as_bytes()) {
                log::error!(target: LOG, "could not write control.json: {e}");
            }
            Some(s)
        }
        Err(e) => {
            log::error!(target: LOG, "control API could not start; the window and --status are unavailable: {e}");
            None
        }
    };
    if opts.headless {
        log::info!(target: "copyclip.tray", "headless: no tray icon or window, stop with POST /api/quit");
    }

    let (lock, cv) = &*stop;
    let mut done = lock.lock().unwrap();
    while !*done {
        done = cv.wait(done).unwrap();
    }
    drop(done);

    if let Some(s) = &server {
        s.stop();
    }
    let _ = std::fs::remove_file(&control_file);
    if let Some(p) = &push {
        p.stop();
    }
    hub.stop();
    guard.release();
    crate::logging::mark_clean_exit(&state_dir);
    0
}
