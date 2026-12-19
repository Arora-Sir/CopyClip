//! Recent clipboard activity with optional per-profile retention.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const PREVIEW_CHARS: usize = 140;
/// Longest text kept in memory so it can be copied again from Activity.
pub const KEEP_TEXT_CHARS: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Target {
    pub node: String,
    pub status: String,
}

impl Target {
    pub fn new(node: impl Into<String>, status: impl Into<String>) -> Self {
        Target { node: node.into(), status: status.into() }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ActivityEvent {
    pub id: u64,
    pub ts: f64,
    /// text, image or camera.
    pub kind: String,
    /// Characters for text, bytes otherwise.
    pub size: u64,
    pub origin: String,
    pub status: String,
    pub targets: Vec<Target>,
    pub reason: String,
    pub latency_ms: Option<u64>,
    pub fingerprint: String,
    pub sensitive: bool,
    pub preview: Option<String>,
    /// Saved picture on this PC. Encrypted in SQLite and never sent to the window.
    #[serde(default)]
    pub file: Option<PathBuf>,
    #[serde(skip)]
    pub saved_image: bool,
    /// Full text for copying and viewing a selected clip. Omitted from Activity list responses.
    pub text: Option<String>,
    #[serde(skip)]
    archived: bool,
}

impl ActivityEvent {
    pub fn to_json(&self) -> Value {
        let (has_image, image_state) = if self.saved_image {
            (true, "available")
        } else if let Some(path) = self.file.as_deref() {
            if !path.is_file() {
                (false, "missing")
            } else if is_previewable_image(path) {
                (true, "available")
            } else {
                (false, "unsupported")
            }
        } else {
            (false, "none")
        };
        json!({
            "id": self.id,
            "ts": self.ts,
            "kind": self.kind,
            "size": self.size,
            "origin": self.origin,
            "status": self.status,
            "targets": self.targets.iter().map(|t| json!({"node": t.node, "status": t.status})).collect::<Vec<_>>(),
            "reason": self.reason,
            "latency_ms": self.latency_ms,
            "fingerprint": self.fingerprint,
            "sensitive": self.sensitive,
            "preview": self.preview,
            "has_image": has_image,
            "image_state": image_state,
            "has_text": self.text.as_deref().is_some_and(|t| !t.is_empty()),
        })
    }
}

fn is_previewable_image(path: &std::path::Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp"))
}

/// The row's overall status from its targets. One device that took the clip is a delivery.
pub fn overall_status(targets: &[Target], override_status: Option<&str>) -> String {
    if let Some(s) = override_status.filter(|s| !s.is_empty()) {
        return s.to_string();
    }
    if targets.is_empty() {
        return "skipped".into();
    }
    let has = |s: &str| targets.iter().any(|t| t.status == s);
    if has("delivered") || has("deferred") || has("mirrored") {
        return if has("rejected") { "partial".into() } else { "delivered".into() };
    }
    if targets.iter().all(|t| t.status == "paused" || t.status == "superseded") {
        return "paused".into();
    }
    if has("queued") {
        return "queued".into();
    }
    if has("rejected") {
        return "skipped".into();
    }
    "partial".into()
}

#[derive(Default)]
pub struct RecordArgs<'a> {
    pub kind: &'a str,
    pub size: u64,
    pub origin: &'a str,
    pub targets: Vec<Target>,
    pub status: Option<&'a str>,
    pub reason: String,
    pub latency_ms: Option<u64>,
    pub fingerprint: &'a str,
    pub sensitive: bool,
    pub text: Option<String>,
    pub image: Option<(&'a str, &'a [u8])>,
}

pub struct ActivityLog {
    capacity: usize,
    previews: AtomicBool,
    next_id: AtomicU64,
    events: Mutex<VecDeque<ActivityEvent>>,
    archive: Option<Box<dyn ActivityArchive>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub struct RetentionPolicy {
    pub days: u32,
    pub storage_mb: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub until_restart: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub save_images: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

impl RetentionPolicy {
    pub const RECOMMENDED: Self = Self { days: 7, storage_mb: 256, until_restart: false, save_images: false };

    pub fn is_valid(self) -> bool {
        self.days <= 365 && (64..=10_000).contains(&self.storage_mb)
    }

    pub fn storage_bytes(self) -> u64 {
        u64::from(self.storage_mb) * 1_000_000
    }

    pub fn cutoff(self, now: f64) -> Option<f64> {
        (self.days != 0).then(|| now - f64::from(self.days) * 86_400.0)
    }
}

pub trait ActivityArchive: Send + Sync {
    fn last_id(&self) -> u64;
    fn status(&self) -> Value;
    fn configure(&self, policy: Option<RetentionPolicy>) -> Result<(), String>;
    fn record(&self, event: &ActivityEvent, image: Option<(&str, &[u8])>) -> bool;
    fn update(&self, event: &ActivityEvent);
    fn find(&self, id: u64) -> Option<ActivityEvent>;
    fn image(&self, id: u64) -> Option<(Vec<u8>, &'static str)>;
    fn list(&self, limit: usize, after: u64, before: u64, matches: &dyn Fn(&ActivityEvent) -> bool) -> Vec<ActivityEvent>;
    fn clear(&self) -> Result<(), String>;
    fn redact_text(&self) -> Result<(), String>;
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn maintain(&self);
}

impl ActivityLog {
    pub fn new(capacity: usize, previews: bool) -> Self {
        ActivityLog {
            capacity,
            previews: AtomicBool::new(previews),
            next_id: AtomicU64::new(1),
            events: Mutex::new(VecDeque::with_capacity(capacity)),
            archive: None,
        }
    }

    pub fn with_archive(mut self, archive: Box<dyn ActivityArchive>) -> Self {
        self.next_id.store(archive.last_id().saturating_add(1), Ordering::Relaxed);
        self.archive = Some(archive);
        self
    }

    pub fn retention(&self) -> Value {
        let mut status = self.archive.as_deref().map_or_else(|| json!({"policy": null, "used_bytes": 0}), ActivityArchive::status);
        status["recommended"] = json!(RetentionPolicy::RECOMMENDED);
        status
    }

    pub fn configure_retention(&self, policy: Option<RetentionPolicy>) -> Result<(), String> {
        let _events = self.events.lock().unwrap();
        self.archive.as_deref().ok_or("Activity storage is unavailable")?.configure(policy)
    }

    pub fn maintain(&self) {
        if let Some(archive) = &self.archive {
            archive.maintain();
        }
    }

    pub fn record(&self, a: RecordArgs) -> u64 {
        let mut events = self.events.lock().unwrap();
        let previews = self.previews.load(Ordering::Relaxed);
        let plain_text = a.text.is_some() && previews && !a.sensitive && a.kind == "text";
        let preview = if plain_text { a.text.as_deref().map(|t| t.chars().take(PREVIEW_CHARS).collect()) } else { None };
        let keep = if plain_text { a.text.filter(|t| t.chars().count() <= KEEP_TEXT_CHARS) } else { None };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let status = overall_status(&a.targets, a.status);
        let queued: Vec<String> = a.targets.iter().filter(|t| t.status == "queued").map(|t| t.node.clone()).collect();
        let mut event = ActivityEvent {
            id,
            ts: crate::model::now(),
            kind: a.kind.into(),
            size: a.size,
            origin: a.origin.into(),
            status,
            targets: a.targets,
            reason: a.reason,
            latency_ms: a.latency_ms,
            fingerprint: if a.sensitive { String::new() } else { a.fingerprint.into() },
            sensitive: a.sensitive,
            preview,
            file: None,
            saved_image: false,
            text: keep,
            archived: false,
        };
        // The outbox keeps one slot per device, so a newer queued clip replaces the older one. Older rows stop claiming they wait.
        for old in events.iter_mut() {
            let mut changed = false;
            for t in old.targets.iter_mut() {
                if t.status == "queued" && queued.contains(&t.node) {
                    t.status = "superseded".into();
                    changed = true;
                }
            }
            if changed {
                old.status = overall_status(&old.targets, None);
                self.update_archived(old);
            }
        }
        if !event.sensitive {
            if let Some(archive) = &self.archive {
                event.archived = archive.record(&event, a.image);
            }
        }
        if events.len() == self.capacity {
            events.pop_front();
        }
        events.push_back(event);
        id
    }

    /// Newest first. `after` returns only events with a larger id, for polling.
    pub fn list(&self, limit: usize, after: u64, kind: Option<&str>, status: Option<&str>, query: Option<&str>, sensitive: Option<bool>) -> Vec<Value> {
        self.list_before(limit, after, None, kind, status, query, sensitive)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn list_before(
        &self,
        limit: usize,
        after: u64,
        before: Option<u64>,
        kind: Option<&str>,
        status: Option<&str>,
        query: Option<&str>,
        sensitive: Option<bool>,
    ) -> Vec<Value> {
        let events = self.events.lock().unwrap();
        let previews = self.previews.load(Ordering::Relaxed);
        let q = query.unwrap_or_default().to_lowercase();
        let before = before.unwrap_or(i64::MAX as u64);
        let matches = |e: &ActivityEvent| {
            if kind.is_some_and(|k| !k.is_empty() && e.kind != k) {
                return false;
            }
            if status.is_some_and(|s| !s.is_empty() && e.status != s) {
                return false;
            }
            if sensitive.is_some_and(|s| e.sensitive != s) {
                return false;
            }
            if !q.is_empty() {
                let preview = if previews { e.preview.as_deref().unwrap_or("") } else { "" };
                let hay = format!("{} {} {} {}", preview, e.origin, e.reason, e.kind).to_lowercase();
                if !hay.contains(&q) && !e.targets.iter().any(|t| t.node.to_lowercase().contains(&q)) {
                    return false;
                }
            }
            true
        };
        let mut saved = self.archive.as_ref().map_or_else(Vec::new, |archive| archive.list(limit, after, before, &matches));
        for e in &mut saved {
            e.file = events.iter().find(|live| live.id == e.id).and_then(|live| live.file.clone()).or_else(|| e.file.take());
            if !previews {
                e.preview = None;
                e.text = None;
            }
        }
        let live = events.iter().rev().filter(|e| !e.archived && e.id > after && e.id < before && matches(e)).take(limit);
        let mut out: Vec<_> = saved.iter().chain(live).collect();
        out.sort_unstable_by_key(|e| std::cmp::Reverse(e.id));
        out.into_iter().take(limit).map(ActivityEvent::to_json).collect()
    }

    /// Add a short note to the newest picture from `origin`, once.
    pub fn annotate_last_image(&self, origin: &str, note: &str) {
        let mut events = self.events.lock().unwrap();
        if let Some(e) = events.iter_mut().rev().find(|e| e.kind == "image" && e.origin == origin) {
            if !e.reason.contains(note) {
                e.reason = if e.reason.is_empty() { note.into() } else { format!("{}. {note}", e.reason) };
                self.update_archived(e);
            }
        }
    }

    pub fn set_file(&self, id: u64, path: PathBuf) {
        let mut events = self.events.lock().unwrap();
        if let Some(e) = events.iter_mut().find(|e| e.id == id) {
            e.file = Some(path);
            self.update_archived(e);
        }
    }

    pub fn get_text(&self, id: u64) -> Option<String> {
        let events = self.events.lock().unwrap();
        if !self.previews.load(Ordering::Relaxed) {
            return None;
        }
        if let Some(event) = events.iter().find(|e| e.id == id && !e.archived) {
            return event.text.clone();
        }
        self.archive.as_ref()?.find(id)?.text
    }

    pub fn get_file(&self, id: u64) -> Option<PathBuf> {
        let events = self.events.lock().unwrap();
        if let Some(event) = events.iter().find(|e| e.id == id) {
            if event.archived {
                return self.archive.as_ref()?.find(id)?.file.or_else(|| event.file.clone());
            }
            return event.file.clone();
        }
        self.archive.as_ref()?.find(id)?.file
    }

    pub fn saved_image(&self, id: u64) -> Option<(Vec<u8>, &'static str)> {
        self.archive.as_ref()?.image(id)
    }

    pub fn clear(&self) -> Result<(), String> {
        let mut events = self.events.lock().unwrap();
        if let Some(archive) = &self.archive {
            archive.clear()?;
        }
        events.clear();
        Ok(())
    }

    pub fn set_previews(&self, enabled: bool) -> Result<(), String> {
        let mut events = self.events.lock().unwrap();
        self.previews.store(enabled, Ordering::Relaxed);
        if !enabled {
            for e in events.iter_mut() {
                e.preview = None;
                e.text = None;
            }
            if let Some(archive) = &self.archive {
                archive.redact_text()?;
            }
        }
        Ok(())
    }

    pub fn len(&self) -> usize {
        let events = self.events.lock().unwrap();
        events.iter().filter(|e| !e.archived).count() + self.archive.as_ref().map_or(0, |archive| archive.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn update_archived(&self, event: &ActivityEvent) {
        if event.archived {
            if let Some(archive) = &self.archive {
                archive.update(event);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_vectors() {
        let v: Value = serde_json::from_str(include_str!("../../../../tests/vectors/activity.json")).unwrap();
        for row in v["overall_status"].as_array().unwrap() {
            let targets: Vec<Target> =
                row["statuses"].as_array().unwrap().iter().enumerate().map(|(i, s)| Target::new(format!("n{i}"), s.as_str().unwrap())).collect();
            assert_eq!(overall_status(&targets, row["override"].as_str()), row["expected"].as_str().unwrap(), "{row}");
        }
        assert_eq!(v["preview_chars"], PREVIEW_CHARS);
        assert_eq!(v["keep_text_chars"], KEEP_TEXT_CHARS);
    }

    #[test]
    fn newer_queued_row_supersedes_older() {
        let log = ActivityLog::new(500, true);
        log.record(RecordArgs { kind: "text", origin: "laptop", targets: vec![Target::new("pixel", "queued")], text: Some("a".into()), ..Default::default() });
        log.record(RecordArgs { kind: "text", origin: "laptop", targets: vec![Target::new("pixel", "queued")], text: Some("b".into()), ..Default::default() });
        let rows = log.list(10, 0, None, None, None, None);
        assert_eq!(rows[1]["targets"][0]["status"], "superseded");
        assert_eq!(rows[1]["status"], "paused");
        assert_eq!(rows[0]["status"], "queued");
    }

    #[test]
    fn sensitive_rows_keep_nothing() {
        let log = ActivityLog::new(5, true);
        let id =
            log.record(RecordArgs { kind: "text", origin: "phone", sensitive: true, fingerprint: "abc", text: Some("123456".into()), ..Default::default() });
        let row = &log.list(1, 0, None, None, None, None)[0];
        assert_eq!(row["fingerprint"], "");
        assert!(row["preview"].is_null());
        assert!(log.get_text(id).is_none());
    }
}
