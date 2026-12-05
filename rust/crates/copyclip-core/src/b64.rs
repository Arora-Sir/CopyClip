//! Base64 the way the Python hub reads and writes it.
//!
//! NOTE: Encoding is standard base64 with padding.
//! NOTE: Decoding follows CPython's binascii.a2b_base64 without strict mode, because devices and the push listener rely on it.
//! NOTE: Non-alphabet ASCII is skipped, padding ends the input once a quantum is complete, and a dangling partial quantum is an error.

use base64::Engine;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum B64Error {
    #[error("string argument should contain only ASCII characters")]
    NonAscii,
    #[error("Invalid base64-encoded string: number of data characters ({0}) cannot be 1 more than a multiple of 4")]
    OneExtra(usize),
    #[error("Incorrect padding")]
    Padding,
}

pub fn encode(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

fn value(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Python `base64.b64decode(text)` with `validate=False`.
pub fn decode_lenient(text: &str) -> Result<Vec<u8>, B64Error> {
    if !text.is_ascii() {
        return Err(B64Error::NonAscii);
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3 + 3);
    let mut quad_pos = 0u8;
    let mut left: u8 = 0;
    let mut pads = 0u8;
    for &c in bytes {
        if c == b'=' {
            if quad_pos >= 2 {
                pads += 1;
                if quad_pos + pads >= 4 {
                    return Ok(out);
                }
            }
            continue;
        }
        let Some(v) = value(c) else { continue };
        pads = 0;
        match quad_pos {
            0 => {
                quad_pos = 1;
                left = v;
            }
            1 => {
                quad_pos = 2;
                out.push((left << 2) | (v >> 4));
                left = v & 0x0f;
            }
            2 => {
                quad_pos = 3;
                out.push((left << 4) | (v >> 2));
                left = v & 0x03;
            }
            _ => {
                quad_pos = 0;
                out.push((left << 6) | v);
                left = 0;
            }
        }
    }
    match quad_pos {
        0 => Ok(out),
        1 => Err(B64Error::OneExtra(out.len() / 3 * 4 + 1)),
        _ => Err(B64Error::Padding),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vectors() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../../tests/vectors/wire.json")).unwrap();
        for case in v["b64_lenient"].as_array().unwrap() {
            let input = case["input"].as_str().unwrap();
            let got = decode_lenient(input);
            if case["ok"].as_bool().unwrap() {
                let want = case["hex"].as_str().unwrap();
                assert_eq!(hex(&got.expect(input)), want, "{input:?}");
            } else {
                assert!(got.is_err(), "{input:?} should fail");
                if case["error"] == "ValueError" {
                    assert_eq!(got.unwrap_err(), B64Error::NonAscii);
                }
            }
        }
    }

    #[test]
    fn round_trip() {
        for data in [&b""[..], b"a", b"ab", b"abc", b"\x00\xff\x10"] {
            assert_eq!(decode_lenient(&encode(data)).unwrap(), data);
        }
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }
}
