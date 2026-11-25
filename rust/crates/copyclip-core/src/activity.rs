//! In-memory record of recent clips: what moved, where it went, and why anything was skipped.
//!
//! NOTE: Memory only, never written to disk or to the log.
//! NOTE: Previews are short and optional, and sensitive clips and images never carry one, so the list is safe to show.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};

pub const PREVIEW_CHARS: usize = 140;
/// Longest text kept in memory so it can be copied again from Activity.
pub const KEEP_TEXT_CHARS: usize = 20_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub node: String,
    pub status: String,
}

impl Target {
    pub fn new(node: impl Into<String>, status: impl Into<String>) -> Self {
        Target { node: node.into(), status: status.into() }
    }
}

#[derive(Debug, Clone)]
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
    /// Saved picture on this PC. Never sent to the window.
    pub file: Option<PathBuf>,
    /// Full text for Copy. Memory only, never sent to the window.
    pub text: Option<String>,
}

impl ActivityEvent {
    pub fn to_json(&self) -> Value {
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
            "has_image": self.file.is_some(),
            "has_text": self.text.as_deref().is_some_and(|t| !t.is_empty()),
        })
    }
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
}

pub struct ActivityLog {
    capacity: usize,
    previews: AtomicBool,
    next_id: AtomicU64,
    events: Mutex<VecDeque<ActivityEvent>>,
}

impl ActivityLog {
    pub fn new(capacity: usize, previews: bool) -> Self {
        ActivityLog {
            capacity,
            previews: AtomicBool::new(previews),
            next_id: AtomicU64::new(1),
            events: Mutex::new(VecDeque::with_capacity(capacity)),
        }
    }

    pub fn record(&self, a: RecordArgs) -> u64 {
        let previews = self.previews.load(Ordering::Relaxed);
        let plain_text = a.text.is_some() && previews && !a.sensitive && a.kind == "text";
        let preview = if plain_text { a.text.as_deref().map(|t| t.chars().take(PREVIEW_CHARS).collect()) } else { None };
        let keep = if plain_text { a.text.filter(|t| t.chars().count() <= KEEP_TEXT_CHARS) } else { None };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let status = overall_status(&a.targets, a.status);
        let queued: Vec<String> = a.targets.iter().filter(|t| t.status == "queued").map(|t| t.node.clone()).collect();
        let event = ActivityEvent {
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
            text: keep,
        };
        let mut events = self.events.lock().unwrap();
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
        let events = self.events.lock().unwrap();
        let q = query.unwrap_or_default().to_lowercase();
        let mut out = Vec::new();
        for e in events.iter().rev() {
            if e.id <= after {
                break;
            }
            if kind.is_some_and(|k| !k.is_empty() && e.kind != k) {
                continue;
            }
            if status.is_some_and(|s| !s.is_empty() && e.status != s) {
                continue;
            }
            if sensitive.is_some_and(|s| e.sensitive != s) {
                continue;
            }
            if !q.is_empty() {
                let hay = format!("{} {} {} {}", e.preview.as_deref().unwrap_or(""), e.origin, e.reason, e.kind).to_lowercase();
                if !hay.contains(&q) && !e.targets.iter().any(|t| t.node.to_lowercase().contains(&q)) {
                    continue;
                }
            }
            out.push(e.to_json());
            if out.len() >= limit {
                break;
            }
        }
        out
    }

    /// Add a short note to the newest picture from `origin`, once.
    pub fn annotate_last_image(&self, origin: &str, note: &str) {
        let mut events = self.events.lock().unwrap();
        if let Some(e) = events.iter_mut().rev().find(|e| e.kind == "image" && e.origin == origin) {
            if !e.reason.contains(note) {
                e.reason = if e.reason.is_empty() { note.into() } else { format!("{}. {note}", e.reason) };
            }
        }
    }

    pub fn set_file(&self, id: u64, path: PathBuf) {
        if let Some(e) = self.events.lock().unwrap().iter_mut().find(|e| e.id == id) {
            e.file = Some(path);
        }
    }

    pub fn get_text(&self, id: u64) -> Option<String> {
        self.events.lock().unwrap().iter().find(|e| e.id == id).and_then(|e| e.text.clone())
    }

    pub fn get_file(&self, id: u64) -> Option<PathBuf> {
        self.events.lock().unwrap().iter().find(|e| e.id == id).and_then(|e| e.file.clone())
    }

    pub fn clear(&self) {
        self.events.lock().unwrap().clear();
    }

    pub fn set_previews(&self, enabled: bool) {
        self.previews.store(enabled, Ordering::Relaxed);
        if !enabled {
            for e in self.events.lock().unwrap().iter_mut() {
                e.preview = None;
                e.text = None;
            }
        }
    }

    pub fn len(&self) -> usize {
        self.events.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_vectors() {
        let v: Value = serde_json::from_str(include_str!("../../../../tests/vectors/activity.json")).unwrap();
        for row in v["overall_status"].as_array().unwrap() {
            let targets: Vec<Target> = row["statuses"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(i, s)| Target::new(format!("n{i}"), s.as_str().unwrap()))
                .collect();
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
        let id = log.record(RecordArgs { kind: "text", origin: "phone", sensitive: true, fingerprint: "abc", text: Some("123456".into()), ..Default::default() });
        let row = &log.list(1, 0, None, None, None, None)[0];
        assert_eq!(row["fingerprint"], "");
        assert!(row["preview"].is_null());
        assert!(log.get_text(id).is_none());
    }
}
