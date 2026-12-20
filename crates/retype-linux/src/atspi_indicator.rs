//! AT-SPI accessibility for the floating layout indicator.
//!
//! The indicator is an override-redirect X11 window painted by hand, so it has
//! no toolkit accessibility. This module publishes a minimal object tree on
//! the accessibility bus instead: an application root plus one status-bar
//! child whose name is the same text the window publishes as `WM_NAME`.
//!
//! Everything runs on one background thread. If no accessibility bus is
//! available the indicator simply stays non-accessible.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use zbus::blocking::connection::Builder;
use zbus::blocking::Connection;
use zbus::interface;
use zbus::zvariant::OwnedObjectPath;

/// Path of an application's root accessible object.
pub const ROOT_PATH: &str = "/org/a11y/atspi/accessible/root";
/// Path of the indicator object.
pub const INDICATOR_PATH: &str = "/org/a11y/atspi/accessible/indicator";
/// The "no object" reference used by AT-SPI.
pub const NULL_PATH: &str = "/org/a11y/atspi/null";

/// `ATSPI_ROLE_APPLICATION`.
const ROLE_APPLICATION: u32 = 75;
/// `ATSPI_ROLE_STATUS_BAR`.
const ROLE_STATUS_BAR: u32 = 54;
/// Bits for ENABLED, SENSITIVE, SHOWING, and VISIBLE.
const INDICATOR_STATES: u32 = (1 << 8) | (1 << 24) | (1 << 25) | (1 << 30);

/// What the accessibility objects report.
#[derive(Clone, Debug)]
struct IndicatorState {
    name: String,
    x: i16,
    y: i16,
    width: u16,
    height: u16,
    visible: bool,
}

impl Default for IndicatorState {
    fn default() -> Self {
        Self {
            name: "Retype".into(),
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            visible: true,
        }
    }
}

/// Handle used by the X11 backend to keep the published state current.
#[derive(Clone, Debug)]
pub struct IndicatorAccessible {
    state: Arc<Mutex<IndicatorState>>,
    dirty: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl IndicatorAccessible {
    /// Publish the indicator on the accessibility bus.
    ///
    /// Returns immediately; the bus connection happens on a background
    /// thread. Without an accessibility bus nothing is published.
    pub fn start() -> Self {
        let state = Arc::new(Mutex::new(IndicatorState::default()));
        let dirty = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_state = Arc::clone(&state);
        let thread_dirty = Arc::clone(&dirty);
        let thread_stop = Arc::clone(&stop);
        let _ = thread::Builder::new()
            .name("retype-atspi".into())
            .spawn(move || serve(thread_state, thread_dirty, thread_stop));
        Self { state, dirty, stop }
    }

    /// Update the name announced for the indicator.
    pub fn set_name(&self, name: impl Into<String>) {
        if let Ok(mut state) = self.state.lock() {
            state.name = name.into();
        }
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// Update where the indicator is on screen.
    pub fn set_extents(&self, x: i16, y: i16, width: u16, height: u16) {
        if let Ok(mut state) = self.state.lock() {
            state.x = x;
            state.y = y;
            state.width = width;
            state.height = height;
        }
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// Update whether the indicator is shown.
    pub fn set_visible(&self, visible: bool) {
        if let Ok(mut state) = self.state.lock() {
            state.visible = visible;
        }
        self.dirty.store(true, Ordering::Relaxed);
    }
}

impl Drop for IndicatorAccessible {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn null_reference() -> (String, OwnedObjectPath) {
    (
        String::new(),
        OwnedObjectPath::try_from(NULL_PATH).expect("valid null path"),
    )
}

fn path(path: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(path).expect("valid accessible path")
}

/// Application root, `org.a11y.atspi.Accessible`.
struct RootAccessible {
    app: String,
}

#[interface(name = "org.a11y.atspi.Accessible")]
impl RootAccessible {
    #[zbus(property, name = "version")]
    fn accessible_version(&self) -> u32 {
        1
    }

    #[zbus(property)]
    fn name(&self) -> String {
        "Retype".into()
    }

    #[zbus(property)]
    fn description(&self) -> String {
        "Keyboard layout indicator".into()
    }

    #[zbus(property)]
    fn parent(&self) -> (String, OwnedObjectPath) {
        null_reference()
    }

    #[zbus(property)]
    fn child_count(&self) -> i32 {
        1
    }

    #[zbus(property)]
    fn locale(&self) -> String {
        "en".into()
    }

    #[zbus(property)]
    fn accessible_id(&self) -> String {
        "retype".into()
    }

    #[zbus(property)]
    fn help_text(&self) -> String {
        String::new()
    }

    fn get_child_at_index(&self, index: i32) -> zbus::fdo::Result<(String, OwnedObjectPath)> {
        if index != 0 {
            return Err(zbus::fdo::Error::InvalidArgs(format!(
                "no child at index {index}"
            )));
        }
        Ok((self.app.clone(), path(INDICATOR_PATH)))
    }

    fn get_children(&self) -> Vec<(String, OwnedObjectPath)> {
        vec![(self.app.clone(), path(INDICATOR_PATH))]
    }

    fn get_index_in_parent(&self) -> i32 {
        -1
    }

    fn get_relation_set(&self) -> Vec<(u32, Vec<(String, OwnedObjectPath)>)> {
        Vec::new()
    }

    fn get_role(&self) -> u32 {
        ROLE_APPLICATION
    }

    fn get_role_name(&self) -> String {
        "application".into()
    }

    fn get_localized_role_name(&self) -> String {
        "application".into()
    }

    fn get_state(&self) -> Vec<u32> {
        // AT-SPI sends the state as two u32 words (low, high); consumers
        // deserialize exactly two.
        vec![INDICATOR_STATES, 0]
    }

    fn get_attributes(&self) -> HashMap<String, String> {
        HashMap::new()
    }

    fn get_application(&self) -> (String, OwnedObjectPath) {
        (self.app.clone(), path(ROOT_PATH))
    }

    fn get_interfaces(&self) -> Vec<String> {
        vec![
            "org.a11y.atspi.Accessible".into(),
            "org.a11y.atspi.Application".into(),
        ]
    }
}

/// Application root, `org.a11y.atspi.Application`.
struct RootApplication {
    /// Numerical id assigned by the registry.
    id: i32,
}

#[interface(name = "org.a11y.atspi.Application")]
impl RootApplication {
    #[zbus(property)]
    fn toolkit_name(&self) -> String {
        "retype".into()
    }

    #[zbus(property)]
    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").into()
    }

    #[zbus(property)]
    fn toolkit_version(&self) -> String {
        env!("CARGO_PKG_VERSION").into()
    }

    #[zbus(property)]
    fn atspi_version(&self) -> String {
        "2.1".into()
    }

    #[zbus(property)]
    fn interface_version(&self) -> u32 {
        1
    }

    #[zbus(property)]
    fn id(&self) -> i32 {
        self.id
    }

    #[zbus(property)]
    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn get_locale(&self, _lctype: u32) -> String {
        "en".into()
    }

    fn get_application_bus_address(&self) -> String {
        String::new()
    }
}

/// The indicator, `org.a11y.atspi.Accessible`.
struct IndicatorAccessibleObject {
    app: String,
    state: Arc<Mutex<IndicatorState>>,
}

impl IndicatorAccessibleObject {
    fn snapshot(&self) -> IndicatorState {
        self.state
            .lock()
            .map(|state| state.clone())
            .unwrap_or_default()
    }
}

#[interface(name = "org.a11y.atspi.Accessible")]
impl IndicatorAccessibleObject {
    #[zbus(property, name = "version")]
    fn accessible_version(&self) -> u32 {
        1
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn name(&self) -> String {
        self.snapshot().name
    }

    #[zbus(property)]
    fn description(&self) -> String {
        "Current keyboard layout, automatic switching, and secure input state".into()
    }

    #[zbus(property)]
    fn parent(&self) -> (String, OwnedObjectPath) {
        (self.app.clone(), path(ROOT_PATH))
    }

    #[zbus(property)]
    fn child_count(&self) -> i32 {
        0
    }

    #[zbus(property)]
    fn locale(&self) -> String {
        "en".into()
    }

    #[zbus(property)]
    fn accessible_id(&self) -> String {
        "retype-indicator".into()
    }

    #[zbus(property)]
    fn help_text(&self) -> String {
        String::new()
    }

    fn get_child_at_index(&self, index: i32) -> zbus::fdo::Result<(String, OwnedObjectPath)> {
        Err(zbus::fdo::Error::InvalidArgs(format!(
            "no child at index {index}"
        )))
    }

    fn get_children(&self) -> Vec<(String, OwnedObjectPath)> {
        Vec::new()
    }

    fn get_index_in_parent(&self) -> i32 {
        0
    }

    fn get_relation_set(&self) -> Vec<(u32, Vec<(String, OwnedObjectPath)>)> {
        Vec::new()
    }

    fn get_role(&self) -> u32 {
        ROLE_STATUS_BAR
    }

    fn get_role_name(&self) -> String {
        "status bar".into()
    }

    fn get_localized_role_name(&self) -> String {
        "status bar".into()
    }

    fn get_state(&self) -> Vec<u32> {
        // Two words: the low state bits and the high ones.
        if self.snapshot().visible {
            vec![INDICATOR_STATES, 0]
        } else {
            vec![INDICATOR_STATES & !(1 << 25) & !(1 << 30), 0]
        }
    }

    fn get_attributes(&self) -> HashMap<String, String> {
        HashMap::new()
    }

    fn get_application(&self) -> (String, OwnedObjectPath) {
        (self.app.clone(), path(ROOT_PATH))
    }

    fn get_interfaces(&self) -> Vec<String> {
        vec![
            "org.a11y.atspi.Accessible".into(),
            "org.a11y.atspi.Component".into(),
        ]
    }
}

/// The indicator, `org.a11y.atspi.Component`.
struct IndicatorComponent {
    state: Arc<Mutex<IndicatorState>>,
}

impl IndicatorComponent {
    fn snapshot(&self) -> IndicatorState {
        self.state
            .lock()
            .map(|state| state.clone())
            .unwrap_or_default()
    }
}

#[interface(name = "org.a11y.atspi.Component")]
impl IndicatorComponent {
    #[zbus(property, name = "version")]
    fn component_version(&self) -> u32 {
        1
    }

    fn contains(&self, x: i32, y: i32, _coord_type: u32) -> bool {
        let state = self.snapshot();
        let (left, top) = (i32::from(state.x), i32::from(state.y));
        x >= left
            && y >= top
            && x < left + i32::from(state.width)
            && y < top + i32::from(state.height)
    }

    fn get_accessible_at_point(
        &self,
        x: i32,
        y: i32,
        coord_type: u32,
    ) -> (String, OwnedObjectPath) {
        if self.contains(x, y, coord_type) {
            // The indicator is its own accessible at every point.
            (String::new(), path(INDICATOR_PATH))
        } else {
            null_reference()
        }
    }

    fn get_extents(&self, _coord_type: u32) -> (i32, i32, i32, i32) {
        let state = self.snapshot();
        (
            i32::from(state.x),
            i32::from(state.y),
            i32::from(state.width),
            i32::from(state.height),
        )
    }

    fn get_position(&self, _coord_type: u32) -> (i32, i32) {
        let state = self.snapshot();
        (i32::from(state.x), i32::from(state.y))
    }

    fn get_size(&self) -> (i32, i32) {
        let state = self.snapshot();
        (i32::from(state.width), i32::from(state.height))
    }

    fn get_layer(&self) -> u32 {
        // Popup layer: the indicator is above normal windows.
        5
    }
}

/// Connect to the accessibility bus and export the objects until stopped.
fn serve(state: Arc<Mutex<IndicatorState>>, dirty: Arc<AtomicBool>, stop: Arc<AtomicBool>) {
    let Ok(session) = Connection::session() else {
        return;
    };
    let Ok(reply) = session.call_method(
        Some("org.a11y.Bus"),
        "/org/a11y/bus",
        Some("org.a11y.Bus"),
        "GetAddress",
        &(),
    ) else {
        return;
    };
    let Ok(address) = reply.body().deserialize::<String>() else {
        return;
    };
    let Ok(builder) = Builder::address(address.as_str()) else {
        return;
    };
    let Ok(connection) = builder.build() else {
        return;
    };
    let Some(unique) = connection.unique_name().map(ToString::to_string) else {
        return;
    };
    let root_path = path(ROOT_PATH);
    let indicator_path = path(INDICATOR_PATH);
    let server = connection.object_server();
    if server
        .at(
            root_path.clone(),
            RootAccessible {
                app: unique.clone(),
            },
        )
        .is_err()
        || server
            .at(root_path.clone(), RootApplication { id: 0 })
            .is_err()
        || server
            .at(
                indicator_path,
                IndicatorAccessibleObject {
                    app: unique.clone(),
                    state: Arc::clone(&state),
                },
            )
            .is_err()
        || server
            .at(
                INDICATOR_PATH,
                IndicatorComponent {
                    state: Arc::clone(&state),
                },
            )
            .is_err()
    {
        return;
    }
    // Register with the accessibility registry; it sets our Application id.
    match connection.call_method(
        Some("org.a11y.atspi.Registry"),
        &root_path,
        Some("org.a11y.atspi.Socket"),
        "Embed",
        &((unique.as_str(), &root_path),),
    ) {
        Ok(_) => {}
        Err(error) => eprintln!("retype: cannot embed on the accessibility bus: {error}"),
    }
    let mut published = String::new();
    while !stop.load(Ordering::Relaxed) {
        if dirty.swap(false, Ordering::Relaxed) {
            let name = state
                .lock()
                .map(|state| state.name.clone())
                .unwrap_or_default();
            if name != published {
                // The event's source is the message sender plus this path, so
                // it is emitted from the indicator object itself.
                let body = (
                    "accessible-name",
                    0i32,
                    0i32,
                    zbus::zvariant::Value::from(name.as_str()),
                    HashMap::<String, zbus::zvariant::OwnedValue>::new(),
                );
                let _ = connection.emit_signal(
                    None::<&str>,
                    INDICATOR_PATH,
                    "org.a11y.atspi.Event.Object",
                    "PropertyChange",
                    &body,
                );
                published = name;
            }
        }
        thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_defaults_and_updates_are_shared() {
        let accessible = IndicatorAccessible {
            state: Arc::new(Mutex::new(IndicatorState::default())),
            dirty: Arc::new(AtomicBool::new(false)),
            stop: Arc::new(AtomicBool::new(false)),
        };
        accessible.set_name("Retype: RU (auto-switch off)");
        accessible.set_extents(10, 20, 80, 32);
        accessible.set_visible(false);
        let state = accessible.state.lock().unwrap();
        assert_eq!(state.name, "Retype: RU (auto-switch off)");
        assert_eq!(
            (state.x, state.y, state.width, state.height),
            (10, 20, 80, 32)
        );
        assert!(!state.visible);
        assert!(accessible.dirty.load(Ordering::Relaxed));
    }

    /// Disconnect every object and connection of this process from the bus.
    fn stop(accessible: IndicatorAccessible) {
        drop(accessible);
        std::thread::sleep(Duration::from_millis(600));
    }

    #[test]
    #[ignore = "requires an accessibility bus (run scripts/atspi-check.sh)"]
    fn indicator_is_published_on_the_accessibility_bus() {
        let accessible = IndicatorAccessible::start();
        accessible.set_name("Retype: EN (auto-switch on)");
        accessible.set_extents(10, 20, 80, 32);

        let session = Connection::session().expect("session bus");
        let reply = session
            .call_method(
                Some("org.a11y.Bus"),
                "/org/a11y/bus",
                Some("org.a11y.Bus"),
                "GetAddress",
                &(),
            )
            .expect("accessibility bus");
        let address: String = reply.body().deserialize().expect("bus address");
        let bus = Builder::address(address.as_str())
            .expect("address")
            .build()
            .expect("accessibility connection");

        // The registry lists the embedded applications as its children.
        let mut app = None;
        for _ in 0..50 {
            let reply = bus
                .call_method(
                    Some("org.a11y.atspi.Registry"),
                    ROOT_PATH,
                    Some("org.a11y.atspi.Accessible"),
                    "GetChildren",
                    &(),
                )
                .expect("registry children");
            let children: Vec<(String, OwnedObjectPath)> =
                reply.body().deserialize().expect("children");
            for (name, path) in children {
                let reply = bus
                    .call_method(
                        Some(name.as_str()),
                        &path,
                        Some("org.freedesktop.DBus.Properties"),
                        "Get",
                        &("org.a11y.atspi.Application", "ToolkitName"),
                    )
                    .ok();
                let toolkit: Option<String> = reply.and_then(|reply| {
                    let value: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
                    String::try_from(value).ok()
                });
                if toolkit.as_deref() == Some("retype") {
                    app = Some((name, path));
                    break;
                }
            }
            if app.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let (app_name, app_path) = app.expect("Retype is registered on the accessibility bus");

        let reply = bus
            .call_method(
                Some(app_name.as_str()),
                &app_path,
                Some("org.a11y.atspi.Accessible"),
                "GetChildAtIndex",
                &(0i32,),
            )
            .expect("indicator reference");
        let (indicator_name, indicator_path): (String, OwnedObjectPath) =
            reply.body().deserialize().expect("indicator reference");

        let reply = bus
            .call_method(
                Some(indicator_name.as_str()),
                &indicator_path,
                Some("org.a11y.atspi.Accessible"),
                "GetRole",
                &(),
            )
            .expect("indicator role");
        let role: u32 = reply.body().deserialize().expect("role");
        assert_eq!(role, ROLE_STATUS_BAR);

        // AT-SPI clients deserialize the state as exactly two u32 words.
        let reply = bus
            .call_method(
                Some(indicator_name.as_str()),
                &indicator_path,
                Some("org.a11y.atspi.Accessible"),
                "GetState",
                &(),
            )
            .expect("indicator state");
        let state: Vec<u32> = reply.body().deserialize().expect("state");
        assert_eq!(state, vec![INDICATOR_STATES, 0]);

        let read_name = |bus: &Connection| -> String {
            let reply = bus
                .call_method(
                    Some(indicator_name.as_str()),
                    &indicator_path,
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &("org.a11y.atspi.Accessible", "Name"),
                )
                .expect("indicator name");
            let value: zbus::zvariant::OwnedValue = reply.body().deserialize().expect("name value");
            String::try_from(value).expect("name")
        };
        assert_eq!(read_name(&bus), "Retype: EN (auto-switch on)");

        let reply = bus
            .call_method(
                Some(indicator_name.as_str()),
                &indicator_path,
                Some("org.a11y.atspi.Component"),
                "GetExtents",
                &(0u32,),
            )
            .expect("indicator extents");
        let extents: (i32, i32, i32, i32) = reply.body().deserialize().expect("extents");
        assert_eq!(extents, (10, 20, 80, 32));

        accessible.set_name("Retype: RU (auto-switch off)");
        assert_eq!(read_name(&bus), "Retype: RU (auto-switch off)");
        stop(accessible);
    }

    #[test]
    fn state_bits_mark_the_indicator_visible() {
        assert_eq!(INDICATOR_STATES & (1 << 8), 1 << 8); // ENABLED
        assert_eq!(INDICATOR_STATES & (1 << 24), 1 << 24); // SENSITIVE
        assert_eq!(INDICATOR_STATES & (1 << 25), 1 << 25); // SHOWING
        assert_eq!(INDICATOR_STATES & (1 << 30), 1 << 30); // VISIBLE
        assert_eq!(
            INDICATOR_STATES & !(1 << 25) & !(1 << 30),
            (1 << 8) | (1 << 24)
        );
    }

    #[test]
    fn the_state_reply_has_two_words() {
        let indicator = IndicatorAccessibleObject {
            app: String::new(),
            state: Arc::new(Mutex::new(IndicatorState::default())),
        };
        // `StateSet` deserialization indexes both words.
        assert_eq!(indicator.get_state(), vec![INDICATOR_STATES, 0]);
    }
}
