//! The push listener: a device dials in with one clip, or streams one image (STREAM).
//!
//! NOTE: One push per connection, so a hung or hostile peer costs one thread and a timeout, never the shared listener.
//! NOTE: Handshake lines get 10 s, the transfer 60 s once the dialer has proved the key and checked ours (BUG-026).

use std::io::{BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use copyclip_core::hub::Hub;
use copyclip_core::model::{sha256_hex, ClipPayload};
use copyclip_core::proto::{self, HandshakeError};

const LOG: &str = "copyclip.push";
pub const MAX_FRAME_LINE: usize = 8 * 1024 * 1024;
const RESERVED: [&str; 1] = ["laptop"];

pub struct PushListener {
    port: u16,
    key: Arc<Mutex<Vec<u8>>>,
    hub: Arc<Hub>,
    stop: Arc<AtomicBool>,
}

impl PushListener {
    pub fn new(port: u16, key: Vec<u8>, hub: Arc<Hub>) -> Self {
        PushListener { port, key: Arc::new(Mutex::new(key)), hub, stop: Arc::new(AtomicBool::new(false)) }
    }

    pub fn set_key(&self, key: Vec<u8>) {
        *self.key.lock().unwrap() = key;
    }

    pub fn start(&self) -> std::io::Result<()> {
        let listener = TcpListener::bind(("0.0.0.0", self.port))?;
        let (key, hub, stop) = (self.key.clone(), self.hub.clone(), self.stop.clone());
        std::thread::Builder::new().name("copyclip-push".into()).spawn(move || {
            for conn in listener.incoming() {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(conn) = conn else { continue };
                let (key, hub) = (key.lock().unwrap().clone(), hub.clone());
                let _ = std::thread::Builder::new().name("copyclip-push-client".into()).spawn(move || serve(conn, &key, &hub));
            }
        })?;
        log::info!(target: LOG, "push listener up on :{}", self.port);
        Ok(())
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_millis(300));
    }
}

fn serve(conn: TcpStream, key: &[u8], hub: &Hub) {
    let peer = conn.peer_addr().map(|a| a.ip().to_string()).unwrap_or_else(|_| "?".into());
    let _ = conn.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = conn.set_write_timeout(Some(Duration::from_secs(10)));
    let Ok(read_half) = conn.try_clone() else { return };
    let mut r = BufReader::new(read_half);
    let mut w = conn;
    match proto::server_handshake(&mut r, &mut w, key) {
        Ok(()) => {}
        Err(HandshakeError::BadAuth | HandshakeError::LineTooLong(_)) => {
            log::warn!(target: LOG, "push from {peer}: bad AUTH, dropping");
            return;
        }
        Err(HandshakeError::NoChallenge) => {
            log::warn!(target: LOG, "push from {peer}: no CHALLENGE after AUTH-OK, dropping");
            return;
        }
        Err(e) => {
            log::debug!(target: LOG, "push connection from {peer} ended: {e}");
            return;
        }
    }
    let _ = w.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = w.set_write_timeout(Some(Duration::from_secs(60)));
    let frame = match proto::read_line_limited(&mut r, MAX_FRAME_LINE) {
        Ok(Some(f)) => f,
        Ok(None) => return,
        Err(HandshakeError::LineTooLong(_)) => {
            log::warn!(target: LOG, "push from {peer}: frame line too long, dropping");
            return;
        }
        Err(e) => {
            log::debug!(target: LOG, "push connection from {peer} ended: {e}");
            return;
        }
    };
    let frame = frame.trim();
    if frame.is_empty() {
        return;
    }
    let payload = match proto::open_frame(key, frame, 0) {
        Ok((_, p)) => p,
        Err(e) => {
            log::warn!(target: LOG, "push from {peer}: {e}");
            return;
        }
    };
    let reply = if payload.starts_with("STREAM ") {
        handle_stream(&payload, &mut r, &peer, hub)
    } else if payload.starts_with("WAKE ") {
        handle_wake(&payload, &peer, hub)
    } else {
        handle_push(&payload, hub)
    };
    let _ = w.write_all(format!("{reply}\n").as_bytes());
    let _ = w.flush();
}

fn handle_stream(line: &str, r: &mut impl Read, peer: &str, hub: &Hub) -> String {
    let parts: Vec<&str> = line.split(' ').collect();
    if parts.len() < 6 {
        return "STREAM-FAIL malformed".into();
    }
    if RESERVED.contains(&parts[1]) {
        log::warn!(target: LOG, "direct stream from {peer} claimed reserved node name {:?}", parts[1]);
        return "STREAM-FAIL reserved_name".into();
    }
    let (node, mime, sensitive) = (parts[1], parts[2], parts[3] == "1");
    let (is_camera, sha, total) =
        if parts.len() == 6 { (false, parts[4], parts[5]) } else { (parts[4] == "1" || parts[4].eq_ignore_ascii_case("true"), parts[5], parts[6]) };
    let Some(total) = proto::py_int(total) else { return "STREAM-FAIL bad_length".into() };
    let max = hub.policy.read().unwrap().max_image_bytes as i64;
    if total > max {
        log::warn!(target: LOG, "direct stream from {node} exceeds cap ({total} > {max})");
        return "STREAM-FAIL oversize".into();
    }
    let total = total.max(0) as usize;
    let mut buf = Vec::with_capacity(total.min(64 * 1024 * 1024));
    let mut chunk = vec![0u8; 262_144];
    while buf.len() < total {
        let want = (total - buf.len()).min(chunk.len());
        match r.read(&mut chunk[..want]) {
            Ok(0) => {
                log::warn!(target: LOG, "direct stream from {node} truncated (read {} of {total} bytes)", buf.len());
                return "STREAM-FAIL truncated".into();
            }
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) => {
                log::warn!(target: LOG, "direct stream from {node} socket read error: {e}");
                return "STREAM-FAIL read_error".into();
            }
        }
    }
    let actual = sha256_hex(&buf);
    if !actual.eq_ignore_ascii_case(sha) {
        log::warn!(target: LOG, "direct stream from {node} sha mismatch (got {actual}, expected {sha})");
        return "STREAM-FAIL sha_mismatch".into();
    }
    let p = ClipPayload::new(mime, buf, node).with_sensitive(sensitive).with_camera(is_camera);
    log::info!(target: LOG, "[{node}] direct TCP stream received ({} bytes, sha={}, camera={})", p.size(), p.short(), if is_camera { "True" } else { "False" });
    hub.submit_clip(p);
    "STREAM-OK".into()
}

fn handle_wake(line: &str, peer: &str, hub: &Hub) -> String {
    let mut parts = line.split_whitespace();
    let _verb = parts.next();
    let Some(node_name) = parts.next() else {
        return "WAKE-FAIL malformed".into();
    };
    if parts.next().is_some() {
        return "WAKE-FAIL malformed".into();
    }
    if RESERVED.contains(&node_name) {
        log::warn!(target: LOG, "wake from {peer} claimed reserved node name {:?}", node_name);
        return "WAKE-FAIL reserved_name".into();
    }
    let Some(node) = hub.node(node_name) else {
        log::debug!(target: LOG, "wake from {peer} for unknown node {:?}", node_name);
        return "WAKE-FAIL unknown".into();
    };
    log::info!(target: LOG, "[{node_name}] wake ping received from {peer}");
    node.wake();
    "WAKE-OK".into()
}

fn handle_push(line: &str, hub: &Hub) -> String {
    let parts: Vec<&str> = line.splitn(5, ' ').collect();
    if parts.len() < 5 || parts[0] != "PUSH" {
        return "PUSH-FAIL malformed".into();
    }
    if RESERVED.contains(&parts[1]) {
        log::warn!(target: LOG, "push claimed reserved node name {:?}", parts[1]);
        return "PUSH-FAIL reserved_name".into();
    }
    match ClipPayload::from_b64(parts[4], parts[2], parts[1]) {
        Ok(p) => {
            let p = p.with_sensitive(parts[3] == "1");
            log::info!(target: LOG, "[{}] manual push ({} chars)", parts[1], p.char_len());
            hub.submit_clip(p);
            "PUSH-OK".into()
        }
        Err(e) => {
            log::error!(target: LOG, "push from {}: undecodable payload: {e}", parts[1]);
            "PUSH-FAIL undecodable".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use copyclip_core::activity::ActivityLog;
    use copyclip_core::dedup::RecentClips;
    use copyclip_core::hub::{HubOptions, HubParts};
    use copyclip_core::model::WriteResult;
    use copyclip_core::node::{ClipboardNode, NodeSink};
    use copyclip_core::outbox::Outbox;
    use copyclip_core::policy::Policy;
    use std::sync::atomic::AtomicUsize;

    struct WakeSpy {
        name: String,
        wakes: AtomicUsize,
    }

    impl ClipboardNode for WakeSpy {
        fn name(&self) -> &str {
            &self.name
        }
        fn subscribe(&self, _sink: Arc<dyn NodeSink>) {}
        fn start(&self) {}
        fn stop(&self) {}
        fn available(&self) -> bool {
            false
        }
        fn write(&self, _payload: &ClipPayload) -> WriteResult {
            WriteResult::Unavailable
        }
        fn wake(&self) {
            self.wakes.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn handle_wake_wakes_matching_node_and_rejects_reserved_or_unknown() {
        let phone = Arc::new(WakeSpy { name: "phone".into(), wakes: AtomicUsize::new(0) });
        let tmp = std::env::temp_dir().join(format!("cc_wake_test_{}.json", std::process::id()));
        let hub = Hub::new(HubParts {
            nodes: vec![phone.clone()],
            domains: vec![],
            policy: Policy::default(),
            outbox: Outbox::open(tmp.clone()),
            dedup: RecentClips::new(90.0),
            baseline: None,
            activity: ActivityLog::new(10, false),
            options: HubOptions::default(),
        });
        assert_eq!(handle_wake("WAKE phone", "192.0.2.1", &hub), "WAKE-OK");
        assert_eq!(phone.wakes.load(Ordering::Relaxed), 1);
        assert_eq!(handle_wake("WAKE laptop", "192.0.2.1", &hub), "WAKE-FAIL reserved_name");
        assert_eq!(handle_wake("WAKE ghost", "192.0.2.1", &hub), "WAKE-FAIL unknown");
        assert_eq!(handle_wake("WAKE phone extra", "192.0.2.1", &hub), "WAKE-FAIL malformed");
        let _ = std::fs::remove_file(tmp);
    }
}
