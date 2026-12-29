//! Image codec: deterministic PNG encode, DIB to and from pixels, WIC decode for everything else.
//!
//! NOTE: The PNG encoder must be deterministic, because own-write echo suppression compares what we wrote with what we read back.
//! NOTE: Filter 0 on every row and a fixed compression level give identical bytes for identical pixels.

use std::io::Write;

#[derive(Debug, thiserror::Error)]
pub enum ImageError {
    #[error("{0}")]
    Decode(String),
}

/// Raw top-down BGRA pixels, straight alpha, no row padding.
pub struct Bgra {
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(payload);
    let mut h = crc32fast::Hasher::new();
    h.update(tag);
    h.update(payload);
    out.extend_from_slice(&h.finalize().to_be_bytes());
}

/// Encode BGRA as PNG: colour type 6 with alpha, or 2 without.
pub fn png_from_bgra(img: &Bgra, has_alpha: bool) -> Vec<u8> {
    let (w, h) = (img.width as usize, img.height as usize);
    assert_eq!(img.pixels.len(), w * h * 4, "bgra buffer does not match its size");
    let bpp = if has_alpha { 4 } else { 3 };
    let mut raw = Vec::with_capacity(h * (w * bpp + 1));
    for row in img.pixels.chunks_exact(w * 4) {
        raw.push(0);
        for px in row.as_chunks::<4>().0 {
            raw.extend_from_slice(&[px[2], px[1], px[0]]);
            if has_alpha {
                raw.push(px[3]);
            }
        }
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    z.write_all(&raw).expect("in-memory write");
    let idat = z.finish().expect("in-memory write");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&img.width.to_be_bytes());
    ihdr.extend_from_slice(&img.height.to_be_bytes());
    ihdr.extend_from_slice(&[8, if has_alpha { 6 } else { 2 }, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", b"");
    out
}

fn u32_le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn i32_le(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

/// A CF_DIB or CF_DIBV5 blob to PNG. Only 24 and 32 bits per pixel, like the Python version.
pub fn dib_to_png(dib: &[u8]) -> Result<Vec<u8>, ImageError> {
    if dib.len() < 40 {
        return Err(ImageError::Decode("DIB too small to contain BITMAPINFOHEADER".into()));
    }
    let header_size = u32_le(dib, 0) as usize;
    let width = i32_le(dib, 4);
    let height_signed = i32_le(dib, 8);
    let bit_count = u16::from_le_bytes([dib[14], dib[15]]);
    let compression = u32_le(dib, 16);
    let top_down = height_signed < 0;
    let height = height_signed.unsigned_abs() as i64;
    if width <= 0 || height <= 0 {
        return Err(ImageError::Decode(format!("invalid DIB dimensions {width}x{height}")));
    }
    let mut offset = header_size;
    if compression == 3 && header_size == 40 {
        offset += 12;
    } else if compression != 0 && compression != 3 {
        return Err(ImageError::Decode(format!("unsupported DIB compression {compression}")));
    }
    if bit_count != 24 && bit_count != 32 {
        return Err(ImageError::Decode(format!("unsupported DIB bit depth {bit_count} (only 24/32bpp)")));
    }
    let (w, h) = (width as usize, height as usize);
    let bytes_pp = bit_count as usize / 8;
    let stride = (w * bytes_pp).div_ceil(4) * 4;
    let needed = offset + stride * h;
    if dib.len() < needed {
        return Err(ImageError::Decode(format!("DIB truncated: need {needed} bytes, have {}", dib.len())));
    }
    let mut pixels = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let src_row = if top_down { y } else { h - 1 - y };
        let row = &dib[offset + src_row * stride..offset + src_row * stride + w * bytes_pp];
        if bytes_pp == 4 {
            pixels.extend_from_slice(row);
        } else {
            for px in row.as_chunks::<3>().0 {
                pixels.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
    }
    Ok(png_from_bgra(&Bgra { pixels, width: w as u32, height: h as u32 }, bytes_pp == 4))
}

fn flip_rows(img: &Bgra) -> Vec<u8> {
    let stride = img.width as usize * 4;
    let mut out = Vec::with_capacity(img.pixels.len());
    for row in img.pixels.chunks_exact(stride).rev() {
        out.extend_from_slice(row);
    }
    out
}

/// BITMAPV5HEADER plus bottom-up 32-bit BGRA with an explicit alpha mask, for CF_DIBV5.
pub fn bgra_to_dibv5(img: &Bgra) -> Vec<u8> {
    let mut h = Vec::with_capacity(124);
    let le = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
    le(&mut h, 124);
    h.extend_from_slice(&(img.width as i32).to_le_bytes());
    h.extend_from_slice(&(img.height as i32).to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&32u16.to_le_bytes());
    le(&mut h, 3);
    le(&mut h, img.width * img.height * 4);
    for _ in 0..4 {
        le(&mut h, 0);
    }
    for m in [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000] {
        le(&mut h, m);
    }
    le(&mut h, 0x7352_4742);
    for _ in 0..9 {
        le(&mut h, 0);
    }
    for _ in 0..3 {
        le(&mut h, 0);
    }
    le(&mut h, 4);
    for _ in 0..3 {
        le(&mut h, 0);
    }
    debug_assert_eq!(h.len(), 124);
    h.extend_from_slice(&flip_rows(img));
    h
}

/// BITMAPINFOHEADER plus bottom-up 32-bit BGRA, for CF_DIB. Apps that query CF_DIB then paste without a synthesis stall (BUG-017).
pub fn bgra_to_dib(img: &Bgra) -> Vec<u8> {
    let mut h = Vec::with_capacity(40);
    h.extend_from_slice(&40u32.to_le_bytes());
    h.extend_from_slice(&(img.width as i32).to_le_bytes());
    h.extend_from_slice(&(img.height as i32).to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&32u16.to_le_bytes());
    h.extend_from_slice(&0u32.to_le_bytes());
    h.extend_from_slice(&(img.width * img.height * 4).to_le_bytes());
    h.extend_from_slice(&[0u8; 16]);
    h.extend_from_slice(&flip_rows(img));
    h
}

/// Decode any image WIC understands into BGRA. Each calling thread initialises COM once (BUG-004).
#[cfg(windows)]
pub fn decode(data: &[u8]) -> Result<Bgra, ImageError> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;

    thread_local!(static COM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if data.is_empty() {
        return Err(ImageError::Decode("empty input".into()));
    }
    let err = |what: &str, e: windows::core::Error| ImageError::Decode(format!("{what} failed: {e}"));
    unsafe {
        if !COM.get() {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if hr.is_err() && hr != windows::Win32::Foundation::RPC_E_CHANGED_MODE {
                return Err(ImageError::Decode(format!("CoInitializeEx failed: {hr:?}")));
            }
            COM.set(true);
        }
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| err("CoCreateInstance(WICImagingFactory)", e))?;
        let stream = factory.CreateStream().map_err(|e| err("CreateStream", e))?;
        stream.InitializeFromMemory(data).map_err(|e| err("InitializeFromMemory", e))?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .map_err(|e| err("CreateDecoderFromStream (unrecognized or corrupt image format)", e))?;
        let frame = decoder.GetFrame(0).map_err(|e| err("GetFrame", e))?;
        let conv = factory.CreateFormatConverter().map_err(|e| err("CreateFormatConverter", e))?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)
            .map_err(|e| err("FormatConverter.Initialize", e))?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h).map_err(|e| err("GetSize", e))?;
        if w == 0 || h == 0 {
            return Err(ImageError::Decode("decoded image has zero dimensions".into()));
        }
        let mut pixels = vec![0u8; w as usize * h as usize * 4];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut pixels).map_err(|e| err("CopyPixels", e))?;
        Ok(Bgra { pixels, width: w, height: h })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Bgra {
        let (w, h) = (7u32, 5u32);
        let pixels = (0..w * h).flat_map(|i| [(i * 3) as u8, (i * 5) as u8, (i * 7) as u8, if i % 2 == 0 { 255 } else { 128 }]).collect();
        Bgra { pixels, width: w, height: h }
    }

    #[test]
    fn png_is_deterministic() {
        assert_eq!(png_from_bgra(&sample(), true), png_from_bgra(&sample(), true));
    }

    #[test]
    fn dib_round_trips_through_png_and_wic() {
        let img = sample();
        let png = dib_to_png(&bgra_to_dibv5(&img)).unwrap();
        let back = decode(&png).unwrap();
        assert_eq!((back.width, back.height), (7, 5));
        assert_eq!(back.pixels, img.pixels);
        let png2 = dib_to_png(&bgra_to_dib(&img)).unwrap();
        assert_eq!(png, png2);
    }

    #[test]
    fn bad_dibs_are_errors() {
        assert!(dib_to_png(&[0u8; 10]).is_err());
        let mut d = bgra_to_dib(&sample());
        d[14] = 8;
        assert!(dib_to_png(&d).is_err());
        assert!(decode(b"not an image").is_err());
    }
}
