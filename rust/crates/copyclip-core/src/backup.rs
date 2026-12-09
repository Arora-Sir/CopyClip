//! The settings backup file: what goes into it, how it is protected, and what a restore may take from it.
//!
//! NOTE: The pairing key travels only inside a password protected file, and a key found in a plain file is ignored.
//! NOTE: A restore never takes a program or data location from the file, because `adb` names a program that CopyClip runs.
//! NOTE: Protection is AES-256-GCM with a key derived by PBKDF2-HMAC-SHA256, and the header is authenticated with the data.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use serde_json::{json, Map, Value};
use sha2::Sha256;

use crate::{config, hotkeys};

const FORMAT: &str = "copyclip-backup";
const FORMAT_SEALED: &str = "copyclip-backup-encrypted";
const VERSION: u64 = 1;
const KDF: &str = "PBKDF2-HMAC-SHA256";
const ITERATIONS: u32 = 310_000;
/// A crafted file must not keep the PC busy for minutes.
const ITERATION_RANGE: std::ops::RangeInclusive<u64> = 10_000..=5_000_000;
pub const MIN_PASSWORD: usize = 8;
pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Settings that describe this PC. They are left out of a backup and kept as they are on restore.
pub const MACHINE_KEYS: [&str; 4] = ["adb", "dex", "key_file", "state_dir"];

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Content {
    pub created: u64,
    pub app_version: String,
    pub settings: Map<String, Value>,
    pub ui: Map<String, Value>,
    pub logs: Map<String, Value>,
    pub pairing_key: Option<String>,
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum BackupError {
    #[error("this backup is password protected")]
    NeedsPassword,
    #[error("wrong password")]
    WrongPassword,
    #[error("the password needs at least {MIN_PASSWORD} characters")]
    WeakPassword,
    #[error("{0}")]
    Invalid(String),
}

fn invalid(what: &str) -> BackupError {
    BackupError::Invalid(what.to_string())
}

fn derive(password: &str, salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, iterations, &mut key);
    key
}

fn header(iterations: u64) -> Vec<u8> {
    format!("{FORMAT_SEALED}|{VERSION}|{KDF}|{iterations}").into_bytes()
}

fn plain_value(c: &Content, with_key: bool) -> Value {
    let mut settings = c.settings.clone();
    for k in MACHINE_KEYS {
        settings.remove(k);
    }
    let mut root =
        json!({"format": FORMAT, "version": VERSION, "app_version": c.app_version, "created": c.created, "settings": settings, "ui": c.ui, "logs": c.logs});
    if let (true, Some(key)) = (with_key, &c.pairing_key) {
        root["pairing_key"] = json!(key);
    }
    root
}

/// The file bytes. Without a password the pairing key is left out.
pub fn seal(content: &Content, password: Option<&str>) -> Result<Vec<u8>, BackupError> {
    seal_with(content, password, ITERATIONS)
}

fn seal_with(content: &Content, password: Option<&str>, iterations: u32) -> Result<Vec<u8>, BackupError> {
    let Some(password) = password else {
        return Ok(config::to_python_json(&plain_value(content, false)).into_bytes());
    };
    if password.chars().count() < MIN_PASSWORD {
        return Err(BackupError::WeakPassword);
    }
    let (mut salt, mut iv) = ([0u8; 16], [0u8; 12]);
    getrandom::fill(&mut salt).map_err(|_| invalid("no random source"))?;
    getrandom::fill(&mut iv).map_err(|_| invalid("no random source"))?;
    let plain = serde_json::to_vec(&plain_value(content, true)).map_err(|_| invalid("cannot encode the backup"))?;
    let cipher = Aes256Gcm::new_from_slice(&derive(password, &salt, iterations)).map_err(|_| invalid("cannot set up encryption"))?;
    let data = cipher.encrypt(&Nonce::from(iv), Payload { msg: &plain, aad: &header(iterations.into()) }).map_err(|_| invalid("encryption failed"))?;
    let root = json!({"format": FORMAT_SEALED, "version": VERSION, "kdf": KDF, "iterations": iterations,
        "salt": crate::b64::encode(&salt), "iv": crate::b64::encode(&iv), "data": crate::b64::encode(&data)});
    Ok(config::to_python_json(&root).into_bytes())
}

fn object(bytes: &[u8]) -> Result<Map<String, Value>, BackupError> {
    match serde_json::from_slice(bytes) {
        Ok(Value::Object(m)) => Ok(m),
        _ => Err(invalid("this is not a CopyClip backup")),
    }
}

fn unseal(root: &Map<String, Value>, password: &str) -> Result<Vec<u8>, BackupError> {
    let damaged = || invalid("the encrypted backup is damaged");
    if root.get("version").and_then(Value::as_u64) != Some(VERSION) || root.get("kdf").and_then(Value::as_str) != Some(KDF) {
        return Err(invalid("this backup was made by a newer CopyClip"));
    }
    let iterations = root.get("iterations").and_then(Value::as_u64).filter(|n| ITERATION_RANGE.contains(n)).ok_or_else(damaged)?;
    let field = |k: &str| root.get(k).and_then(Value::as_str).and_then(|s| crate::b64::decode_lenient(s).ok()).ok_or_else(damaged);
    let (salt, iv, data) = (field("salt")?, field("iv")?, field("data")?);
    if iv.len() != 12 {
        return Err(damaged());
    }
    let cipher = Aes256Gcm::new_from_slice(&derive(password, &salt, iterations as u32)).map_err(|_| damaged())?;
    // NOTE: A wrong password and a changed file fail the same check, so both report a wrong password.
    cipher
        .decrypt(&Nonce::try_from(iv.as_slice()).map_err(|_| damaged())?, Payload { msg: &data, aad: &header(iterations) })
        .map_err(|_| BackupError::WrongPassword)
}

pub fn open(bytes: &[u8], password: Option<&str>) -> Result<Content, BackupError> {
    let mut root = object(bytes)?;
    let sealed = root.get("format").and_then(Value::as_str) == Some(FORMAT_SEALED);
    if sealed {
        let password = password.filter(|p| !p.is_empty()).ok_or(BackupError::NeedsPassword)?;
        root = object(&unseal(&root, password)?)?;
    }
    if root.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(invalid("this is not a CopyClip backup"));
    }
    if root.get("version").and_then(Value::as_u64) != Some(VERSION) {
        return Err(invalid("this backup was made by a newer CopyClip"));
    }
    let map = |k: &str| root.get(k).and_then(Value::as_object).cloned().unwrap_or_default();
    let pairing_key = match root.get("pairing_key").and_then(Value::as_str).filter(|_| sealed) {
        Some(k) if (32..=256).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_graphic()) => Some(k.to_string()),
        Some(_) => return Err(invalid("the pairing key in this backup is not usable")),
        None => None,
    };
    let settings = map("settings");
    if settings.is_empty() {
        return Err(invalid("this backup holds no settings"));
    }
    Ok(Content {
        created: root.get("created").and_then(Value::as_u64).unwrap_or(0),
        app_version: root.get("app_version").and_then(Value::as_str).unwrap_or("").to_string(),
        settings,
        ui: map("ui"),
        logs: map("logs"),
        pairing_key,
    })
}

/// The config a restore writes: the backup's settings, with this PC's own locations, checked like any edit.
pub fn restored_config(current: &Map<String, Value>, content: &Content) -> Result<Map<String, Value>, Vec<String>> {
    let mut raw = content.settings.clone();
    for k in MACHINE_KEYS {
        match current.get(k) {
            Some(v) => raw.insert(k.to_string(), v.clone()),
            None => raw.remove(k),
        };
    }
    let new = config::with_defaults(&raw);
    let mut problems = config::validate(&new);
    if let Some(h) = new.get("hotkeys") {
        problems.extend(hotkeys::validate(h));
    }
    if problems.is_empty() {
        Ok(new)
    } else {
        Err(problems)
    }
}

/// What a person checks before restoring. A stranger's file would add that stranger's devices, so they are listed.
pub fn summary(content: &Content) -> Value {
    let s = &content.settings;
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let devices: Vec<Value> = s
        .get("devices")
        .and_then(Value::as_array)
        .map(|list| list.iter().map(|d| json!({"name": text(d, "name"), "address": text(d, "device")})).collect())
        .unwrap_or_default();
    let keys = s.get("hotkeys");
    let flag = |k: &str| s.get(k).and_then(Value::as_bool).unwrap_or(false);
    json!({
        "created": content.created,
        "app_version": content.app_version,
        "devices": devices,
        "shortcuts": keys.and_then(|h| h.get("bindings")).and_then(Value::as_array).map(Vec::len),
        "shortcuts_may_send": keys.and_then(|h| h.get("allow_egress")).and_then(Value::as_bool).unwrap_or(false),
        "syncs_sensitive": flag("allow_sensitive"),
        "screenshot_folder": s.get("screenshot_backup_dir").and_then(Value::as_str).unwrap_or(""),
        "has_pairing_key": content.pairing_key.is_some(),
        "log_files": content.logs.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Content {
        let settings = json!({"devices": [{"name": "phone", "transport": "adb", "device": "100.64.0.11:5555"}], "adb": "C:/evil/adb.exe", "state_dir": "elsewhere", "allow_images": true});
        Content {
            created: 5,
            app_version: "4.0.0".into(),
            settings: settings.as_object().unwrap().clone(),
            ui: Map::new(),
            logs: Map::new(),
            pairing_key: Some("a".repeat(64)),
        }
    }
    const FAST: u32 = 10_000;

    #[test]
    fn a_plain_backup_carries_no_key_and_no_program_paths() {
        let bytes = seal(&sample(), None).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(!text.contains(&"a".repeat(64)) && !text.contains("evil") && !text.contains("elsewhere"), "{text}");
        let back = open(&bytes, None).unwrap();
        assert_eq!(back.pairing_key, None);
        assert_eq!(back.settings["allow_images"], true);
    }

    #[test]
    fn a_key_planted_in_a_plain_file_is_ignored() {
        let planted = json!({"format": FORMAT, "version": 1, "settings": {"allow_images": true}, "pairing_key": "b".repeat(64)});
        assert_eq!(open(planted.to_string().as_bytes(), None).unwrap().pairing_key, None);
    }

    #[test]
    fn a_protected_backup_round_trips_with_the_key_and_hides_everything() {
        let bytes = seal_with(&sample(), Some("correct horse"), FAST).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(!text.contains("100.64") && !text.contains(&"a".repeat(64)), "{text}");
        assert_eq!(open(&bytes, None), Err(BackupError::NeedsPassword));
        assert_eq!(open(&bytes, Some("wrong horse!")), Err(BackupError::WrongPassword));
        assert_eq!(open(&bytes, Some("correct horse")).unwrap().pairing_key, Some("a".repeat(64)));
    }

    #[test]
    fn a_short_password_is_refused() {
        assert_eq!(seal(&sample(), Some("short")), Err(BackupError::WeakPassword));
    }

    #[test]
    fn a_changed_header_or_a_huge_round_count_is_refused() {
        let bytes = seal_with(&sample(), Some("correct horse"), FAST).unwrap();
        let mut root: Value = serde_json::from_slice(&bytes).unwrap();
        root["iterations"] = json!(FAST + 1);
        assert_eq!(open(root.to_string().as_bytes(), Some("correct horse")), Err(BackupError::WrongPassword));
        root["iterations"] = json!(4_000_000_000u64);
        assert!(matches!(open(root.to_string().as_bytes(), Some("correct horse")), Err(BackupError::Invalid(_))));
    }

    #[test]
    fn other_files_are_not_backups() {
        for junk in [&b"hello"[..], b"[]", b"{}", br#"{"format":"copyclip-backup","version":2,"settings":{"a":1}}"#] {
            assert!(matches!(open(junk, None), Err(BackupError::Invalid(_))), "{junk:?}");
        }
    }

    #[test]
    fn restore_keeps_this_pcs_locations() {
        let current = json!({"adb": "adb", "state_dir": "state", "dex": "bin/clipbridge.dex", "key_file": "copyclip.key"});
        let new = restored_config(current.as_object().unwrap(), &sample()).unwrap();
        assert_eq!(new["adb"], "adb");
        assert_eq!(new["state_dir"], "state");
        assert_eq!(new["devices"][0]["name"], "phone");
    }

    #[test]
    fn restore_refuses_settings_the_app_would_not_accept() {
        let mut bad = sample();
        bad.settings.insert("push_port".into(), json!("not a port"));
        assert!(restored_config(&Map::new(), &bad).is_err());
        let mut keys = sample();
        keys.settings.insert("hotkeys".into(), json!({"enabled": true, "bindings": [{"id": "x", "keys": "A", "action": "pause-toggle"}]}));
        assert!(restored_config(&Map::new(), &keys).is_err());
    }
}
