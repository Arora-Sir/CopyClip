//! Shell and registry helpers: Explorer refresh, opening folders, the HKCU Run value, job objects.

use std::path::Path;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};
use windows_sys::Win32::UI::Shell::{SHChangeNotify, ShellExecuteW, SHCNE_CREATE, SHCNE_DELETE, SHCNF_PATHW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::wide;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Tell Explorer a file appeared or vanished, so an open folder view refreshes at once.
pub fn notify_file(path: &Path, deleted: bool) {
    let w = wide(&path.to_string_lossy());
    unsafe {
        SHChangeNotify(if deleted { SHCNE_DELETE } else { SHCNE_CREATE } as i32, SHCNF_PATHW, w.as_ptr() as _, std::ptr::null());
    }
}

/// Open a folder or file with its default handler.
pub fn open_path(path: &Path) -> Result<(), String> {
    let w = wide(&path.to_string_lossy());
    let verb = wide("open");
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), w.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
    if (r as isize) > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecute returned {}", r as isize))
    }
}

/// Set or remove a value under HKCU Run.
pub fn set_autostart(value_name: &str, command: Option<&str>) -> Result<(), String> {
    let key = wide(RUN_KEY);
    let name = wide(value_name);
    unsafe {
        let rc = match command {
            Some(cmd) => {
                let data = wide(cmd);
                RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, data.as_ptr() as _, (data.len() * 2) as u32)
            }
            None => {
                let rc = RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr());
                if rc == 2 {
                    0
                } else {
                    rc
                }
            }
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(format!("registry error {rc}"))
        }
    }
}

/// Read the HKCU Run value, if any.
pub fn autostart_command(value_name: &str) -> Option<String> {
    let key = wide(RUN_KEY);
    let name = wide(value_name);
    let mut buf = vec![0u16; 2048];
    let mut size = (buf.len() * 2) as u32;
    let rc = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as _, &mut size) };
    if rc != 0 {
        return None;
    }
    let n = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..n]))
}

/// Cloak or uncloak a top level window. A cloaked window is not on screen but keeps drawing.
pub fn set_window_cloaked(hwnd: isize, cloaked: bool) {
    use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK};
    let value: i32 = cloaked.into();
    // SAFETY: the attribute reads one BOOL from a live local, and Windows rejects a stale window handle with an error code.
    unsafe {
        DwmSetWindowAttribute(hwnd as _, DWMWA_CLOAK as u32, (&value as *const i32).cast(), std::mem::size_of::<i32>() as u32);
    }
}

/// True when Windows is set to a light app theme. Unreadable or missing means dark, which is also the safer first frame at night.
pub fn apps_use_light_theme() -> bool {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("AppsUseLightTheme");
    let mut value: u32 = 0;
    let mut size = 4u32;
    let rc =
        unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut value as *mut u32 as _, &mut size) };
    rc == 0 && value != 0
}

/// A job object that kills every process in it when the last handle closes, so the worker dies with its supervisor.
pub struct KillOnCloseJob(HANDLE);

unsafe impl Send for KillOnCloseJob {}

impl KillOnCloseJob {
    pub fn new() -> Option<Self> {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as _, std::mem::size_of_val(&info) as u32);
            if ok == 0 {
                CloseHandle(job);
                return None;
            }
            Some(KillOnCloseJob(job))
        }
    }

    pub fn assign(&self, pid: u32) -> bool {
        unsafe {
            let p = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
            if p.is_null() {
                return false;
            }
            let ok = AssignProcessToJobObject(self.0, p) != 0;
            CloseHandle(p);
            ok
        }
    }
}

impl Drop for KillOnCloseJob {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// Borrow the console of the parent process (a terminal) so CLI output shows up in a GUI-subsystem exe.
/// NOTE: Does nothing when the parent has no console (Explorer, the supervisor) or when stdout is already a pipe, so tests that capture output keep working.
pub fn attach_parent_console() {
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// Limit a secret file, or a folder and everything created in it, to the signed-in user and SYSTEM, dropping inherited entries (a D: drive usually grants every local account read access).
/// Returns false when the path is missing or icacls fails.
pub fn restrict_to_current_user(path: &std::path::Path) -> bool {
    use std::os::windows::process::CommandExt;
    if !path.exists() {
        return false;
    }
    let domain = std::env::var("USERDOMAIN").unwrap_or_default();
    let name = std::env::var("USERNAME").unwrap_or_default();
    let user = if domain.is_empty() { name } else { format!("{domain}\\{name}") };
    let rights = if path.is_dir() { "(OI)(CI)(F)" } else { "(F)" };
    let out = std::process::Command::new("icacls")
        .arg(path)
        .args(["/inheritance:r", "/grant:r"])
        .arg(format!("{user}:{rights}"))
        .arg(format!("*S-1-5-18:{rights}"))
        // NOTE: Drop the broad groups by SID, because /inheritance:r keeps entries that are not flagged as inherited.
        .args(["/remove:g", "*S-1-5-32-544", "*S-1-5-32-545", "*S-1-5-11", "*S-1-1-0"])
        .creation_flags(0x0800_0000)
        .output();
    match out {
        Ok(o) if o.status.success() => true,
        Ok(o) => {
            log::warn!("could not restrict access to {}: {}", path.display(), String::from_utf8_lossy(&o.stdout).trim());
            false
        }
        Err(e) => {
            log::warn!("could not run icacls for {}: {e}", path.display());
            false
        }
    }
}

/// Show a blocking error box, used when CopyClip cannot start.
pub fn error_box(title: &str, message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
    unsafe {
        MessageBoxW(std::ptr::null_mut(), crate::wide(message).as_ptr(), crate::wide(title).as_ptr(), MB_ICONERROR);
    }
}

/// Let native popup menus (the tray menu) follow the Windows dark or light theme. Undocumented uxtheme ordinals 135 and 136.
pub fn allow_dark_menus() {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let lib = LoadLibraryW(crate::wide("uxtheme.dll").as_ptr());
        if lib.is_null() {
            return;
        }
        if let Some(set_mode) = GetProcAddress(lib, 135usize as *const u8) {
            let set_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            set_mode(1);
        }
        if let Some(flush) = GetProcAddress(lib, 136usize as *const u8) {
            let flush: extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}

/// The native folder picker. None when cancelled.
pub fn pick_folder(initial: &str) -> Option<String> {
    use windows::core::HSTRING;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        let _ = dialog.SetTitle(&HSTRING::from("Choose a folder for CopyClip"));
        if !initial.is_empty() {
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(initial), None) {
                let _ = dialog.SetFolder(&item);
            }
        }
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        let path = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as _));
        s
    }
}

/// The native save or open dialog for a CopyClip backup file. None when cancelled.
pub fn pick_backup_file(save: bool, suggested: &str) -> Option<String> {
    use windows::core::{w, HSTRING};
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;
    let filter = [COMDLG_FILTERSPEC { pszName: w!("CopyClip backup (*.ccbackup)"), pszSpec: w!("*.ccbackup") }];
    // SAFETY: every pointer handed to the dialog outlives the calls, and the returned path is freed after copying.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileDialog = if save {
            CoCreateInstance::<_, IFileSaveDialog>(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?.into()
        } else {
            CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?.into()
        };
        dialog.SetOptions(dialog.GetOptions().ok()? | FOS_FORCEFILESYSTEM).ok()?;
        dialog.SetFileTypes(&filter).ok()?;
        let _ = dialog.SetDefaultExtension(w!("ccbackup"));
        let _ = dialog.SetTitle(&HSTRING::from(if save { "Save a CopyClip backup" } else { "Choose a CopyClip backup" }));
        if save && !suggested.is_empty() {
            let _ = dialog.SetFileName(&HSTRING::from(suggested));
        }
        dialog.Show(None).ok()?;
        let path = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as _));
        s
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn restrict_leaves_only_the_user_and_system() {
        let path = std::env::temp_dir().join(format!("copyclip-acl-test-{}", std::process::id()));
        std::fs::write(&path, b"").unwrap();
        assert!(super::restrict_to_current_user(&path));
        let acl = String::from_utf8_lossy(&std::process::Command::new("icacls").arg(&path).output().unwrap().stdout).into_owned();
        std::fs::write(&path, b"owner can still write").unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(acl.contains("SYSTEM"), "{acl}");
        for broad in [r"BUILTIN\Users", "Authenticated Users", "Everyone", "(I)"] {
            assert!(!acl.contains(broad), "{broad} still in {acl}");
        }
    }

    #[test]
    fn restrict_on_a_missing_file_is_false() {
        assert!(!super::restrict_to_current_user(std::path::Path::new(r"Z:\no\such\copyclip-file")));
    }
}
