//! Query the compositor's active keyboard layout group.
//!
//! XWayland's XKB group can lag behind the Wayland compositor, so on GNOME we
//! read the authoritative setting with `gsettings`. The `current` key is
//! deprecated and stuck at 0; `mru-sources` lists the input sources most
//! recently used first, so its first entry is the active layout. Other
//! desktops fall back to the X11 group.

use std::path::{Path, PathBuf};
use std::process::Command;

/// An input source: the provider (`xkb`, `ibus`, ...) and its layout name.
type Source = (String, String);

/// Current layout group from the compositor, if it can be determined.
///
/// A small GNOME Shell extension writes the focused window's group to
/// `$XDG_RUNTIME_DIR/retype-layout`; it is the only exact source. Without it,
/// GNOME's global `mru-sources` is the best guess.
pub fn current_group() -> Option<usize> {
    runtime_group().or_else(gnome_group)
}

/// Whether the exact per-window layout source is available.
///
/// Only then can a layout switch be confirmed, which early switching needs.
pub fn exact_source_available() -> bool {
    runtime_file().is_some_and(|path| path.exists())
}

/// Group from the exact per-window source alone.
///
/// Unlike [`current_group`] this never falls back to `gsettings`, so it is
/// cheap enough to read on every key.
pub fn exact_group() -> Option<usize> {
    runtime_group()
}

fn runtime_file() -> Option<PathBuf> {
    runtime_path("retype-layout")
}

fn runtime_path(name: &str) -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty())?;
    Some(Path::new(&dir).join(name))
}

/// Identity of the focused window, published by the GNOME extension.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FocusedApp {
    /// Window class (application id) reported by the shell.
    pub app: String,
    /// Process id of the focused window, 0 when unknown.
    pub pid: u32,
    /// Window title.
    pub title: String,
}

/// Focused window from the exact source, when the extension runs.
pub fn current_focus() -> Option<FocusedApp> {
    let path = runtime_path("retype-focus")?;
    parse_focus(&std::fs::read_to_string(path).ok()?)
}

fn parse_focus(contents: &str) -> Option<FocusedApp> {
    let mut focus = FocusedApp::default();
    for line in contents.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key {
            "app" => focus.app = value.to_string(),
            "pid" => focus.pid = value.parse().unwrap_or(0),
            "title" => focus.title = value.to_string(),
            _ => {}
        }
    }
    (!focus.app.is_empty()).then_some(focus)
}

fn runtime_group() -> Option<usize> {
    read_group_file(&runtime_file()?)
}

fn read_group_file(path: &Path) -> Option<usize> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn gsettings(key: &str) -> Option<String> {
    let output = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.input-sources", key])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn gnome_group() -> Option<usize> {
    let sources = parse_sources(&gsettings("sources")?)?;
    let mru = parse_sources(&gsettings("mru-sources")?)?;
    group_from_sources(&sources, &mru)
}

/// Group index of the active source among the XKB ones.
///
/// Non-XKB sources (`ibus`, ...) have no XKB group, so they must not shift
/// the index.
fn group_from_sources(sources: &[Source], mru: &[Source]) -> Option<usize> {
    let active = mru.first()?;
    sources
        .iter()
        .filter(|(provider, _)| provider == "xkb")
        .position(|source| source == active)
}

/// Parse a gsettings `a(ss)` value like `[('xkb', 'us'), ('xkb', 'ru')]`.
fn parse_sources(value: &str) -> Option<Vec<Source>> {
    let value = value.trim();
    let value = value.strip_prefix("@a(ss)").unwrap_or(value).trim();
    let inner = value.strip_prefix('[')?.strip_suffix(']')?;
    let mut sources = Vec::new();
    for entry in inner.split(')') {
        if entry.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = entry.split('\'').collect();
        if parts.len() < 4 {
            return None;
        }
        sources.push((parts[1].to_string(), parts[3].to_string()));
    }
    Some(sources)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(provider: &str, name: &str) -> Source {
        (provider.to_string(), name.to_string())
    }

    #[test]
    fn parses_the_focused_window() {
        let focus = parse_focus("app=gnome-terminal-server\npid=1234\ntitle=Terminal\n").unwrap();
        assert_eq!(focus.app, "gnome-terminal-server");
        assert_eq!(focus.pid, 1234);
        assert_eq!(focus.title, "Terminal");
        // Unknown keys are ignored and a bad pid is just unknown.
        let focus = parse_focus("app=code\npid=nope\nother=1\n").unwrap();
        assert_eq!(focus.app, "code");
        assert_eq!(focus.pid, 0);
        assert_eq!(focus.title, "");
        // Without an application id there is nothing to use.
        assert_eq!(parse_focus("pid=1\n"), None);
    }

    #[test]
    fn reads_the_runtime_group_file() {
        let path = std::env::temp_dir().join(format!("retype-layout-test-{}", std::process::id()));
        std::fs::write(&path, "1\n").unwrap();
        assert_eq!(read_group_file(&path), Some(1));
        std::fs::write(&path, "garbage").unwrap();
        assert_eq!(read_group_file(&path), None);
        let _ = std::fs::remove_file(&path);
        assert_eq!(read_group_file(&path), None);
    }

    #[test]
    fn parses_gsettings_sources() {
        assert_eq!(
            parse_sources("[('xkb', 'us'), ('xkb', 'ru')]\n"),
            Some(vec![source("xkb", "us"), source("xkb", "ru")])
        );
        assert_eq!(parse_sources("@a(ss) []"), Some(vec![]));
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse_sources(""), None);
        assert_eq!(parse_sources("uint32 1"), None);
        assert_eq!(parse_sources("[('xkb')]"), None);
    }

    #[test]
    fn active_layout_is_the_first_mru_entry() {
        let sources = [source("xkb", "us"), source("xkb", "ru")];
        let russian = [source("xkb", "ru"), source("xkb", "us")];
        let english = [source("xkb", "us"), source("xkb", "ru")];
        assert_eq!(group_from_sources(&sources, &russian), Some(1));
        assert_eq!(group_from_sources(&sources, &english), Some(0));
    }

    #[test]
    fn non_xkb_sources_do_not_shift_the_group() {
        let sources = [
            source("xkb", "us"),
            source("ibus", "mozc"),
            source("xkb", "ru"),
        ];
        let russian = [source("xkb", "ru"), source("xkb", "us")];
        assert_eq!(group_from_sources(&sources, &russian), Some(1));
    }

    #[test]
    fn unknown_or_empty_mru_has_no_group() {
        let sources = [source("xkb", "us"), source("xkb", "ru")];
        assert_eq!(group_from_sources(&sources, &[]), None);
        assert_eq!(group_from_sources(&sources, &[source("xkb", "de")]), None);
    }
}
