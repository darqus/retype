//! Global shortcuts through the xdg-desktop-portal.
//!
//! Wayland compositors do not let clients grab keys. Without the privileged
//! evdev backend the `GlobalShortcuts` portal is the only way to receive
//! global hotkeys: the compositor shows its own dialog where the user assigns
//! keys to the shortcut ids we bind, and then emits `Activated` for them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use retype_platform::{PlatformError, Result};
use zbus::blocking::proxy::Proxy;
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const PORTAL_NAME: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SHORTCUTS_INTERFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
const REQUEST_INTERFACE: &str = "org.freedesktop.portal.Request";
const SESSION_INTERFACE: &str = "org.freedesktop.portal.Session";

fn portal_error(error: impl std::fmt::Display) -> PlatformError {
    PlatformError::new(format!("GlobalShortcuts portal: {error}"))
}

/// A string variant for the portal dictionaries.
fn string_value(text: &str) -> OwnedValue {
    OwnedValue::try_from(Value::from(text)).expect("string value")
}

/// A `a{sv}` dictionary from string pairs.
fn options(pairs: &[(&str, &str)]) -> HashMap<String, OwnedValue> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), string_value(value)))
        .collect()
}

/// Whether the compositor offers the GlobalShortcuts portal.
pub fn available() -> bool {
    let Ok(connection) = Connection::session() else {
        return false;
    };
    let Ok(portal) = Proxy::new(&connection, PORTAL_NAME, PORTAL_PATH, SHORTCUTS_INTERFACE) else {
        return false;
    };
    matches!(portal.get_property::<u32>("version"), Ok(version) if version >= 1)
}

/// A bound global-shortcuts session.
pub struct GlobalShortcuts {
    connection: Connection,
    session: OwnedObjectPath,
    activations: Receiver<String>,
    stop: Arc<AtomicBool>,
}

impl GlobalShortcuts {
    /// Create a session and bind `shortcuts` (`(id, description)` pairs).
    ///
    /// The compositor shows its assignment dialog; the returned object
    /// delivers activations by id.
    pub fn connect(shortcuts: &[(String, String)]) -> Result<Self> {
        let connection = Connection::session().map_err(portal_error)?;
        let unique = connection
            .unique_name()
            .map(ToString::to_string)
            .ok_or_else(|| portal_error("no unique bus name"))?;
        let sender = unique.trim_start_matches(':').replace('.', "_");
        let portal = Proxy::new(&connection, PORTAL_NAME, PORTAL_PATH, SHORTCUTS_INTERFACE)
            .map_err(portal_error)?;

        // CreateSession: the request's Response carries the session handle.
        let results = request(
            &connection,
            &portal,
            &sender,
            "retype_session",
            "CreateSession",
            &options(&[
                ("handle_token", "retype_session"),
                ("session_handle_token", "retype"),
            ]),
        )?;
        let session = results
            .get("session_handle")
            .and_then(|value| String::try_from(value.clone()).ok())
            .and_then(|path| OwnedObjectPath::try_from(path).ok())
            .ok_or_else(|| portal_error("the response has no session handle"))?;

        // BindShortcuts: the compositor asks the user to assign the keys.
        let shortcuts: Vec<(String, HashMap<String, OwnedValue>)> = shortcuts
            .iter()
            .map(|(id, description)| {
                (
                    id.clone(),
                    HashMap::from([("description".to_string(), string_value(description))]),
                )
            })
            .collect();
        request(
            &connection,
            &portal,
            &sender,
            "retype_bind",
            "BindShortcuts",
            &(
                session.clone(),
                shortcuts,
                String::new(),
                options(&[("handle_token", "retype_bind")]),
            ),
        )?;

        // Activations arrive as signals; a thread forwards the ids.
        let (activation_sender, activations) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_connection = connection.clone();
        let thread_stop = Arc::clone(&stop);
        thread::Builder::new()
            .name("retype-portal".into())
            .spawn(move || {
                let Ok(portal) = Proxy::new(
                    &thread_connection,
                    PORTAL_NAME,
                    PORTAL_PATH,
                    SHORTCUTS_INTERFACE,
                ) else {
                    return;
                };
                let Ok(signals) = portal.receive_signal("Activated") else {
                    return;
                };
                for message in signals {
                    if thread_stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok((_, id, _, _)) = message.body().deserialize::<(
                        OwnedObjectPath,
                        String,
                        u64,
                        HashMap<String, OwnedValue>,
                    )>() else {
                        continue;
                    };
                    if activation_sender.send(id).is_err() {
                        break;
                    }
                }
            })
            .map_err(portal_error)?;

        Ok(Self {
            connection,
            session,
            activations,
            stop,
        })
    }

    /// Id of the next activated shortcut, waiting up to `timeout`.
    pub fn next_activation_timeout(&self, timeout: Duration) -> Option<String> {
        match self.activations.recv_timeout(timeout) {
            Ok(id) => Some(id),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => None,
        }
    }
}

impl Drop for GlobalShortcuts {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Closing the session lets the compositor forget our shortcuts.
        if let Ok(session) = Proxy::new(
            &self.connection,
            PORTAL_NAME,
            self.session.clone(),
            SESSION_INTERFACE,
        ) {
            let _ = session.call::<_, _, ()>("Close", &());
        }
    }
}

/// Call a portal method that answers through a Request's Response signal.
///
/// The request path is derived from our bus name and the handle token, so the
/// signal is subscribed before the call: the portal may answer before the
/// method returns.
fn request<B>(
    connection: &Connection,
    portal: &Proxy<'_>,
    sender: &str,
    token: &str,
    method: &str,
    body: &B,
) -> Result<HashMap<String, OwnedValue>>
where
    B: zbus::export::serde::ser::Serialize + zbus::zvariant::DynamicType,
{
    let request_path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    let request = Proxy::new(
        connection,
        PORTAL_NAME,
        request_path.as_str(),
        REQUEST_INTERFACE,
    )
    .map_err(portal_error)?;
    let mut responses = request.receive_signal("Response").map_err(portal_error)?;
    let _handle: OwnedObjectPath = portal.call(method, body).map_err(portal_error)?;
    let message = responses
        .next()
        .ok_or_else(|| portal_error(format!("{method} closed without a response")))?;
    let (code, results): (u32, HashMap<String, OwnedValue>) =
        message.body().deserialize().map_err(portal_error)?;
    if code != 0 {
        return Err(portal_error(format!(
            "{method} was declined (response {code})"
        )));
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::OnceLock;

    use zbus::interface;
    use zbus::message::Header;

    static FAKE: OnceLock<Connection> = OnceLock::new();

    fn fake() -> &'static Connection {
        FAKE.get().expect("fake portal connection")
    }

    fn option_string(options: &HashMap<String, OwnedValue>, key: &str) -> String {
        options
            .get(key)
            .and_then(|value| String::try_from(value.clone()).ok())
            .unwrap_or_default()
    }

    fn request_path(sender: &str, token: &str) -> String {
        format!(
            "/org/freedesktop/portal/desktop/request/{}/{}",
            sender.trim_start_matches(':').replace('.', "_"),
            token
        )
    }

    /// Answer a request through its Response signal, after the call returns.
    fn respond(path: String, results: HashMap<String, OwnedValue>) {
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            let _ = fake().emit_signal(
                None::<&str>,
                path.as_str(),
                REQUEST_INTERFACE,
                "Response",
                &(0u32, results),
            );
        });
    }

    /// Minimal GlobalShortcuts frontend for the test.
    struct FakePortal;

    #[interface(name = "org.freedesktop.portal.GlobalShortcuts")]
    impl FakePortal {
        #[zbus(property, name = "version")]
        fn version(&self) -> u32 {
            1
        }

        fn create_session(
            &self,
            options: HashMap<String, OwnedValue>,
            #[zbus(header)] header: Header<'_>,
        ) -> OwnedObjectPath {
            let sender = header.sender().expect("sender").to_string();
            let session = format!(
                "/org/freedesktop/portal/desktop/session/{}/{}",
                sender.trim_start_matches(':').replace('.', "_"),
                option_string(&options, "session_handle_token")
            );
            let path = request_path(&sender, &option_string(&options, "handle_token"));
            respond(
                path.clone(),
                HashMap::from([("session_handle".to_string(), string_value(&session))]),
            );
            OwnedObjectPath::try_from(path).expect("request path")
        }

        fn bind_shortcuts(
            &self,
            _session: OwnedObjectPath,
            _shortcuts: Vec<(String, HashMap<String, OwnedValue>)>,
            _parent: String,
            options: HashMap<String, OwnedValue>,
            #[zbus(header)] header: Header<'_>,
        ) -> OwnedObjectPath {
            let sender = header.sender().expect("sender").to_string();
            let path = request_path(&sender, &option_string(&options, "handle_token"));
            respond(path.clone(), HashMap::new());
            OwnedObjectPath::try_from(path).expect("request path")
        }
    }

    #[test]
    #[ignore = "requires a private session bus (run scripts/portal-check.sh)"]
    fn binds_shortcuts_and_receives_activations() {
        let connection = Connection::session().expect("session bus");
        connection.request_name(PORTAL_NAME).expect("portal name");
        connection
            .object_server()
            .at(PORTAL_PATH, FakePortal)
            .expect("portal object");
        let _ = FAKE.set(connection);

        assert!(available());
        let shortcuts = vec![("open-settings".to_string(), "Open settings".to_string())];
        let portal = GlobalShortcuts::connect(&shortcuts).expect("connect");

        // Let the activation listener install its match rule.
        thread::sleep(Duration::from_millis(300));
        fake()
            .emit_signal(
                None::<&str>,
                PORTAL_PATH,
                SHORTCUTS_INTERFACE,
                "Activated",
                &(
                    OwnedObjectPath::try_from("/org/freedesktop/portal/desktop/session/1_2/retype")
                        .expect("session path"),
                    "open-settings".to_string(),
                    0u64,
                    HashMap::<String, OwnedValue>::new(),
                ),
            )
            .expect("activated signal");
        assert_eq!(
            portal.next_activation_timeout(Duration::from_secs(2)),
            Some("open-settings".to_string())
        );
    }
}
