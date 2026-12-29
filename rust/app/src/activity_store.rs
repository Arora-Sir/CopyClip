//! Local opt-in Activity storage. Clip fields are encrypted before reaching SQLite.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use copyclip_core::activity::{ActivityArchive, ActivityEvent, RetentionPolicy};
use copyclip_core::model::now;
use copyclip_platform::user_data::{protect, unprotect};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const UNAVAILABLE: &str = "Saved Activity history is unavailable. New clips stay in this session.";
const WRITE_FAILED: &str = "Some clips could not be saved to Activity history.";
const BOOT_UNAVAILABLE: &str = "Windows restart detection is unavailable. Saved history is hidden while CopyClip retries.";
const MAX_IMAGE_BYTES: usize = 16_000_000;

#[derive(Default)]
struct State {
    db: Option<Connection>,
    policy: Option<RetentionPolicy>,
    problem: Option<&'static str>,
    redaction_pending: bool,
    last_prune: Option<Instant>,
    boot: Option<String>,
}

pub struct ActivityStore {
    path: PathBuf,
    state: Mutex<State>,
}

impl ActivityStore {
    pub fn open(path: PathBuf, previews: bool) -> Self {
        let boot = path.is_file().then(copyclip_platform::user_data::boot_identifier).flatten();
        Self::open_with_boot(path, previews, boot)
    }

    fn open_with_boot(path: PathBuf, previews: bool, boot: Option<String>) -> Self {
        let mut state = State { boot, ..State::default() };
        match path.try_exists() {
            Ok(false) => {}
            Ok(true) => match open_db(&path).and_then(|mut db| {
                let policy = read_policy(&db)?;
                if let Some(policy) = policy {
                    let tx = db.transaction()?;
                    if let Some(boot) = state.boot.as_deref().filter(|_| policy.until_restart) {
                        prune_previous_boot(&tx, boot)?;
                    }
                    prune(&tx, policy, now())?;
                    tx.commit()?;
                    if !previews {
                        redact(&mut db)?;
                    }
                }
                Ok((db, policy))
            }) {
                Ok((db, policy)) => {
                    state.db = Some(db);
                    state.policy = policy;
                }
                Err(_) => state.problem = Some(UNAVAILABLE),
            },
            Err(_) => state.problem = Some(UNAVAILABLE),
        }
        Self { path, state: Mutex::new(state) }
    }

    fn read<T>(&self, lookup: impl FnOnce(&Connection, RetentionPolicy) -> Result<T>) -> Option<T> {
        let state = self.state.lock().unwrap();
        if state.redaction_pending || state.awaiting_boot() {
            return None;
        }
        lookup(state.db.as_ref()?, state.policy?).ok()
    }
}

impl State {
    fn awaiting_boot(&self) -> bool {
        self.boot.is_none() && self.policy.is_some_and(|p| p.until_restart)
    }

    fn refresh_boot(&mut self) {
        if self.boot.is_some() {
            return;
        }
        if let Some(boot) = copyclip_platform::user_data::boot_identifier() {
            if !self.awaiting_boot() || self.db.as_ref().is_some_and(|db| prune_previous_boot(db, &boot).is_ok()) {
                self.boot = Some(boot);
            }
        }
    }
}

impl ActivityArchive for ActivityStore {
    fn last_id(&self) -> u64 {
        let state = self.state.lock().unwrap();
        state.db.as_ref().and_then(|db| db.query_row("SELECT last_id FROM retention", [], |r| r.get(0)).ok()).unwrap_or_default()
    }

    fn status(&self) -> Value {
        let state = self.state.lock().unwrap();
        let used = state.db.as_ref().and_then(|db| usage(db).ok()).unwrap_or_default();
        let problem = if state.awaiting_boot() { Some(BOOT_UNAVAILABLE) } else { state.problem };
        json!({"policy": state.policy, "used_bytes": used, "problem": problem})
    }

    fn configure(&self, policy: Option<RetentionPolicy>) -> std::result::Result<(), String> {
        let mut state = self.state.lock().unwrap();
        if let Some(policy) = policy {
            if !policy.is_valid() {
                return Err("Choose up to 365 days and between 64 MB and 10 GB".into());
            }
            state.refresh_boot();
            if (policy.until_restart || state.awaiting_boot()) && state.boot.is_none() {
                return Err("Windows restart detection is unavailable. Saved history cannot be kept with this change yet.".into());
            }
        }
        let boot = state.boot.clone();
        let result = (|| -> Result<()> {
            if state.db.is_none() {
                if self.path.try_exists()? {
                    return Err("The existing Activity database could not be opened".into());
                }
                if policy.is_none() {
                    return Ok(());
                }
                state.db = Some(open_db(&self.path)?);
            }
            let db = state.db.as_mut().unwrap();
            let tx = db.transaction()?;
            let timestamp = now();
            if let Some(old) = read_policy(&tx)? {
                if let Some(boot) = boot.as_deref().filter(|_| old.until_restart) {
                    prune_previous_boot(&tx, boot)?;
                }
                prune(&tx, old, timestamp)?;
            }
            if let Some(policy) = policy {
                if let Some(boot) = boot.as_deref().filter(|_| policy.until_restart) {
                    prune_previous_boot(&tx, boot)?;
                }
                if !policy.save_images {
                    tx.execute("DELETE FROM images", [])?;
                }
                prune(&tx, policy, timestamp)?;
            } else {
                tx.execute("DELETE FROM events", [])?;
            }
            tx.execute(
                "UPDATE retention SET days = ?1, storage_mb = ?2, until_restart = ?3, save_images = ?4",
                params![policy.map(|p| p.days), policy.map(|p| p.storage_mb), policy.is_some_and(|p| p.until_restart), policy.is_some_and(|p| p.save_images)],
            )?;
            tx.commit()?;
            reclaim(db);
            Ok(())
        })();
        match result {
            Ok(()) => {
                state.policy = policy;
                if policy.is_none() {
                    state.redaction_pending = false;
                }
                state.problem = state.redaction_pending.then_some(UNAVAILABLE);
                Ok(())
            }
            Err(_) => {
                state.problem = Some(UNAVAILABLE);
                Err("Could not apply Activity retention settings".into())
            }
        }
    }

    fn record(&self, event: &ActivityEvent, image: Option<(&str, &[u8])>) -> bool {
        if event.sensitive {
            return false;
        }
        let mut state = self.state.lock().unwrap();
        let Some(policy) = state.policy.filter(|_| !state.redaction_pending && !state.awaiting_boot()) else { return false };
        let boot = state.boot.clone();
        let result = (|| -> Result<bool> {
            let data = protect(&serde_json::to_vec(event)?)?;
            if data.len() as u64 > policy.storage_bytes() {
                return Ok(false);
            }
            let tx = state.db.as_mut().unwrap().transaction()?;
            tx.execute(
                "INSERT INTO events (id, captured, has_text, contents, boot) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![event.id, event.ts, event.preview.is_some() || event.text.is_some(), data, boot],
            )?;
            if let Some((mime, bytes)) =
                image.filter(|(_, data)| policy.save_images && event.kind == "image" && !data.is_empty() && data.len() <= MAX_IMAGE_BYTES)
            {
                if let Some(code) = IMAGE_MIMES.iter().position(|known| *known == mime) {
                    let mut encoded = Vec::with_capacity(bytes.len() + 1);
                    encoded.push(code as u8);
                    encoded.extend_from_slice(bytes);
                    tx.execute("INSERT INTO images (id, contents) VALUES (?1, ?2)", params![event.id, protect(&encoded)?])?;
                }
            }
            tx.execute("UPDATE retention SET last_id = max(last_id, ?1)", [event.id])?;
            prune(&tx, policy, now())?;
            tx.commit()?;
            Ok(true)
        })();
        match result {
            Ok(saved) => saved,
            Err(_) => {
                state.problem = Some(WRITE_FAILED);
                false
            }
        }
    }

    fn update(&self, event: &ActivityEvent) {
        let mut state = self.state.lock().unwrap();
        let Some(policy) = state.policy.filter(|_| !state.redaction_pending && !state.awaiting_boot()) else { return };
        let result = (|| -> Result<()> {
            let data = protect(&serde_json::to_vec(event)?)?;
            let tx = state.db.as_mut().unwrap().transaction()?;
            tx.execute("UPDATE events SET contents = ?1 WHERE id = ?2", params![data, event.id])?;
            prune(&tx, policy, now())?;
            tx.commit()?;
            Ok(())
        })();
        if result.is_err() {
            state.problem = Some(WRITE_FAILED);
        }
    }

    fn find(&self, id: u64) -> Option<ActivityEvent> {
        self.read(|db, policy| {
            let data: Option<Vec<u8>> =
                db.query_row("SELECT contents FROM events WHERE id = ?1 AND captured > ?2", params![id, cutoff(policy)], |r| r.get(0)).optional()?;
            data.map(|data| decode(&data)).transpose()
        })
        .flatten()
    }

    fn image(&self, id: u64) -> Option<(Vec<u8>, &'static str)> {
        self.read(|db, policy| {
            if !policy.save_images {
                return Ok(None);
            }
            let data: Option<Vec<u8>> = db
                .query_row("SELECT images.contents FROM images JOIN events USING (id) WHERE id = ?1 AND captured > ?2", params![id, cutoff(policy)], |r| {
                    r.get(0)
                })
                .optional()?;
            let Some(data) = data else { return Ok(None) };
            let decoded = unprotect(&data)?;
            Ok(decoded.split_first().and_then(|(code, bytes)| IMAGE_MIMES.get(usize::from(*code)).map(|mime| (bytes.to_vec(), *mime))))
        })
        .flatten()
    }

    fn list(&self, limit: usize, after: u64, before: u64, matches: &dyn Fn(&ActivityEvent) -> bool) -> Vec<ActivityEvent> {
        self.read(|db, policy| {
            let mut stmt = db.prepare_cached(
                "SELECT contents, (?4 AND EXISTS(SELECT 1 FROM images WHERE images.id = events.id))
                FROM events WHERE id > ?1 AND id < ?2 AND captured > ?3 ORDER BY id DESC",
            )?;
            let mut rows = stmt.query(params![after, before, cutoff(policy), policy.save_images])?;
            let mut events = Vec::new();
            while events.len() < limit {
                let Some(row) = rows.next()? else { break };
                let data: Vec<u8> = row.get(0)?;
                if let Ok(mut event) = decode(&data) {
                    event.saved_image = row.get(1)?;
                    if matches(&event) {
                        events.push(event);
                    }
                }
            }
            Ok(events)
        })
        .unwrap_or_default()
    }

    fn clear(&self) -> std::result::Result<(), String> {
        let mut state = self.state.lock().unwrap();
        if state.db.is_none() && self.path.exists() {
            return Err("Saved Activity history could not be opened for clearing".into());
        }
        if let Some(db) = &state.db {
            db.execute("DELETE FROM events", []).map_err(|_| "Could not clear saved Activity history")?;
            reclaim(db);
        }
        state.redaction_pending = false;
        state.problem = None;
        Ok(())
    }

    fn redact_text(&self) -> std::result::Result<(), String> {
        let mut state = self.state.lock().unwrap();
        let Some(db) = state.db.as_mut() else {
            return if self.path.exists() { Err("Saved Activity history could not be opened to remove previews".into()) } else { Ok(()) };
        };
        state.redaction_pending = redact(db).is_err();
        if state.redaction_pending {
            state.problem = Some(UNAVAILABLE);
            return Err("Could not remove saved Activity text".into());
        }
        Ok(())
    }

    fn len(&self) -> usize {
        self.read(|db, policy| Ok(db.query_row("SELECT count(*) FROM events WHERE captured > ?1", [cutoff(policy)], |r| r.get(0))?)).unwrap_or_default()
    }

    fn maintain(&self) {
        let mut state = self.state.lock().unwrap();
        let Some(policy) = state.policy else { return };
        if state.last_prune.is_some_and(|last| last.elapsed() < Duration::from_secs(60)) {
            return;
        }
        state.last_prune = Some(Instant::now());
        state.refresh_boot();
        if let Some(db) = &state.db {
            if prune(db, policy, now()).is_err() {
                state.problem = Some(WRITE_FAILED);
            } else {
                reclaim(db);
            }
        }
    }
}

const IMAGE_MIMES: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];

fn prune_previous_boot(db: &Connection, boot: &str) -> rusqlite::Result<()> {
    db.execute("DELETE FROM events WHERE boot IS NOT ?1", [boot])?;
    Ok(())
}

fn open_db(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
        // NOTE: Restrict the folder so the database and each journal SQLite creates inside it inherit the same access.
        copyclip_platform::shell::restrict_to_current_user(parent);
        // NOTE: Restrict an existing database too, because its own explicit entries survive the folder change.
        copyclip_platform::shell::restrict_to_current_user(path);
    }
    let mut db = Connection::open(path)?;
    db.busy_timeout(Duration::from_millis(200))?;
    db.pragma_update(None, "secure_delete", "ON")?;
    db.pragma_update(None, "foreign_keys", "ON")?;
    let version = db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))?;
    match version {
        0 => {
            db.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
            let tx = db.transaction()?;
            tx.execute_batch(
                "CREATE TABLE retention (days INTEGER, storage_mb INTEGER, last_id INTEGER NOT NULL, used INTEGER NOT NULL);
                 INSERT INTO retention VALUES (NULL, NULL, 0, 0);
                 CREATE TABLE events (id INTEGER PRIMARY KEY, captured REAL NOT NULL, has_text INTEGER NOT NULL, contents BLOB NOT NULL);
                 CREATE INDEX events_by_age ON events(captured, id);
                 CREATE TRIGGER event_insert AFTER INSERT ON events BEGIN UPDATE retention SET used = used + length(NEW.contents); END;
                 CREATE TRIGGER event_delete AFTER DELETE ON events BEGIN UPDATE retention SET used = used - length(OLD.contents); END;
                 CREATE TRIGGER event_update AFTER UPDATE OF contents ON events BEGIN
                    UPDATE retention SET used = used + length(NEW.contents) - length(OLD.contents);
                 END;
                 PRAGMA user_version = 1;",
            )?;
            tx.commit()?;
        }
        1 | 2 => {}
        _ => return Err("Unsupported Activity history database version".into()),
    }
    if version < 2 {
        let tx = db.transaction()?;
        tx.execute_batch(
            "ALTER TABLE retention ADD COLUMN until_restart INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE retention ADD COLUMN save_images INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE events ADD COLUMN boot TEXT;
            CREATE TABLE images (id INTEGER PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE, contents BLOB NOT NULL);
            CREATE TRIGGER image_insert AFTER INSERT ON images BEGIN UPDATE retention SET used = used + length(NEW.contents); END;
            CREATE TRIGGER image_delete AFTER DELETE ON images BEGIN UPDATE retention SET used = used - length(OLD.contents); END;
            PRAGMA user_version = 2;",
        )?;
        tx.commit()?;
    }
    Ok(db)
}

fn read_policy(db: &Connection) -> Result<Option<RetentionPolicy>> {
    let policy = db.query_row("SELECT days, storage_mb, until_restart, save_images FROM retention", [], |r| {
        let days: Option<u32> = r.get(0)?;
        let limit: Option<u32> = r.get(1)?;
        let until_restart = r.get(2)?;
        let save_images = r.get(3)?;
        Ok(days.zip(limit).map(|(days, storage_mb)| RetentionPolicy { days, storage_mb, until_restart, save_images }))
    })?;
    if policy.is_some_and(|p| !p.is_valid()) {
        return Err("Invalid Activity retention policy".into());
    }
    Ok(policy)
}

fn usage(db: &Connection) -> rusqlite::Result<u64> {
    db.query_row("SELECT used FROM retention", [], |r| r.get(0))
}

fn cutoff(policy: RetentionPolicy) -> f64 {
    policy.cutoff(now()).unwrap_or(0.0)
}

fn prune(db: &Connection, policy: RetentionPolicy, timestamp: f64) -> rusqlite::Result<()> {
    if let Some(cutoff) = policy.cutoff(timestamp) {
        db.execute("DELETE FROM events WHERE captured <= ?1", [cutoff])?;
    }
    trim_to_budget(db, policy.storage_bytes())
}

fn trim_to_budget(db: &Connection, bytes: u64) -> rusqlite::Result<()> {
    if usage(db)? > bytes {
        db.execute(
            "DELETE FROM events WHERE id IN (
                SELECT id FROM (
                    SELECT events.id, sum(length(events.contents) + coalesce(length(images.contents), 0))
                    OVER (ORDER BY captured DESC, events.id DESC) AS bytes FROM events LEFT JOIN images USING (id)
                ) WHERE bytes > ?1
            )",
            [bytes],
        )?;
    }
    Ok(())
}

fn decode(data: &[u8]) -> Result<ActivityEvent> {
    Ok(serde_json::from_slice(&unprotect(data)?)?)
}

fn redact(db: &mut Connection) -> Result<()> {
    let tx = db.transaction()?;
    loop {
        let mut batch = tx.prepare_cached("SELECT id, contents FROM events WHERE has_text = 1 LIMIT 128")?;
        let rows = batch.query_map([], |r| Ok((r.get::<_, u64>(0)?, r.get::<_, Vec<u8>>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        if rows.is_empty() {
            break;
        }
        for (id, data) in rows {
            let mut event = decode(&data)?;
            event.text = None;
            event.preview = None;
            let data = protect(&serde_json::to_vec(&event)?)?;
            tx.execute("UPDATE events SET has_text = 0, contents = ?1 WHERE id = ?2", params![data, id])?;
        }
    }
    tx.commit()?;
    reclaim(db);
    Ok(())
}

fn reclaim(db: &Connection) {
    let _ = db.execute_batch("PRAGMA incremental_vacuum");
}

#[cfg(test)]
mod tests {
    use super::*;
    use copyclip_core::activity::{ActivityLog, RecordArgs};

    #[test]
    fn opt_in_persists_new_text_but_keeps_sensitive_and_pre_opt_in_clips_in_memory() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("activity/history.sqlite3");
        let log = ActivityLog::new(500, true).with_archive(Box::new(ActivityStore::open_with_boot(path.clone(), true, Some("boot-a".into()))));
        let before = log.record(RecordArgs { kind: "text", text: Some("before consent".into()), ..Default::default() });
        assert!(!path.exists());
        log.configure_retention(Some(RetentionPolicy::RECOMMENDED)).unwrap();
        let contents = "Long text kept after reopening.\n".repeat(30);
        let normal = log.record(RecordArgs { kind: "text", text: Some(contents.clone()), ..Default::default() });
        let protected = log.record(RecordArgs { kind: "text", sensitive: true, text: Some("test secret".into()), ..Default::default() });
        assert_eq!(log.len(), 3);
        drop(log);
        let raw = std::fs::read(&path).unwrap();
        assert!(!raw.windows(14).any(|window| window == b"Long text kept"));
        let log = ActivityLog::new(500, true).with_archive(Box::new(ActivityStore::open_with_boot(path, true, Some("boot-a".into()))));
        assert_eq!(log.len(), 1);
        assert_eq!(log.get_text(normal).as_deref(), Some(contents.as_str()));
        assert!(log.get_text(before).is_none());
        assert!(log.get_text(protected).is_none());
        log.set_previews(false).unwrap();
        log.set_previews(true).unwrap();
        assert!(log.get_text(normal).is_none());
        log.clear().unwrap();
        assert!(log.is_empty());
    }

    #[test]
    fn expiry_and_budget_apply_independently_and_keep_the_newest_entries() {
        let db = open_db(Path::new(":memory:")).unwrap();
        let policy = RetentionPolicy { days: 1, ..RetentionPolicy::RECOMMENDED };
        let timestamp = 96_400.0;
        for (id, captured) in [(1, 10_000.0), (2, 10_001.0), (3, 90_000.0), (4, 90_000.0)] {
            db.execute("INSERT INTO events (id, captured, has_text, contents) VALUES (?1, ?2, 0, zeroblob(4))", params![id, captured]).unwrap();
        }
        prune(&db, policy, timestamp).unwrap();
        assert_eq!(usage(&db).unwrap(), 12);
        trim_to_budget(&db, 8).unwrap();
        assert_eq!(usage(&db).unwrap(), 8);
        let oldest: u64 = db.query_row("SELECT min(id) FROM events", [], |r| r.get(0)).unwrap();
        assert_eq!(oldest, 3);
    }

    #[test]
    fn boot_limited_history_survives_an_app_restart_and_expires_on_a_new_boot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        let open =
            |boot: Option<&str>| ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path.clone(), true, boot.map(str::to_owned))));
        let log = open(Some("boot-a"));
        log.configure_retention(Some(RetentionPolicy { until_restart: true, ..RetentionPolicy::RECOMMENDED })).unwrap();
        let id = log.record(RecordArgs { kind: "text", text: Some("boot test".into()), ..Default::default() });
        drop(log);
        let unknown = open(None);
        assert!(unknown.get_text(id).is_none());
        assert!(unknown.retention()["problem"].as_str().is_some());
        drop(unknown);
        assert_eq!(open(Some("boot-a")).get_text(id).as_deref(), Some("boot test"));
        assert!(open(Some("boot-b")).is_empty());
        assert!(open(Some("boot-a")).is_empty());
    }

    #[test]
    fn image_opt_in_counts_payload_bytes_and_removes_only_owned_copies() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        let screenshot = dir.path().join("original.png");
        let bytes = b"test image bytes";
        std::fs::write(&screenshot, bytes).unwrap();
        let open = || ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path.clone(), true, Some("boot-a".into()))));
        let log = open();
        log.configure_retention(Some(RetentionPolicy::RECOMMENDED)).unwrap();
        let record =
            |log: &ActivityLog, sensitive| log.record(RecordArgs { kind: "image", image: Some(("image/png", bytes)), sensitive, ..Default::default() });
        assert!(log.saved_image(record(&log, false)).is_none());
        log.configure_retention(Some(RetentionPolicy { save_images: true, ..RetentionPolicy::RECOMMENDED })).unwrap();
        let id = record(&log, false);
        log.set_file(id, screenshot.clone());
        assert!(log.saved_image(record(&log, true)).is_none());
        drop(log);
        let log = open();
        assert_eq!(log.saved_image(id), Some((bytes.to_vec(), "image/png")));
        let used = log.retention()["used_bytes"].as_u64().unwrap();
        log.configure_retention(Some(RetentionPolicy::RECOMMENDED)).unwrap();
        assert!(log.saved_image(id).is_none());
        assert!(log.retention()["used_bytes"].as_u64().unwrap() < used);
        assert_eq!(log.len(), 2);
        log.clear().unwrap();
        assert_eq!(log.retention()["used_bytes"], 0);
        assert_eq!(std::fs::read(screenshot).unwrap(), bytes);
    }

    #[test]
    fn unavailable_boot_hides_history_keeps_new_clips_in_memory_and_recovers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        let open =
            |boot: Option<&str>| ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path.clone(), true, boot.map(str::to_owned))));
        let log = open(Some("boot-a"));
        log.configure_retention(Some(RetentionPolicy { until_restart: true, ..RetentionPolicy::RECOMMENDED })).unwrap();
        let saved_id = log.record(RecordArgs { kind: "text", text: Some("from boot a".into()), ..Default::default() });
        drop(log);

        let log = open(None);
        assert_eq!(log.len(), 0);
        assert!(log.get_text(saved_id).is_none());
        assert_eq!(log.retention()["problem"], BOOT_UNAVAILABLE);
        let mem_id = log.record(RecordArgs { kind: "text", text: Some("in memory during outage".into()), ..Default::default() });
        assert_eq!(log.get_text(mem_id).as_deref(), Some("in memory during outage"));
        assert_eq!(log.len(), 1);

        // Recovering calls the real Windows boot identifier and prunes the old boot.
        log.maintain();
        assert!(log.retention()["problem"].is_null());
        let after_recovery = log.record(RecordArgs { kind: "text", text: Some("after recovery".into()), ..Default::default() });
        drop(log);

        let live_boot = copyclip_platform::user_data::boot_identifier().expect("windows boot identifier");
        let reopened = open(Some(&live_boot));
        assert!(reopened.get_text(saved_id).is_none());
        assert!(reopened.get_text(mem_id).is_none());
        assert_eq!(reopened.get_text(after_recovery).as_deref(), Some("after recovery"));
    }

    #[test]
    fn timed_retention_survives_boot_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        let open = |boot: &str| ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path.clone(), true, Some(boot.into()))));
        let log = open("boot-a");
        log.configure_retention(Some(RetentionPolicy { days: 7, storage_mb: 256, until_restart: false, save_images: false })).unwrap();
        let id = log.record(RecordArgs { kind: "text", text: Some("survives restart".into()), ..Default::default() });
        drop(log);
        let reopened = open("boot-b");
        assert_eq!(reopened.get_text(id).as_deref(), Some("survives restart"));
    }

    #[test]
    fn v1_database_migrates_to_v2_preserving_entries_policy_and_safe_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch(
                "CREATE TABLE retention (days INTEGER, storage_mb INTEGER, last_id INTEGER NOT NULL, used INTEGER NOT NULL);
                 INSERT INTO retention VALUES (23, 1500, 1, 0);
                 CREATE TABLE events (id INTEGER PRIMARY KEY, captured REAL NOT NULL, has_text INTEGER NOT NULL, contents BLOB NOT NULL);
                 CREATE INDEX events_by_age ON events(captured, id);
                 CREATE TRIGGER event_insert AFTER INSERT ON events BEGIN UPDATE retention SET used = used + length(NEW.contents); END;
                 CREATE TRIGGER event_delete AFTER DELETE ON events BEGIN UPDATE retention SET used = used - length(OLD.contents); END;
                 CREATE TRIGGER event_update AFTER UPDATE OF contents ON events BEGIN
                    UPDATE retention SET used = used + length(NEW.contents) - length(OLD.contents);
                 END;
                 PRAGMA user_version = 1;",
            )
            .unwrap();
            let ev = json!({
                "id": 1,
                "ts": now(),
                "kind": "text",
                "size": 16,
                "origin": "laptop",
                "status": "delivered",
                "targets": [],
                "reason": "",
                "latency_ms": 12,
                "fingerprint": "abc",
                "sensitive": false,
                "preview": "migrated v1 text",
                "text": "migrated v1 text",
            });
            let enc = protect(&serde_json::to_vec(&ev).unwrap()).unwrap();
            db.execute("INSERT INTO events (id, captured, has_text, contents) VALUES (1, ?1, 1, ?2)", params![ev["ts"].as_f64().unwrap(), enc]).unwrap();
        }
        let log = ActivityLog::new(50, true).with_archive(Box::new(ActivityStore::open_with_boot(path.clone(), true, Some("boot-a".into()))));
        assert_eq!(log.len(), 1);
        assert_eq!(log.get_text(1).as_deref(), Some("migrated v1 text"));
        let ret = log.retention();
        assert_eq!(ret["policy"]["days"], 23);
        assert_eq!(ret["policy"]["storage_mb"], 1500);
        assert!(ret["policy"].get("until_restart").is_none());
        assert!(ret["policy"].get("save_images").is_none());
        drop(log);
        let db = Connection::open(&path).unwrap();
        let version: u32 = db.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(version, 2);
    }

    #[test]
    fn newer_database_version_stays_intact_and_refuses_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch("CREATE TABLE future_data (note TEXT); INSERT INTO future_data VALUES ('keep me'); PRAGMA user_version = 3;").unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        let log = ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path.clone(), true, Some("boot-a".into()))));
        assert_eq!(log.retention()["problem"], UNAVAILABLE);
        assert!(log.configure_retention(Some(RetentionPolicy::RECOMMENDED)).is_err());
        assert!(log.clear().is_err());
        assert!(log.set_previews(false).is_err());
        drop(log);
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn more_than_500_entries_support_paging_search_and_measure_latency() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        let log = ActivityLog::new(500, true).with_archive(Box::new(ActivityStore::open_with_boot(path.clone(), true, Some("boot-a".into()))));
        log.configure_retention(Some(RetentionPolicy::RECOMMENDED)).unwrap();
        for i in 1..=620u32 {
            let marker = if i == 5 { "OLD_NEEDLE_FIVE" } else { "common clip payload" };
            log.record(RecordArgs { kind: "text", origin: "phone", text: Some(format!("{marker} #{i}")), ..Default::default() });
        }
        assert_eq!(log.len(), 620);

        let mut seen = Vec::new();
        let mut before = None;
        loop {
            let page = log.list_before(100, 0, before, None, None, None, None);
            if page.is_empty() {
                break;
            }
            for row in &page {
                seen.push(row["id"].as_u64().unwrap());
            }
            before = page.last().and_then(|r| r["id"].as_u64());
        }
        assert_eq!(seen.len(), 620);
        for pair in seen.windows(2) {
            assert!(pair[0] > pair[1]);
        }

        let t0 = Instant::now();
        let hits = log.list_before(20, 0, None, None, None, Some("old_needle_five"), None);
        let search_ms = t0.elapsed().as_secs_f64() * 1000.0;
        eprintln!("search_620_rows_ms={search_ms:.2}");
        assert_eq!(hits.len(), 1);
        assert!(hits[0]["preview"].as_str().unwrap().contains("OLD_NEEDLE_FIVE #5"));
    }

    #[test]
    fn encrypted_image_bytes_count_toward_budget_and_tie_break_oldest_first() {
        let mut db = open_db(Path::new(":memory:")).unwrap();
        let tx = db.transaction().unwrap();
        for (id, ts, ev_len, img_len) in [(1, 100.0, 4, 20), (2, 100.0, 4, 20), (3, 101.0, 4, 20)] {
            tx.execute("INSERT INTO events (id, captured, has_text, contents) VALUES (?1, ?2, 0, zeroblob(?3))", params![id, ts, ev_len]).unwrap();
            tx.execute("INSERT INTO images (id, contents) VALUES (?1, zeroblob(?2))", params![id, img_len]).unwrap();
        }
        tx.commit().unwrap();
        assert_eq!(usage(&db).unwrap(), 72);
        trim_to_budget(&db, 48).unwrap();
        assert_eq!(usage(&db).unwrap(), 48);
        let remaining_events: Vec<u64> =
            db.prepare("SELECT id FROM events ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        let remaining_images: Vec<u64> =
            db.prepare("SELECT id FROM images ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        assert_eq!(remaining_events, vec![2, 3]);
        assert_eq!(remaining_images, vec![2, 3]);
    }

    #[test]
    fn oversized_and_missing_image_copies_preserve_event_details_and_measure_max_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        let log = ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path.clone(), true, Some("boot-a".into()))));
        log.configure_retention(Some(RetentionPolicy { save_images: true, ..RetentionPolicy::RECOMMENDED })).unwrap();

        let oversized = vec![7u8; MAX_IMAGE_BYTES + 1];
        let over_id = log.record(RecordArgs {
            kind: "image",
            size: oversized.len() as u64,
            origin: "phone",
            image: Some(("image/png", &oversized)),
            ..Default::default()
        });
        assert!(log.saved_image(over_id).is_none());
        let over_row = log.list(10, 0, Some("image"), None, None, None).into_iter().find(|r| r["id"] == over_id).unwrap();
        assert_eq!(over_row["has_image"], false);
        assert_eq!(over_row["size"], oversized.len() as u64);

        let max_valid = vec![5u8; MAX_IMAGE_BYTES];
        let t0 = Instant::now();
        let ok_id = log.record(RecordArgs {
            kind: "image",
            size: max_valid.len() as u64,
            origin: "phone",
            image: Some(("image/png", &max_valid)),
            ..Default::default()
        });
        let write_ms = t0.elapsed().as_secs_f64() * 1000.0;
        eprintln!("write_16mb_encrypted_image_ms={write_ms:.2}");
        assert_eq!(log.saved_image(ok_id).as_ref().map(|(b, _)| b.len()), Some(MAX_IMAGE_BYTES));
        drop(log);

        // Simulate missing image copy in child table while keeping parent event row.
        let db = Connection::open(&path).unwrap();
        db.execute("DELETE FROM images WHERE id = ?1", [ok_id]).unwrap();
        drop(db);

        let reopened = ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path, true, Some("boot-a".into()))));
        assert!(reopened.saved_image(ok_id).is_none());
        let row = reopened.list(10, 0, Some("image"), None, None, None).into_iter().find(|r| r["id"] == ok_id).unwrap();
        assert_eq!(row["has_image"], false);
        assert_eq!(row["origin"], "phone");
    }

    #[test]
    fn late_update_after_clear_does_not_recreate_entry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        let store = ActivityStore::open_with_boot(path, true, Some("boot-a".into()));
        store.configure(Some(RetentionPolicy::RECOMMENDED)).unwrap();
        let ev: ActivityEvent = serde_json::from_value(json!({
            "id": 42,
            "ts": now(),
            "kind": "image",
            "size": 100,
            "origin": "phone",
            "status": "delivered",
            "targets": [],
            "reason": "",
            "latency_ms": null,
            "fingerprint": "f",
            "sensitive": false,
            "preview": null,
            "text": null,
        }))
        .unwrap();
        assert!(store.record(&ev, None));
        assert_eq!(store.len(), 1);
        store.clear().unwrap();
        assert_eq!(store.len(), 0);
        let mut late = ev.clone();
        late.reason = "late note".into();
        store.update(&late);
        assert_eq!(store.len(), 0);
        assert!(store.find(42).is_none());
    }

    #[test]
    fn reducing_both_limits_and_widening_later_never_resurrects_expired_rows() {
        let db = open_db(Path::new(":memory:")).unwrap();
        let t_now = 10.0 * 86_400.0;
        for (id, age_days) in [(1, 8.0), (2, 4.0), (3, 0.5)] {
            let ts = t_now - age_days * 86_400.0;
            db.execute("INSERT INTO events (id, captured, has_text, contents) VALUES (?1, ?2, 0, zeroblob(10))", params![id, ts]).unwrap();
        }
        // No time limit still respects storage cap.
        prune(&db, RetentionPolicy { days: 0, storage_mb: 64, until_restart: false, save_images: false }, t_now).unwrap();
        assert_eq!(usage(&db).unwrap(), 30);
        // Reduce age to 5 days and storage to 10 bytes together.
        prune(&db, RetentionPolicy { days: 5, storage_mb: 64, until_restart: false, save_images: false }, t_now).unwrap();
        trim_to_budget(&db, 10).unwrap();
        assert_eq!(usage(&db).unwrap(), 10);
        // Widening back does not bring deleted rows back.
        prune(&db, RetentionPolicy { days: 365, storage_mb: 10_000, until_restart: false, save_images: false }, t_now).unwrap();
        let ids: Vec<u64> =
            db.prepare("SELECT id FROM events ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        assert_eq!(ids, vec![3]);
    }

    #[test]
    fn locked_storage_keeps_session_history_and_does_not_claim_success() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        let log = ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path.clone(), true, Some("boot-a".into()))));
        log.configure_retention(Some(RetentionPolicy::RECOMMENDED)).unwrap();
        let saved_id = log.record(RecordArgs { kind: "text", text: Some("before lock".into()), ..Default::default() });

        let locker = Connection::open(&path).unwrap();
        locker.execute_batch("BEGIN EXCLUSIVE;").unwrap();

        let live_id = log.record(RecordArgs { kind: "text", text: Some("during lock".into()), ..Default::default() });
        assert_eq!(log.get_text(live_id).as_deref(), Some("during lock"));
        assert_eq!(log.retention()["problem"], WRITE_FAILED);
        assert!(log.configure_retention(Some(RetentionPolicy { days: 3, ..RetentionPolicy::RECOMMENDED })).is_err());
        assert!(log.clear().is_err());
        assert_eq!(log.get_text(live_id).as_deref(), Some("during lock"));
        assert!(log.get_text(saved_id).is_none());

        locker.execute_batch("ROLLBACK;").unwrap();
        drop(locker);

        assert_eq!(log.get_text(saved_id).as_deref(), Some("before lock"));
        log.clear().unwrap();
        assert_eq!(log.len(), 0);
        assert!(log.retention()["problem"].is_null());
    }

    #[test]
    fn unwritable_storage_path_reports_unavailable_and_keeps_session_working() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        // Place a directory at the database path so SQLite cannot open or replace it.
        std::fs::create_dir_all(&path).unwrap();
        let log = ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path, true, Some("boot-a".into()))));
        assert_eq!(log.retention()["problem"], UNAVAILABLE);
        assert!(log.configure_retention(Some(RetentionPolicy::RECOMMENDED)).is_err());
        let id = log.record(RecordArgs { kind: "text", text: Some("session only".into()), ..Default::default() });
        assert_eq!(log.get_text(id).as_deref(), Some("session only"));
        assert!(log.clear().is_err());
        assert_eq!(log.get_text(id).as_deref(), Some("session only"));
    }

    #[test]
    fn history_folder_and_files_are_limited_to_the_user_and_system() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("activity");
        let path = folder.join("history.sqlite3");
        // A database written by an earlier version still carries the parent's entries.
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&path, b"").unwrap();
        // Some machines, GitHub's runners among them, carry broad entries that are not flagged as inherited.
        for (target, rights) in [(&folder, "(OI)(CI)(F)"), (&path, "(F)")] {
            for sid in ["*S-1-5-32-544", "*S-1-5-32-545"] {
                assert!(std::process::Command::new("icacls").arg(target).arg("/grant").arg(format!("{sid}:{rights}")).output().unwrap().status.success());
            }
        }
        drop(open_db(&path).unwrap());
        // A journal SQLite creates later gets its access from the folder alone.
        let journal = folder.join("history.sqlite3-journal");
        std::fs::write(&journal, b"").unwrap();
        for target in [&folder, &path, &journal] {
            let acl = String::from_utf8_lossy(&std::process::Command::new("icacls").arg(target).output().unwrap().stdout).into_owned();
            assert!(acl.contains("SYSTEM"), "{acl}");
            for broad in [r"BUILTIN\Administrators", r"BUILTIN\Users", "Everyone"] {
                assert!(!acl.contains(broad), "{broad} still in {acl}");
            }
        }
    }

    #[test]
    fn interrupted_cleanup_reopens_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        let log = ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path.clone(), true, Some("boot-a".into()))));
        log.configure_retention(Some(RetentionPolicy::RECOMMENDED)).unwrap();
        let keep = log.record(RecordArgs { kind: "text", text: Some("keep row".into()), ..Default::default() });
        let remove = log.record(RecordArgs { kind: "text", text: Some("x".repeat(4000)), ..Default::default() });
        drop(log);

        // Simulate crash after deleting a row before incremental vacuum ran.
        let db = Connection::open(&path).unwrap();
        db.execute("DELETE FROM events WHERE id = ?1", [remove]).unwrap();
        let freelist_before: u32 = db.pragma_query_value(None, "freelist_count", |r| r.get(0)).unwrap();
        assert!(freelist_before > 0);
        drop(db);

        let reopened = ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path, true, Some("boot-a".into()))));
        assert_eq!(reopened.len(), 1);
        assert_eq!(reopened.get_text(keep).as_deref(), Some("keep row"));
        assert!(reopened.get_text(remove).is_none());
    }

    #[test]
    fn pointer_only_mode_persists_encrypted_file_path_without_exposing_it_or_deleting_originals() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        let screenshot = dir.path().join("Temporary_Screenshot_Unique_Marker.png");
        let bytes = b"pointer-only png bytes";
        std::fs::write(&screenshot, bytes).unwrap();
        let open = || ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path.clone(), true, Some("boot-a".into()))));

        let log = open();
        log.configure_retention(Some(RetentionPolicy::RECOMMENDED)).unwrap();
        let id = log.record(RecordArgs { kind: "image", size: bytes.len() as u64, origin: "phone", image: Some(("image/png", bytes)), ..Default::default() });
        log.set_file(id, screenshot.clone());
        assert!(log.saved_image(id).is_none());
        drop(log);

        // Raw SQLite file must not contain plaintext path marker.
        let raw = std::fs::read(&path).unwrap();
        assert!(!raw.windows(20).any(|w| w == b"Temporary_Screenshot"));

        // After reopen, pointer still resolves and API JSON never leaks local path.
        let reopened = open();
        assert_eq!(reopened.get_file(id), Some(screenshot.clone()));
        let row = reopened.list(10, 0, Some("image"), None, None, None).into_iter().find(|r| r["id"] == id).unwrap();
        assert_eq!(row["has_image"], true);
        assert_eq!(row["image_state"], "available");
        assert!(!row.to_string().contains("Temporary_Screenshot"));

        // Disabling text previews keeps image file pointer intact.
        reopened.set_previews(false).unwrap();
        assert_eq!(reopened.get_file(id), Some(screenshot.clone()));

        // Clearing Activity removes the row/pointer but never deletes the original file.
        reopened.clear().unwrap();
        assert!(reopened.get_file(id).is_none());
        assert_eq!(std::fs::read(&screenshot).unwrap(), bytes);
    }

    #[test]
    fn deleted_original_marks_pointer_missing_unless_backup_copy_exists() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        let ptr_only_file = dir.path().join("shot_ptr.png");
        let backed_up_file = dir.path().join("shot_bak.png");
        let bytes = b"sample image payload";
        std::fs::write(&ptr_only_file, bytes).unwrap();
        std::fs::write(&backed_up_file, bytes).unwrap();
        let open = || ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path.clone(), true, Some("boot-a".into()))));

        let log = open();
        log.configure_retention(Some(RetentionPolicy::RECOMMENDED)).unwrap();
        let ptr_id = log.record(RecordArgs { kind: "image", origin: "phone", image: Some(("image/png", bytes)), ..Default::default() });
        log.set_file(ptr_id, ptr_only_file.clone());

        log.configure_retention(Some(RetentionPolicy { save_images: true, ..RetentionPolicy::RECOMMENDED })).unwrap();
        let bak_id = log.record(RecordArgs { kind: "image", origin: "phone", image: Some(("image/png", bytes)), ..Default::default() });
        log.set_file(bak_id, backed_up_file.clone());
        drop(log);

        std::fs::remove_file(&ptr_only_file).unwrap();
        std::fs::remove_file(&backed_up_file).unwrap();

        let reopened = open();
        let rows = reopened.list(10, 0, Some("image"), None, None, None);
        let ptr_row = rows.iter().find(|r| r["id"] == ptr_id).unwrap();
        let bak_row = rows.iter().find(|r| r["id"] == bak_id).unwrap();
        assert_eq!(ptr_row["has_image"], false);
        assert_eq!(ptr_row["image_state"], "missing");
        assert_eq!(bak_row["has_image"], true);
        assert_eq!(bak_row["image_state"], "available");
        assert_eq!(reopened.saved_image(bak_id), Some((bytes.to_vec(), "image/png")));
    }

    #[test]
    fn camera_pointer_persists_without_duplicating_bytes_into_images_table() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        let photo = dir.path().join("Photo_2026.jpg");
        let heic = dir.path().join("Photo_2026.heic");
        std::fs::write(&photo, b"jpeg bytes").unwrap();
        std::fs::write(&heic, b"heic bytes").unwrap();
        let open = || ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path.clone(), true, Some("boot-a".into()))));

        let log = open();
        log.configure_retention(Some(RetentionPolicy { save_images: true, ..RetentionPolicy::RECOMMENDED })).unwrap();
        let jpg_id = log.record(RecordArgs { kind: "camera", origin: "phone", image: Some(("image/jpeg", b"jpeg bytes")), ..Default::default() });
        log.set_file(jpg_id, photo.clone());
        let heic_id = log.record(RecordArgs { kind: "camera", origin: "phone", image: Some(("image/heic", b"heic bytes")), ..Default::default() });
        log.set_file(heic_id, heic.clone());
        drop(log);

        let reopened = open();
        assert!(reopened.saved_image(jpg_id).is_none());
        assert_eq!(reopened.get_file(jpg_id), Some(photo));
        let rows = reopened.list(10, 0, Some("camera"), None, None, None);
        let jpg_row = rows.iter().find(|r| r["id"] == jpg_id).unwrap();
        let heic_row = rows.iter().find(|r| r["id"] == heic_id).unwrap();
        assert_eq!(jpg_row["has_image"], true);
        assert_eq!(jpg_row["image_state"], "available");
        assert_eq!(heic_row["has_image"], false);
        assert_eq!(heic_row["image_state"], "unsupported");
    }

    #[test]
    fn late_set_file_after_clear_does_not_recreate_entry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.sqlite3");
        let screenshot = dir.path().join("late.png");
        std::fs::write(&screenshot, b"png").unwrap();
        let log = ActivityLog::new(10, true).with_archive(Box::new(ActivityStore::open_with_boot(path, true, Some("boot-a".into()))));
        log.configure_retention(Some(RetentionPolicy::RECOMMENDED)).unwrap();
        let id = log.record(RecordArgs { kind: "image", origin: "phone", ..Default::default() });
        log.clear().unwrap();
        log.set_file(id, screenshot);
        assert_eq!(log.len(), 0);
        assert!(log.get_file(id).is_none());
    }
}
