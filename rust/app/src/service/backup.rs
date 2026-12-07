//! The backup and restore actions of the control API.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use copyclip_core::backup::{self, BackupError, Content};
use copyclip_core::config;
use copyclip_core::model::now;
use serde_json::{json, Map, Value};

use super::{Reply, Service, ServiceError};

const LOG: &str = "copyclip.backup";
const LOG_FILES: [&str; 3] = ["copyclip.log", "supervisor.log", "crash.log"];
const LOG_TAIL_BYTES: usize = 512 * 1024;
const SAFETY_COPIES: usize = 3;

fn refused(message: impl Into<String>) -> ServiceError {
    ServiceError::new(message, 422)
}

/// The page names the file, so only a `.ccbackup` file can be written or read through these actions.
fn backup_path(body: &Map<String, Value>) -> Result<PathBuf, ServiceError> {
    let path = PathBuf::from(body.get("path").and_then(Value::as_str).unwrap_or(""));
    let named = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ccbackup"));
    if path.is_absolute() && named {
        Ok(path)
    } else {
        Err(ServiceError::bad("choose a .ccbackup file"))
    }
}

fn password(body: &Map<String, Value>) -> Option<&str> {
    body.get("password").and_then(Value::as_str).filter(|p| !p.is_empty())
}

fn read_backup(path: &Path, secret: Option<&str>) -> Result<Result<Content, BackupError>, ServiceError> {
    let size = std::fs::metadata(path).map_err(|e| refused(format!("cannot read the backup: {e}")))?.len();
    if size > backup::MAX_FILE_BYTES {
        return Err(refused("this file is too large to be a CopyClip backup"));
    }
    let bytes = std::fs::read(path).map_err(|e| refused(format!("cannot read the backup: {e}")))?;
    Ok(backup::open(&bytes, secret))
}

fn tail(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(LOG_TAIL_BYTES)..]).into_owned())
}

/// The only choices the window itself keeps.
fn ui_choices(value: Option<&Value>) -> Map<String, Value> {
    let theme = value.and_then(|v| v.get("theme")).and_then(Value::as_str);
    theme.filter(|t| ["system", "light", "dark"].contains(t)).map(|t| Map::from_iter([("theme".to_string(), json!(t))])).unwrap_or_default()
}

impl Service {
    pub fn pick_file(&self, save: bool, suggested: &str) -> Reply {
        let f = self.hooks.pick_file.as_ref().ok_or_else(|| ServiceError::new("file picking is not available in this mode", 501))?;
        Ok(json!({"path": f(save, suggested).unwrap_or_default()}))
    }

    pub fn backup_export(&self, body: &Map<String, Value>) -> Reply {
        let path = backup_path(body)?;
        let secret = password(body);
        let settings = config::load_config(&self.config_path, false).map_err(|e| refused(e.to_string()))?;
        let pairing_key = match secret {
            Some(_) => config::read_key_file(&self.key_path, 32).ok().map(|k| String::from_utf8_lossy(&k).into_owned()),
            None => None,
        };
        let mut logs = Map::new();
        if body.get("include_logs").and_then(Value::as_bool).unwrap_or(false) {
            for name in LOG_FILES {
                if let Some(text) = tail(&self.logs_dir.join(name)) {
                    logs.insert(name.to_string(), json!(text));
                }
            }
        }
        let content =
            Content { created: now() as u64, app_version: copyclip_core::VERSION.to_string(), settings, ui: ui_choices(body.get("ui")), logs, pairing_key };
        let bytes = backup::seal(&content, secret).map_err(|e| refused(e.to_string()))?;
        copyclip_core::fsutil::write_atomic(&path, ".backup-", &bytes).map_err(|e| refused(format!("cannot write the backup: {e}")))?;
        log::info!(target: LOG, "backup written, password protected: {}", secret.is_some());
        Ok(
            json!({"saved": true, "path": path.to_string_lossy(), "protected": secret.is_some(), "has_pairing_key": secret.is_some() && content.pairing_key.is_some(), "log_files": content.logs.len()}),
        )
    }

    /// Read a backup and say what it holds. Nothing changes.
    pub fn backup_preview(&self, body: &Map<String, Value>) -> Reply {
        match read_backup(&backup_path(body)?, password(body))? {
            Err(BackupError::NeedsPassword) => Ok(json!({"state": "needs_password"})),
            Err(BackupError::WrongPassword) => Ok(json!({"state": "wrong_password"})),
            Err(e) => Err(refused(e.to_string())),
            Ok(content) => {
                let current = config::load_config(&self.config_path, false).map_err(|e| refused(e.to_string()))?;
                backup::restored_config(&current, &content).map_err(|p| ServiceError {
                    status: 422,
                    message: "the settings in this backup are not valid".into(),
                    problems: p,
                })?;
                Ok(json!({"state": "ready", "summary": backup::summary(&content)}))
            }
        }
    }

    /// Replace the settings with the backup's, keeping a copy of the old ones, then restart.
    pub fn backup_restore(self: &Arc<Self>, body: &Map<String, Value>) -> Reply {
        let content = read_backup(&backup_path(body)?, password(body))?.map_err(|e| refused(e.to_string()))?;
        let guard = self.cfg_lock.lock().unwrap();
        let current = config::load_config(&self.config_path, false).map_err(|e| refused(e.to_string()))?;
        let new = backup::restored_config(&current, &content).map_err(|p| ServiceError {
            status: 422,
            message: "the settings in this backup are not valid".into(),
            problems: p,
        })?;
        let safety = self.safety_copy().map_err(|e| refused(format!("cannot save a copy of the current settings, so nothing was changed: {e}")))?;
        let old_key = std::fs::read(&self.key_path).ok();
        if let Some(key) = &content.pairing_key {
            copyclip_core::fsutil::write_atomic(&self.key_path, ".key-", key.as_bytes()).map_err(|e| refused(format!("cannot write the pairing key: {e}")))?;
            copyclip_platform::shell::restrict_to_current_user(&self.key_path);
        }
        if let Err(e) = config::save_config(&self.config_path, &new) {
            if let Some(old) = old_key {
                let _ = copyclip_core::fsutil::write_atomic(&self.key_path, ".key-", &old);
                copyclip_platform::shell::restrict_to_current_user(&self.key_path);
            }
            return Err(refused(e.to_string()));
        }
        if let Some(f) = &self.hooks.autostart {
            f(new.get("autostart").and_then(Value::as_bool).unwrap_or(true));
        }
        drop(guard);
        log::info!(target: LOG, "settings restored from a backup made by {}", content.app_version);
        let restarting = self.restart().is_ok();
        Ok(
            json!({"restored": true, "restarting": restarting, "ui": content.ui, "safety_copy": safety.to_string_lossy(), "pairing_key_restored": content.pairing_key.is_some()}),
        )
    }

    /// Copy the settings and key aside, readable by this user only, and keep the newest few.
    fn safety_copy(&self) -> std::io::Result<PathBuf> {
        let root = self.state_dir.join("restore-safety");
        let dir = root.join(format!("{}", now() as u64));
        std::fs::create_dir_all(&dir)?;
        for (from, name) in [(&self.config_path, "config.json"), (&self.key_path, "copyclip.key")] {
            if from.is_file() {
                let to = dir.join(name);
                std::fs::copy(from, &to)?;
                copyclip_platform::shell::restrict_to_current_user(&to);
            }
        }
        let mut old: Vec<PathBuf> = std::fs::read_dir(&root)?.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.is_dir()).collect();
        old.sort();
        for p in old.iter().rev().skip(SAFETY_COPIES) {
            let _ = std::fs::remove_dir_all(p);
        }
        Ok(dir)
    }
}
