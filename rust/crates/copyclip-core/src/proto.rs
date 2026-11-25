//! Wire protocol: HMAC framing, the mutual handshake and the ClipBridge line grammar.
//!
//! NOTE: The byte-level contract is docs/rust/PROTOCOL.md. Vectors in tests/vectors/framing.json and wire.json pin it.
//! NOTE: The shared key is the text of copyclip.key used as raw bytes, never hex-decoded.

use std::io::{BufRead, Write};

use hmac::{Hmac, Mac};
use sha2::Sha256;

use crate::b64;
use crate::model::{ClipDescriptor, ClipPayload};

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("malformed frame")]
    Malformed,
    #[error("bad sequence number")]
    BadSeq,
    #[error("replay or reorder: seq {0} <= {1}")]
    Replay(u64, u64),
    #[error("bad MAC")]
    BadMac,
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn hmac_hex(key: &[u8], msg: &[u8]) -> String {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC takes any key length");
    mac.update(msg);
    hex(&mac.finalize().into_bytes())
}

/// Constant-time equality of two byte strings of possibly different lengths.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() ^ b.len()) as u8 | ((a.len() ^ b.len()) >> 8) as u8;
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= x ^ y;
    }
    diff == 0 && a.len() == b.len()
}

/// 16 random bytes as 32 lower-case hex characters.
pub fn new_nonce() -> String {
    let mut buf = [0u8; 16];
    getrandom::getrandom(&mut buf).expect("OS random source");
    hex(&buf)
}

/// 32 random bytes as 64 hex characters, the format of copyclip.key.
pub fn new_key_hex() -> String {
    let mut buf = [0u8; 32];
    getrandom::getrandom(&mut buf).expect("OS random source");
    hex(&buf)
}

/// Python `secrets.token_urlsafe(24)`: 24 random bytes, URL-safe base64 without padding.
pub fn new_token() -> String {
    use base64::Engine;
    let mut buf = [0u8; 24];
    getrandom::getrandom(&mut buf).expect("OS random source");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf)
}

fn mac(key: &[u8], seq: u64, payload: &str) -> String {
    hmac_hex(key, format!("{seq}:{payload}").as_bytes())
}

pub fn seal(key: &[u8], seq: u64, payload: &str) -> String {
    format!("{seq} {} {payload}", mac(key, seq, payload))
}

/// Verify and unwrap one frame. `last_seq` is the last accepted sequence on this connection.
pub fn open_frame(key: &[u8], raw: &str, last_seq: u64) -> Result<(u64, String), AuthError> {
    let mut parts = raw.splitn(3, ' ');
    let seq_s = parts.next().ok_or(AuthError::Malformed)?;
    let mac_s = parts.next().ok_or(AuthError::Malformed)?;
    let payload = parts.next().unwrap_or("");
    if seq_s.is_empty() || !seq_s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AuthError::BadSeq);
    }
    let seq: u64 = seq_s.parse().map_err(|_| AuthError::BadSeq)?;
    if seq <= last_seq {
        return Err(AuthError::Replay(seq, last_seq));
    }
    if !ct_eq(mac_s.as_bytes(), mac(key, seq, payload).as_bytes()) {
        return Err(AuthError::BadMac);
    }
    Ok((seq, payload.to_string()))
}

pub fn challenge_response(key: &[u8], nonce: &str) -> String {
    hmac_hex(key, nonce.as_bytes())
}

pub fn verify_challenge(key: &[u8], nonce: &str, response: &str) -> bool {
    ct_eq(response.as_bytes(), challenge_response(key, nonce).as_bytes())
}

// ------------------------------------------------------------------ handshake over a stream

#[derive(Debug, thiserror::Error)]
pub enum HandshakeError {
    #[error("bad handshake greeting: {0:?}")]
    BadGreeting(String),
    #[error("authentication rejected: {0:?}")]
    Rejected(String),
    #[error("server failed our challenge; wrong key or impostor")]
    ServerFailedChallenge,
    #[error("peer sent no CHALLENGE after AUTH-OK")]
    NoChallenge,
    #[error("bad AUTH from peer")]
    BadAuth,
    #[error("line longer than {0} bytes")]
    LineTooLong(usize),
    #[error("connection closed")]
    Closed,
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
}

/// Reads one line up to `limit` bytes, without the line ending, decoded with replacement. None at EOF.
pub fn read_line_limited<R: BufRead>(r: &mut R, limit: usize) -> Result<Option<String>, HandshakeError> {
    let mut buf = Vec::new();
    loop {
        let available = r.fill_buf()?;
        if available.is_empty() {
            return Ok(if buf.is_empty() { None } else { Some(decode_line(&buf)) });
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            buf.extend_from_slice(&available[..pos]);
            r.consume(pos + 1);
            if buf.len() > limit {
                return Err(HandshakeError::LineTooLong(limit));
            }
            return Ok(Some(decode_line(&buf)));
        }
        let n = available.len();
        buf.extend_from_slice(available);
        r.consume(n);
        if buf.len() > limit {
            return Err(HandshakeError::LineTooLong(limit));
        }
    }
}

fn decode_line(buf: &[u8]) -> String {
    let s = String::from_utf8_lossy(buf);
    s.trim_end_matches(['\r', '\n']).to_string()
}

/// The dialer's side: answer HELLO, then make the server prove the key. Nothing else is sent before it does.
pub fn client_handshake<R: BufRead, W: Write>(r: &mut R, w: &mut W, key: &[u8]) -> Result<(), HandshakeError> {
    let hello = read_line_limited(r, 256)?.ok_or(HandshakeError::Closed)?;
    let hello = hello.trim();
    let nonce = hello.strip_prefix("HELLO ").ok_or_else(|| HandshakeError::BadGreeting(hello.to_string()))?;
    w.write_all(format!("AUTH {}\n", challenge_response(key, nonce)).as_bytes())?;
    w.flush()?;
    let reply = read_line_limited(r, 256)?.ok_or(HandshakeError::Closed)?;
    if reply.trim() != "AUTH-OK" {
        return Err(HandshakeError::Rejected(reply.trim().to_string()));
    }
    let mine = new_nonce();
    w.write_all(format!("CHALLENGE {mine}\n").as_bytes())?;
    w.flush()?;
    let resp = read_line_limited(r, 256)?.ok_or(HandshakeError::Closed)?;
    let resp = resp.trim();
    match resp.strip_prefix("RESPONSE ") {
        Some(answer) if verify_challenge(key, &mine, answer) => Ok(()),
        _ => Err(HandshakeError::ServerFailedChallenge),
    }
}

/// The server's side: send HELLO, check AUTH, then answer the dialer's CHALLENGE (BUG-026).
pub fn server_handshake<R: BufRead, W: Write>(r: &mut R, w: &mut W, key: &[u8]) -> Result<(), HandshakeError> {
    let nonce = new_nonce();
    w.write_all(format!("HELLO {nonce}\n").as_bytes())?;
    w.flush()?;
    let auth = match read_line_limited(r, 256) {
        Ok(Some(line)) => line,
        Ok(None) => return Err(HandshakeError::Closed),
        Err(HandshakeError::LineTooLong(n)) => {
            let _ = w.write_all(b"AUTH-FAIL\n");
            return Err(HandshakeError::LineTooLong(n));
        }
        Err(e) => return Err(e),
    };
    let expected = format!("AUTH {}", challenge_response(key, &nonce));
    if !ct_eq(auth.trim().as_bytes(), expected.as_bytes()) {
        let _ = w.write_all(b"AUTH-FAIL\n");
        let _ = w.flush();
        return Err(HandshakeError::BadAuth);
    }
    w.write_all(b"AUTH-OK\n")?;
    w.flush()?;
    let chall = read_line_limited(r, 256)?.ok_or(HandshakeError::Closed)?;
    let their = chall.trim().strip_prefix("CHALLENGE ").ok_or(HandshakeError::NoChallenge)?.to_string();
    w.write_all(format!("RESPONSE {}\n", challenge_response(key, &their)).as_bytes())?;
    w.flush()?;
    Ok(())
}

// ------------------------------------------------------------------ ClipBridge lines

/// One line from ClipBridge, parsed the way AndroidNode._handle does.
#[derive(Debug, Clone, PartialEq)]
pub enum DeviceLine {
    Clip { mime: String, sensitive: bool, b64: String },
    Desc { mime: String, sensitive: bool, ts: i64, sha256: String, char_len: i64 },
    ClipBegin { id: String, mime: String, sensitive: bool, sha256: String, size: i64, nchunks: i64 },
    ClipChunk { id: String, idx: String, b64: String },
    Stamp(String),
    Lock(bool),
    Defer(String),
    Skip(String),
    Err(String),
    Ack(String),
    StreamPort(Option<u16>),
    Quiet(String),
    Malformed(&'static str),
    Unknown(String),
}

impl DeviceLine {
    pub fn parse(line: &str) -> DeviceLine {
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        match verb {
            "CLIP" => {
                let parts: Vec<&str> = line.splitn(4, ' ').collect();
                if parts.len() < 4 {
                    return DeviceLine::Malformed("CLIP");
                }
                DeviceLine::Clip { mime: parts[1].into(), sensitive: parts[2] == "1", b64: parts[3].into() }
            }
            "DESC" => {
                let parts: Vec<&str> = line.split(' ').collect();
                if parts.len() < 5 {
                    return DeviceLine::Malformed("DESC");
                }
                let ts = py_int(parts[3]);
                let char_len = if parts.len() > 5 { py_int(parts[5]) } else { Some(0) };
                match (ts, char_len) {
                    (Some(ts), Some(char_len)) => DeviceLine::Desc {
                        mime: parts[1].into(),
                        sensitive: parts[2] == "1",
                        ts,
                        sha256: parts[4].into(),
                        char_len,
                    },
                    _ => DeviceLine::Malformed("DESC unparseable"),
                }
            }
            "CLIPB" => {
                let parts: Vec<&str> = line.split(' ').collect();
                if parts.len() < 7 {
                    return DeviceLine::Malformed("CLIPB");
                }
                match (py_int(parts[5]), py_int(parts[6])) {
                    (Some(size), Some(nchunks)) => DeviceLine::ClipBegin {
                        id: parts[1].into(),
                        mime: parts[2].into(),
                        sensitive: parts[3] == "1",
                        sha256: parts[4].into(),
                        size,
                        nchunks,
                    },
                    _ => DeviceLine::Malformed("CLIPB unparseable"),
                }
            }
            "CLIPC" => {
                let parts: Vec<&str> = line.splitn(4, ' ').collect();
                if parts.len() < 4 {
                    return DeviceLine::Malformed("CLIPC");
                }
                DeviceLine::ClipChunk { id: parts[1].into(), idx: parts[2].into(), b64: parts[3].into() }
            }
            "STAMP" => DeviceLine::Stamp(rest.trim().into()),
            "LOCK" => DeviceLine::Lock(rest.trim() == "1"),
            "DEFER" => DeviceLine::Defer(rest.trim().into()),
            "SKIP" => DeviceLine::Skip(rest.trim().into()),
            "ERR" => DeviceLine::Err(rest.trim().into()),
            "ACK" => DeviceLine::Ack(rest.trim().into()),
            "STREAM-PORT" => DeviceLine::StreamPort(py_int(rest.trim()).and_then(|p| u16::try_from(p).ok())),
            "PONG" | "READY" | "CONF-ACK" => DeviceLine::Quiet(line.into()),
            _ => DeviceLine::Unknown(line.into()),
        }
    }
}

/// Python `int(text)` for the decimal forms a device can send: optional sign, ASCII digits, surrounding spaces.
pub fn py_int(text: &str) -> Option<i64> {
    let t = text.trim();
    let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse::<i64>().ok()
}

/// Build the outbound text line for a write: `SET` or `SETS` plus base64.
pub fn set_line(p: &ClipPayload) -> String {
    format!("{} {}", if p.sensitive { "SETS" } else { "SET" }, p.to_b64())
}

pub fn descriptor_from(node: &str, line: &DeviceLine) -> Option<ClipDescriptor> {
    if let DeviceLine::Desc { mime, sensitive, ts, sha256, char_len } = line {
        Some(ClipDescriptor {
            node: node.into(),
            mime: mime.clone(),
            sha256: sha256.clone(),
            ts: *ts,
            sensitive: *sensitive,
            char_len: *char_len,
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vectors(name: &str) -> serde_json::Value {
        let text = match name {
            "framing" => include_str!("../../../../tests/vectors/framing.json"),
            _ => include_str!("../../../../tests/vectors/wire.json"),
        };
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn framing_vectors() {
        let v = vectors("framing");
        let key = v["key_text"].as_str().unwrap().as_bytes().to_vec();
        for case in v["seal"].as_array().unwrap() {
            let seq = case["seq"].as_u64().unwrap();
            assert_eq!(seal(&key, seq, case["payload"].as_str().unwrap()), case["frame"].as_str().unwrap());
        }
        for case in v["open"].as_array().unwrap() {
            let raw = case["raw"].as_str().unwrap();
            let got = open_frame(&key, raw, case["last_seq"].as_u64().unwrap());
            if case["ok"].as_bool().unwrap() {
                let (seq, payload) = got.unwrap_or_else(|e| panic!("{raw:?}: {e}"));
                assert_eq!(seq, case["seq"].as_u64().unwrap());
                assert_eq!(payload, case["payload"].as_str().unwrap());
            } else {
                assert!(got.is_err(), "{} should fail: {raw:?}", case["note"]);
            }
        }
        for case in v["challenge"].as_array().unwrap() {
            let nonce = case["nonce"].as_str().unwrap();
            let resp = case["response"].as_str().unwrap();
            assert_eq!(challenge_response(&key, nonce), resp);
            assert!(verify_challenge(&key, nonce, resp));
            assert!(!verify_challenge(b"zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz", nonce, resp));
        }
    }

    #[test]
    fn wire_vectors() {
        let v = vectors("wire");
        for case in v["outbound_text"].as_array().unwrap() {
            let p = ClipPayload::from_text(case["text"].as_str().unwrap(), "laptop")
                .with_sensitive(case["sensitive"].as_bool().unwrap());
            assert_eq!(set_line(&p), case["line"].as_str().unwrap());
        }
        for case in v["inbound"].as_array().unwrap() {
            let line = case["line"].as_str().unwrap();
            let parsed = DeviceLine::parse(line);
            let clip = match &parsed {
                DeviceLine::Clip { mime, sensitive, b64 } => {
                    ClipPayload::from_b64(b64, mime, "phone").ok().map(|p| p.with_sensitive(*sensitive))
                }
                _ => None,
            };
            match (&case["clip"], clip) {
                (serde_json::Value::Null, None) => {}
                (want, Some(p)) if !want.is_null() => {
                    assert_eq!(p.mime, want["mime"].as_str().unwrap(), "{line}");
                    assert_eq!(p.sensitive, want["sensitive"].as_bool().unwrap(), "{line}");
                    assert_eq!(p.sha256(), want["sha256"].as_str().unwrap(), "{line}");
                }
                (want, got) => panic!("{line}: want {want}, got {got:?}"),
            }
            let desc = descriptor_from("phone", &parsed);
            match (&case["desc"], desc) {
                (serde_json::Value::Null, None) => {}
                (want, Some(d)) if !want.is_null() => {
                    assert_eq!(d.mime, want["mime"].as_str().unwrap());
                    assert_eq!(d.ts, want["ts"].as_i64().unwrap());
                    assert_eq!(d.sha256, want["sha256"].as_str().unwrap());
                    assert_eq!(d.char_len, want["char_len"].as_i64().unwrap());
                    assert_eq!(d.sensitive, want["sensitive"].as_bool().unwrap());
                }
                (want, got) => panic!("{line}: want desc {want}, got {got:?}"),
            }
        }
    }

    #[test]
    fn handshake_both_ways_over_memory() {
        use std::io::BufReader;
        use std::net::{TcpListener, TcpStream};
        let key = b"kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk".to_vec();
        let srv = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = srv.local_addr().unwrap().port();
        let k2 = key.clone();
        let t = std::thread::spawn(move || {
            let (s, _) = srv.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut w = s;
            server_handshake(&mut r, &mut w, &k2).is_ok()
        });
        let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut w = s;
        client_handshake(&mut r, &mut w, &key).unwrap();
        assert!(t.join().unwrap());
    }

    #[test]
    fn token_and_nonce_shapes() {
        assert_eq!(new_nonce().len(), 32);
        assert_eq!(new_token().len(), 32);
        assert_eq!(new_key_hex().len(), 64);
        assert_ne!(new_nonce(), new_nonce());
    }
}
