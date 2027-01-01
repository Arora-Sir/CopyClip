//! Configuration: defaults, validation, migration, key files and the atomic save.
//!
//! NOTE: The config stays a JSON object end to end, so unknown keys and `_` notes survive a save.
//! NOTE: Validation messages are the exact strings the window shows, pinned by tests/vectors/config.json.
//! NOTE: `Settings` is the typed view the daemon runs on, built only from a config that validated.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::pyfmt;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}", .0.join("; "))]
pub struct ConfigError(pub Vec<String>);

pub const LOG_LEVELS: [&str; 4] = ["DEBUG", "INFO", "WARNING", "ERROR"];
pub const TRAY_CLICK_MODES: [&str; 2] = ["window", "flyout"];

/// Keys Hub::reload_config can apply to a running daemon. Everything else needs a restart.
pub const HOT_RELOADABLE: [&str; 23] = [
    "allow_images",
    "max_chars",
    "max_image_bytes",
    "allow_sensitive",
    "sensitive_wipe_s",
    "direct_password_sync",
    "allow_recopy",
    "adopt_on_connect",
    "allow_non_text",
    "filter_screenshot_previews",
    "denylist_regex",
    "ack_timeout_s",
    "screenshot_backup_dir",
    "screenshot_backup_include_devices",
    "screenshot_device_subfolders",
    "device_screenshot_paths",
    "screenshot_exclude_from_history",
    "camera_backup",
    "camera_backup_dir",
    "camera_device_subfolders",
    "autostart",
    "activity_previews",
    "tray_left_click",
];

/// Settings only the Rust hub knows. They stay out of HOT_RELOADABLE and the defaults, which are checked against the Python hub's vectors, and the Python hub ignores them.
pub const RUST_HOT_RELOADABLE: [&str; 1] = ["hotkeys"];

pub fn is_hot_reloadable(key: &str) -> bool {
    HOT_RELOADABLE.contains(&key) || RUST_HOT_RELOADABLE.contains(&key)
}

pub fn default_config() -> Map<String, Value> {
    let v = json!({
        "devices": [],
        "domains": [],
        "adb": "adb",
        "dex": "bin/clipbridge.dex",
        "key_file": "copyclip.key",
        "state_dir": "state",
        "max_chars": 800000,
        "denylist_regex": [],
        "allow_non_text": false,
        "allow_images": false,
        "max_image_bytes": 62914560,
        "image_chunk_bytes": 49152,
        "allow_sensitive": false,
        "sensitive_wipe_s": 10.0,
        "direct_password_sync": false,
        "screenshot_backup_dir": "",
        "screenshot_backup_include_devices": true,
        "screenshot_device_subfolders": true,
        "device_screenshot_paths": {},
        "screenshot_exclude_from_history": true,
        "camera_backup": true,
        "camera_backup_dir": "",
        "camera_device_subfolders": false,
        "allow_recopy": true,
        "adopt_on_connect": false,
        "filter_screenshot_previews": true,
        "hub_ip": "",
        "push_port": 8387,
        "dedup_ttl_s": 90.0,
        "reconnect_min_s": 1.0,
        "reconnect_max_s": 30.0,
        "idle_ping_s": 60.0,
        "ack_timeout_s": 4.0,
        "log_level": "INFO",
        "autostart": true,
        "activity_previews": true,
        "tray_left_click": "window"
    });
    match v {
        Value::Object(m) => m,
        _ => unreachable!(),
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|x| x != 0.0).unwrap_or(true),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// Accept the version 1 single-device config (flat `device` and `transport`).
pub fn migrate(mut cfg: Map<String, Value>) -> Map<String, Value> {
    if truthy(cfg.get("devices")) || !truthy(cfg.get("device")) {
        return cfg;
    }
    let legacy = cfg.get("device").cloned().unwrap_or(Value::Null);
    let dev = json!({
        "name": "phone",
        "transport": cfg.get("transport").cloned().unwrap_or_else(|| json!("adb")),
        "device": legacy,
        "tcp_host": cfg.get("tcp_host").cloned().unwrap_or(Value::Null),
        "tcp_port": cfg.get("tcp_port").cloned().unwrap_or(Value::Null),
        "enabled": true
    });
    cfg.insert("devices".into(), Value::Array(vec![dev]));
    cfg
}

pub fn with_defaults(raw: &Map<String, Value>) -> Map<String, Value> {
    let mut cfg = default_config();
    for (k, v) in raw {
        cfg.insert(k.clone(), v.clone());
    }
    migrate(cfg)
}

fn basename(path: &Path) -> String {
    path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Read, default, migrate and optionally validate. A missing file is an empty config.
pub fn load_config(path: &Path, validate_values: bool) -> Result<Map<String, Value>, ConfigError> {
    let mut raw = Map::new();
    if path.is_file() {
        let text = std::fs::read(path).map_err(|e| ConfigError(vec![format!("cannot read {}: {e}", path.display())]))?;
        let text = String::from_utf8_lossy(&text);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let loaded: Value = serde_json::from_str(text).map_err(|e| ConfigError(vec![format!("{} is not valid JSON: {e}", basename(path))]))?;
        match loaded {
            Value::Object(m) => raw = m,
            _ => return Err(ConfigError(vec![format!("{} must hold a JSON object", basename(path))])),
        }
    }
    let cfg = with_defaults(&raw);
    if validate_values {
        let problems = validate(&cfg);
        if !problems.is_empty() {
            return Err(ConfigError(problems));
        }
    }
    Ok(cfg)
}

/// Atomic write: temp file in the same folder, flush to disk, replace. Refuses an invalid config.
pub fn save_config(path: &Path, cfg: &Map<String, Value>) -> Result<(), ConfigError> {
    let problems = validate(cfg);
    if !problems.is_empty() {
        return Err(ConfigError(problems));
    }
    let text = to_python_json(&Value::Object(cfg.clone()));
    crate::fsutil::write_atomic(path, ".config-", text.as_bytes()).map_err(|e| ConfigError(vec![format!("cannot write {}: {e}", path.display())]))
}

/// `json.dumps(value, indent=2)` with Python's default ensure_ascii, so saved files look the same from either build.
pub fn to_python_json(value: &Value) -> String {
    let mut out = Vec::new();
    let fmt = AsciiPretty(serde_json::ser::PrettyFormatter::with_indent(b"  "));
    let mut ser = serde_json::Serializer::with_formatter(&mut out, fmt);
    serde::Serialize::serialize(value, &mut ser).expect("serialising a Value cannot fail");
    String::from_utf8(out).expect("ASCII output")
}

struct AsciiPretty<'a>(serde_json::ser::PrettyFormatter<'a>);

impl serde_json::ser::Formatter for AsciiPretty<'_> {
    fn write_string_fragment<W: ?Sized + Write>(&mut self, w: &mut W, fragment: &str) -> std::io::Result<()> {
        for c in fragment.chars() {
            if c.is_ascii() {
                w.write_all(&[c as u8])?;
            } else {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    write!(w, "\\u{:04x}", u)?;
                }
            }
        }
        Ok(())
    }
    fn begin_array<W: ?Sized + Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0.begin_array(w)
    }
    fn end_array<W: ?Sized + Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0.end_array(w)
    }
    fn begin_array_value<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> std::io::Result<()> {
        self.0.begin_array_value(w, first)
    }
    fn end_array_value<W: ?Sized + Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0.end_array_value(w)
    }
    fn begin_object<W: ?Sized + Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0.begin_object(w)
    }
    fn end_object<W: ?Sized + Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0.end_object(w)
    }
    fn begin_object_key<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> std::io::Result<()> {
        self.0.begin_object_key(w, first)
    }
    fn begin_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0.begin_object_value(w)
    }
    fn end_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0.end_object_value(w)
    }
}

// ------------------------------------------------------------------ validation

fn is_int(v: &Value) -> bool {
    matches!(v, Value::Number(n) if n.is_i64() || n.is_u64())
}

fn num(cfg: &Map<String, Value>, key: &str, lo: f64, hi: f64, problems: &mut Vec<String>, integer: bool) {
    let v = cfg.get(key);
    let ok_type = match v {
        Some(Value::Number(_)) => !integer || is_int(v.unwrap()),
        _ => false,
    };
    if !ok_type {
        problems.push(format!("{key} must be {}", if integer { "an integer" } else { "a number" }));
        return;
    }
    let Some(Value::Number(n)) = v else { return };
    let x = n.as_f64().unwrap_or(f64::NAN);
    if !(lo <= x && x <= hi) {
        problems.push(format!("{key} must be between {} and {} (got {})", pyfmt::g(lo), pyfmt::g(hi), pyfmt::json_number(n)));
    }
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 32 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Every problem found, as the strings the window shows. Empty means valid.
pub fn validate(cfg: &Map<String, Value>) -> Vec<String> {
    let mut p = Vec::new();
    for key in [
        "allow_non_text",
        "allow_images",
        "allow_sensitive",
        "direct_password_sync",
        "screenshot_backup_include_devices",
        "screenshot_device_subfolders",
        "screenshot_exclude_from_history",
        "camera_backup",
        "camera_device_subfolders",
        "allow_recopy",
        "adopt_on_connect",
        "autostart",
        "activity_previews",
        "filter_screenshot_previews",
    ] {
        if !matches!(cfg.get(key), Some(Value::Bool(_))) {
            p.push(format!("{key} must be true or false"));
        }
    }
    num(cfg, "max_chars", 1.0, 50_000_000.0, &mut p, true);
    num(cfg, "max_image_bytes", 1.0, 1_073_741_824.0, &mut p, true);
    num(cfg, "image_chunk_bytes", 1024.0, 1_048_576.0, &mut p, true);
    num(cfg, "sensitive_wipe_s", 1.0, 3600.0, &mut p, false);
    num(cfg, "push_port", 1024.0, 65535.0, &mut p, true);
    num(cfg, "dedup_ttl_s", 1.0, 86400.0, &mut p, false);
    num(cfg, "reconnect_min_s", 0.1, 3600.0, &mut p, false);
    num(cfg, "reconnect_max_s", 0.1, 3600.0, &mut p, false);
    num(cfg, "idle_ping_s", 1.0, 3600.0, &mut p, false);
    num(cfg, "ack_timeout_s", 0.5, 120.0, &mut p, false);
    if let (Some(Value::Number(a)), Some(Value::Number(b))) = (cfg.get("reconnect_min_s"), cfg.get("reconnect_max_s")) {
        if a.as_f64().unwrap_or(0.0) > b.as_f64().unwrap_or(0.0) {
            p.push("reconnect_min_s must not exceed reconnect_max_s".into());
        }
    }
    let level_ok = matches!(cfg.get("log_level"), Some(Value::String(s)) if LOG_LEVELS.contains(&s.to_uppercase().as_str()));
    if !level_ok {
        p.push(format!("log_level must be one of {}", LOG_LEVELS.join(", ")));
    }
    let click_ok = matches!(cfg.get("tray_left_click"), Some(Value::String(s)) if TRAY_CLICK_MODES.contains(&s.as_str()));
    if !click_ok {
        p.push(format!("tray_left_click must be one of {}", TRAY_CLICK_MODES.join(", ")));
    }
    for key in ["adb", "dex", "key_file", "state_dir", "hub_ip", "screenshot_backup_dir", "camera_backup_dir"] {
        if !matches!(cfg.get(key), Some(Value::String(_))) {
            p.push(format!("{key} must be text"));
        }
    }
    match cfg.get("denylist_regex") {
        Some(Value::Array(items)) if items.iter().all(Value::is_string) => {
            for item in items {
                let pattern = item.as_str().unwrap_or_default();
                if let Err(e) = fancy_regex::Regex::new(pattern) {
                    p.push(format!("denylist_regex pattern {} is invalid: {e}", pyfmt::str_repr(pattern)));
                }
            }
        }
        _ => p.push("denylist_regex must be a list of patterns".into()),
    }
    let paths_ok = matches!(cfg.get("device_screenshot_paths"), Some(Value::Object(m)) if m.values().all(Value::is_string));
    if !paths_ok {
        p.push("device_screenshot_paths must map device names to folders".into());
    }
    p.extend(validate_devices(cfg));
    p
}

fn validate_devices(cfg: &Map<String, Value>) -> Vec<String> {
    let mut p = Vec::new();
    let Some(Value::Array(devices)) = cfg.get("devices") else {
        return vec!["devices must be a list".into()];
    };
    let mut names: Vec<String> = Vec::new();
    for (i, dev) in devices.iter().enumerate() {
        let mut label = format!("devices[{i}]");
        let Value::Object(dev) = dev else {
            p.push(format!("{label} must be an object"));
            continue;
        };
        match dev.get("name") {
            Some(Value::String(name)) if valid_name(name) => {
                label = format!("device {}", pyfmt::str_repr(name));
                if names.contains(name) {
                    p.push(format!("duplicate device name {}", pyfmt::str_repr(name)));
                }
                names.push(name.clone());
                if name == "laptop" {
                    p.push("device name 'laptop' is reserved for this PC".into());
                }
            }
            _ => p.push(format!("{label}.name must be 1-32 letters, digits, '-' or '_'")),
        }
        let transport_ok = match dev.get("transport") {
            None => true,
            Some(Value::String(t)) => t == "adb" || t == "tcp",
            _ => false,
        };
        if !transport_ok {
            p.push(format!("{label}: transport must be 'adb' or 'tcp'"));
        }
        let addr_ok = matches!(dev.get("device"), Some(Value::String(a)) if !a.trim().is_empty());
        if !addr_ok {
            p.push(format!("{label}: device address is required"));
        }
        if let Some(v) = dev.get("enabled") {
            if !v.is_boolean() {
                p.push(format!("{label}: enabled must be true or false"));
            }
        }
        if let Some(v) = dev.get("availability") {
            if !matches!(v, Value::String(s) if s == "always" || s == "occasional") {
                p.push(format!("{label}: availability must be 'always' or 'occasional'"));
            }
        }
        if let Some(v) = dev.get("label") {
            let ok = matches!(v, Value::String(s) if s.chars().count() <= 60);
            if !ok {
                p.push(format!("{label}: label must be text of at most 60 characters"));
            }
        }
    }
    let Some(Value::Array(domains)) = cfg.get("domains") else {
        p.push("domains must be a list".into());
        return p;
    };
    for spec in domains {
        let name = match spec {
            Value::Object(o) => match o.get("name") {
                Some(Value::String(n)) => n.clone(),
                _ => {
                    p.push("every domain needs a name".into());
                    continue;
                }
            },
            _ => {
                p.push("every domain needs a name".into());
                continue;
            }
        };
        let members = match spec.get("members") {
            Some(Value::Array(m)) if !m.is_empty() => m,
            _ => {
                p.push(format!("domain {} needs a non-empty members list", pyfmt::str_repr(&name)));
                continue;
            }
        };
        for m in members {
            let known = matches!(m, Value::String(s) if names.contains(s));
            if !known {
                p.push(format!("domain {} lists unknown device {}", pyfmt::str_repr(&name), pyfmt::value_repr(m)));
            }
        }
    }
    p
}

/// (applied live, restart required) for the keys that differ between two configs.
pub fn classify_changes(old: &Map<String, Value>, new: &Map<String, Value>) -> (Vec<String>, Vec<String>) {
    let keys: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    let mut live = Vec::new();
    let mut restart = Vec::new();
    for key in keys {
        if key.starts_with('_') || old.get(key) == new.get(key) {
            continue;
        }
        if is_hot_reloadable(key) {
            live.push(key.clone());
        } else {
            restart.push(key.clone());
        }
    }
    (live, restart)
}

/// The shared key as bytes: the file's text with ASCII whitespace stripped, at least `min_bytes` long.
pub fn read_key_file(path: &Path, min_bytes: usize) -> Result<Vec<u8>, ConfigError> {
    let raw = std::fs::read(path).map_err(|e| ConfigError(vec![format!("{} cannot be read: {e}", path.display())]))?;
    let key = trim_ascii(&raw).to_vec();
    if key.len() < min_bytes {
        return Err(ConfigError(vec![format!("{} is too short; use at least {min_bytes} bytes", basename(path))]));
    }
    Ok(key)
}

fn trim_ascii(b: &[u8]) -> &[u8] {
    let ws = |c: &u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
    let start = b.iter().position(|c| !ws(c)).unwrap_or(b.len());
    let end = b.iter().rposition(|c| !ws(c)).map(|i| i + 1).unwrap_or(start);
    &b[start..end]
}

/// This PC's Tailscale IPv4 (100.64.0.0/10), or empty when none is visible.
pub fn detect_tailscale_ip() -> String {
    use std::net::ToSocketAddrs;
    let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "localhost".into());
    let Ok(addrs) = (host.as_str(), 0).to_socket_addrs() else { return String::new() };
    for a in addrs {
        if let std::net::IpAddr::V4(v4) = a.ip() {
            let o = v4.octets();
            if o[0] == 100 && (64..=127).contains(&o[1]) {
                return v4.to_string();
            }
        }
    }
    String::new()
}

pub fn resolve_hub_ip(cfg: &Map<String, Value>) -> String {
    match cfg.get("hub_ip") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => detect_tailscale_ip(),
    }
}

// ------------------------------------------------------------------ typed view

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceSpec {
    pub name: String,
    pub transport: String,
    pub device: String,
    pub enabled: bool,
    pub label: Option<String>,
    pub tcp_host: Option<String>,
    pub tcp_port: Option<u16>,
    pub availability: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DomainSpec {
    pub name: String,
    pub members: Vec<String>,
    pub grace_s: f64,
    pub fail_threshold: u32,
}

/// The validated config as the daemon uses it. Paths are resolved against `base`.
#[derive(Debug, Clone)]
pub struct Settings {
    pub raw: Map<String, Value>,
    pub base: PathBuf,
    pub devices: Vec<DeviceSpec>,
    pub domains: Vec<DomainSpec>,
}

fn f(m: &Map<String, Value>, k: &str) -> f64 {
    m.get(k).and_then(Value::as_f64).unwrap_or_default()
}

fn b(m: &Map<String, Value>, k: &str) -> bool {
    m.get(k).and_then(Value::as_bool).unwrap_or_default()
}

fn s<'a>(m: &'a Map<String, Value>, k: &str) -> &'a str {
    m.get(k).and_then(Value::as_str).unwrap_or_default()
}

impl Settings {
    pub fn new(raw: Map<String, Value>, base: impl Into<PathBuf>) -> Self {
        let devices = raw
            .get("devices")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_object)
                    .map(|d| DeviceSpec {
                        name: s(d, "name").to_string(),
                        transport: d.get("transport").and_then(Value::as_str).unwrap_or("adb").to_string(),
                        device: s(d, "device").trim().to_string(),
                        enabled: d.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                        label: d.get("label").and_then(Value::as_str).map(str::to_string),
                        tcp_host: d.get("tcp_host").and_then(Value::as_str).filter(|h| !h.is_empty()).map(str::to_string),
                        tcp_port: d.get("tcp_port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()),
                        availability: d.get("availability").and_then(Value::as_str).filter(|a| !a.is_empty()).unwrap_or("always").to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let domains = raw
            .get("domains")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_object)
                    .map(|d| DomainSpec {
                        name: s(d, "name").to_string(),
                        members: d
                            .get("members")
                            .and_then(Value::as_array)
                            .map(|m| m.iter().filter_map(Value::as_str).map(str::to_string).collect())
                            .unwrap_or_default(),
                        grace_s: d.get("grace_s").and_then(Value::as_f64).unwrap_or(8.0),
                        fail_threshold: d.get("fail_threshold").and_then(Value::as_u64).unwrap_or(3) as u32,
                    })
                    .collect()
            })
            .unwrap_or_default();
        Settings { raw, base: base.into(), devices, domains }
    }

    pub fn path(&self, key: &str) -> PathBuf {
        self.base.join(s(&self.raw, key))
    }
    pub fn text(&self, key: &str) -> &str {
        s(&self.raw, key)
    }
    pub fn flag(&self, key: &str) -> bool {
        b(&self.raw, key)
    }
    pub fn number(&self, key: &str) -> f64 {
        f(&self.raw, key)
    }
    pub fn integer(&self, key: &str) -> u64 {
        self.raw.get(key).and_then(Value::as_u64).unwrap_or_else(|| f(&self.raw, key) as u64)
    }
    pub fn state_dir(&self) -> PathBuf {
        self.path("state_dir")
    }
    pub fn device_screenshot_paths(&self) -> Vec<(String, String)> {
        self.raw
            .get("device_screenshot_paths")
            .and_then(Value::as_object)
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string())).collect())
            .unwrap_or_default()
    }
    pub fn denylist(&self) -> Vec<String> {
        self.raw.get("denylist_regex").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vectors() -> Value {
        serde_json::from_str(include_str!("../../../../tests/vectors/config.json")).unwrap()
    }

    #[test]
    fn the_example_config_is_valid() {
        let raw: Value = serde_json::from_str(include_str!("../../../../config.example.json")).unwrap();
        let settings: Map<String, Value> = raw.as_object().unwrap().iter().filter(|(k, _)| !k.starts_with('_')).map(|(k, v)| (k.clone(), v.clone())).collect();
        assert_eq!(validate(&with_defaults(&settings)), Vec::<String>::new());
    }

    #[test]
    fn defaults_match_python() {
        let v = vectors();
        let want = v["defaults"].as_object().unwrap();
        let got = default_config();
        assert_eq!(got.keys().collect::<Vec<_>>(), want.keys().collect::<Vec<_>>());
        for (k, w) in want {
            assert_eq!(&got[k], w, "{k}");
        }
        let mut hot: Vec<&str> = HOT_RELOADABLE.to_vec();
        hot.sort();
        let want_hot: Vec<&str> = v["hot_reloadable"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        assert_eq!(hot, want_hot);
    }

    #[test]
    fn validation_vectors() {
        for case in vectors()["cases"].as_array().unwrap() {
            let raw = case["raw"].as_object().unwrap();
            let got = validate(&with_defaults(raw));
            let want: Vec<&str> = case["problems"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
            assert_eq!(got.len(), want.len(), "{}: {got:?}", case["name"]);
            for (g, w) in got.iter().zip(&want) {
                if w.starts_with("denylist_regex pattern") {
                    // The regex engine's own error text differs between Python and Rust, the rest must match.
                    let prefix = &w[..w.find("is invalid:").unwrap() + "is invalid:".len()];
                    assert!(g.starts_with(prefix), "{}: {g} vs {w}", case["name"]);
                } else {
                    assert_eq!(g, w, "{}", case["name"]);
                }
            }
        }
    }

    #[test]
    fn migration_and_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, r#"{"device": "100.64.0.11:5555", "_note": "kept", "zeta": 1, "hub_ip": "é"}"#).unwrap();
        let cfg = load_config(&path, true).unwrap();
        assert_eq!(cfg["devices"][0]["name"], "phone");
        save_config(&path, &cfg).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"_note\": \"kept\""));
        assert!(text.contains("\\u00e9"), "non-ASCII escaped like Python");
        let again = load_config(&path, true).unwrap();
        assert_eq!(again["zeta"], 1);
    }

    #[test]
    fn availability_is_always_or_occasional() {
        let dev = |a: Value| {
            let raw: Map<String, Value> = json!({"devices": [{"name": "pixel", "device": "100.1.1.1:5555", "availability": a}]}).as_object().unwrap().clone();
            validate(&with_defaults(&raw))
        };
        assert!(dev(json!("always")).is_empty());
        assert!(dev(json!("occasional")).is_empty());
        for bad in [json!("sometimes"), json!(true), json!(1), json!(null)] {
            let problems = dev(bad.clone());
            assert_eq!(problems.len(), 1, "{bad}: {problems:?}");
            assert!(problems[0].contains("availability must be"));
        }
    }

    #[test]
    fn classify() {
        let old = default_config();
        let mut new = old.clone();
        new.insert("max_chars".into(), json!(5));
        new.insert("push_port".into(), json!(9000));
        new.insert("_x".into(), json!(1));
        assert_eq!(classify_changes(&old, &new), (vec!["max_chars".to_string()], vec!["push_port".to_string()]));
    }

    #[test]
    fn key_file_rules() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("copyclip.key");
        std::fs::write(&p, "  short \n").unwrap();
        assert!(read_key_file(&p, 32).unwrap_err().0[0].contains("too short"));
        std::fs::write(&p, format!("{}\r\n", "a".repeat(64))).unwrap();
        assert_eq!(read_key_file(&p, 32).unwrap(), "a".repeat(64).as_bytes());
    }
}
