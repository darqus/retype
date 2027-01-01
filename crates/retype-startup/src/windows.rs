//! Windows per-user `Run` registry autostart.

use std::ffi::c_void;
use std::io;

use crate::{quote_windows, StartupLocation};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "Retype";

pub fn location() -> StartupLocation {
    StartupLocation::Registry {
        key: RUN_KEY,
        value: VALUE_NAME,
    }
}

pub fn is_enabled() -> bool {
    let key = wide(RUN_KEY);
    let value = wide(VALUE_NAME);
    let mut buffer = [0u16; 1024];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: the key and value names are NUL-terminated UTF-16 strings, and
    // `buffer` is valid for the `size` bytes reported to the API.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr() as *mut c_void,
            &mut size,
        )
    };
    status == ERROR_SUCCESS
}

pub fn enable() -> io::Result<StartupLocation> {
    let executable = std::env::current_exe()?;
    let command = quote_windows(&executable);
    let mut data: Vec<u16> = command.encode_utf16().collect();
    data.push(0);
    let key = wide(RUN_KEY);
    let value = wide(VALUE_NAME);
    // SAFETY: the key and value names are NUL-terminated UTF-16 strings, and
    // `data` is a NUL-terminated string whose byte length is passed.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            REG_SZ,
            data.as_ptr() as *const c_void,
            (data.len() * 2) as u32,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(location())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

pub fn disable() -> io::Result<bool> {
    let key = wide(RUN_KEY);
    let value = wide(VALUE_NAME);
    // SAFETY: both names are NUL-terminated UTF-16 strings.
    let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) };
    match status {
        ERROR_SUCCESS => Ok(true),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(false),
        other => Err(io::Error::from_raw_os_error(other as i32)),
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
