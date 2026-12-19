//! Windows protection for data stored by the current user.

use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};

const SYSTEM_TIMEOFDAY_INFORMATION_CLASS: i32 = 3;
const FILETIME_TO_DOTNET_TICKS: u64 = 504_911_232_000_000_000;

#[repr(C)]
struct SystemTimeOfDayInformation {
    boot_time: i64,
    current_time: i64,
    time_zone_bias: i64,
    time_zone_id: u32,
    reserved: u32,
    boot_time_bias: u64,
    sleep_time_bias: u64,
}

#[link(name = "ntdll")]
extern "system" {
    fn NtQuerySystemInformation(class: i32, info: *mut SystemTimeOfDayInformation, length: u32, return_length: *mut u32) -> i32;
}

pub fn boot_identifier() -> Option<String> {
    let mut info = std::mem::MaybeUninit::<SystemTimeOfDayInformation>::zeroed();
    let mut return_length = 0u32;
    let size = std::mem::size_of::<SystemTimeOfDayInformation>() as u32;
    // The buffer is properly sized and aligned for SystemTimeOfDayInformation.
    let status = unsafe { NtQuerySystemInformation(SYSTEM_TIMEOFDAY_INFORMATION_CLASS, info.as_mut_ptr(), size, &mut return_length) };
    if status != 0 || return_length < size {
        return None;
    }
    let info = unsafe { info.assume_init() };
    let boot_filetime = u64::try_from(info.boot_time).ok()?;
    let ticks = boot_filetime.checked_sub(info.boot_time_bias)?.checked_add(FILETIME_TO_DOTNET_TICKS)?;
    (ticks > 0).then(|| ticks.to_string())
}

pub fn protect(data: &[u8]) -> io::Result<Vec<u8>> {
    transform(data, true)
}

pub fn unprotect(data: &[u8]) -> io::Result<Vec<u8>> {
    transform(data, false)
}

fn transform(data: &[u8], encrypt: bool) -> io::Result<Vec<u8>> {
    let size = u32::try_from(data.len()).map_err(io::Error::other)?;
    let input = CRYPT_INTEGER_BLOB { cbData: size, pbData: data.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // The input is borrowed for the call. DPAPI allocates the output with LocalAlloc.
    let ok = unsafe {
        if encrypt {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        }
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if output.pbData.is_null() {
        return Ok(Vec::new());
    }
    // DPAPI returned a valid buffer with exactly cbData bytes.
    unsafe {
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(bytes)
    }
}
