//! IBus engine integration.
//!
//! IBus is Linux's input method framework: the focused application sends keys
//! to the active engine, and the engine decides what text is committed. Being
//! an engine gives Retype the input stream in the sanctioned way, so a word can
//! be replaced atomically without grabbing the keyboard.
//!
//! The engine forwards ordinary keys to the application and mirrors them in
//! the agent. When the agent decides to switch a word, the engine deletes the
//! already-committed text and commits the converted text in the same
//! `ProcessKeyEvent` call, before the next key is delivered.

use std::collections::HashMap;
use std::error::Error;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use retype_agent::{Agent, AgentAction, ExclusionSet};
use retype_config::Config;
use retype_platform::{Key, KeyEvent, Modifier};
use unicode_segmentation::UnicodeSegmentation;
use zbus::object_server::SignalContext;
use zbus::zvariant::{OwnedObjectPath, StructureBuilder, Value};

/// Well-known name of the engine process, also used by the component XML.
pub const BUS_NAME: &str = "org.freedesktop.IBus.retype";
/// Engine name shown to IBus.
pub const ENGINE_NAME: &str = "retype";
const FACTORY_PATH: &str = "/org/freedesktop/IBus/Factory";
const ENGINE_PATH_PREFIX: &str = "/org/retype/engine";

/// IBus modifier bits (X11 masks).
const SHIFT_MASK: u32 = 1 << 0;
const CONTROL_MASK: u32 = 1 << 2;
const MOD1_MASK: u32 = 1 << 3;
const MOD4_MASK: u32 = 1 << 6;
/// Set on key release events.
const RELEASE_MASK: u32 = 1 << 30;

/// IBus input purpose for password and PIN fields.
const PURPOSE_PASSWORD: u32 = 8;
const PURPOSE_PIN: u32 = 9;

/// Whether RETYPE_DEBUG is set.
fn debug() -> bool {
    std::env::var_os("RETYPE_DEBUG").is_some()
}

/// Read the IBus bus address for this session.
///
/// IBus keeps its own D-Bus bus per session; clients find it through
/// `IBUS_ADDRESS` or the address file ibus-daemon writes under
/// `~/.config/ibus/bus`.
fn ibus_address() -> Result<String, Box<dyn Error>> {
    if let Ok(address) = std::env::var("IBUS_ADDRESS") {
        if !address.is_empty() {
            return Ok(address);
        }
    }
    let display = std::env::var("WAYLAND_DISPLAY")
        .or_else(|_| std::env::var("DISPLAY"))
        .map_err(|_| "no WAYLAND_DISPLAY or DISPLAY to locate the IBus session")?;
    let display = display.trim_start_matches(':');
    let machine_id = std::fs::read_to_string("/etc/machine-id")
        .or_else(|_| std::fs::read_to_string("/var/lib/dbus/machine-id"))?;
    let config_home = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config")
        });
    let path = config_home
        .join("ibus/bus")
        .join(format!("{}-unix-{display}", machine_id.trim()));
    let contents = std::fs::read_to_string(&path).map_err(|error| {
        format!(
            "cannot read the IBus address file {}: {error}",
            path.display()
        )
    })?;
    for line in contents.lines() {
        if let Some(address) = line.strip_prefix("IBUS_ADDRESS=") {
            return Ok(address.to_string());
        }
    }
    Err(format!("no IBUS_ADDRESS in {}", path.display()).into())
}

/// Convert an X11 keysym to a character.
fn keysym_to_char(keysym: u32) -> Option<char> {
    // SAFETY: the handle initializes libxkbcommon on first use, and a keysym
    // is a plain integer with no other precondition.
    let code = unsafe { (xkbcommon_dl::xkbcommon_handle().xkb_keysym_to_utf32)(keysym) };
    char::from_u32(code).filter(|c| !c.is_control())
}

/// Map an IBus keyval to the agent's key.
fn key_from_keyval(keyval: u32) -> Option<Key> {
    Some(match keyval {
        0xff08 => Key::Backspace,
        0xff09 => Key::Tab,
        0xff0d => Key::Enter,
        0xff13 => Key::Pause,
        0xff14 => Key::ScrollLock,
        0xff1b => Key::Escape,
        0xff51 => Key::ArrowLeft,
        0xff52 => Key::ArrowUp,
        0xff53 => Key::ArrowRight,
        0xff54 => Key::ArrowDown,
        0xffe1 => Key::ShiftLeft,
        0xffe2 => Key::ShiftRight,
        0xffe3 | 0xffe4 => Key::Modifier(Modifier::Ctrl),
        0xffe5 => Key::Modifier(Modifier::CapsLock),
        0xffe9 | 0xffea => Key::Modifier(Modifier::Alt),
        0xffeb | 0xffec => Key::Modifier(Modifier::Meta),
        0x20 => Key::Space,
        0xffbe..=0xffc9 => Key::Function((keyval - 0xffbe + 1) as u8),
        0xffff => Key::Other,
        _ => Key::Char(keysym_to_char(keyval)?),
    })
}

/// Language of a printable character for the engine's layout state.
///
/// IBus hands the engine the keysym of the active layout, so the script of
/// the character is the layout the user is typing in. Only the configured
/// en/ru pair is recognised here; other pairs need the exact layout source.
fn layout_language(c: char) -> Option<&'static str> {
    if ('\u{0400}'..='\u{04ff}').contains(&c) {
        Some("ru")
    } else if c.is_ascii_alphabetic() {
        Some("en")
    } else {
        None
    }
}

/// Serialized `IBusText` carrying `text`.
fn ibus_text(text: &str) -> Value<'static> {
    let mut attributes = StructureBuilder::new();
    attributes.push_value(Value::from("IBusAttrList"));
    attributes.push_value(Value::from(HashMap::<String, Value>::new()));
    attributes.push_value(Value::from(Vec::<Value>::new()));
    let mut builder = StructureBuilder::new();
    builder.push_value(Value::from("IBusText"));
    builder.push_value(Value::from(HashMap::<String, Value>::new()));
    builder.push_value(Value::from(text.to_string()));
    builder.push_value(Value::Value(Box::new(Value::Structure(attributes.build()))));
    Value::Structure(builder.build())
}

/// State the engine keeps per input context.
#[derive(Debug, Default)]
struct EngineState {
    /// IBus input purpose; password fields use a dedicated value.
    purpose: u32,
    hints: u32,
}

/// One engine instance, served at its own object path.
struct Engine {
    connection: zbus::Connection,
    path: OwnedObjectPath,
    state: Mutex<EngineState>,
    agent: Mutex<Agent>,
    /// Layout the agent should assume for the next key.
    layout: Mutex<String>,
}

impl Engine {
    fn new(connection: zbus::Connection, path: OwnedObjectPath, config: &Config) -> Self {
        let exclusions = ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
        let mut agent = Agent::new_with_detector(
            exclusions,
            retype_config::dictionaries::detector_for_config(config),
        )
        .with_auto_switch(config.auto_switch);
        crate::daemon::configure_agent(&mut agent, config);
        crate::daemon::apply_layout_pair(&mut agent, config);
        Self {
            connection,
            path,
            state: Mutex::new(EngineState::default()),
            agent: Mutex::new(agent),
            layout: Mutex::new("en".into()),
        }
    }

    /// Delete the typed text that is already in the field and commit the
    /// conversion. The boundary key was consumed, so it is not in the field.
    async fn replace(&self, key: &Key, typed: &str, converted: &str) {
        let Ok(context) = SignalContext::new(&self.connection, &self.path) else {
            return;
        };
        let terminator = match key {
            Key::Space => Some(' '),
            Key::Enter => Some('\n'),
            Key::Tab => Some('\t'),
            Key::Char(c) => Some(*c),
            _ => None,
        };
        let body = match terminator {
            Some(t) if typed.ends_with(t) => &typed[..typed.len() - t.len_utf8()],
            _ => typed,
        };
        let count = body.graphemes(true).count();
        if count > 0 {
            let _ = Self::delete_surrounding_text(&context, -(count as i32), count as u32).await;
        }
        let _ = Self::commit_text(&context, ibus_text(converted)).await;
    }
}

#[zbus::interface(name = "org.freedesktop.IBus.Engine")]
impl Engine {
    /// A key from the focused application.
    ///
    /// Returning false lets the application handle the key; true means the
    /// engine consumed it (a replacement was committed).
    async fn process_key_event(&self, keyval: u32, keycode: u32, state: u32) -> bool {
        let pressed = state & RELEASE_MASK == 0;
        let purpose = self.state.lock().map(|state| state.purpose).unwrap_or(0);
        if purpose == PURPOSE_PASSWORD || purpose == PURPOSE_PIN {
            // Never buffer, convert or log a key in a password field.
            if pressed {
                if let Ok(mut agent) = self.agent.lock() {
                    agent.reset();
                }
            }
            return false;
        }
        let Some(key) = key_from_keyval(keyval) else {
            return false;
        };
        if debug() {
            eprintln!("retype: ibus key keyval={keyval} keycode={keycode} state={state} pressed={pressed}");
        }
        if let Key::Char(c) = &key {
            if let Some(language) = layout_language(*c) {
                if let Ok(mut layout) = self.layout.lock() {
                    *layout = language.to_string();
                }
            }
        }
        let layout = self
            .layout
            .lock()
            .map(|layout| layout.clone())
            .unwrap_or_default();
        let event = KeyEvent {
            key: key.clone(),
            pressed,
            ctrl: state & CONTROL_MASK != 0,
            alt: state & MOD1_MASK != 0,
            shift: state & SHIFT_MASK != 0,
            meta: state & MOD4_MASK != 0,
        };
        let action = {
            let Ok(mut agent) = self.agent.lock() else {
                return false;
            };
            agent.set_active_layout(&layout);
            agent.on_key(event)
        };
        match action {
            AgentAction::Switch {
                early: false,
                typed,
                converted,
                ..
            } => {
                self.replace(&key, &typed, &converted).await;
                true
            }
            AgentAction::Switch { .. } => {
                // Early conversion would need the layout switched before the
                // rest of the word arrives; leave the key to the application.
                false
            }
            _ => false,
        }
    }

    async fn focus_in(&self) {}

    async fn focus_out(&self) {}

    async fn enable(&self) {}

    async fn disable(&self) {
        if let Ok(mut agent) = self.agent.lock() {
            agent.reset();
        }
    }

    async fn reset(&self) {
        if let Ok(mut agent) = self.agent.lock() {
            agent.reset();
        }
    }

    async fn set_capabilities(&self, capabilities: u32) {
        if debug() {
            eprintln!("retype: ibus capabilities={capabilities:#x}");
        }
    }

    async fn set_cursor_location(&self, x: i32, y: i32, width: i32, height: i32) {
        if debug() {
            eprintln!("retype: ibus cursor {x},{y} {width}x{height}");
        }
    }

    /// Content type of the focused field: purpose and hints.
    ///
    /// Password fields are reported here, so no accessibility query is needed
    /// to keep passwords out of conversion.
    async fn set_content_type(&self, purpose: u32, hints: u32) {
        if let Ok(mut state) = self.state.lock() {
            state.purpose = purpose;
            state.hints = hints;
        }
        if let Ok(mut agent) = self.agent.lock() {
            agent.reset();
        }
        if debug() {
            eprintln!("retype: ibus content type purpose={purpose} hints={hints}");
        }
    }

    async fn set_surrounding_text(&self, text: Value<'_>, cursor: u32, anchor: u32) {
        if debug() {
            // Never the text itself: only its type and the caret position.
            eprintln!(
                "retype: ibus surrounding text signature={} cursor={cursor} anchor={anchor}",
                text.value_signature()
            );
        }
    }

    /// Commit text to the application.
    #[zbus(signal)]
    async fn commit_text(context: &SignalContext<'_>, text: Value<'_>) -> zbus::Result<()>;

    /// Delete `nchars` characters at `offset` from the caret.
    #[zbus(signal)]
    async fn delete_surrounding_text(
        context: &SignalContext<'_>,
        offset: i32,
        nchars: u32,
    ) -> zbus::Result<()>;
}

/// The factory IBus calls to create an engine for an input context.
struct Factory {
    connection: zbus::Connection,
    engines: AtomicU64,
    config: Arc<Config>,
}

#[zbus::interface(name = "org.freedesktop.IBus.Factory")]
impl Factory {
    async fn create_engine(&self, engine_name: String) -> zbus::fdo::Result<OwnedObjectPath> {
        let index = self.engines.fetch_add(1, Ordering::Relaxed) + 1;
        let path: OwnedObjectPath = format!("{ENGINE_PATH_PREFIX}/{index}")
            .try_into()
            .map_err(|error| zbus::fdo::Error::Failed(format!("bad engine path: {error}")))?;
        if debug() {
            eprintln!("retype: ibus create engine {engine_name} at {path}");
        }
        let engine = Engine::new(self.connection.clone(), path.clone(), &self.config);
        self.connection
            .object_server()
            .at(path.clone(), engine)
            .await
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        Ok(path)
    }
}

/// Serialized `IBusEngineDesc` for our engine.
///
/// IBus accepts serializable objects as GVariant; the field order is the one
/// in `ibusenginedesc.c` and matches the Python bindings' output.
fn engine_desc() -> Value<'static> {
    let mut builder = StructureBuilder::new();
    builder.push_value(Value::from("IBusEngineDesc"));
    builder.push_value(Value::from(HashMap::<String, Value>::new()));
    builder.push_value(Value::from(ENGINE_NAME));
    builder.push_value(Value::from("Retype"));
    builder.push_value(Value::from("Retype IBus engine"));
    builder.push_value(Value::from("ru"));
    builder.push_value(Value::from("GPL"));
    builder.push_value(Value::from("Retype"));
    builder.push_value(Value::from("ibus-keyboard"));
    builder.push_value(Value::from("ru"));
    builder.push_value(Value::from(0u32));
    // hotkeys, symbol, setup, layout variant, layout option, version,
    // textdomain, and one reserved string
    for _ in 0..8 {
        builder.push_value(Value::from(""));
    }
    Value::Structure(builder.build())
}

/// Serialized `IBusComponent` that advertises the engine.
fn component() -> Value<'static> {
    let exec = std::env::current_exe()
        .map(|path| format!("{} ibus-engine --ibus", path.display()))
        .unwrap_or_else(|_| "retype ibus-engine --ibus".into());
    let mut builder = StructureBuilder::new();
    builder.push_value(Value::from("IBusComponent"));
    builder.push_value(Value::from(HashMap::<String, Value>::new()));
    builder.push_value(Value::from(BUS_NAME));
    builder.push_value(Value::from("Retype"));
    builder.push_value(Value::from(env!("CARGO_PKG_VERSION")));
    builder.push_value(Value::from("GPL"));
    builder.push_value(Value::from("Retype"));
    builder.push_value(Value::from(""));
    builder.push_value(Value::from(exec));
    builder.push_value(Value::from("retype"));
    builder.push_value(Value::from(Vec::<Value>::new()));
    builder.push_value(Value::from(vec![engine_desc()]));
    Value::Structure(builder.build())
}

/// Register the component and make our engine the active one.
///
/// IBus only resolves an engine that was registered on the same connection,
/// which is why this runs in the engine process itself.
async fn register_and_activate(connection: &zbus::Connection) -> zbus::Result<()> {
    let proxy = zbus::Proxy::new(
        connection,
        "org.freedesktop.IBus",
        "/org/freedesktop/IBus",
        "org.freedesktop.IBus",
    )
    .await?;
    let _: () = proxy.call("RegisterComponent", &(component(),)).await?;
    if debug() {
        eprintln!("retype: ibus component registered");
    }
    let _: () = proxy.call("SetGlobalEngine", &(ENGINE_NAME,)).await?;
    Ok(())
}

/// Run the IBus engine.
///
/// `--ibus` is passed by ibus-daemon when it starts the engine from the
/// component file; the engine then requests its well-known name and serves
/// the factory. `--activate` registers the component and selects the engine,
/// which is what a development launch needs.
pub fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    let exec_by_ibus = args.iter().any(|arg| arg == "--ibus");
    let activate = args.iter().any(|arg| arg == "--activate");
    let address = ibus_address()?;
    if debug() {
        eprintln!("retype: ibus engine on {address} (spawned={exec_by_ibus})");
    }
    let config = crate::daemon::load_runtime_config(None);
    futures_lite::future::block_on(async {
        let connection = zbus::ConnectionBuilder::address(address.as_str())?
            .build()
            .await?;
        let factory = Factory {
            connection: connection.clone(),
            engines: AtomicU64::new(0),
            config: Arc::new(config),
        };
        connection.object_server().at(FACTORY_PATH, factory).await?;
        connection.request_name(BUS_NAME).await?;
        if activate {
            register_and_activate(&connection).await?;
        }
        if debug() {
            eprintln!("retype: ibus engine {ENGINE_NAME} ready as {BUS_NAME}");
        }
        // The daemon drives the engine through D-Bus; run until killed.
        std::future::pending::<()>().await;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ibus_objects_have_the_serializable_signature() {
        // Field order must match IBus's own serialization, or the daemon
        // cannot parse the component.
        assert_eq!(
            component().value_signature().to_string(),
            "(sa{sv}ssssssssavav)"
        );
        assert_eq!(
            engine_desc().value_signature().to_string(),
            "(sa{sv}ssssssssussssssss)"
        );
        assert_eq!(ibus_text("abc").value_signature().to_string(), "(sa{sv}sv)");
    }

    #[test]
    fn keyvals_map_to_agent_keys() {
        assert_eq!(key_from_keyval(0xff08), Some(Key::Backspace));
        assert_eq!(key_from_keyval(0xff0d), Some(Key::Enter));
        assert_eq!(key_from_keyval(0xff51), Some(Key::ArrowLeft));
        assert_eq!(key_from_keyval(0x20), Some(Key::Space));
        assert_eq!(key_from_keyval(0xffe3), Some(Key::Modifier(Modifier::Ctrl)));
        // Legacy Cyrillic keysyms convert through xkbcommon to the letters
        // the user sees.
        assert_eq!(key_from_keyval(u32::from('a')), Some(Key::Char('a')));
        assert_eq!(key_from_keyval(0x06ce), Some(Key::Char('н')));
    }

    #[test]
    fn layout_follows_the_script() {
        assert_eq!(layout_language('a'), Some("en"));
        assert_eq!(layout_language('п'), Some("ru"));
        assert_eq!(layout_language('1'), None);
    }
}
