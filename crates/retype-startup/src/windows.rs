//! Windows autostart: a highest-privilege logon task when elevated, with the
//! per-user `Run` registry key as the non-elevated fallback.

use std::ffi::c_void;
use std::io;
use std::process::{Command, Stdio};

use crate::{quote_windows, StartupLocation};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, HANDLE,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "Retype";
const TASK_NAME: &str = "Retype";

pub fn location() -> StartupLocation {
    if task_exists() {
        StartupLocation::Task { name: TASK_NAME }
    } else {
        StartupLocation::Registry {
            key: RUN_KEY,
            value: VALUE_NAME,
        }
    }
}

pub fn is_enabled() -> bool {
    task_exists() || run_value_exists()
}

pub fn enable() -> io::Result<StartupLocation> {
    if is_elevated() {
        create_task()?;
        let _ = remove_run_value();
        Ok(StartupLocation::Task { name: TASK_NAME })
    } else if task_exists() {
        Ok(StartupLocation::Task { name: TASK_NAME })
    } else {
        enable_run_key()
    }
}

pub fn disable() -> io::Result<bool> {
    let task_removed = delete_task()?;
    let run_removed = remove_run_value()?;
    Ok(task_removed || run_removed)
}

fn is_elevated() -> bool {
    // SAFETY: the current process pseudo-handle needs no closing, the token is
    // closed on every path, and the elevation buffer matches the class size.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation: TOKEN_ELEVATION = std::mem::zeroed();
        let mut size = 0u32;
        let queried = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut c_void,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        CloseHandle(token);
        queried != 0 && elevation.TokenIsElevated != 0
    }
}

fn task_exists() -> bool {
    Command::new("schtasks.exe")
        .args(["/Query", "/TN", TASK_NAME])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn create_task() -> io::Result<()> {
    let executable = std::env::current_exe()?;
    let executable = executable.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference = 'Stop'; \
         $action = New-ScheduledTaskAction -Execute '{executable}'; \
         $trigger = New-ScheduledTaskTrigger -AtLogOn -User \"$env:USERDOMAIN\\$env:USERNAME\"; \
         $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries \
         -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) \
         -MultipleInstances IgnoreNew; \
         Register-ScheduledTask -TaskName '{TASK_NAME}' -Action $action -Trigger $trigger \
         -Settings $settings -RunLevel Highest -Force | Out-Null"
    );
    let status = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "cannot register the Retype logon task: {status}"
        )))
    }
}

fn delete_task() -> io::Result<bool> {
    if !task_exists() {
        return Ok(false);
    }
    let status = Command::new("schtasks.exe")
        .args(["/Delete", "/TN", TASK_NAME, "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(true)
    } else {
        Err(io::Error::other(format!(
            "cannot delete the Retype logon task: {status}"
        )))
    }
}

fn run_value_exists() -> bool {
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

fn enable_run_key() -> io::Result<StartupLocation> {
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
        Ok(StartupLocation::Registry {
            key: RUN_KEY,
            value: VALUE_NAME,
        })
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

fn remove_run_value() -> io::Result<bool> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_name_is_stable() {
        assert_eq!(TASK_NAME, "Retype");
    }
}
