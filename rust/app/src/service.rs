//! What the window can ask the daemon to do. No HTTP in it.
//!
//! NOTE: The contract, every route and every reply shape, is docs/rust/CONTROL-API.md.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use copyclip_core::config::{self, ConfigError};
use copyclip_core::hub::Hub;
use copyclip_core::model::{now, ClipPayload};
use copyclip_core::pyfmt;
use regex::Regex;
use serde_json::{json, Map, Value};

use crate::push::PushListener;

mod backup;

const RELEASES_PAGE: &str = "https://github.com/Arora-Sir/CopyClip/releases";
const RELEASE_DOWNLOADS: &str = "https://github.com/Arora-Sir/CopyClip/releases/download";

/// The installer address for a release tag such as `v4.0.0-alpha.4`, or None for anything that is not exactly a version tag.
/// NOTE: The caller passes text that came from a web page, so only digits, one lower-case word and dots can reach the address.
fn installer_url(tag: &str) -> Option<String> {
    let version = tag.strip_prefix('v')?;
    let (core, pre) = match version.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (version, None),
    };
    let number = |s: &str| !s.is_empty() && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit());
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3 || !parts.iter().all(|p| number(p)) {
        return None;
    }
    if let Some(p) = pre {
        let (word, n) = p.split_once('.')?;
        if word.is_empty() || word.len() > 12 || !word.bytes().all(|b| b.is_ascii_lowercase()) || !number(n) {
            return None;
        }
    }
    Some(format!("{RELEASE_DOWNLOADS}/{tag}/CopyClip_{version}_x64-setup.exe"))
}

const LOG: &str = "copyclip.service";
const LOG_TAIL_BYTES: u64 = 768 * 1024;
pub const SCREENS: [&str; 5] = ["overview", "devices", "activity", "logs", "settings"];

#[derive(Debug, Clone)]
pub struct ServiceError {
    pub status: u16,
    pub message: String,
    pub problems: Vec<String>,
}

impl ServiceError {
    pub fn new(message: impl Into<String>, status: u16) -> Self {
        ServiceError { status, message: message.into(), problems: Vec::new() }
    }
    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(message, 400)
    }
}

pub type Reply = Result<Value, ServiceError>;
type Hook = Box<dyn Fn(&str) + Send + Sync>;
type Action = Box<dyn Fn() + Send + Sync>;
type FolderPicker = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;
type Toggle = Box<dyn Fn(bool) + Send + Sync>;
type FilePicker = Box<dyn Fn(bool, &str) -> Option<String> + Send + Sync>;

pub struct Hooks {
    pub open_window: Option<Hook>,
    pub quit: Option<Action>,
    pub restart: Option<Action>,
    pub pick_folder: Option<FolderPicker>,
    pub pick_file: Option<FilePicker>,
    pub autostart: Option<Toggle>,
}

pub struct Service {
    pub hub: Arc<Hub>,
    pub config_path: PathBuf,
    pub logs_dir: PathBuf,
    pub key_path: PathBuf,
    pub state_dir: PathBuf,
    pub push: Option<Arc<PushListener>>,
    hooks: Hooks,
    cfg_lock: Mutex<()>,
    paused_until: Mutex<Option<f64>>,
    pause_gen: AtomicU64,
    ui_last_ping: Mutex<f64>,
    nav: Mutex<(String, u64)>,
}

fn log_line_re() -> &'static Regex {
    static R: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| Regex::new(r"^(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}) (\w+)\s+([\w.\-]+): (.*)$").unwrap())
}

/// Split a log into entries, attach tracebacks to the line above and fold repeats.
pub fn parse_log_text(text: &str) -> Vec<Map<String, Value>> {
    let repeat = Regex::new(r"^\(previous message repeated (\d+) more times\)$").unwrap();
    let mut entries: Vec<Map<String, Value>> = Vec::new();
    let mut open = false;
    for raw in text.lines() {
        if let Some(c) = log_line_re().captures(raw) {
            let (ts, level, name, msg) = (&c[1], &c[2], &c[3], &c[4]);
            if let (Some(r), Some(last)) = (repeat.captures(msg), entries.last_mut()) {
                let n: u64 = r[1].parse().unwrap_or(0);
                last["count"] = json!(last["count"].as_u64().unwrap_or(1) + n);
                open = false;
                continue;
            }
            if let Some(prev) = entries.last_mut() {
                if prev["level"] == level && prev["name"] == name && prev["message"] == msg {
                    prev["count"] = json!(prev["count"].as_u64().unwrap_or(1) + 1);
                    prev["ts_last"] = json!(ts);
                    open = false;
                    continue;
                }
            }
            let mut e = Map::new();
            for (k, v) in [("ts", ts), ("ts_last", ts), ("level", level), ("name", name), ("message", msg), ("detail", "")] {
                e.insert(k.into(), json!(v));
            }
            e.insert("count".into(), json!(1));
            entries.push(e);
            open = true;
        } else if open && !raw.trim().is_empty() {
            if let Some(e) = entries.last_mut() {
                let d = format!("{}{raw}\n", e["detail"].as_str().unwrap_or(""));
                e["detail"] = json!(d);
            }
        }
    }
    entries
}

fn level_rank(l: &str) -> u32 {
    match l.to_uppercase().as_str() {
        "DEBUG" => 10,
        "INFO" => 20,
        "WARNING" | "WARN" => 30,
        "ERROR" => 40,
        "CRITICAL" => 50,
        _ => 0,
    }
}

/// Where synced screenshots go when the settings name no folder.
fn default_screenshot_base() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Pictures").join("Screenshots").join("Temporary Screenshots")
}

impl Service {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        hub: Arc<Hub>,
        config_path: PathBuf,
        logs_dir: PathBuf,
        key_path: PathBuf,
        state_dir: PathBuf,
        push: Option<Arc<PushListener>>,
        hooks: Hooks,
    ) -> Arc<Service> {
        let svc = Arc::new(Service {
            hub,
            config_path,
            logs_dir,
            key_path,
            state_dir,
            push,
            hooks,
            cfg_lock: Mutex::new(()),
            paused_until: Mutex::new(None),
            pause_gen: AtomicU64::new(0),
            ui_last_ping: Mutex::new(0.0),
            nav: Mutex::new((String::new(), 0)),
        });
        svc.load_paused_devices();
        svc
    }

    fn cfg_or_defaults(&self) -> Map<String, Value> {
        config::load_config(&self.config_path, false).unwrap_or_else(|_| config::with_defaults(&Map::new()))
    }

    // -------------------------------------------------------------- status

    pub fn status(&self) -> Value {
        let mut s = self.hub.status();
        let cfg = self.cfg_or_defaults();
        let devices: Vec<Map<String, Value>> =
            cfg.get("devices").and_then(Value::as_array).map(|a| a.iter().filter_map(|d| d.as_object().cloned()).collect()).unwrap_or_default();
        if let Some(nodes) = s["nodes"].as_object_mut() {
            for (name, info) in nodes.iter_mut() {
                let dev = devices.iter().find(|d| d.get("name").and_then(Value::as_str) == Some(name.as_str())).cloned().unwrap_or_default();
                info["kind"] = json!(if name == "laptop" { "this-pc" } else { "device" });
                info["address"] = dev.get("device").cloned().unwrap_or(json!(""));
                info["transport"] = dev.get("transport").cloned().unwrap_or(json!("adb"));
                let label = dev.get("label").and_then(Value::as_str).filter(|l| !l.is_empty()).map(str::to_string).unwrap_or_else(|| {
                    if name == "laptop" {
                        "This PC".into()
                    } else {
                        name.clone()
                    }
                });
                info["label"] = json!(label);
                info["enabled"] = dev.get("enabled").cloned().unwrap_or(json!(true));
                info["availability"] = dev.get("availability").cloned().unwrap_or(json!("always"));
            }
        }
        let targets: Vec<String> = s["outbox"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).map(|k| k.split_once(':').map(|x| x.1).unwrap_or("").to_string()).collect())
            .unwrap_or_default();
        s["outbox_targets"] = json!(targets);
        s["paused_until"] = json!(*self.paused_until.lock().unwrap());
        s["version"] = json!(crate::VERSION);
        s["hotkeys"] = crate::hotkeys::summary();
        s["pid"] = json!(std::process::id());
        s["ui_connected"] = json!(now() - *self.ui_last_ping.lock().unwrap() < 15.0);
        let nav = self.nav.lock().unwrap().clone();
        s["nav"] = json!({"route": nav.0, "id": nav.1});
        s["server_time"] = json!(now());
        s
    }

    pub fn ping(&self) -> Reply {
        *self.ui_last_ping.lock().unwrap() = now();
        Ok(json!({"ok": true}))
    }

    // ------------------------------------------------------------ activity

    pub fn activity(&self, limit: usize, after: u64, before: Option<u64>, kind: Option<&str>, status: Option<&str>, query: Option<&str>) -> Reply {
        let (kind, sensitive) = if kind == Some("sensitive") { (None, Some(true)) } else { (kind, None) };
        let mut events = self.hub.activity.list_before(limit + 1, after, before, kind, status, query, sensitive);
        let more = events.len() > limit;
        events.truncate(limit);
        let next_before = more.then(|| events.last().and_then(|e| e["id"].as_u64())).flatten();
        Ok(json!({"events": events, "total": self.hub.activity.len(), "next_before": next_before}))
    }

    pub fn activity_retention(&self) -> Reply {
        Ok(self.hub.activity.retention())
    }

    pub fn set_activity_retention(&self, body: &Map<String, Value>) -> Reply {
        use copyclip_core::activity::RetentionPolicy;
        let value = body.get("policy").ok_or_else(|| ServiceError::bad("send an Activity retention policy or null"))?;
        let policy: Option<RetentionPolicy> = serde_json::from_value(value.clone()).map_err(|_| ServiceError::bad("invalid Activity retention policy"))?;
        if policy.is_some_and(|p| !p.is_valid()) {
            return Err(ServiceError::new("Choose up to 365 days and between 64 MB and 10 GB", 422));
        }
        self.hub.activity.configure_retention(policy).map_err(|e| ServiceError::new(e, 503))?;
        self.activity_retention()
    }

    fn activity_file(&self, id: u64) -> Result<(PathBuf, &'static str), ServiceError> {
        let path = self.hub.activity.get_file(id);
        let mime = path.as_ref().and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_lowercase()).and_then(|e| match e.as_str() {
            "png" => Some("image/png"),
            "jpg" | "jpeg" => Some("image/jpeg"),
            "webp" => Some("image/webp"),
            _ => None,
        });
        match (path, mime) {
            (Some(p), Some(m)) if p.is_file() => Ok((p, m)),
            (Some(_), Some(_)) => Err(ServiceError::new("Original image file was moved or deleted.", 404)),
            _ => Err(ServiceError::new("that picture is no longer available", 404)),
        }
    }

    pub fn activity_image(&self, id: u64) -> Result<(Vec<u8>, &'static str), ServiceError> {
        if let Some(image) = self.hub.activity.saved_image(id) {
            return Ok(image);
        }
        let (path, mime) = self.activity_file(id)?;
        std::fs::read(&path).map(|d| (d, mime)).map_err(|_| ServiceError::new("that picture is no longer available", 404))
    }

    pub fn activity_text(&self, id: u64) -> Result<String, ServiceError> {
        self.hub.activity.get_text(id).filter(|t| !t.is_empty()).ok_or_else(|| ServiceError::new("that clip is no longer available", 404))
    }

    pub fn copy_activity(&self, id: u64) -> Reply {
        let laptop = self.hub.node("laptop").ok_or_else(|| ServiceError::new("clipboard access is not available in this mode", 501))?;
        if let Some((data, mime)) = self.hub.activity.saved_image(id) {
            laptop.copy_image(data, mime).map_err(|e| ServiceError::new(e, 501))?;
            return Ok(json!({"copied": true}));
        }
        if self.hub.activity.get_file(id).is_some() {
            let (data, mime) = self.activity_image(id)?;
            laptop.copy_image(data, mime).map_err(|e| ServiceError::new(e, 501))?;
            return Ok(json!({"copied": true}));
        }
        let text = self.activity_text(id)?;
        laptop.copy_text(&text).map_err(|e| ServiceError::new(e, 501))?;
        Ok(json!({"copied": true, "chars": text.chars().count()}))
    }

    pub fn clear_activity(&self) -> Reply {
        self.hub.activity.clear().map_err(|e| ServiceError::new(e, 503))?;
        Ok(json!({"ok": true}))
    }

    // ---------------------------------------------------------------- logs

    pub fn logs(&self, level: &str, device: Option<&str>, query: Option<&str>, limit: usize) -> Reply {
        let path = self.logs_dir.join("copyclip.log");
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let mut text = String::new();
        if let Ok(bytes) = std::fs::read(&path) {
            let mut slice = &bytes[..];
            if size > LOG_TAIL_BYTES {
                slice = &bytes[(size - LOG_TAIL_BYTES) as usize..];
                if let Some(nl) = slice.iter().position(|&b| b == b'\n') {
                    slice = &slice[nl + 1..];
                }
            }
            text = String::from_utf8_lossy(slice).into_owned();
        }
        let entries = parse_log_text(&text);
        let total: u64 = entries.iter().map(|e| e["count"].as_u64().unwrap_or(1)).sum();
        let floor = level_rank(level);
        let q = query.unwrap_or_default().to_lowercase();
        let dev_re = Regex::new(r"\[([\w\-]+)\]").unwrap();
        let out: Vec<&Map<String, Value>> = entries
            .iter()
            .filter(|e| {
                let lvl = e["level"].as_str().unwrap_or("");
                let rank = if level_rank(lvl) == 0 { 20 } else { level_rank(lvl) };
                if rank < floor {
                    return false;
                }
                let msg = e["message"].as_str().unwrap_or("");
                if let Some(d) = device.filter(|d| !d.is_empty()) {
                    if dev_re.captures(msg).map(|c| c[1].to_string()).as_deref() != Some(d) {
                        return false;
                    }
                }
                q.is_empty() || format!("{msg} {} {}", e["name"].as_str().unwrap_or(""), e["detail"].as_str().unwrap_or("")).to_lowercase().contains(&q)
            })
            .collect();
        let matched = out.len();
        let tail: Vec<&Map<String, Value>> = out.into_iter().rev().take(limit).collect::<Vec<_>>().into_iter().rev().collect();
        Ok(
            json!({"entries": tail, "matched": matched, "total_lines": total, "folded_groups": entries.iter().filter(|e| e["count"].as_u64().unwrap_or(1) > 1).count(), "size": size}),
        )
    }

    pub fn clear_logs(&self) -> Reply {
        crate::logging::rollover();
        Ok(json!({"ok": true}))
    }

    // -------------------------------------------------------------- config

    pub fn get_config(&self) -> Reply {
        let mut restart: Vec<String> = config::default_config().keys().filter(|k| !config::is_hot_reloadable(k)).cloned().collect();
        restart.sort();
        Ok(json!({"config": self.cfg_or_defaults(), "restart_keys": restart, "defaults": config::default_config()}))
    }

    /// The hotkey settings as the window shows them, with the state of every key and the actions that can be bound.
    pub fn hotkeys_get(&self) -> Reply {
        let cfg = self.cfg_or_defaults();
        let (parsed, problems) = copyclip_core::hotkeys::parse_config(cfg.get("hotkeys"));
        Ok(json!({
            "available": crate::hotkeys::available(),
            "config": copyclip_core::hotkeys::to_value(&parsed),
            "problems": problems,
            "status": crate::hotkeys::statuses(),
            "actions": copyclip_core::hotkeys::registry_value(),
            "defaults": copyclip_core::hotkeys::default_hotkeys(),
            "last": crate::hotkeys::last(),
        }))
    }

    /// Change some of the hotkey settings. The whole result is validated first, so a bad key never reaches the file.
    pub fn hotkeys_put(&self, patch: &Map<String, Value>) -> Reply {
        if patch.is_empty() {
            return Err(ServiceError::bad("send a JSON object with the hotkey settings to change"));
        }
        let cfg = self.cfg_or_defaults();
        let (current, _) = copyclip_core::hotkeys::parse_config(cfg.get("hotkeys"));
        let mut merged = copyclip_core::hotkeys::to_value(&current).as_object().cloned().unwrap_or_default();
        for (k, v) in patch {
            merged.insert(k.clone(), v.clone());
        }
        let mut change = Map::new();
        change.insert("hotkeys".into(), Value::Object(merged));
        self.put_config(&change)?;
        self.hotkeys_get()
    }

    pub fn put_config(&self, patch: &Map<String, Value>) -> Reply {
        if patch.is_empty() {
            return Err(ServiceError::bad("send a JSON object with the settings to change"));
        }
        if let Some(h) = patch.get("hotkeys") {
            let problems = copyclip_core::hotkeys::validate(h);
            if !problems.is_empty() {
                return Err(ServiceError { status: 422, message: "some settings are not valid".into(), problems });
            }
        }
        let _g = self.cfg_lock.lock().unwrap();
        let old = self.cfg_or_defaults();
        let mut new = old.clone();
        for (k, v) in patch {
            if !k.starts_with('_') {
                new.insert(k.clone(), v.clone());
            }
        }
        let problems = config::validate(&new);
        if !problems.is_empty() {
            return Err(ServiceError { status: 422, message: "some settings are not valid".into(), problems });
        }
        let (live, mut restart) = config::classify_changes(&old, &new);
        if live.is_empty() && restart.is_empty() {
            return Ok(json!({"saved": false, "applied": [], "restart_required": []}));
        }
        if live.iter().any(|k| k == "activity_previews") && new["activity_previews"].as_bool() == Some(true) {
            self.hub.activity.set_previews(false).map_err(|e| ServiceError::new(e, 503))?;
        }
        config::save_config(&self.config_path, &new).map_err(cfg_err)?;
        let mut applied = if live.is_empty() { Vec::new() } else { self.hub.reload_config(&new, &live) };
        for key in &live {
            if applied.contains(key) {
                continue;
            }
            match key.as_str() {
                "activity_previews" => {
                    self.hub.activity.set_previews(new[key].as_bool().unwrap_or(true)).map_err(|e| ServiceError::new(e, 503))?;
                    applied.push(key.clone());
                }
                "tray_left_click" => applied.push(key.clone()),
                "hotkeys" => {
                    crate::hotkeys::apply(new.get("hotkeys"));
                    applied.push(key.clone());
                }
                "autostart" => {
                    if let Some(f) = &self.hooks.autostart {
                        f(new[key].as_bool().unwrap_or(true));
                    }
                    applied.push(key.clone());
                }
                _ => restart.push(key.clone()),
            }
        }
        Ok(json!({"saved": true, "applied": applied, "restart_required": restart}))
    }

    // ------------------------------------------------------------- pausing

    pub fn set_paused(self: &Arc<Self>, paused: bool, minutes: Option<f64>) -> Reply {
        let generation = self.pause_gen.fetch_add(1, Ordering::Relaxed) + 1;
        *self.paused_until.lock().unwrap() = None;
        let minutes = minutes.filter(|m| *m != 0.0);
        if let (true, Some(m)) = (paused, minutes) {
            if !(m > 0.0 && m <= 24.0 * 60.0) {
                return Err(ServiceError::bad("minutes must be between 0 and 1440"));
            }
        }
        self.hub.set_paused(paused);
        if let (true, Some(m)) = (paused, minutes) {
            *self.paused_until.lock().unwrap() = Some(now() + m * 60.0);
            let me = Arc::downgrade(self);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs_f64(m * 60.0));
                if let Some(svc) = me.upgrade() {
                    if svc.pause_gen.load(Ordering::Relaxed) == generation {
                        svc.hub.set_paused(false);
                        *svc.paused_until.lock().unwrap() = None;
                        log::info!(target: LOG, "sync resumed (pause timer elapsed)");
                    }
                }
            });
        }
        let suffix = match (paused, minutes) {
            (true, Some(m)) => format!(" for {} min", pyfmt::g(m)),
            _ => String::new(),
        };
        log::info!(target: LOG, "sync {}{suffix}", if paused { "paused" } else { "resumed" });
        Ok(json!({"paused": self.hub.paused(), "paused_until": *self.paused_until.lock().unwrap()}))
    }

    fn known_node(&self, name: &str) -> Result<(), ServiceError> {
        if name == "laptop" || self.hub.node(name).is_none() {
            return Err(ServiceError::new(format!("unknown device {}", pyfmt::str_repr(name)), 404));
        }
        Ok(())
    }

    pub fn device_pause(&self, name: &str, paused: bool) -> Reply {
        self.known_node(name)?;
        if paused {
            self.hub.pause_device(name);
        } else {
            self.hub.resume_device(name);
        }
        self.save_paused_devices();
        Ok(json!({"name": name, "paused": paused}))
    }

    fn paused_path(&self) -> PathBuf {
        self.state_dir.join("paused_devices.json")
    }

    fn load_paused_devices(&self) {
        let Ok(text) = std::fs::read_to_string(self.paused_path()) else { return };
        if let Ok(Value::Array(names)) = serde_json::from_str::<Value>(&text) {
            for n in names.iter().filter_map(Value::as_str).filter(|n| *n != "laptop") {
                self.hub.pause_device(n);
            }
        }
    }

    fn save_paused_devices(&self) {
        let mut names = self.hub.paused_devices();
        names.sort();
        if let Err(e) = copyclip_core::fsutil::write_atomic(&self.paused_path(), ".paused-", json!(names).to_string().as_bytes()) {
            log::warn!(target: LOG, "could not persist the paused device list: {e}");
        }
    }

    // ------------------------------------------------------------- devices

    pub fn reconnect(&self, name: Option<&str>) -> Reply {
        let cfg = self.cfg_or_defaults();
        let adb = cfg.get("adb").and_then(Value::as_str).unwrap_or("adb").to_string();
        let targets: Vec<(String, String)> = cfg
            .get("devices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .filter(|d| d.get("enabled").and_then(Value::as_bool).unwrap_or(true))
            .filter(|d| d.get("transport").and_then(Value::as_str).unwrap_or("adb") == "adb")
            .filter(|d| name.is_none_or(|n| d.get("name").and_then(Value::as_str) == Some(n)))
            .map(|d| (d["name"].as_str().unwrap_or("").to_string(), d.get("device").and_then(Value::as_str).unwrap_or("").to_string()))
            .collect();
        if let (Some(n), true) = (name, targets.is_empty()) {
            return Err(ServiceError::new(format!("no enabled adb device named {}", pyfmt::str_repr(n)), 404));
        }
        let names: Vec<String> = targets.iter().map(|t| t.0.clone()).collect();
        std::thread::spawn(move || {
            for (n, addr) in targets {
                if let Err(e) = crate::transport::run(&adb, &["connect", &addr], Duration::from_secs(8)) {
                    log::warn!(target: LOG, "reconnect {n} failed: {}", e.0);
                }
            }
        });
        Ok(json!({"started": names}))
    }

    pub fn test_device(&self, address: &str, transport: &str) -> Reply {
        let address = address.trim();
        if address.is_empty() {
            return Err(ServiceError::bad("enter an address first"));
        }
        let adb = self.cfg_or_defaults().get("adb").and_then(Value::as_str).unwrap_or("adb").to_string();
        let mut steps = Vec::new();
        let mut step = |label: &str, f: &dyn Fn() -> Result<(bool, String), String>| -> bool {
            let t0 = std::time::Instant::now();
            let (ok, detail) = f().unwrap_or_else(|e| (false, e));
            steps.push(json!({"step": label, "ok": ok, "detail": detail, "ms": t0.elapsed().as_millis() as u64}));
            ok
        };
        if transport == "tcp" {
            let (host, port) = address.split_once(':').unwrap_or((address, ""));
            let port: u16 = port.parse().unwrap_or(8385);
            step("Port reachable", &|| {
                use std::net::ToSocketAddrs;
                let addr = (host, port).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no address")?;
                std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| e.to_string())?;
                Ok((true, "port open".into()))
            });
        } else if step("ADB reachable", &|| {
            let r = crate::transport::run(&adb, &["connect", address], Duration::from_secs(8)).map_err(|e| e.0)?;
            let blob = format!("{}{}", r.stdout, r.stderr).trim().to_string();
            Ok((blob.to_lowercase().contains("connected"), if blob.is_empty() { "no output".into() } else { blob }))
        }) {
            step("Device authorised and online", &|| {
                let r = crate::transport::run(&adb, &["-s", address, "get-state"], Duration::from_secs(6)).map_err(|e| e.0)?;
                let out = if r.stdout.trim().is_empty() { r.stderr.trim().to_string() } else { r.stdout.trim().to_string() };
                Ok((out == "device", if out.is_empty() { "no output".into() } else { out }))
            });
        }
        let ok = !steps.is_empty() && steps.iter().all(|s| s["ok"] == true);
        Ok(json!({"ok": ok, "steps": steps}))
    }

    fn clean_device(dev: &Map<String, Value>, partial: bool) -> Map<String, Value> {
        let mut out = Map::new();
        for k in ["name", "device", "transport", "enabled", "label", "tcp_host", "tcp_port", "availability"] {
            if let Some(v) = dev.get(k) {
                let v = match (k, v) {
                    ("name" | "device", Value::String(s)) => json!(s.trim()),
                    _ => v.clone(),
                };
                out.insert(k.into(), v);
            }
        }
        if !partial {
            out.entry("transport").or_insert(json!("adb"));
            out.entry("enabled").or_insert(json!(true));
        }
        out
    }

    fn edit_devices(
        &self,
        new_name: Option<String>,
        group: Option<&str>,
        old_name: Option<&str>,
        removing: bool,
        mutate: impl FnOnce(&mut Vec<Value>) -> Result<(), ServiceError>,
    ) -> Reply {
        let _g = self.cfg_lock.lock().unwrap();
        let mut cfg = self.cfg_or_defaults();
        let mut devices = cfg.get("devices").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut domains: Vec<Map<String, Value>> =
            cfg.get("domains").and_then(Value::as_array).map(|a| a.iter().filter_map(|d| d.as_object().cloned()).collect()).unwrap_or_default();
        mutate(&mut devices)?;
        let members = |d: &Map<String, Value>| -> Vec<Value> { d.get("members").and_then(Value::as_array).cloned().unwrap_or_default() };
        if let (Some(old), Some(new)) = (old_name, new_name.as_deref()) {
            if old != new {
                for d in domains.iter_mut() {
                    let m: Vec<Value> = members(d).into_iter().map(|x| if x == old { json!(new) } else { x }).collect();
                    d.insert("members".into(), json!(m));
                }
            }
        }
        let final_name = new_name.clone().or(old_name.map(str::to_string));
        if removing {
            for d in domains.iter_mut() {
                let m: Vec<Value> = members(d).into_iter().filter(|x| Some(x.as_str().unwrap_or("")) != old_name).collect();
                d.insert("members".into(), json!(m));
            }
            domains.retain(|d| !members(d).is_empty());
        } else if let (Some(group), Some(name)) = (group, final_name.as_deref()) {
            for d in domains.iter_mut() {
                let m: Vec<Value> = members(d).into_iter().filter(|x| x != name).collect();
                d.insert("members".into(), json!(m));
            }
            domains.retain(|d| !members(d).is_empty());
            if !group.is_empty() && group != "none" {
                if let Some(d) = domains.iter_mut().find(|d| d.get("name").and_then(Value::as_str) == Some(group)) {
                    let mut m = members(d);
                    m.push(json!(name));
                    d.insert("members".into(), json!(m));
                } else {
                    domains.push(json!({"name": group, "members": [name], "grace_s": 8.0, "fail_threshold": 3}).as_object().unwrap().clone());
                }
            }
        }
        cfg.insert("devices".into(), json!(devices));
        cfg.insert("domains".into(), json!(domains));
        let problems = config::validate(&cfg);
        if !problems.is_empty() {
            return Err(ServiceError { status: 422, message: "that device is not valid".into(), problems });
        }
        config::save_config(&self.config_path, &cfg).map_err(cfg_err)?;
        Ok(json!({"saved": true, "restart_required": ["devices"]}))
    }

    pub fn add_device(&self, dev: &Map<String, Value>, group: Option<&str>) -> Reply {
        let clean = Self::clean_device(dev, false);
        let name = clean.get("name").and_then(Value::as_str).map(str::to_string);
        self.edit_devices(name, group, None, false, |devices| {
            devices.push(Value::Object(clean));
            Ok(())
        })
    }

    pub fn update_device(&self, name: &str, dev: &Map<String, Value>, group: Option<&str>) -> Reply {
        let clean = Self::clean_device(dev, true);
        let new_name = clean.get("name").and_then(Value::as_str).map(str::to_string).or(Some(name.to_string()));
        self.edit_devices(new_name, group, Some(name), false, |devices| {
            for d in devices.iter_mut() {
                if d.get("name").and_then(Value::as_str) == Some(name) {
                    if let Some(obj) = d.as_object_mut() {
                        for (k, v) in &clean {
                            obj.insert(k.clone(), v.clone());
                        }
                    }
                    return Ok(());
                }
            }
            Err(ServiceError::new(format!("unknown device {}", pyfmt::str_repr(name)), 404))
        })
    }

    pub fn delete_device(&self, name: &str) -> Reply {
        self.edit_devices(None, None, Some(name), true, |devices| {
            let before = devices.len();
            devices.retain(|d| d.get("name").and_then(Value::as_str) != Some(name));
            if devices.len() == before {
                return Err(ServiceError::new(format!("unknown device {}", pyfmt::str_repr(name)), 404));
            }
            Ok(())
        })
    }

    // ------------------------------------------------------------ key, misc

    pub fn key_info(&self, reveal: bool) -> Reply {
        let meta = std::fs::metadata(&self.key_path);
        let age = meta.as_ref().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).map(|d| d.as_secs() / 86400);
        let mut out = json!({"exists": meta.is_ok(), "age_days": age});
        if reveal {
            let key = config::read_key_file(&self.key_path, 32).map_err(|e| ServiceError::new(e.to_string(), 404))?;
            out["key"] = json!(String::from_utf8_lossy(&key));
        }
        Ok(out)
    }

    pub fn rotate_key(&self) -> Reply {
        let new_hex = copyclip_core::proto::new_key_hex();
        copyclip_core::fsutil::write_atomic(&self.key_path, ".key-", new_hex.as_bytes()).map_err(|e| ServiceError::new(e.to_string(), 500))?;
        let pushed = self.hub.apply_key(&new_hex);
        if let Some(p) = &self.push {
            p.set_key(new_hex.into_bytes());
        }
        log::info!(target: LOG, "shared key rotated; {} connected device(s) updated", pushed.len());
        Ok(json!({"rotated": true, "updated_devices": pushed}))
    }

    /// Open the download page in the default browser. The address is fixed, so the page cannot make the app open anything else.
    pub fn open_releases(&self) -> Reply {
        copyclip_platform::shell::open_path(Path::new(RELEASES_PAGE)).map_err(|e| ServiceError::new(e, 500))?;
        Ok(json!({"opened": true}))
    }

    /// Start the download of the installer for a release in the default browser. Only an exact version tag is accepted.
    pub fn open_installer(&self, tag: &str) -> Reply {
        let url = installer_url(tag).ok_or_else(|| ServiceError::bad("that is not a release version"))?;
        copyclip_platform::shell::open_path(Path::new(&url)).map_err(|e| ServiceError::new(e, 500))?;
        Ok(json!({"opened": true}))
    }

    pub fn open_folder(&self, which: &str) -> Reply {
        let cfg = self.cfg_or_defaults();
        let target = if which == "logs" {
            self.logs_dir.clone()
        } else {
            copyclip_core::folders::resolve(&cfg, which, &default_screenshot_base())
                .ok_or_else(|| ServiceError::new(format!("unknown folder {}", pyfmt::str_repr(which)), 404))?
        };
        std::fs::create_dir_all(&target).map_err(|e| ServiceError::new(format!("could not open {}: {e}", target.display()), 500))?;
        open_path(&target).map_err(|e| ServiceError::new(format!("could not open {}: {e}", target.display()), 500))?;
        Ok(json!({"opened": target.to_string_lossy()}))
    }

    /// The picture folders worth a button, with the sources that share each one. See copyclip_core::folders.
    pub fn folders(&self) -> Reply {
        let cfg = self.cfg_or_defaults();
        let list: Vec<Value> = copyclip_core::folders::distinct(&cfg, &default_screenshot_base())
            .into_iter()
            .map(|f| json!({"path": f.path.to_string_lossy(), "exists": f.path.is_dir(), "open": f.sources[0], "sources": f.sources}))
            .collect();
        Ok(json!({"folders": list}))
    }

    /// Set whether a device is expected to be online all the time. Stored in the config, so it survives a new browser profile and a reinstall.
    pub fn device_availability(&self, name: &str, value: &str) -> Reply {
        if !["always", "occasional"].contains(&value) {
            return Err(ServiceError::bad("availability must be always or occasional"));
        }
        self.known_node(name)?;
        let _g = self.cfg_lock.lock().unwrap();
        let mut cfg = self.cfg_or_defaults();
        let mut devices = cfg.get("devices").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut found = false;
        for d in devices.iter_mut() {
            if d.get("name").and_then(Value::as_str) == Some(name) {
                if let Some(o) = d.as_object_mut() {
                    o.insert("availability".into(), json!(value));
                    found = true;
                }
            }
        }
        if !found {
            return Err(ServiceError::new(format!("unknown device {}", pyfmt::str_repr(name)), 404));
        }
        cfg.insert("devices".into(), Value::Array(devices));
        config::save_config(&self.config_path, &cfg).map_err(cfg_err)?;
        log::info!(target: LOG, "device {name} availability set to {value}");
        Ok(json!({"name": name, "availability": value}))
    }

    pub fn send_clipboard(&self) -> Reply {
        let laptop = self.hub.node("laptop").ok_or_else(|| ServiceError::new("clipboard access is not available in this mode", 501))?;
        let text = laptop.read_text().filter(|t| !t.is_empty()).ok_or_else(|| ServiceError::bad("the clipboard holds no text to send"))?;
        let n = text.chars().count();
        self.hub.submit_clip(ClipPayload::from_text(&text, "laptop"));
        Ok(json!({"sent": n}))
    }

    pub fn pick_folder(&self, initial: &str) -> Reply {
        let f = self.hooks.pick_folder.as_ref().ok_or_else(|| ServiceError::new("folder picking is not available in this mode", 501))?;
        Ok(json!({"path": f(initial).unwrap_or_default()}))
    }

    pub fn navigate(&self, route: &str) -> Reply {
        if !SCREENS.contains(&route) {
            return Err(ServiceError::new(format!("unknown screen {}", pyfmt::str_repr(route)), 404));
        }
        let mut nav = self.nav.lock().unwrap();
        *nav = (route.into(), nav.1 + 1);
        Ok(json!({"route": route}))
    }

    pub fn open_window(&self, route: &str) -> Reply {
        if !SCREENS.contains(&route) {
            return Err(ServiceError::new(format!("unknown screen {}", pyfmt::str_repr(route)), 404));
        }
        let f = self.hooks.open_window.as_ref().ok_or_else(|| ServiceError::new("opening windows is not available in this mode", 501))?;
        f(route);
        Ok(json!({"opened": route}))
    }

    pub fn quit(self: &Arc<Self>) -> Reply {
        if self.hooks.quit.is_none() {
            return Err(ServiceError::new("quit is not available in this mode", 501));
        }
        let me = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            if let Some(q) = &me.hooks.quit {
                q();
            }
        });
        Ok(json!({"quitting": true}))
    }

    pub fn restart(self: &Arc<Self>) -> Reply {
        if self.hooks.restart.is_none() {
            return Err(ServiceError::new("restart is not available in this mode", 501));
        }
        let me = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            if let Some(r) = &me.hooks.restart {
                r();
            }
        });
        Ok(json!({"restarting": true}))
    }
}

fn cfg_err(e: ConfigError) -> ServiceError {
    ServiceError { status: 422, message: "invalid configuration".into(), problems: e.0 }
}

#[cfg(windows)]
fn open_path(p: &Path) -> Result<(), String> {
    copyclip_platform::shell::open_path(p)
}

#[cfg(not(windows))]
fn open_path(_p: &Path) -> Result<(), String> {
    Err("not supported".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installer_address_accepts_only_exact_version_tags() {
        assert_eq!(
            installer_url("v4.0.0-alpha.4").as_deref(),
            Some("https://github.com/Arora-Sir/CopyClip/releases/download/v4.0.0-alpha.4/CopyClip_4.0.0-alpha.4_x64-setup.exe")
        );
        assert_eq!(installer_url("v4.1.0").as_deref(), Some("https://github.com/Arora-Sir/CopyClip/releases/download/v4.1.0/CopyClip_4.1.0_x64-setup.exe"));
        for bad in [
            "",
            "4.0.0",
            "v4.0",
            "v4.0.0.1",
            "v4.0.0-alpha",
            "v4.0.0-Alpha.1",
            "v4.0.0-alpha.1/x",
            "v4.0.0/../x",
            "v4.0.0?x=1",
            "v4.0.0 ",
            "v4.0.0-alpha.1.2",
            "v-1.0.0",
            "v4.0.0-.1",
            "v99999.0.0",
        ] {
            assert_eq!(installer_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn log_parsing_folds_repeats_and_attaches_detail() {
        let text = "2026-11-25 10:00:00 WARNING copyclip.x: boom\nTraceback line\n2026-11-25 10:00:01 WARNING copyclip.x: (previous message repeated 4 more times)\n2026-11-25 10:00:02 INFO    copyclip.y: ok\n2026-11-25 10:00:03 INFO    copyclip.y: ok\n";
        let e = parse_log_text(text);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0]["count"], 5);
        assert_eq!(e[0]["detail"], "Traceback line\n");
        assert_eq!(e[1]["count"], 2);
        assert_eq!(e[1]["ts_last"], "2026-11-25 10:00:03");
    }
}
