//! Explicit input-access management for Wayland.
//!
//! Wayland does not allow global key capture. Retype can only work there if
//! the user explicitly grants access to the input devices and `/dev/uinput`.
//! This module reports that state and installs a scoped udev rule through
//! polkit.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;
use std::process::Command;

/// Where the udev rule is installed.
///
/// The number matters: udev runs rule files in lexical order, and
/// `71-seat.rules` and `73-seat-late.rules` assign the device to a seat and
/// apply the `uaccess` ACL. A rule numbered after them only adds the tag, so
/// the ACL is never applied and a re-login does not help.
pub const RULE_PATH: &str = "/etc/udev/rules.d/70-retype-input.rules";

/// Path used by earlier releases; install and revoke clean it up.
pub const LEGACY_RULE_PATH: &str = "/etc/udev/rules.d/99-retype-input.rules";

/// The rule installed by `retype input-access request`.
///
/// It grants the active seat user access to input devices and uinput. That is
/// effectively keylogger-level access, which is why it is never installed
/// silently.
pub const RULE: &str = "\
# Retype: allow the active seat user to read input devices and write uinput.
# Installed by `retype input-access request`. Remove this file to revoke.
KERNEL==\"uinput\", SUBSYSTEM==\"misc\", MODE=\"0660\", TAG+=\"uaccess\"
SUBSYSTEM==\"input\", KERNEL==\"event*\", TAG+=\"uaccess\"
";

/// Access state of one device class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceAccess {
    Ok,
    Missing,
    PermissionDenied,
    Error(String),
}

impl DeviceAccess {
    pub fn is_ok(&self) -> bool {
        matches!(self, DeviceAccess::Ok)
    }
}

impl fmt::Display for DeviceAccess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DeviceAccess::Ok => f.write_str("ok"),
            DeviceAccess::Missing => f.write_str("missing"),
            DeviceAccess::PermissionDenied => f.write_str("permission denied"),
            DeviceAccess::Error(error) => write!(f, "error: {error}"),
        }
    }
}

/// Combined input-access state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputAccessStatus {
    pub input_devices: DeviceAccess,
    pub uinput: DeviceAccess,
}

impl InputAccessStatus {
    pub fn detect() -> Self {
        Self {
            input_devices: detect_input_devices(),
            uinput: detect_uinput(),
        }
    }

    pub fn is_ready(&self) -> bool {
        self.input_devices.is_ok() && self.uinput.is_ok()
    }

    /// Human-readable explanation suitable for `--diagnose` and errors.
    pub fn summary(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("input devices: {}\n", self.input_devices));
        out.push_str(&format!("uinput: {}\n", self.uinput));
        out.push_str(&format!(
            "wayland input access: {}\n",
            if self.is_ready() {
                "available"
            } else {
                "unavailable"
            }
        ));
        if !self.is_ready() {
            out.push_str(
                "Without this access Retype cannot capture keys or inject text on \
                 Wayland. X11/XWayland clients still work through the X11 backend.\n\
                 Run `retype input-access request` to grant access (polkit prompt).\n",
            );
        }
        out
    }
}

/// Detect whether any `/dev/input/event*` node is readable.
pub fn detect_input_devices() -> DeviceAccess {
    let dir = Path::new("/dev/input");
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return DeviceAccess::Missing,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            return DeviceAccess::PermissionDenied
        }
        Err(error) => return DeviceAccess::Error(error.to_string()),
    };

    let mut found = false;
    let mut denied = false;
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with("event") {
            continue;
        }
        found = true;
        match OpenOptions::new().read(true).open(entry.path()) {
            Ok(_) => return DeviceAccess::Ok,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => denied = true,
            Err(_) => {}
        }
    }
    if denied {
        DeviceAccess::PermissionDenied
    } else if found {
        DeviceAccess::Error("no readable input device".into())
    } else {
        DeviceAccess::Missing
    }
}

/// Detect whether `/dev/uinput` is writable.
pub fn detect_uinput() -> DeviceAccess {
    let path = Path::new("/dev/uinput");
    if !path.exists() {
        return DeviceAccess::Missing;
    }
    match OpenOptions::new().write(true).open(path) {
        Ok(_) => DeviceAccess::Ok,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            DeviceAccess::PermissionDenied
        }
        Err(error) => DeviceAccess::Error(error.to_string()),
    }
}

/// An error while requesting privileges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessError {
    pub message: String,
}

impl AccessError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for AccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AccessError {}

/// Install the udev rule through a polkit prompt.
///
/// This changes the system: the user must approve the polkit dialog. Remove
/// `/etc/udev/rules.d/70-retype-input.rules` to revoke access.
pub fn request() -> Result<(), AccessError> {
    let temporary = temporary_rule_path()?;
    write_private(&temporary, RULE).map_err(|error| AccessError::new(error.to_string()))?;
    let script = install_script(&temporary, Path::new(RULE_PATH));
    let result = run_pkexec(&script);
    let _ = fs::remove_file(&temporary);
    result
}

/// Where the rule is staged before the privileged install.
///
/// Only a private runtime directory is used: a predictable file in a shared
/// temporary directory could be swapped before `pkexec` reads it, and the
/// rule is installed as root.
fn temporary_rule_path() -> Result<std::path::PathBuf, AccessError> {
    match std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => Ok(std::path::PathBuf::from(dir).join("retype-input.rules")),
        None => Err(AccessError::new(
            "no private runtime directory (XDG_RUNTIME_DIR) to stage the rule in; \
             run this from your desktop session",
        )),
    }
}

fn write_private(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write as _;
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(text.as_bytes())
}

/// Remove the udev rule through a polkit prompt.
pub fn revoke() -> Result<(), AccessError> {
    run_pkexec(&revoke_script(Path::new(RULE_PATH)))
}

fn run_pkexec(script: &str) -> Result<(), AccessError> {
    let status = Command::new("pkexec")
        .args(["sh", "-c", script])
        .status()
        .map_err(|error| {
            AccessError::new(format!(
                "cannot run pkexec: {error}. Run this as root:\n{script}"
            ))
        })?;
    if !status.success() {
        return Err(AccessError::new(format!(
            "privilege request failed ({status})"
        )));
    }
    Ok(())
}

fn revoke_script(target: &Path) -> String {
    format!(
        "rm -f {} {} && udevadm control --reload-rules && udevadm trigger; \
         setfacl -b /dev/uinput /dev/input/event* 2>/dev/null || true",
        shell_quote(target),
        shell_quote(Path::new(LEGACY_RULE_PATH))
    )
}

fn install_script(source: &Path, target: &Path) -> String {
    format!(
        "rm -f {} && install -m 0644 {} {} && udevadm control --reload-rules && udevadm trigger",
        shell_quote(Path::new(LEGACY_RULE_PATH)),
        shell_quote(source),
        shell_quote(target)
    )
}

fn shell_quote(path: &Path) -> String {
    let raw = path.to_string_lossy();
    format!("'{}'", raw.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_grants_uaccess_for_input_and_uinput() {
        assert!(RULE.contains("KERNEL==\"uinput\""));
        assert!(RULE.contains("KERNEL==\"event*\""));
        assert_eq!(RULE.matches("TAG+=\"uaccess\"").count(), 2);
    }

    #[test]
    fn the_rule_is_staged_privately() {
        // The runtime directory is private; without one, staging is refused.
        if std::env::var_os("XDG_RUNTIME_DIR").is_some() {
            let path = temporary_rule_path().unwrap();
            assert!(path.starts_with(std::env::var_os("XDG_RUNTIME_DIR").unwrap()));
        } else {
            assert!(temporary_rule_path().is_err());
        }
    }

    #[test]
    fn install_script_quotes_paths() {
        let script = install_script(
            Path::new("/tmp/a b.rules"),
            Path::new("/etc/udev/rules.d/70-retype-input.rules"),
        );
        assert!(script.contains("'/tmp/a b.rules'"));
        assert!(script.contains("'/etc/udev/rules.d/70-retype-input.rules'"));
        assert!(script.contains("udevadm control --reload-rules"));
        assert!(script.contains("udevadm trigger"));
    }

    /// udev applies the seat and `uaccess` tags in `71-seat.rules` and
    /// `73-seat-late.rules`, so the rule must run before them.
    #[test]
    fn rule_runs_before_the_seat_rules() {
        let name = Path::new(RULE_PATH).file_name().unwrap().to_string_lossy();
        assert!(name.as_ref() < "71-seat.rules", "{name}");
    }

    #[test]
    fn install_and_revoke_remove_the_legacy_rule() {
        let install = install_script(Path::new("/tmp/a.rules"), Path::new(RULE_PATH));
        assert!(install.contains(LEGACY_RULE_PATH));
        let revoke = revoke_script(Path::new(RULE_PATH));
        assert!(revoke.contains(LEGACY_RULE_PATH));
        assert!(revoke.contains(RULE_PATH));
    }

    #[test]
    fn shell_quote_escapes_single_quotes() {
        assert_eq!(shell_quote(Path::new("a'b")), "'a'\\''b'");
    }

    #[test]
    fn revoke_script_removes_the_rule_and_reloads() {
        let script = revoke_script(Path::new(RULE_PATH));
        assert!(script.contains("rm -f '/etc/udev/rules.d/70-retype-input.rules'"));
        assert!(script.contains("udevadm control --reload-rules"));
        assert!(script.contains("udevadm trigger"));
        assert!(script.contains("setfacl -b /dev/uinput /dev/input/event*"));
    }

    #[test]
    fn summary_explains_unavailable_access() {
        let status = InputAccessStatus {
            input_devices: DeviceAccess::PermissionDenied,
            uinput: DeviceAccess::PermissionDenied,
        };
        assert!(!status.is_ready());
        let summary = status.summary();
        assert!(summary.contains("unavailable"));
        assert!(summary.contains("input-access request"));
        assert!(summary.contains("X11/XWayland"));
    }

    #[test]
    fn summary_reports_ready_access() {
        let status = InputAccessStatus {
            input_devices: DeviceAccess::Ok,
            uinput: DeviceAccess::Ok,
        };
        assert!(status.is_ready());
        assert!(status.summary().contains("available"));
    }

    #[test]
    fn detection_does_not_panic() {
        let status = InputAccessStatus::detect();
        let _ = status.summary();
    }

    #[test]
    fn device_access_display() {
        assert_eq!(DeviceAccess::Ok.to_string(), "ok");
        assert_eq!(DeviceAccess::Missing.to_string(), "missing");
        assert_eq!(
            DeviceAccess::PermissionDenied.to_string(),
            "permission denied"
        );
        assert!(DeviceAccess::Error("boom".into())
            .to_string()
            .contains("boom"));
    }
}
