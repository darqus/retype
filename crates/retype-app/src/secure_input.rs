//! Best-effort secure-input detection for Linux through AT-SPI2.
//!
//! The accessibility bus reports focus changes. When the focused object is a
//! password field, the shared flag is set and the replacement executor refuses
//! to touch the text. If AT-SPI is unavailable or a role query fails, state
//! is unknown and the replacement executor fails closed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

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
}

impl SharedSecureInput {
    pub fn new() -> Self {
        Self {
            secure: Arc::new(AtomicBool::new(false)),
            known: Arc::new(AtomicBool::new(false)),
            terminal: Arc::new(AtomicBool::new(false)),
            focused: Arc::new(Mutex::new(None)),
        }
    }

    pub fn get(&self) -> bool {
        self.secure.load(Ordering::Relaxed)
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
    shared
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
        if let Ok(role) = proxy.get_role().await {
            known.store(true, Ordering::Relaxed);
            flag.store(role == Role::PasswordText, Ordering::Relaxed);
            terminal.store(role == Role::Terminal, Ordering::Relaxed);
        } else {
            // A role-query failure is unknown, never an instruction to replace.
            known.store(false, Ordering::Relaxed);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
