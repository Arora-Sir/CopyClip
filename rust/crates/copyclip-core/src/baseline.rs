//! Durable last-known clip hash per device, so a restart can tell "unchanged" from "changed while we were down" (BUG-008).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

pub struct BaselineStore {
    path: PathBuf,
    hashes: Mutex<BTreeMap<String, String>>,
}

impl BaselineStore {
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let mut hashes = BTreeMap::new();
        if let Ok(text) = std::fs::read_to_string(&path) {
            match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(serde_json::Value::Object(m)) => {
                    for (k, v) in m {
                        let v = match v {
                            serde_json::Value::String(s) => s,
                            other => other.to_string(),
                        };
                        hashes.insert(k, v);
                    }
                }
                _ => log::error!(target: "copyclip.baseline_store", "baseline store unreadable, starting empty"),
            }
        }
        BaselineStore { path, hashes: Mutex::new(hashes) }
    }

    pub fn get(&self, node: &str) -> Option<String> {
        self.hashes.lock().unwrap().get(node).cloned()
    }

    pub fn set(&self, node: &str, sha: &str) {
        let mut map = self.hashes.lock().unwrap();
        if map.get(node).is_some_and(|v| v == sha) {
            return;
        }
        map.insert(node.into(), sha.into());
        let text = serde_json::to_string(&*map).unwrap_or_else(|_| "{}".into());
        if let Err(e) = crate::fsutil::write_atomic(&self.path, ".baseline-", text.as_bytes()) {
            log::error!(target: "copyclip.baseline_store", "failed to persist baseline store: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_a_restart_and_a_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("baseline.json");
        BaselineStore::open(&p).set("phone", "abc");
        assert_eq!(BaselineStore::open(&p).get("phone").as_deref(), Some("abc"));
        std::fs::write(&p, "not json").unwrap();
        assert_eq!(BaselineStore::open(&p).get("phone"), None);
    }
}
