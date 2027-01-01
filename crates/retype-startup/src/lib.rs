//! Cross-platform autostart.
//!
//! Linux uses an XDG `.desktop` file, macOS a LaunchAgent plist, and Windows a
//! highest-privilege logon task when elevated (with the per-user `Run`
//! registry key as a fallback). Each platform exposes the same
//! `enable`/`disable`/`is_enabled`/`location` API.

#![warn(clippy::undocumented_unsafe_blocks)]

use std::fmt;
use std::path::{Path, PathBuf};

pub mod instance;

/// Where autostart is registered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartupLocation {
    /// A file, such as an XDG desktop entry or a LaunchAgent plist.
    Path(PathBuf),
    /// The per-user `Run` registry key.
    Registry {
        /// Registry key under `HKEY_CURRENT_USER`.
        key: &'static str,
        /// Value name inside the key.
        value: &'static str,
    },
    /// A Windows Task Scheduler logon task.
    Task {
        /// Task name.
        name: &'static str,
    },
}

impl fmt::Display for StartupLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StartupLocation::Path(path) => write!(f, "{}", path.display()),
            StartupLocation::Registry { key, value } => write!(f, "HKCU\\{key}\\{value}"),
            StartupLocation::Task { name } => write!(f, "Task Scheduler\\{name}"),
        }
    }
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{default_path, disable, enable, is_enabled, location};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{default_path, disable, enable, is_enabled, location};

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::{disable, enable, is_enabled, location};

#[cfg_attr(not(test), allow(dead_code))]
fn xml_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg_attr(not(test), allow(dead_code))]
fn launch_agent_plist(executable: &Path) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
           <key>Label</key><string>com.retype.agent</string>\n\
           <key>ProgramArguments</key>\n\
           <array><string>{}</string></array>\n\
           <key>RunAtLoad</key><true/>\n\
         </dict>\n\
         </plist>\n",
        xml_escape(&executable.to_string_lossy())
    )
}

#[cfg_attr(not(test), allow(dead_code))]
fn quote_windows(executable: &Path) -> String {
    let raw = executable.to_string_lossy();
    if raw.contains(' ') || raw.contains('\t') {
        format!("\"{raw}\"")
    } else {
        raw.into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_path() {
        let location = StartupLocation::Path(PathBuf::from("/tmp/retype.desktop"));
        assert_eq!(location.to_string(), "/tmp/retype.desktop");
    }

    #[test]
    fn display_registry() {
        let location = StartupLocation::Registry {
            key: "Software\\Run",
            value: "Retype",
        };
        assert_eq!(location.to_string(), "HKCU\\Software\\Run\\Retype");
    }

    #[test]
    fn display_task() {
        let location = StartupLocation::Task { name: "Retype" };
        assert_eq!(location.to_string(), "Task Scheduler\\Retype");
    }

    #[test]
    fn xml_special_characters_are_escaped() {
        assert_eq!(
            xml_escape("a&b<c>d\"e'f"),
            "a&amp;b&lt;c&gt;d&quot;e&apos;f"
        );
    }

    #[test]
    fn plist_contains_program_and_label() {
        let plist = launch_agent_plist(Path::new("/Applications/Retype & Co/retype-mac"));
        assert!(plist.contains("<key>Label</key><string>com.retype.agent</string>"));
        assert!(plist.contains("<key>RunAtLoad</key><true/>"));
        assert!(plist.contains("/Applications/Retype &amp; Co/retype-mac"));
    }

    #[test]
    fn windows_command_is_quoted_only_when_needed() {
        assert_eq!(
            quote_windows(Path::new("C:\\Retype\\retype-win.exe")),
            "C:\\Retype\\retype-win.exe"
        );
        assert_eq!(
            quote_windows(Path::new("C:\\Program Files\\Retype\\retype-win.exe")),
            "\"C:\\Program Files\\Retype\\retype-win.exe\""
        );
    }
}
