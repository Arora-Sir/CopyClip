//! Value objects shared across CopyClip: a clip, a change announcement, and the outcome of a write.
//!
//! NOTE: A clip is bytes plus a MIME type. Text is `text/plain` holding UTF-8.
//! NOTE: Identity is SHA-256 of the bytes alone, so ClipBridge computes the same value on the device without agreeing on a composite scheme.

use std::sync::{Arc, OnceLock};

use sha2::{Digest, Sha256};

use crate::b64;

pub const TEXT_MIMES: [&str; 2] = ["text/plain", "text/html"];
pub const IMAGE_MIMES: [&str; 7] =
    ["image/png", "image/jpeg", "image/gif", "image/bmp", "image/webp", "image/heic", "image/heif"];

pub fn is_text_mime(mime: &str) -> bool {
    TEXT_MIMES.contains(&mime)
}

pub fn is_image_mime(mime: &str) -> bool {
    IMAGE_MIMES.contains(&mime)
}

pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut s = String::with_capacity(64);
    for b in digest {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// One clipboard item as it travels between nodes. Cheap to clone: the bytes are shared.
#[derive(Clone)]
pub struct ClipPayload {
    pub mime: String,
    pub data: Arc<[u8]>,
    /// Node name this clip was first observed on.
    pub origin: String,
    pub ts: f64,
    pub sensitive: bool,
    pub is_camera: bool,
    sha: Arc<OnceLock<String>>,
}

impl ClipPayload {
    pub fn new(mime: impl Into<String>, data: impl Into<Arc<[u8]>>, origin: impl Into<String>) -> Self {
        Self {
            mime: mime.into(),
            data: data.into(),
            origin: origin.into(),
            ts: now(),
            sensitive: false,
            is_camera: false,
            sha: Arc::new(OnceLock::new()),
        }
    }

    pub fn from_text(text: &str, origin: &str) -> Self {
        Self::new("text/plain", text.as_bytes().to_vec(), origin)
    }

    pub fn from_b64(b64_text: &str, mime: &str, origin: &str) -> Result<Self, b64::B64Error> {
        Ok(Self::new(mime, b64::decode_lenient(b64_text)?, origin))
    }

    pub fn with_sensitive(mut self, sensitive: bool) -> Self {
        self.sensitive = sensitive;
        self
    }

    pub fn with_camera(mut self, is_camera: bool) -> Self {
        self.is_camera = is_camera;
        self
    }

    pub fn with_ts(mut self, ts: f64) -> Self {
        self.ts = ts;
        self
    }

    pub fn sha256(&self) -> &str {
        self.sha.get_or_init(|| sha256_hex(&self.data))
    }

    pub fn short(&self) -> &str {
        &self.sha256()[..12]
    }

    pub fn is_text(&self) -> bool {
        is_text_mime(&self.mime)
    }

    pub fn is_image(&self) -> bool {
        is_image_mime(&self.mime)
    }

    /// The text, decoded with replacement, or None for anything that is not text.
    pub fn text(&self) -> Option<String> {
        self.is_text().then(|| String::from_utf8_lossy(&self.data).into_owned())
    }

    pub fn size(&self) -> usize {
        self.data.len()
    }

    /// Code points for text, bytes otherwise. Used for size policy.
    pub fn char_len(&self) -> usize {
        match self.text() {
            Some(t) => t.chars().count(),
            None => self.data.len(),
        }
    }

    pub fn to_b64(&self) -> String {
        b64::encode(&self.data)
    }
}

impl std::fmt::Debug for ClipPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ClipPayload({}, {}B, from={}, sha={})", self.mime, self.size(), self.origin, self.short())
    }
}

/// A change announcement without the body.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipDescriptor {
    pub node: String,
    pub mime: String,
    pub sha256: String,
    pub ts: i64,
    pub sensitive: bool,
    pub char_len: i64,
}

impl ClipDescriptor {
    pub fn short(&self) -> &str {
        &self.sha256[..self.sha256.len().min(12)]
    }

    pub fn is_image(&self) -> bool {
        is_image_mime(&self.mime)
    }
}

/// Outcome of writing a payload to a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteResult {
    /// Applied.
    Ok,
    /// Reachable but locked. The device replays it on unlock.
    Deferred,
    /// Not connected. The caller uses the outbox.
    Unavailable,
    /// A real error.
    Failed,
    /// Policy or format said no.
    Rejected,
}

impl WriteResult {
    pub fn as_str(self) -> &'static str {
        match self {
            WriteResult::Ok => "ok",
            WriteResult::Deferred => "deferred",
            WriteResult::Unavailable => "unavail",
            WriteResult::Failed => "failed",
            WriteResult::Rejected => "rejected",
        }
    }

    /// The word the activity log uses for a target.
    pub fn trace_status(self) -> &'static str {
        match self {
            WriteResult::Ok => "delivered",
            WriteResult::Deferred => "deferred",
            WriteResult::Unavailable | WriteResult::Failed => "queued",
            WriteResult::Rejected => "rejected",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_vectors() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../../tests/vectors/identity.json")).unwrap();
        for case in v["text"].as_array().unwrap() {
            let p = ClipPayload::from_text(case["text"].as_str().unwrap(), "laptop");
            assert_eq!(p.sha256(), case["sha256"].as_str().unwrap());
            assert_eq!(p.short(), case["short"].as_str().unwrap());
            assert_eq!(p.char_len() as u64, case["char_len"].as_u64().unwrap());
            assert_eq!(p.size() as u64, case["size"].as_u64().unwrap());
        }
        for case in v["binary"].as_array().unwrap() {
            let hex = case["hex"].as_str().unwrap();
            let data: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
            let p = ClipPayload::new(case["mime"].as_str().unwrap(), data, "laptop");
            assert_eq!(p.sha256(), case["sha256"].as_str().unwrap());
            assert_eq!(p.char_len() as u64, case["char_len"].as_u64().unwrap());
        }
    }
}
