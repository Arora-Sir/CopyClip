//! Global hotkeys through RegisterHotKey, on one dedicated thread with its own message loop.
//!
//! NOTE: This never installs a keyboard hook. RegisterHotKey delivers only the exact combinations that were registered, so no other keystroke is ever seen.
//! NOTE: Registration and the message loop must share one thread, so every change is sent to that thread and answered over a channel.
//! NOTE: The press callback runs on the hotkey thread. Keep it to a channel send, because a slow callback delays every later press.

use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, PeekMessageW, PostThreadMessageW, MSG, PM_NOREMOVE, WM_APP, WM_HOTKEY, WM_QUIT};

const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;
const APPLY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Registration {
    pub id: i32,
    pub modifiers: u32,
    pub vk: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegState {
    Registered,
    /// Windows refused because another program (or the shell) already holds the combination.
    Conflict,
    /// Any other Win32 error code.
    Failed(u32),
}

enum Cmd {
    Apply(Vec<Registration>, Sender<Vec<(i32, RegState)>>),
}

pub struct HotkeyHost {
    tx: Sender<Cmd>,
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl HotkeyHost {
    /// Start the hotkey thread. `on_press` gets the registration id of each pressed combination.
    pub fn start(on_press: impl Fn(i32) + Send + 'static) -> std::io::Result<HotkeyHost> {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let (ready_tx, ready_rx) = mpsc::channel::<u32>();
        let join = std::thread::Builder::new().name("copyclip-hotkeys".into()).spawn(move || {
            let mut active: Vec<i32> = Vec::new();
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                // NOTE: A thread has no message queue until it first asks for a message, and posts to it are lost before that.
                PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
                let _ = ready_tx.send(GetCurrentThreadId());
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    match msg.message {
                        WM_HOTKEY => on_press(msg.wParam as i32),
                        WM_APP => {
                            while let Ok(Cmd::Apply(regs, reply)) = rx.try_recv() {
                                for id in active.drain(..) {
                                    UnregisterHotKey(std::ptr::null_mut(), id);
                                }
                                let mut results = Vec::with_capacity(regs.len());
                                for r in regs {
                                    let ok = RegisterHotKey(std::ptr::null_mut(), r.id, r.modifiers | MOD_NOREPEAT, r.vk) != 0;
                                    let state = if ok {
                                        active.push(r.id);
                                        RegState::Registered
                                    } else {
                                        match GetLastError() {
                                            ERROR_HOTKEY_ALREADY_REGISTERED => RegState::Conflict,
                                            other => RegState::Failed(other),
                                        }
                                    };
                                    results.push((r.id, state));
                                }
                                let _ = reply.send(results);
                            }
                        }
                        _ => {}
                    }
                }
                for id in active.drain(..) {
                    UnregisterHotKey(std::ptr::null_mut(), id);
                }
            }
        })?;
        let thread_id = ready_rx.recv_timeout(APPLY_TIMEOUT).map_err(|e| std::io::Error::new(std::io::ErrorKind::TimedOut, e))?;
        Ok(HotkeyHost { tx, thread_id, join: Some(join) })
    }

    /// Replace the whole registered set. Returns the state of each requested combination, in order.
    pub fn apply(&self, regs: Vec<Registration>) -> Vec<(i32, RegState)> {
        let failed = |regs: &[Registration]| regs.iter().map(|r| (r.id, RegState::Failed(0))).collect::<Vec<_>>();
        let (reply_tx, reply_rx) = mpsc::channel();
        let fallback = failed(&regs);
        if self.tx.send(Cmd::Apply(regs, reply_tx)).is_err() {
            return fallback;
        }
        let posted = unsafe { PostThreadMessageW(self.thread_id, WM_APP, 0, 0) } != 0;
        if !posted {
            return fallback;
        }
        reply_rx.recv_timeout(APPLY_TIMEOUT).unwrap_or(fallback)
    }
}

impl Drop for HotkeyHost {
    fn drop(&mut self) {
        unsafe {
            PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use copyclip_core_free::*;

    // NOTE: Ctrl+Alt+Shift+F21 to F23 are combinations no program uses, and each test owns its own key because tests run in parallel.
    mod copyclip_core_free {
        pub const CTRL: u32 = 0x2;
        pub const ALT: u32 = 0x1;
        pub const SHIFT: u32 = 0x4;
        pub const VK_F23: u32 = 0x86;
        pub const VK_F22: u32 = 0x85;
        pub const VK_F21: u32 = 0x84;
    }

    fn reg(id: i32, vk: u32) -> Registration {
        Registration { id, modifiers: CTRL | ALT | SHIFT, vk }
    }

    #[test]
    fn a_second_holder_of_a_combination_reports_a_conflict() {
        let a = HotkeyHost::start(|_| {}).unwrap();
        let b = HotkeyHost::start(|_| {}).unwrap();
        assert_eq!(a.apply(vec![reg(1, VK_F23)]), vec![(1, RegState::Registered)]);
        assert_eq!(b.apply(vec![reg(2, VK_F23)]), vec![(2, RegState::Conflict)]);
        // Replacing the set releases the old combination, so the other host can take it.
        assert_eq!(a.apply(vec![reg(1, VK_F22)]), vec![(1, RegState::Registered)]);
        assert_eq!(b.apply(vec![reg(2, VK_F23)]), vec![(2, RegState::Registered)]);
    }

    #[test]
    fn dropping_the_host_releases_its_keys() {
        {
            let a = HotkeyHost::start(|_| {}).unwrap();
            assert_eq!(a.apply(vec![reg(1, VK_F21)]), vec![(1, RegState::Registered)]);
        }
        let b = HotkeyHost::start(|_| {}).unwrap();
        assert_eq!(b.apply(vec![reg(2, VK_F21)]), vec![(2, RegState::Registered)]);
    }

    #[test]
    fn an_empty_set_is_fine() {
        let a = HotkeyHost::start(|_| {}).unwrap();
        assert!(a.apply(vec![]).is_empty());
    }
}
