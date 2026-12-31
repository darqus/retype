//! The running agent: input loops, hotkeys, IPC, and the shared state.
//!
//! Both the X11 loop and the privileged Wayland loop live here, plus the
//! portal-only mode used when input access is denied.

use super::{
    commands::{confirm, convert_clipboard},
    dictionaries, field_text, input_access, secure_input, sound, text_history, tray, update, BUILD,
    VERSION,
};
use retype_agent::SelectionTool;
use retype_agent::{
    Agent, AgentAction, ExclusionSet, KeySignature, LayoutMemory, ReplacementConfig,
    ReplacementExecutor, ReplacementOutcome, ReplacementRequest, SyntheticGuard,
};
use retype_config::suggestions::Suggestions;
use retype_config::Config;
use retype_core::detect::Detector;
use retype_core::layout::{ConversionMode, Layout, LayoutPair};
use retype_core::learning::Suggestion;
use retype_core::prelude::{Rule, RuleSet, Snippet, SnippetSet};
use retype_core::snippets::SnippetTrigger;
use retype_linux::session::SessionInfo;
use retype_linux::{X11Event, X11Platform};
use retype_platform::{
    AppContext, AppContextProvider, Clipboard as _, InjectionMode, Key, KeyEvent, LayoutController,
    LayoutInfo, PasteShortcut, Result as PlatformResult, SecureInputProvider, TextInjector,
};
use retype_wayland::WaylandInput;
use std::collections::{HashSet, VecDeque};
use std::error::Error;
use std::path::PathBuf;
use std::process::{Command as ProcessCommand, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use unicode_segmentation::UnicodeSegmentation;

/// Take the single-instance lock, or stop quietly when another agent runs.
pub(crate) fn claim_instance(
) -> Result<Option<retype_startup::instance::InstanceGuard>, Box<dyn Error>> {
    match retype_startup::instance::InstanceGuard::acquire() {
        Ok(guard) => Ok(Some(guard)),
        Err(retype_startup::instance::InstanceError::AlreadyRunning) => {
            eprintln!("retype: another instance is already running");
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

/// A command sent to the running daemon over its instance socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum IpcCommand {
    /// Switch to the layout with this id.
    SwitchLayout(String),
    /// Stop cleanly, releasing the grab and any held key.
    Quit,
    /// Quit and start a fresh daemon with the same arguments.
    Restart,
    /// Re-read the configuration and apply the hot-reloadable settings.
    Reload,
    /// Check for a newer version in the background.
    UpdateCheck,
    /// Open the settings window as a child of the running daemon, optionally
    /// at a section.
    Settings(Option<String>),
    /// Insert a configured snippet's expansion at the caret.
    ExpandSnippet(String),
}

/// How long the daemon waits for a key before checking commands again.
pub(crate) const COMMAND_POLL: Duration = Duration::from_millis(200);

/// Slower wake-ups while the machine runs on battery.
pub(crate) const COMMAND_POLL_BATTERY: Duration = Duration::from_millis(1000);

/// How often the battery state is re-read.
pub(crate) const POWER_CHECK: Duration = Duration::from_secs(60);

/// Whether a power-supply status means the machine runs on battery.
pub(crate) fn battery_status_is_discharging(status: &str) -> bool {
    status.trim().eq_ignore_ascii_case("Discharging")
}

/// Whether any battery is discharging right now.
pub(crate) fn on_battery() -> bool {
    let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else {
        return false;
    };
    entries.flatten().any(|entry| {
        std::fs::read_to_string(entry.path().join("status"))
            .is_ok_and(|status| battery_status_is_discharging(&status))
    })
}

/// Cached battery state, so the sysfs tree is not read on every wake-up.
pub(crate) struct PowerState {
    on_battery: bool,
    checked: Instant,
}

impl PowerState {
    fn new() -> Self {
        Self {
            on_battery: on_battery(),
            checked: Instant::now(),
        }
    }

    /// How long to wait before the next command check.
    fn poll_interval(&mut self) -> Duration {
        if self.checked.elapsed() >= POWER_CHECK {
            self.on_battery = on_battery();
            self.checked = Instant::now();
        }
        if self.on_battery {
            COMMAND_POLL_BATTERY
        } else {
            COMMAND_POLL
        }
    }
}

/// Directories holding this user's Retype data.
pub(crate) fn user_data_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(config) = retype_config::default_path() {
        if let Some(dir) = config.parent() {
            paths.push(dir.to_path_buf());
        }
    }
    if let Some(dir) = retype_config::data_dir() {
        paths.push(dir);
    }
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")));
    if let Some(cache) = cache {
        paths.push(cache.join("retype"));
    }
    paths
}

/// Remove the given data directories. Returns false on a real error.
pub(crate) fn remove_user_data(paths: &[PathBuf]) -> bool {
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

/// `retype data status|delete`
pub(crate) fn run_data_command(args: &[String]) -> ExitCode {
    let paths = user_data_paths();
    match args.first().map(String::as_str) {
        Some("status") => {
            for path in &paths {
                let state = if path.exists() { "present" } else { "absent" };
                println!("{state}: {}", path.display());
            }
            ExitCode::SUCCESS
        }
        Some("delete") | None => {
            if !confirm(args, "Delete all Retype data (settings, history, diary)?") {
                return ExitCode::SUCCESS;
            }
            if remove_user_data(&paths) {
                println!("settings return to defaults on the next start");
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some(other) => {
            eprintln!("retype: unknown data action `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// Whether a hotkey is a text-conversion action that can have nothing to do.
pub(crate) fn is_convert_hotkey(id: &str) -> bool {
    id.starts_with("convert") || id.contains("selection")
}

/// Briefly say that a hotkey had nothing to convert, without blocking input.
pub(crate) fn report_unavailable(action: &str) {
    notify_user(&format!("Nothing to convert for {action}"));
}

/// Percent-encode text for a URL query.
pub(crate) fn url_encode(text: &str) -> String {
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
pub(crate) fn search_url_for(template: &str, text: &str) -> String {
    template.replace("{query}", &url_encode(text))
}

/// Open the configured search URL for some selected text.
pub(crate) fn search_for(text: Option<String>, search_url: &str) {
    let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
        notify_user("Nothing selected to search");
        return;
    };
    let url = search_url_for(search_url, text.trim());
    match ProcessCommand::new("xdg-open")
        .arg(&url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => reap_child(child),
        Err(error) => eprintln!("retype: cannot open {url}: {error}"),
    }
}

/// Brief, non-blocking message to the user.
pub(crate) fn notify_user(message: &str) {
    let notified = match ProcessCommand::new("notify-send")
        .args(["--app-name=Retype", "--expire-time=1500", "Retype", message])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => {
            reap_child(child);
            true
        }
        Err(_) => false,
    };
    if !notified {
        sound::play(sound::SoundEvent::Cancelled);
    }
}

/// Record selected text in the diary.
///
/// Returns false when there is nothing to save or the diary is disabled.
pub(crate) fn record_selection(
    diary: &mut retype_core::diary::Diary,
    selection: Option<String>,
    application: Option<&str>,
    window: Option<&str>,
) -> bool {
    let Some(text) = selection.filter(|text| !text.trim().is_empty()) else {
        return false;
    };
    if !diary.enabled() {
        return false;
    }
    diary.record(text_history::now_secs(), application, window, &text);
    true
}

/// Read an update manifest from a local path or an http(s) URL.
pub(crate) fn fetch_update_text(url: &str) -> Result<String, String> {
    if url.starts_with("http://") || url.starts_with("https://") {
        let output = ProcessCommand::new("curl")
            .args(["-fsSL", url])
            .output()
            .map_err(|error| format!("cannot run curl: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "cannot fetch {url}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        std::fs::read_to_string(url).map_err(|error| format!("{url}: {error}"))
    }
}

/// The 32-byte update public key.
///
/// The embedded project key is used unless the `update-key` setting overrides
/// it (for testing a fork's own key, for example).
pub(crate) fn update_key(config: &Config) -> Result<Vec<u8>, String> {
    let configured = config.update_key.trim();
    let text = if configured.is_empty() {
        update::PUBLIC_KEY
    } else {
        configured
    };
    let key = update::decode_hex(text)?;
    if key.len() != 32 {
        return Err("the update key must be 32 bytes of hex (Ed25519 public key)".into());
    }
    Ok(key)
}

/// What an update check found.
pub(crate) enum UpdateStatus {
    /// Update checks are disabled in the configuration.
    Disabled,
    UpToDate,
    /// A newer signed version is available.
    Available {
        version: String,
        url: String,
    },
}

/// Check the signed update manifest for a newer version.
pub(crate) fn check_for_update(config: &Config) -> Result<UpdateStatus, String> {
    if !config.update_check {
        return Ok(UpdateStatus::Disabled);
    }
    if config.update_url.trim().is_empty() {
        return Err("`update-url` is empty".into());
    }
    let text = fetch_update_text(config.update_url.trim())?;
    let manifest = update::Manifest::parse(&text)
        .map_err(|error| format!("invalid update manifest: {error}"))?;
    manifest.verify(&update_key(config)?)?;
    if update::is_newer(&manifest.version, VERSION) {
        Ok(UpdateStatus::Available {
            version: manifest.version,
            url: manifest.url,
        })
    } else {
        Ok(UpdateStatus::UpToDate)
    }
}

/// Check for an update in the background and notify the user.
pub(crate) fn spawn_update_check(config: &Config) {
    if !config.update_check {
        return;
    }
    let config = config.clone();
    let _ = std::thread::Builder::new()
        .name("retype-update".into())
        .spawn(move || match check_for_update(&config) {
            Ok(UpdateStatus::Available { version, url }) => {
                notify_user(&format!("Retype {version} is available: {url}"));
            }
            Ok(UpdateStatus::Disabled | UpdateStatus::UpToDate) => {}
            Err(error) => eprintln!("retype: update check failed: {error}"),
        });
}

/// `retype update check|verify`
pub(crate) fn run_update_command(args: &[String], path: Option<&std::path::Path>) -> ExitCode {
    let config = Config::load(path).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("check") | None => {
            match check_for_update(&config) {
                Ok(UpdateStatus::Disabled) => {
                    println!("update checks are disabled (set `update-check = true`)")
                }
                Ok(UpdateStatus::UpToDate) => println!("up to date ({VERSION})"),
                Ok(UpdateStatus::Available { version, url }) => {
                    println!("update available: {VERSION} -> {version} ({url})");
                    println!(
                        "after downloading, verify it with `retype update verify <manifest> <file>`"
                    );
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            }
            ExitCode::SUCCESS
        }
        Some("verify") => {
            let (Some(manifest_path), Some(file)) = (args.get(1), args.get(2)) else {
                eprintln!("retype: `update verify` needs a manifest path and a downloaded file");
                return ExitCode::FAILURE;
            };
            let text = match std::fs::read_to_string(manifest_path) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("retype: {manifest_path}: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let manifest = match update::Manifest::parse(&text) {
                Ok(manifest) => manifest,
                Err(error) => {
                    eprintln!("retype: invalid update manifest: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let key = match update_key(&config) {
                Ok(key) => key,
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            };
            if let Err(error) = manifest.verify(&key) {
                eprintln!("retype: {error}");
                return ExitCode::FAILURE;
            }
            let digest = match update::file_sha256(std::path::Path::new(file)) {
                Ok(digest) => digest,
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            };
            if digest != manifest.sha256 {
                eprintln!("retype: checksum mismatch: the file is not the signed package");
                return ExitCode::FAILURE;
            }
            println!(
                "verified: {file} matches {} {}",
                manifest.version, manifest.sha256
            );
            ExitCode::SUCCESS
        }
        Some("keygen") => {
            let Some(key_path) = args.get(1) else {
                eprintln!("retype: `update keygen` needs a path for the private key");
                return ExitCode::FAILURE;
            };
            let (public, private) = match update::generate_keypair() {
                Ok(pair) => pair,
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let written = write_secret_file(key_path, &format!("{private}\n"));
            if let Err(error) = written {
                eprintln!("retype: {key_path}: {error}");
                return ExitCode::FAILURE;
            }
            println!("private key: {key_path} (keep it off this machine's backups)");
            println!("public key:  {public}");
            println!("embed it with RETYPE_UPDATE_KEY at build time or set `update-key`");
            ExitCode::SUCCESS
        }
        Some("sign") => {
            let (Some(manifest_path), Some(key_path)) = (args.get(1), args.get(2)) else {
                eprintln!("retype: `update sign` needs a manifest path and a key file");
                return ExitCode::FAILURE;
            };
            let text = match std::fs::read_to_string(manifest_path) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("retype: {manifest_path}: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let key = match std::fs::read_to_string(key_path) {
                Ok(key) => key,
                Err(error) => {
                    eprintln!("retype: {key_path}: {error}");
                    return ExitCode::FAILURE;
                }
            };
            match update::sign_manifest(&text, &key) {
                Ok(signed) => {
                    print!("{signed}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some(other) => {
            eprintln!("retype: unknown update action `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// List the built-in and user layout definitions.
pub(crate) fn run_layouts_command(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("list") | None => {
            let (layouts, errors) = retype_config::layouts::load_layouts();
            for layout in layouts {
                println!(
                    "{}: {} [{}] ({} keys)",
                    layout.id,
                    layout.name,
                    layout.language,
                    layout.key_count()
                );
            }
            for error in errors {
                eprintln!("retype: {error}");
            }
            if let Some(dir) = retype_config::layouts::layouts_dir() {
                println!("layout files: {}", dir.display());
            }
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("retype: unknown layouts action `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// Switch the layout of the running daemon through its instance socket.
pub(crate) fn run_layout_command(args: &[String]) -> ExitCode {
    let target = args.join(" ");
    if target.is_empty() {
        eprintln!("retype: layout needs `next` or a layout id");
        return ExitCode::FAILURE;
    }
    if retype_startup::instance::send_command(&format!("switch-layout {target}")) {
        ExitCode::SUCCESS
    } else {
        eprintln!("retype: no running instance accepted the layout switch");
        ExitCode::FAILURE
    }
}

/// Start a fresh daemon with the same arguments once the old one exits.
/// Open the settings window in a child process, so the daemon keeps running.
pub(crate) fn open_settings_window(section: Option<&str>) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut command = ProcessCommand::new(exe);
    command
        .arg("--settings")
        .env("RETYPE_SETTINGS_DIRECT", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(section) = section {
        command.env("RETYPE_SETTINGS_SECTION", section);
    }
    if let Ok(child) = command.spawn() {
        reap_child(child);
    }
}

/// Start another copy of this binary with the given arguments.
pub(crate) fn spawn_self(args: &[&str]) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if let Ok(child) = ProcessCommand::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        reap_child(child);
    }
}

/// Handle hotkeys that act on the application rather than on the text.
///
/// Returns whether the id was handled.
pub(crate) fn handle_app_hotkey(id: &str, config: &Config) -> bool {
    match id {
        "open-settings" => open_settings_window(None),
        "convert-clipboard" => {
            match convert_clipboard(retype_agent::clipboard::ClipboardTool::Convert, config) {
                Ok(result) => {
                    if config.clipboard_result {
                        show_result_window(&result);
                    }
                }
                Err(error) => eprintln!("retype: {error}"),
            }
        }
        "open-search" => spawn_self(&["search"]),
        "clipboard-history" => spawn_self(&["history", "view"]),
        "open-diary" => spawn_self(&["diary", "view"]),
        _ => return false,
    }
    true
}

/// Show a converted clipboard text in a built-in egui window, without blocking the daemon.
pub(crate) fn show_result_window(text: &str) {
    let Ok(exe) = std::env::current_exe() else {
        notify_user(text);
        return;
    };
    let fallback = text.to_string();
    let text = text.to_string();
    // Write to the child's stdin from a helper thread so a large clipboard
    // text never blocks the daemon's input loop on a pipe.
    let spawned = std::thread::Builder::new()
        .name("retype-text-result".into())
        .spawn(move || {
            let mut child = match ProcessCommand::new(exe)
                .arg("--ui-text")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(child) => child,
                Err(_) => {
                    notify_user(&text);
                    return;
                }
            };
            if let Some(mut stdin) = child.stdin.take() {
                use std::io::Write as _;
                if stdin.write_all(text.as_bytes()).is_err() {
                    let _ = child.kill();
                    let _ = child.wait();
                    notify_user(&text);
                    return;
                }
            }
            reap_child(child);
        });
    if spawned.is_err() {
        notify_user(&fallback);
    }
}

/// Write a secret file that is private from the first byte.
///
/// Writing and then chmodding would leave the key readable by others for a
/// moment when the directory is not private.
fn write_secret_file(path: &str, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(text.as_bytes())
}

/// Expansion text of an enabled snippet, without the cursor marker.
fn snippet_replacement(config: &Config, trigger: &str) -> Option<String> {
    config
        .snippets
        .iter()
        .find(|snippet| snippet.enabled && snippet.trigger == trigger)
        .map(|snippet| {
            let mut text = snippet.replacement.clone();
            if let Some(index) = text.find('|') {
                text.remove(index);
            }
            text
        })
}

/// Restart after the privileged input backend failed.
///
/// A fresh process reopens the devices and the virtual keyboard; when the
/// failure persists it exits instead of looping.
fn input_connection_lost(error: retype_platform::PlatformError) -> Result<(), Box<dyn Error>> {
    if SHUTDOWN.load(Ordering::Relaxed) {
        return Ok(());
    }
    eprintln!("retype: the input backend failed ({error}); restarting");
    restart_self();
    Ok(())
}

/// Restart after the X server went away.
///
/// A fresh process reconnects; when X is really gone it fails to start and
/// exits instead of looping. The old process releases the instance socket as
/// it returns.
fn x11_connection_lost(error: retype_platform::PlatformError) -> Result<(), Box<dyn Error>> {
    if SHUTDOWN.load(Ordering::Relaxed) {
        return Ok(());
    }
    eprintln!("retype: the X11 connection was lost ({error}); restarting");
    restart_self();
    Ok(())
}

pub(crate) fn restart_self() {
    // Loops return Ok(()) right after setting this, so backends and the
    // instance guard are dropped BEFORE `exec_restart` replaces the image.
    RESTART_REQUESTED.store(true, Ordering::SeqCst);
}

/// Resolve `next` against the installed layouts; any other request is an id.
pub(crate) fn resolve_layout_request(
    platform: &impl LayoutController,
    requested: &str,
) -> Option<String> {
    if requested != "next" {
        return Some(requested.to_string());
    }
    let active = platform.active_layout().ok()?;
    platform
        .layouts()
        .ok()?
        .into_iter()
        .find(|layout| layout.id != active.id)
        .map(|layout| layout.id)
}

pub(crate) fn parse_ipc_command(line: &str) -> Option<IpcCommand> {
    let line = line.trim();
    match line {
        "quit" => return Some(IpcCommand::Quit),
        "restart" => return Some(IpcCommand::Restart),
        "reload" => return Some(IpcCommand::Reload),
        "update-check" => return Some(IpcCommand::UpdateCheck),
        "settings" => return Some(IpcCommand::Settings(None)),
        _ => {}
    }
    if let Some(trigger) = line.strip_prefix("expand-snippet ") {
        let trigger = trigger.trim();
        return (!trigger.is_empty()).then(|| IpcCommand::ExpandSnippet(trigger.to_string()));
    }
    if let Some(section) = line.strip_prefix("settings ") {
        let section = section.trim();
        return (!section.is_empty()).then(|| IpcCommand::Settings(Some(section.to_string())));
    }
    let id = line.strip_prefix("switch-layout ")?.trim();
    (!id.is_empty()).then(|| IpcCommand::SwitchLayout(id.to_string()))
}

/// Accept command connections on the instance socket.
#[cfg(unix)]
pub(crate) fn start_ipc_commands(
    listener: std::os::unix::net::UnixListener,
) -> std::sync::mpsc::Receiver<IpcCommand> {
    use std::io::{BufRead, BufReader};

    let (sender, receiver) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("retype-ipc".into())
        .spawn(move || {
            // The instance socket is non-blocking for the acquire check.
            let _ = listener.set_nonblocking(false);
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    continue;
                };
                // A client that connects and never writes must not wedge the
                // thread that also serves the settings and quit commands.
                let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                let mut line = String::new();
                if BufReader::new(&mut stream).read_line(&mut line).is_ok() {
                    if let Some(command) = parse_ipc_command(&line) {
                        if sender.send(command).is_err() {
                            return;
                        }
                    }
                }
            }
        });
    receiver
}

/// Runtime startup must keep working when one local setting is corrupt.
pub(crate) fn load_runtime_config(path: Option<&std::path::Path>) -> Config {
    let (config, error, backup) = Config::load_recovering(path);
    if let Some(error) = error {
        match backup {
            Some(backup) => eprintln!(
                "retype: invalid configuration ({error}); using defaults, \
                 original kept at {}",
                backup.display()
            ),
            None => eprintln!("retype: {error}; using defaults and leaving the file untouched"),
        }
    }
    config
}

/// Apply the settings that shape the shared agent.
/// Grab every configured hotkey, replacing the previous grabs.
pub(crate) fn grab_hotkeys(platform: &mut retype_linux::X11Platform, config: &Config) {
    if let Err(error) = platform.unregister_all_hotkeys() {
        eprintln!("retype: cannot release the old hotkeys: {error}");
    }
    // Both actions would be grabbed but only one can fire.
    for (chord, first, second) in config.hotkey_collisions() {
        eprintln!(
            "retype: hotkeys `{first}` and `{second}` share `{chord}`; only the first will fire"
        );
    }
    for (id, chord) in &config.hotkeys {
        let Some(chord) = chord else {
            continue;
        };
        if let Err(error) = platform.register_hotkey_chord(
            id.clone(),
            chord.key,
            chord.ctrl,
            chord.alt,
            chord.shift,
            chord.meta,
        ) {
            eprintln!("retype: hotkey `{id}` is unavailable: {error}");
        }
    }
}

/// Apply a freshly loaded configuration to the running agent.
///
/// Backend-owned settings (dictionaries, tray visibility) still need a
/// restart.
pub(crate) fn apply_reloaded_config(
    agent: &mut Agent,
    config: &Config,
    auto_switch: &AtomicBool,
    autocorrect: &AtomicBool,
    sound: &AtomicBool,
) {
    configure_agent(agent, config);
    auto_switch.store(config.auto_switch, Ordering::Relaxed);
    autocorrect.store(config.autocorrect, Ordering::Relaxed);
    sound.store(config.sound, Ordering::Relaxed);
    configure_sounds(config);
}

/// Push the configured per-event sound choices into the sound module.
pub(crate) fn configure_sounds(config: &Config) {
    sound::set_enabled(config.sound);
    for id in retype_config::SoundSettings::EVENTS {
        if let Some(event) = sound::SoundEvent::from_id(id) {
            sound::set_event(event, &config.sounds.get(id));
        }
    }
}

/// Sound for a manual layout change, if that event has one.
pub(crate) fn play_layout_sound(target_language: &str) {
    if let Some(event) = layout_sound(target_language) {
        sound::play(event);
    }
}

/// Play the feedback sounds for a completed replacement.
pub(crate) fn play_feedback(target_language: &str, layout_changed: bool) {
    if !layout_changed {
        sound::play(sound::SoundEvent::Typo);
        return;
    }
    sound::play(sound::SoundEvent::Switch);
    if let Some(event) = layout_sound(target_language) {
        sound::play(event);
    }
}

fn layout_sound(target_language: &str) -> Option<sound::SoundEvent> {
    match target_language {
        "ru" | "uk" | "be" | "bg" | "sr" | "mk" | "kk" | "ky" | "mn" => {
            Some(sound::SoundEvent::ToRu)
        }
        "en" | "de" | "fr" | "es" | "it" | "pt" | "pl" | "nl" | "tr" | "sv" | "cs" | "ro"
        | "hu" | "fi" | "da" => Some(sound::SoundEvent::ToEn),
        _ => None,
    }
}

/// Use the configured layout pair when both layouts are available.
pub(crate) fn apply_layout_pair(agent: &mut Agent, config: &Config) {
    let (layouts, errors) = retype_config::layouts::load_layouts();
    for error in errors {
        eprintln!("retype: {error}");
    }
    let find = |id: &str| layouts.iter().find(|layout| layout.id == id).cloned();
    let (Some(a), Some(b)) = (find(&config.layout_a), find(&config.layout_b)) else {
        eprintln!(
            "retype: layout pair `{}`/`{}` not found; using the built-in pair",
            config.layout_a, config.layout_b
        );
        return;
    };
    if a.id != b.id {
        if let Some(pair) = pair_layouts(a, b) {
            agent.set_pair(pair);
        }
    }
}

/// Pair two layouts, refusing ones with different key counts.
///
/// `LayoutPair` maps keys positionally, so a user layout with another number
/// of keys would otherwise panic the daemon.
pub(crate) fn pair_layouts(a: Layout, b: Layout) -> Option<LayoutPair> {
    if a.key_count() != b.key_count() {
        eprintln!(
            "retype: layouts `{}` and `{}` have different key counts ({} and {}); \
             using the built-in pair",
            a.id,
            b.id,
            a.key_count(),
            b.key_count()
        );
        return None;
    }
    Some(LayoutPair::new(a, b))
}

pub(crate) fn configure_agent(agent: &mut Agent, config: &Config) {
    agent.set_exclusions(ExclusionSet::new(
        config.exclusions.clone(),
        config.hard_exclusions,
    ));
    agent.set_rules(RuleSet::new(
        config
            .rules
            .iter()
            .map(|rule| {
                let mut entry = Rule::new(rule.pattern.clone(), rule.mode, rule.action)
                    .with_priority(rule.priority);
                if rule.case_sensitive {
                    entry = entry.case_sensitive();
                }
                if !rule.enabled {
                    entry = entry.disabled();
                }
                entry
            })
            .collect(),
    ));
    agent.set_no_switch(&config.no_switch);
    agent.set_learning(config.learn_suggestions, config.learn_threshold);
    agent.set_learn_words(config.learn_words);
    agent.set_short_press(
        config.short_press_switch,
        Duration::from_millis(config.short_press_ms),
    );
    agent.set_shift_switch(config.shift_switch);
    agent.set_alt_tap_undo(config.alt_tap_undo);
    agent.set_arrow_undo(config.arrow_undo);
    configure_transliteration(config);
    agent.set_ignore_hotkeys_when_paused(config.ignore_hotkeys_paused);
}

/// Install user transliteration tables, when configured.
///
/// A missing or malformed file is reported and the built-in table stays.
pub(crate) fn configure_transliteration(config: &Config) {
    fn load(path: Option<&str>) -> Vec<(String, String)> {
        let Some(path) = path else {
            return Vec::new();
        };
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("retype: {path}: {error}");
                return Vec::new();
            }
        };
        match retype_core::text_tools::parse_translit_table(&text) {
            Ok(table) => table,
            Err(error) => {
                eprintln!("retype: {path}: {error}");
                Vec::new()
            }
        }
    }
    retype_core::text_tools::set_user_transliteration(
        load(config.translit_ru.as_deref()),
        load(config.translit_en.as_deref()),
    );
}

/// Remember a rule suggestion and tell the user how to accept it.
pub(crate) fn offer_suggestion(suggestion: &Suggestion) {
    let mut list = Suggestions::load();
    if list.add(&suggestion.token) {
        let _ = list.save();
    }
    eprintln!(
        "retype: suggestion: `{}` keeps switching; run `retype suggestions accept {}` \
         to stop switching it",
        suggestion.token, suggestion.token
    );
}

/// Set by the signal handler; the daemon loops return so `Drop` runs.
pub(crate) static SHUTDOWN: AtomicBool = AtomicBool::new(false);

/// Set by a loop when it exits cleanly to perform an in-process restart.
pub(crate) static RESTART_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Whether `main` should `exec` a fresh daemon image after run() returned and
/// dropped all backends, grabs, and the instance guard.
pub(crate) fn take_restart_requested() -> bool {
    RESTART_REQUESTED.swap(false, Ordering::SeqCst)
}

/// Re-exec the current executable in this PID after all resources are dropped.
///
/// Keeping the PID preserves the systemd service cgroup, supervision, and
/// journald stdout/stderr. Bounded to 5 restarts in 120 seconds (history
/// carried in an env var) so a persistent failure cannot spin forever.
pub(crate) fn exec_restart() -> Result<(), Box<dyn Error>> {
    const WINDOW_SECS: u64 = 120;
    const MAX_RESTARTS: usize = 5;
    let now = text_history::now_secs();
    let mut stamps: Vec<u64> = std::env::var("RETYPE_RESTART_HISTORY")
        .unwrap_or_default()
        .split(',')
        .filter_map(|part| part.trim().parse::<u64>().ok())
        .filter(|stamp| now.saturating_sub(*stamp) < WINDOW_SECS)
        .collect();
    if stamps.len() >= MAX_RESTARTS {
        return Err("daemon restart rate limit exceeded".into());
    }
    stamps.push(now);
    let history = stamps
        .iter()
        .map(|stamp| stamp.to_string())
        .collect::<Vec<_>>()
        .join(",");

    let exe = std::env::current_exe()?;
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        eprintln!("retype: restarting daemon image in place");
        let error = ProcessCommand::new(exe)
            .args(args)
            .env("RETYPE_RESTART_HISTORY", history)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .exec();
        Err(format!("exec restart failed: {error}").into())
    }
    #[cfg(not(unix))]
    {
        let _ = (exe, args, history);
        Err("in-place restart is only supported on Unix".into())
    }
}

/// Hand a spawned child to the background reaper so it never becomes a zombie.
///
/// The reaper polls only `Child::try_wait()` on its OWN registered children,
/// so children awaited by `Command::output()` elsewhere are never stolen, and
/// a long-lived settings window never blocks reaping of short sound players.
pub(crate) fn reap_child(child: std::process::Child) {
    use std::sync::mpsc;
    use std::sync::OnceLock;
    static REAPER: OnceLock<Option<mpsc::Sender<std::process::Child>>> = OnceLock::new();
    let sender = REAPER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<std::process::Child>();
        let spawned = std::thread::Builder::new()
            .name("retype-child-reaper".into())
            .spawn(move || {
                let mut children: Vec<std::process::Child> = Vec::new();
                loop {
                    loop {
                        match rx.recv_timeout(Duration::from_millis(100)) {
                            Ok(child) => children.push(child),
                            Err(mpsc::RecvTimeoutError::Timeout) => break,
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    }
                    children.retain_mut(|child| match child.try_wait() {
                        Ok(Some(_)) | Err(_) => false,
                        Ok(None) => true,
                    });
                }
            });
        if spawned.is_ok() {
            Some(tx)
        } else {
            None
        }
    });
    if let Some(sender) = sender {
        if let Err(mpsc::SendError(child)) = sender.send(child) {
            let mut child = child;
            let _ = std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
    } else {
        let mut child = child;
        let _ = child.wait();
    }
}

extern "C" fn on_shutdown_signal(_: libc::c_int) {
    SHUTDOWN.store(true, Ordering::Relaxed);
}

/// Turn Ctrl+C, SIGTERM, and SIGHUP into a normal loop exit.
///
/// The default handler kills the process without running destructors, which
/// can leave keys pressed and the instance socket behind. SIGHUP arrives when
/// the controlling terminal closes.
pub(crate) fn install_shutdown_handlers() {
    // SAFETY: the handler only stores an atomic flag, which is
    // async-signal-safe, and its signature matches libc's handler type.
    unsafe {
        let handler = on_shutdown_signal as *const () as libc::sighandler_t;
        libc::signal(libc::SIGINT, handler);
        libc::signal(libc::SIGTERM, handler);
        libc::signal(libc::SIGHUP, handler);
    }
}

pub(crate) fn run(config_path: Option<&std::path::Path>) -> Result<(), Box<dyn Error>> {
    let Some(instance) = claim_instance()? else {
        return Ok(());
    };
    let commands = instance.command_listener().map(start_ipc_commands);
    install_shutdown_handlers();
    let mut config = load_runtime_config(config_path);
    configure_sounds(&config);
    spawn_update_check(&config);
    let exclusions = ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
    let mut hotkey_exclusions = exclusions.clone();
    let mut agent =
        Agent::new_with_detector(exclusions, dictionaries::detector_for_config(&config))
            .with_auto_switch(config.auto_switch);
    agent.set_autocorrect(config.autocorrect);
    agent.set_autocorrect_caps(config.autocorrect_caps);
    agent.set_autocorrect_abbreviations(config.autocorrect_abbreviations);
    agent.set_autocorrect_nearest(config.autocorrect_nearest);
    agent.set_snippets(SnippetSet::new(
        config
            .snippets
            .iter()
            .map(|snippet| {
                let mut entry = Snippet::new(snippet.trigger.clone(), snippet.replacement.clone());
                entry.enabled = snippet.enabled;
                entry
            })
            .collect(),
    ));
    agent.set_snippet_trigger(config.snippet_trigger);
    agent.set_snippet_terminators(HashSet::from([' ']));
    if matches!(
        config.snippet_trigger,
        SnippetTrigger::Enter | SnippetTrigger::Tab
    ) {
        eprintln!(
            "retype: snippet-trigger={} needs input ownership; \
             space and the expand-snippet hotkey work on this backend",
            config.snippet_trigger
        );
    }
    configure_agent(&mut agent, &config);
    apply_layout_pair(&mut agent, &config);
    let mut layout_memory = LayoutMemory::default();
    let auto_switch_state = Arc::new(AtomicBool::new(agent.auto_switch()));
    let sound_state = Arc::new(AtomicBool::new(config.sound));
    let autocorrect_state = Arc::new(AtomicBool::new(config.autocorrect));
    let layout_state = Arc::new(Mutex::new(String::from("?")));

    let session = SessionInfo::detect();
    eprintln!("retype {VERSION} (build {BUILD}): {}", session.summary());
    if !session.has_x11() {
        return Err("no X11 display available".into());
    }
    if !session.supports_global_input() {
        eprintln!("warning: Wayland session; only X11 clients can be handled through XWayland");
        let access = input_access::InputAccessStatus::detect();
        if access.is_ready() {
            eprintln!(
                "note: input access is granted; run `retype wayland` (or omit `x11`) \
                 to use the evdev/uinput backend for native Wayland applications"
            );
        } else {
            eprintln!(
                "retype: Wayland input access is not granted; auto-switch for native Wayland apps is unavailable"
            );
            eprintln!(
                "       run `retype input-access request` to grant access explicitly (polkit prompt)"
            );
        }
    }

    let mut platform = X11Platform::connect()?;
    platform.set_indicator_enabled(config.indicator);
    platform.set_indicator_bright(config.indicator_bright);
    platform.set_indicator_flags(config.indicator_flags);
    platform.set_indicator_position(config.indicator_x, config.indicator_y);
    platform.set_indicator_pinned(config.indicator_pinned);
    platform.set_indicator_language(config.ui_language == retype_config::UiLanguage::Ru);
    platform.select_raw_keys()?;
    refresh_tray_layout(&layout_state, &platform);
    if config.indicator {
        let layouts: Vec<(String, String)> = platform
            .layouts()
            .unwrap_or_default()
            .into_iter()
            .map(|layout| {
                let label = layout.language.unwrap_or(layout.name).to_uppercase();
                (layout.id, label)
            })
            .collect();
        if let Err(error) = tray::spawn(
            Arc::clone(&auto_switch_state),
            Arc::clone(&sound_state),
            Arc::clone(&autocorrect_state),
            Arc::clone(&layout_state),
            layouts,
            config.ui_language,
            config_path.map(std::path::Path::to_path_buf),
        ) {
            eprintln!("retype: tray unavailable: {error}");
        }
    }
    grab_hotkeys(&mut platform, &config);
    if config.floating_indicator {
        if let Err(error) = platform.show_indicator(agent.auto_switch()) {
            eprintln!("retype: indicator unavailable: {error}");
        }
    }

    if let Some(language) = language_for_group(&platform, platform.active_group()?) {
        agent.set_active_layout(&language);
    }
    let secure = secure_input::start();
    let field_text = start_field_text();

    let mut diary = text_history::load_diary();
    diary.set_enabled(config.diary);
    diary.set_min_words(config.diary_min_words);
    diary.set_retention_days(
        (config.diary_retention_days > 0).then_some(config.diary_retention_days),
    );
    diary.set_skip_passwords(config.diary_skip_passwords);
    diary.retain(text_history::now_secs());
    let mut diary_capture = text_history::DiaryCapture::default();
    let capture_pause = Arc::new(AtomicU64::new(0));
    let clipboard_events = (config.diary && config.diary_clipboard).then(|| {
        let (sender, receiver) = std::sync::mpsc::channel();
        text_history::spawn_clipboard_events(sender, secure.clone(), Arc::clone(&capture_pause));
        receiver
    });
    let history = Arc::new(Mutex::new(text_history::load_history(&config)));
    if !config.clipboard_persist {
        text_history::remove_history_file(text_history::history_path());
    }
    if config.clipboard_history {
        text_history::spawn_clipboard_capture(
            Arc::clone(&history),
            secure.clone(),
            Arc::clone(&capture_pause),
            config.clipboard_persist,
        );
    }
    let mut guard = SyntheticGuard::new(Duration::from_millis(500));
    let mut last_context_check = Instant::now() - Duration::from_secs(1);
    type FieldFocusKey = (Option<u64>, Option<u32>, Option<PathBuf>, Option<String>);
    let mut last_field_focus: Option<FieldFocusKey> = None;
    let mut last_focus_xid = platform.active_window_xid();
    eprintln!(
        "ready; auto-switch: {}; exclusions: {}; press Ctrl+C to stop",
        if agent.auto_switch() { "on" } else { "off" },
        config.exclusions.len()
    );

    let mut queued: VecDeque<X11Event> = VecDeque::new();
    // A run of typed text whose conversion waits for the input to pause, so a
    // replacement never races the next keystroke.
    let mut deferred: Option<Deferred> = None;
    let mut word_offer: Option<WordOffer> = None;
    let mut clicks = ClickTracker::default();
    let mut pause_held = false;
    let mut power = PowerState::new();
    let mut indicator_secure = false;
    let mut auto_switch_last = agent.auto_switch();
    loop {
        if SHUTDOWN.load(Ordering::Relaxed) {
            return Ok(());
        }
        if let Some(commands) = &commands {
            while let Ok(command) = commands.try_recv() {
                match command {
                    IpcCommand::SwitchLayout(requested) => {
                        if let Some(id) = resolve_layout_request(&platform, &requested) {
                            match platform.set_layout(&id) {
                                Ok(()) => {}
                                Err(error) => {
                                    eprintln!("retype: could not switch layout: {error}")
                                }
                            }
                        }
                        refresh_tray_layout(&layout_state, &platform);
                        tray::refresh();
                    }
                    IpcCommand::ExpandSnippet(trigger) => {
                        match snippet_replacement(&config, &trigger) {
                            Some(replacement) => {
                                if let Err(error) =
                                    platform.replace_selection(&replacement, secure.is_terminal())
                                {
                                    eprintln!("retype: cannot insert the snippet: {error}");
                                }
                            }
                            None => notify_user(&format!("No snippet `{trigger}`")),
                        }
                    }
                    IpcCommand::Quit => return Ok(()),
                    IpcCommand::Restart => {
                        restart_self();
                        return Ok(());
                    }
                    IpcCommand::Settings(section) => open_settings_window(section.as_deref()),
                    IpcCommand::UpdateCheck => spawn_update_check(&config),
                    IpcCommand::Reload => {
                        config = load_runtime_config(config_path);
                        apply_reloaded_config(
                            &mut agent,
                            &config,
                            &auto_switch_state,
                            &autocorrect_state,
                            &sound_state,
                        );
                        hotkey_exclusions =
                            ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
                        grab_hotkeys(&mut platform, &config);
                        let show_indicator = config.indicator && config.floating_indicator;
                        platform.set_indicator_enabled(show_indicator);
                        platform.set_indicator_bright(config.indicator_bright);
                        platform.set_indicator_flags(config.indicator_flags);
                        platform.set_indicator_position(config.indicator_x, config.indicator_y);
                        platform.set_indicator_pinned(config.indicator_pinned);
                        platform.set_indicator_language(
                            config.ui_language == retype_config::UiLanguage::Ru,
                        );
                        if show_indicator {
                            if let Err(error) =
                                platform.show_indicator(auto_switch_state.load(Ordering::Relaxed))
                            {
                                eprintln!("retype: indicator unavailable: {error}");
                            }
                        }
                        if debug_enabled() {
                            eprintln!(
                                "retype: settings reloaded (auto-switch {}, autocorrect {}, sound {})",
                                config.auto_switch, config.autocorrect, config.sound
                            );
                        }
                        tray::refresh();
                    }
                }
            }
        }
        if let Some(events) = &clipboard_events {
            while let Ok(text) = events.try_recv() {
                if diary.record(text_history::now_secs(), None, None, &text) {
                    let _ = text_history::save_diary(&diary);
                }
            }
        }
        let shared = auto_switch_state.load(Ordering::Relaxed);
        if shared != agent.auto_switch() {
            agent.set_auto_switch(shared);
            let _ = platform.update_indicator(shared);
        }
        let shared_autocorrect = autocorrect_state.load(Ordering::Relaxed);
        if shared_autocorrect != agent.autocorrect() {
            agent.set_autocorrect(shared_autocorrect);
        }

        let event = if deferred.is_some() {
            match next_x11_event_timeout(&mut platform, &mut queued, REPLACEMENT_IDLE) {
                Ok(Some(event)) => event,
                Ok(None) => {
                    flush_x11_deferred(
                        &mut platform,
                        &mut guard,
                        &mut agent,
                        &secure,
                        &capture_pause,
                        field_text.as_ref(),
                        &mut deferred,
                    );
                    continue;
                }
                Err(error) => return x11_connection_lost(error),
            }
        } else {
            match next_x11_event_timeout(&mut platform, &mut queued, power.poll_interval()) {
                Ok(Some(event)) => event,
                Ok(None) => continue,
                Err(error) => return x11_connection_lost(error),
            }
        };
        if sound::enabled_for(sound::SoundEvent::KeyPress) {
            sound::play(sound::SoundEvent::KeyPress);
        }
        let raw = match event {
            X11Event::Key(raw) => raw,
            X11Event::Hotkey(id) => {
                if debug_enabled() {
                    eprintln!("retype: hotkey {id}");
                }
                if id == "save-selection" {
                    if secure.get() {
                        notify_user("Not while secure input is active");
                        continue;
                    }
                    let app = platform.foreground().ok();
                    let selection = platform.read_primary_selection().unwrap_or(None);
                    let saved = record_selection(
                        &mut diary,
                        selection,
                        app.as_ref().and_then(|app| app.process_name.as_deref()),
                        app.as_ref().and_then(|app| app.window_title.as_deref()),
                    );
                    if saved {
                        if let Err(error) = text_history::save_diary(&diary) {
                            eprintln!("retype: {error}");
                        }
                    } else {
                        notify_user("Nothing to save: select text and enable the diary");
                    }
                    continue;
                }
                if let Some(tool) = SelectionTool::from_hotkey(&id) {
                    if x11_wait_for_modifiers_released(
                        &mut platform,
                        &mut queued,
                        Duration::from_millis(500),
                    ) {
                        convert_selected_text(
                            &mut platform,
                            &mut guard,
                            &secure,
                            &hotkey_exclusions,
                            &config,
                            agent.pair(),
                            tool,
                        );
                    }
                    refresh_tray_layout(&layout_state, &platform);
                    continue;
                }
                if id == "search-selection" {
                    if secure.get() {
                        notify_user("Not while secure input is active");
                        continue;
                    }
                    search_for(
                        platform.read_primary_selection().unwrap_or(None),
                        &config.search_url,
                    );
                    continue;
                }
                if id == "paste-plain" {
                    if secure.get() {
                        notify_user("Not while secure input is active");
                        continue;
                    }
                    let text = retype_linux::clipboard::SystemClipboard::open()
                        .ok()
                        .and_then(|mut clipboard| clipboard.get_text().ok().flatten());
                    match text {
                        Some(text)
                            if !text.is_empty()
                                && x11_wait_for_modifiers_released(
                                    &mut platform,
                                    &mut queued,
                                    Duration::from_millis(500),
                                ) =>
                        {
                            let _ = platform.take_injected();
                            if let Err(error) = platform
                                .prepare_text(&text)
                                .and_then(|()| platform.send_paste(secure.is_terminal()))
                            {
                                eprintln!("retype: cannot paste: {error}");
                            }
                            arm_x11_guard(&mut platform, &mut guard);
                        }
                        _ => notify_user("The clipboard has no text"),
                    }
                    continue;
                }
                if id == "convert-clipboard" && secure.get() {
                    notify_user("Not while secure input is active");
                    continue;
                }
                if handle_app_hotkey(&id, &config) {
                    continue;
                }
                let hotkey_action = agent.on_hotkey(&id);
                if hotkey_action.is_none() && is_convert_hotkey(&id) {
                    report_unavailable(&id);
                }
                if let AgentAction::Switch {
                    target_language,
                    typed,
                    converted,
                    cursor_from_end,
                    ..
                } = hotkey_action
                {
                    // The manual action covers the same text.
                    deferred = None;
                    let released = x11_wait_for_modifiers_released(
                        &mut platform,
                        &mut queued,
                        Duration::from_millis(500),
                    );
                    let applied = released
                        && apply_switch(
                            &mut platform,
                            &mut guard,
                            &secure,
                            &capture_pause,
                            field_text.as_ref(),
                            PendingSwitch {
                                target_language,
                                typed,
                                converted,
                                cursor_from_end,
                                expected_window: None,
                                tail: String::new(),
                                final_language: None,
                            },
                        );
                    if !applied {
                        reset_x11_agent_to_actual(&platform, &mut agent);
                    }
                }
                if let Some(suggestion) = agent.take_suggestion() {
                    offer_suggestion(&suggestion);
                }
                auto_switch_state.store(agent.auto_switch(), Ordering::Relaxed);
                let _ = platform.update_indicator(agent.auto_switch());
                refresh_tray_layout(&layout_state, &platform);
                tray::refresh();
                continue;
            }
            X11Event::IndicatorClicked => {
                let auto = agent.auto_switch();
                handle_indicator_click(&mut platform, &mut agent, auto);
                refresh_tray_layout(&layout_state, &platform);
                continue;
            }
            X11Event::IndicatorMoved(x, y) => {
                config.indicator_x = x;
                config.indicator_y = y;
                if let Err(error) = config.save(config_path) {
                    eprintln!("retype: cannot save the indicator position: {error}");
                }
                continue;
            }
            X11Event::IndicatorPinned(pinned) => {
                config.indicator_pinned = pinned;
                if let Err(error) = config.save(config_path) {
                    eprintln!("retype: cannot save the indicator pin state: {error}");
                }
                continue;
            }
            X11Event::LayoutChanged(group) => {
                if let Some(language) = language_for_group(&platform, group) {
                    if debug_enabled() {
                        eprintln!("retype: layout changed to {language:?}");
                    }
                    agent.set_active_layout(&language);
                }
                let _ = platform.update_indicator(agent.auto_switch());
                refresh_tray_layout(&layout_state, &platform);
                continue;
            }
            X11Event::MouseButton(button) => {
                if button.pressed {
                    // The caret may have moved: neither the token mirror nor
                    // the previous switch's undo can be trusted anymore.
                    if let Ok(app) = platform.foreground() {
                        agent.set_context(&app);
                    }
                    agent.on_pointer_click();
                    if deferred.is_some() {
                        let actual = platform.active_layout().ok().and_then(|l| l.language);
                        drop_deferred(&mut agent, &mut deferred, actual);
                    }
                }
                // A double click selects a word, which most toolkits put in
                // PRIMARY: search it, as the original does on macOS.
                if clicks.register(button.button, button.pressed, Instant::now()) {
                    match platform.read_primary_selection() {
                        Ok(selection) => {
                            search_for(selection, &config.search_url);
                        }
                        Err(error) => eprintln!("retype: {error}"),
                    }
                }
                continue;
            }
        };

        if last_context_check.elapsed() >= Duration::from_millis(250) {
            last_context_check = Instant::now();
            if let Ok(app) = platform.foreground() {
                secure.set_terminal(is_terminal_app(&app));
                let focus = (
                    app.window_id,
                    app.process_id,
                    app.executable.clone(),
                    app.process_name.clone(),
                );
                if last_field_focus.as_ref() != Some(&focus) {
                    last_field_focus = Some(focus);
                    if let Some(field) = &field_text {
                        field.invalidate();
                    }
                }
                if debug_enabled() {
                    eprintln!(
                        "retype: foreground exe={:?} title_present={}",
                        app.executable,
                        app.window_title.is_some()
                    );
                }
                diary_capture.set_context(
                    app.executable.as_deref().and_then(|path| path.to_str()),
                    app.window_title.as_deref(),
                );
                agent.set_context(&app);
                restore_app_layout(&config, &mut layout_memory, app.process_id, &mut platform);
            } else {
                secure.set_terminal(false);
            }
        }

        if debug_enabled() {
            // Key codes only: the character is never logged.
            eprintln!(
                "retype: raw key {} {} {}",
                raw.keycode,
                if raw.pressed { "down" } else { "up" },
                if raw.synthetic { "synthetic" } else { "user" }
            );
        }
        let signature = if raw.synthetic {
            KeySignature::new(raw.keycode as u32, raw.pressed)
        } else {
            KeySignature::user(raw.keycode as u32, raw.pressed)
        };
        if guard.should_drop(signature, Instant::now()) {
            if debug_enabled() {
                eprintln!(
                    "retype: guard dropped key {} {} (still armed: {})",
                    raw.keycode,
                    if raw.pressed { "down" } else { "up" },
                    guard.is_armed()
                );
            }
            continue;
        }
        platform.track_key(raw);

        // One cheap X11 property read per key press catches a mouse focus
        // switch immediately instead of mixing words across 250 ms.
        if raw.pressed {
            let window_xid = platform.active_window_xid();
            if window_xid != last_focus_xid {
                last_focus_xid = window_xid;
                if let Ok(app) = platform.foreground() {
                    agent.set_context(&app);
                } else {
                    agent.reset();
                }
                if deferred.is_some() {
                    let actual = platform.active_layout().ok().and_then(|l| l.language);
                    drop_deferred(&mut agent, &mut deferred, actual);
                }
            }
        }

        let event = platform.translate(raw);
        if event.key == Key::Pause && !event.pressed {
            pause_held = false;
        }
        let own_hotkey =
            config.hotkeys.iter().filter_map(|(_, c)| *c).any(|chord| {
                chord.matches(&event.key, event.ctrl, event.alt, event.shift, event.meta)
            });
        // An unbound Pause switches to the other layout, like the original's
        // layout key. A configured Pause chord arrives as a Hotkey event and
        // must not also switch the layout here. One switch per press.
        if event.pressed
            && event.key == Key::Pause
            && !event.ctrl
            && !event.alt
            && !event.shift
            && !event.meta
            && !own_hotkey
            && !pause_held
        {
            pause_held = true;
            if let Some(id) = resolve_layout_request(&platform, "next") {
                match platform.set_layout(&id) {
                    Ok(()) => {}
                    Err(error) => eprintln!("retype: could not switch layout: {error}"),
                }
                let _ = platform.update_indicator(agent.auto_switch());
                refresh_tray_layout(&layout_state, &platform);
            }
            continue;
        }
        let shared = auto_switch_state.load(Ordering::Relaxed);
        if shared != agent.auto_switch() {
            agent.set_auto_switch(shared);
            let _ = platform.update_indicator(shared);
        }
        agent.set_secure(secure.get());

        // Only presses change the text: X11 delivers releases too.
        let mut discard_deferred = false;
        if event.pressed {
            if event.ctrl || event.alt || event.meta {
                // A modified key can edit more than the mirror shows
                // (Ctrl+Backspace deletes a word), so the mirror is unusable.
                discard_deferred = true;
            } else if let Some(pending) = deferred.as_mut() {
                if pending.sealed {
                    // The token is complete: later text belongs to another
                    // token. Merging it would make the burst delete it.
                    discard_deferred = true;
                } else {
                    match &event.key {
                        Key::Char(c) => pending.push(*c),
                        Key::Space => pending.push(' '),
                        // The user is editing: applying the run afterwards would
                        // retype the word and undo their deletion.
                        Key::Backspace
                        | Key::Enter
                        | Key::Tab
                        | Key::ArrowLeft
                        | Key::ArrowRight
                        | Key::ArrowUp
                        | Key::ArrowDown
                        | Key::Escape => discard_deferred = true,
                        _ => {}
                    }
                }
            }
        }
        if discard_deferred {
            let actual = platform
                .active_layout()
                .ok()
                .and_then(|layout| layout.language);
            drop_deferred(&mut agent, &mut deferred, actual);
        }

        if needs_layout_sync(&event.key) {
            let auto = agent.auto_switch();
            sync_layout(&mut platform, &mut agent, auto, &layout_state);
        }

        if event.pressed && own_hotkey && !matches!(event.key, Key::Modifier(_)) {
            // A Retype hotkey chord is handled by the Hotkey event: do not
            // feed its letter into the token mirror or cancel pending undo.
            continue;
        }
        let key = event.key.clone();
        let layout_before = agent.active_layout().to_string();
        if debug_enabled() {
            // The character itself is text: only the explicit text switch
            // may put it in a log (the Wayland loop logs categories only).
            let character = match &key {
                Key::Char(c) if debug_text_enabled() => format!("Some({c:?})"),
                Key::Char(_) => format!("Some(hidden{})", script_label(&key)),
                _ => "None".to_string(),
            };
            eprintln!(
                "retype: key={} shift={} char={character}",
                key_label(&key),
                event.shift,
            );
        }
        // Escape right after a switch cancels it, until more text arrives.
        let action = if key == Key::Escape && agent.can_undo() {
            agent.on_hotkey("undo-conversion")
        } else if is_editing_chord(&event.key, event.ctrl, event.alt, event.meta) && !own_hotkey {
            agent.on_editing_shortcut();
            AgentAction::None
        } else {
            let action = agent.on_key(event);
            offer_word(&mut agent, &config, &mut word_offer);
            action
        };
        if auto_switch_last != agent.auto_switch() {
            auto_switch_last = agent.auto_switch();
            eprintln!(
                "retype: automatic switching {}",
                if auto_switch_last { "on" } else { "off" }
            );
        }
        if debug_enabled() {
            match &action {
                AgentAction::None => {}
                AgentAction::Switch {
                    typed,
                    converted,
                    early,
                    ..
                } => eprintln!(
                    "retype: agent switch {} -> {} chars (early: {early}), \
                     layout {layout_before} -> {}, script {}",
                    typed.chars().count(),
                    converted.chars().count(),
                    agent.active_layout(),
                    text_shape(typed)
                ),
                AgentAction::SwitchLayout { target_language } => {
                    eprintln!("retype: agent layout switch to {target_language}")
                }
            }
        }
        if secure.get() {
            // Never keep what was typed into a password field or the lock
            // screen, not even partially.
            diary_capture.reset();
        } else if diary.enabled()
            && (!agent.is_excluded() || config.diary_in_excluded)
            && feed_diary(&key, &action, &mut diary_capture, &mut diary)
        {
            let _ = text_history::save_diary(&diary);
        }

        if let AgentAction::SwitchLayout { target_language } = &action {
            if debug_enabled() {
                eprintln!("retype: short press -> {target_language}");
            }
            if let Some(layout) = group_for_language(&platform, target_language) {
                match platform.set_layout(&layout) {
                    Ok(()) => play_layout_sound(target_language),
                    Err(error) => eprintln!("retype: could not switch layout: {error}"),
                }
                let _ = platform.update_indicator(agent.auto_switch());
                refresh_tray_layout(&layout_state, &platform);
            }
        }
        if let AgentAction::Switch {
            target_language,
            typed,
            converted,
            cursor_from_end,
            early,
            ..
        } = action
        {
            let at_boundary = match deferred.as_mut() {
                Some(pending) => {
                    pending.apply(&target_language, &typed, &converted, cursor_from_end);
                    pending.sealed |= !early;
                    pending.tail.is_empty()
                }
                None => {
                    deferred = Some(
                        Deferred::new(target_language, &typed, &converted, cursor_from_end, !early)
                            .with_window_id(Some(u64::from(platform.active_window_xid()))),
                    );
                    true
                }
            };
            // At a boundary there is nothing unconverted after the word, so
            // the replacement is exact. Run it as soon as the key that ended
            // the word comes up, but only after a short quiet window: the
            // edit deletes text at the caret and must not race the next key.
            if at_boundary
                && x11_wait_for_release(&mut platform, &mut queued, raw.keycode)
                && x11_input_is_quiet(&mut platform, &mut queued)
            {
                flush_x11_deferred(
                    &mut platform,
                    &mut guard,
                    &mut agent,
                    &secure,
                    &capture_pause,
                    field_text.as_ref(),
                    &mut deferred,
                );
                let _ = platform.update_indicator(agent.auto_switch());
                refresh_tray_layout(&layout_state, &platform);
            }
        }

        // The secure state can change while the event is handled (a
        // password-shaped token, a focus change), so publish it before the
        // loop blocks again.
        if agent.is_secure() != indicator_secure {
            indicator_secure = agent.is_secure();
            let _ = platform.set_indicator_secure(indicator_secure);
        }
    }
}

/// Run without input access: hotkeys come from the GlobalShortcuts portal.
///
/// Automatic switching needs key capture and is reported as unavailable. The
/// tray, settings, layout switching through XWayland, and clipboard actions
/// keep working.
pub(crate) fn run_portal(config_path: Option<&std::path::Path>) -> Result<(), Box<dyn Error>> {
    let Some(instance) = claim_instance()? else {
        return Ok(());
    };
    let commands = instance.command_listener().map(start_ipc_commands);
    install_shutdown_handlers();
    let mut config = load_runtime_config(config_path);
    configure_sounds(&config);
    spawn_update_check(&config);

    let exclusions = ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
    let mut agent = Agent::new(exclusions).with_auto_switch(config.auto_switch);
    configure_agent(&mut agent, &config);
    apply_layout_pair(&mut agent, &config);
    let auto_switch_state = Arc::new(AtomicBool::new(agent.auto_switch()));
    let sound_state = Arc::new(AtomicBool::new(config.sound));
    let autocorrect_state = Arc::new(AtomicBool::new(config.autocorrect));
    let layout_state = Arc::new(Mutex::new(String::from("?")));

    // Layouts and switching still work through XWayland when it is present.
    let mut x11 = retype_linux::X11Platform::connect().ok();
    if let Some(platform) = &x11 {
        if let Ok(active) = platform.active_layout() {
            if let Some(language) = active.language {
                agent.set_active_layout(&language);
            }
        }
        refresh_tray_layout(&layout_state, platform);
    }
    let layouts: Vec<(String, String)> = x11
        .as_ref()
        .and_then(|platform| platform.layouts().ok())
        .unwrap_or_default()
        .into_iter()
        .map(|layout| {
            let label = layout.language.unwrap_or(layout.name).to_uppercase();
            (layout.id, label)
        })
        .collect();
    if config.indicator {
        if let Err(error) = tray::spawn(
            Arc::clone(&auto_switch_state),
            Arc::clone(&sound_state),
            Arc::clone(&autocorrect_state),
            Arc::clone(&layout_state),
            layouts,
            config.ui_language,
            config_path.map(std::path::Path::to_path_buf),
        ) {
            eprintln!("retype: tray unavailable: {error}");
        }
    }

    let shortcuts: Vec<(String, String)> = config
        .hotkeys
        .iter()
        .filter_map(|(id, chord)| {
            chord.map(|chord| (id.clone(), format!("Retype: {id} ({chord})")))
        })
        .collect();
    let portal = if shortcuts.is_empty() {
        eprintln!(
            "retype {VERSION}: no hotkeys configured for the portal; IPC and tray stay active"
        );
        None
    } else {
        match retype_wayland::portal::GlobalShortcuts::connect_with_cancel(
            &shortcuts,
            Some(&SHUTDOWN),
        ) {
            Ok(portal) => Some(portal),
            Err(_error) if SHUTDOWN.load(Ordering::Relaxed) => return Ok(()),
            Err(error) => return Err(Box::new(error)),
        }
    };

    eprintln!(
        "retype {VERSION}: no input access; hotkeys use the GlobalShortcuts portal \
         and automatic switching is unavailable"
    );

    let mut power = PowerState::new();
    loop {
        if SHUTDOWN.load(Ordering::Relaxed) {
            return Ok(());
        }
        if let Some(commands) = &commands {
            while let Ok(command) = commands.try_recv() {
                match command {
                    IpcCommand::SwitchLayout(requested) => {
                        if let Some(platform) = &mut x11 {
                            if let Some(id) = resolve_layout_request(platform, &requested) {
                                if let Err(error) = platform.set_layout(&id) {
                                    eprintln!("retype: could not switch layout: {error}");
                                }
                            }
                            refresh_tray_layout(&layout_state, platform);
                        }
                        tray::refresh();
                    }
                    IpcCommand::ExpandSnippet(trigger) => {
                        match (x11.as_mut(), snippet_replacement(&config, &trigger)) {
                            (Some(platform), Some(replacement)) => {
                                if let Err(error) = platform.replace_selection(&replacement, false)
                                {
                                    eprintln!("retype: cannot insert the snippet: {error}");
                                }
                            }
                            (None, Some(_)) => {
                                notify_user("Cannot insert text without input access")
                            }
                            (_, None) => notify_user(&format!("No snippet `{trigger}`")),
                        }
                    }
                    IpcCommand::Quit => return Ok(()),
                    IpcCommand::Restart => {
                        restart_self();
                        return Ok(());
                    }
                    IpcCommand::Settings(section) => open_settings_window(section.as_deref()),
                    IpcCommand::UpdateCheck => spawn_update_check(&config),
                    IpcCommand::Reload => {
                        config = load_runtime_config(config_path);
                        apply_reloaded_config(
                            &mut agent,
                            &config,
                            &auto_switch_state,
                            &autocorrect_state,
                            &sound_state,
                        );
                        tray::refresh();
                    }
                }
            }
        }
        let next = match portal.as_ref() {
            Some(portal) => portal.next_activation_timeout(power.poll_interval()),
            None => {
                thread::sleep(power.poll_interval());
                None
            }
        };
        let Some(id) = next else {
            continue;
        };
        if SelectionTool::from_hotkey(&id).is_some() {
            notify_user("Selection conversion needs input access");
            continue;
        }
        if handle_app_hotkey(&id, &config) {
            continue;
        }
        match agent.on_hotkey(&id) {
            AgentAction::None => {}
            _ => notify_user("This action needs input access"),
        }
        auto_switch_state.store(agent.auto_switch(), Ordering::Relaxed);
        tray::refresh();
    }
}

/// Next X11 event, or `None` when `timeout` passes with no event.
///
/// The connection has no timeout of its own here, so poll in small steps:
/// 5 ms is far below a typing pause and costs nothing while idle.
pub(crate) fn next_x11_event_timeout(
    platform: &mut X11Platform,
    queued: &mut VecDeque<X11Event>,
    timeout: Duration,
) -> PlatformResult<Option<X11Event>> {
    if let Some(event) = queued.pop_front() {
        return Ok(Some(event));
    }
    if let Some(event) = platform.poll_event()? {
        return Ok(Some(event));
    }
    let deadline = Instant::now() + timeout;
    // Back off while nothing happens: the poll is a syscall, and an idle
    // daemon does not need 200 of them per second. The first checks stay
    // fast so typing is not delayed.
    let mut pause = Duration::from_millis(2);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        thread::sleep(remaining.min(pause));
        pause = (pause * 2).min(Duration::from_millis(20));
        if let Some(event) = platform.poll_event()? {
            return Ok(Some(event));
        }
    }
}

/// Wait for the key that ended the token to come up.
///
/// A press injected for a key that is still held is swallowed by the X
/// server, so the last character of the replacement would never arrive.
/// Returns false as soon as newer input arrives: that run is mirrored first
/// and the idle wait takes over.
pub(crate) fn x11_wait_for_release(
    platform: &mut X11Platform,
    queued: &mut VecDeque<X11Event>,
    trigger: u8,
) -> bool {
    let deadline = Instant::now() + Duration::from_millis(1000);
    loop {
        // Never take an event out of the connection without room for it:
        // dropping it would lose the user's key.
        while queued.len() < DEFERRED_EVENT_QUEUE_LIMIT {
            match platform.poll_event() {
                Ok(Some(event)) => queued.push_back(event),
                Ok(None) | Err(_) => break,
            }
        }
        if queued.len() >= DEFERRED_EVENT_QUEUE_LIMIT {
            eprintln!("retype: deferred X11 event queue overflow; replacement abandoned");
            return false;
        }
        let mut released = false;
        for event in queued.iter() {
            match event {
                X11Event::Key(raw) => {
                    // The main loop tracks these again when it reads them;
                    // tracking is idempotent and keeps the held set current.
                    // Never filter by `raw.synthetic` here: XTEST keyboards
                    // mark user-injected test keys synthetic too, and their
                    // releases must clear keys already added to `held`.
                    platform.track_key(*raw);
                    if raw.keycode == trigger {
                        released |= !raw.pressed;
                    } else if raw.pressed {
                        return false;
                    }
                }
                X11Event::Hotkey(_) => return false,
                _ => {}
            }
        }
        if released && !platform.key_held() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

/// True when no key press arrives in a short window (X11).
///
/// A replacement deletes text at the caret, so it must not start while the
/// user is still typing: the backspaces would delete the newer characters.
pub(crate) fn x11_input_is_quiet(
    platform: &mut X11Platform,
    queued: &mut VecDeque<X11Event>,
) -> bool {
    if platform.key_held() {
        return false;
    }
    thread::sleep(Duration::from_millis(12));
    // Leave the remaining events in the connection when the queue is full.
    while queued.len() < DEFERRED_EVENT_QUEUE_LIMIT {
        match platform.poll_event() {
            Ok(Some(event)) => queued.push_back(event),
            Ok(None) | Err(_) => break,
        }
    }
    if queued.len() >= DEFERRED_EVENT_QUEUE_LIMIT {
        return false;
    }
    !platform.key_held()
        && !queued.iter().any(|event| {
            matches!(event, X11Event::Key(raw) if raw.pressed)
                || matches!(event, X11Event::Hotkey(_))
        })
}

#[cfg(any())]
fn unused_quiet_old(platform: &mut X11Platform, queued: &mut VecDeque<X11Event>) -> bool {
    !platform.key_held()
        && !queued.iter().any(|event| {
            matches!(event, X11Event::Key(raw) if raw.pressed)
                || matches!(event, X11Event::Hotkey(_))
        })
}

/// Pure predicate for non-hotkey shortcuts that move the caret or edit text.
fn is_editing_chord(key: &Key, ctrl: bool, alt: bool, meta: bool) -> bool {
    let _ = alt;
    (ctrl || meta)
        && matches!(
            key,
            Key::Char('v' | 'V' | 'x' | 'X' | 'z' | 'Z' | 'a' | 'A' | 'u' | 'U' | 'y' | 'Y')
                | Key::Backspace
        )
}

/// Wait until user keys and modifiers are physically released, or new text
/// arrives / deadline expires. Events are queued, never dropped.
fn x11_wait_for_modifiers_released(
    platform: &mut X11Platform,
    queued: &mut VecDeque<X11Event>,
    timeout: Duration,
) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        while queued.len() < DEFERRED_EVENT_QUEUE_LIMIT {
            match platform.poll_event() {
                Ok(Some(event)) => queued.push_back(event),
                Ok(None) | Err(_) => break,
            }
        }
        if !platform.key_held() {
            return true;
        }
        if queued
            .iter()
            .any(|event| matches!(event, X11Event::Key(raw) if raw.pressed && !raw.synthetic))
        {
            return false;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(3));
    }
}

/// Arm/append synthetic events of an X11 paste chord with the guard.
fn arm_x11_guard(platform: &mut X11Platform, guard: &mut SyntheticGuard) {
    let injected = platform.take_injected();
    guard.append(
        injected
            .into_iter()
            .map(|key| KeySignature::new(key.keycode as u32, key.pressed)),
        Instant::now(),
    );
}

/// Restore agent mirror to the layout that the X server actually reports.
fn reset_x11_agent_to_actual(platform: &X11Platform, agent: &mut Agent) {
    let language = platform
        .active_layout()
        .ok()
        .and_then(|layout| layout.language);
    agent.reset();
    if let Some(language) = language {
        agent.set_active_layout(&language);
    }
}

/// Apply a deferred X11 replacement once the input is idle and no key is held.
///
/// A press injected for a key that is still held is swallowed by the X
/// server, so the last character of the replacement would never arrive.
pub(crate) fn flush_x11_deferred(
    platform: &mut X11Platform,
    guard: &mut SyntheticGuard,
    agent: &mut Agent,
    secure: &secure_input::SharedSecureInput,
    capture_pause: &AtomicU64,
    field_text: Option<&field_text::FieldText>,
    deferred: &mut Option<Deferred>,
) {
    let Some(pending) = deferred.take() else {
        return;
    };
    if !pending.valid {
        eprintln!("retype: X11 deferred mirror drifted; dropping the pending run");
        reset_x11_agent_to_actual(platform, agent);
        return;
    }
    if pending.window_id.is_some()
        && pending.window_id != Some(u64::from(platform.active_window_xid()))
    {
        eprintln!("retype: X11 focus moved away from the pending run; dropping it");
        reset_x11_agent_to_actual(platform, agent);
        return;
    }
    let resume = (!pending.tail.is_empty()).then(|| {
        Deferred::resume(pending.target_language.clone(), pending.tail.clone())
            .with_window_id(pending.window_id)
    });
    if pending.raw.is_empty() || pending.raw == pending.converted {
        *deferred = resume;
        return;
    }
    // Direct typing cannot reproduce the tail in the target layout; rather
    // than parking forever (and silently losing it later), drop this run and
    // keep the agent mirror consistent with the field.
    if !pending.tail.is_empty() {
        eprintln!("retype: dropping X11 run with unconverted tail; mirror resynced");
        reset_x11_agent_to_actual(platform, agent);
        return;
    }
    if platform.key_held() {
        // Wait for the release: the next event re-arms the idle wait.
        if debug_enabled() {
            eprintln!("retype: X11 deferred waits: a user key is still held");
        }
        *deferred = Some(pending);
        return;
    }
    if debug_enabled() {
        eprintln!(
            "retype: deferred replacement {} -> {} chars",
            pending.raw.chars().count(),
            pending.converted.chars().count()
        );
    }
    let mut attempt = pending;
    let _ = attempt.convert_trailing_tail(agent.pair(), agent.detector());
    let applied = apply_switch(
        platform,
        guard,
        secure,
        capture_pause,
        field_text,
        PendingSwitch {
            target_language: attempt.target_language,
            typed: attempt.raw,
            converted: attempt.converted,
            cursor_from_end: attempt.cursor_from_end,
            expected_window: attempt.window_id,
            tail: attempt.tail.clone(),
            final_language: None,
        },
    );
    if !applied {
        // The engine committed the layout before injection; put its view back
        // to what the field and OS really have.
        reset_x11_agent_to_actual(platform, agent);
    }
}

/// Apply a tool to the selection, or return `None` to do nothing.
pub(crate) fn converted_selection(
    tool: SelectionTool,
    selection: Option<String>,
    from: Option<String>,
    pair: &LayoutPair,
) -> Option<String> {
    let selection = selection?;
    match tool.apply_with_pair(&selection, from.as_deref(), pair) {
        Ok(converted) => converted,
        Err(error) => {
            eprintln!("retype: {error}");
            None
        }
    }
}

/// Forcibly convert the selected text to the other layout and paste it back.
pub(crate) fn convert_selected_text(
    platform: &mut X11Platform,
    guard: &mut SyntheticGuard,
    secure: &secure_input::SharedSecureInput,
    exclusions: &ExclusionSet,
    config: &Config,
    pair: &LayoutPair,
    tool: SelectionTool,
) {
    if secure.get() {
        return;
    }
    if exclusions.hard() {
        if let Ok(app) = platform.foreground() {
            if exclusions.is_excluded(&app) {
                return;
            }
        }
    }
    let selection = match platform.read_primary_selection() {
        Ok(selection) => selection,
        Err(error) => {
            eprintln!("retype: {error}");
            return;
        }
    };
    let from = platform
        .active_layout()
        .ok()
        .and_then(|layout| layout.language);
    if let Some(converted) = converted_selection(tool, selection, from, pair) {
        let _ = platform.take_injected();
        match platform.replace_selection(&converted, secure.is_terminal()) {
            Ok(()) => {
                arm_x11_guard(platform, guard);
                sound::play(sound::SoundEvent::Selection);
                if config.selection_layout {
                    switch_layout_for_text(platform, &converted);
                }
            }
            Err(error) => eprintln!("retype: cannot replace selection: {error}"),
        }
    }
}

/// Switch to the layout of `text`, by its script, when possible.
fn switch_layout_for_text(platform: &mut impl LayoutController, text: &str) {
    let Some(target) = text_language(text) else {
        return;
    };
    if let Some(id) = group_for_text_language(platform, target) {
        if let Err(error) = platform.set_layout(&id) {
            eprintln!("retype: could not switch layout: {error}");
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextScript {
    Latin,
    Cyrillic,
}

/// Layout language hint for `text`, by the script of its last letters.
///
/// The last script is what the user will most likely type next. For Cyrillic,
/// Ukrainian-specific letters are distinguished; other Cyrillic is reported as
/// generic Cyrillic so a configured non-ru Cyrillic layout can be selected.
pub(crate) fn text_language(text: &str) -> Option<&'static str> {
    let mut script: Option<TextScript> = None;
    let mut cyrillic_hint: Option<&'static str> = None;
    for c in text.chars() {
        if matches!(c, 'і' | 'ї' | 'є' | 'ґ' | 'І' | 'Ї' | 'Є' | 'Ґ') {
            script = Some(TextScript::Cyrillic);
            cyrillic_hint = Some("uk");
        } else if matches!(c, 'ё' | 'ъ' | 'ы' | 'э' | 'Ё' | 'Ъ' | 'Ы' | 'Э') {
            script = Some(TextScript::Cyrillic);
            cyrillic_hint = Some("ru");
        } else if ('\u{0400}'..='\u{04ff}').contains(&c) {
            script = Some(TextScript::Cyrillic);
            if cyrillic_hint.is_none() {
                // Backward-compatible default for ambiguous Cyrillic.
                cyrillic_hint = Some("ru");
            }
        } else if c.is_ascii_alphabetic() || ('\u{00C0}'..='\u{024F}').contains(&c) {
            // Latin letters, including extended Latin (de/fr/pl/...).
            script = Some(TextScript::Latin);
            cyrillic_hint = None;
        }
    }
    match script {
        Some(TextScript::Latin) => Some("latin"),
        Some(TextScript::Cyrillic) => Some(cyrillic_hint.unwrap_or("ru")),
        None => None,
    }
}

fn group_for_text_language(platform: &impl LayoutController, hint: &str) -> Option<String> {
    let layouts = platform.layouts().ok()?;
    if let Some(id) = group_for_language(platform, hint) {
        return Some(id);
    }
    match hint {
        "uk" | "ru" | "cyrillic" => layouts
            .into_iter()
            .find(|layout| {
                matches!(
                    layout.language.as_deref(),
                    Some("ru" | "uk" | "be" | "bg" | "sr" | "mk" | "kk" | "ky" | "mn")
                )
            })
            .map(|layout| layout.id),
        "latin" => layouts
            .into_iter()
            .find(|layout| {
                matches!(
                    layout.language.as_deref(),
                    Some(
                        "en" | "de"
                            | "fr"
                            | "es"
                            | "it"
                            | "pt"
                            | "pl"
                            | "nl"
                            | "tr"
                            | "sv"
                            | "cs"
                            | "ro"
                            | "hu"
                            | "fi"
                            | "da"
                    )
                )
            })
            .map(|layout| layout.id),
        _ => None,
    }
}

/// Wayland variant of [`convert_selected_text`].
pub(crate) fn convert_selected_text_wayland(
    input: &mut WaylandInput,
    secure: &secure_input::SharedSecureInput,
    exclusions: &ExclusionSet,
    config: &Config,
    pair: &LayoutPair,
    tool: SelectionTool,
) {
    if secure.get() {
        return;
    }
    if exclusions.hard() {
        if let Ok(app) = input.foreground() {
            if exclusions.is_excluded(&app) {
                return;
            }
        }
    }
    let selection = match input.read_primary_selection() {
        Ok(selection) => selection,
        Err(error) => {
            eprintln!("retype: {error}");
            return;
        }
    };
    let from = input
        .active_layout()
        .ok()
        .and_then(|layout| layout.language);
    if let Some(converted) = converted_selection(tool, selection, from, pair) {
        input.set_paste_shortcut(if secure.is_terminal() {
            PasteShortcut::CtrlShiftV
        } else {
            config.paste_shortcut
        });
        match input.replace_selection(&converted) {
            Ok(()) => {
                sound::play(sound::SoundEvent::Selection);
                if config.selection_layout {
                    switch_layout_for_text(input, &converted);
                }
            }
            Err(error) => eprintln!("retype: cannot replace selection: {error}"),
        }
    }
}

pub(crate) fn handle_indicator_click(
    platform: &mut X11Platform,
    agent: &mut Agent,
    auto_switch: bool,
) {
    let Ok(group) = platform.active_group() else {
        return;
    };
    let count = platform.layouts().map(|layouts| layouts.len()).unwrap_or(0);
    if count == 0 {
        return;
    }
    let next = (group + 1) % count;
    if platform.set_group(next).is_ok() {
        if let Some(language) = language_for_group(platform, next) {
            agent.set_active_layout(&language);
        }
        let _ = platform.update_indicator(auto_switch);
    }
}

pub(crate) fn sync_layout(
    platform: &mut X11Platform,
    agent: &mut Agent,
    auto_switch: bool,
    layout_state: &Arc<Mutex<String>>,
) {
    if let Ok(group) = platform.refresh_group() {
        if let Some(language) = language_for_group(platform, group) {
            if debug_enabled() {
                eprintln!("retype: layout synced to {language:?}");
            }
            agent.set_active_layout(&language);
        }
        let _ = platform.update_indicator(auto_switch);
        refresh_tray_layout(layout_state, platform);
    }
}

/// Follow the compositor layout between key events.
///
/// On Wayland the layout can change (Super+Space) without any key reaching
/// the daemon, so the tray and the agent would keep the previous group. The
/// exact per-window source is a cheap file read; without it the poll would
/// spawn `gsettings`, so only key events refresh the group then.
pub(crate) fn poll_layout_group(
    input: &mut WaylandInput,
    agent: &mut Agent,
    layout_state: &Arc<Mutex<String>>,
) {
    if let Ok(active) = input.active_layout() {
        // Observe only: never latch XWayland's group from background polling.
        // Retype mirrors XWayland once only when IT switches the layout.
        if let Some(language) = active.language {
            agent.set_active_layout(&language);
        }
    }
    refresh_tray_layout(layout_state, input);
}

pub(crate) fn refresh_tray_layout(state: &Arc<Mutex<String>>, platform: &impl LayoutController) {
    if let Ok(layout) = platform.active_layout() {
        // The id, not the label: two layouts can share a language label.
        let changed = if let Ok(mut current) = state.lock() {
            let changed = *current != layout.id;
            *current = layout.id.clone();
            changed
        } else {
            false
        };
        if changed {
            tray::refresh();
        }
    }
}

/// Whether this key ends a token or changes context, so the active layout
/// must be refreshed before the agent evaluates it.
pub(crate) fn needs_layout_sync(key: &Key) -> bool {
    match key {
        Key::Space | Key::Enter | Key::Tab => true,
        Key::Char(c) => retype_core::buffer::is_token_terminator(*c),
        _ => false,
    }
}

pub(crate) fn language_for_group(platform: &impl LayoutController, group: usize) -> Option<String> {
    platform.layouts().ok()?.get(group)?.language.clone()
}

pub(crate) fn group_for_language(
    platform: &impl LayoutController,
    language: &str,
) -> Option<String> {
    platform
        .layouts()
        .ok()?
        .into_iter()
        .find(|layout| layout.language.as_deref() == Some(language))
        .map(|layout| layout.id)
}

/// Restore the layout remembered for the newly focused application.
pub(crate) fn restore_app_layout<L: LayoutController>(
    config: &Config,
    memory: &mut LayoutMemory,
    process_id: Option<u32>,
    platform: &mut L,
) {
    if !config.per_app_layout {
        return;
    }
    let Some(process_id) = process_id else {
        return;
    };
    if memory.is_current(process_id) {
        return;
    }
    let Ok(active) = platform.active_layout() else {
        return;
    };
    if let Some(remembered) = memory.focus(process_id, &active.id) {
        if remembered != active.id {
            let _ = platform.set_layout(&remembered);
        }
    }
}

pub(crate) fn debug_enabled() -> bool {
    std::env::var_os("RETYPE_DEBUG").is_some()
}

/// Whether typed text may appear in debug output.
pub(crate) fn debug_text_enabled() -> bool {
    std::env::var_os("RETYPE_DEBUG_TEXT").is_some()
}

/// Early decisions are safe on Wayland only in direct layout-switch mode with
/// the exact per-window layout source.
fn wayland_early_switch_enabled(config: &Config) -> bool {
    config.early_switch
        && config.injection == InjectionMode::LayoutSwitch
        && retype_wayland::layout_group::exact_source_available()
}

pub(crate) fn run_wayland(config_path: Option<&std::path::Path>) -> Result<(), Box<dyn Error>> {
    let Some(instance) = claim_instance()? else {
        return Ok(());
    };
    let commands = instance.command_listener().map(start_ipc_commands);
    install_shutdown_handlers();
    let mut config = load_runtime_config(config_path);
    configure_sounds(&config);
    spawn_update_check(&config);
    let exclusions = ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
    let mut context_exclusions = exclusions.clone();
    let mut agent =
        Agent::new_with_detector(exclusions, dictionaries::detector_for_config(&config))
            .with_auto_switch(config.auto_switch);
    agent.set_autocorrect(config.autocorrect);
    agent.set_autocorrect_caps(config.autocorrect_caps);
    agent.set_autocorrect_abbreviations(config.autocorrect_abbreviations);
    agent.set_autocorrect_nearest(config.autocorrect_nearest);
    agent.set_snippets(SnippetSet::new(
        config
            .snippets
            .iter()
            .map(|snippet| {
                let mut entry = Snippet::new(snippet.trigger.clone(), snippet.replacement.clone());
                entry.enabled = snippet.enabled;
                entry
            })
            .collect(),
    ));
    agent.set_snippet_trigger(config.snippet_trigger);
    agent.set_snippet_terminators(HashSet::from([' ']));
    configure_agent(&mut agent, &config);
    apply_layout_pair(&mut agent, &config);
    let mut layout_memory = LayoutMemory::default();
    let auto_switch_state = Arc::new(AtomicBool::new(agent.auto_switch()));
    let sound_state = Arc::new(AtomicBool::new(config.sound));
    let autocorrect_state = Arc::new(AtomicBool::new(config.autocorrect));
    let layout_state = Arc::new(Mutex::new(String::from("?")));
    let mut input = WaylandInput::open()?;
    if input.owns_input() {
        // Enter and Tab are held until the token is decided, so a word typed
        // right before sending a message still converts, and a snippet can
        // expand on them without retyping the terminator.
        agent.set_switch_terminators(HashSet::from([' ', '\n', '\t']));
        agent.set_snippet_terminators(HashSet::from([' ', '\n', '\t']));
    } else if matches!(
        config.snippet_trigger,
        SnippetTrigger::Enter | SnippetTrigger::Tab
    ) {
        eprintln!(
            "retype: snippet-trigger={} needs input ownership; \
             space and the expand-snippet hotkey work on this backend",
            config.snippet_trigger
        );
    }
    input.set_paste_shortcut(config.paste_shortcut);
    input.set_injection_mode(config.injection);
    input.set_layout_switch(config.layout_switch);
    input.set_unreachable_paste(config.unreachable_paste);
    let layouts: Vec<(String, String)> = input
        .layouts()
        .unwrap_or_default()
        .into_iter()
        .map(|layout| {
            let label = layout.language.unwrap_or(layout.name).to_uppercase();
            (layout.id, label)
        })
        .collect();
    if config.indicator {
        if let Err(error) = tray::spawn(
            Arc::clone(&auto_switch_state),
            Arc::clone(&sound_state),
            Arc::clone(&autocorrect_state),
            Arc::clone(&layout_state),
            layouts,
            config.ui_language,
            config_path.map(std::path::Path::to_path_buf),
        ) {
            eprintln!("retype: tray unavailable: {error}");
        }
    }
    let secure = secure_input::start();
    // Opt-in development worker only: AT-SPI queries run in the focused
    // application's main loop, and a slow terminal tree stalled typing until
    // the daemon died. The default path makes no accessibility queries and
    // registers no event listener.
    let field_text = start_field_text();

    let mut diary = text_history::load_diary();
    diary.set_enabled(config.diary);
    diary.set_min_words(config.diary_min_words);
    diary.set_retention_days(
        (config.diary_retention_days > 0).then_some(config.diary_retention_days),
    );
    diary.set_skip_passwords(config.diary_skip_passwords);
    diary.retain(text_history::now_secs());
    let mut diary_capture = text_history::DiaryCapture::default();
    let capture_pause = Arc::new(AtomicU64::new(0));
    let clipboard_events = (config.diary && config.diary_clipboard).then(|| {
        let (sender, receiver) = std::sync::mpsc::channel();
        text_history::spawn_clipboard_events(sender, secure.clone(), Arc::clone(&capture_pause));
        receiver
    });
    let history = Arc::new(Mutex::new(text_history::load_history(&config)));
    if !config.clipboard_persist {
        text_history::remove_history_file(text_history::history_path());
    }
    if config.clipboard_history {
        text_history::spawn_clipboard_capture(
            Arc::clone(&history),
            secure.clone(),
            Arc::clone(&capture_pause),
            config.clipboard_persist,
        );
    }

    if let Ok(active) = input.active_layout() {
        if let Some(language) = active.language {
            agent.set_active_layout(&language);
        }
    }
    refresh_tray_layout(&layout_state, &input);
    eprintln!("retype {VERSION} (build {BUILD}): privileged Wayland input (evdev/uinput)");
    eprintln!(
        "warning: this mode can observe every keystroke; \
         revoke access with `retype input-access revoke`"
    );
    if debug_enabled() {
        eprintln!(
            "retype: debug on; injection: {}, paste: {}, layout-switch: {}",
            config.injection.as_str(),
            config.paste_shortcut.as_str(),
            config.layout_switch.as_str()
        );
    }

    // Early decisions need the layout to change before the next key, and the
    // switch is only confirmed with the exact layout from the Shell extension.
    agent.set_early_switch(wayland_early_switch_enabled(&config));
    let mut last_context_check = Instant::now() - Duration::from_secs(1);
    let mut last_focus: Option<(u64, String, u32)> = None;
    let mut last_field_focus: Option<(Option<u32>, Option<PathBuf>, Option<String>)> = None;
    let mut excluded = false;
    let mut deferred: Option<Deferred> = None;
    let mut word_offer: Option<WordOffer> = None;
    let mut heuristic_secure_last = false;
    let mut auto_switch_last = agent.auto_switch();
    let mut last_wall = SystemTime::now();
    let mut last_mono = Instant::now();
    let mut was_locked = secure.is_locked();
    let mut power = PowerState::new();
    loop {
        if SHUTDOWN.load(Ordering::Relaxed) {
            return Ok(());
        }
        if input.readers_exhausted() && agent.auto_switch() {
            // Keep the UI and manual hotkeys, but stop guessing.
            agent.set_auto_switch(false);
            auto_switch_state.store(false, Ordering::Relaxed);
            eprintln!("retype: keyboard input keeps failing; automatic switching is off");
            notify_user("Keyboard input keeps failing; automatic switching is off");
            tray::refresh();
        }
        if let Some(commands) = &commands {
            while let Ok(command) = commands.try_recv() {
                match command {
                    IpcCommand::SwitchLayout(requested) => {
                        if let Some(id) = resolve_layout_request(&input, &requested) {
                            if let Err(error) = input.switch_layout(&id) {
                                eprintln!("retype: could not switch layout: {error}");
                            }
                        }
                        refresh_tray_layout(&layout_state, &input);
                        tray::refresh();
                    }
                    IpcCommand::ExpandSnippet(trigger) => {
                        match snippet_replacement(&config, &trigger) {
                            Some(replacement) => {
                                if let Err(error) = input.paste_text(&replacement) {
                                    eprintln!("retype: cannot insert the snippet: {error}");
                                }
                            }
                            None => notify_user(&format!("No snippet `{trigger}`")),
                        }
                    }
                    IpcCommand::Quit => return Ok(()),
                    IpcCommand::Restart => {
                        restart_self();
                        return Ok(());
                    }
                    IpcCommand::Settings(section) => open_settings_window(section.as_deref()),
                    IpcCommand::UpdateCheck => spawn_update_check(&config),
                    IpcCommand::Reload => {
                        config = load_runtime_config(config_path);
                        apply_reloaded_config(
                            &mut agent,
                            &config,
                            &auto_switch_state,
                            &autocorrect_state,
                            &sound_state,
                        );
                        agent.set_early_switch(wayland_early_switch_enabled(&config));
                        context_exclusions =
                            ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
                        if debug_enabled() {
                            eprintln!(
                                "retype: settings reloaded (auto-switch {}, autocorrect {}, sound {})",
                                config.auto_switch, config.autocorrect, config.sound
                            );
                        }
                        tray::refresh();
                    }
                }
            }
        }
        if let Some(events) = &clipboard_events {
            while let Ok(text) = events.try_recv() {
                if diary.record(text_history::now_secs(), None, None, &text) {
                    let _ = text_history::save_diary(&diary);
                }
            }
        }
        let shared = auto_switch_state.load(Ordering::Relaxed);
        if shared != agent.auto_switch() {
            agent.set_auto_switch(shared);
        }
        let locked_now = secure.is_locked();
        if was_locked && !locked_now {
            // The lock screen just closed: keys still sitting in the evdev
            // channel belong to the password prompt (or buffered wake-up
            // input), never to the focused application. Drop them and any
            // heuristic lock armed around unlock so the very first word
            // typed after unlocking switches normally.
            input.discard_queued_input();
            agent.clear_heuristic_secure();
            deferred = None;
            was_locked = locked_now;
            eprintln!("retype: session unlocked; cleared queued lock-screen input and token guard");
        } else {
            was_locked = locked_now;
        }
        let shared_autocorrect = autocorrect_state.load(Ordering::Relaxed);
        if shared_autocorrect != agent.autocorrect() {
            agent.set_autocorrect(shared_autocorrect);
        }
        let event = if deferred.is_some() {
            match input.next_key_timeout(REPLACEMENT_IDLE) {
                Ok(Some(event)) => event,
                Ok(None) => {
                    if check_resume_and_recover(
                        &mut input,
                        &mut agent,
                        &mut deferred,
                        &mut last_wall,
                        &mut last_mono,
                    ) {
                        poll_layout_group(&mut input, &mut agent, &layout_state);
                        continue;
                    }
                    // Before applying a deferred run on idle, verify the
                    // window still owns focus (focus can change by mouse
                    // without a key event reaching this loop).
                    let focus_now = retype_wayland::layout_group::current_focus();
                    let key_now = focus_now
                        .as_ref()
                        .map(|f| (f.window_id, f.app.clone(), f.pid));
                    if let (Some(prev), Some(now)) = (last_focus.as_ref(), key_now.as_ref()) {
                        if prev != now {
                            if deferred.is_some() {
                                eprintln!(
                                    "retype: focus changed during deferred wait; dropping the Wayland run"
                                );
                            }
                            deferred = None;
                            last_focus = key_now.clone();
                            input.suppress_queued_input_after_focus_change();
                            reset_agent_to_actual_layout(&mut input, &mut agent);
                        }
                    }
                    poll_layout_group(&mut input, &mut agent, &layout_state);
                    flush_deferred(
                        &mut input,
                        &mut agent,
                        &secure,
                        &config,
                        &capture_pause,
                        field_text.as_ref(),
                        &mut deferred,
                    );
                    if input.has_held_forward() {
                        // A held Enter/Tab may only go out after the run it
                        // ended was applied (or dropped after the deadline).
                        flush_before_enter(
                            &mut input,
                            &mut agent,
                            &secure,
                            &config,
                            &capture_pause,
                            field_text.as_ref(),
                            &mut deferred,
                        );
                        input.flush_held_forward();
                    }
                    continue;
                }
                Err(error) => return input_connection_lost(error),
            }
        } else {
            match input.next_key_timeout(power.poll_interval()) {
                Ok(Some(event)) => event,
                Ok(None) => {
                    check_resume_and_recover(
                        &mut input,
                        &mut agent,
                        &mut deferred,
                        &mut last_wall,
                        &mut last_mono,
                    );
                    poll_layout_group(&mut input, &mut agent, &layout_state);
                    continue;
                }
                Err(error) => return input_connection_lost(error),
            }
        };
        check_resume_and_recover(
            &mut input,
            &mut agent,
            &mut deferred,
            &mut last_wall,
            &mut last_mono,
        );
        if sound::enabled_for(sound::SoundEvent::KeyPress) {
            sound::play(sound::SoundEvent::KeyPress);
        }

        let focus = retype_wayland::layout_group::current_focus();
        let mut focus_just_changed = false;
        if let Some(focus) = &focus {
            let key = (focus.window_id, focus.app.clone(), focus.pid);
            if last_focus.as_ref() != Some(&key) {
                let changed = last_focus.is_some();
                last_focus = Some(key);
                focus_just_changed = true;
                if changed {
                    // Another window now owns the caret: the token and
                    // any pending run belong to the previous one.
                    deferred = None;
                    if let Some(field) = &field_text {
                        field.invalidate();
                    }
                    input.suppress_queued_input_after_focus_change();
                    reset_agent_to_actual_layout(&mut input, &mut agent);
                    eprintln!("retype: focus changed; the agent was reset");
                }
            }
        } else if last_focus.is_some() {
            // The exact focus source went away (e.g. shell restart): drop
            // pending runs so nothing can land in an unknown caret.
            last_focus = None;
            focus_just_changed = true;
            deferred = None;
            input.suppress_queued_input_after_focus_change();
            reset_agent_to_actual_layout(&mut input, &mut agent);
        }
        if focus_just_changed || last_context_check.elapsed() >= Duration::from_millis(250) {
            last_context_check = Instant::now();
            let app = match input.foreground() {
                Ok(app) => with_focused_app(app, focus.as_ref()),
                Err(_) => with_focused_app(AppContext::default(), focus.as_ref()),
            };
            let has_app = app.process_id.is_some()
                || app.process_name.is_some()
                || app.window_title.is_some();
            if has_app {
                secure.set_terminal(is_terminal_app(&app));
                let field_focus = (
                    app.process_id,
                    app.executable.clone(),
                    app.process_name.clone(),
                );
                if last_field_focus.as_ref() != Some(&field_focus) {
                    last_field_focus = Some(field_focus);
                    if let Some(field) = &field_text {
                        field.invalidate();
                    }
                }
                if debug_enabled() {
                    eprintln!(
                        "retype: foreground exe={:?} title_present={}",
                        app.executable,
                        app.window_title.is_some()
                    );
                }
                diary_capture.set_context(
                    app.executable.as_deref().and_then(|path| path.to_str()),
                    app.window_title.as_deref(),
                );
                agent.set_context(&app);
                excluded = context_exclusions.is_excluded(&app);
                if !excluded {
                    restore_app_layout(&config, &mut layout_memory, app.process_id, &mut input);
                }
                if excluded {
                    agent.reset();
                    diary_capture.reset();
                    layout_memory.clear();
                }
            } else if !focus_just_changed {
                secure.set_terminal(false);
            }
        }
        if excluded {
            if secure.get() {
                diary_capture.reset();
            } else if config.diary_in_excluded
                && diary.enabled()
                && feed_diary(
                    &event.key,
                    &AgentAction::None,
                    &mut diary_capture,
                    &mut diary,
                )
            {
                let _ = text_history::save_diary(&diary);
            }
            deferred = None;
            input.flush_held_forward();
            continue;
        }

        agent.set_secure(secure.get());
        if secure.get() {
            diary_capture.reset();
            deferred = None;
            input.flush_held_forward();
            continue;
        }

        if heuristic_secure_last != agent.heuristic_secure() {
            heuristic_secure_last = agent.heuristic_secure();
            if heuristic_secure_last {
                eprintln!(
                    "retype: a password-shaped token marked this field secure; \
                     automatic switching is off until the focus changes"
                );
            } else {
                eprintln!(
                    "retype: password-shaped token guard lifted; automatic switching active again"
                );
            }
        }
        let mut discard_deferred = false;
        if event.ctrl || event.alt || event.meta {
            // A modified key can edit more than the mirror shows
            // (Ctrl+Backspace deletes a word), so the mirror is unusable.
            discard_deferred = true;
            if debug_enabled() && deferred.is_some() {
                eprintln!(
                    "retype: discarding the pending run on a modified key ({})",
                    key_label(&event.key)
                );
            }
        } else if let Some(pending) = deferred.as_mut() {
            if pending.sealed {
                // The token is complete: later text belongs to another token,
                // so never fold a new conversion into it. Plain text can still
                // extend its pass-through tail until the next idle pause;
                // otherwise fast typing silently lost the completed conversion.
                match &event.key {
                    Key::Char(c) => {
                        if !pending.extend_after_seal(*c) {
                            discard_deferred = true;
                        }
                    }
                    Key::Space => {
                        if !pending.extend_after_seal(' ') {
                            discard_deferred = true;
                        }
                    }
                    Key::ShiftLeft | Key::ShiftRight | Key::Modifier(_) => {}
                    _ => discard_deferred = true,
                }
                if discard_deferred && debug_enabled() {
                    eprintln!(
                        "retype: discarding the sealed run on {}",
                        key_label(&event.key)
                    );
                }
            } else {
                match &event.key {
                    Key::Char(c) => pending.push(*c),
                    Key::Space => pending.push(' '),
                    // Backspace means the user is editing: applying the run
                    // afterwards would retype the word and undo the deletion.
                    // Enter/Tab are handled after the token is evaluated, so a
                    // pending run can still be converted before the key goes on.
                    Key::Backspace
                    | Key::ArrowLeft
                    | Key::ArrowRight
                    | Key::ArrowUp
                    | Key::ArrowDown
                    | Key::Escape => {
                        discard_deferred = true;
                        if debug_enabled() {
                            eprintln!(
                                "retype: discarding the pending run on {}",
                                key_label(&event.key)
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
        if discard_deferred {
            let actual = input
                .active_layout()
                .ok()
                .and_then(|layout| layout.language);
            drop_deferred(&mut agent, &mut deferred, actual);
        }

        let key = event.key.clone();
        let layout_before = agent.active_layout().to_string();
        let action;
        let chord = config.hotkeys.iter().find_map(|(id, chord)| {
            let chord = (*chord)?;
            chord
                .matches(&event.key, event.ctrl, event.alt, event.shift, event.meta)
                .then(|| id.clone())
        });
        if input.last_key_repeat() && (chord.is_some() || key == Key::Pause) {
            // Autorepeat of a held hotkey or Pause must not fire repeatedly.
            input.flush_held_forward();
            continue;
        }
        // An unbound Pause switches to the other layout, like the original's
        // layout key. A configured chord for Pause wins over this.
        if chord.is_none()
            && key == Key::Pause
            && !event.ctrl
            && !event.alt
            && !event.shift
            && !event.meta
        {
            if let Some(id) = resolve_layout_request(&input, "next") {
                match input.switch_layout(&id) {
                    Ok(()) => {}
                    Err(error) => eprintln!("retype: could not switch layout: {error}"),
                }
                refresh_tray_layout(&layout_state, &input);
            }
            continue;
        }
        if let Some(id) = chord {
            if debug_enabled() {
                eprintln!("retype: hotkey {id}");
            }
            input.flush_held_forward();
            if id == "save-selection" {
                if secure.get() {
                    notify_user("Not while secure input is active");
                    continue;
                }
                let app = input.foreground().ok();
                let selection = input.read_primary_selection().unwrap_or(None);
                let saved = record_selection(
                    &mut diary,
                    selection,
                    app.as_ref().and_then(|app| app.process_name.as_deref()),
                    app.as_ref().and_then(|app| app.window_title.as_deref()),
                );
                if saved {
                    if let Err(error) = text_history::save_diary(&diary) {
                        eprintln!("retype: {error}");
                    }
                } else {
                    notify_user("Nothing to save: select text and enable the diary");
                }
                continue;
            }
            if let Some(tool) = SelectionTool::from_hotkey(&id) {
                // Wait for the chord's modifiers so the paste is clean.
                input.wait_modifiers_released()?;
                convert_selected_text_wayland(
                    &mut input,
                    &secure,
                    &context_exclusions,
                    &config,
                    agent.pair(),
                    tool,
                );
                refresh_tray_layout(&layout_state, &input);
                continue;
            }
            if id == "search-selection" {
                if secure.get() {
                    notify_user("Not while secure input is active");
                    continue;
                }
                let text = input.read_primary_selection().unwrap_or(None).or_else(|| {
                    retype_linux::clipboard::SystemClipboard::open()
                        .ok()
                        .and_then(|mut clipboard| clipboard.get_text().ok().flatten())
                });
                search_for(text, &config.search_url);
                continue;
            }
            if id == "paste-plain" {
                if secure.get() {
                    notify_user("Not while secure input is active");
                    continue;
                }
                let text = retype_linux::clipboard::SystemClipboard::open()
                    .ok()
                    .and_then(|mut clipboard| clipboard.get_text().ok().flatten());
                match text {
                    Some(text) if !text.is_empty() => {
                        input.wait_modifiers_released()?;
                        input.set_paste_shortcut(if secure.is_terminal() {
                            PasteShortcut::CtrlShiftV
                        } else {
                            config.paste_shortcut
                        });
                        if let Err(error) = input.paste_text(&text) {
                            eprintln!("retype: cannot paste: {error}");
                        }
                    }
                    _ => notify_user("The clipboard has no text"),
                }
                continue;
            }
            if id == "convert-clipboard" && secure.get() {
                notify_user("Not while secure input is active");
                continue;
            }
            if handle_app_hotkey(&id, &config) {
                continue;
            }
            action = if matches!(
                id.as_str(),
                "convert-last-word" | "undo-conversion" | "expand-snippet"
            ) {
                if input.wait_modifiers_released().is_err() {
                    agent.reset();
                    AgentAction::None
                } else {
                    agent.on_hotkey(&id)
                }
            } else {
                agent.on_hotkey(&id)
            };
            if action.is_none() && is_convert_hotkey(&id) {
                report_unavailable(&id);
            }
            if let Some(suggestion) = agent.take_suggestion() {
                offer_suggestion(&suggestion);
            }
            auto_switch_state.store(agent.auto_switch(), Ordering::Relaxed);
            refresh_tray_layout(&layout_state, &input);
        } else {
            let shared = auto_switch_state.load(Ordering::Relaxed);
            if shared != agent.auto_switch() {
                agent.set_auto_switch(shared);
            }

            if needs_layout_sync(&event.key) {
                if let Ok(active) = input.active_layout() {
                    if let Some(language) = active.language {
                        if debug_enabled() {
                            eprintln!("retype: layout synced to {language:?}");
                        }
                        agent.set_active_layout(&language);
                    }
                    // Never force XWayland's group while merely observing.
                }
                refresh_tray_layout(&layout_state, &input);
            }

            if debug_enabled() {
                eprintln!(
                    "retype: key {}{}",
                    key_label(&event.key),
                    script_label(&event.key)
                );
            }
            action = if event.key == Key::Escape && agent.can_undo() {
                // Escape right after a switch cancels it.
                agent.on_hotkey("undo-conversion")
            } else {
                // The agent must see the layout the backend used to
                // translate this very key: the external layout source can
                // lag behind the compositor after a switch.
                if let Some(language) = input.current_language() {
                    agent.set_active_layout(&language);
                }
                let terminator = event.key.clone();
                let mut result = if is_editing_chord(&event.key, event.ctrl, event.alt, event.meta)
                {
                    agent.on_editing_shortcut();
                    deferred = None;
                    AgentAction::None
                } else {
                    agent.on_key(event)
                };
                offer_word(&mut agent, &config, &mut word_offer);
                // Check the field text against the assumed layout at every
                // boundary: a mismatch means the application is on another
                // layout than the compositor reported. Once a second was too
                // late - by the time the text was read, the token was no
                // longer at the caret.
                if matches!(result, AgentAction::None)
                    && !matches!(terminator, Key::Enter | Key::Tab)
                {
                    if let Some(token) = agent.take_last_token() {
                        if let Some(fixed) =
                            reconcile_field(&mut agent, &token, &terminator, field_text.as_ref())
                        {
                            result = fixed;
                        }
                    }
                }
                result
            };
        }

        if auto_switch_last != agent.auto_switch() {
            auto_switch_last = agent.auto_switch();
            eprintln!(
                "retype: automatic switching {}",
                if auto_switch_last { "on" } else { "off" }
            );
        }
        if debug_enabled() {
            match &action {
                AgentAction::None => {}
                AgentAction::Switch {
                    typed,
                    converted,
                    early,
                    ..
                } => eprintln!(
                    "retype: agent switch {} -> {} chars (early: {early}), \
                     layout {layout_before} -> {}, script {}",
                    typed.chars().count(),
                    converted.chars().count(),
                    agent.active_layout(),
                    text_shape(typed)
                ),
                AgentAction::SwitchLayout { target_language } => {
                    eprintln!("retype: agent layout switch to {target_language}")
                }
            }
        }
        if secure.get() {
            // Never keep what was typed into a password field or the lock
            // screen, not even partially.
            diary_capture.reset();
        } else if diary.enabled()
            && (!agent.is_excluded() || config.diary_in_excluded)
            && feed_diary(&key, &action, &mut diary_capture, &mut diary)
        {
            let _ = text_history::save_diary(&diary);
        }

        if let AgentAction::SwitchLayout { target_language } = &action {
            if let Some(layout) = group_for_language(&input, target_language) {
                match input.switch_layout(&layout) {
                    Ok(()) => play_layout_sound(target_language),
                    Err(error) => eprintln!("retype: could not switch layout: {error}"),
                }
                refresh_tray_layout(&layout_state, &input);
            }
        }
        let enter_like = matches!(key, Key::Enter | Key::Tab);
        if let AgentAction::Switch {
            target_language,
            typed,
            converted,
            early,
            cursor_from_end,
        } = action
        {
            // An early decision must switch the layout before the next key:
            // the rest of the word arrives in the target layout. Direct typing
            // is synchronous and held during the transaction, so apply it now
            // instead of waiting for idle.
            if early && config.injection == InjectionMode::LayoutSwitch && deferred.is_none() {
                let applied = apply_switch_wayland(
                    &mut input,
                    &secure,
                    &config,
                    &capture_pause,
                    field_text.as_ref(),
                    PendingSwitch {
                        target_language: target_language.clone(),
                        typed: typed.clone(),
                        converted: converted.clone(),
                        cursor_from_end,
                        expected_window: wayland_window_id(),
                        tail: String::new(),
                        final_language: None,
                    },
                );
                match applied {
                    Ok(()) => {}
                    Err(SwitchFailure::Untouched) => {
                        // The triggering key can still be physically held, which
                        // makes the immediate grab refuse the transaction. Defer
                        // to the idle flush: it applies right after the key is
                        // released, before the next character.
                        deferred = Some(
                            Deferred::new(
                                target_language,
                                &typed,
                                &converted,
                                cursor_from_end,
                                true,
                            )
                            .with_window_id(wayland_window_id()),
                        );
                    }
                    Err(SwitchFailure::Dirty) => {
                        // The text was not replaced and the field state is not
                        // trustworthy: resync mirror and undo to what the
                        // compositor actually runs and shows.
                        reset_agent_to_actual_layout(&mut input, &mut agent);
                    }
                }
            } else {
                // Do not inject at every boundary: keep the raw span and its
                // final text, and replace them in one go once typing pauses.
                // One paste with a stable caret cannot race the next one.
                match deferred.as_mut() {
                    Some(pending) => {
                        pending.apply(&target_language, &typed, &converted, cursor_from_end);
                        // A conversion at the end of the token closes the
                        // run: the next characters are another token.
                        pending.sealed |= !early;
                    }
                    None => {
                        deferred = Some(
                            Deferred::new(
                                target_language,
                                &typed,
                                &converted,
                                cursor_from_end,
                                !early,
                            )
                            .with_window_id(wayland_window_id()),
                        );
                    }
                }
            }
        }
        if enter_like {
            // The key is held by the backend: apply everything that belongs
            // before it, with a bounded wait, then release it.
            flush_before_enter(
                &mut input,
                &mut agent,
                &secure,
                &config,
                &capture_pause,
                field_text.as_ref(),
                &mut deferred,
            );
            input.flush_held_forward();
        }
    }
}

/// Terminal application names, matched case-insensitively against the
/// foreground process name or executable file name.
const TERMINAL_APPS: &[&str] = &[
    "alacritty",
    "blackbox",
    "com.raggesilver.blackbox",
    "deepin-terminal",
    "foot",
    "ghostty",
    "gnome-terminal",
    "gnome-terminal-server",
    "kgx",
    "kitty",
    "konsole",
    "lxterminal",
    "mate-terminal",
    "org.gnome.console",
    "org.gnome.terminal",
    "qterminal",
    "rxvt",
    "sakura",
    "st",
    "terminator",
    "tilix",
    "urxvt",
    "uxterm",
    "wezterm",
    "wezterm-gui",
    "xfce4-terminal",
    "xterm",
];

/// Whether the foreground application is a terminal, where paste is
/// `Ctrl+Shift+V` instead of `Ctrl+V`.
pub(crate) fn is_terminal_app(app: &AppContext) -> bool {
    let executable_name = app
        .executable
        .as_ref()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str());
    [app.process_name.as_deref(), executable_name]
        .into_iter()
        .flatten()
        .any(|name| {
            let lower = name.to_ascii_lowercase();
            TERMINAL_APPS.iter().any(|terminal| lower == *terminal)
        })
}

/// Start the optional AT-SPI field-text worker.
///
/// Disabled by default: the D-Bus calls are served in the target application's
/// own main loop, and a slow or stuck accessibility tree stalls that
/// application's keyboard until the daemon dies. `RETYPE_FIELD_TEXT=1` opts in
/// for development and experiments; the default path never queries AT-SPI.
fn start_field_text() -> Option<field_text::FieldText> {
    (std::env::var("RETYPE_FIELD_TEXT").as_deref() == Ok("1"))
        .then(field_text::FieldText::start)
        .flatten()
}

/// Script mix of a text, for logs that must not contain the text itself.
pub(crate) fn text_shape(text: &str) -> &'static str {
    let latin = text.chars().any(|c| c.is_ascii_alphabetic());
    let cyrillic = text.chars().any(|c| ('\u{0400}'..='\u{04ff}').contains(&c));
    match (latin, cyrillic) {
        (true, true) => "mixed",
        (true, false) => "latin",
        (false, true) => "cyrillic",
        (false, false) => "other",
    }
}

/// Script of a captured character, for logs that must not contain the text.
pub(crate) fn script_label(key: &Key) -> &'static str {
    match key {
        Key::Char(c) if c.is_ascii_alphabetic() => " latin",
        Key::Char(c) if ('\u{0400}'..='\u{04ff}').contains(c) => " cyrillic",
        Key::Char(c) if c.is_alphabetic() => " other-script",
        Key::Char(_) => " symbol",
        _ => "",
    }
}

/// Key category for logs: never the typed character.
pub(crate) fn key_label(key: &Key) -> &'static str {
    match key {
        Key::Char(_) => "Char",
        Key::Backspace => "Backspace",
        Key::Enter => "Enter",
        Key::Tab => "Tab",
        Key::Escape => "Escape",
        Key::Space => "Space",
        Key::Pause => "Pause",
        Key::ScrollLock => "ScrollLock",
        Key::Function(_) => "Function",
        Key::ArrowLeft => "ArrowLeft",
        Key::ArrowRight => "ArrowRight",
        Key::ArrowUp => "ArrowUp",
        Key::ArrowDown => "ArrowDown",
        Key::Modifier(_) => "Modifier",
        Key::ShiftLeft => "ShiftLeft",
        Key::ShiftRight => "ShiftRight",
        Key::Other => "Other",
    }
}

/// True when no key press arrives in a short window.
///
/// A replacement deletes text at the caret, so it must not run while the user
/// is still typing: the backspaces would delete the newer characters.
pub(crate) fn input_is_quiet(input: &mut WaylandInput) -> bool {
    if input.pending_text_input() || input.key_held_for_replacement() {
        return false;
    }
    thread::sleep(Duration::from_millis(12));
    !input.pending_text_input() && !input.key_held_for_replacement()
}

/// How long typing must pause before deferred replacements are applied.
pub(crate) const REPLACEMENT_IDLE: Duration = Duration::from_millis(120);

/// Short wait for the optional field check at a word boundary, so a slow
/// accessibility bridge cannot stall the input loop.
pub(crate) const BOUNDARY_FIELD_TIMEOUT: Duration = Duration::from_millis(50);

/// Maximum X11 events mirrored while a deferred replacement is pending.
pub(crate) const DEFERRED_EVENT_QUEUE_LIMIT: usize = 256;

/// How long a paste needs to reach the field before the next replacement.
pub(crate) const PASTE_SETTLE: Duration = Duration::from_millis(200);

/// A pending yes/no dialog offering a repeated word for the dictionary.
struct WordOffer {
    child: std::process::Child,
    word: String,
    language: String,
}

impl WordOffer {
    /// Ask whether to learn `word`; `None` when no dialog could be started.
    fn spawn(word: String, language: String, config: &Config) -> Option<Self> {
        let threshold = retype_core::learning::DEFAULT_WORD_THRESHOLD;
        let text = match config.ui_language {
            retype_config::UiLanguage::Ru => {
                let lang_name = match language.as_str() {
                    "ru" => "русской".to_string(),
                    "en" => "английской".to_string(),
                    other => format!("«{other}»"),
                };
                format!(
                    "Слово «{word}» встречалось {threshold} раз. Добавить его в словарь \
                     {lang_name} раскладки, чтобы автопереключение лучше подходило под ваш стиль?"
                )
            }
            retype_config::UiLanguage::En => {
                let lang_name = match language.as_str() {
                    "ru" => "Russian".to_string(),
                    "en" => "English".to_string(),
                    other => other.to_string(),
                };
                format!(
                    "«{word}» was typed {threshold} times. Add it to the {lang_name} \
                     dictionary so auto-switching better matches your style?"
                )
            }
        };
        let Ok(exe) = std::env::current_exe() else {
            return None;
        };
        let mut child = ProcessCommand::new(exe)
            .arg("--ui-confirm")
            .env(
                "RETYPE_UI_LANG",
                match config.ui_language {
                    retype_config::UiLanguage::Ru => "ru",
                    retype_config::UiLanguage::En => "en",
                },
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        {
            use std::io::Write as _;
            if let Some(mut stdin) = child.stdin.take() {
                if stdin.write_all(text.as_bytes()).is_err() {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
        Some(Self {
            child,
            word,
            language,
        })
    }

    /// Check the answer: a Yes adds the word to the user dictionary.
    fn poll(mut self, agent: &mut Agent) -> Option<Self> {
        match self.child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    match crate::words::add(&self.language, &self.word) {
                        Ok(_) => {
                            agent.learn_word(&self.word);
                        }
                        Err(error) => eprintln!("retype: cannot save the word: {error}"),
                    }
                }
                None
            }
            _ => Some(self),
        }
    }
}

/// Offer a repeated word in a dialog, if one is not already open.
fn offer_word(agent: &mut Agent, config: &Config, offer: &mut Option<WordOffer>) {
    if let Some(pending) = offer.take() {
        *offer = pending.poll(agent);
    }
    if offer.is_some() {
        // One dialog at a time; the count starts over if it is dropped.
        return;
    }
    let Some(word) = agent.take_learnable_word() else {
        return;
    };
    let language = agent.active_language().unwrap_or_default();
    match WordOffer::spawn(word.clone(), language.clone(), config) {
        Some(pending) => *offer = Some(pending),
        None => eprintln!(
            "retype: `{word}` repeats often; run `retype words add {word} {language}` to teach it"
        ),
    }
}

/// Check the field text when the assumed layout may not match the
/// application.
///
/// The daemon translates physical keys with the compositor group, but an
/// application can still be on another layout (per-window sources, lagging
/// toolkits). The text before the caret is the ground truth: when it holds the
/// other layout's interpretation of the token, replay the token under that
/// layout and return what the engine then wants.
fn reconcile_field(
    agent: &mut Agent,
    token: &str,
    terminator: &Key,
    field_text: Option<&field_text::FieldText>,
) -> Option<AgentAction> {
    let field = field_text?;
    let Some(snapshot) = field.around_caret(64, BOUNDARY_FIELD_TIMEOUT) else {
        if debug_enabled() {
            eprintln!("retype: field check skipped: no text before the caret");
        }
        return None;
    };
    if debug_enabled() {
        eprintln!(
            "retype: field check: caret={} count={} read_only={} before={} script={}",
            snapshot.caret,
            snapshot.count,
            snapshot.read_only,
            snapshot.before_caret.chars().count(),
            text_shape(&snapshot.before_caret)
        );
    }
    if snapshot.read_only {
        return None;
    }
    if snapshot.password {
        if debug_enabled() {
            eprintln!("retype: field check skipped: the field is a password field");
        }
        return None;
    }
    reconcile_token(agent, token, terminator, &snapshot.before_caret)
}

/// Word core for comparing the field with a token.
///
/// Drops the terminator punctuation (it differs between layouts: `&` is
/// `?`) and ignores case.
fn comparable(text: &str) -> String {
    text.trim_end_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

/// Decide from the text before the caret; see [`reconcile_field`].
fn reconcile_token(
    agent: &mut Agent,
    token: &str,
    terminator: &Key,
    before_caret: &str,
) -> Option<AgentAction> {
    // The terminator's punctuation differs between layouts and is replayed
    // as the key itself, so only the word core takes part in the comparison.
    let token = token.trim_end_matches(|c: char| !c.is_alphanumeric());
    if token.chars().count() < 2 || !token.chars().all(char::is_alphabetic) {
        return None;
    }
    let pair = agent.pair().clone();
    let active = agent.active_layout().to_string();
    let other = pair.other(&active)?;
    let inverted = pair.convert_from(token, &active, ConversionMode::Text)?;
    if inverted == token || !inverted.chars().all(char::is_alphabetic) {
        return None;
    }
    // The terminator may or may not be in the field yet, and its punctuation
    // differs between layouts (`&` is `?`), so compare word cores only.
    let before = comparable(before_caret);
    if before.ends_with(&comparable(token)) {
        if debug_enabled() {
            eprintln!("retype: field check: the field matches the assumed layout");
        }
        return None;
    }
    if !before.ends_with(&comparable(&inverted)) {
        if debug_enabled() {
            eprintln!("retype: field check: the field matches neither layout");
        }
        return None;
    }
    if debug_enabled() {
        eprintln!("retype: field check: the field is in the other layout; replaying");
    }
    // The field holds the other layout's text: replay it under that layout.
    agent.reset();
    agent.set_active_layout(&other.language);
    for c in inverted.chars() {
        // Only the terminator's action matters.
        let _ = agent.on_key(plain_key(Key::Char(c)));
    }
    let action = agent.on_key(plain_key(terminator.clone()));
    match action {
        AgentAction::Switch { .. } => Some(action),
        // Never change the layout as a side effect of checking the field:
        // an unwanted switch under the user's fingers is worse than a missed
        // correction.
        _ => None,
    }
}

fn plain_key(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        pressed: true,
        ctrl: false,
        alt: false,
        shift: false,
        meta: false,
    }
}

/// A run of text whose conversions have not been injected yet.
#[derive(Clone, Debug)]
pub(crate) struct Deferred {
    target_language: String,
    /// Exactly what the user typed, as it should be in the field.
    pub(crate) raw: String,
    /// What it should become after the recorded conversions.
    pub(crate) converted: String,
    /// Unconverted characters at the end, already in the field.
    ///
    /// A replacement pastes them as they are, so the next run has to start
    /// from them or its backspace count no longer matches the field.
    pub(crate) tail: String,
    /// False when the mirror no longer matches the conversion stream.
    pub(crate) valid: bool,
    /// Where the caret goes inside `converted`, counted from its end.
    cursor_from_end: Option<usize>,
    /// The token is complete: later text belongs to another token and must
    /// never be merged into this run's conversion, but pass-through text may
    /// extend its tail while the input is still busy.
    sealed: bool,
    /// Pre-deletion attempts skipped by new input; bounds quiet-window retries.
    retries: u8,
    /// Window the run was typed in, when known. Never apply in another window.
    window_id: Option<u64>,
}

impl Deferred {
    pub(crate) fn new(
        target_language: String,
        typed: &str,
        converted: &str,
        cursor_from_end: Option<usize>,
        sealed: bool,
    ) -> Self {
        Self {
            target_language,
            raw: typed.to_string(),
            converted: converted.to_string(),
            tail: String::new(),
            valid: true,
            cursor_from_end,
            sealed,
            retries: 0,
            window_id: None,
        }
    }

    /// Attach the window this run belongs to.
    pub(crate) fn with_window_id(mut self, window_id: Option<u64>) -> Self {
        self.window_id = window_id;
        self
    }

    /// Continue after a replacement that left `tail` unconverted in the field.
    pub(crate) fn resume(target_language: String, tail: String) -> Self {
        Self {
            target_language,
            raw: tail.clone(),
            converted: tail.clone(),
            tail,
            valid: true,
            cursor_from_end: None,
            sealed: true,
            retries: 0,
            window_id: None,
        }
    }

    pub(crate) fn push(&mut self, c: char) {
        self.raw.push(c);
        self.converted.push(c);
        self.tail.push(c);
    }

    /// Append pass-through text after a completed conversion without merging
    /// it into the conversion itself. Returns false once the run is too long.
    pub(crate) fn extend_after_seal(&mut self, c: char) -> bool {
        if self.raw.chars().count() >= MAX_SEALED_RUN_CHARS {
            return false;
        }
        self.push(c);
        true
    }

    #[cfg(test)]
    pub(crate) fn backspace(&mut self) {
        self.raw.pop();
        self.converted.pop();
        self.tail.pop();
    }

    /// Fold a conversion into the pending text.
    pub(crate) fn apply(
        &mut self,
        target_language: &str,
        typed: &str,
        converted: &str,
        cursor_from_end: Option<usize>,
    ) {
        match self.converted.strip_suffix(typed) {
            Some(rest) => {
                // Only the matched token leaves the unconverted tail; earlier
                // characters in it have no conversion and must stay, or the
                // replacement would try to retype them in the target layout.
                match self.tail.strip_suffix(typed) {
                    Some(remaining) => self.tail = remaining.to_string(),
                    None => {
                        self.valid = false;
                        return;
                    }
                }
                self.converted = format!("{rest}{converted}");
                self.target_language = target_language.to_string();
                self.cursor_from_end = cursor_from_end;
                // Tail was folded into conversions: clear any stale paste flag
                // once no unconverted tail remains, so layout-switch stays
                // layout-switch for ordinary multi-word typing.
            }
            None => {
                self.valid = false;
            }
        }
    }

    /// Translate a trailing pass-through tail into the target layout at flush
    /// time. Those characters are keys typed in the OLD group after a word
    /// already marked for switching (`r`, `lt`), not foreign text: leaving
    /// them Latin while switching group made `r` + `ак` = `rак`. Runs at
    /// quiet time when no further `apply` will inspect raw `converted`.
    pub(crate) fn convert_trailing_tail(
        &mut self,
        pair: &retype_core::layout::LayoutPair,
        detector: &Detector,
    ) -> bool {
        if self.tail.is_empty() || !self.valid {
            return false;
        }
        let Some(from) = pair.other(&self.target_language) else {
            return false;
        };
        let from_id = from.id.clone();
        // Only when `tail` is the literal suffix of `converted` (the common
        // sealed pass-through case); otherwise keep the caret-preserving path.
        if self.converted.strip_suffix(&self.tail).is_none() {
            return false;
        }
        // A tail made only of words the old layout knows was already accepted
        // by the engine as real text (`еще` after an English word). Translating
        // it as wrong-layout keys would replace it with `tot`. Keep it in place
        // and leave it as the unconverted tail so the caller restores its
        // layout after replacing the prefix.
        if tail_is_known_words(&self.tail, detector, &from.language) {
            return true;
        }
        // Map old-group key characters into the target layout; characters
        // that do not belong to the old layout map (Cyrillic letters typed
        // AFTER the group already switched) are kept as they are. Keeping
        // such a suffix in `tail` would glue a leftover Latin `r` to a new
        // Cyrillic `а` and retype neither.
        let mut mapped = String::with_capacity(self.tail.len());
        for c in self.tail.chars() {
            let next = if c == ' ' {
                ' '
            } else {
                pair.convert_char(c, &from_id).unwrap_or(c)
            };
            mapped.push(next);
        }
        let cut = self.converted.len() - self.tail.len();
        let mut next_converted = self.converted[..cut].to_string();
        next_converted.push_str(&mapped);
        self.converted = next_converted;
        self.tail.clear();
        false
    }
}

/// Whether every alphabetic token in `tail` is a curated word of `language`.
///
/// The full Hunspell dictionary lists abbreviations such as `rf` (radio
/// frequency), which are common wrong-layout sequences (`rf` -> `ка`), so
/// only the curated core words count as deliberately typed text here.
fn tail_is_known_words(tail: &str, detector: &Detector, language: &str) -> bool {
    let mut has_word = false;
    let mut token = String::new();
    let mut all_known = true;
    for c in tail.chars() {
        if c.is_alphabetic() {
            token.push(c);
        } else if !token.is_empty() {
            has_word = true;
            all_known &= detector.has_core_word(&token, language);
            token.clear();
        }
    }
    if !token.is_empty() {
        has_word = true;
        all_known &= detector.has_core_word(&token, language);
    }
    has_word && all_known
}

/// Detects a double click of the left mouse button.
#[derive(Debug, Default)]
pub(crate) struct ClickTracker {
    last_press: Option<Instant>,
}

impl ClickTracker {
    /// Longest gap between the two presses.
    const WINDOW: Duration = Duration::from_millis(400);

    /// Record a button event; true on the second press of a double click.
    pub(crate) fn register(&mut self, button: u8, pressed: bool, now: Instant) -> bool {
        if button != 1 || !pressed {
            return false;
        }
        let double = self
            .last_press
            .is_some_and(|last| now.duration_since(last) <= Self::WINDOW);
        // A double click consumes the pair; the next press starts over.
        self.last_press = (!double).then_some(now);
        double
    }
}

/// Maximum characters in a deferred run that keeps taking pass-through text
/// after a completed conversion.
const MAX_SEALED_RUN_CHARS: usize = 256;

/// Split `typed`/`converted` into the converted prefix and the literal tail
/// that stays in place while only the prefix is replaced.
pub(crate) fn split_prefix_for_tail(
    typed: &str,
    converted: &str,
    tail: &str,
) -> Option<(String, String)> {
    if tail.is_empty() {
        return Some((typed.to_string(), converted.to_string()));
    }
    Some((
        typed.strip_suffix(tail)?.to_string(),
        converted.strip_suffix(tail)?.to_string(),
    ))
}

/// Drop a pending run that the caret or context moved away from.
///
/// The engine recorded the conversion, but the text was never injected. Its
/// mirror and undo state must not outlive the run: a later undo would rewrite
/// text that is not in the field. Follow the layout that is really active.
pub(crate) fn drop_deferred(
    agent: &mut Agent,
    deferred: &mut Option<Deferred>,
    actual_layout: Option<String>,
) {
    let needs_reset = deferred
        .as_ref()
        .is_some_and(|pending| !pending.valid || pending.raw != pending.converted);
    *deferred = None;
    if !needs_reset {
        return;
    }
    agent.reset();
    if let Some(language) = actual_layout {
        agent.set_active_layout(&language);
    }
}

/// Drop the engine mirror after a run did not reach the field.
///
/// The actual layout comes from the backend, not from the engine: the
/// conversion may have assumed a layout switch that never happened.
fn reset_agent_to_actual_layout(input: &mut WaylandInput, agent: &mut Agent) {
    let actual = input
        .active_layout()
        .ok()
        .and_then(|layout| layout.language);
    agent.reset();
    if let Some(language) = actual {
        agent.set_active_layout(&language);
    }
}

/// Fill an X11-less foreground context from the GNOME layout extension.
///
/// Wayland gives a normal client no foreground window, so the daemon only
/// saw `None` and exclusions never matched. The extension publishes the
/// focused window; the executable is resolved from its pid.
fn with_focused_app(
    mut app: AppContext,
    focus: Option<&retype_wayland::layout_group::FocusedApp>,
) -> AppContext {
    let Some(focus) = focus else {
        return app;
    };
    app.process_id = (focus.pid != 0).then_some(focus.pid);
    app.window_id = (focus.window_id != 0).then_some(focus.window_id);
    if !focus.title.is_empty() {
        app.window_title = Some(focus.title.clone());
    }
    if app.process_name.is_none() && !focus.app.is_empty() {
        app.process_name = Some(focus.app.clone());
    }
    if let Some(pid) = app.process_id {
        if let Some(path) = cached_exe_path(pid) {
            app.executable = Some(path);
        }
    }
    app
}

/// Apply a deferred replacement once the input is idle.
pub(crate) fn flush_deferred(
    input: &mut WaylandInput,
    agent: &mut Agent,
    secure: &secure_input::SharedSecureInput,
    config: &Config,
    capture_pause: &AtomicU64,
    field_text: Option<&field_text::FieldText>,
    deferred: &mut Option<Deferred>,
) {
    let Some(pending) = deferred.take() else {
        return;
    };
    if !pending.valid {
        eprintln!("retype: deferred mirror drifted; dropping the pending run");
        reset_agent_to_actual_layout(input, agent);
        return;
    }
    // The field may already hold the converted text: the engine then assumed
    // the opposite layout (the desktop reports one group while the
    // application uses the other). Aligning the layout is enough - injecting
    // anything would delete text that is already correct.
    if pending.sealed {
        if let Some(field) = field_text {
            if let Some(snapshot) = field.around_caret(64, Duration::from_millis(100)) {
                let before: String = snapshot
                    .before_caret
                    .trim_end_matches(|c: char| !c.is_alphanumeric())
                    .to_lowercase();
                let wanted: String = pending
                    .converted
                    .trim_end_matches(|c: char| !c.is_alphanumeric())
                    .to_lowercase();
                if !wanted.is_empty() && before.ends_with(&wanted) {
                    if let Some(layout) = group_for_language(input, &pending.target_language) {
                        if input.switch_layout(&layout).is_ok() {
                            agent.set_active_layout(&pending.target_language);
                            if debug_enabled() {
                                eprintln!(
                                    "retype: the field already has the converted text; \
                                     aligning the layout to {}",
                                    pending.target_language
                                );
                            }
                            *deferred = None;
                            return;
                        }
                    }
                }
            }
        }
    }
    // The unconverted tail was pasted as it is and is already in the field.
    // The next run has to start from it, otherwise its backspace count no
    // longer matches what is before the caret.
    let resume = (!pending.tail.is_empty())
        .then(|| Deferred::resume(pending.target_language.clone(), pending.tail.clone()));
    if pending.raw.is_empty() || pending.raw == pending.converted {
        *deferred = resume;
        return;
    }
    // A tail can only be carried unchanged by a paste. Do not keep the whole
    // run pending in layout-switch mode: that silently dropped its earlier
    // conversions when typing stopped.
    let replacement = config.clone();
    // The previous paste may still be on its way into the field. Its
    // backspaces would land in front of the inserted text.
    if !input.paste_settled(PASTE_SETTLE) {
        if debug_enabled() {
            eprintln!("retype: deferred run waits for the previous paste to settle");
        }
        *deferred = Some(pending);
        return;
    }
    if !input_is_quiet(input) {
        // New keys are waiting; keep the run and mirror them first.
        if debug_enabled() {
            eprintln!("retype: deferred run waits for quiet input");
        }
        *deferred = Some(pending);
        return;
    }
    if debug_enabled() {
        eprintln!(
            "retype: deferred replacement {} -> {} chars",
            pending.raw.chars().count(),
            pending.converted.chars().count()
        );
    }
    // Convert any remaining convertible pass-through tail ONLY on the local
    // attempt copy: if this flush bails out (or retries on new input), the
    // stored `pending` must keep mirroring raw field characters exactly.
    let mut attempt = pending.clone();
    let preserved_tail = attempt.convert_trailing_tail(agent.pair(), agent.detector());
    let target_language = attempt.target_language.clone();
    let restore_language = preserved_tail
        .then(|| {
            agent
                .pair()
                .other(&attempt.target_language)
                .map(|layout| layout.language.clone())
        })
        .flatten();
    let attempt_resume = (!preserved_tail && !attempt.tail.is_empty()).then(|| {
        Deferred::resume(target_language.clone(), attempt.tail.clone())
            .with_window_id(attempt.window_id)
    });
    let applied = apply_switch_wayland(
        input,
        secure,
        &replacement,
        capture_pause,
        field_text,
        PendingSwitch {
            target_language: target_language.clone(),
            typed: attempt.raw,
            converted: attempt.converted,
            cursor_from_end: attempt.cursor_from_end,
            expected_window: attempt.window_id,
            tail: attempt.tail,
            final_language: restore_language.clone(),
        },
    );
    match applied {
        Ok(()) => {
            // Polling the compositor before this replacement may have put the
            // source language back into the agent. The successful switch is the
            // authoritative state for the text that follows.
            if let Some(language) = restore_language.as_deref() {
                agent.set_active_layout(language);
            } else {
                agent.set_active_layout(&target_language);
            }
            *deferred = attempt_resume;
        }
        Err(SwitchFailure::Untouched) if pending.retries < 4 => {
            // A user key arrived right before deletion: field still holds
            // `pending.raw` and the target layout is active. Keep the raw
            // mirror so new keys fold into its tail before the next retry.
            let mut keep = pending;
            keep.retries += 1;
            if debug_enabled() {
                eprintln!("retype: deferred replacement postponed by input; will retry");
            }
            *deferred = Some(keep);
        }
        Err(_) => {
            // The field may have drifted. Keeping a stale converted mirror
            // would delete the wrong count; reset to what the field shows.
            eprintln!("retype: deferred replacement failed; dropping the pending run");
            reset_agent_to_actual_layout(input, agent);
            *deferred = None;
        }
    }
}

/// Apply a pending run before a held Enter/Tab reaches the application.
///
/// Waiting is bounded: a stuck target must never keep the key from being
/// forwarded. The run is dropped only after that deadline.
fn flush_before_enter(
    input: &mut WaylandInput,
    agent: &mut Agent,
    secure: &secure_input::SharedSecureInput,
    config: &Config,
    capture_pause: &AtomicU64,
    field_text: Option<&field_text::FieldText>,
    deferred: &mut Option<Deferred>,
) {
    const MAX_WAIT: Duration = Duration::from_millis(500);
    let deadline = Instant::now() + MAX_WAIT;
    while deferred
        .as_ref()
        .is_some_and(|pending| pending.valid && pending.raw != pending.converted)
    {
        flush_deferred(
            input,
            agent,
            secure,
            config,
            capture_pause,
            field_text,
            deferred,
        );
        if Instant::now() >= deadline {
            eprintln!("retype: Enter/Tab forwarded before the replacement settled");
            break;
        }
        if deferred.is_some() {
            thread::sleep(Duration::from_millis(10));
        }
    }
    if deferred
        .as_ref()
        .is_some_and(|pending| pending.valid && pending.raw != pending.converted)
    {
        // The text was never replaced; keep engine state aligned with the field.
        reset_agent_to_actual_layout(input, agent);
    }
    *deferred = None;
}

/// Characters to read before the caret to verify `typed`: the token itself
/// plus slack for its terminator and a snapshot taken slightly late.
pub(crate) fn verify_window(typed: &str) -> usize {
    typed.chars().count() + 8
}

/// Whether the text before the caret is exactly what Retype is about to
/// delete. The caller only asks when AT-SPI returned a snapshot; without one
/// the replacement stays blind, as before.
pub(crate) fn field_allows(typed: &str, before_caret: &str) -> bool {
    field_text::effective_typed(typed, before_caret) == Some(typed)
}

/// Whether the field snapshot is a prefix of the text just typed.
///
/// The accessibility client can lag behind keys the application has not
/// processed yet, especially under load. That is different from a caret
/// somewhere else, which must be refused at once.
pub(crate) fn field_lags(typed: &str, before_caret: &str) -> bool {
    let typed: Vec<char> = typed.chars().collect();
    let before: Vec<char> = before_caret.trim_end().chars().collect();
    let longest = typed.len().min(before.len());
    // Two characters of overlap are enough to tell a lagging snapshot from a
    // caret that is simply somewhere else.
    (2..=longest)
        .rev()
        .any(|k| before[before.len() - k..] == typed[..k])
}

/// Check the field before deleting text, waiting briefly while it lags.
///
/// Returns false only when the replacement must not run. A missing snapshot
/// keeps the historical blind behavior.
pub(crate) fn field_ready(field: &field_text::FieldText, typed: &str, timeout: Duration) -> bool {
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        let Some(snapshot) = field.around_caret(verify_window(typed), timeout) else {
            return true;
        };
        if snapshot.read_only {
            eprintln!("retype: the field is read-only; skipping replacement");
            return false;
        }
        if snapshot.password {
            // Punto never switches in a password field. There is no secure
            // input signal on Wayland, so the accessibility role is the only
            // real field check left.
            eprintln!("retype: the field is a password field; skipping replacement");
            return false;
        }
        if field_allows(typed, &snapshot.before_caret) {
            return true;
        }
        if !field_lags(typed, &snapshot.before_caret) || Instant::now() >= deadline {
            eprintln!("retype: field does not end with the typed text; skipping replacement");
            return false;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// Mirror one key and the resulting action into the diary. Returns whether a
/// record was written.
pub(crate) fn feed_diary(
    key: &Key,
    action: &AgentAction,
    capture: &mut text_history::DiaryCapture,
    diary: &mut retype_core::diary::Diary,
) -> bool {
    match key {
        Key::Char(c) => capture.push(*c),
        Key::Space => capture.push(' '),
        Key::Tab => capture.push('\t'),
        Key::Backspace => capture.backspace(),
        Key::Enter => {
            let recorded = capture.commit(diary, text_history::now_secs());
            return recorded;
        }
        Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Escape => {
            capture.reset()
        }
        _ => {}
    }
    if let AgentAction::Switch {
        typed, converted, ..
    } = action
    {
        capture.replace_last(typed, converted);
    }
    false
}

/// One replacement to inject.
pub(crate) struct PendingSwitch {
    target_language: String,
    typed: String,
    converted: String,
    cursor_from_end: Option<usize>,
    /// Window expected to own the caret right before injection.
    expected_window: Option<u64>,
    /// Unconverted trailing text already in the field (preserved in place).
    tail: String,
    /// Layout to leave active after the replacement instead of the target.
    final_language: Option<String>,
}

fn cached_exe_path(pid: u32) -> Option<std::path::PathBuf> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static EXE_CACHE: RefCell<HashMap<u32, Option<std::path::PathBuf>>> =
            RefCell::new(HashMap::new());
    }
    EXE_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(found) = cache.get(&pid) {
            return found.clone();
        }
        let path = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(pid, path.clone());
        path
    })
}

/// Whether wall-clock time advanced much further than monotonic time, which
/// means S3 suspend/resume (CLOCK_MONOTONIC pauses during suspend). Ordinary
/// long idle without suspend advances both clocks equally and returns false.
fn clock_jump_detected(wall_dt: Option<Duration>, mono_dt: Duration) -> bool {
    let Some(wall_dt) = wall_dt else {
        return true; // wall clock stepped backwards
    };
    wall_dt.saturating_sub(mono_dt) > Duration::from_secs(2)
}

/// Detect resume and reopen keyboard readers before handling more input.
fn check_resume_and_recover(
    input: &mut WaylandInput,
    agent: &mut Agent,
    deferred: &mut Option<Deferred>,
    last_wall: &mut SystemTime,
    last_mono: &mut Instant,
) -> bool {
    let now_wall = SystemTime::now();
    let wall_dt = now_wall.duration_since(*last_wall).ok();
    let mono_dt = last_mono.elapsed();
    *last_wall = now_wall;
    *last_mono = Instant::now();
    if !clock_jump_detected(wall_dt, mono_dt) {
        return false;
    }
    let opened = input.reopen_keyboards();
    *deferred = None;
    reset_agent_to_actual_layout(input, agent);
    agent.clear_heuristic_secure();
    retype_wayland::layout_group::request_gnome_refresh();
    eprintln!(
        "retype: suspend/resume or clock jump detected; reopened {opened} keyboard device(s) and resynced layout"
    );
    true
}

fn wayland_window_id() -> Option<u64> {
    retype_wayland::layout_group::current_focus()
        .map(|focus| focus.window_id)
        .filter(|id| *id != 0)
}

/// Why a Wayland replacement did not apply: `Untouched` means the field text
/// (and caret after restoration) still matches the pending run, so retrying on
/// the next quiet pause is safe; `Dirty` means the mirror can no longer be
/// trusted and the run must be dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SwitchFailure {
    Untouched,
    Dirty,
}

pub(crate) fn apply_switch_wayland(
    input: &mut WaylandInput,
    secure: &secure_input::SharedSecureInput,
    config: &Config,
    capture_pause: &AtomicU64,
    field_text: Option<&field_text::FieldText>,
    switch: PendingSwitch,
) -> Result<(), SwitchFailure> {
    let PendingSwitch {
        target_language,
        typed,
        converted,
        cursor_from_end,
        expected_window,
        tail,
        final_language,
    } = switch;
    if let Some(expected) = expected_window {
        if wayland_window_id() != Some(expected) {
            eprintln!("retype: focus changed before Wayland replacement; dropping the run");
            return Err(SwitchFailure::Untouched);
        }
    }
    // The replacement deletes text at the caret, so check what is really
    // there when the field exposes it. A stale snapshot can only cause a
    // skipped replacement, never a wrong deletion. One check: the input loop
    // is blocked while it waits.
    if let Some(field) = field_text {
        if !field_ready(field, &typed, Duration::from_millis(100)) {
            return Err(SwitchFailure::Untouched);
        }
    }
    let Some(target_layout) = group_for_language(input, &target_language) else {
        return Err(SwitchFailure::Untouched);
    };
    // Terminals do not paste with Ctrl+V.
    let paste_shortcut = if secure.is_terminal() {
        PasteShortcut::CtrlShiftV
    } else {
        config.paste_shortcut
    };
    input.set_paste_shortcut(paste_shortcut);
    input.set_layout_switch(config.layout_switch);
    input.set_injection_mode(config.injection);
    if debug_enabled() {
        eprintln!(
            "retype: switch decision: {} -> {} chars, layout {target_layout:?} \
             (injection: {}, paste: {})",
            typed.chars().count(),
            converted.chars().count(),
            config.injection.as_str(),
            paste_shortcut.as_str()
        );
    }
    if debug_text_enabled() {
        eprintln!("retype: typed={typed:?} converted={converted:?} tail={tail:?}");
    }
    let preserve_tail = config.injection == InjectionMode::LayoutSwitch && !tail.is_empty();
    let Some((typed_span, converted_span)) = (if preserve_tail {
        split_prefix_for_tail(&typed, &converted, &tail)
    } else {
        Some((typed, converted))
    }) else {
        eprintln!("retype: deferred span does not end with its tail; dropping run");
        return Err(SwitchFailure::Untouched);
    };
    let tail_graphemes = tail.graphemes(true).count();
    if tail_graphemes > 512 {
        eprintln!("retype: tail too long to preserve via caret movement; dropping run");
        return Err(SwitchFailure::Untouched);
    }
    let request = ReplacementRequest {
        target_layout: target_layout.clone(),
        typed: typed_span,
        converted: converted_span,
        cursor_from_end: if preserve_tail { None } else { cursor_from_end },
    };
    capture_pause.store(text_history::now_ms() + 2500, Ordering::Relaxed);
    let layout_before = input.active_layout().map(|layout| layout.id).ok();
    // Hold the physical keyboards for the bounded transaction (both direct
    // typing and paste: paste_text waits for the target's ReadSignal before
    // returning), so new physical keys cannot interleave with backspaces or
    // trigger a mid-delete rollback that races with the user's own typing.
    // Held keys are replayed before the post-paste layout switch below.
    let mut hold = input.hold_input();
    let started = Instant::now();
    // Shift the caret left over the unconverted tail so backspaces and direct
    // retype touch ONLY the converted prefix, then restore caret position.
    // Switch the group FIRST so the wait happens before the caret moves away
    // from the end of the text, and refuse if the user typed in the meantime.
    let mut caret_shifted = false;
    if preserve_tail {
        if let Err(error) = input.switch_layout(&target_layout) {
            if let Some(before) = hold.take() {
                input.release_input(before);
            }
            eprintln!("retype: could not switch layout before tail shift: {error}");
            return Err(SwitchFailure::Untouched);
        }
        if let Err(error) = input.move_caret_left(tail_graphemes) {
            let _ = input.move_caret_right(tail_graphemes);
            if let Some(before) = hold.take() {
                input.release_input(before);
            }
            eprintln!("retype: could not move caret over tail before replacement: {error}");
            return Err(SwitchFailure::Untouched);
        }
        caret_shifted = true;
        if input.pending_text_input() {
            let _ = input.move_caret_right(tail_graphemes);
            if let Some(before) = hold.take() {
                input.release_input(before);
            }
            eprintln!("retype: input pending after tail shift; replacement skipped");
            return Err(SwitchFailure::Untouched);
        }
    }
    let outcome = {
        let mut target = SecuredTarget {
            inner: &mut *input,
            secure,
        };
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        executor.execute(&request)
    };
    if caret_shifted {
        if let Err(error) = input.move_caret_right(tail_graphemes) {
            eprintln!("retype: failed to restore caret after preserving tail: {error}");
        }
    }
    // Never keep an injected key pressed after the transaction.
    input.release_injected();
    let elapsed = started.elapsed();
    if outcome == ReplacementOutcome::Replaced
        && (config.injection == InjectionMode::Paste || final_language.is_some())
    {
        // Paste mode does not switch the layout in the executor, and a
        // preserved tail may be in the old layout. Switch BEFORE replaying
        // keys held during the transaction so they land in the final group.
        let wanted = final_language.as_deref().unwrap_or(&target_language);
        if let Some(layout) = group_for_language(input, wanted) {
            if let Err(error) = input.switch_layout(&layout) {
                if debug_enabled() {
                    eprintln!("retype: could not switch layout after paste: {error}");
                }
            }
        }
    }
    if let Some(before) = hold.take() {
        input.release_input(before);
    }
    if debug_enabled() {
        eprintln!("retype: outcome: {outcome:?} in {} us", elapsed.as_micros());
    }
    let layout_after = input.active_layout().map(|layout| layout.id).ok();
    let layout_changed = matches!((&layout_before, &layout_after), (Some(a), Some(b)) if a != b);
    if outcome == ReplacementOutcome::Replaced {
        play_feedback(&target_language, layout_changed);
    } else if !debug_enabled() {
        eprintln!("retype: replacement not applied: {outcome:?}");
    }
    match outcome {
        ReplacementOutcome::Replaced => Ok(()),
        ReplacementOutcome::Skipped(_)
        | ReplacementOutcome::LayoutSwitchFailed(_)
        | ReplacementOutcome::PrepareFailed(_) => Err(SwitchFailure::Untouched),
        _ => Err(SwitchFailure::Dirty),
    }
}

pub(crate) fn apply_switch(
    platform: &mut X11Platform,
    guard: &mut SyntheticGuard,
    secure: &secure_input::SharedSecureInput,
    capture_pause: &AtomicU64,
    field_text: Option<&field_text::FieldText>,
    switch: PendingSwitch,
) -> bool {
    let PendingSwitch {
        target_language,
        typed,
        converted,
        cursor_from_end,
        expected_window,
        tail: _,
        final_language: _,
    } = switch;
    if let Some(expected) = expected_window {
        if u64::from(platform.active_window_xid()) != expected {
            eprintln!("retype: X11 focus changed before replacement; dropping the run");
            return false;
        }
    }
    if let Some(field) = field_text {
        if !field_ready(field, &typed, Duration::from_millis(200)) {
            return false;
        }
    }
    if debug_text_enabled() {
        eprintln!("retype: typed={typed:?} converted={converted:?}");
    }
    let Some(target_layout) = group_for_language(platform, &target_language) else {
        eprintln!("retype: no X11 layout for language `{target_language}`");
        return false;
    };
    let request = ReplacementRequest {
        target_layout,
        typed,
        converted,
        cursor_from_end,
    };
    capture_pause.store(text_history::now_ms() + 2500, Ordering::Relaxed);
    // Never let an earlier paste's keys enter this transaction's list.
    let _ = platform.take_injected();
    let layout_before = platform.active_layout().map(|layout| layout.id).ok();
    let started = Instant::now();
    let outcome = {
        let mut target = SecuredTarget {
            inner: &mut *platform,
            secure,
        };
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        executor.execute(&request)
    };
    // Never keep an injected key pressed after the transaction.
    let elapsed = started.elapsed();
    if debug_enabled() {
        eprintln!("retype: outcome: {outcome:?} in {} us", elapsed.as_micros());
    }
    let layout_after = platform.active_layout().map(|layout| layout.id).ok();
    let layout_changed = matches!((&layout_before, &layout_after), (Some(a), Some(b)) if a != b);
    if outcome == ReplacementOutcome::Replaced {
        play_feedback(&target_language, layout_changed);
    } else if !debug_enabled() {
        eprintln!("retype: replacement not applied: {outcome:?}");
    }
    let injected = platform.take_injected();
    if debug_enabled() {
        eprintln!(
            "retype: armed guard with {} injected keys: {}",
            injected.len(),
            injected
                .iter()
                .map(|key| format!("{}:{}", key.keycode, u8::from(key.pressed)))
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
    guard.append(
        injected
            .into_iter()
            .map(|key| KeySignature::new(key.keycode as u32, key.pressed)),
        Instant::now(),
    );
    outcome == ReplacementOutcome::Replaced
}

/// One object that satisfies `ReplacementTarget`: a backend plus the
/// secure-input state from the AT-SPI monitor.
pub(crate) struct SecuredTarget<'a, T: ?Sized> {
    inner: &'a mut T,
    secure: &'a secure_input::SharedSecureInput,
}

impl<T: LayoutController + ?Sized> LayoutController for SecuredTarget<'_, T> {
    fn layouts(&self) -> PlatformResult<Vec<LayoutInfo>> {
        self.inner.layouts()
    }

    fn active_layout(&self) -> PlatformResult<LayoutInfo> {
        self.inner.active_layout()
    }

    fn set_layout(&mut self, id: &str) -> PlatformResult<()> {
        self.inner.set_layout(id)
    }
}

impl<T: TextInjector + ?Sized> TextInjector for SecuredTarget<'_, T> {
    fn prepare_text(&mut self, text: &str) -> PlatformResult<()> {
        self.inner.prepare_text(text)
    }

    fn type_text(&mut self, text: &str) -> PlatformResult<()> {
        self.inner.type_text(text)
    }

    fn send_backspaces(&mut self, count: usize) -> PlatformResult<()> {
        self.inner.send_backspaces(count)
    }

    fn move_caret_left(&mut self, count: usize) -> PlatformResult<()> {
        self.inner.move_caret_left(count)
    }

    fn move_caret_right(&mut self, count: usize) -> PlatformResult<()> {
        self.inner.move_caret_right(count)
    }

    fn input_pending(&mut self) -> bool {
        self.inner.input_pending()
    }
}

impl<T: ?Sized> SecureInputProvider for SecuredTarget<'_, T> {
    fn is_secure(&self) -> PlatformResult<bool> {
        self.secure.is_secure()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use retype_core::layout::{KeySlot, Layout};

    fn layout(id: &str, keys: usize) -> Layout {
        Layout::new(
            id,
            id.to_uppercase(),
            "en",
            (0..keys).map(|_| KeySlot::new('a', 'A')).collect(),
        )
    }

    fn test_agent() -> Agent {
        Agent::new_with_detector(
            ExclusionSet::default(),
            retype_core::detect::Detector::default_ru_en(),
        )
    }

    #[test]
    fn text_shape_distinguishes_scripts() {
        assert_eq!(text_shape("привет"), "cyrillic");
        assert_eq!(text_shape("hello"), "latin");
        assert_eq!(text_shape("ghbdtnпривет"), "mixed");
        assert_eq!(text_shape("123!"), "other");
    }

    #[test]
    fn terminal_apps_are_detected_from_the_foreground_context() {
        let terminal = AppContext {
            executable: Some(PathBuf::from("/usr/libexec/gnome-terminal-server")),
            process_name: Some("org.gnome.Terminal".into()),
            ..AppContext::default()
        };
        assert!(is_terminal_app(&terminal));

        let xterm = AppContext {
            executable: Some(PathBuf::from("/usr/bin/xterm")),
            ..AppContext::default()
        };
        assert!(is_terminal_app(&xterm));

        let browser = AppContext {
            executable: Some(PathBuf::from("/usr/bin/brave-browser")),
            process_name: Some("brave-browser".into()),
            ..AppContext::default()
        };
        assert!(!is_terminal_app(&browser));

        // A substring match must not classify unrelated names.
        let editor = AppContext {
            process_name: Some("my-st-editor".into()),
            ..AppContext::default()
        };
        assert!(!is_terminal_app(&editor));
    }

    #[test]
    fn focused_app_fills_the_foreground_context() {
        use retype_wayland::layout_group::FocusedApp;

        let focus = FocusedApp {
            app: "code".into(),
            pid: 0,
            window_id: 0,
            title: "main.rs".into(),
        };
        let app = with_focused_app(AppContext::default(), Some(&focus));
        assert_eq!(app.process_name.as_deref(), Some("code"));
        assert_eq!(app.window_title.as_deref(), Some("main.rs"));
        assert_eq!(app.process_id, None);

        // A real pid resolves the executable.
        let focus = FocusedApp {
            app: String::new(),
            pid: std::process::id(),
            window_id: 0,
            title: String::new(),
        };
        let app = with_focused_app(AppContext::default(), Some(&focus));
        assert_eq!(app.process_id, Some(std::process::id()));
        assert!(app.executable.is_some());

        // Without focus data nothing changes.
        assert_eq!(
            with_focused_app(AppContext::default(), None),
            AppContext::default()
        );
    }

    #[test]
    fn reconciles_the_field_layout() {
        let mut agent = test_agent();
        agent.set_active_layout("ru");
        // The field shows the English interpretation of a Russian token:
        // replay it under English, which then switches to Russian.
        match reconcile_token(&mut agent, "привет", &Key::Space, "ghbdtn ") {
            Some(AgentAction::Switch {
                target_language,
                converted,
                ..
            }) => {
                assert_eq!(target_language, "ru");
                assert_eq!(converted, "привет ");
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn comparison_ignores_terminator_punctuation() {
        assert_eq!(comparable("ltkf& "), "ltkf");
        assert_eq!(comparable("дела?"), "дела");
        assert_eq!(comparable("Ghbdtn!"), "ghbdtn");
    }

    #[test]
    fn matching_field_text_needs_no_reconciliation() {
        let mut agent = test_agent();
        agent.set_active_layout("ru");
        assert_eq!(
            reconcile_token(&mut agent, "привет", &Key::Space, "привет "),
            None
        );
    }

    #[test]
    fn a_field_in_the_other_layout_is_not_forced() {
        let mut agent = test_agent();
        agent.set_active_layout("en");
        // The field already holds the Russian text: checking it must not
        // change the layout under the user's fingers.
        assert_eq!(
            reconcile_token(&mut agent, "ghbdtn", &Key::Space, "привет "),
            None
        );
    }

    #[test]
    fn equal_key_counts_pair() {
        assert!(pair_layouts(layout("a", 3), layout("b", 3)).is_some());
    }

    #[test]
    fn different_key_counts_are_refused() {
        assert!(pair_layouts(layout("a", 3), layout("b", 4)).is_none());
    }

    #[test]
    fn click_tracker_detects_a_double_click() {
        let now = Instant::now();
        let mut clicks = ClickTracker::default();
        assert!(!clicks.register(1, true, now));
        // A release does not count.
        assert!(!clicks.register(1, false, now));
        assert!(clicks.register(1, true, now + Duration::from_millis(200)));
        // The pair is consumed: the next press is single again.
        assert!(!clicks.register(1, true, now + Duration::from_millis(300)));
        // Too slow is not a double click.
        assert!(!clicks.register(1, true, now + Duration::from_secs(2)));
        // Other buttons are ignored.
        assert!(!clicks.register(3, true, now + Duration::from_secs(3)));
    }

    #[test]
    fn sealed_tail_converts_at_flush_time() {
        let mut pending = Deferred::new("ru".into(), "ghbdtn ", "привет ", None, true);
        assert!(pending.extend_after_seal('r'));
        assert!(pending.extend_after_seal('f'));
        assert!(pending.extend_after_seal(' '));
        assert_eq!(pending.tail, "rf ");
        let agent = test_agent();
        assert!(!pending.convert_trailing_tail(agent.pair(), agent.detector()));
        assert_eq!(pending.raw, "ghbdtn rf ");
        assert_eq!(pending.converted, "привет ка ");
        assert!(pending.tail.is_empty());
    }

    #[test]
    fn mixed_latin_and_already_cyrillic_tail_converts_cleanly() {
        let mut pending = Deferred::new("ru".into(), "ghbdtn ", "привет ", None, true);
        assert!(pending.extend_after_seal('r'));
        assert!(pending.extend_after_seal('а'));
        let agent = test_agent();
        assert!(!pending.convert_trailing_tail(agent.pair(), agent.detector()));
        assert_eq!(pending.raw, "ghbdtn rа");
        assert_eq!(pending.converted, "привет ка");
        assert!(pending.tail.is_empty());
    }

    #[test]
    fn known_word_tail_keeps_its_layout_after_a_switch() {
        let agent = test_agent();
        let mut pending = Deferred::new("en".into(), "руддщ ", "hello ", None, true);
        for c in "еще ".chars() {
            assert!(pending.extend_after_seal(c));
        }
        assert!(pending.convert_trailing_tail(agent.pair(), agent.detector()));
        assert_eq!(pending.raw, "руддщ еще ");
        assert_eq!(pending.converted, "hello еще ");
        assert_eq!(pending.tail, "еще ");
        assert!(agent.detector().has_core_word("еще", "ru"));
        assert!(!agent.detector().has_core_word("rf", "en"));
    }

    #[test]
    fn a_sealed_run_is_bounded() {
        let mut pending = Deferred::new("ru".into(), "ghbdtn ", "привет ", None, true);
        while pending.raw.chars().count() < MAX_SEALED_RUN_CHARS {
            assert!(pending.extend_after_seal('x'));
        }
        assert_eq!(pending.raw.chars().count(), MAX_SEALED_RUN_CHARS);
        assert!(!pending.extend_after_seal('x'));
    }

    #[test]
    fn deferred_tracks_typed_and_converted() {
        let mut pending = Deferred::new("ru".into(), "ghbdtn", "привет", None, false);
        pending.push('x');
        assert_eq!(pending.raw, "ghbdtnx");
        assert_eq!(pending.converted, "приветx");
        assert_eq!(pending.tail, "x");
        pending.backspace();
        assert_eq!(
            (
                pending.raw.as_str(),
                pending.converted.as_str(),
                pending.tail.as_str()
            ),
            ("ghbdtn", "привет", "")
        );
    }

    #[test]
    fn deferred_folds_the_next_conversion() {
        let mut pending = Deferred::new("ru".into(), "ghbdtn ", "привет ", None, false);
        // The next token arrives character by character, space included.
        pending.push('x');
        pending.push(' ');
        // The engine converts the tail "x " into "ч ".
        pending.apply("ru", "x ", "ч ", None);
        assert!(pending.valid);
        assert_eq!(pending.converted, "привет ч ");
        assert_eq!(pending.tail, "");
        assert_eq!(pending.raw, "ghbdtn x ");
    }

    #[test]
    fn deferred_keeps_unconverted_tail_before_the_matched_token() {
        // "xy" was typed as-is, then "z" was converted: only "z" leaves the
        // tail, "xy" must stay or the replacement retypes it in the target
        // layout.
        let mut pending = Deferred::resume("ru".into(), "xy".into());
        pending.push('z');
        pending.apply("ru", "z", "я", None);
        assert!(pending.valid);
        assert_eq!(pending.converted, "xyя");
        assert_eq!(pending.tail, "xy");
    }

    #[test]
    fn deferred_is_invalidated_when_the_conversion_crosses_the_tail() {
        let mut pending = Deferred::new("ru".into(), "gh", "пр", None, false);
        pending.push('x');
        // The matched token starts before the tail: the mirror is stale.
        pending.apply("ru", "рx", "кх", None);
        assert!(!pending.valid);
    }

    #[test]
    fn deferred_is_invalidated_when_the_mirror_drifted() {
        let mut pending = Deferred::new("ru".into(), "ghbdtn", "привет", None, false);
        pending.apply("ru", "zzz", "яяя", None);
        assert!(!pending.valid);
    }

    #[test]
    fn deferred_resume_starts_from_the_tail() {
        let pending = Deferred::resume("ru".into(), "x ".into());
        assert_eq!(pending.raw, "x ");
        assert_eq!(pending.converted, "x ");
        assert_eq!(pending.tail, "x ");
        assert!(pending.valid);
    }

    #[test]
    fn dropping_an_unapplied_run_clears_undo_and_follows_the_layout() {
        let mut agent = test_agent();
        agent.set_active_layout("en");
        for c in "ghbdtn ".chars() {
            let _ = agent.on_key(plain_key(Key::Char(c)));
        }
        assert!(agent.can_undo());
        assert_eq!(agent.active_layout(), "ru");
        let mut deferred = Some(Deferred::new(
            "ru".into(),
            "ghbdtn ",
            "привет ",
            None,
            false,
        ));
        drop_deferred(&mut agent, &mut deferred, Some("en".into()));
        assert!(deferred.is_none());
        assert!(!agent.can_undo());
        assert_eq!(agent.active_layout(), "en");
    }

    #[test]
    fn dropping_a_drifted_run_also_resets_the_engine() {
        let mut agent = test_agent();
        agent.set_active_layout("en");
        for c in "ghbdtn ".chars() {
            let _ = agent.on_key(plain_key(Key::Char(c)));
        }
        assert!(agent.can_undo());
        let mut pending = Deferred::new("ru".into(), "ghbdtn ", "привет ", None, false);
        pending.valid = false;
        let mut deferred = Some(pending);
        drop_deferred(&mut agent, &mut deferred, Some("en".into()));
        assert!(deferred.is_none());
        assert!(!agent.can_undo());
        assert_eq!(agent.active_layout(), "en");
    }

    #[test]
    fn dropping_an_applied_tail_keeps_undo() {
        let mut agent = test_agent();
        agent.set_active_layout("en");
        for c in "ghbdtn ".chars() {
            let _ = agent.on_key(plain_key(Key::Char(c)));
        }
        assert!(agent.can_undo());
        // A tail is already in the field; dropping it is not an undo.
        let mut deferred = Some(Deferred::resume("ru".into(), "x ".into()));
        drop_deferred(&mut agent, &mut deferred, Some("ru".into()));
        assert!(deferred.is_none());
        assert!(agent.can_undo());
        assert_eq!(agent.active_layout(), "ru");
    }

    #[test]
    fn ipc_commands_parse() {
        assert!(matches!(
            parse_ipc_command("expand-snippet привет мир\n"),
            Some(IpcCommand::ExpandSnippet(trigger)) if trigger == "привет мир"
        ));
        assert!(parse_ipc_command("expand-snippet ").is_none());
        assert!(matches!(
            parse_ipc_command("switch-layout my layout"),
            Some(IpcCommand::SwitchLayout(id)) if id == "my layout"
        ));
    }

    #[test]
    fn search_urls_are_encoded() {
        assert_eq!(
            search_url_for("https://example.com/?q={query}", "привет мир"),
            "https://example.com/?q=%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82+%D0%BC%D0%B8%D1%80"
        );
        assert_eq!(
            search_url_for("https://example.com/", "x"),
            "https://example.com/"
        );
    }

    #[test]
    fn the_selection_language_follows_the_script() {
        assert_eq!(text_language("привет"), Some("ru"));
        assert_eq!(text_language("hello"), Some("latin"));
        // The last script wins in mixed text.
        assert_eq!(text_language("hello мир"), Some("ru"));
        assert_eq!(text_language("мир hello"), Some("latin"));
        assert_eq!(text_language("123 !?"), None);
        assert_eq!(text_language(""), None);
        assert_eq!(text_language("привіт"), Some("uk"));
        // No Ukrainian-specific letters: ambiguous Cyrillic defaults to Russian.
        assert_eq!(text_language("дякую"), Some("ru"));
        assert_eq!(text_language("текст"), Some("ru"));
    }

    #[test]
    fn editing_chords_are_distinguished_from_other_keys() {
        assert!(is_editing_chord(&Key::Char('v'), true, false, false));
        assert!(is_editing_chord(&Key::Char('x'), true, false, false));
        assert!(is_editing_chord(&Key::Backspace, true, false, false));
        assert!(!is_editing_chord(&Key::Char('c'), true, false, false));
        assert!(!is_editing_chord(&Key::Char('v'), false, false, false));
        assert!(!is_editing_chord(&Key::Char('a'), false, true, false));
    }

    #[test]
    fn deferred_records_its_source_window() {
        let pending =
            Deferred::new("ru".into(), "ghbdtn ", "привет ", None, true).with_window_id(Some(77));
        assert_eq!(pending.window_id, Some(77));
        assert_eq!(Deferred::resume("ru".into(), "x ".into()).window_id, None);
    }

    #[test]
    fn spawned_children_are_reaped_without_zombies() {
        let our_pid = std::process::id().to_string();
        for _ in 0..15 {
            if let Ok(child) = ProcessCommand::new("true")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                reap_child(child);
            }
        }
        // Keep a long-running child open at the same time to prove it does
        // not block reaping of the short-lived ones.
        let sleeper = ProcessCommand::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        std::thread::sleep(Duration::from_millis(600));
        let zombies = ProcessCommand::new("ps")
            .args(["-o", "stat=", "--ppid", &our_pid])
            .output()
            .map(|out| {
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .filter(|line| line.trim().starts_with('Z'))
                    .count()
            })
            .unwrap_or(0);
        if let Ok(mut sleeper) = sleeper {
            let _ = sleeper.kill();
            let _ = sleeper.wait();
        }
        assert_eq!(zombies, 0, "reaper left zombie children behind");
    }

    #[test]
    fn clock_jump_detects_suspend_not_normal_idle() {
        // 4-hour S3 suspend: wall clock moved 4h, monotonic barely moved.
        assert!(clock_jump_detected(
            Some(Duration::from_secs(4 * 3600)),
            Duration::from_secs(2)
        ));
        // Short 6-second suspend/resume (common on quick lid close): still suspend.
        assert!(clock_jump_detected(
            Some(Duration::from_millis(6_500)),
            Duration::from_millis(100)
        ));
        // Normal 10-minute idle without suspend: both clocks moved 10 min.
        assert!(!clock_jump_detected(
            Some(Duration::from_secs(600)),
            Duration::from_secs(600)
        ));
        assert!(!clock_jump_detected(
            Some(Duration::from_millis(150)),
            Duration::from_millis(150)
        ));
        // Clock stepped backwards or NTP correction anomaly.
        assert!(clock_jump_detected(None, Duration::from_millis(10)));
    }

    #[test]
    fn exe_path_cache_resolves_current_process() {
        let expected = std::fs::read_link(format!("/proc/{}/exe", std::process::id())).ok();
        assert_eq!(cached_exe_path(std::process::id()), expected);
        // Cached second call agrees.
        assert_eq!(cached_exe_path(std::process::id()), expected);
    }
}

#[test]
fn split_prefix_for_tail_preserves_only_the_tail() {
    assert_eq!(
        split_prefix_for_tail("ghbdtn rfr ", "привет rfr ", "rfr "),
        Some(("ghbdtn ".to_string(), "привет ".to_string()))
    );
    assert_eq!(
        split_prefix_for_tail("ghbdtn ", "привет ", ""),
        Some(("ghbdtn ".to_string(), "привет ".to_string()))
    );
    assert_eq!(split_prefix_for_tail("abcdef", "uvwxyz", "xyz"), None);
}
