//! IBus engine integration.
//!
//! IBus is Linux's input method framework: the focused application sends keys
//! to the active engine, and the engine decides what text is committed. Being
//! an engine gives Retype the input stream in the sanctioned way, so a word can
//! be replaced atomically without grabbing the keyboard.
//!
//! This module is the engine skeleton: it registers the factory and forwards
//! every key unchanged. Conversion is layered on top later.

use std::collections::HashMap;
use std::error::Error;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use zbus::zvariant::{OwnedObjectPath, StructureBuilder, Value};

/// Well-known name of the engine process, also used by the component XML.
pub const BUS_NAME: &str = "org.freedesktop.IBus.retype";
/// Engine name shown to IBus.
pub const ENGINE_NAME: &str = "retype";
const FACTORY_PATH: &str = "/org/freedesktop/IBus/Factory";
const ENGINE_PATH_PREFIX: &str = "/org/retype/engine";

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

/// State the engine keeps per input context.
#[derive(Debug, Default)]
struct EngineState {
    /// IBus input purpose (password fields use a dedicated value).
    purpose: u32,
    hints: u32,
    cursor: i32,
    anchor: i32,
}

/// One engine instance, served at its own object path.
#[derive(Debug, Default)]
struct Engine {
    state: Mutex<EngineState>,
}

#[zbus::interface(name = "org.freedesktop.IBus.Engine")]
impl Engine {
    /// A key from the focused application.
    ///
    /// Returning false lets the application handle the key, which is the only
    /// behaviour for now.
    async fn process_key_event(&self, keyval: u32, keycode: u32, state: u32) -> bool {
        if debug() {
            eprintln!("retype: ibus key keyval={keyval} keycode={keycode} state={state}");
        }
        false
    }

    async fn focus_in(&self) {
        if debug() {
            eprintln!("retype: ibus focus in");
        }
    }

    async fn focus_out(&self) {
        if debug() {
            eprintln!("retype: ibus focus out");
        }
    }

    async fn enable(&self) {
        if debug() {
            eprintln!("retype: ibus enable");
        }
    }

    async fn disable(&self) {
        if debug() {
            eprintln!("retype: ibus disable");
        }
    }

    async fn reset(&self) {
        if debug() {
            eprintln!("retype: ibus reset");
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
    /// A password field is reported here, so no accessibility query is needed
    /// to keep passwords out of conversion.
    async fn set_content_type(&self, purpose: u32, hints: u32) {
        if let Ok(mut state) = self.state.lock() {
            state.purpose = purpose;
            state.hints = hints;
        }
        if debug() {
            eprintln!("retype: ibus content type purpose={purpose} hints={hints}");
        }
    }

    async fn set_surrounding_text(&self, text: Value<'_>, cursor: u32, anchor: u32) {
        if let Ok(mut state) = self.state.lock() {
            state.cursor = cursor as i32;
            state.anchor = anchor as i32;
        }
        if debug() {
            // Never the text itself: only its type and the caret position.
            eprintln!(
                "retype: ibus surrounding text signature={} cursor={cursor} anchor={anchor}",
                text.value_signature()
            );
        }
    }
}

/// The factory IBus calls to create an engine for an input context.
struct Factory {
    connection: zbus::Connection,
    engines: AtomicU64,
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
        self.connection
            .object_server()
            .at(path.clone(), Engine::default())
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
    futures_lite::future::block_on(async {
        let connection = zbus::ConnectionBuilder::address(address.as_str())?
            .build()
            .await?;
        let factory = Factory {
            connection: connection.clone(),
            engines: AtomicU64::new(0),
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
    }
}
