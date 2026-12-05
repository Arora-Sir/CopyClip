//! Durable pending writes, one slot per target. A newer clip replaces an older undelivered one.
//!
//! NOTE: Same files as core/outbox.py, so Python and Rust can read each other's state during the rollback window.
//! NOTE: Images live in sidecar files under `<state>/outbox/`, text inline in outbox.json, sensitive clips only in memory.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Map, Value};

use crate::b64;
use crate::model::ClipPayload;

const LOG: &str = "copyclip.outbox";

pub fn sidecar_name(key: &str) -> String {
    let safe: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || "_.-".contains(c) { c } else { '_' }).collect();
    format!("{safe}.bin")
}

pub struct Outbox {
    path: PathBuf,
    sidecar_dir: PathBuf,
    slots: Mutex<BTreeMap<String, ClipPayload>>,
    order: Mutex<Vec<String>>,
}

impl Outbox {
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let _ = std::fs::create_dir_all(&dir);
        let ob = Outbox { sidecar_dir: dir.join("outbox"), path, slots: Mutex::new(BTreeMap::new()), order: Mutex::new(Vec::new()) };
        ob.load();
        ob
    }

    pub fn put(&self, key: &str, payload: &ClipPayload) {
        {
            let mut slots = self.slots.lock().unwrap();
            if slots.get(key).is_some_and(|p| p.sha256() == payload.sha256()) {
                return;
            }
            slots.insert(key.into(), payload.clone());
            {
                let mut order = self.order.lock().unwrap();
                if !order.iter().any(|k| k == key) {
                    order.push(key.into());
                }
            }
            self.save(&slots);
        }
        log::info!(target: LOG, "outbox[{key}] holding {} (target unavailable)", payload.short());
    }

    pub fn peek(&self, key: &str) -> Option<ClipPayload> {
        self.slots.lock().unwrap().get(key).cloned()
    }

    pub fn clear(&self, key: &str) {
        let mut slots = self.slots.lock().unwrap();
        if slots.remove(key).is_none() {
            return;
        }
        self.order.lock().unwrap().retain(|k| k != key);
        self.save(&slots);
        log::debug!(target: LOG, "outbox[{key}] cleared");
    }

    /// Keys in the order they were first queued, as Python's dict keeps them.
    pub fn keys(&self) -> Vec<String> {
        let slots = self.slots.lock().unwrap();
        self.order.lock().unwrap().iter().filter(|k| slots.contains_key(*k)).cloned().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.lock().unwrap().is_empty()
    }

    /// Drop sensitive slots, which only ever lived in memory. Called when sensitive sync is switched off.
    pub fn drop_sensitive(&self) -> usize {
        let mut slots = self.slots.lock().unwrap();
        let dropped: Vec<String> = slots.iter().filter(|(_, p)| p.sensitive).map(|(k, _)| k.clone()).collect();
        for k in &dropped {
            slots.remove(k);
        }
        if !dropped.is_empty() {
            log::info!(target: LOG, "outbox dropped {} sensitive in-flight slot(s): {:?}", dropped.len(), dropped);
        }
        dropped.len()
    }

    fn save(&self, slots: &BTreeMap<String, ClipPayload>) {
        let _ = std::fs::create_dir_all(&self.sidecar_dir);
        let mut data = Map::new();
        let mut live = Vec::new();
        for key in self.order.lock().unwrap().iter() {
            let Some(p) = slots.get(key) else { continue };
            if p.sensitive {
                continue;
            }
            if p.is_image() {
                let name = sidecar_name(key);
                if let Err(e) = crate::fsutil::write_atomic(&self.sidecar_dir.join(&name), ".sidecar-", &p.data) {
                    log::error!(target: LOG, "failed to persist outbox sidecar {name}: {e}");
                }
                live.push(name);
                data.insert(
                    key.clone(),
                    json!({"mime": p.mime, "sha256": p.sha256(), "sidecar": true, "origin": p.origin, "ts": p.ts, "sensitive": p.sensitive}),
                );
            } else {
                let mut d = json!({"mime": p.mime, "data_b64": p.to_b64(), "origin": p.origin, "ts": p.ts, "sensitive": p.sensitive});
                if p.is_camera {
                    d["is_camera"] = json!(true);
                }
                data.insert(key.clone(), d);
            }
        }
        if let Ok(entries) = std::fs::read_dir(&self.sidecar_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !live.contains(&name) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        let text = serde_json::to_string(&Value::Object(data)).unwrap_or_else(|_| "{}".into());
        if let Err(e) = crate::fsutil::write_atomic(&self.path, ".outbox-", text.as_bytes()) {
            log::error!(target: LOG, "failed to persist outbox: {e}");
        }
    }

    fn entry_payload(&self, key: &str, e: &Map<String, Value>) -> Option<ClipPayload> {
        let text = |k: &str| e.get(k).and_then(Value::as_str).map(str::to_string);
        let ts = e.get("ts").and_then(Value::as_f64).unwrap_or_else(crate::model::now);
        let sensitive = e.get("sensitive").and_then(Value::as_bool).unwrap_or(false);
        if !e.get("sidecar").and_then(Value::as_bool).unwrap_or(false) {
            let data = b64::decode_lenient(&text("data_b64")?).ok()?;
            let camera = e.get("is_camera").and_then(Value::as_bool).unwrap_or(false);
            return Some(ClipPayload::new(text("mime")?, data, text("origin")?).with_ts(ts).with_sensitive(sensitive).with_camera(camera));
        }
        let sidecar = self.sidecar_dir.join(sidecar_name(key));
        let Ok(data) = std::fs::read(&sidecar) else {
            log::warn!(target: LOG, "outbox[{key}] sidecar missing ({}); dropping stale entry", sidecar.display());
            return None;
        };
        let p = ClipPayload::new(text("mime")?, data, text("origin").unwrap_or_else(|| "?".into())).with_ts(ts).with_sensitive(sensitive);
        if Some(p.sha256().to_string()) != text("sha256") {
            log::warn!(target: LOG, "outbox[{key}] sidecar content does not match recorded sha256; dropping stale entry");
            return None;
        }
        Some(p)
    }

    fn load(&self) {
        let Ok(text) = std::fs::read_to_string(&self.path) else { return };
        let Ok(Value::Object(data)) = serde_json::from_str::<Value>(&text) else {
            log::error!(target: LOG, "outbox unreadable, starting empty");
            return;
        };
        let mut slots = self.slots.lock().unwrap();
        let mut order = self.order.lock().unwrap();
        for (k, entry) in &data {
            if let Some(p) = entry.as_object().and_then(|e| self.entry_payload(k, e)) {
                slots.insert(k.clone(), p);
                order.push(k.clone());
            }
        }
        if !slots.is_empty() {
            log::info!(target: LOG, "outbox restored {} pending write(s) from disk: {}", slots.len(), order.join(", "));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_slot_sidecars_and_sensitive_in_memory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("outbox.json");
        let ob = Outbox::open(&path);
        ob.put("node:pixel", &ClipPayload::from_text("one", "laptop"));
        ob.put("node:pixel", &ClipPayload::from_text("two", "laptop"));
        ob.put("domain:samsung", &ClipPayload::new("image/png", vec![7u8; 100], "laptop"));
        ob.put("node:tab", &ClipPayload::from_text("otp", "phone").with_sensitive(true));
        assert_eq!(ob.keys(), vec!["node:pixel", "domain:samsung", "node:tab"]);
        assert!(dir.path().join("outbox").join("domain_samsung.bin").exists());
        let again = Outbox::open(&path);
        assert_eq!(again.keys(), vec!["node:pixel", "domain:samsung"]);
        assert_eq!(again.peek("node:pixel").unwrap().text().unwrap(), "two");
        assert_eq!(again.peek("domain:samsung").unwrap().size(), 100);
        again.clear("domain:samsung");
        assert!(!dir.path().join("outbox").join("domain_samsung.bin").exists());
        assert_eq!(ob.drop_sensitive(), 1);
    }

    #[test]
    fn reads_the_python_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("outbox.json");
        std::fs::write(&path, r#"{"node:pixel": {"mime": "text/plain", "data_b64": "aGk=", "origin": "laptop", "ts": 1.5, "sensitive": false}}"#).unwrap();
        let ob = Outbox::open(&path);
        assert_eq!(ob.peek("node:pixel").unwrap().text().unwrap(), "hi");
    }
}
