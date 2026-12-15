//! Best-effort secure-input detection for Linux through AT-SPI2.
//!
//! The accessibility bus reports focus changes. When the focused object is a
//! password field, the shared flag is set and the replacement executor refuses
//! to touch the text. If AT-SPI is unavailable or a role query fails, state
//! is unknown and the replacement executor fails closed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use atspi::connection::AccessibilityConnection;
use atspi::events::focus::FocusEvents;
use atspi::events::Event;
use atspi::proxy::accessible::ObjectRefExt;
use atspi::{ObjectRef, Role};
use futures_lite::StreamExt;
use retype_platform::{Result, SecureInputProvider};

/// A secure-input flag shared with the daemon.
#[derive(Clone, Debug)]
pub struct SharedSecureInput {
    secure: Arc<AtomicBool>,
    known: Arc<AtomicBool>,
    terminal: Arc<AtomicBool>,
    focused: Arc<Mutex<Option<ObjectRef>>>,
    /// The session is locked (from logind's LockedHint).
    locked: Arc<AtomicBool>,
}

impl SharedSecureInput {
    pub fn new() -> Self {
        Self {
            secure: Arc::new(AtomicBool::new(false)),
            known: Arc::new(AtomicBool::new(false)),
            terminal: Arc::new(AtomicBool::new(false)),
            focused: Arc::new(Mutex::new(None)),
            locked: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn get(&self) -> bool {
        self.secure.load(Ordering::Relaxed) || self.locked.load(Ordering::Relaxed)
    }

    /// True when the focused accessible object is a terminal.
    pub fn is_terminal(&self) -> bool {
        self.terminal.load(Ordering::Relaxed)
    }

    /// The focused accessible object, if one has been seen.
    /// Shared slot updated by the focus monitor.
    pub fn focused_slot(&self) -> Arc<Mutex<Option<ObjectRef>>> {
        Arc::clone(&self.focused)
    }
}

impl Default for SharedSecureInput {
    fn default() -> Self {
        Self::new()
    }
}

impl SecureInputProvider for SharedSecureInput {
    fn is_secure(&self) -> Result<bool> {
        if self.known.load(Ordering::Relaxed) {
            Ok(self.get())
        } else {
            Err(retype_platform::PlatformError::new(
                "secure-input state is unknown",
            ))
        }
    }
}

/// Start the AT-SPI focus monitor in a background thread.
pub fn start_monitor() -> SharedSecureInput {
    let shared = SharedSecureInput::new();
    let flag = Arc::clone(&shared.secure);
    let known = Arc::clone(&shared.known);
    let terminal = Arc::clone(&shared.terminal);
    let focused = Arc::clone(&shared.focused);
    let spawned = std::thread::Builder::new()
        .name("retype-atspi".into())
        .spawn(move || {
            if let Err(error) =
                futures_lite::future::block_on(monitor(flag, known, terminal, focused))
            {
                eprintln!("retype: secure-input monitor unavailable: {error}");
            }
        });
    if let Err(error) = spawned {
        eprintln!("retype: cannot start secure-input monitor: {error}");
    }
    start_lock_monitor(Arc::clone(&shared.locked));
    shared
}

/// How often the session lock state is checked.
const LOCK_CHECK: Duration = Duration::from_secs(1);

/// Watch logind's LockedHint so the lock screen is treated as secure input
/// even when AT-SPI does not report a password field.
fn start_lock_monitor(locked: Arc<AtomicBool>) {
    let Some(session) = std::env::var("XDG_SESSION_ID")
        .ok()
        .filter(|id| !id.is_empty())
    else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("retype-lock".into())
        .spawn(move || loop {
            if let Some(state) = session_locked(&session) {
                locked.store(state, Ordering::Relaxed);
            }
            std::thread::sleep(LOCK_CHECK);
        });
}

/// Query logind for the session's lock state.
fn session_locked(session: &str) -> Option<bool> {
    let output = std::process::Command::new("loginctl")
        .args(["show-session", session, "-p", "LockedHint"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    locked_hint(&String::from_utf8_lossy(&output.stdout))
}

/// Parse `LockedHint=yes|no`.
fn locked_hint(output: &str) -> Option<bool> {
    let value = output.trim().strip_prefix("LockedHint=")?;
    match value {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

async fn monitor(
    flag: Arc<AtomicBool>,
    known: Arc<AtomicBool>,
    terminal: Arc<AtomicBool>,
    focused: Arc<Mutex<Option<ObjectRef>>>,
) -> std::result::Result<(), String> {
    let connection = AccessibilityConnection::new()
        .await
        .map_err(|error| error.to_string())?;
    connection
        .register_event::<FocusEvents>()
        .await
        .map_err(|error| error.to_string())?;
    known.store(true, Ordering::Relaxed);
    let mut events = connection.event_stream();

    while let Some(event) = events.next().await {
        let Ok(Event::Focus(FocusEvents::Focus(focus))) = event else {
            continue;
        };
        if let Ok(mut slot) = focused.lock() {
            *slot = Some(focus.item.clone());
        }
        let Ok(proxy) = focus
            .item
            .as_accessible_proxy(connection.connection())
            .await
        else {
            known.store(false, Ordering::Relaxed);
            continue;
        };
        match proxy.get_role().await {
            Ok(role) => apply_role(role, &flag, &known, &terminal),
            // A role-query failure is unknown, never an instruction to replace.
            Err(_) => known.store(false, Ordering::Relaxed),
        }
    }
    Ok(())
}

/// Record what a focused object's role means for input handling.
fn apply_role(role: Role, flag: &AtomicBool, known: &AtomicBool, terminal: &AtomicBool) {
    known.store(true, Ordering::Relaxed);
    flag.store(role == Role::PasswordText, Ordering::Relaxed);
    terminal.store(role == Role::Terminal, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_hint_is_parsed() {
        assert_eq!(locked_hint("LockedHint=yes\n"), Some(true));
        assert_eq!(locked_hint("LockedHint=no\n"), Some(false));
        assert_eq!(locked_hint("LockedHint=maybe\n"), None);
        assert_eq!(locked_hint("ActiveState=active\n"), None);
    }

    #[test]
    fn password_role_is_secure_and_terminal_is_not() {
        let flag = AtomicBool::new(false);
        let known = AtomicBool::new(false);
        let terminal = AtomicBool::new(false);
        apply_role(Role::PasswordText, &flag, &known, &terminal);
        assert!(known.load(Ordering::Relaxed));
        assert!(flag.load(Ordering::Relaxed));
        assert!(!terminal.load(Ordering::Relaxed));
        apply_role(Role::Terminal, &flag, &known, &terminal);
        assert!(known.load(Ordering::Relaxed));
        assert!(!flag.load(Ordering::Relaxed));
        assert!(terminal.load(Ordering::Relaxed));
        apply_role(Role::PushButton, &flag, &known, &terminal);
        assert!(!flag.load(Ordering::Relaxed));
        assert!(!terminal.load(Ordering::Relaxed));
    }

    #[test]
    fn shared_flag_is_visible_after_monitor_is_known() {
        let shared = SharedSecureInput::new();
        assert!(shared.is_secure().is_err());
        shared.known.store(true, Ordering::Relaxed);
        assert!(!shared.is_secure().unwrap());
        shared.secure.store(true, Ordering::Relaxed);
        assert!(shared.is_secure().unwrap());
    }
}
