//! Device-access detection for the privileged backend.

use std::fs::OpenOptions;
use std::io;
use std::path::Path;

/// Whether the process can read input devices and write uinput.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputAccess {
    /// Whether keyboards under `/dev/input` can be read.
    pub input_devices: bool,
    /// Whether `/dev/uinput` can be opened.
    pub uinput: bool,
}

impl InputAccess {
    /// Check what this process is allowed to open.
    pub fn detect() -> Self {
        Self {
            input_devices: can_read_input(),
            uinput: can_write_uinput(),
        }
    }

    /// Whether both device accesses are granted.
    pub fn is_ready(&self) -> bool {
        self.input_devices && self.uinput
    }

    /// Fail with an actionable message when access is missing.
    pub fn require(&self) -> Result<(), AccessError> {
        if self.is_ready() {
            return Ok(());
        }
        Err(AccessError {
            message: format!(
                "Wayland input access is not granted (input devices: {}, uinput: {}).\n\
                 Run `retype input-access request` or \
                 `packaging/linux/retype-input-access.sh install`; re-login only if \
                 access is still denied.",
                if self.input_devices { "ok" } else { "denied" },
                if self.uinput { "ok" } else { "denied" },
            ),
        })
    }
}

/// An access error with user guidance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessError {
    /// Explanation including the commands that grant access.
    pub message: String,
}

impl std::fmt::Display for AccessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AccessError {}

fn can_read_input() -> bool {
    let dir = Path::new("/dev/input");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with("event") {
            continue;
        }
        if OpenOptions::new().read(true).open(entry.path()).is_ok() {
            return true;
        }
    }
    false
}

fn can_write_uinput() -> bool {
    let path = Path::new("/dev/uinput");
    if !path.exists() {
        return false;
    }
    match OpenOptions::new().write(true).open(path) {
        Ok(_) => true,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => false,
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_requires_both() {
        assert!(InputAccess {
            input_devices: true,
            uinput: true
        }
        .is_ready());
        assert!(!InputAccess {
            input_devices: true,
            uinput: false
        }
        .is_ready());
    }

    #[test]
    fn require_explains_what_is_missing() {
        let access = InputAccess {
            input_devices: false,
            uinput: false,
        };
        let error = access.require().unwrap_err();
        assert!(error.message.contains("input-access request"));
        assert!(error.message.contains("re-login"));
    }

    #[test]
    fn detection_does_not_panic() {
        let _ = InputAccess::detect();
    }
}
