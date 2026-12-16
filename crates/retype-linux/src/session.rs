//! Display-server detection.
//!
//! Wayland does not allow unrestricted global key capture. Retype reports the
//! session type and which capabilities are actually available instead of
//! silently failing.

use std::env;

/// The display server Retype is running under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayServer {
    /// A native X11 session.
    X11,
    /// A Wayland session, possibly with XWayland.
    Wayland,
    /// Neither was detected.
    Unknown,
}

/// What we know about the current graphical session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    /// Detected display server.
    pub display_server: DisplayServer,
    /// `$WAYLAND_DISPLAY`, when set.
    pub wayland_display: Option<String>,
    /// `$DISPLAY`, when set.
    pub x11_display: Option<String>,
    /// True when an X server is available as a compatibility layer inside a
    /// Wayland session (XWayland).
    pub xwayland: bool,
}

impl SessionInfo {
    /// Inspect the environment of the current session.
    pub fn detect() -> Self {
        Self::from_values(
            env::var("WAYLAND_DISPLAY").ok().as_deref(),
            env::var("DISPLAY").ok().as_deref(),
            env::var("XDG_SESSION_TYPE").ok().as_deref(),
        )
    }

    /// Pure constructor used by tests.
    pub fn from_values(
        wayland_display: Option<&str>,
        x11_display: Option<&str>,
        session_type: Option<&str>,
    ) -> Self {
        // An empty variable means unset, as everywhere else.
        let wayland_display = wayland_display.filter(|value| !value.is_empty());
        let x11_display = x11_display.filter(|value| !value.is_empty());
        let session_type = session_type
            .filter(|value| !value.is_empty())
            .map(str::to_ascii_lowercase);
        let display_server =
            if session_type.as_deref() == Some("wayland") || wayland_display.is_some() {
                DisplayServer::Wayland
            } else if session_type.as_deref() == Some("x11") || x11_display.is_some() {
                DisplayServer::X11
            } else {
                DisplayServer::Unknown
            };
        let xwayland = display_server == DisplayServer::Wayland && x11_display.is_some();
        Self {
            display_server,
            wayland_display: wayland_display.map(str::to_string),
            x11_display: x11_display.map(str::to_string),
            xwayland,
        }
    }

    /// Global capture and injection are only guaranteed on a native X11
    /// session. On Wayland they need a privileged backend or compositor
    /// support that is not part of this MVP.
    pub fn supports_global_input(&self) -> bool {
        self.display_server == DisplayServer::X11
    }

    /// X11 operations can still be attempted when an X server is available,
    /// including XWayland, but they only affect X11 clients.
    pub fn has_x11(&self) -> bool {
        self.x11_display.is_some()
    }

    /// One-line description for logs and diagnostics.
    pub fn summary(&self) -> String {
        match self.display_server {
            DisplayServer::X11 => "X11 session".to_string(),
            DisplayServer::Wayland if self.xwayland => {
                "Wayland session with XWayland (X11 clients only)".to_string()
            }
            DisplayServer::Wayland => "Wayland session (limited input access)".to_string(),
            DisplayServer::Unknown => "unknown display server".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_x11() {
        let info = SessionInfo::from_values(None, Some(":0"), Some("x11"));
        assert_eq!(info.display_server, DisplayServer::X11);
        assert!(info.supports_global_input());
        assert!(info.has_x11());
        assert!(!info.xwayland);
    }

    #[test]
    fn wayland_without_xwayland() {
        let info = SessionInfo::from_values(Some("wayland-0"), None, Some("wayland"));
        assert_eq!(info.display_server, DisplayServer::Wayland);
        assert!(!info.supports_global_input());
        assert!(!info.has_x11());
    }

    #[test]
    fn empty_variables_mean_unset() {
        let info = SessionInfo::from_values(Some(""), Some(""), Some(""));
        assert_eq!(info.display_server, DisplayServer::Unknown);
        // An empty WAYLAND_DISPLAY must not hide a real X11 session.
        let info = SessionInfo::from_values(Some(""), Some(":0"), Some("x11"));
        assert_eq!(info.display_server, DisplayServer::X11);
    }

    #[test]
    fn wayland_with_xwayland() {
        let info = SessionInfo::from_values(Some("wayland-0"), Some(":0"), Some("wayland"));
        assert_eq!(info.display_server, DisplayServer::Wayland);
        assert!(info.xwayland);
        assert!(info.has_x11());
        assert!(!info.supports_global_input());
        assert!(info.summary().contains("XWayland"));
    }

    #[test]
    fn wayland_wins_when_both_variables_exist() {
        let info = SessionInfo::from_values(Some("wayland-0"), Some(":0"), None);
        assert_eq!(info.display_server, DisplayServer::Wayland);
    }

    #[test]
    fn unknown_without_variables() {
        let info = SessionInfo::from_values(None, None, None);
        assert_eq!(info.display_server, DisplayServer::Unknown);
        assert!(!info.has_x11());
    }
}
