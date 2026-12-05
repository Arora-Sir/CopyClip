//! One CopyClip per Windows session, enforced with a named mutex (BUG-003). A port of core/single_instance.py.
//!
//! NOTE: The kernel releases a mutex when its owner dies, so a crash never blocks the next start. The PID file only makes messages useful.
//! NOTE: The name is the one Python uses, so a Rust build and the Python tray can never run at the same time.

use std::path::{Path, PathBuf};
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows_sys::Win32::System::Threading::*;

use crate::wide;

const LOG: &str = "copyclip.instance";
pub const MUTEX_NAME: &str = r"Local\CopyClipDaemonSingleton";
/// Executables a CopyClip instance can legitimately run as. --replace never kills anything else.
pub const EXPECTED_IMAGES: [&str; 4] = ["python.exe", "pythonw.exe", "copyclip.exe", "copyclip_python.exe"];

#[derive(Debug, thiserror::Error)]
#[error("CopyClip is already running{}.", .0.map(|p| format!(" (PID {p})")).unwrap_or_default())]
pub struct AlreadyRunning(pub Option<u32>);

/// Lower-case executable file name of a process, or None.
pub fn process_image_name(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut size);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..size as usize]);
        Path::new(&full).file_name().map(|n| n.to_string_lossy().to_lowercase())
    }
}

pub fn looks_like_copyclip(pid: u32) -> bool {
    process_image_name(pid).is_some_and(|n| EXPECTED_IMAGES.contains(&n.as_str()))
}

/// True if some process in this session holds the mutex. Never takes it.
pub fn is_running(name: &str) -> bool {
    unsafe {
        let h = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide(name).as_ptr());
        if h.is_null() {
            return false;
        }
        CloseHandle(h);
        true
    }
}

pub fn terminate(pid: u32) -> bool {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if h.is_null() {
            return false;
        }
        let ok = TerminateProcess(h, 1) != 0;
        CloseHandle(h);
        ok
    }
}

pub struct SingleInstance {
    pidfile: PathBuf,
    name: String,
    handle: HANDLE,
}

unsafe impl Send for SingleInstance {}

impl SingleInstance {
    pub fn new(pidfile: impl Into<PathBuf>, name: &str) -> Self {
        SingleInstance { pidfile: pidfile.into(), name: name.into(), handle: std::ptr::null_mut() }
    }

    fn read_pid(&self) -> Option<u32> {
        std::fs::read_to_string(&self.pidfile).ok()?.trim().parse().ok()
    }

    fn write_pid(&self) {
        if let Some(dir) = self.pidfile.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&self.pidfile, std::process::id().to_string());
    }

    fn try_mutex(&mut self) -> bool {
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 1, wide(&self.name).as_ptr());
            let err = GetLastError();
            if h.is_null() {
                log::warn!(target: LOG, "CreateMutexW failed (err={err}); continuing without a guard");
                return true;
            }
            if err == ERROR_ALREADY_EXISTS {
                CloseHandle(h);
                return false;
            }
            self.handle = h;
            true
        }
    }

    pub fn acquire(&mut self, replace: bool) -> Result<(), AlreadyRunning> {
        if self.try_mutex() {
            self.write_pid();
            return Ok(());
        }
        let other = self.read_pid();
        if !replace {
            return Err(AlreadyRunning(other));
        }
        if let Some(pid) = other.filter(|p| *p != std::process::id()) {
            if !looks_like_copyclip(pid) {
                log::error!(target: LOG, "--replace: PID {pid} ({}) is not a CopyClip process, so it is not being killed. Remove {} if it is stale.",
                    process_image_name(pid).unwrap_or_else(|| "gone".into()), self.pidfile.display());
                return Err(AlreadyRunning(other));
            }
            log::warn!(target: LOG, "--replace: terminating existing CopyClip (PID {pid})");
            if !terminate(pid) {
                log::warn!(target: LOG, "could not terminate PID {pid}");
            }
        }
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(250));
            if self.try_mutex() {
                self.write_pid();
                log::info!(target: LOG, "took over from the previous instance");
                return Ok(());
            }
        }
        Err(AlreadyRunning(other))
    }

    pub fn release(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                ReleaseMutex(self.handle);
                CloseHandle(self.handle);
            }
            self.handle = std::ptr::null_mut();
        }
        if self.read_pid() == Some(std::process::id()) {
            let _ = std::fs::remove_file(&self.pidfile);
        }
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_acquire_in_the_same_session_is_refused() {
        let dir = std::env::temp_dir().join(format!("cc-inst-{}", std::process::id()));
        let name = format!(r"Local\CopyClipTest-{}", std::process::id());
        let mut a = SingleInstance::new(dir.join("a.pid"), &name);
        a.acquire(false).unwrap();
        assert!(is_running(&name));
        let mut b = SingleInstance::new(dir.join("a.pid"), &name);
        assert!(b.acquire(false).is_err());
        a.release();
        assert!(!is_running(&name));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn own_image_is_recognised() {
        assert!(process_image_name(std::process::id()).is_some());
    }
}
