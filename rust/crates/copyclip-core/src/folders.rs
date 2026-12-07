//! Which folders CopyClip saves into, and which of them are really the same place.
//!
//! NOTE: The window shows one button per distinct folder. Three buttons that open the same folder are noise, and a Camera button for a feature that is off opens an empty folder.
//! NOTE: Resolution here is the single rule for both the buttons and the open action, so what a button says is what it opens.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub path: PathBuf,
    /// Every source that saves here, in a stable order. The first one is the id to open.
    pub sources: Vec<String>,
}

fn text(cfg: &Map<String, Value>, key: &str) -> String {
    cfg.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

fn flag(cfg: &Map<String, Value>, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}

/// The folder behind one source id: `screenshots`, `camera` or `device:<name>`. None for an id that is not a picture folder.
pub fn resolve(cfg: &Map<String, Value>, which: &str, default_base: &Path) -> Option<PathBuf> {
    let configured = text(cfg, "screenshot_backup_dir");
    let base = if configured.is_empty() { default_base.to_path_buf() } else { PathBuf::from(configured) };
    match which {
        "screenshots" => Some(base),
        "camera" => {
            let dir = text(cfg, "camera_backup_dir");
            Some(if dir.is_empty() { base.join("Camera") } else { PathBuf::from(dir) })
        }
        w if w.starts_with("device:") => {
            let name = &w[7..];
            let custom = cfg.get("device_screenshot_paths").and_then(|m| m.get(name)).and_then(Value::as_str).unwrap_or("").trim().to_string();
            if !custom.is_empty() {
                Some(PathBuf::from(custom))
            } else if flag(cfg, "screenshot_device_subfolders", true) {
                Some(base.join(name))
            } else {
                Some(base)
            }
        }
        _ => None,
    }
}

/// Two spellings of one Windows folder compare equal: case, slash direction and trailing separators do not matter.
fn same_place(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// The folders worth a button, merged where they are one place. Screenshots always lead. Camera appears only when its backup is on.
pub fn distinct(cfg: &Map<String, Value>, default_base: &Path) -> Vec<Folder> {
    let mut ids = vec!["screenshots".to_string()];
    if flag(cfg, "camera_backup", true) {
        ids.push("camera".into());
    }
    if let Some(Value::Array(devices)) = cfg.get("devices") {
        for d in devices {
            if let Some(name) = d.get("name").and_then(Value::as_str) {
                ids.push(format!("device:{name}"));
            }
        }
    }
    let mut out: Vec<(String, Folder)> = Vec::new();
    for id in ids {
        let Some(path) = resolve(cfg, &id, default_base) else { continue };
        let key = same_place(&path);
        match out.iter_mut().find(|(k, _)| *k == key) {
            Some((_, f)) => f.sources.push(id),
            None => out.push((key, Folder { path, sources: vec![id] })),
        }
    }
    out.into_iter().map(|(_, f)| f).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cfg(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }
    const BASE: &str = r"C:\Users\x\Pictures\Screenshots\Temporary Screenshots";

    fn ids(f: &[Folder]) -> Vec<Vec<&str>> {
        f.iter().map(|x| x.sources.iter().map(String::as_str).collect()).collect()
    }

    #[test]
    fn the_owners_setup_collapses_to_one_folder() {
        // One subfolder per device off, no per device override, camera backup off.
        let c = cfg(json!({"camera_backup": false, "screenshot_device_subfolders": false, "devices": [{"name": "phone"}, {"name": "tab"}, {"name": "pixel"}]}));
        let f = distinct(&c, Path::new(BASE));
        assert_eq!(ids(&f), vec![vec!["screenshots", "device:phone", "device:tab", "device:pixel"]]);
    }

    #[test]
    fn subfolders_make_each_device_distinct() {
        let c = cfg(json!({"camera_backup": false, "screenshot_device_subfolders": true, "devices": [{"name": "phone"}, {"name": "tab"}]}));
        let f = distinct(&c, Path::new(BASE));
        assert_eq!(ids(&f), vec![vec!["screenshots"], vec!["device:phone"], vec!["device:tab"]]);
        assert_eq!(f[1].path, Path::new(BASE).join("phone"));
    }

    #[test]
    fn camera_shows_only_when_backup_is_on_and_differs() {
        let on = cfg(json!({"camera_backup": true, "screenshot_device_subfolders": false, "devices": []}));
        assert_eq!(ids(&distinct(&on, Path::new(BASE))), vec![vec!["screenshots"], vec!["camera"]]);
        let off = cfg(json!({"camera_backup": false, "devices": []}));
        assert_eq!(ids(&distinct(&off, Path::new(BASE))), vec![vec!["screenshots"]]);
        // A camera folder set to the screenshot folder is the same place.
        let same = cfg(json!({"camera_backup": true, "camera_backup_dir": "c:/users/x/pictures/screenshots/temporary screenshots/", "devices": []}));
        assert_eq!(ids(&distinct(&same, Path::new(BASE))), vec![vec!["screenshots", "camera"]]);
    }

    #[test]
    fn a_device_override_wins_and_merges_when_it_equals_another_folder() {
        let c = cfg(json!({"camera_backup": false, "screenshot_device_subfolders": true,
            "device_screenshot_paths": {"phone": r"D:\Shots", "tab": r"d:\shots\"}, "devices": [{"name": "phone"}, {"name": "tab"}, {"name": "pixel"}]}));
        let f = distinct(&c, Path::new(BASE));
        assert_eq!(ids(&f), vec![vec!["screenshots"], vec!["device:phone", "device:tab"], vec!["device:pixel"]]);
    }

    #[test]
    fn a_configured_base_replaces_the_default() {
        let c = cfg(json!({"screenshot_backup_dir": r"E:\Pics", "camera_backup": true, "devices": []}));
        assert_eq!(resolve(&c, "screenshots", Path::new(BASE)).unwrap(), Path::new(r"E:\Pics"));
        assert_eq!(resolve(&c, "camera", Path::new(BASE)).unwrap(), Path::new(r"E:\Pics").join("Camera"));
        assert!(resolve(&c, "logs", Path::new(BASE)).is_none());
    }
}
