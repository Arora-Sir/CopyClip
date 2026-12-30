//! The Windows clipboard: read, write, clear and change notification.
//!
//! NOTE: OpenClipboard fails whenever another app holds the lock, so every open retries 12 times (BUG-002).
//! NOTE: A write retries the whole open, empty, set, close sequence on errors 0, 5 and 1418, because EmptyClipboard can fail after a good open.
//! NOTE: A NULL handle for a listed format right after a write is retried 4 times 30 ms apart (measured 2026-11-18).

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use windows_sys::Win32::Foundation::{GetLastError, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::image::{self, Bgra};
use crate::wide;

const LOG: &str = "copyclip.win";
pub const CF_UNICODETEXT: u32 = 13;
pub const CF_DIB: u32 = 8;
pub const CF_DIBV5: u32 = 17;
const WM_CLIPBOARDUPDATE: u32 = 0x031D;
const TRANSIENT: [u32; 3] = [0, 5, 1418];

#[derive(Debug, thiserror::Error)]
pub enum ClipError {
    #[error("OpenClipboard failed after {0} attempts (err={1})")]
    Busy(u32, u32),
    #[error("{0} failed (err={1})")]
    Os(&'static str, u32),
    #[error("{0}")]
    Image(#[from] image::ImageError),
    #[error("clipboard write failed after {0} attempts: {1}")]
    GaveUp(u32, String),
}

impl ClipError {
    fn transient(&self) -> bool {
        match self {
            ClipError::Busy(..) => true,
            ClipError::Os(_, e) => TRANSIENT.contains(e),
            _ => false,
        }
    }
}

/// Serialises every open inside this process. No path opens twice, so it need not be re-entrant.
fn access() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

/// The watcher's window, used as the clipboard owner once it exists.
static OWNER: AtomicIsize = AtomicIsize::new(0);

struct Formats {
    png: u32,
    jfif: u32,
    gif: u32,
    no_history: u32,
    no_cloud: u32,
}

fn formats() -> &'static Formats {
    static F: OnceLock<Formats> = OnceLock::new();
    F.get_or_init(|| unsafe {
        let reg = |n: &str| RegisterClipboardFormatW(wide(n).as_ptr());
        Formats {
            png: reg("PNG"),
            jfif: reg("JFIF"),
            gif: reg("GIF"),
            no_history: reg("CanIncludeInClipboardHistory"),
            no_cloud: reg("CanUploadToCloudClipboard"),
        }
    })
}

fn mime_format(mime: &str) -> Option<u32> {
    let f = formats();
    match mime {
        "image/png" => Some(f.png),
        "image/jpeg" => Some(f.jfif),
        "image/gif" => Some(f.gif),
        _ => None,
    }
}

struct Opened<'a> {
    _guard: MutexGuard<'a, ()>,
}

impl Drop for Opened<'_> {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

fn open() -> Result<Opened<'static>, ClipError> {
    let guard = access().lock().unwrap_or_else(|e| e.into_inner());
    let attempts = 12u32;
    for i in 0..attempts {
        if unsafe { OpenClipboard(OWNER.load(Ordering::Relaxed) as HWND) } != 0 {
            return Ok(Opened { _guard: guard });
        }
        std::thread::sleep(Duration::from_secs_f64(0.02 * (1.0 + i as f64 * 0.5)));
    }
    Err(ClipError::Busy(attempts, unsafe { GetLastError() }))
}

/// One try at opening the clipboard, without the waits of a real read or write. It failed for twenty minutes with the PC locked (BUG-035).
pub fn can_open() -> bool {
    let _guard = access().lock().unwrap_or_else(|e| e.into_inner());
    let opened = unsafe { OpenClipboard(OWNER.load(Ordering::Relaxed) as HWND) } != 0;
    if opened {
        unsafe { CloseClipboard() };
    }
    opened
}

pub fn sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

unsafe fn read_global(fmt: u32) -> Option<Vec<u8>> {
    let h = GetClipboardData(fmt);
    if h.is_null() {
        return None;
    }
    let ptr = GlobalLock(h as HGLOBAL);
    if ptr.is_null() {
        return None;
    }
    let size = GlobalSize(h as HGLOBAL);
    let out = (size > 0).then(|| std::slice::from_raw_parts(ptr as *const u8, size).to_vec());
    GlobalUnlock(h as HGLOBAL);
    out
}

/// Current text, or None when the clipboard holds no text.
pub fn read_text() -> Result<Option<String>, ClipError> {
    for attempt in 0..=4 {
        {
            let _o = open()?;
            unsafe {
                if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
                    return Ok(None);
                }
                let h = GetClipboardData(CF_UNICODETEXT);
                if !h.is_null() {
                    let ptr = GlobalLock(h as HGLOBAL);
                    if ptr.is_null() {
                        return Ok(None);
                    }
                    let size = GlobalSize(h as HGLOBAL);
                    let units = std::slice::from_raw_parts(ptr as *const u16, size / 2);
                    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
                    let mut text = String::from_utf16_lossy(&units[..end]);
                    if end == units.len() && size % 2 == 1 {
                        text.push('\u{fffd}');
                    }
                    GlobalUnlock(h as HGLOBAL);
                    return Ok(Some(text));
                }
            }
        }
        if attempt < 4 {
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    Ok(None)
}

/// Current image as (bytes, mime): original PNG, JFIF or GIF bytes first, else a DIB converted to PNG.
pub fn read_image() -> Result<Option<(Vec<u8>, String)>, ClipError> {
    let _o = open()?;
    let f = formats();
    unsafe {
        for (fmt, mime) in [(f.png, "image/png"), (f.jfif, "image/jpeg"), (f.gif, "image/gif")] {
            if fmt != 0 && IsClipboardFormatAvailable(fmt) != 0 {
                if let Some(data) = read_global(fmt) {
                    return Ok(Some((data, mime.into())));
                }
            }
        }
        for fmt in [CF_DIBV5, CF_DIB] {
            if IsClipboardFormatAvailable(fmt) != 0 {
                if let Some(dib) = read_global(fmt) {
                    match image::dib_to_png(&dib) {
                        Ok(png) => return Ok(Some((png, "image/png".into()))),
                        Err(e) => log::warn!(target: LOG, "{} present but unreadable: {e}", if fmt == CF_DIBV5 { "CF_DIBV5" } else { "CF_DIB" }),
                    }
                }
            }
        }
    }
    Ok(None)
}

unsafe fn global_from(data: &[u8]) -> Result<HANDLE, ClipError> {
    let h = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1));
    if h.is_null() {
        return Err(ClipError::Os("GlobalAlloc", GetLastError()));
    }
    let ptr = GlobalLock(h);
    if ptr.is_null() {
        GlobalFree(h);
        return Err(ClipError::Os("GlobalLock", GetLastError()));
    }
    std::ptr::copy_nonoverlapping(data.as_ptr(), ptr as *mut u8, data.len());
    GlobalUnlock(h);
    Ok(h as HANDLE)
}

fn write_once(items: &[(u32, Vec<u8>)]) -> Result<(), ClipError> {
    let _o = open()?;
    unsafe {
        if EmptyClipboard() == 0 {
            return Err(ClipError::Os("EmptyClipboard", GetLastError()));
        }
        for (fmt, data) in items {
            let h = global_from(data)?;
            if SetClipboardData(*fmt, h).is_null() {
                let err = GetLastError();
                GlobalFree(h as HGLOBAL);
                return Err(ClipError::Os("SetClipboardData", err));
            }
        }
    }
    Ok(())
}

fn write_retrying(items: &[(u32, Vec<u8>)], attempts: u32) -> Result<(), ClipError> {
    let mut last = String::new();
    for i in 0..attempts {
        match write_once(items) {
            Ok(()) => return Ok(()),
            Err(e) if e.transient() => {
                log::warn!(target: LOG, "clipboard write attempt {}/{attempts} failed ({e}); retrying", i + 1);
                last = e.to_string();
                std::thread::sleep(Duration::from_secs_f64(0.05 * (i + 1) as f64));
            }
            Err(e) => return Err(e),
        }
    }
    Err(ClipError::GaveUp(attempts, last))
}

fn utf16z(text: &str) -> Vec<u8> {
    text.encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect()
}

pub fn write_text(text: &str) -> Result<(), ClipError> {
    write_retrying(&[(CF_UNICODETEXT, utf16z(text))], 4)
}

/// Sensitive text: kept out of Win+V history and the cloud clipboard.
pub fn write_text_sensitive(text: &str) -> Result<(), ClipError> {
    let f = formats();
    let zero = 0u32.to_le_bytes().to_vec();
    write_retrying(&[(CF_UNICODETEXT, utf16z(text)), (f.no_history, zero.clone()), (f.no_cloud, zero)], 4)
}

/// Empty the clipboard without setting any format, so Win+V gets no blank tile. Returns the new sequence number.
pub fn clear() -> Result<u32, ClipError> {
    let mut last = String::new();
    for i in 0..4u32 {
        let r = (|| {
            let _o = open()?;
            if unsafe { EmptyClipboard() } == 0 {
                return Err(ClipError::Os("EmptyClipboard", unsafe { GetLastError() }));
            }
            Ok(())
        })();
        match r {
            Ok(()) => return Ok(sequence_number()),
            Err(e) if e.transient() => {
                log::warn!(target: LOG, "clear_clipboard attempt {}/4 failed ({e}); retrying", i + 1);
                last = e.to_string();
                std::thread::sleep(Duration::from_secs_f64(0.05 * (i + 1) as f64));
            }
            Err(e) => return Err(e),
        }
    }
    Err(ClipError::GaveUp(4, last))
}

/// An image as CF_DIBV5 and CF_DIB, plus the original bytes under PNG, JFIF or GIF.
pub fn write_image(data: &[u8], mime: &str, exclude_from_history: bool) -> Result<(), ClipError> {
    let img: Bgra = image::decode(data)?;
    let mut items = vec![(CF_DIBV5, image::bgra_to_dibv5(&img)), (CF_DIB, image::bgra_to_dib(&img))];
    if let Some(fmt) = mime_format(mime) {
        items.push((fmt, data.to_vec()));
    }
    if exclude_from_history {
        items.push((formats().no_history, 0u32.to_le_bytes().to_vec()));
    }
    write_retrying(&items, 4)
}

// ------------------------------------------------------------------ watcher

type Callback = Arc<dyn Fn() + Send + Sync>;

fn callback_slot() -> &'static Mutex<Option<Callback>> {
    static C: OnceLock<Mutex<Option<Callback>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}

static LAST_SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn fire() {
    let cb = callback_slot().lock().unwrap().clone();
    if let Some(cb) = cb {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cb())).is_err() {
            log::error!(target: LOG, "clipboard callback failed");
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CLIPBOARDUPDATE => {
            LAST_SEQ.store(sequence_number(), Ordering::Relaxed);
            fire();
            0
        }
        WM_TIMER => {
            let cur = sequence_number();
            if cur != LAST_SEQ.swap(cur, Ordering::Relaxed) {
                fire();
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Calls `on_change` whenever the clipboard changes. Event driven, with a 1 s sequence-number watchdog and a 0.15 s poller as fallback.
pub struct Watcher {
    hwnd: Arc<AtomicIsize>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl Watcher {
    pub fn start(on_change: impl Fn() + Send + Sync + 'static) -> Watcher {
        *callback_slot().lock().unwrap() = Some(Arc::new(on_change));
        let hwnd_slot = Arc::new(AtomicIsize::new(0));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (h2, s2) = (hwnd_slot.clone(), stop.clone());
        std::thread::Builder::new()
            .name("copyclip-winclip".into())
            .spawn(move || {
                if let Err(e) = run_listener(&h2, &s2) {
                    log::warn!(target: LOG, "clipboard listener unavailable ({e}), falling back to polling");
                    let mut last = sequence_number();
                    while !s2.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(150));
                        let cur = sequence_number();
                        if cur != last {
                            last = cur;
                            fire();
                        }
                    }
                }
            })
            .expect("spawn clipboard watcher");
        Watcher { hwnd: hwnd_slot, stop }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let h = self.hwnd.load(Ordering::Relaxed);
        if h != 0 {
            unsafe {
                PostMessageW(h as HWND, WM_CLOSE, 0, 0);
            }
        }
        *callback_slot().lock().unwrap() = None;
    }
}

fn run_listener(slot: &AtomicIsize, stop: &std::sync::atomic::AtomicBool) -> Result<(), ClipError> {
    unsafe {
        LAST_SEQ.store(sequence_number(), Ordering::Relaxed);
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = wide("CopyClipListener");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        if RegisterClassW(&wc) == 0 {
            let err = GetLastError();
            if err != 1410 {
                return Err(ClipError::Os("RegisterClassW", err));
            }
        }
        let title = wide("CopyClip");
        let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), hinst, std::ptr::null());
        if hwnd.is_null() {
            return Err(ClipError::Os("CreateWindowExW", GetLastError()));
        }
        OWNER.store(hwnd as isize, Ordering::Relaxed);
        slot.store(hwnd as isize, Ordering::Relaxed);
        if AddClipboardFormatListener(hwnd) == 0 {
            return Err(ClipError::Os("AddClipboardFormatListener", GetLastError()));
        }
        SetTimer(hwnd, 1, 1000, None);
        log::info!(target: LOG, "clipboard listener active (event driven with timer watchdog)");
        let mut msg: MSG = std::mem::zeroed();
        while !stop.load(Ordering::Relaxed) {
            let got = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if got == 0 || got == -1 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        KillTimer(hwnd, 1);
        RemoveClipboardFormatListener(hwnd);
        if OWNER.load(Ordering::Relaxed) == hwnd as isize {
            OWNER.store(0, Ordering::Relaxed);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    //! These touch the real clipboard, so they are ignored by default. Run with the CopyClip daemon stopped:
    //! cargo test -p copyclip-platform -- --ignored --test-threads=1

    use super::*;

    #[test]
    #[ignore]
    fn can_open_follows_whether_the_clipboard_is_free() {
        let before = sequence_number();
        assert!(can_open());
        let (held_tx, held_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        // NOTE: Another thread opens it outside the process lock, which stands in for a locked PC or a busy app.
        // NOTE: The holder needs a window of its own, because Windows lets two openers with no window share the clipboard.
        let holder = std::thread::spawn(move || {
            let class = wide("STATIC");
            let hwnd = unsafe {
                CreateWindowExW(0, class.as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null())
            };
            assert!(!hwnd.is_null());
            assert_ne!(unsafe { OpenClipboard(hwnd) }, 0);
            held_tx.send(()).unwrap();
            done_rx.recv().unwrap();
            unsafe {
                CloseClipboard();
                DestroyWindow(hwnd);
            }
        });
        held_rx.recv().unwrap();
        assert!(!can_open());
        done_tx.send(()).unwrap();
        holder.join().unwrap();
        assert!(can_open());
        assert_eq!(sequence_number(), before, "nothing was written");
    }

    #[test]
    #[ignore]
    fn text_round_trip_and_sequence() {
        let before = sequence_number();
        write_text("CopyClip rust test é \u{1F600}\r\nline").unwrap();
        assert_ne!(sequence_number(), before);
        assert_eq!(read_text().unwrap().unwrap(), "CopyClip rust test é \u{1F600}\r\nline");
        clear().unwrap();
        assert_eq!(read_text().unwrap(), None);
    }

    #[test]
    #[ignore]
    fn image_round_trip_keeps_png_bytes() {
        let img = Bgra { pixels: [10, 20, 30, 255].repeat(16), width: 4, height: 4 };
        let png = image::png_from_bgra(&img, true);
        write_image(&png, "image/png", true).unwrap();
        let (data, mime) = read_image().unwrap().unwrap();
        assert_eq!((data, mime.as_str()), (png, "image/png"));
    }
}
