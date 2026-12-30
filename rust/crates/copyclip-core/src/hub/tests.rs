//! Hub routing rules.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::activity::ActivityLog;

struct FakeNode {
    name: String,
    available: AtomicBool,
    result: Mutex<WriteResult>,
    writes: Mutex<Vec<ClipPayload>>,
    refreshes: AtomicUsize,
    ready: AtomicBool,
}

impl FakeNode {
    fn new(name: &str) -> Arc<FakeNode> {
        Arc::new(FakeNode {
            name: name.into(),
            available: AtomicBool::new(true),
            result: Mutex::new(WriteResult::Ok),
            writes: Mutex::new(Vec::new()),
            refreshes: AtomicUsize::new(0),
            ready: AtomicBool::new(true),
        })
    }
    fn texts(&self) -> Vec<String> {
        self.writes.lock().unwrap().iter().filter_map(|p| p.text()).collect()
    }
    fn sizes(&self) -> Vec<usize> {
        self.writes.lock().unwrap().iter().map(|p| p.size()).collect()
    }
}

impl ClipboardNode for FakeNode {
    fn name(&self) -> &str {
        &self.name
    }
    fn subscribe(&self, _sink: Arc<dyn NodeSink>) {}
    fn start(&self) {}
    fn stop(&self) {}
    fn available(&self) -> bool {
        self.available.load(Ordering::Relaxed)
    }
    fn write(&self, p: &ClipPayload) -> WriteResult {
        self.writes.lock().unwrap().push(p.clone());
        *self.result.lock().unwrap()
    }
    fn request_refresh(&self) {
        self.refreshes.fetch_add(1, Ordering::Relaxed);
    }
    fn ready_to_retry(&self) -> bool {
        self.ready.load(Ordering::Relaxed)
    }
}

struct Setup {
    hub: Arc<Hub>,
    laptop: Arc<FakeNode>,
    phone: Arc<FakeNode>,
    tab: Arc<FakeNode>,
    pixel: Arc<FakeNode>,
    _dir: tempfile::TempDir,
}

fn policy(allow_images: bool, allow_sensitive: bool) -> Policy {
    let mut p = Policy::default();
    p.allow_images = allow_images;
    p.allow_sensitive = allow_sensitive;
    p
}

fn setup(domain_grace_s: Option<f64>, policy: Policy) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let (laptop, phone, tab, pixel) = (FakeNode::new("laptop"), FakeNode::new("phone"), FakeNode::new("tab"), FakeNode::new("pixel"));
    let nodes: Vec<Arc<dyn ClipboardNode>> = vec![laptop.clone(), phone.clone(), tab.clone(), pixel.clone()];
    let domains = match domain_grace_s {
        Some(grace) => vec![Arc::new(SyncDomain::new("samsung", vec![phone.clone() as Arc<dyn ClipboardNode>, tab.clone()], grace, 3))],
        None => Vec::new(),
    };
    let hub = Hub::new(HubParts {
        nodes,
        domains,
        policy,
        outbox: Outbox::open(dir.path().join("outbox.json")),
        dedup: RecentClips::new(90.0),
        baseline: Some(BaselineStore::open(dir.path().join("baseline.json"))),
        activity: ActivityLog::new(500, true),
        options: HubOptions { preview_hold_s: 0.2, ..Default::default() },
    });
    Setup { hub, laptop, phone, tab, pixel, _dir: dir }
}

fn text(t: &str, origin: &str) -> ClipPayload {
    ClipPayload::from_text(t, origin)
}

fn png(w: u32, h: u32, size: usize, origin: &str) -> ClipPayload {
    let mut data = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    data.extend_from_slice(&w.to_be_bytes());
    data.extend_from_slice(&h.to_be_bytes());
    let seed = (w.wrapping_mul(31) ^ h.wrapping_mul(7) ^ size as u32) as u8;
    data.resize(size, 0);
    for (i, b) in data.iter_mut().enumerate().skip(24) {
        *b = (i as u8).wrapping_mul(13).wrapping_add(seed);
    }
    ClipPayload::new("image/png", data, origin)
}

fn last_event(hub: &Hub) -> Value {
    hub.activity.list(1, 0, None, None, None, None).remove(0)
}

#[test]
fn laptop_clip_goes_to_one_domain_member_and_every_standalone_node() {
    let s = setup(Some(8.0), Policy::default());
    s.hub.on_clip(text("hello", "laptop"), false);
    assert_eq!(s.phone.texts(), vec!["hello"]);
    assert!(s.tab.texts().is_empty(), "the domain gets one write");
    assert_eq!(s.pixel.texts(), vec!["hello"]);
    assert!(s.laptop.texts().is_empty(), "never back to the source");
    let ev = last_event(&s.hub);
    let targets: Vec<(String, String)> =
        ev["targets"].as_array().unwrap().iter().map(|t| (t["node"].as_str().unwrap().into(), t["status"].as_str().unwrap().into())).collect();
    assert_eq!(targets, vec![("pixel".into(), "delivered".into()), ("phone".into(), "delivered".into()), ("tab".into(), "mirrored".into())]);
    assert_eq!(ev["status"], "delivered");
}

#[test]
fn clip_from_inside_a_domain_skips_that_domain() {
    let s = setup(Some(8.0), Policy::default());
    s.hub.on_clip(text("from phone", "phone"), false);
    assert_eq!(s.laptop.texts(), vec!["from phone"]);
    assert_eq!(s.pixel.texts(), vec!["from phone"]);
    assert!(s.tab.texts().is_empty());
}

#[test]
fn echo_of_a_delivered_clip_is_not_resent() {
    let s = setup(None, Policy::default());
    s.hub.on_clip(text("x", "laptop"), false);
    s.hub.on_clip(text("x", "phone"), false);
    assert!(s.laptop.texts().is_empty());
    assert_eq!(s.tab.texts(), vec!["x"]);
    assert_eq!(last_event(&s.hub)["status"], "insync");
}

#[test]
fn unavailable_target_queues_and_drains_on_reconnect() {
    let s = setup(None, Policy::default());
    s.pixel.available.store(false, Ordering::Relaxed);
    *s.pixel.result.lock().unwrap() = WriteResult::Unavailable;
    s.hub.on_clip(text("later", "laptop"), false);
    assert_eq!(s.hub.outbox.keys(), vec!["node:pixel"]);
    assert_eq!(last_event(&s.hub)["status"], "delivered");
    s.pixel.available.store(true, Ordering::Relaxed);
    *s.pixel.result.lock().unwrap() = WriteResult::Ok;
    s.hub.on_node_connected("pixel");
    assert!(s.hub.outbox.is_empty());
    assert_eq!(s.pixel.texts().last().unwrap(), "later");
}

#[test]
fn first_clip_after_connect_is_a_baseline_unless_it_changed() {
    let s = setup(None, Policy::default());
    s.hub.on_node_connected("phone");
    s.hub.on_clip(text("old", "phone"), false);
    assert!(s.laptop.texts().is_empty(), "baseline is not applied");
    s.hub.on_clip(text("new", "phone"), false);
    assert_eq!(s.laptop.texts(), vec!["new"]);
}

/// F-1 setup: phone baselined, the laptop's "older text" delivered to the phone, then a pause past the 0.3 s re-copy guard.
fn reconnect_setup() -> Setup {
    let s = setup(None, Policy::default());
    s.hub.on_node_connected("phone");
    s.hub.on_clip(text("baseline", "phone"), false);
    s.hub.on_clip(text("older text", "laptop"), false);
    std::thread::sleep(Duration::from_millis(350));
    s.laptop.writes.lock().unwrap().clear();
    s
}

#[test]
fn reconnect_report_of_a_held_clip_is_not_pushed_back() {
    let s = reconnect_setup();
    s.hub.on_node_connected("phone");
    s.hub.on_clip(text("older text", "phone"), false);
    assert!(s.laptop.texts().is_empty(), "the catch-up read must not overwrite the laptop");
}

#[test]
fn reconnect_announcement_of_a_held_clip_fetches_nothing() {
    let s = reconnect_setup();
    s.hub.on_node_connected("phone");
    let before = s.phone.refreshes.load(Ordering::Relaxed);
    let held = text("older text", "phone");
    let desc = ClipDescriptor { node: "phone".into(), mime: "text/plain".into(), sha256: held.sha256().to_string(), ts: 0, sensitive: false, char_len: 10 };
    s.hub.on_descriptor(&desc);
    assert_eq!(s.phone.refreshes.load(Ordering::Relaxed), before);
    assert!(s.laptop.texts().is_empty());
}

#[test]
fn new_clip_copied_while_away_still_applies() {
    let s = reconnect_setup();
    s.hub.on_node_connected("phone");
    s.hub.on_clip(text("copied while away", "phone"), false);
    assert_eq!(s.laptop.texts(), vec!["copied while away"]);
}

/// End the catch-up window now instead of sleeping through RECONNECT_CATCHUP_S.
fn end_catchup(s: &Setup, name: &str) {
    s.hub.route.lock().unwrap().catchup_until.insert(name.to_string(), 0.0);
}

#[test]
fn real_recopy_after_the_catch_up_window_still_refreshes() {
    let s = reconnect_setup();
    s.hub.on_node_connected("phone");
    s.hub.on_clip(text("older text", "phone"), false);
    std::thread::sleep(Duration::from_millis(350));
    end_catchup(&s, "phone");
    s.hub.on_clip(text("older text", "phone"), false);
    assert_eq!(s.laptop.texts(), vec!["older text"]);
}

#[test]
fn a_second_report_inside_the_window_is_not_pushed_back() {
    // Live 2026-11-29 16:00: the catch-up read arrived twice, 3 s apart.
    let s = reconnect_setup();
    s.hub.on_node_connected("phone");
    s.hub.on_clip(text("older text", "phone"), false);
    std::thread::sleep(Duration::from_millis(350));
    s.hub.on_clip(text("older text", "phone"), false);
    assert!(s.laptop.texts().is_empty());
}

#[test]
fn a_new_clip_then_its_duplicate_report_syncs_once() {
    // Live 2026-11-29 13:12: a clip copied while away, reported twice within a second.
    let s = reconnect_setup();
    s.hub.on_node_connected("phone");
    s.hub.on_clip(text("copied while away", "phone"), false);
    std::thread::sleep(Duration::from_millis(350));
    s.hub.on_clip(text("copied while away", "phone"), false);
    assert_eq!(s.laptop.texts(), vec!["copied while away"]);
}

#[test]
fn report_after_unlock_of_a_held_clip_is_not_pushed_back() {
    // Live 2026-11-28 11:38: the phone reconnected locked and re-reported its clip 4 s after unlock, 26 s after the reconnect.
    let s = reconnect_setup();
    s.hub.on_node_connected("phone");
    end_catchup(&s, "phone");
    s.hub.on_node_unlocked("phone", false);
    s.hub.on_clip(text("older text", "phone"), false);
    assert!(s.laptop.texts().is_empty());
}

#[test]
fn changed_while_away_is_synced_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    BaselineStore::open(dir.path().join("baseline.json")).set("phone", &crate::model::sha256_hex(b"before"));
    let (laptop, phone) = (FakeNode::new("laptop"), FakeNode::new("phone"));
    let hub = Hub::new(HubParts {
        nodes: vec![laptop.clone(), phone.clone()],
        domains: vec![],
        policy: Policy::default(),
        outbox: Outbox::open(dir.path().join("outbox.json")),
        dedup: RecentClips::new(90.0),
        baseline: Some(BaselineStore::open(dir.path().join("baseline.json"))),
        activity: ActivityLog::new(10, true),
        options: HubOptions::default(),
    });
    hub.on_node_connected("phone");
    hub.on_clip(text("after", "phone"), false);
    assert_eq!(laptop.texts(), vec!["after"]);
}

#[test]
fn sensitive_is_skipped_unless_allowed() {
    let s = setup(None, Policy::default());
    s.hub.on_clip(text("123456", "phone").with_sensitive(true), false);
    assert!(s.laptop.texts().is_empty());
    let ev = last_event(&s.hub);
    assert_eq!(ev["status"], "skipped");
    assert_eq!(ev["fingerprint"], "");
    let s = setup(None, policy(false, true));
    s.hub.on_clip(text("123456", "phone").with_sensitive(true), false);
    assert_eq!(s.laptop.texts(), vec!["123456"]);
}

#[test]
fn paused_device_and_global_pause() {
    let s = setup(None, Policy::default());
    s.hub.pause_device("pixel");
    s.hub.on_clip(text("p", "laptop"), false);
    assert!(s.pixel.texts().is_empty());
    s.hub.set_paused(true);
    s.hub.on_clip(text("q", "laptop"), false);
    assert_eq!(s.phone.texts(), vec!["p"]);
}

#[test]
fn queued_write_waits_while_the_clipboard_cannot_be_opened() {
    let s = setup(None, Policy::default());
    *s.laptop.result.lock().unwrap() = WriteResult::Failed;
    s.laptop.ready.store(false, Ordering::Relaxed);
    s.hub.on_clip(text("while locked", "phone"), false);
    for _ in 0..3 {
        s.hub.tick();
    }
    assert_eq!(s.laptop.texts().len(), 1, "one try on arrival and none while it cannot be opened");
    *s.laptop.result.lock().unwrap() = WriteResult::Ok;
    s.laptop.ready.store(true, Ordering::Relaxed);
    s.hub.tick();
    s.hub.tick();
    assert_eq!(s.laptop.texts(), vec!["while locked", "while locked"], "delivered once after that, then gone from the queue");
}

#[test]
fn a_newer_delivery_drops_the_older_clip_still_queued() {
    let s = setup(None, Policy::default());
    *s.laptop.result.lock().unwrap() = WriteResult::Failed;
    s.hub.on_clip(text("older", "phone"), false);
    *s.laptop.result.lock().unwrap() = WriteResult::Ok;
    s.hub.on_clip(text("newer", "phone"), false);
    s.hub.tick();
    assert_eq!(s.laptop.texts(), vec!["older", "newer"], "the queued older clip must not land on top of the newer one");
}

#[test]
fn a_newer_delivery_to_a_domain_drops_the_older_clip_still_queued() {
    let s = setup(Some(8.0), Policy::default());
    for node in [&s.phone, &s.tab] {
        *node.result.lock().unwrap() = WriteResult::Failed;
    }
    s.hub.on_clip(text("older", "laptop"), false);
    for node in [&s.phone, &s.tab] {
        *node.result.lock().unwrap() = WriteResult::Ok;
    }
    s.hub.on_clip(text("newer", "laptop"), false);
    s.hub.tick();
    assert_eq!(s.phone.texts(), vec!["older", "newer"], "the queued older clip must not land on top of the newer one");
}

#[test]
fn a_copy_made_on_a_device_drops_the_clip_still_waiting_for_it() {
    let s = setup(None, Policy::default());
    *s.laptop.result.lock().unwrap() = WriteResult::Failed;
    s.hub.on_clip(text("older", "phone"), false);
    *s.laptop.result.lock().unwrap() = WriteResult::Ok;
    s.hub.on_clip(text("copied here", "laptop"), false);
    s.hub.tick();
    assert_eq!(s.laptop.texts(), vec!["older"], "the waiting clip must not land on top of the copy made here");
}

#[test]
fn a_late_report_of_an_old_clip_keeps_the_newer_one_waiting() {
    let s = setup(None, Policy::default());
    s.hub.on_clip(text("first", "phone"), false);
    *s.laptop.result.lock().unwrap() = WriteResult::Failed;
    s.hub.on_clip(text("second", "phone"), false);
    s.hub.on_clip(text("first", "tab"), false);
    *s.laptop.result.lock().unwrap() = WriteResult::Ok;
    s.hub.tick();
    assert_eq!(s.laptop.texts(), vec!["first", "second", "second"], "a late report of an old clip must not discard the newer one");
}

#[test]
fn domain_falls_back_to_every_member_after_three_misses() {
    let s = setup(Some(0.0), Policy::default());
    for i in 0..3 {
        s.hub.on_clip(text(&format!("probe{i}"), "laptop"), false);
        std::thread::sleep(Duration::from_millis(3));
        s.hub.tick();
    }
    assert!(!s.hub.domains[0].healthy());
    s.hub.on_clip(text("both", "laptop"), false);
    assert_eq!(s.tab.texts().last().unwrap(), "both");
    assert_eq!(s.phone.texts().last().unwrap(), "both");
}

#[test]
fn small_preview_then_full_screenshot_keeps_only_the_full_one() {
    let s = setup(None, policy(true, false));
    s.hub.on_clip(png(270, 585, 2000, "phone"), false);
    s.hub.on_clip(png(1080, 2340, 300_000, "phone"), false);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(s.laptop.sizes(), vec![300_000]);
    assert!(last_event(&s.hub)["reason"].as_str().unwrap().contains("preview"));
}

#[test]
fn lone_small_image_is_released_after_the_hold() {
    let s = setup(None, policy(true, false));
    s.hub.on_clip(png(100, 100, 5000, "phone"), false);
    assert!(s.laptop.sizes().is_empty());
    // NOTE: Wait for the release instead of a fixed pause, so a busy PC cannot fail the test.
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while s.laptop.sizes().is_empty() && std::time::Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(s.laptop.sizes(), vec![5000]);
}

#[test]
fn resaved_twin_is_skipped() {
    let s = setup(None, policy(true, false));
    let a = png(1080, 2340, 400_000, "phone");
    let mut twin = a.data.to_vec();
    twin[500] ^= 1;
    s.hub.on_clip(a, false);
    s.hub.on_clip(ClipPayload::new("image/png", twin, "phone"), false);
    assert_eq!(s.laptop.sizes(), vec![400_000]);
    assert_eq!(last_event(&s.hub)["status"], "skipped");
}

#[test]
fn router_thread_processes_events_in_order() {
    let s = setup(None, Policy::default());
    s.hub.start();
    for i in 0..20 {
        s.hub.submit_clip(text(&format!("n{i}"), "phone"));
    }
    assert!(s.hub.flush(Duration::from_secs(30)));
    let got = s.laptop.texts();
    assert_eq!(got.len(), 20);
    assert_eq!(got.last().unwrap(), "n19");
    s.hub.stop();
}

#[test]
fn reload_applies_live_keys() {
    let s = setup(None, Policy::default());
    let mut cfg = crate::config::default_config();
    cfg.insert("allow_images".into(), json!(true));
    cfg.insert("max_chars".into(), json!(3));
    let applied = s.hub.reload_config(&cfg, &["allow_images".into(), "max_chars".into()]);
    assert_eq!(applied, vec!["allow_images", "max_chars"]);
    s.hub.on_clip(text("toolong", "phone"), false);
    assert!(s.laptop.texts().is_empty());
}
