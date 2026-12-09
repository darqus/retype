//! Query the compositor's active keyboard layout group.
//!
//! XWayland's XKB group can lag behind the Wayland compositor, so on GNOME we
//! read the authoritative setting with `gsettings`. Other desktops fall back
//! to the X11 group.

use std::process::Command;

/// Current layout group from the compositor, if it can be determined.
pub fn current_group() -> Option<usize> {
    gnome_group()
}

fn gnome_group() -> Option<usize> {
    let output = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.input-sources", "current"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_gsettings_group(&String::from_utf8_lossy(&output.stdout))
}

fn parse_gsettings_group(value: &str) -> Option<usize> {
    let value = value.trim();
    let value = value.strip_prefix("uint32 ").unwrap_or(value);
    value.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gsettings_output() {
        assert_eq!(parse_gsettings_group("uint32 1\n"), Some(1));
        assert_eq!(parse_gsettings_group("0\n"), Some(0));
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse_gsettings_group(""), None);
        assert_eq!(parse_gsettings_group("uint32 nope"), None);
    }
}
