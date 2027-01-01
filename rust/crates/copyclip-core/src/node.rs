//! The one interface the hub knows about. Everything device or platform specific lives behind it.
//!
//! NOTE: Python used `hasattr` for optional abilities (read modes, CONF, saved screenshots). Here they are trait methods with neutral defaults.

use std::path::PathBuf;
use std::sync::Arc;

use crate::model::{ClipDescriptor, ClipPayload, WriteResult};

/// Where a node reports what it saw. The hub implements this and queues every event for its router thread.
pub trait NodeSink: Send + Sync {
    fn on_clip(&self, payload: ClipPayload);
    fn on_descriptor(&self, desc: ClipDescriptor);
    fn on_stamp(&self, node: &str, stamp: &str);
    fn on_connected(&self, node: &str);
    fn on_lock_change(&self, node: &str, locked: bool);
}

/// Storage options for this PC's node, applied live.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LaptopStorage {
    pub screenshot_dir: Option<PathBuf>,
    pub include_devices: bool,
    pub device_subfolders: bool,
    pub device_paths: Vec<(String, String)>,
    pub exclude_from_history: bool,
    pub sensitive_wipe_s: f64,
    pub direct_password_sync: bool,
    pub camera_backup: bool,
    pub camera_backup_dir: Option<PathBuf>,
    pub camera_device_subfolders: bool,
}

pub trait ClipboardNode: Send + Sync {
    fn name(&self) -> &str;
    fn subscribe(&self, sink: Arc<dyn NodeSink>);
    /// Begin observing. Must not block and must not fail when the device is offline.
    fn start(&self);
    /// Tear down. Safe to call repeatedly from any thread.
    fn stop(&self);
    fn available(&self) -> bool;
    /// True while the device is locked and would discard writes.
    fn locked(&self) -> bool {
        false
    }
    fn writable(&self) -> bool {
        self.available() && !self.locked()
    }
    fn write(&self, payload: &ClipPayload) -> WriteResult;
    /// Ask the node to re-emit its current clip. On Android that is the whole catch-up.
    fn request_refresh(&self) {}
    /// Interrupt offline backoff and retry connecting immediately.
    fn wake(&self) {}
    fn last_error(&self) -> Option<String> {
        None
    }

    // Android abilities.
    fn supports_modes(&self) -> bool {
        false
    }
    fn set_mode(&self, _mode: &str) {}
    fn request_desc(&self) {}
    /// Send a new shared key over CONF. True when this node takes CONF at all.
    fn apply_key(&self, _key_hex: &str) -> bool {
        false
    }
    fn set_allow_sensitive(&self, _allow: bool) {}
    fn set_sensitive_wipe_s(&self, _seconds: f64) {}
    fn set_max_image_bytes(&self, _limit: u64) {}
    fn set_ack_timeout_s(&self, _seconds: f64) {}
    fn set_camera_backup(&self, _enable: bool) {}

    // This PC's abilities.
    /// False while the clipboard cannot be opened, as was seen with the PC locked. A queued write then waits instead of being tried.
    fn ready_to_retry(&self) -> bool {
        true
    }
    fn sensitive_wipe_s(&self) -> Option<f64> {
        None
    }
    fn saved_path(&self, _sha: &str) -> Option<PathBuf> {
        None
    }
    fn replace_last_screenshot(&self, _payload: &ClipPayload) {}
    fn update_storage(&self, _storage: &LaptopStorage) {}
    fn read_text(&self) -> Option<String> {
        None
    }
    /// A person asked for this from Activity. The node treats it as a local copy.
    fn copy_text(&self, _text: &str) -> Result<(), String> {
        Err("clipboard access is not available in this mode".into())
    }
    fn copy_image(&self, _data: Vec<u8>, _mime: &str) -> Result<(), String> {
        Err("clipboard access is not available in this mode".into())
    }
}
