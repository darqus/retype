//! Platform notifications, download prompts, and background check flows.

use std::path::{Path, PathBuf};
#[cfg(any(unix, windows))]
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use retype_config::Config;

use crate::fetch::{default_download_dir, download_verified_package};
use crate::manifest::Manifest;
use crate::{check_for_update, disabled_message, UpdateStatus};

static MANUAL_BUSY: AtomicBool = AtomicBool::new(false);
static DOWNLOAD_BUSY: AtomicBool = AtomicBool::new(false);

/// Show a brief, non-blocking notification to the user.
pub fn notify_user(message: &str) {
    show_notice("Retype", message, false);
}

/// Startup check: only runs when `update-check` is enabled in the freshly
/// loaded configuration. Reports only a newer version to the user; offline or
/// parse errors are logged and stay quiet.
///
/// `config_path` is the daemon's `--config` path, or `None` for the default
/// location. The configuration is re-read inside the thread.
pub fn spawn_auto_check(current_version: &'static str, config_path: Option<PathBuf>) {
    let spawned = std::thread::Builder::new()
        .name("retype-update".into())
        .spawn(move || {
            let config = Config::load(config_path.as_deref()).unwrap_or_default();
            if !config.update_check {
                return;
            }
            match check_for_update(&config, current_version) {
                Ok(UpdateStatus::Available(manifest)) => {
                    offer_available_update(&manifest, current_version, false);
                }
                Ok(_) => {}
                Err(error) => eprintln!("retype: update check failed: {error}"),
            }
        });
    if let Err(error) = spawned {
        eprintln!("retype: cannot start the update check thread: {error}");
    }
}

/// Explicit user check (tray, menu bar, IPC): always reports its outcome.
/// Never touches the network when `update-check` is disabled.
pub fn spawn_manual_check(current_version: &'static str, config_path: Option<PathBuf>) {
    if MANUAL_BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("retype-update-manual".into())
        .spawn(move || {
            let _busy = ResetOnDrop(&MANUAL_BUSY);
            // Re-read from disk: the daemon may have been running for months.
            let config = Config::load(config_path.as_deref()).unwrap_or_default();
            match check_for_update(&config, current_version) {
                Ok(UpdateStatus::Disabled) => {
                    show_notice("Retype updates", &disabled_message(), false);
                }
                Ok(UpdateStatus::UpToDate) => {
                    show_notice(
                        "Retype updates",
                        &format!("Retype is up to date ({current_version})."),
                        false,
                    );
                }
                Ok(UpdateStatus::Available(manifest)) => {
                    offer_available_update(&manifest, current_version, true);
                }
                Err(error) => {
                    show_notice(
                        "Retype update check failed",
                        &format!("Could not check for updates:\n{error}"),
                        true,
                    );
                }
            }
        });
    if spawned.is_err() {
        MANUAL_BUSY.store(false, Ordering::SeqCst);
    }
}

/// Explicit user download trigger (tray menu): checks the signed manifest and
/// downloads + verifies the package when a newer version exists. Never installs.
pub fn spawn_manual_download(current_version: &'static str, config_path: Option<PathBuf>) {
    if DOWNLOAD_BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("retype-update-download".into())
        .spawn(move || {
            let _busy = ResetOnDrop(&DOWNLOAD_BUSY);
            let config = Config::load(config_path.as_deref()).unwrap_or_default();
            match check_for_update(&config, current_version) {
                Ok(UpdateStatus::Available(manifest)) => download_and_reveal(&manifest),
                Ok(UpdateStatus::UpToDate) => {
                    show_notice(
                        "Retype updates",
                        &format!("Retype is up to date ({current_version})."),
                        false,
                    );
                }
                Ok(UpdateStatus::Disabled) => {
                    show_notice("Retype updates", &disabled_message(), false);
                }
                Err(error) => {
                    show_notice(
                        "Retype update failed",
                        &format!("Could not download the update:\n{error}"),
                        true,
                    );
                }
            }
        });
    if spawned.is_err() {
        DOWNLOAD_BUSY.store(false, Ordering::SeqCst);
    }
}

fn offer_available_update(manifest: &Manifest, current_version: &str, manual: bool) {
    #[cfg(target_os = "linux")]
    {
        let body = format!(
            "Retype {} is available (current {current_version}).\nDownload from the tray menu, Settings → Updates, or run: {} update download",
            manifest.version,
            crate::program_name()
        );
        let expire_ms = if manual { 20_000 } else { 15_000 };
        linux_notify("Retype update available", &body, expire_ms);
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let text = format!(
            "Retype {} is available (current version: {current_version}).\n\nDownload the package and verify its SHA-256 checksum now?\nNothing is installed automatically.",
            manifest.version
        );
        if confirm_download(&text, manual) {
            download_and_reveal(manifest);
        }
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = (manifest, current_version, manual);
    }
}

fn download_and_reveal(manifest: &Manifest) {
    #[cfg(target_os = "linux")]
    linux_notify(
        "Retype update",
        &format!(
            "Downloading Retype {} and checking SHA-256…",
            manifest.version
        ),
        8_000,
    );

    match download_verified_package(manifest, &default_download_dir()) {
        Ok(path) => offer_reveal(&path, &manifest.version),
        Err(error) => show_notice(
            "Retype download failed",
            &format!("Could not download or verify the update:\n{error}"),
            true,
        ),
    }
}

fn show_notice(title: &str, message: &str, error: bool) {
    #[cfg(target_os = "linux")]
    {
        let _ = error;
        linux_notify(title, message, 12_000);
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MB_ICONINFORMATION, MB_ICONWARNING, MB_OK,
        };
        let _guard = DialogGuard::try_acquire();
        if _guard.is_some() {
            let icon = if error {
                MB_ICONWARNING
            } else {
                MB_ICONINFORMATION
            };
            message_box(message, title, MB_OK | icon);
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = error;
        let _guard = DialogGuard::try_acquire();
        if _guard.is_some() {
            osascript_notice(message, title);
        }
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = (title, message, error);
    }
}

fn offer_reveal(path: &Path, version: &str) {
    #[cfg(target_os = "linux")]
    {
        let message = format!(
            "Retype {version} downloaded and verified (SHA-256 OK):\n{}\nOpening the folder for manual installation.",
            path.display()
        );
        linux_notify("Retype package verified", &message, 20_000);
        reveal_in_file_manager(path);
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{IDYES, MB_ICONINFORMATION, MB_YESNO};
        let text = format!(
            "Retype {version} downloaded and verified (SHA-256 OK):\n{}\n\nOpen the download folder now?",
            path.display()
        );
        let _guard = DialogGuard::try_acquire();
        if _guard.is_some()
            && message_box(
                &text,
                "Retype update downloaded",
                MB_YESNO | MB_ICONINFORMATION,
            ) == IDYES
        {
            reveal_in_file_manager(path);
        }
    }
    #[cfg(target_os = "macos")]
    {
        let text = format!(
            "Retype {version} downloaded and verified (SHA-256 OK):\n{}\n\nReveal the package in Finder to install it manually?",
            path.display()
        );
        let _guard = DialogGuard::try_acquire();
        if _guard.is_some()
            && osascript_choice(
                &text,
                "Retype update downloaded",
                "Later",
                "Reveal in Finder",
                None,
            )
        {
            reveal_in_file_manager(path);
        }
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = (path, version);
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn confirm_download(text: &str, manual: bool) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{IDYES, MB_ICONINFORMATION, MB_YESNO};
        let _ = manual;
        let _guard = DialogGuard::try_acquire();
        _guard.is_some()
            && message_box(text, "Retype update", MB_YESNO | MB_ICONINFORMATION) == IDYES
    }
    #[cfg(target_os = "macos")]
    {
        let _guard = DialogGuard::try_acquire();
        _guard.is_some()
            && osascript_choice(
                text,
                "Retype update",
                "Later",
                "Download",
                if manual { None } else { Some(180) },
            )
    }
}

/// Keep at most one native modal dialog on screen at a time.
#[cfg(any(windows, target_os = "macos"))]
struct DialogGuard;

#[cfg(any(windows, target_os = "macos"))]
static DIALOG_ACTIVE: AtomicBool = AtomicBool::new(false);

#[cfg(any(windows, target_os = "macos"))]
impl DialogGuard {
    fn try_acquire() -> Option<Self> {
        if DIALOG_ACTIVE.swap(true, Ordering::SeqCst) {
            None
        } else {
            Some(Self)
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
impl Drop for DialogGuard {
    fn drop(&mut self) {
        DIALOG_ACTIVE.store(false, Ordering::SeqCst);
    }
}

struct ResetOnDrop(&'static AtomicBool);

impl Drop for ResetOnDrop {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[cfg(target_os = "linux")]
fn linux_notify(summary: &str, body: &str, expire_ms: u32) {
    let mut command = Command::new("notify-send");
    command
        .arg("--app-name=Retype")
        .arg(format!("--expire-time={expire_ms}"))
        .arg("--urgency=normal")
        .arg("--")
        .arg(summary)
        .arg(body);
    if let Ok(child) = spawn_detached(&mut command) {
        reap_child(child);
    } else {
        eprintln!("retype: {summary}: {body}");
    }
}

#[cfg(unix)]
fn spawn_detached(command: &mut Command) -> std::io::Result<std::process::Child> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

#[cfg(unix)]
fn reap_child(mut child: std::process::Child) {
    let _ = std::thread::Builder::new()
        .name("retype-update-reap".into())
        .spawn(move || {
            let _ = child.wait();
        });
}

/// Reveal a downloaded file in the OS file manager, selecting it where the
/// platform supports that. Never opens or executes the file itself.
pub fn reveal_in_file_manager(path: &Path) {
    #[cfg(target_os = "linux")]
    {
        let target = path.parent().unwrap_or(path);
        if let Ok(child) = spawn_detached(Command::new("xdg-open").arg(target)) {
            reap_child(child);
        }
    }
    #[cfg(windows)]
    {
        // `explorer /select,"<path>"` opens the folder with the file selected.
        // The path is quoted separately from the switch so folders with
        // spaces work; Explorer reports exit status 1 even on success, so
        // spawn and forget.
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = Command::new("explorer.exe");
        command
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        let _ = command.spawn();
    }
    #[cfg(target_os = "macos")]
    {
        // `open -R` reveals the file in Finder; it never opens or runs it.
        if let Ok(child) = spawn_detached(Command::new("/usr/bin/open").arg("-R").arg(path)) {
            reap_child(child);
        }
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = path;
    }
}

#[cfg(windows)]
fn wide(value: &str) -> Vec<u16> {
    value
        .replace('\0', "")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
fn message_box(text: &str, title: &str, style: u32) -> i32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_SETFOREGROUND};
    let text_w = wide(text);
    let title_w = wide(title);
    // SAFETY: `text_w` and `title_w` are NUL-terminated and live for the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text_w.as_ptr(),
            title_w.as_ptr(),
            style | MB_SETFOREGROUND,
        )
    }
}

#[cfg(target_os = "macos")]
fn osascript_notice(text: &str, title: &str) {
    const SCRIPT: &str = "on run argv\ndisplay dialog (item 1 of argv) with title (item 2 of argv) buttons {\"OK\"} default button \"OK\" giving up after 30\nend run";
    let _ = run_osascript(SCRIPT, &[text, title]);
}

#[cfg(target_os = "macos")]
fn osascript_choice(
    text: &str,
    title: &str,
    left: &str,
    right: &str,
    timeout_secs: Option<u32>,
) -> bool {
    let script = choice_script(timeout_secs);
    let expected = format!("button returned:{right}");
    run_osascript(&script, &[text, title, left, right])
        .is_some_and(|out| button_clicked(&out, &expected))
}

/// All user-controlled strings travel via `argv`, never inside the script text.
#[cfg(any(target_os = "macos", test))]
fn choice_script(timeout_secs: Option<u32>) -> String {
    match timeout_secs {
        Some(secs) => format!(
            "on run argv\ndisplay dialog (item 1 of argv) with title (item 2 of argv) buttons {{(item 3 of argv), (item 4 of argv)}} default button (item 4 of argv) giving up after {secs}\nend run"
        ),
        None => "on run argv\ndisplay dialog (item 1 of argv) with title (item 2 of argv) buttons {(item 3 of argv), (item 4 of argv)} default button (item 4 of argv)\nend run".to_string(),
    }
}

#[cfg(any(target_os = "macos", test))]
fn button_clicked(stdout: &str, expected: &str) -> bool {
    stdout.lines().any(|line| line.trim() == expected)
}

#[cfg(target_os = "macos")]
fn run_osascript(script: &str, args: &[&str]) -> Option<String> {
    let output = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .arg("--")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if output.status.success() {
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applescript_keeps_strings_out_of_code_and_parses_exact_button() {
        let injection = "Download\" or do shell script \"echo pwned";
        let script = choice_script(Some(180));
        assert!(!script.contains(injection));
        assert!(script.contains("giving up after 180"));
        assert!(script.contains("item 1 of argv"));
        assert!(!choice_script(None).contains("giving up after"));

        let out = "button returned:Later, gave up:false\n";
        assert!(!button_clicked(out, "button returned:Download"));
        assert!(button_clicked(
            "button returned:Download\n",
            "button returned:Download"
        ));
        assert!(!button_clicked(
            "button returned:Download later\n",
            "button returned:Download"
        ));
    }
}
