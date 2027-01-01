//! Best-effort secure-input detection for Linux.
//!
//! Nothing here subscribes to AT-SPI events: registering any accessibility
//! event listener makes Qt applications (Double Commander among them) stop
//! accepting keyboard input. The focused field is instead checked on demand
//! right before a replacement (`field_text`), and password-shaped tokens arm
//! the agent's own heuristic. The session lock state still comes from logind.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_lite::StreamExt;
use retype_platform::{Result, SecureInputProvider};

/// A secure-input flag shared with the daemon.
#[derive(Clone, Debug)]
pub struct SharedSecureInput {
    secure: Arc<AtomicBool>,
    known: Arc<AtomicBool>,
    terminal: Arc<AtomicBool>,
    /// The session is locked (from logind's LockedHint).
    locked: Arc<AtomicBool>,
}

impl SharedSecureInput {
    pub fn new() -> Self {
        Self {
            secure: Arc::new(AtomicBool::new(false)),
            known: Arc::new(AtomicBool::new(false)),
            terminal: Arc::new(AtomicBool::new(false)),
            locked: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn get(&self) -> bool {
        self.secure.load(Ordering::Relaxed) || self.locked.load(Ordering::Relaxed)
    }

    /// Whether logind reports the session lock screen active right now.
    pub fn is_locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed)
    }

    /// True when the focused application is a terminal.
    pub fn is_terminal(&self) -> bool {
        self.terminal.load(Ordering::Relaxed)
    }

    /// Update whether the focused application is a terminal.
    ///
    /// Derived from the foreground application context instead of an AT-SPI
    /// listener, because registering one breaks Qt keyboard input.
    pub fn set_terminal(&self, terminal: bool) {
        self.terminal.store(terminal, Ordering::Relaxed);
    }
}

impl Default for SharedSecureInput {
    fn default() -> Self {
        Self::new()
    }
}

impl retype_desktop::SecureState for SharedSecureInput {
    fn get(&self) -> bool {
        SharedSecureInput::get(self)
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

/// Start the secure-input state for this session.
///
/// No accessibility events are registered (see the module docs). The lock
/// state is `known` only after logind's initial `LockedHint` read succeeded.
pub fn start() -> SharedSecureInput {
    let shared = SharedSecureInput::new();
    let has_session = std::env::var("XDG_SESSION_ID").is_ok_and(|id| !id.is_empty());
    if !has_session {
        // No logind session to follow (e.g. an isolated test session).
        shared.known.store(true, Ordering::Relaxed);
    }
    start_lock_monitor(Arc::clone(&shared.locked), Arc::clone(&shared.known));
    shared
}

/// How often the session lock state is checked.
/// Watch logind's LockedHint so the lock screen is treated as secure input
/// even when AT-SPI does not report a password field.
fn start_lock_monitor(locked: Arc<AtomicBool>, known: Arc<AtomicBool>) {
    let Some(session) = std::env::var("XDG_SESSION_ID")
        .ok()
        .filter(|id| !id.is_empty())
    else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("retype-lock".into())
        .spawn(move || loop {
            futures_lite::future::block_on(follow_lock(&session, &locked, &known));
            // While the lock state cannot be read it is UNKNOWN (fail closed),
            // never optimistically "not locked".
            known.store(false, Ordering::Relaxed);
            // The bus or logind went away; try again later.
            std::thread::sleep(LOCK_RETRY);
        });
}

/// Wait before reconnecting to logind after the connection drops.
const LOCK_RETRY: Duration = Duration::from_secs(5);

/// Follow the session's LockedHint property until the connection drops.
async fn follow_lock(session: &str, locked: &AtomicBool, known: &AtomicBool) {
    let Ok(connection) = zbus::Connection::system().await else {
        return;
    };
    let path = format!("/org/freedesktop/login1/session/{session}");
    let Ok(session_proxy) = zbus::Proxy::new(
        &connection,
        "org.freedesktop.login1",
        path.as_str(),
        "org.freedesktop.login1.Session",
    )
    .await
    else {
        return;
    };
    if let Ok(state) = session_proxy.get_property::<bool>("LockedHint").await {
        locked.store(state, Ordering::Relaxed);
        known.store(true, Ordering::Relaxed);
    } else {
        return;
    }
    let mut changes = session_proxy
        .receive_property_changed::<bool>("LockedHint")
        .await;
    while let Some(change) = changes.next().await {
        if let Ok(state) = change.get().await {
            locked.store(state, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use zbus::zvariant::OwnedValue;

    /// Minimal logind session for the integration test.
    struct FakeSession;

    #[zbus::interface(name = "org.freedesktop.login1.Session")]
    impl FakeSession {
        #[zbus(property)]
        fn locked_hint(&self) -> bool {
            false
        }
    }

    #[test]
    #[ignore = "requires a private bus (run scripts/lock-check.sh)"]
    fn locked_hint_follows_logind_signals() {
        const SESSION_PATH: &str = "/org/freedesktop/login1/session/1";
        let service = zbus::blocking::Connection::session().expect("bus");
        service
            .request_name("org.freedesktop.login1")
            .expect("logind name");
        service
            .object_server()
            .at(SESSION_PATH, FakeSession)
            .expect("export the fake session");
        let locked = Arc::new(AtomicBool::new(false));
        let thread_locked = Arc::clone(&locked);
        let known = Arc::new(AtomicBool::new(false));
        let thread_known = Arc::clone(&known);
        std::thread::spawn(move || {
            futures_lite::future::block_on(follow_lock("1", &thread_locked, &thread_known));
        });

        // Wait for the initial property read and the signal subscription.
        std::thread::sleep(Duration::from_millis(300));
        service
            .emit_signal(
                None::<&str>,
                SESSION_PATH,
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &(
                    "org.freedesktop.login1.Session",
                    HashMap::from([("LockedHint".to_string(), OwnedValue::from(true))]),
                    Vec::<String>::new(),
                ),
            )
            .expect("properties changed");

        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !locked.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(locked.load(Ordering::Relaxed));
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

    #[test]
    fn terminal_state_is_shared() {
        let shared = SharedSecureInput::new();
        assert!(!shared.is_terminal());
        shared.set_terminal(true);
        assert!(shared.is_terminal());
        shared.set_terminal(false);
        assert!(!shared.is_terminal());
    }
}
