//! An Android device as a clipboard node: a transport, the ClipBridge line protocol and its own reconnect supervisor.
//!
//! NOTE: Each device fails, backs off and recovers on its own thread, so one offline device never stalls another.
//! NOTE: A write is confirmed only by ClipBridge's ACK or DEFER, never by a successful local pipe write.
//! NOTE: Images of 128 KiB or more go over the direct stream when the device announced a port, else as SETB and SETC chunks.

use std::io::{BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use copyclip_core::model::{now, ClipPayload, WriteResult};
use copyclip_core::node::{ClipboardNode, NodeSink};
use copyclip_core::proto::{self, DeviceLine};
use serde_json::json;

use crate::transport::{Transport, TransportFactory, CLOSED};

const LOG: &str = "copyclip.node.android";
const ACK_WINDOW: usize = 8;
const INBOUND_STALE_S: f64 = 30.0;
const DIRECT_STREAM_MIN: usize = 131_072;
const CHUNK_ACK_FLOOR_S: f64 = 30.0;
const FINAL_ACK_FLOOR_S: f64 = 60.0;

#[derive(Debug, Clone)]
pub struct AndroidSettings {
    pub reconnect_min_s: f64,
    pub reconnect_max_s: f64,
    pub idle_ping_s: f64,
    pub ack_timeout_s: f64,
    pub max_image_bytes: u64,
    pub image_chunk_bytes: usize,
    pub allow_sensitive: bool,
    pub sensitive_wipe_s: f64,
    pub camera_backup: bool,
    pub key_hex: String,
    pub hub_host: String,
    pub push_port: u16,
    pub always_available: bool,
}

struct Inbound {
    id: String,
    mime: String,
    sensitive: bool,
    sha256: String,
    total: i64,
    nchunks: i64,
    chunks: Vec<String>,
    chars: usize,
    last_chunk_at: f64,
}

#[derive(Default)]
struct Ack {
    verb: Option<String>,
    done: bool,
    chunk: bool,
}

pub struct AndroidNode {
    name: String,
    factory: TransportFactory,
    cfg: Mutex<AndroidSettings>,
    transport: Mutex<Option<Arc<dyn Transport>>>,
    connected: AtomicBool,
    locked: AtomicBool,
    mode: Mutex<String>,
    last_error: Mutex<Option<String>>,
    ack: Mutex<Ack>,
    ack_cv: Condvar,
    inbound: Mutex<Option<Inbound>>,
    transfer_seq: AtomicU64,
    stream_port: Mutex<Option<u16>>,
    sink: Mutex<Option<Arc<dyn NodeSink>>>,
    stop: AtomicBool,
    wake_gen: AtomicU64,
    stop_cv: (Mutex<()>, Condvar),
    me: Weak<AndroidNode>,
}

impl AndroidNode {
    pub fn new(name: &str, factory: TransportFactory, cfg: AndroidSettings) -> Arc<AndroidNode> {
        Arc::new_cyclic(|me| AndroidNode {
            name: name.into(),
            factory,
            cfg: Mutex::new(cfg),
            transport: Mutex::new(None),
            connected: AtomicBool::new(false),
            locked: AtomicBool::new(false),
            mode: Mutex::new("full".into()),
            last_error: Mutex::new(None),
            ack: Mutex::new(Ack::default()),
            ack_cv: Condvar::new(),
            inbound: Mutex::new(None),
            transfer_seq: AtomicU64::new(0),
            stream_port: Mutex::new(None),
            sink: Mutex::new(None),
            stop: AtomicBool::new(false),
            wake_gen: AtomicU64::new(0),
            stop_cv: (Mutex::new(()), Condvar::new()),
            me: me.clone(),
        })
    }

    fn sink(&self) -> Option<Arc<dyn NodeSink>> {
        self.sink.lock().unwrap().clone()
    }

    /// Sleep that ends early on stop or wake. Returns (stopping, woken).
    fn wait_or_stop(&self, secs: f64) -> (bool, bool) {
        let seen = self.wake_gen.load(Ordering::Relaxed);
        let guard = self.stop_cv.0.lock().unwrap();
        let _ = self
            .stop_cv
            .1
            .wait_timeout_while(guard, Duration::from_secs_f64(secs), |_| {
                !self.stop.load(Ordering::Relaxed) && self.wake_gen.load(Ordering::Relaxed) == seen
            });
        (self.stop.load(Ordering::Relaxed), self.wake_gen.load(Ordering::Relaxed) != seen)
    }

    fn supervise(self: Arc<Self>) {
        let (min, max, always_available) = {
            let c = self.cfg.lock().unwrap();
            (c.reconnect_min_s, c.reconnect_max_s, c.always_available)
        };
        let mut backoff = min;
        let mut failures = 0u32;
        let mut last_heartbeat = 0.0;
        while !self.stop.load(Ordering::Relaxed) {
            let transport: Arc<dyn Transport> = Arc::from((self.factory)());
            let inbox = match transport.start() {
                Ok(rx) => rx,
                Err(e) => {
                    *self.last_error.lock().unwrap() = Some(e.0.clone());
                    failures += 1;
                    let t = now();
                    if failures <= 3 {
                        log::warn!(target: LOG, "[{}] connect failed ({failures} consecutive): {}", self.name, e.0);
                        log::info!(target: LOG, "[{}] retrying in {:.0}s", self.name, backoff);
                        last_heartbeat = t;
                    } else if t - last_heartbeat >= 1800.0 {
                        log::info!(target: LOG, "[{}] device offline for extended period ({failures} attempts), retrying in {:.0}s", self.name, backoff);
                        last_heartbeat = t;
                    } else {
                        log::debug!(target: LOG, "[{}] connect failed ({failures} consecutive): {}", self.name, e.0);
                    }
                    // NOTE: Always-available devices cap retry backoff at 15 s so they reconnect promptly after reboot or uncloak.
                    let cap = if always_available {
                        max.min(15.0)
                    } else if failures > 5 {
                        120.0
                    } else {
                        max
                    };
                    let (stopping, woken) = self.wait_or_stop(backoff);
                    if stopping {
                        return;
                    }
                    backoff = if woken { min } else { (backoff * 2.0).min(cap) };
                    continue;
                }
            };
            failures = 0;
            backoff = min;
            *self.last_error.lock().unwrap() = None;
            *self.transport.lock().unwrap() = Some(transport.clone());
            self.connected.store(true, Ordering::Relaxed);
            *self.mode.lock().unwrap() = "full".into();
            log::info!(target: LOG, "[{}] connected", self.name);
            self.send_conf();
            if let Some(sink) = self.sink() {
                sink.on_connected(&self.name);
            }
            self.pump(&*transport, inbox);
            *self.transport.lock().unwrap() = None;
            self.connected.store(false, Ordering::Relaxed);
            transport.close();
            if !self.stop.load(Ordering::Relaxed) {
                log::warn!(target: LOG, "[{}] channel lost; reconnecting in {:.0}s", self.name, backoff);
                let (stopping, woken) = self.wait_or_stop(backoff);
                if stopping {
                    return;
                }
                backoff = if woken { min } else { (backoff * 2.0).min(max) };
            }
        }
    }

    fn pump(&self, transport: &dyn Transport, inbox: std::sync::mpsc::Receiver<String>) {
        let idle_ping = self.cfg.lock().unwrap().idle_ping_s;
        let mut last_seen = Instant::now();
        let mut pinged = false;
        while !self.stop.load(Ordering::Relaxed) && transport.alive() {
            match inbox.recv_timeout(Duration::from_secs(1)) {
                Ok(line) => {
                    last_seen = Instant::now();
                    pinged = false;
                    if line == CLOSED {
                        return;
                    }
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.handle(&line)));
                    if r.is_err() {
                        log::error!(target: LOG, "[{}] frame handling failed", self.name);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    let idle = last_seen.elapsed().as_secs_f64();
                    if idle > idle_ping && !pinged {
                        if transport.send_line("PING").is_err() {
                            return;
                        }
                        pinged = true;
                    } else if idle > idle_ping + 30.0 {
                        log::warn!(target: LOG, "[{}] no PING response; treating channel as dead", self.name);
                        return;
                    }
                    let mut inbound = self.inbound.lock().unwrap();
                    if let Some(t) = inbound.as_ref() {
                        if now() - t.last_chunk_at > INBOUND_STALE_S {
                            log::warn!(target: LOG, "[{}] abandoned inbound image transfer {} ({}/{} chunks); dropping", self.name, t.id, t.chunks.len(), t.nchunks);
                            *inbound = None;
                        }
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn send_conf(&self) {
        let c = self.cfg.lock().unwrap().clone();
        let mut conf = json!({
            "allow_sensitive": c.allow_sensitive,
            "sensitive_wipe_s": c.sensitive_wipe_s as i64,
            "camera_backup": c.camera_backup,
            "max_image_bytes": c.max_image_bytes,
        });
        if !c.key_hex.is_empty() {
            conf["key_hex"] = json!(c.key_hex);
        }
        if !c.hub_host.is_empty() {
            conf["hub_host"] = json!(c.hub_host);
        }
        if c.push_port != 0 {
            conf["push_port"] = json!(c.push_port);
        }
        conf["device_name"] = json!(self.name);
        let line = format!("CONF {}", copyclip_core::b64::encode(conf.to_string().as_bytes()));
        if let Some(t) = self.transport.lock().unwrap().as_ref() {
            if t.alive() {
                if let Err(e) = t.send_line(&line) {
                    log::warn!(target: LOG, "[{}] failed to send CONF: {}", self.name, e.0);
                }
            }
        }
        log::debug!(target: LOG, "[{}] sent CONF allow_sensitive={} wipe_s={:.0} camera_backup={} hub={}:{}", self.name, c.allow_sensitive, c.sensitive_wipe_s, c.camera_backup, c.hub_host, c.push_port);
    }

    fn emit(&self, p: ClipPayload) {
        if let Some(s) = self.sink() {
            s.on_clip(p);
        }
    }

    fn handle(&self, line: &str) {
        match DeviceLine::parse(line) {
            DeviceLine::Clip { mime, sensitive, b64 } => match ClipPayload::from_b64(&b64, &mime, &self.name) {
                Ok(p) => self.emit(p.with_sensitive(sensitive)),
                Err(e) => log::error!(target: LOG, "[{}] undecodable CLIP payload: {e}", self.name),
            },
            DeviceLine::Malformed(what) => {
                if what.ends_with("unparseable") {
                    log::warn!(target: LOG, "[{}] unparseable {}: {}", self.name, what.split(' ').next().unwrap_or(""), &line[..line.len().min(80)]);
                } else {
                    log::warn!(target: LOG, "[{}] malformed {what}", self.name);
                }
            }
            parsed @ DeviceLine::Desc { .. } => {
                if let (Some(d), Some(s)) = (proto::descriptor_from(&self.name, &parsed), self.sink()) {
                    s.on_descriptor(d);
                }
            }
            DeviceLine::ClipBegin { id, mime, sensitive, sha256, size, nchunks } => {
                let max = self.cfg.lock().unwrap().max_image_bytes as i64;
                let mut inbound = self.inbound.lock().unwrap();
                if size < 1 || nchunks < 1 {
                    log::warn!(target: LOG, "[{}] CLIPB {id} rejected: size={size} nchunks={nchunks} must be positive", self.name);
                    *inbound = None;
                    return;
                }
                if size > max {
                    log::warn!(target: LOG, "[{}] CLIPB {id} rejected before buffering: {size} bytes > cap {max}", self.name);
                    *inbound = None;
                    return;
                }
                if let Some(old) = inbound.as_ref() {
                    log::info!(target: LOG, "[{}] new image transfer {id} supersedes in-progress {}", self.name, old.id);
                }
                *inbound = Some(Inbound { id, mime, sensitive, sha256, total: size, nchunks, chunks: Vec::new(), chars: 0, last_chunk_at: now() });
            }
            DeviceLine::ClipChunk { id, idx, b64 } => {
                let mut inbound = self.inbound.lock().unwrap();
                let Some(t) = inbound.as_mut().filter(|t| t.id == id) else {
                    log::debug!(target: LOG, "[{}] CLIPC for unknown/superseded transfer {id}, ignoring", self.name);
                    return;
                };
                let Some(idx) = proto::py_int(&idx) else {
                    log::warn!(target: LOG, "[{}] unparseable CLIPC index", self.name);
                    return;
                };
                if idx != t.chunks.len() as i64 {
                    log::warn!(target: LOG, "[{}] CLIPC gap in {id}: expected chunk {}, got {idx}; aborting", self.name, t.chunks.len());
                    *inbound = None;
                    return;
                }
                t.chars += b64.len();
                if t.chars as i64 > ((t.total + 2) / 3) * 4 + 8 {
                    log::warn!(target: LOG, "[{}] CLIPC overflow in {id} ({} chars for {} declared bytes); aborting", self.name, t.chars, t.total);
                    *inbound = None;
                    return;
                }
                t.chunks.push(b64);
                t.last_chunk_at = now();
                if t.chunks.len() as i64 == t.nchunks {
                    let done = inbound.take().unwrap();
                    drop(inbound);
                    self.finish_inbound(done);
                }
            }
            DeviceLine::Stamp(stamp) => {
                if let Some(s) = self.sink() {
                    s.on_stamp(&self.name, &stamp);
                }
            }
            DeviceLine::Lock(locked) => {
                if locked != self.locked.swap(locked, Ordering::Relaxed) {
                    log::info!(target: LOG, "[{}] {}", self.name, if locked { "locked (writes will be queued)" } else { "unlocked" });
                    if let Some(s) = self.sink() {
                        s.on_lock_change(&self.name, locked);
                    }
                }
            }
            DeviceLine::Defer(rest) => {
                log::info!(target: LOG, "[{}] write deferred ({rest}); will apply on unlock", self.name);
                let verb = rest.split(' ').next().unwrap_or("").to_string();
                let mut a = self.ack.lock().unwrap();
                if a.verb.as_deref() == Some(verb.as_str()) {
                    a.done = true;
                    self.ack_cv.notify_all();
                }
            }
            DeviceLine::Skip(rest) => log::debug!(target: LOG, "[{}] device skipped clip: {rest}", self.name),
            DeviceLine::Err(reason) => {
                if reason.starts_with("chunk ") {
                    log::warn!(target: LOG, "[{}] device rejected chunked write: {reason}", self.name);
                } else {
                    log::warn!(target: LOG, "[{}] bridge error: {reason}", self.name);
                }
            }
            DeviceLine::Ack(rest) => {
                let verb = rest.split(' ').next().unwrap_or("").to_string();
                let mut a = self.ack.lock().unwrap();
                if verb == "setc" {
                    a.chunk = true;
                    self.ack_cv.notify_all();
                } else if a.verb.as_deref() == Some(verb.as_str()) {
                    a.done = true;
                    self.ack_cv.notify_all();
                }
                log::debug!(target: LOG, "[{}] {line}", self.name);
            }
            DeviceLine::StreamPort(port) => {
                if let Some(port) = port {
                    let mut sp = self.stream_port.lock().unwrap();
                    if *sp != Some(port) {
                        *sp = Some(port);
                        log::info!(target: LOG, "[{}] direct reverse stream listener ready on port {port}", self.name);
                    } else {
                        log::debug!(target: LOG, "[{}] direct reverse stream listener confirmed on port {port}", self.name);
                    }
                }
            }
            DeviceLine::Quiet(l) => log::debug!(target: LOG, "[{}] {l}", self.name),
            DeviceLine::Unknown(l) => log::debug!(target: LOG, "[{}] unknown frame: {}", self.name, &l[..l.len().min(80)]),
        }
    }

    fn finish_inbound(&self, t: Inbound) {
        let joined: String = t.chunks.concat();
        let p = match ClipPayload::from_b64(&joined, &t.mime, &self.name) {
            Ok(p) => p.with_sensitive(t.sensitive).with_camera(t.id.starts_with("cam-")),
            Err(e) => {
                log::error!(target: LOG, "[{}] undecodable chunked image payload {}: {e}", self.name, t.id);
                return;
            }
        };
        if p.sha256() != t.sha256 {
            log::warn!(target: LOG, "[{}] chunked image {} failed sha256 verification (expected {}..., got {}...); dropping", self.name, t.id, &t.sha256[..t.sha256.len().min(12)], p.short());
            return;
        }
        log::debug!(target: LOG, "[{}] reassembled chunked image {} ({} bytes, {} chunks)", self.name, t.id, p.size(), t.nchunks);
        self.emit(p);
    }

    fn begin_ack(&self, verb: &str) {
        let mut a = self.ack.lock().unwrap();
        *a = Ack { verb: Some(verb.into()), done: false, chunk: false };
    }

    fn end_ack(&self) {
        self.ack.lock().unwrap().verb = None;
    }

    fn wait_ack(&self, secs: f64) -> bool {
        let a = self.ack.lock().unwrap();
        let (a, _) = self.ack_cv.wait_timeout_while(a, Duration::from_secs_f64(secs), |a| !a.done).unwrap();
        a.done
    }

    fn wait_chunk(&self, secs: f64) -> bool {
        let a = self.ack.lock().unwrap();
        let (mut a, _) = self.ack_cv.wait_timeout_while(a, Duration::from_secs_f64(secs), |a| !a.chunk).unwrap();
        let ok = a.chunk;
        a.chunk = false;
        ok
    }

    fn current(&self) -> Option<Arc<dyn Transport>> {
        if !self.connected.load(Ordering::Relaxed) {
            return None;
        }
        self.transport.lock().unwrap().clone()
    }

    fn write_text(&self, p: &ClipPayload) -> WriteResult {
        let Some(t) = self.current() else { return WriteResult::Unavailable };
        self.begin_ack("set");
        if let Err(e) = t.send_line(&proto::set_line(p)) {
            log::warn!(target: LOG, "[{}] write failed: {}", self.name, e.0);
            self.end_ack();
            return WriteResult::Failed;
        }
        let timeout = self.cfg.lock().unwrap().ack_timeout_s;
        let ok = self.wait_ack(timeout);
        self.end_ack();
        if !ok {
            log::warn!(target: LOG, "[{}] no ACK/DEFER for SET within {timeout:.1}s; treating channel as dead", self.name);
            t.mark_dead();
            return WriteResult::Failed;
        }
        if self.locked.load(Ordering::Relaxed) {
            WriteResult::Deferred
        } else {
            WriteResult::Ok
        }
    }

    fn try_direct_stream(&self, p: &ClipPayload) -> Option<WriteResult> {
        let port = (*self.stream_port.lock().unwrap())?;
        let key = self.cfg.lock().unwrap().key_hex.clone().into_bytes();
        if key.is_empty() {
            return None;
        }
        let host = self.current()?.host()?;
        let t0 = Instant::now();
        let result = (|| -> Result<bool, String> {
            let addr: SocketAddr = format!("{host}:{port}").parse().map_err(|e| format!("{e}"))?;
            let sock = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| e.to_string())?;
            let _ = sock.set_nodelay(true);
            sock.set_read_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
            let mut r = BufReader::new(sock.try_clone().map_err(|e| e.to_string())?);
            let mut w = sock.try_clone().map_err(|e| e.to_string())?;
            match proto::client_handshake(&mut r, &mut w, &key) {
                Ok(()) => {}
                Err(proto::HandshakeError::ServerFailedChallenge) => {
                    log::warn!(target: LOG, "[{}] direct stream peer failed our challenge; wrong key or impostor, using ADB", self.name);
                    return Ok(false);
                }
                Err(_) => return Ok(false),
            }
            sock.set_read_timeout(Some(Duration::from_secs(60))).map_err(|e| e.to_string())?;
            let cmd = format!("STREAM {} {} {} {} {}", self.name, p.mime, if p.sensitive { 1 } else { 0 }, p.sha256(), p.size());
            w.write_all(format!("{}\n", proto::seal(&key, 1, &cmd)).as_bytes()).map_err(|e| e.to_string())?;
            w.write_all(&p.data).map_err(|e| e.to_string())?;
            w.flush().map_err(|e| e.to_string())?;
            let reply = proto::read_line_limited(&mut r, 256).map_err(|e| e.to_string())?.unwrap_or_default();
            Ok(reply.trim() == "STREAM-OK")
        })();
        match result {
            Ok(true) => {
                let secs = t0.elapsed().as_secs_f64();
                let rate = if secs > 0.0 { p.size() as f64 / 1_048_576.0 / secs } else { 0.0 };
                log::info!(target: LOG, "[{}] direct reverse TCP stream of {} bytes completed in {secs:.2}s ({rate:.2} MB/s)", self.name, p.size());
                Some(if self.locked.load(Ordering::Relaxed) { WriteResult::Deferred } else { WriteResult::Ok })
            }
            Ok(false) => None,
            Err(e) => {
                log::info!(target: LOG, "[{}] direct reverse TCP stream failed ({e}); falling back to ADB chunked stream", self.name);
                None
            }
        }
    }

    fn write_image(&self, p: &ClipPayload) -> WriteResult {
        if p.size() >= DIRECT_STREAM_MIN {
            if let Some(r) = self.try_direct_stream(p) {
                return r;
            }
        }
        self.write_chunked(p)
    }

    fn write_chunked(&self, p: &ClipPayload) -> WriteResult {
        let Some(t) = self.current() else { return WriteResult::Unavailable };
        let (chunk_bytes, ack_timeout) = {
            let c = self.cfg.lock().unwrap();
            (c.image_chunk_bytes, c.ack_timeout_s)
        };
        let b64 = p.to_b64();
        let chunk_chars = chunk_bytes.div_ceil(3) * 4;
        let chunks: Vec<&str> = if b64.is_empty() { vec![""] } else { b64.as_bytes().chunks(chunk_chars).map(|c| std::str::from_utf8(c).unwrap()).collect() };
        let id = format!("{}-{}", self.name, self.transfer_seq.fetch_add(1, Ordering::Relaxed) + 1);
        let t0 = Instant::now();
        self.begin_ack("set");
        let sent = (|| -> Result<(), WriteResult> {
            t.send_line(&format!("SETB {id} {} {} {} {}", p.mime, p.sha256(), p.size(), chunks.len())).map_err(|e| {
                log::warn!(target: LOG, "[{}] chunked write failed: {}", self.name, e.0);
                WriteResult::Failed
            })?;
            for (idx, chunk) in chunks.iter().enumerate() {
                if idx > 0 && idx % ACK_WINDOW == 0 {
                    let wait = ack_timeout.max(CHUNK_ACK_FLOOR_S);
                    if !self.wait_chunk(wait) {
                        log::warn!(target: LOG, "[{}] no chunk ACK within {wait:.1}s at chunk {idx}/{}; treating channel as dead", self.name, chunks.len());
                        t.mark_dead();
                        return Err(WriteResult::Failed);
                    }
                }
                t.send_line(&format!("SETC {id} {idx} {chunk}")).map_err(|e| {
                    log::warn!(target: LOG, "[{}] chunked write failed: {}", self.name, e.0);
                    WriteResult::Failed
                })?;
            }
            Ok(())
        })();
        if let Err(r) = sent {
            self.end_ack();
            return r;
        }
        let wait = ack_timeout.max(FINAL_ACK_FLOOR_S);
        let ok = self.wait_ack(wait);
        self.end_ack();
        if !ok {
            log::warn!(target: LOG, "[{}] no final ACK/DEFER for image SET within {wait:.1}s; treating channel as dead", self.name);
            t.mark_dead();
            return WriteResult::Failed;
        }
        let secs = t0.elapsed().as_secs_f64();
        let rate = if secs > 0.0 { p.size() as f64 / 1_048_576.0 / secs } else { 0.0 };
        log::info!(target: LOG, "[{}] chunked write of {} bytes completed in {secs:.2}s ({rate:.2} MB/s)", self.name, p.size());
        if self.locked.load(Ordering::Relaxed) {
            WriteResult::Deferred
        } else {
            WriteResult::Ok
        }
    }
}

impl ClipboardNode for AndroidNode {
    fn name(&self) -> &str {
        &self.name
    }

    fn subscribe(&self, sink: Arc<dyn NodeSink>) {
        *self.sink.lock().unwrap() = Some(sink);
    }

    fn start(&self) {
        self.stop.store(false, Ordering::Relaxed);
        if let Some(me) = self.me.upgrade() {
            let _ = std::thread::Builder::new().name(format!("copyclip-{}", self.name)).spawn(move || me.supervise());
        }
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop_cv.1.notify_all();
        self.connected.store(false, Ordering::Relaxed);
        if let Some(t) = self.transport.lock().unwrap().take() {
            t.close();
        }
    }

    fn available(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    fn locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed)
    }

    fn write(&self, p: &ClipPayload) -> WriteResult {
        if p.is_image() {
            return self.write_image(p);
        }
        if p.text().is_none() {
            return WriteResult::Rejected;
        }
        self.write_text(p)
    }

    fn request_refresh(&self) {
        if let Some(t) = self.transport.lock().unwrap().clone() {
            let _ = t.send_line("GET");
        }
    }

    fn wake(&self) {
        if self.connected.load(Ordering::Relaxed) {
            return;
        }
        self.wake_gen.fetch_add(1, Ordering::Relaxed);
        self.stop_cv.1.notify_all();
        log::info!(target: LOG, "[{}] wake received; retrying connection immediately", self.name);
    }

    fn last_error(&self) -> Option<String> {
        self.last_error.lock().unwrap().clone()
    }

    fn supports_modes(&self) -> bool {
        true
    }

    fn set_mode(&self, mode: &str) {
        if *self.mode.lock().unwrap() == mode {
            return;
        }
        // Never record a mode that was not sent: a fresh ClipBridge always starts in full.
        let Some(t) = self.transport.lock().unwrap().clone() else { return };
        if t.send_line(&format!("MODE {mode}")).is_ok() {
            *self.mode.lock().unwrap() = mode.into();
            log::info!(target: LOG, "[{}] read mode -> {mode}", self.name);
        }
    }

    fn request_desc(&self) {
        if let Some(t) = self.transport.lock().unwrap().clone() {
            let _ = t.send_line("DESC");
        }
    }

    fn apply_key(&self, key_hex: &str) -> bool {
        self.cfg.lock().unwrap().key_hex = key_hex.into();
        self.send_conf();
        true
    }

    fn set_allow_sensitive(&self, allow: bool) {
        self.cfg.lock().unwrap().allow_sensitive = allow;
        self.send_conf();
    }

    fn set_sensitive_wipe_s(&self, seconds: f64) {
        self.cfg.lock().unwrap().sensitive_wipe_s = seconds;
        self.send_conf();
    }

    fn set_max_image_bytes(&self, limit: u64) {
        self.cfg.lock().unwrap().max_image_bytes = limit;
    }

    fn set_ack_timeout_s(&self, seconds: f64) {
        self.cfg.lock().unwrap().ack_timeout_s = seconds;
    }

    fn set_camera_backup(&self, enable: bool) {
        self.cfg.lock().unwrap().camera_backup = enable;
        self.send_conf();
    }
}
