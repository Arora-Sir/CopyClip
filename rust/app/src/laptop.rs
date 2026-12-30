//! This PC's clipboard as a node: the real one (WindowsNode) or an in-memory stand-in for `--no-clipboard`.
//!
//! NOTE: Our own writes come back through the watcher, so the sequence number after each write is remembered and that one change is skipped.
//! NOTE: A sensitive clip is wiped after `sensitive_wipe_s` only if nothing newer replaced it, and the wipe leaves no Win+V tile (BUG-013).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use copyclip_core::dedup::RecentClips;
use copyclip_core::model::{now, ClipPayload, WriteResult};
use copyclip_core::node::{ClipboardNode, LaptopStorage, NodeSink};

const LOG: &str = "copyclip.node.windows";

fn extension(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => ".jpg",
        "image/gif" => ".gif",
        "image/bmp" => ".bmp",
        "image/webp" => ".webp",
        _ => ".png",
    }
}

fn unique(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut path = dir.join(format!("{stem}{ext}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    path
}

/// Screenshot and camera files on this PC. Shared by the real node and the in-memory one.
struct Saver {
    storage: Mutex<LaptopStorage>,
    dedup: RecentClips,
    last_saved: Mutex<Option<(PathBuf, usize, f64, String)>>,
    saved_by_sha: Mutex<Vec<(String, PathBuf)>>,
}

impl Saver {
    fn new(storage: LaptopStorage) -> Self {
        Saver { storage: Mutex::new(storage), dedup: RecentClips::new(20.0), last_saved: Mutex::new(None), saved_by_sha: Mutex::new(Vec::new()) }
    }

    fn remember(&self, sha: &str, path: PathBuf) {
        let mut v = self.saved_by_sha.lock().unwrap();
        v.retain(|(s, _)| s != sha);
        v.push((sha.into(), path));
        if v.len() > 80 {
            v.remove(0);
        }
    }

    fn saved_path(&self, sha: &str) -> Option<PathBuf> {
        self.saved_by_sha.lock().unwrap().iter().rev().find(|(s, _)| s == sha).map(|(_, p)| p.clone()).filter(|p| p.is_file())
    }

    /// Best effort. A failure here loses a convenience copy, never a sync.
    fn save_screenshot(&self, p: &ClipPayload, name: &str) {
        let st = self.storage.lock().unwrap().clone();
        let Some(base) = st.screenshot_dir else { return };
        // NOTE: A retried write comes through here again, often after the 20 second window, so an image already on disk is not saved twice (BUG-035).
        if !self.dedup.observe(p.sha256(), "local") || self.saved_path(p.sha256()).is_some() {
            return;
        }
        let custom = st.device_paths.iter().find(|(n, _)| *n == p.origin).map(|(_, v)| v.trim().to_string()).filter(|v| !v.is_empty());
        let dir = match custom {
            Some(c) => PathBuf::from(c),
            None if st.device_subfolders && !p.origin.is_empty() => base.join(&p.origin),
            None => base,
        };
        let result = (|| -> std::io::Result<PathBuf> {
            std::fs::create_dir_all(&dir)?;
            let stem = chrono::Local::now().format("Screenshot %Y-%m-%d %H%M%S").to_string();
            let path = unique(&dir, &stem, extension(&p.mime));
            std::fs::write(&path, &p.data)?;
            Ok(path)
        })();
        match result {
            Ok(path) => {
                copyclip_platform::shell::notify_file(&path, false);
                log::info!(target: LOG, "[{name}] screenshot backed up to {}", path.display());
                let t = now();
                let mut last = self.last_saved.lock().unwrap();
                if let Some((lp, ls, lt, _)) = last.as_ref() {
                    if t - lt <= 8.0 && *ls < 60_000 && p.size() > 3 * ls && lp != &path && lp.exists() && std::fs::remove_file(lp).is_ok() {
                        copyclip_platform::shell::notify_file(lp, true);
                        log::info!(target: LOG, "[{name}] pruned thumbnail preview duplicate: {}", lp.display());
                    }
                }
                *last = Some((path.clone(), p.size(), t, p.origin.clone()));
                self.remember(p.sha256(), path);
            }
            Err(e) => log::warn!(target: LOG, "[{name}] screenshot backup failed: {e}"),
        }
    }

    fn save_camera(&self, p: &ClipPayload, name: &str) {
        let st = self.storage.lock().unwrap().clone();
        let (Some(base), true) = (st.screenshot_dir.clone(), st.camera_backup) else { return };
        let mut dir = st.camera_backup_dir.unwrap_or_else(|| base.join("Camera"));
        if st.camera_device_subfolders && !p.origin.is_empty() {
            dir = dir.join(&p.origin);
        }
        let ext = match p.mime.as_str() {
            "image/png" => ".png",
            "image/heic" | "image/heif" => ".heic",
            "image/webp" => ".webp",
            _ => ".jpg",
        };
        let stem =
            format!("Photo {}{}", chrono::Local::now().format("%Y-%m-%d %H%M%S"), if p.origin.is_empty() { String::new() } else { format!("_{}", p.origin) });
        let result = std::fs::create_dir_all(&dir).and_then(|_| {
            let path = unique(&dir, &stem, ext);
            std::fs::write(&path, &p.data).map(|_| path)
        });
        match result {
            Ok(path) => {
                copyclip_platform::shell::notify_file(&path, false);
                self.remember(p.sha256(), path.clone());
                log::info!(target: LOG, "[{name}] camera photo backed up to {} ({} bytes)", path.display(), p.size());
            }
            Err(e) => log::warn!(target: LOG, "[{name}] camera photo backup failed: {e}"),
        }
    }

    fn replace_last(&self, p: &ClipPayload, name: &str) {
        let mut last = self.last_saved.lock().unwrap();
        let Some((path, _, at, origin)) = last.clone() else { return };
        if origin != p.origin || now() - at > 8.0 || !path.exists() {
            return;
        }
        let tmp = PathBuf::from(format!("{}.tmp", path.display()));
        if std::fs::write(&tmp, &p.data).and_then(|_| std::fs::rename(&tmp, &path)).is_ok() {
            copyclip_platform::shell::notify_file(&path, false);
            *last = Some((path.clone(), p.size(), at, origin));
            drop(last);
            self.remember(p.sha256(), path.clone());
            log::info!(target: LOG, "[{name}] screenshot file replaced by the device's original (has capture metadata): {}", path.display());
        }
    }
}

// ------------------------------------------------------------------ real clipboard

pub struct WindowsNode {
    name: String,
    saver: Saver,
    sink: Mutex<Option<Arc<dyn NodeSink>>>,
    watcher: Mutex<Option<copyclip_platform::clipboard::Watcher>>,
    running: AtomicBool,
    write_lock: Mutex<()>,
    own_seq: Mutex<Option<u32>>,
    wipe_gen: AtomicU64,
    me: Weak<WindowsNode>,
}

impl WindowsNode {
    pub fn new(storage: LaptopStorage) -> Arc<WindowsNode> {
        Arc::new_cyclic(|me| WindowsNode {
            name: "laptop".into(),
            saver: Saver::new(storage),
            sink: Mutex::new(None),
            watcher: Mutex::new(None),
            running: AtomicBool::new(false),
            write_lock: Mutex::new(()),
            own_seq: Mutex::new(None),
            wipe_gen: AtomicU64::new(0),
            me: me.clone(),
        })
    }

    fn read(&self) -> Option<ClipPayload> {
        use copyclip_platform::clipboard as cb;
        match cb::read_text() {
            Ok(Some(text)) => return Some(ClipPayload::from_text(&text, &self.name)),
            Ok(None) => {}
            Err(e) => {
                log::warn!(target: LOG, "[{}] clipboard busy: {e}", self.name);
                return None;
            }
        }
        match cb::read_image() {
            Ok(Some((data, mime))) => Some(ClipPayload::new(mime, data, self.name.clone())),
            Ok(None) => None,
            Err(e) => {
                log::warn!(target: LOG, "[{}] image read failed: {e}", self.name);
                None
            }
        }
    }

    fn on_change(&self) {
        {
            let _w = self.write_lock.lock().unwrap();
            if let Some(seq) = self.own_seq.lock().unwrap().take() {
                if copyclip_platform::clipboard::sequence_number() == seq {
                    return;
                }
            }
            // A local copy cancels a pending sensitive wipe, so the new content is never wiped by a stale timer.
            self.wipe_gen.fetch_add(1, Ordering::Relaxed);
        }
        if let Some(p) = self.read().filter(|p| p.size() > 0) {
            if p.is_image() {
                self.saver.save_screenshot(&p, &self.name);
            }
            if let Some(s) = self.sink.lock().unwrap().clone() {
                s.on_clip(p);
            }
        }
    }

    /// Give the hub a clip the person just put on the clipboard from the window, as if the watcher had seen a local copy.
    fn route_local_copy(&self, p: ClipPayload) {
        if let Some(s) = self.sink.lock().unwrap().clone() {
            s.on_clip(p);
        }
    }

    fn stamp_own_write(&self) {
        *self.own_seq.lock().unwrap() = Some(copyclip_platform::clipboard::sequence_number());
    }

    fn arm_wipe(&self, seq: u32, secs: f64) {
        let generation = self.wipe_gen.fetch_add(1, Ordering::Relaxed) + 1;
        let me = self.me.clone();
        let _ = std::thread::Builder::new().name("copyclip-wipe".into()).spawn(move || {
            std::thread::sleep(Duration::from_secs_f64(secs));
            let Some(node) = me.upgrade() else { return };
            let _w = node.write_lock.lock().unwrap();
            if node.wipe_gen.load(Ordering::Relaxed) != generation {
                return;
            }
            let current = copyclip_platform::clipboard::sequence_number();
            if current != seq {
                log::debug!(target: LOG, "[{}] sensitive clip superseded (seq {current} != {seq}), wipe skipped", node.name);
                return;
            }
            match copyclip_platform::clipboard::clear() {
                Ok(new_seq) => {
                    *node.own_seq.lock().unwrap() = Some(new_seq);
                    log::info!(target: LOG, "[{}] sensitive clip auto-wiped after {secs:.0}s (no Win+V entry)", node.name);
                }
                Err(e) => log::warn!(target: LOG, "[{}] sensitive clip auto-wipe failed: {e}", node.name),
            }
        });
    }
}

impl ClipboardNode for WindowsNode {
    fn name(&self) -> &str {
        &self.name
    }
    fn subscribe(&self, sink: Arc<dyn NodeSink>) {
        *self.sink.lock().unwrap() = Some(sink);
    }
    fn start(&self) {
        let me = self.me.clone();
        let w = copyclip_platform::clipboard::Watcher::start(move || {
            if let Some(n) = me.upgrade() {
                n.on_change();
            }
        });
        *self.watcher.lock().unwrap() = Some(w);
        self.running.store(true, Ordering::Relaxed);
        log::info!(target: LOG, "[{}] watching clipboard", self.name);
    }
    fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
        self.wipe_gen.fetch_add(1, Ordering::Relaxed);
        if let Some(w) = self.watcher.lock().unwrap().take() {
            w.stop();
        }
    }
    fn available(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }
    fn ready_to_retry(&self) -> bool {
        copyclip_platform::clipboard::can_open()
    }
    fn write(&self, p: &ClipPayload) -> WriteResult {
        use copyclip_platform::clipboard as cb;
        let st = self.saver.storage.lock().unwrap().clone();
        if p.is_camera {
            self.saver.save_camera(p, &self.name);
            return WriteResult::Ok;
        }
        if p.is_image() {
            if st.include_devices {
                self.saver.save_screenshot(p, &self.name);
            }
            let _w = self.write_lock.lock().unwrap();
            self.wipe_gen.fetch_add(1, Ordering::Relaxed);
            return match cb::write_image(&p.data, &p.mime, st.exclude_from_history) {
                Ok(()) => {
                    self.stamp_own_write();
                    WriteResult::Ok
                }
                Err(cb::ClipError::Image(e)) => {
                    log::warn!(target: LOG, "[{}] image write rejected (undecodable): {e}", self.name);
                    WriteResult::Rejected
                }
                Err(e) => {
                    log::error!(target: LOG, "[{}] image write failed: {e}", self.name);
                    WriteResult::Failed
                }
            };
        }
        let Some(text) = p.text() else { return WriteResult::Rejected };
        let _w = self.write_lock.lock().unwrap();
        let r = if p.sensitive && !st.direct_password_sync {
            cb::write_text_sensitive(&text).map(|_| {
                let seq = cb::sequence_number();
                *self.own_seq.lock().unwrap() = Some(seq);
                let secs = st.sensitive_wipe_s.max(1.0);
                self.arm_wipe(seq, secs);
                log::info!(target: LOG, "[{}] wrote sensitive text; auto-wipe timer armed ({secs:.0}s)", self.name);
            })
        } else {
            self.wipe_gen.fetch_add(1, Ordering::Relaxed);
            cb::write_text(&text).map(|_| {
                self.stamp_own_write();
                if p.sensitive {
                    log::info!(target: LOG, "[{}] wrote sensitive text directly (Win+V history enabled, no auto-wipe)", self.name);
                }
            })
        };
        match r {
            Ok(()) => WriteResult::Ok,
            Err(e) => {
                log::error!(target: LOG, "[{}] write failed: {e}", self.name);
                WriteResult::Failed
            }
        }
    }
    fn request_refresh(&self) {
        if let Some(p) = self.read().filter(|p| p.size() > 0) {
            if let Some(s) = self.sink.lock().unwrap().clone() {
                s.on_clip(p);
            }
        }
    }
    fn sensitive_wipe_s(&self) -> Option<f64> {
        Some(self.saver.storage.lock().unwrap().sensitive_wipe_s)
    }
    fn saved_path(&self, sha: &str) -> Option<PathBuf> {
        self.saver.saved_path(sha)
    }
    fn replace_last_screenshot(&self, p: &ClipPayload) {
        self.saver.replace_last(p, &self.name);
    }
    fn update_storage(&self, storage: &LaptopStorage) {
        *self.saver.storage.lock().unwrap() = storage.clone();
        log::info!(target: LOG, "[{}] runtime configuration updated (dir={:?}, subfolders={}, camera_backup={})", self.name, storage.screenshot_dir, storage.device_subfolders, storage.camera_backup);
    }
    fn read_text(&self) -> Option<String> {
        copyclip_platform::clipboard::read_text().ok().flatten()
    }
    /// From Activity: a person asked for it, so it counts as a local copy.
    /// NOTE: The write is stamped as our own so the watcher does not read it back, and the clip is handed to the hub directly. With "copy again to refresh" on, the hub resends it to every device, like copying the same text twice.
    fn copy_text(&self, text: &str) -> Result<(), String> {
        {
            let _w = self.write_lock.lock().unwrap();
            copyclip_platform::clipboard::write_text(text).map_err(|e| e.to_string())?;
            self.stamp_own_write();
        }
        self.route_local_copy(ClipPayload::from_text(text, &self.name));
        Ok(())
    }
    fn copy_image(&self, data: Vec<u8>, mime: &str) -> Result<(), String> {
        let exclude = self.saver.storage.lock().unwrap().exclude_from_history;
        {
            let _w = self.write_lock.lock().unwrap();
            copyclip_platform::clipboard::write_image(&data, mime, exclude).map_err(|e| e.to_string())?;
            self.stamp_own_write();
        }
        // Not saved again: the picture is already on disk, and the hub only routes it.
        self.route_local_copy(ClipPayload::new(mime, data, &self.name));
        Ok(())
    }
}

// ------------------------------------------------------------------ in memory

/// This PC's node for `--no-clipboard`: never touches the Windows clipboard. Copy from Activity is routed like a local copy.
pub struct MemoryNode {
    saver: Saver,
    current: Mutex<Option<ClipPayload>>,
    sink: Mutex<Option<Arc<dyn NodeSink>>>,
}

impl MemoryNode {
    pub fn new(storage: LaptopStorage) -> Arc<MemoryNode> {
        Arc::new(MemoryNode { saver: Saver::new(storage), current: Mutex::new(None), sink: Mutex::new(None) })
    }

    fn inject(&self, p: ClipPayload) {
        *self.current.lock().unwrap() = Some(p.clone());
        if let Some(s) = self.sink.lock().unwrap().clone() {
            s.on_clip(p);
        }
    }
}

impl ClipboardNode for MemoryNode {
    fn name(&self) -> &str {
        "laptop"
    }
    fn subscribe(&self, sink: Arc<dyn NodeSink>) {
        *self.sink.lock().unwrap() = Some(sink);
    }
    fn start(&self) {}
    fn stop(&self) {}
    fn available(&self) -> bool {
        true
    }
    fn write(&self, p: &ClipPayload) -> WriteResult {
        if p.is_camera {
            self.saver.save_camera(p, "laptop");
        } else if p.is_image() && self.saver.storage.lock().unwrap().include_devices {
            self.saver.save_screenshot(p, "laptop");
        }
        *self.current.lock().unwrap() = Some(p.clone());
        WriteResult::Ok
    }
    fn sensitive_wipe_s(&self) -> Option<f64> {
        Some(self.saver.storage.lock().unwrap().sensitive_wipe_s)
    }
    fn saved_path(&self, sha: &str) -> Option<PathBuf> {
        self.saver.saved_path(sha)
    }
    fn update_storage(&self, storage: &LaptopStorage) {
        *self.saver.storage.lock().unwrap() = storage.clone();
    }
    fn read_text(&self) -> Option<String> {
        self.current.lock().unwrap().as_ref().and_then(|p| p.text())
    }
    fn copy_text(&self, text: &str) -> Result<(), String> {
        self.inject(ClipPayload::from_text(text, "laptop"));
        Ok(())
    }
    fn copy_image(&self, data: Vec<u8>, mime: &str) -> Result<(), String> {
        self.inject(ClipPayload::new(mime, data, "laptop"));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(dir: &Path) -> usize {
        std::fs::read_dir(dir).unwrap().count()
    }

    #[test]
    fn screenshot_already_on_disk_is_not_saved_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut saver = Saver::new(LaptopStorage { screenshot_dir: Some(dir.path().into()), include_devices: true, ..Default::default() });
        // NOTE: A zero window stands for a retry that arrives after the 20 second window has passed.
        saver.dedup = RecentClips::new(0.0);
        let shot = ClipPayload::new("image/png", vec![7u8; 100], "phone");
        let again = || {
            std::thread::sleep(Duration::from_millis(50));
            saver.save_screenshot(&shot, "laptop");
        };
        again();
        again();
        assert_eq!(files(dir.path()), 1, "the file is already there");
        std::fs::remove_file(saver.saved_path(shot.sha256()).unwrap()).unwrap();
        again();
        assert_eq!(files(dir.path()), 1, "a deleted file is saved afresh");
    }
}
