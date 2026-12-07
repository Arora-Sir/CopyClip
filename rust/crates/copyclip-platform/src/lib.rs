//! Windows platform code for CopyClip. A port of winclip.py, winimage.py, core/single_instance.py and the shell helpers.
//!
//! NOTE: Every retry and constant here is listed in docs/rust/QUIRKS.md with the bug that made it necessary.

pub mod image;

#[cfg(windows)]
pub mod clipboard;
#[cfg(windows)]
pub mod hotkey;
#[cfg(windows)]
pub mod instance;
#[cfg(windows)]
pub mod shell;

/// UTF-16 with a terminating NUL, for wide Win32 calls.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
