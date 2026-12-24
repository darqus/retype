//! Query the compositor's active keyboard layout group.
//!
//! XWayland's XKB group can lag behind the Wayland compositor, so on GNOME we
//! prefer the exact per-window group published by the GNOME Shell extension in
//! `$XDG_RUNTIME_DIR/retype-layout`. Without it, a background worker caches
//! GNOME's `mru-sources` group so the keyboard input loop never spawns
//! `gsettings` synchronously or blocks on `Command::output()`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// An input source: the provider (`xkb`, `ibus`, ...) and its layout name.
type Source = (String, String);

/// A runtime file without a fresh write is treated as stale: if GNOME Shell
/// crashed or the extension stopped, its last group must not pin Retype's
/// layout forever. The extension refreshes the file on a heartbeat.
const RUNTIME_FILE_TTL: Duration = Duration::from_secs(30);
/// Never accept a wild group index from a corrupt file.
const MAX_GROUP_INDEX: usize = 16;
const GSETTINGS_TIMEOUT: Duration = Duration::from_millis(250);

/// Current layout group from a non-blocking source.
///
/// Never spawns processes on the calling thread: either the fresh extension
/// file or the background-cached GNOME group is returned.
pub fn current_group() -> Option<usize> {
    runtime_group().or_else(cached_gnome_group)
}

/// Whether an exact, fresh per-window layout source is available.
pub fn exact_source_available() -> bool {
    runtime_group().is_some()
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
    /// Stable shell window identifier, 0 when unknown.
    pub window_id: u64,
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
            "id" => focus.window_id = value.parse().unwrap_or(0),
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
    let contents = std::fs::read_to_string(path).ok()?;
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?;
    let age = SystemTime::now()
        .duration_since(modified)
        .unwrap_or(Duration::ZERO);
    group_within_ttl(&contents, age)
}

fn group_within_ttl(contents: &str, age: Duration) -> Option<usize> {
    if age > RUNTIME_FILE_TTL {
        return None;
    }
    let group: usize = contents.trim().parse().ok()?;
    (group < MAX_GROUP_INDEX).then_some(group)
}

type GroupCache = (Mutex<Option<usize>>, Condvar);
static GNOME_CACHE: OnceLock<Arc<GroupCache>> = OnceLock::new();

/// Cached GNOME group, refreshed on a background thread with timeouts.
///
/// Idle refresh is once every 2 s (never on the input thread), and
/// `request_gnome_refresh` wakes the worker immediately for a layout switch.
fn cached_gnome_group() -> Option<usize> {
    let cache = GNOME_CACHE.get_or_init(|| {
        let cache = Arc::new((Mutex::new(None), Condvar::new()));
        let worker_cache = Arc::clone(&cache);
        let _ = thread::Builder::new()
            .name("retype-layout-group".into())
            .spawn(move || loop {
                {
                    let guard = match worker_cache.0.lock() {
                        Ok(guard) => guard,
                        Err(poison) => poison.into_inner(),
                    };
                    let _guard = worker_cache
                        .1
                        .wait_timeout(guard, Duration::from_secs(2))
                        .map(|(g, _)| g)
                        .unwrap_or_else(|poison| poison.into_inner().0);
                }
                if runtime_group().is_some() {
                    if let Ok(mut slot) = worker_cache.0.lock() {
                        *slot = None;
                    }
                    continue;
                }
                let group = gnome_group_timeout();
                if let Ok(mut slot) = worker_cache.0.lock() {
                    *slot = group;
                }
            });
        cache
    });
    cache.0.lock().ok().and_then(|slot| *slot)
}

/// Wake the background GNOME group worker now (called before Retype's own
/// layout switch so confirmation does not wait for the idle interval).
pub fn request_gnome_refresh() {
    if let Some(cache) = GNOME_CACHE.get() {
        cache.1.notify_all();
    }
}

fn gnome_group_timeout() -> Option<usize> {
    let sources = parse_sources(&gsettings("sources")?)?;
    let mru = parse_sources(&gsettings("mru-sources")?)?;
    group_from_sources(&sources, &mru)
}

fn gsettings(key: &str) -> Option<String> {
    output_with_timeout(
        "gsettings",
        &["get", "org.gnome.desktop.input-sources", key],
        GSETTINGS_TIMEOUT,
    )
}

/// Run a helper with a hard wall-clock budget: a stuck dconf/helper process
/// is killed and reaped instead of freezing a caller.
fn output_with_timeout(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let mut out = String::new();
                if let Some(mut stdout) = child.stdout.take() {
                    use std::io::Read;
                    stdout.read_to_string(&mut out).ok()?;
                }
                return Some(out);
            }
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(5));
            }
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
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
        let focus =
            parse_focus("app=gnome-terminal-server\npid=1234\nid=77\ntitle=Terminal\n").unwrap();
        assert_eq!(focus.app, "gnome-terminal-server");
        assert_eq!(focus.pid, 1234);
        assert_eq!(focus.window_id, 77);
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
        let path = std::env::temp_dir().join(format!(
            "retype-layout-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(&path, "1\n").unwrap();
        assert_eq!(read_group_file(&path), Some(1));
        std::fs::write(&path, "garbage").unwrap();
        assert_eq!(read_group_file(&path), None);
        let _ = std::fs::remove_file(&path);
        assert_eq!(read_group_file(&path), None);
    }

    #[test]
    fn stale_or_out_of_range_runtime_group_is_refused() {
        assert_eq!(group_within_ttl("1\n", Duration::from_secs(5)), Some(1));
        assert_eq!(group_within_ttl("1\n", Duration::from_secs(31)), None);
        assert_eq!(group_within_ttl("99\n", Duration::from_secs(1)), None);
        assert_eq!(group_within_ttl("", Duration::from_secs(1)), None);
    }

    #[test]
    fn slow_subprocess_is_killed_within_the_budget() {
        let start = Instant::now();
        assert_eq!(
            output_with_timeout("sh", &["-c", "sleep 10"], Duration::from_millis(50)),
            None
        );
        assert!(start.elapsed() < Duration::from_secs(3));
        assert_eq!(
            output_with_timeout("printf", &["1\n"], Duration::from_secs(2)),
            Some("1\n".to_string())
        );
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
