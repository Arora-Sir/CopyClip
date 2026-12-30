//! Routing: the only place that decides where a clip goes.
//!
//! NOTE: Rules: never send a clip back to where it came from, leave the source's own domain alone, give every standalone node one copy, give each domain one write to its representative, and queue whatever cannot be delivered.
//! NOTE: Nodes never call routing code directly. Their events go to one router thread, which also runs the tick, so a device pump thread can never block on the route lock.
//! NOTE: That removes a stall the Python design has, where a pump thread waits for the route lock while the lock holder waits for an ACK only that pump thread can deliver.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::activity::{ActivityLog, RecordArgs, Target};
use crate::baseline::BaselineStore;
use crate::dedup::RecentClips;
use crate::domain::SyncDomain;
use crate::imagemeta;
use crate::model::{now, ClipDescriptor, ClipPayload, WriteResult};
use crate::node::{ClipboardNode, LaptopStorage, NodeSink};
use crate::outbox::Outbox;
use crate::policy::Policy;
use crate::pyfmt;

const LOG: &str = "copyclip.hub";

/// Seconds an image must stay unchanged before announcing it again counts as a re-copy.
pub const IMAGE_RECOPY_GUARD_S: f64 = 15.0;
pub const TEXT_RECOPY_GUARD_S: f64 = 0.3;
/// For this long after a reconnect or an unlock, no report from that device counts as a re-copy (BUG-027).
/// NOTE: Live logs showed the catch-up read 1 to 3 s after a reconnect, sometimes reported twice, and a locked phone re-reporting its clip about 4 s after unlock.
/// NOTE: A deliberate re-copy inside that window is rare, and missing one only skips a refresh of a clip every node already holds.
pub const RECONNECT_CATCHUP_S: f64 = 10.0;
/// A second image of the same size from the same device within this window, whose size differs by less than the tolerance, is a re-save.
pub const RESAVE_WINDOW_S: f64 = 4.0;
pub const RESAVE_SIZE_TOLERANCE: f64 = 0.02;
/// Samsung puts a small preview of a screenshot on the clipboard near the real one.
pub const PREVIEW_MAX_BYTES: usize = 60_000;
pub const PREVIEW_HOLD_S: f64 = 2.5;
pub const PREVIEW_LOOKBACK_S: f64 = 6.0;
const PREVIEW_NOTE: &str = "ignored the small preview Samsung adds";

#[derive(Debug, Clone)]
pub struct HubOptions {
    pub adopt_on_connect: bool,
    pub filter_previews: bool,
    pub direct_password_sync: bool,
    pub allow_recopy: bool,
    pub tick_s: f64,
    pub preview_hold_s: f64,
}

impl Default for HubOptions {
    fn default() -> Self {
        HubOptions {
            adopt_on_connect: false,
            filter_previews: true,
            direct_password_sync: false,
            allow_recopy: true,
            tick_s: 2.0,
            preview_hold_s: PREVIEW_HOLD_S,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub observed: u64,
    pub delivered: u64,
    pub skipped: u64,
    pub queued: u64,
}

impl Stats {
    fn to_json(&self) -> Value {
        json!({"observed": self.observed, "delivered": self.delivered, "skipped": self.skipped, "queued": self.queued})
    }
}

enum Event {
    Clip(ClipPayload, bool),
    Desc(ClipDescriptor),
    Stamp(String, String),
    Connected(String),
    Lock(String, bool),
    Release(String, u64),
    Tick,
    Barrier(Sender<()>),
}

#[derive(Default)]
struct RouteState {
    baseline_pending: HashSet<String>,
    baselined: HashSet<String>,
    catchup_until: HashMap<String, f64>,
    last_stamp_node: Option<String>,
    last_stamp_time: f64,
}

impl RouteState {
    /// True while `name` is inside its catch-up window after a reconnect or an unlock.
    fn in_catchup(&self, name: &str) -> bool {
        self.catchup_until.get(name).is_some_and(|until| *until > now())
    }
}

#[derive(Default)]
struct PreviewState {
    pending: HashMap<String, (ClipPayload, (u32, u32), u64)>,
    notes: HashMap<String, String>,
}

#[derive(Clone)]
struct RecentImage {
    dims: Option<(u32, u32)>,
    size: usize,
    ts: f64,
    sha: String,
    exif: bool,
}

pub struct Hub {
    pub nodes: Vec<Arc<dyn ClipboardNode>>,
    pub domains: Vec<Arc<SyncDomain>>,
    pub policy: RwLock<Policy>,
    pub outbox: Outbox,
    pub dedup: RecentClips,
    pub baseline: Option<BaselineStore>,
    pub activity: ActivityLog,
    opts: Mutex<HubOptions>,
    paused: AtomicBool,
    paused_devices: Mutex<BTreeSet<String>>,
    route: Mutex<RouteState>,
    previews: Mutex<PreviewState>,
    preview_gen: AtomicU64,
    recent_images: Mutex<HashMap<String, RecentImage>>,
    node_last_clip: Mutex<HashMap<String, f64>>,
    stats: Mutex<Stats>,
    started_at: f64,
    tx: Mutex<Option<Sender<Event>>>,
    me: Weak<Hub>,
}

struct HubSink(Weak<Hub>);

impl NodeSink for HubSink {
    fn on_clip(&self, payload: ClipPayload) {
        if let Some(h) = self.0.upgrade() {
            h.post(Event::Clip(payload, false));
        }
    }
    fn on_descriptor(&self, desc: ClipDescriptor) {
        if let Some(h) = self.0.upgrade() {
            h.post(Event::Desc(desc));
        }
    }
    fn on_stamp(&self, node: &str, stamp: &str) {
        if let Some(h) = self.0.upgrade() {
            h.post(Event::Stamp(node.into(), stamp.into()));
        }
    }
    fn on_connected(&self, node: &str) {
        if let Some(h) = self.0.upgrade() {
            h.post(Event::Connected(node.into()));
        }
    }
    fn on_lock_change(&self, node: &str, locked: bool) {
        if let Some(h) = self.0.upgrade() {
            h.post(Event::Lock(node.into(), locked));
        }
    }
}

pub struct HubParts {
    pub nodes: Vec<Arc<dyn ClipboardNode>>,
    pub domains: Vec<Arc<SyncDomain>>,
    pub policy: Policy,
    pub outbox: Outbox,
    pub dedup: RecentClips,
    pub baseline: Option<BaselineStore>,
    pub activity: ActivityLog,
    pub options: HubOptions,
}

impl Hub {
    pub fn new(parts: HubParts) -> Arc<Hub> {
        Arc::new_cyclic(|me| Hub {
            nodes: parts.nodes,
            domains: parts.domains,
            policy: RwLock::new(parts.policy),
            outbox: parts.outbox,
            dedup: parts.dedup,
            baseline: parts.baseline,
            activity: parts.activity,
            opts: Mutex::new(parts.options),
            paused: AtomicBool::new(false),
            paused_devices: Mutex::new(BTreeSet::new()),
            route: Mutex::new(RouteState::default()),
            previews: Mutex::new(PreviewState::default()),
            preview_gen: AtomicU64::new(1),
            recent_images: Mutex::new(HashMap::new()),
            node_last_clip: Mutex::new(HashMap::new()),
            stats: Mutex::new(Stats::default()),
            started_at: now(),
            tx: Mutex::new(None),
            me: me.clone(),
        })
    }

    pub fn node(&self, name: &str) -> Option<Arc<dyn ClipboardNode>> {
        self.nodes.iter().find(|n| n.name() == name).cloned()
    }

    pub fn options(&self) -> HubOptions {
        self.opts.lock().unwrap().clone()
    }

    pub fn stats(&self) -> Stats {
        self.stats.lock().unwrap().clone()
    }

    // ------------------------------------------------------------ pausing

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn paused_devices(&self) -> Vec<String> {
        self.paused_devices.lock().unwrap().iter().cloned().collect()
    }

    pub fn pause_device(&self, name: &str) {
        self.paused_devices.lock().unwrap().insert(name.into());
        log::info!(target: LOG, "sync paused for device: {name}");
    }

    pub fn resume_device(&self, name: &str) {
        self.paused_devices.lock().unwrap().remove(name);
        log::info!(target: LOG, "sync resumed for device: {name}");
    }

    pub fn is_device_paused(&self, name: &str) -> bool {
        self.paused() || self.paused_devices.lock().unwrap().contains(name)
    }

    // ------------------------------------------------------------ lifecycle

    pub fn start(&self) {
        let (tx, rx) = mpsc::channel::<Event>();
        *self.tx.lock().unwrap() = Some(tx);
        let weak = self.me.clone();
        std::thread::Builder::new()
            .name("copyclip-router".into())
            .spawn(move || {
                for ev in rx {
                    let Some(hub) = weak.upgrade() else { break };
                    hub.dispatch(ev);
                }
            })
            .expect("spawn router");
        let sink: Arc<dyn NodeSink> = Arc::new(HubSink(self.me.clone()));
        for node in &self.nodes {
            node.subscribe(sink.clone());
            node.start();
        }
        let weak = self.me.clone();
        let tick = Duration::from_secs_f64(self.options().tick_s.max(0.05));
        std::thread::Builder::new()
            .name("copyclip-tick".into())
            .spawn(move || loop {
                std::thread::sleep(tick);
                let Some(hub) = weak.upgrade() else { break };
                if hub.tx.lock().unwrap().is_none() {
                    break;
                }
                hub.post(Event::Tick);
            })
            .expect("spawn tick");
    }

    pub fn stop(&self) {
        *self.tx.lock().unwrap() = None;
        for node in &self.nodes {
            node.stop();
        }
        let s = self.stats();
        log::info!(target: LOG, "hub stopped. stats={{'observed': {}, 'delivered': {}, 'skipped': {}, 'queued': {}}}", s.observed, s.delivered, s.skipped, s.queued);
    }

    fn post(&self, ev: Event) {
        if let Some(tx) = self.tx.lock().unwrap().as_ref() {
            let _ = tx.send(ev);
        }
    }

    /// Route a clip that did not come through a node, such as a push or Send current clipboard.
    pub fn submit_clip(&self, payload: ClipPayload) {
        if self.tx.lock().unwrap().is_some() {
            self.post(Event::Clip(payload, false));
        } else {
            self.on_clip(payload, false);
        }
    }

    /// Block until every event queued so far has been handled. For tests and orderly shutdown.
    pub fn flush(&self, timeout: Duration) -> bool {
        let (tx, rx) = mpsc::channel();
        self.post(Event::Barrier(tx));
        rx.recv_timeout(timeout).is_ok()
    }

    fn dispatch(&self, ev: Event) {
        match ev {
            Event::Clip(p, released) => self.on_clip(p, released),
            Event::Desc(d) => self.on_descriptor(&d),
            Event::Stamp(node, stamp) => self.on_stamp(&node, &stamp),
            Event::Connected(node) => self.on_node_connected(&node),
            Event::Lock(node, locked) => self.on_node_unlocked(&node, locked),
            Event::Release(origin, generation) => self.release_preview(&origin, generation),
            Event::Tick => self.tick(),
            Event::Barrier(tx) => {
                let _ = tx.send(());
            }
        }
    }

    pub fn tick(&self) {
        self.activity.maintain();
        for d in &self.domains {
            d.tick();
            d.apply_modes();
        }
        self.drain_outbox();
    }

    // ------------------------------------------------------------ topology

    pub fn domain_of(&self, node: &str) -> Option<Arc<SyncDomain>> {
        self.domains.iter().find(|d| d.contains(node)).cloned()
    }

    fn standalone_nodes(&self) -> Vec<Arc<dyn ClipboardNode>> {
        self.nodes.iter().filter(|n| self.domain_of(n.name()).is_none()).cloned().collect()
    }

    // ------------------------------------------------------------ inbound

    pub fn on_stamp(&self, node: &str, stamp: &str) {
        {
            let mut st = self.route.lock().unwrap();
            st.last_stamp_node = Some(node.into());
            st.last_stamp_time = now();
        }
        for d in &self.domains {
            d.note_stamp(node);
        }
        log::debug!(target: LOG, "[{node}] change announced without a content read (stamp {stamp})");
    }

    /// A device announced a change, metadata only. Familiar hashes stop here without fetching the body.
    pub fn on_descriptor(&self, desc: &ClipDescriptor) {
        let allow_recopy = self.options().allow_recopy;
        let node = {
            let route = self.route.lock().unwrap();
            let known = self.dedup.known(&desc.sha256);
            for d in &self.domains {
                d.note_observed(&desc.sha256, &desc.node);
            }
            if known {
                let guard = if desc.is_image() { IMAGE_RECOPY_GUARD_S } else { TEXT_RECOPY_GUARD_S };
                // Announcements right after a reconnect or an unlock are catch-up reads of a clip the device already held (BUG-027).
                let catching_up = route.in_catchup(&desc.node);
                if !catching_up && allow_recopy && self.dedup.is_recopy(&desc.sha256, &desc.node, guard) {
                    log::info!(target: LOG, "[{}] re-copied {}; re-fetching body to update clipboard", desc.node, desc.short());
                    self.dedup.prepare_for_redelivery(&desc.sha256, &desc.node);
                } else {
                    self.dedup.mark_delivered(&desc.sha256, &desc.node);
                    log::debug!(target: LOG, "[{}] announced {}, already known; body not fetched", desc.node, desc.short());
                    return;
                }
            }
            let policy = self.policy.read().unwrap();
            if desc.sensitive && !policy.allow_sensitive {
                self.stats.lock().unwrap().skipped += 1;
                log::info!(target: LOG, "skip clip from {}: flagged sensitive by the source app", desc.node);
                self.activity.record(RecordArgs {
                    kind: "text",
                    size: desc.char_len.max(0) as u64,
                    origin: &desc.node,
                    status: Some("skipped"),
                    sensitive: true,
                    reason: "flagged sensitive; sensitive sync is off".into(),
                    ..Default::default()
                });
                return;
            }
            let cap = if desc.is_image() { policy.max_image_bytes } else { policy.max_chars } as i64;
            if desc.char_len > cap {
                self.stats.lock().unwrap().skipped += 1;
                log::info!(target: LOG, "skip clip from {}: too large ({} > {cap}), body not fetched", desc.node, desc.char_len);
                self.activity.record(RecordArgs {
                    kind: if desc.is_image() { "image" } else { "text" },
                    size: desc.char_len.max(0) as u64,
                    origin: &desc.node,
                    status: Some("skipped"),
                    reason: format!("too large ({} > {cap})", desc.char_len),
                    ..Default::default()
                });
                return;
            }
            self.node(&desc.node)
        };
        if let Some(node) = node {
            log::debug!(target: LOG, "[{}] announced new {} ({} chars); fetching body", desc.node, desc.short(), desc.char_len);
            node.request_refresh();
        }
    }

    /// A clip was observed on `payload.origin`.
    pub fn on_clip(&self, payload: ClipPayload, released: bool) {
        if self.paused() || self.paused_devices.lock().unwrap().contains(&payload.origin) {
            log::debug!(target: LOG, "sync paused for {}; ignoring clip", payload.origin);
            return;
        }
        let opts = self.options();
        if opts.filter_previews && payload.is_image() && !payload.is_camera && !released && self.preview_gate(&payload) {
            return;
        }
        if payload.is_camera {
            if let Some(laptop) = self.node("laptop") {
                let res = laptop.write(&payload);
                log::info!(target: LOG, "[{}] camera photo delivered to laptop: {}", payload.origin, res.as_str());
                self.record(&payload, vec![Target::new("laptop", res.trace_status())], None, "camera photo backup".into());
            }
            return;
        }

        let mut st = self.route.lock().unwrap();
        let sha = payload.sha256().to_string();
        let source = payload.origin.clone();
        let guard = if payload.is_image() { IMAGE_RECOPY_GUARD_S } else { TEXT_RECOPY_GUARD_S };
        // Reports right after a reconnect or an unlock are catch-up reads of what the device already held (BUG-027).
        let catching_up = st.in_catchup(&source);
        if catching_up {
            log::debug!(target: LOG, "[{source}] report inside the catch-up window; not treated as a re-copy");
        }
        let recopy = !catching_up && opts.allow_recopy && self.dedup.is_recopy(&sha, &source, guard);
        if recopy {
            log::info!(target: LOG, "[{source}] local re-copy of {}; refreshing mesh", payload.short());
            self.dedup.prepare_for_redelivery(&sha, &source);
        }
        let is_new = self.dedup.observe(&sha, &source);
        let domain = self.domain_of(&source);
        for d in &self.domains {
            d.note_observed(&sha, &source);
        }
        let prior = self.baseline.as_ref().and_then(|b| {
            let prior = b.get(&source);
            b.set(&source, &sha);
            prior
        });
        let fresh = recopy || (is_new && prior.as_deref() != Some(sha.as_str()));
        if st.baseline_pending.remove(&source) {
            let changed_while_away = prior.as_ref().is_some_and(|p| *p != sha);
            if !opts.adopt_on_connect && !changed_while_away {
                for n in &self.nodes {
                    self.dedup.mark_delivered(&sha, n.name());
                }
                log::info!(target: LOG, "baseline from {source} ({} chars), not applied", payload.char_len());
                return;
            }
            if changed_while_away {
                log::info!(target: LOG, "[{source}] clip changed while this daemon was not running ({} chars); syncing it now instead of dropping it as a baseline", payload.char_len());
            }
        }
        if payload.is_image() && self.is_resaved_image(&payload) {
            self.stats.lock().unwrap().skipped += 1;
            log::info!(target: LOG, "[{source}] skipped {}: same picture as the one just received, re-saved by the device", payload.short());
            drop(st);
            self.record(&payload, Vec::new(), Some("skipped"), "same screenshot re-saved by the device a moment later".into());
            return;
        }
        if is_new {
            self.stats.lock().unwrap().observed += 1;
        } else {
            log::debug!(target: LOG, "{} already observed; re-checking whether any node still lacks it", payload.short());
        }
        let reason = self.policy.read().unwrap().reject_reason(&payload);
        // NOTE: A new copy is newer than any clip still waiting, so a waiting clip must never be written after it (BUG-037).
        // NOTE: A copy that the rules do not share still replaces what waits for its own device and domain.
        if fresh {
            let own = [Some(format!("node:{source}")), domain.as_ref().map(|d| format!("domain:{}", d.name))];
            for key in self.outbox.keys() {
                if reason.is_none() || own.iter().flatten().any(|k| *k == key) {
                    self.outbox.clear(&key);
                }
            }
        }
        if let Some(reason) = reason {
            self.stats.lock().unwrap().skipped += 1;
            log::info!(target: LOG, "skip clip from {source}: {reason}");
            drop(st);
            self.record(&payload, Vec::new(), Some("skipped"), reason);
            return;
        }

        let t = now();
        let stamp_domain = st.last_stamp_node.as_deref().and_then(|n| self.domain_of(n));
        let via = match (&st.last_stamp_node, &domain, &stamp_domain) {
            (Some(stamp_node), Some(d), Some(sd)) if Arc::ptr_eq(d, sd) && *stamp_node != source && t - st.last_stamp_time <= 6.0 => {
                Some(format!("{stamp_node} (via {source})"))
            }
            _ => None,
        };
        if via.is_some() {
            st.last_stamp_node = None;
        }
        let display = via.unwrap_or_else(|| source.clone());

        let mut trace = Vec::new();
        self.route_payload(&payload, domain.as_ref(), &display, Some(&mut trace));
        self.node_last_clip.lock().unwrap().insert(source.clone(), now());
        let wipe = self.node("laptop").and_then(|n| n.sensitive_wipe_s());
        let note = match wipe {
            Some(w) if payload.sensitive && !opts.direct_password_sync && w != 0.0 => format!("clears itself after {} s", pyfmt::g(w)),
            _ => String::new(),
        };
        drop(st);
        self.record(&payload, trace, None, note);
    }

    fn same_shape(a: Option<(u32, u32)>, b: Option<(u32, u32)>) -> bool {
        let (Some(a), Some(b)) = (a, b) else { return false };
        if a.1 == 0 || b.1 == 0 {
            return false;
        }
        let ra = a.0 as f64 / a.1 as f64;
        let rb = b.0 as f64 / b.1 as f64;
        (ra - rb).abs() <= 0.02 * ra.max(rb)
    }

    /// Keep Samsung's small screenshot preview from syncing as a clip of its own. True when the payload was dropped or held.
    fn preview_gate(&self, payload: &ClipPayload) -> bool {
        let dims = imagemeta::dimensions(&payload.data);
        let size = payload.size();
        let origin = payload.origin.clone();
        let area = dims.map(|d| d.0 as u64 * d.1 as u64).unwrap_or(0);
        let t = now();
        let mut release_now = None;
        let hold;
        {
            let mut st = self.previews.lock().unwrap();
            if let Some((held, held_dims, _)) = st.pending.get(&origin) {
                let held_area = held_dims.0 as u64 * held_dims.1 as u64;
                if dims.is_some() && size > held.size() * 2 && Self::same_shape(dims, Some(*held_dims)) && area >= 2 * held_area {
                    let short = held.short().to_string();
                    st.pending.remove(&origin);
                    st.notes.insert(origin.clone(), PREVIEW_NOTE.into());
                    self.stats.lock().unwrap().skipped += 1;
                    log::info!(target: LOG, "[{origin}] dropped the preview {short}: the full screenshot followed");
                    return false;
                }
                release_now = st.pending.remove(&origin).map(|x| x.0);
            }
            let late = self.recent_images.lock().unwrap().get(&origin).cloned();
            if let (None, Some(d), Some(l)) = (&release_now, dims, &late) {
                if let Some(ld) = l.dims {
                    if size < PREVIEW_MAX_BYTES
                        && t - l.ts <= PREVIEW_LOOKBACK_S
                        && Self::same_shape(Some(d), Some(ld))
                        && ld.0 as u64 * ld.1 as u64 >= 2 * area
                        && l.size > size * 2
                    {
                        self.stats.lock().unwrap().skipped += 1;
                        log::info!(target: LOG, "[{origin}] dropped the preview {}: it followed the full screenshot", payload.short());
                        drop(st);
                        self.activity.annotate_last_image(&origin, PREVIEW_NOTE);
                        return true;
                    }
                }
            }
            hold = dims.is_some() && size < PREVIEW_MAX_BYTES;
            if let (true, Some(d)) = (hold, dims) {
                let generation = self.preview_gen.fetch_add(1, Ordering::Relaxed);
                st.pending.insert(origin.clone(), (payload.clone(), d, generation));
                let weak = self.me.clone();
                let wait = Duration::from_secs_f64(self.options().preview_hold_s);
                let o = origin.clone();
                let _ = std::thread::Builder::new().name("copyclip-preview".into()).spawn(move || {
                    std::thread::sleep(wait);
                    if let Some(hub) = weak.upgrade() {
                        if hub.tx.lock().unwrap().is_some() {
                            hub.post(Event::Release(o, generation));
                        } else {
                            hub.release_preview(&o, generation);
                        }
                    }
                });
            }
        }
        if let Some(p) = release_now {
            self.on_clip(p, true);
        }
        hold
    }

    fn release_preview(&self, origin: &str, generation: u64) {
        let held = {
            let mut st = self.previews.lock().unwrap();
            match st.pending.get(origin) {
                Some((_, _, g)) if *g == generation => st.pending.remove(origin).map(|x| x.0),
                _ => None,
            }
        };
        if let Some(p) = held {
            self.on_clip(p, true);
        }
    }

    /// Samsung sometimes saves one screenshot twice a second apart with different JPEG bytes. Same device, size and dimensions within a few seconds is that re-save.
    fn is_resaved_image(&self, payload: &ClipPayload) -> bool {
        let dims = imagemeta::dimensions(&payload.data);
        let t = now();
        let size = payload.size();
        let exif = imagemeta::has_exif(&payload.data);
        let mut recent = self.recent_images.lock().unwrap();
        let last = recent.get(&payload.origin).cloned();
        let fresh = RecentImage { dims, size, ts: t, sha: payload.sha256().into(), exif };
        let (Some(last), Some(_)) = (last, dims) else {
            recent.insert(payload.origin.clone(), fresh);
            return false;
        };
        let twin = last.dims == dims
            && last.sha != payload.sha256()
            && t - last.ts <= RESAVE_WINDOW_S
            && (size as f64 - last.size as f64).abs() <= RESAVE_SIZE_TOLERANCE * size.max(last.size) as f64;
        if !twin {
            recent.insert(payload.origin.clone(), fresh);
            return false;
        }
        if exif && !last.exif {
            if let Some(laptop) = self.node("laptop") {
                laptop.replace_last_screenshot(payload);
            }
            recent.insert(payload.origin.clone(), RecentImage { dims, size, ts: last.ts, sha: payload.sha256().into(), exif: true });
        }
        true
    }

    fn with_mirrored(&self, trace: Vec<Target>) -> Vec<Target> {
        let mut out = trace.clone();
        let mut seen: HashSet<String> = out.iter().map(|t| t.node.clone()).collect();
        for t in &trace {
            if t.status != "delivered" && t.status != "deferred" {
                continue;
            }
            for d in &self.domains {
                if !d.contains(&t.node) {
                    continue;
                }
                for m in &d.members {
                    if !seen.contains(m.name()) && !self.is_device_paused(m.name()) {
                        out.push(Target::new(m.name(), "mirrored"));
                        seen.insert(m.name().into());
                    }
                }
            }
        }
        out
    }

    fn record(&self, payload: &ClipPayload, trace: Vec<Target>, status: Option<&str>, reason: String) {
        let trace = self.with_mirrored(trace);
        let (mut status, mut reason) = (status, reason);
        if trace.is_empty() && status.is_none() {
            status = Some("insync");
            if reason.is_empty() {
                reason = "already on every device".into();
            }
        }
        let kind = if payload.is_camera {
            "camera"
        } else if payload.is_image() {
            "image"
        } else {
            "text"
        };
        if kind == "image" {
            let note = self.previews.lock().unwrap().notes.remove(&payload.origin).unwrap_or_default();
            reason = match (reason.is_empty(), note.is_empty()) {
                (false, false) => format!("{reason}. {note}"),
                (true, _) => note,
                (false, true) => reason,
            };
        }
        let latency = ((now() - payload.ts) * 1000.0).max(0.0) as u64;
        let id = self.activity.record(RecordArgs {
            kind,
            size: if kind == "text" { payload.char_len() } else { payload.size() } as u64,
            origin: &payload.origin,
            targets: trace,
            status,
            reason,
            latency_ms: Some(latency),
            fingerprint: payload.short(),
            sensitive: payload.sensitive,
            text: payload.text(),
            image: (kind == "image" && status != Some("skipped")).then_some((payload.mime.as_str(), payload.data.as_ref())),
        });
        if (kind == "image" || kind == "camera") && !payload.sensitive {
            if let Some(path) = self.node("laptop").and_then(|l| l.saved_path(payload.sha256())) {
                self.activity.set_file(id, path);
            }
        }
    }

    // ------------------------------------------------------------ outbound

    fn route_payload(&self, payload: &ClipPayload, source_domain: Option<&Arc<SyncDomain>>, display: &str, mut trace: Option<&mut Vec<Target>>) {
        for node in self.standalone_nodes() {
            if node.name() == payload.origin {
                continue;
            }
            self.deliver_to_node(&node, payload, display, true, trace.as_deref_mut());
        }
        for d in &self.domains {
            if source_domain.is_some_and(|s| Arc::ptr_eq(s, d)) {
                log::debug!(target: LOG, "not writing to domain {}; clip originated inside it", d.name);
                continue;
            }
            self.deliver_to_domain(d, payload, display, trace.as_deref_mut());
        }
    }

    /// True once nothing is left outstanding for this domain.
    fn deliver_to_domain(&self, d: &Arc<SyncDomain>, payload: &ClipPayload, display: &str, mut trace: Option<&mut Vec<Target>>) -> bool {
        let targets = d.write_targets();
        let key = format!("domain:{}", d.name);
        if targets.is_empty() {
            self.outbox.put(&key, payload);
            self.stats.lock().unwrap().queued += 1;
            return false;
        }
        let sha = payload.sha256();
        let mut satisfied = false;
        for node in targets {
            let fresh = self.dedup.should_deliver(sha, node.name());
            if self.deliver_to_node(&node, payload, display, false, trace.as_deref_mut()) {
                satisfied = true;
                if fresh {
                    d.note_write(sha, node.name());
                }
            }
        }
        if !satisfied {
            self.outbox.put(&key, payload);
            self.stats.lock().unwrap().queued += 1;
        }
        satisfied
    }

    fn deliver_to_node(
        &self,
        node: &Arc<dyn ClipboardNode>,
        payload: &ClipPayload,
        display: &str,
        queue_on_failure: bool,
        trace: Option<&mut Vec<Target>>,
    ) -> bool {
        let name = node.name().to_string();
        if self.is_device_paused(&name) {
            log::debug!(target: LOG, "skipping delivery to {name}; device is paused");
            if let Some(t) = trace {
                t.push(Target::new(&name, "paused"));
            }
            return true;
        }
        let sha = payload.sha256();
        if !self.dedup.should_deliver(sha, &name) {
            log::debug!(target: LOG, "{name} already holds {}", payload.short());
            return true;
        }
        let result = node.write(payload);
        if let Some(t) = trace {
            t.push(Target::new(&name, result.trace_status()));
        }
        match result {
            WriteResult::Ok | WriteResult::Deferred => {
                self.dedup.mark_delivered(sha, &name);
                if let Some(b) = &self.baseline {
                    b.set(&name, sha);
                }
                self.stats.lock().unwrap().delivered += 1;
                let size = if payload.is_image() { format!("{} bytes [image]", payload.char_len()) } else { format!("{} chars", payload.char_len()) };
                let suffix = if result == WriteResult::Deferred { " (queued on device until unlock)" } else { "" };
                log::info!(target: LOG, "{display} -> {name}: {size}{suffix}");
                true
            }
            WriteResult::Unavailable | WriteResult::Failed => {
                if queue_on_failure {
                    self.outbox.put(&format!("node:{name}"), payload);
                    self.stats.lock().unwrap().queued += 1;
                }
                if result == WriteResult::Failed {
                    log::warn!(target: LOG, "{display} -> {name} failed{}", if queue_on_failure { "; queued for retry" } else { "" });
                }
                false
            }
            WriteResult::Rejected => {
                log::warn!(target: LOG, "{display} -> {name} rejected ({})", result.as_str());
                false
            }
        }
    }

    // ------------------------------------------------------------ recovery

    pub fn drain_outbox(&self) {
        for key in self.outbox.keys() {
            let _route = self.route.lock().unwrap();
            let Some(payload) = self.outbox.peek(&key) else { continue };
            let (kind, ident) = key.split_once(':').unwrap_or((key.as_str(), ""));
            match kind {
                "node" => {
                    let Some(node) = self.node(ident) else { continue };
                    if !node.available() || self.is_device_paused(ident) || !node.ready_to_retry() {
                        continue;
                    }
                    if self.deliver_to_node(&node, &payload, &payload.origin.clone(), true, None) {
                        self.outbox.clear(&key);
                    }
                }
                "domain" => {
                    let Some(d) = self.domains.iter().find(|d| d.name == ident).cloned() else { continue };
                    if d.write_targets().is_empty() {
                        continue;
                    }
                    if self.deliver_to_domain(&d, &payload, &payload.origin.clone(), None) {
                        self.outbox.clear(&key);
                    }
                }
                _ => {}
            }
        }
    }

    /// Catch-up when a node rejoins: re-read its one clip, and drain what waited for it.
    pub fn on_node_connected(&self, name: &str) {
        let first_time = {
            let mut st = self.route.lock().unwrap();
            let first = st.baselined.insert(name.to_string());
            if first {
                st.baseline_pending.insert(name.to_string());
            } else {
                st.catchup_until.insert(name.to_string(), now() + RECONNECT_CATCHUP_S);
            }
            first
        };
        if first_time {
            log::info!(target: LOG, "[{name}] connected; adopting its clip as the baseline");
        } else {
            log::info!(target: LOG, "[{name}] reconnected; catching up (a clip copied while it was away will apply)");
        }
        if let Some(n) = self.node(name) {
            n.request_refresh();
        }
        self.drain_outbox();
    }

    pub fn on_node_unlocked(&self, name: &str, locked: bool) {
        if locked {
            return;
        }
        // An unlocked phone re-reports the clip it held while locked, which is not a re-copy either.
        // NOTE: Lock events reach the hub through the router thread, the same thread that routes clips, so taking the route lock here cannot deadlock.
        {
            let mut st = self.route.lock().unwrap();
            if st.baselined.contains(name) {
                st.catchup_until.insert(name.to_string(), now() + RECONNECT_CATCHUP_S);
            }
        }
        for d in &self.domains {
            if d.contains(name) {
                d.apply_modes();
            }
        }
        self.drain_outbox();
    }

    // ------------------------------------------------------------ settings

    /// Hot-apply every reloadable key named in `keys`, reading values from the full config. Returns the keys applied here.
    pub fn reload_config(&self, cfg: &Map<String, Value>, keys: &[String]) -> Vec<String> {
        let has = |k: &str| keys.iter().any(|x| x == k);
        let bool_of = |k: &str| cfg.get(k).and_then(Value::as_bool).unwrap_or(false);
        let num_of = |k: &str| cfg.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let mut applied = Vec::new();
        let mut mark = |k: &str| applied.push(k.to_string());
        {
            let mut policy = self.policy.write().unwrap();
            if has("allow_images") {
                policy.allow_images = bool_of("allow_images");
                mark("allow_images");
            }
            if has("max_chars") {
                policy.max_chars = num_of("max_chars") as u64;
                mark("max_chars");
            }
            if has("allow_non_text") {
                policy.allow_non_text = bool_of("allow_non_text");
                mark("allow_non_text");
            }
            if has("denylist_regex") {
                let pats: Vec<String> = cfg
                    .get("denylist_regex")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                    .unwrap_or_default();
                let _ = policy.set_denylist(&pats);
                mark("denylist_regex");
            }
            if has("max_image_bytes") {
                policy.max_image_bytes = num_of("max_image_bytes") as u64;
                for n in &self.nodes {
                    n.set_max_image_bytes(policy.max_image_bytes);
                }
                mark("max_image_bytes");
            }
            if has("allow_sensitive") {
                let allow = bool_of("allow_sensitive");
                if !allow && policy.allow_sensitive {
                    self.outbox.drop_sensitive();
                }
                policy.allow_sensitive = allow;
                for n in &self.nodes {
                    n.set_allow_sensitive(allow);
                }
                mark("allow_sensitive");
            }
        }
        if has("ack_timeout_s") {
            for n in &self.nodes {
                n.set_ack_timeout_s(num_of("ack_timeout_s"));
            }
            mark("ack_timeout_s");
        }
        if has("sensitive_wipe_s") {
            for n in &self.nodes {
                n.set_sensitive_wipe_s(num_of("sensitive_wipe_s"));
            }
            mark("sensitive_wipe_s");
        }
        {
            let mut o = self.opts.lock().unwrap();
            if has("direct_password_sync") {
                o.direct_password_sync = bool_of("direct_password_sync");
                mark("direct_password_sync");
            }
            if has("allow_recopy") {
                o.allow_recopy = bool_of("allow_recopy");
                mark("allow_recopy");
            }
            if has("adopt_on_connect") {
                o.adopt_on_connect = bool_of("adopt_on_connect");
                mark("adopt_on_connect");
            }
            if has("filter_screenshot_previews") {
                o.filter_previews = bool_of("filter_screenshot_previews");
                mark("filter_screenshot_previews");
            }
        }
        if has("camera_backup") {
            for n in &self.nodes {
                n.set_camera_backup(bool_of("camera_backup"));
            }
            mark("camera_backup");
        }
        let storage_keys = [
            "screenshot_backup_dir",
            "screenshot_backup_include_devices",
            "screenshot_device_subfolders",
            "device_screenshot_paths",
            "screenshot_exclude_from_history",
            "camera_backup_dir",
            "camera_device_subfolders",
        ];
        let storage_changed: Vec<&str> = storage_keys.iter().copied().filter(|k| has(k)).collect();
        for k in &storage_changed {
            mark(k);
        }
        if !storage_changed.is_empty() || has("sensitive_wipe_s") || has("camera_backup") || has("direct_password_sync") {
            if let Some(laptop) = self.node("laptop") {
                laptop.update_storage(&laptop_storage(cfg));
            }
        }
        log::info!(target: LOG, "hub configuration hot-reloaded ({} keys)", applied.len());
        applied
    }

    /// Give every device the new shared key. Returns the names that are connected now.
    pub fn apply_key(&self, key_hex: &str) -> Vec<String> {
        self.nodes.iter().filter(|n| n.apply_key(key_hex) && n.available()).map(|n| n.name().to_string()).collect()
    }

    pub fn status(&self) -> Value {
        let last = self.node_last_clip.lock().unwrap().clone();
        let mut nodes = Map::new();
        for n in &self.nodes {
            nodes.insert(
                n.name().into(),
                json!({
                    "available": n.available(),
                    "locked": n.locked(),
                    "paused": self.is_device_paused(n.name()),
                    "last_error": n.last_error(),
                    "last_clip_ts": last.get(n.name()),
                }),
            );
        }
        json!({
            "paused": self.paused(),
            "paused_devices": self.paused_devices(),
            "nodes": nodes,
            "uptime_s": (now() - self.started_at) as u64,
            "domains": self.domains.iter().map(|d| d.status()).collect::<Vec<_>>(),
            "outbox": self.outbox.keys(),
            "stats": self.stats().to_json(),
        })
    }
}

/// This PC's storage options from a full config.
pub fn laptop_storage(cfg: &Map<String, Value>) -> LaptopStorage {
    let text = |k: &str| cfg.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let flag = |k: &str, d: bool| cfg.get(k).and_then(Value::as_bool).unwrap_or(d);
    let dir = |k: &str| Some(text(k)).filter(|s| !s.is_empty()).map(std::path::PathBuf::from);
    LaptopStorage {
        screenshot_dir: dir("screenshot_backup_dir"),
        include_devices: flag("screenshot_backup_include_devices", true),
        device_subfolders: flag("screenshot_device_subfolders", true),
        device_paths: cfg
            .get("device_screenshot_paths")
            .and_then(Value::as_object)
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string())).collect())
            .unwrap_or_default(),
        exclude_from_history: flag("screenshot_exclude_from_history", true),
        sensitive_wipe_s: cfg.get("sensitive_wipe_s").and_then(Value::as_f64).unwrap_or(10.0),
        direct_password_sync: flag("direct_password_sync", false),
        camera_backup: flag("camera_backup", true),
        camera_backup_dir: dir("camera_backup_dir"),
        camera_device_subfolders: flag("camera_device_subfolders", false),
    }
}

#[cfg(test)]
mod tests;
