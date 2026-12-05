//! Image dimensions and capture metadata from the file header. No decoding.

const SOF: [u8; 13] = [0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF];

/// (width, height) for PNG and JPEG, or None when the header is unknown or damaged.
pub fn dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() >= 24 && data[..8] == *b"\x89PNG\r\n\x1a\n" && data[12..16] == *b"IHDR" {
        let w = u32::from_be_bytes(data[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(data[20..24].try_into().ok()?);
        return (w != 0 && h != 0).then_some((w, h));
    }
    if data.len() >= 2 && data[0] == 0xFF && data[1] == 0xD8 {
        let n = data.len();
        let mut i = 2usize;
        while i + 4 <= n {
            if data[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = data[i + 1];
            if marker == 0xFF {
                i += 1;
                continue;
            }
            if marker == 0x01 || marker == 0xD8 || (0xD0..=0xD7).contains(&marker) {
                i += 2;
                continue;
            }
            if SOF.contains(&marker) {
                let seg = data.get(i + 5..i + 9)?;
                let h = u16::from_be_bytes([seg[0], seg[1]]) as u32;
                let w = u16::from_be_bytes([seg[2], seg[3]]) as u32;
                return (w != 0 && h != 0).then_some((w, h));
            }
            if marker == 0xDA {
                return None;
            }
            let len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
            i += 2 + len;
        }
    }
    None
}

/// True when the file carries capture metadata: a JPEG Exif block or a PNG eXIf chunk in the first 4 KiB.
pub fn has_exif(data: &[u8]) -> bool {
    let head = &data[..data.len().min(4096)];
    let contains = |needle: &[u8]| head.windows(needle.len()).any(|w| w == needle);
    if data.len() >= 2 && data[0] == 0xFF && data[1] == 0xD8 {
        return contains(b"Exif");
    }
    if data.len() >= 4 && &data[1..4] == b"PNG" {
        return contains(b"eXIf");
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_and_jpeg_headers() {
        let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
        png.extend_from_slice(&1080u32.to_be_bytes());
        png.extend_from_slice(&2340u32.to_be_bytes());
        assert_eq!(dimensions(&png), Some((1080, 2340)));
        let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x10, 0x00, 0x20];
        assert_eq!(dimensions(&jpeg), Some((32, 16)));
        assert_eq!(dimensions(b"nope"), None);
        assert!(!has_exif(&png));
    }
}
