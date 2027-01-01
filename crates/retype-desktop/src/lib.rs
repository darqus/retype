//! Shared desktop UI and user-facing features for every Retype shell.
//!
//! This crate contains the egui settings window, clipboard history and diary
//! storage/viewers, i18n, and authenticated history/diary encryption. The
//! Linux, Windows, and macOS shells drive the same code so their settings,
//! history, and diary behavior stays identical.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

pub mod cli;
pub mod clipboard;
pub mod dialogs;
pub mod i18n;
pub mod learn;
pub mod secure_text;
pub mod settings;
pub mod text_history;
pub mod viewers;

/// Binary version from the workspace manifest.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Git revision and dirty state injected by `build.rs`.
pub const BUILD: &str = env!("RETYPE_BUILD");

pub use settings::t;

/// A secure-input state source shared with the clipboard capture threads.
pub trait SecureState: Send + Sync {
    /// Whether typing must currently be treated as sensitive.
    fn get(&self) -> bool;
}

/// A cheap shared secure-input flag for shells that poll their platform.
#[derive(Clone, Debug, Default)]
pub struct SecureFlag(Arc<AtomicBool>);

impl SecureFlag {
    /// New flag, initially insecure.
    pub fn new() -> Self {
        Self::default()
    }

    /// Update the current state.
    pub fn set(&self, secure: bool) {
        self.0.store(secure, Ordering::Relaxed);
    }

    /// Read the current state.
    pub fn value(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

impl SecureState for SecureFlag {
    fn get(&self) -> bool {
        self.value()
    }
}

/// Start another copy of this binary with the given arguments and env vars.
pub fn spawn_self_with_env(args: &[&str], envs: &[(&str, String)]) -> Option<std::process::Child> {
    let exe = std::env::current_exe().ok()?;
    let mut command = Command::new(exe);
    append_config_args(&mut command);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_console(&mut command);
    for (key, value) in envs {
        command.env(key, value);
    }
    command.spawn().ok()
}

/// Start another copy of this binary with the given arguments.
pub fn spawn_self(args: &[&str]) {
    if let Some(mut child) = spawn_self_with_env(args, &[]) {
        let _ = std::thread::Builder::new()
            .name("retype-child-reap".into())
            .spawn(move || {
                let _ = child.wait();
            });
    }
}

/// Open the clipboard history window, asking the running agent on Windows and
/// macOS so in-memory (non-persisted) history is included.
pub fn open_history_viewer() {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        if send_daemon_command("history-view") {
            return;
        }
    }
    spawn_self(&["history", "view"]);
}

/// The config file this process was started with, shared by child windows.
fn config_path_slot() -> &'static Mutex<Option<PathBuf>> {
    static SLOT: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// Remember the `--config` path so spawned settings/viewer processes use it.
pub fn set_config_path(path: Option<&Path>) {
    if let Ok(mut slot) = config_path_slot().lock() {
        *slot = path.map(Path::to_path_buf);
    }
}

/// Config path remembered for this process, if any.
pub fn saved_config_path() -> Option<PathBuf> {
    config_path_slot().lock().ok().and_then(|slot| slot.clone())
}

fn append_config_args(command: &mut Command) {
    if let Some(path) = saved_config_path() {
        command.arg("--config").arg(path);
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn hide_console(_command: &mut Command) {}

/// Send a control command to the running agent.
///
/// Linux and macOS use the instance socket; Windows posts `WM_COPYDATA` to
/// the tray window. Returns false when no agent is listening.
pub fn send_daemon_command(command: &str) -> bool {
    #[cfg(unix)]
    {
        retype_startup::instance::send_command(command)
    }
    #[cfg(target_os = "windows")]
    {
        retype_windows::send_command(command)
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = command;
        false
    }
}

/// Open the settings window in a fresh process, optionally at a section.
pub fn open_settings_window(section: Option<&str>) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut command = Command::new(exe);
    append_config_args(&mut command);
    command
        .arg("--settings")
        .env("RETYPE_SETTINGS_DIRECT", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_console(&mut command);
    if let Some(section) = section {
        command.env("RETYPE_SETTINGS_SECTION", section);
    }
    if let Ok(mut child) = command.spawn() {
        let _ = std::thread::Builder::new()
            .name("retype-child-reap".into())
            .spawn(move || {
                let _ = child.wait();
            });
    }
}

/// Show converted clipboard text in an egui result window, without blocking.
pub fn show_result_window(text: &str) {
    let Ok(exe) = std::env::current_exe() else {
        eprintln!("{text}");
        return;
    };
    let text = text.to_string();
    let spawned = std::thread::Builder::new()
        .name("retype-text-result".into())
        .spawn(move || {
            let mut command = Command::new(exe);
            command
                .arg("--ui-text")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            hide_console(&mut command);
            match command.spawn() {
                Ok(mut child) => {
                    use std::io::Write as _;
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = stdin.write_all(text.as_bytes());
                    }
                    let _ = child.wait();
                }
                Err(error) => eprintln!("retype: cannot show the result window: {error}"),
            }
        });
    if spawned.is_err() {
        eprintln!("retype: cannot show the result window");
    }
}

/// Percent-encode text for a URL query.
pub fn url_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Fill the search URL template with an encoded query.
pub fn search_url_for(template: &str, text: &str) -> String {
    template.replace("{query}", &url_encode(text))
}

/// Open a URL with the platform's default handler.
pub fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        command.arg(url);
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("rundll32.exe");
        command.args(["url.dll,FileProtocolHandler", url]);
        command
    };
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(url);
        command
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match command.spawn() {
        Ok(mut child) => {
            let _ = std::thread::Builder::new()
                .name("retype-url-reap".into())
                .spawn(move || {
                    let _ = child.wait();
                });
        }
        Err(error) => eprintln!("retype: cannot open {url}: {error}"),
    }
}

/// Open the configured search URL for some selected text.
pub fn search_for(text: Option<String>, search_url: &str) {
    let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
        eprintln!("retype: nothing selected to search");
        return;
    };
    open_url(&search_url_for(search_url, text.trim()));
}

/// Directories holding Retype user data.
pub fn user_data_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(config) = retype_config::default_path() {
        if let Some(dir) = config.parent() {
            paths.push(dir.to_path_buf());
        }
    }
    if let Some(dir) = retype_config::data_dir() {
        paths.push(dir);
    }
    if let Some(cache) = cache_dir() {
        paths.push(cache);
    }
    paths.sort();
    paths.dedup();
    paths
}

/// Directory holding Retype's cache files.
fn cache_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join("Library")
                .join("Caches")
                .join("retype")
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::env::var_os("XDG_CACHE_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
            .map(|cache| cache.join("retype"))
    }
}

/// Remove the given user data directories.
pub fn remove_user_data(paths: &[PathBuf]) -> bool {
    let mut ok = true;
    for path in paths {
        match std::fs::remove_dir_all(path) {
            Ok(()) => println!("removed: {}", path.display()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                eprintln!("retype: {}: {error}", path.display());
                ok = false;
            }
        }
    }
    ok
}
