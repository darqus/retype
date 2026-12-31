//! X11 backend for Retype.
//!
//! Implemented in slices: connection and layout control, key injection,
//! foreground application context, and raw key capture. Tray and global
//! hotkey registration are separate milestones.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use retype_core::layout::{english_layout, russian_layout, ukrainian_layout, KeySlot, Layout};
use retype_platform::{
    AppContext, AppContextProvider, Clipboard, HotkeyKey, InputEvent, Key, KeyCapture, KeyEvent,
    LayoutController, LayoutInfo, Modifier, PlatformError, Result, SecureInputProvider,
    TextInjector,
};

use crate::atspi_indicator::IndicatorAccessible;
use crate::clipboard::SystemClipboard;
use crate::clipboard_owner::ClipboardService;
use crate::keysyms::keysym_char;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xkb::{self, ConnectionExt as _, NameDetail};
use x11rb::protocol::xproto::{self, Atom, AtomEnum, ConnectionExt as _, Keycode, Keysym, Window};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// XKB device spec for the core keyboard.
const XKB_CORE_KEYBOARD: xkb::DeviceSpec = 0x0100;

const XK_BACKSPACE: Keysym = 0xff08;
const XK_TAB: Keysym = 0xff09;
const XK_RETURN: Keysym = 0xff0d;
const XK_ESCAPE: Keysym = 0xff1b;
const XK_SPACE: Keysym = 0x0020;
const XK_LEFT: Keysym = 0xff51;
const XK_UP: Keysym = 0xff52;
const XK_RIGHT: Keysym = 0xff53;
const XK_DOWN: Keysym = 0xff54;
const XK_SHIFT_L: Keysym = 0xffe1;
const XK_SHIFT_R: Keysym = 0xffe2;
const XK_CONTROL_L: Keysym = 0xffe3;
const XK_CONTROL_R: Keysym = 0xffe4;
const XK_ALT_L: Keysym = 0xffe9;
const XK_ALT_R: Keysym = 0xffea;
const XK_SUPER_L: Keysym = 0xffeb;
const XK_SUPER_R: Keysym = 0xffec;
const XK_CAPS_LOCK: Keysym = 0xffe5;
const XK_ISO_LEVEL3_SHIFT: Keysym = 0xfe03;
const XK_MODE_SWITCH: Keysym = 0xff7e;
const XK_PAUSE: Keysym = 0xff13;
const XK_SCROLL_LOCK: Keysym = 0xff14;
const XK_F1: Keysym = 0xffbe;

/// A raw key event from XInput2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawKey {
    /// X11 keycode.
    pub keycode: Keycode,
    /// Whether the key went down.
    pub pressed: bool,
    /// Whether the event came from the XTEST virtual device, i.e. was
    /// injected by XTest rather than typed on a physical keyboard.
    ///
    /// True when the XTEST device cannot be identified, so the synthetic
    /// guard keeps its conservative behavior.
    pub synthetic: bool,
}

/// An event from the X11 input loop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum X11Event {
    /// A raw key press or release.
    Key(RawKey),
    /// A grabbed hotkey fired, with its action id.
    Hotkey(String),
    /// The floating indicator was clicked.
    IndicatorClicked,
    /// The floating indicator was dragged to a new position.
    IndicatorMoved(i16, i16),
    /// The floating indicator's pin state changed.
    IndicatorPinned(bool),
    /// The XKB group changed to the given index in the installed layouts.
    LayoutChanged(usize),
    /// A mouse button was pressed or released.
    MouseButton(RawButton),
}

/// One raw mouse button event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawButton {
    /// X button number, `1` is the left button.
    pub button: u8,
    /// Whether the button went down.
    pub pressed: bool,
}

#[derive(Debug)]
struct IndicatorWindow {
    window: Window,
    gc: xproto::Gcontext,
    font: xproto::Font,
    width: u16,
    height: u16,
    text: String,
    auto_switch: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ModifierState {
    shift: bool,
    ctrl: bool,
    alt: bool,
    meta: bool,
    /// AltGr (level 3) is held, selecting the alternate characters.
    altgr: bool,
    /// Caps Lock is on; it inverts Shift for letters.
    caps_lock: bool,
}

/// X11 keycodes of the physical keys in canonical slot order.
///
/// The built-in layouts list keys by physical position: `TLDE`, `AE01`-`AE12`,
/// `AD01`-`AD12`, `BKSL`, `AC01`-`AC11`, `AB01`-`AB10`. X11 keycodes for PC
/// keyboards are the evdev codes plus 8, which gives exactly this order.
const SLOT_KEYCODES: &[Keycode] = &[
    49, // TLDE
    10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, // AE01-AE12
    24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, // AD01-AD12
    51, // BKSL
    38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, // AC01-AC11
    52, 53, 54, 55, 56, 57, 58, 59, 60, 61, // AB01-AB10
];

/// Maps the canonical core layout slots to X11 keycodes.
#[derive(Clone, Debug)]
struct X11Keymap {
    slot_keycodes: Vec<Option<Keycode>>,
    keycode_to_slot: HashMap<Keycode, usize>,
    keysym_keycodes: HashMap<Keysym, Keycode>,
    modifiers: HashMap<Keycode, Modifier>,
    special: HashMap<Keycode, Key>,
    shift: Keycode,
    shift_left: Option<Keycode>,
    shift_right: Option<Keycode>,
    /// AltGr (level 3) key, when the layout has one.
    altgr: Option<Keycode>,
    backspace: Keycode,
    left_arrow: Keycode,
}

impl X11Keymap {
    fn new(conn: &RustConnection) -> Result<Self> {
        let setup = conn.setup();
        let min = setup.min_keycode;
        let max = setup.max_keycode;
        let count = max - min + 1;
        let reply = conn
            .get_keyboard_mapping(min, count)
            .map_err(xerr)?
            .reply()
            .map_err(xerr)?;
        let per = reply.keysyms_per_keycode as usize;
        let keysym_at = |keycode: Keycode, level: usize| -> Option<Keysym> {
            let offset = (keycode - min) as usize * per + level;
            reply.keysyms.get(offset).copied()
        };
        let mut keysym_keycodes = HashMap::new();
        for keycode in min..=max {
            for level in 0..per {
                if let Some(keysym) = keysym_at(keycode, level) {
                    keysym_keycodes.entry(keysym).or_insert(keycode);
                }
            }
        }
        let find = |target: Keysym| -> Option<Keycode> { keysym_keycodes.get(&target).copied() };

        let en = english_layout();
        let mut slot_keycodes = vec![None; en.keys.len()];
        let mut keycode_to_slot = HashMap::new();
        for (slot, key) in en.keys.iter().enumerate() {
            // Physical key positions are part of the X11 protocol, not of the
            // active layout, so prefer the standard PC keycode for the slot.
            // Fall back to the US keysym match for unusual servers.
            let keycode = SLOT_KEYCODES
                .get(slot)
                .copied()
                .filter(|keycode| (min..=max).contains(keycode))
                .or_else(|| {
                    (min..=max)
                        .find(|keycode| keysym_at(*keycode, 0) == Some(key.unshifted as Keysym))
                });
            if let Some(keycode) = keycode {
                slot_keycodes[slot] = Some(keycode);
                keycode_to_slot.entry(keycode).or_insert(slot);
            }
        }

        let mut modifiers = HashMap::new();
        for (keysym, modifier) in [
            (XK_SHIFT_L, Modifier::Shift),
            (XK_SHIFT_R, Modifier::Shift),
            (XK_CONTROL_L, Modifier::Ctrl),
            (XK_CONTROL_R, Modifier::Ctrl),
            (XK_ALT_L, Modifier::Alt),
            (XK_ALT_R, Modifier::Alt),
            (XK_SUPER_L, Modifier::Meta),
            (XK_SUPER_R, Modifier::Meta),
            (XK_CAPS_LOCK, Modifier::CapsLock),
        ] {
            if let Some(keycode) = find(keysym) {
                modifiers.insert(keycode, modifier);
            }
        }

        let mut special = HashMap::new();
        for number in 1..=24u8 {
            if let Some(keycode) = find(XK_F1 + Keysym::from(number - 1)) {
                special.insert(keycode, Key::Function(number));
            }
        }
        for (keysym, key) in [
            (XK_BACKSPACE, Key::Backspace),
            (XK_TAB, Key::Tab),
            (XK_RETURN, Key::Enter),
            (XK_ESCAPE, Key::Escape),
            (XK_SPACE, Key::Space),
            (XK_LEFT, Key::ArrowLeft),
            (XK_UP, Key::ArrowUp),
            (XK_RIGHT, Key::ArrowRight),
            (XK_DOWN, Key::ArrowDown),
            (XK_PAUSE, Key::Pause),
            (XK_SCROLL_LOCK, Key::ScrollLock),
        ] {
            if let Some(keycode) = find(keysym) {
                special.insert(keycode, key);
            }
        }

        let shift = find(XK_SHIFT_L)
            .or_else(|| find(XK_SHIFT_R))
            .ok_or_else(|| PlatformError::new("X11: Shift key not found"))?;
        let shift_left = find(XK_SHIFT_L);
        let shift_right = find(XK_SHIFT_R);
        // AltGr is level 3; some layouts use Mode_switch instead.
        let altgr = find(XK_ISO_LEVEL3_SHIFT).or_else(|| find(XK_MODE_SWITCH));
        let backspace =
            find(XK_BACKSPACE).ok_or_else(|| PlatformError::new("X11: Backspace key not found"))?;
        let left_arrow =
            find(XK_LEFT).ok_or_else(|| PlatformError::new("X11: Left key not found"))?;

        Ok(Self {
            slot_keycodes,
            keycode_to_slot,
            keysym_keycodes,
            modifiers,
            special,
            shift,
            shift_left,
            shift_right,
            altgr,
            backspace,
            left_arrow,
        })
    }

    fn keycode_for_keysym(&self, keysym: Keysym) -> Option<Keycode> {
        self.keysym_keycodes.get(&keysym).copied()
    }

    fn modifier_keycode(&self, modifier: Modifier) -> Option<Keycode> {
        self.modifiers
            .iter()
            .find_map(|(keycode, candidate)| (*candidate == modifier).then_some(*keycode))
    }

    fn lookup(&self, layout: &Layout, c: char) -> Option<(Keycode, bool)> {
        if c == NO_CHAR {
            return None;
        }
        // The layout tables describe character keys only; Space is a special
        // key and is not one of the slots.
        if c == ' ' {
            return self
                .keysym_keycodes
                .get(&XK_SPACE)
                .map(|keycode| (*keycode, false));
        }
        for (slot, key) in layout.keys.iter().enumerate() {
            if key.unshifted == c {
                return self
                    .slot_keycodes
                    .get(slot)
                    .copied()
                    .flatten()
                    .map(|k| (k, false));
            }
            if key.shifted == c {
                return self
                    .slot_keycodes
                    .get(slot)
                    .copied()
                    .flatten()
                    .map(|k| (k, true));
            }
        }
        None
    }

    fn char_for(
        &self,
        keycode: Keycode,
        layout: &Layout,
        shift: bool,
        caps_lock: bool,
    ) -> Option<char> {
        let slot = *self.keycode_to_slot.get(&keycode)?;
        let key = layout.keys.get(slot)?;
        // Caps Lock inverts Shift for letters, like the X server does.
        let shifted = if key.unshifted.is_alphabetic() {
            shift ^ caps_lock
        } else {
            shift
        };
        let character = if shifted { key.shifted } else { key.unshifted };
        (character != NO_CHAR).then_some(character)
    }
}

/// Connect to X11 with a Linux abstract-socket fallback like libX11.
///
/// If XWayland's filesystem node `/tmp/.X11-unix/Xn` was unlinked while the
/// server is still alive on its inherited listen fds, its abstract socket
/// `@/tmp/.X11-unix/Xn` still accepts connections. Plain `x11rb::connect` only
/// tries the filesystem path and then TCP (which fails with ECONNREFUSED).
pub(crate) fn connect_x11(
) -> std::result::Result<(RustConnection, usize), x11rb::errors::ConnectError> {
    match x11rb::connect(None) {
        Ok(conn) => Ok(conn),
        Err(first_err) => {
            #[cfg(target_os = "linux")]
            if let Some(conn) = connect_x11_abstract() {
                return Ok(conn);
            }
            Err(first_err)
        }
    }
}

/// Parse local `DISPLAY` into `(display number, screen)`; only local unix displays.
#[cfg(target_os = "linux")]
fn local_display_index(dpy: &str) -> Option<(u16, usize)> {
    let (host, rest) = dpy.split_once(':')?;
    if !host.is_empty() && host != "unix" {
        return None;
    }
    let mut parts = rest.split('.');
    let num: u16 = parts.next()?.parse().ok()?;
    let screen: usize = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    Some((num, screen))
}

#[cfg(target_os = "linux")]
fn connect_x11_abstract() -> Option<(RustConnection, usize)> {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixStream};
    use x11rb::rust_connection::DefaultStream;

    let dpy = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into());
    let (num, screen) = local_display_index(&dpy)?;
    let name = format!("/tmp/.X11-unix/X{num}");
    let addr = SocketAddr::from_abstract_name(name.as_bytes()).ok()?;
    let unix = UnixStream::connect_addr(&addr).ok()?;
    let (stream, peer) = DefaultStream::from_unix_stream(unix).ok()?;
    let (auth_name, auth_data) =
        x11rb::reexports::x11rb_protocol::xauth::get_auth(peer.0, &peer.1, num)
            .ok()
            .flatten()
            .unwrap_or_default();
    RustConnection::connect_to_stream_with_auth_info(stream, screen, auth_name, auth_data)
        .ok()
        .map(|c| (c, screen))
}

fn xerr(error: impl std::fmt::Display) -> PlatformError {
    PlatformError::new(error.to_string())
}

fn clipboard_error(error: arboard::Error) -> PlatformError {
    PlatformError::new(format!("X11: clipboard: {error}"))
}

/// X11 platform handle.
#[derive(Debug)]
pub struct X11Platform {
    conn: RustConnection,
    screen_num: usize,
    root: Window,
    keymap: X11Keymap,
    /// Core layouts aligned with XKB groups.
    layouts: Vec<Layout>,
    /// AltGr (level 3/4) characters for each group, aligned with `layouts`.
    altgr_layouts: Vec<Layout>,
    layout_infos: Vec<LayoutInfo>,
    /// Cached XKB group for the capture path.
    group: usize,
    modifiers: ModifierState,
    atoms: Atoms,
    injected: Vec<RawKey>,
    modifier_keys_down: std::collections::HashSet<Keycode>,
    buffered_events: std::collections::VecDeque<Event>,
    /// User keys pressed and not released yet, in press order.
    held: Vec<Keycode>,
    /// Whether the floating layout indicator is shown.
    indicator_enabled: bool,
    /// Keep the indicator bright while automatic switching is off.
    indicator_bright: bool,
    /// Draw country flags instead of the layout text.
    indicator_flags: bool,
    /// Where the floating indicator sits.
    indicator_position: (i16, i16),
    /// Pointer and window origin while the indicator is being dragged.
    indicator_drag: Option<(i16, i16, i16, i16)>,
    /// Keep the indicator above other windows.
    indicator_pinned: bool,
    /// Localize the indicator's accessible name in Russian.
    indicator_russian: bool,
    /// AT-SPI object published for the indicator.
    indicator_accessible: Option<IndicatorAccessible>,
    /// Whether secure input is active, shown by the floating indicator.
    indicator_secure: bool,
    hotkeys: HashMap<(Keycode, u16), String>,
    active_hotkeys: HashSet<(Keycode, u16)>,
    indicator: Option<IndicatorWindow>,
    /// Text Retype last staged in the clipboard for a paste.
    clipboard_staged: Option<String>,
    /// Clipboard text from before the first staging, restored after the paste.
    clipboard_previous: Option<String>,
    /// Clipboard owner that reports when the target has read the text.
    clipboard_service: Option<ClipboardService>,
    /// XTEST virtual keyboard, used to tell injected events from user ones.
    xtest_device: Option<u16>,
}

#[derive(Clone, Copy, Debug)]
struct Atoms {
    active_window: Atom,
    wm_pid: Atom,
    net_wm_name: Atom,
}

impl X11Platform {
    /// Connect to the display in `$DISPLAY`.
    pub fn connect() -> Result<Self> {
        let (conn, screen_num) = connect_x11().map_err(xerr)?;
        let root = conn.setup().roots[screen_num].root;

        if conn
            .extension_information(xkb::X11_EXTENSION_NAME)
            .map_err(xerr)?
            .is_none()
        {
            return Err(PlatformError::new(
                "X11: XKEYBOARD extension is unavailable",
            ));
        }
        conn.xkb_use_extension(1, 0)
            .map_err(xerr)?
            .reply()
            .map_err(xerr)?;

        let keymap = X11Keymap::new(&conn)?;
        let (layouts, layout_infos, altgr_layouts) = group_layouts(&conn)?;
        let group = read_group(&conn)?;
        let caps_lock = read_xkb_modifiers(&conn)?.contains(xproto::ModMask::LOCK);
        if group >= layouts.len() {
            return Err(PlatformError::new(format!(
                "X11: active group {group} is outside the known layout list"
            )));
        }

        let atoms = Atoms {
            active_window: intern(&conn, b"_NET_ACTIVE_WINDOW")?,
            wm_pid: intern(&conn, b"_NET_WM_PID")?,
            net_wm_name: intern(&conn, b"_NET_WM_NAME")?,
        };

        let xtest_device = find_xtest_keyboard(&conn);
        Ok(Self {
            conn,
            screen_num,
            root,
            keymap,
            layouts,
            layout_infos,
            altgr_layouts,
            group,
            modifiers: ModifierState {
                caps_lock,
                ..ModifierState::default()
            },
            atoms,
            injected: Vec::new(),
            modifier_keys_down: std::collections::HashSet::new(),
            buffered_events: std::collections::VecDeque::new(),
            held: Vec::new(),
            indicator_enabled: true,
            indicator_bright: false,
            indicator_flags: false,
            indicator_position: (20, 20),
            indicator_drag: None,
            indicator_pinned: false,
            indicator_russian: false,
            indicator_accessible: None,
            indicator_secure: false,
            hotkeys: HashMap::new(),
            active_hotkeys: HashSet::new(),
            indicator: None,
            clipboard_staged: None,
            clipboard_previous: None,
            clipboard_service: None,
            xtest_device,
        })
    }

    /// The root window.
    pub fn root(&self) -> Window {
        self.root
    }

    /// Drain the key events injected since the last call.
    pub fn take_injected(&mut self) -> Vec<RawKey> {
        std::mem::take(&mut self.injected)
    }

    /// Remember a user key event so a replacement can wait for its release.
    ///
    /// Only events that passed the synthetic guard belong here: an injected
    /// press swallowed by the X server would otherwise leave a phantom key
    /// down forever.
    pub fn track_key(&mut self, raw: RawKey) {
        if raw.pressed {
            if !self.held.contains(&raw.keycode) {
                self.held.push(raw.keycode);
            }
        } else {
            self.held.retain(|keycode| *keycode != raw.keycode);
        }
    }

    /// Whether a user key is still held down.
    pub fn key_held(&self) -> bool {
        !self.held.is_empty()
    }

    fn track_modifier_key(&mut self, raw: RawKey) {
        if raw.pressed {
            self.modifier_keys_down.insert(raw.keycode);
        } else {
            self.modifier_keys_down.remove(&raw.keycode);
        }
    }

    fn modifier_held(&self, modifier: Modifier) -> bool {
        self.keymap.modifiers.iter().any(|(keycode, candidate)| {
            *candidate == modifier && self.modifier_keys_down.contains(keycode)
        })
    }

    /// X11 input focus window XID (where keyboard events are delivered now).
    ///
    /// `XGetInputFocus` is authoritative even without an EWMH window manager
    /// or when `_NET_ACTIVE_WINDOW` lags behind a focus switch. One cheap
    /// round trip per key press keeps tokens and deferred replacements out
    /// of any window other than the one that owns the caret.
    pub fn active_window_xid(&self) -> u32 {
        if let Ok(cookie) = self.conn.get_input_focus() {
            if let Ok(reply) = cookie.reply() {
                if reply.focus != x11rb::NONE && reply.focus != 1 {
                    // XGetInputFocus can return PointerRoot (1) when pointer
                    // focus is used; fall back to _NET_ACTIVE_WINDOW then.
                    return reply.focus;
                }
            }
        }
        get_window_property(&self.conn, self.root, self.atoms.active_window)
            .ok()
            .flatten()
            .and_then(|value| first_window(&value))
            .unwrap_or(self.root)
    }

    /// Re-read the active XKB group into the capture cache.
    pub fn refresh_group(&mut self) -> Result<usize> {
        self.group = read_group(&self.conn)?;
        Ok(self.group)
    }

    /// Current XKB group index.
    pub fn active_group(&self) -> Result<usize> {
        read_group(&self.conn)
    }

    /// Switch the XKB group.
    pub fn set_group(&mut self, group: usize) -> Result<()> {
        if group >= self.layouts.len() {
            return Err(PlatformError::new(format!(
                "X11: unknown layout group {group}"
            )));
        }
        let group = xkb::Group::from(group as u8);
        self.conn
            .xkb_latch_lock_state(
                XKB_CORE_KEYBOARD,
                xproto::ModMask::from(0u8),
                xproto::ModMask::from(0u8),
                true,
                group,
                xproto::ModMask::from(0u8),
                false,
                0,
            )
            .map_err(xerr)?
            .check()
            .map_err(xerr)?;
        self.group = u8::from(group) as usize;
        Ok(())
    }

    /// Select raw key press/release and layout state events on the root window.
    pub fn select_raw_keys(&self) -> Result<()> {
        self.conn
            .xinput_xi_query_version(2, 0)
            .map_err(xerr)?
            .reply()
            .map_err(xerr)?;
        let mask = xinput::EventMask {
            deviceid: u16::from(xinput::Device::ALL_MASTER),
            mask: vec![
                xinput::XIEventMask::RAW_KEY_PRESS
                    | xinput::XIEventMask::RAW_KEY_RELEASE
                    | xinput::XIEventMask::RAW_BUTTON_PRESS
                    | xinput::XIEventMask::RAW_BUTTON_RELEASE,
            ],
        };
        self.conn
            .xinput_xi_select_events(self.root, &[mask])
            .map_err(xerr)?
            .check()
            .map_err(xerr)?;
        self.conn
            .xkb_select_events(
                XKB_CORE_KEYBOARD,
                xkb::EventType::default(),
                xkb::EventType::default(),
                xkb::MapPart::default(),
                xkb::MapPart::default(),
                &xkb::SelectEventsAux::new().state_notify(xkb::SelectEventsAuxStateNotify {
                    affect_state: xkb::StatePart::GROUP_STATE
                        | xkb::StatePart::MODIFIER_STATE
                        | xkb::StatePart::MODIFIER_LOCK,
                    state_details: xkb::StatePart::GROUP_STATE
                        | xkb::StatePart::MODIFIER_STATE
                        | xkb::StatePart::MODIFIER_LOCK,
                }),
            )
            .map_err(xerr)?
            .check()
            .map_err(xerr)?;
        Ok(())
    }

    /// Grab a global hotkey. `modifiers` is an X11 modifier mask.
    ///
    /// The combination is also grabbed with NumLock and CapsLock variants.
    pub fn register_hotkey(
        &mut self,
        id: impl Into<String>,
        keysym: Keysym,
        modifiers: xproto::ModMask,
    ) -> Result<()> {
        let id = id.into();
        let keycode = self.keymap.keycode_for_keysym(keysym).ok_or_else(|| {
            PlatformError::new(format!("X11: no keycode for keysym 0x{keysym:x}"))
        })?;
        let base = u16::from(modifiers);
        let lock = u16::from(xproto::ModMask::LOCK);
        let num = u16::from(xproto::ModMask::M2);
        for mask in [base, base | num, base | lock, base | num | lock] {
            let mask = xproto::ModMask::from(mask);
            self.conn
                .grab_key(
                    false,
                    self.root,
                    mask,
                    keycode,
                    xproto::GrabMode::ASYNC,
                    xproto::GrabMode::ASYNC,
                )
                .map_err(xerr)?
                .check()
                .map_err(xerr)?;
            self.hotkeys.insert((keycode, u16::from(mask)), id.clone());
        }
        self.conn.flush().map_err(xerr)?;
        Ok(())
    }

    /// Grab a hotkey described by a key and modifier flags.
    pub fn register_hotkey_chord(
        &mut self,
        id: impl Into<String>,
        key: HotkeyKey,
        ctrl: bool,
        alt: bool,
        shift: bool,
        meta: bool,
    ) -> Result<()> {
        let mut modifiers = xproto::ModMask::from(0u8);
        if ctrl {
            modifiers |= xproto::ModMask::CONTROL;
        }
        if alt {
            modifiers |= xproto::ModMask::M1;
        }
        if shift {
            modifiers |= xproto::ModMask::SHIFT;
        }
        if meta {
            modifiers |= xproto::ModMask::M4;
        }
        let keysym = match key {
            HotkeyKey::Char(c) => c.to_ascii_lowercase() as Keysym,
            HotkeyKey::Function(number) => XK_F1 + Keysym::from(number.saturating_sub(1)),
            HotkeyKey::Pause => XK_PAUSE,
            HotkeyKey::ScrollLock => XK_SCROLL_LOCK,
        };
        self.register_hotkey(id, keysym, modifiers)
    }

    /// Release every grabbed hotkey.
    pub fn unregister_all_hotkeys(&mut self) -> Result<()> {
        let grabs: Vec<_> = self.hotkeys.keys().copied().collect();
        for (keycode, mask) in grabs {
            self.conn
                .ungrab_key(keycode, self.root, xproto::ModMask::from(mask))
                .map_err(xerr)?
                .check()
                .map_err(xerr)?;
        }
        self.hotkeys.clear();
        self.active_hotkeys.clear();
        self.conn.flush().map_err(xerr)?;
        Ok(())
    }

    /// Read the X11 PRIMARY selection, which usually holds selected text.
    pub fn read_primary_selection(&self) -> Result<Option<String>> {
        use arboard::GetExtLinux;
        let mut clipboard = arboard::Clipboard::new().map_err(clipboard_error)?;
        let text = clipboard
            .get()
            .clipboard(arboard::LinuxClipboardKind::Primary)
            .text()
            .map_err(|error| {
                PlatformError::new(format!("X11: cannot read PRIMARY selection: {error}"))
            })?;
        Ok((!text.is_empty()).then_some(text))
    }

    /// Paste `text` over the current selection, restoring the clipboard later.
    pub fn replace_selection(&mut self, text: &str, terminal: bool) -> Result<()> {
        let mut clipboard = SystemClipboard::open()?;
        let current = clipboard.get_text().ok().flatten();
        // A previous stage may still be waiting for its restore; keep the
        // original clipboard text instead of saving our own staged text.
        if self.clipboard_staged.as_deref() != current.as_deref() {
            self.clipboard_previous = current;
        }
        // The owner serves the selection itself, so it can tell when the
        // target has read it.
        drop(clipboard);
        if self.clipboard_service.is_none() {
            self.clipboard_service = Some(ClipboardService::start()?);
        }
        let Some(service) = self.clipboard_service.as_ref() else {
            return Err(PlatformError::new("X11: clipboard owner is unavailable"));
        };
        let signal = service.offer(text)?;
        // Reads before the chord belong to clipboard managers, reads after it
        // to the target that consumes the paste.
        let baseline = signal.count();
        self.clipboard_staged = Some(text.to_string());
        self.send_paste(terminal)?;
        let previous = self.clipboard_previous.clone();
        if let Some(service) = self.clipboard_service.as_ref() {
            service.restore_when_read(
                signal,
                baseline,
                previous.as_deref(),
                Duration::from_millis(150),
                Duration::from_secs(2),
            );
        }
        Ok(())
    }

    /// Send the paste chord for the focused application.
    pub fn send_paste(&mut self, terminal: bool) -> Result<()> {
        let key = 'v' as Keysym;
        if terminal {
            self.send_chord(&[Modifier::Ctrl, Modifier::Shift], key)
        } else {
            self.send_chord(&[Modifier::Ctrl], key)
        }
    }

    fn send_chord(&mut self, modifiers: &[Modifier], key: Keysym) -> Result<()> {
        // Only this chord belongs in `injected` afterwards: stale paste or
        // earlier tool events must never mix into a later guard arm.
        self.injected.clear();
        let keycode = self
            .keymap
            .keycode_for_keysym(key)
            .ok_or_else(|| PlatformError::new(format!("X11: no keycode for keysym 0x{key:x}")))?;
        let modifier_keycodes: Vec<Keycode> = modifiers
            .iter()
            .filter_map(|modifier| self.keymap.modifier_keycode(*modifier))
            .collect();
        let mut pressed = Vec::new();
        let result = (|this: &mut Self| -> Result<()> {
            for modifier in &modifier_keycodes {
                this.fake_key(*modifier, true)?;
                pressed.push(*modifier);
            }
            this.fake_key(keycode, true)?;
            this.fake_key(keycode, false)?;
            for modifier in modifier_keycodes.iter().rev() {
                this.fake_key(*modifier, false)?;
            }
            this.conn.flush().map_err(xerr)?;
            Ok(())
        })(self);
        if result.is_err() {
            for modifier in pressed.iter().rev() {
                let _ = this_release(&self.conn, self.root, *modifier);
            }
            let _ = self.conn.flush();
        }
        result
    }

    /// Block until the next input event that Retype cares about.
    pub fn next_event(&mut self) -> Result<X11Event> {
        loop {
            let event = match self.buffered_events.pop_front() {
                Some(event) => event,
                None => self.conn.wait_for_event().map_err(xerr)?,
            };
            if let Some(event) = self.handle_event(&event) {
                return Ok(event);
            }
        }
    }

    /// Pop the next input event if one is queued.
    pub fn poll_event(&mut self) -> Result<Option<X11Event>> {
        loop {
            let event = match self.buffered_events.pop_front() {
                Some(event) => event,
                None => match self.conn.poll_for_event().map_err(xerr)? {
                    Some(event) => event,
                    None => return Ok(None),
                },
            };
            if let Some(event) = self.handle_event(&event) {
                return Ok(Some(event));
            }
        }
    }

    fn handle_event(&mut self, event: &Event) -> Option<X11Event> {
        if let Some(raw) = raw_key(event, self.xtest_device) {
            return Some(X11Event::Key(raw));
        }
        if let Some(button) = raw_button(event) {
            return Some(X11Event::MouseButton(button));
        }
        let indicator_window = self.indicator.as_ref().map(|indicator| indicator.window);
        match event {
            Event::KeyPress(event) => {
                let key = (event.detail, normalize_modifiers(event.state));
                let id = self.hotkeys.get(&key)?.clone();
                if self.active_hotkeys.insert(key) {
                    Some(X11Event::Hotkey(id))
                } else {
                    None
                }
            }
            Event::KeyRelease(event) => {
                // The state can already be missing the modifiers when they are
                // released first, so match the keycode alone. Otherwise the
                // chord stays "active" and never fires again.
                self.active_hotkeys
                    .retain(|(keycode, _)| *keycode != event.detail);
                None
            }
            Event::Expose(event) if Some(event.window) == indicator_window => {
                let _ = self.draw_indicator();
                None
            }
            Event::ButtonPress(event)
                if Some(event.event) == indicator_window && event.detail == 3 =>
            {
                self.indicator_pinned = !self.indicator_pinned;
                if self.indicator_pinned {
                    self.stack_indicator_above();
                }
                Some(X11Event::IndicatorPinned(self.indicator_pinned))
            }
            Event::ButtonPress(event)
                if Some(event.event) == indicator_window && event.detail == 1 =>
            {
                self.indicator_drag = Some((
                    event.root_x,
                    event.root_y,
                    self.indicator_position.0,
                    self.indicator_position.1,
                ));
                None
            }
            Event::MotionNotify(event) if Some(event.event) == indicator_window => {
                if let Some((start_x, start_y, base_x, base_y)) = self.indicator_drag {
                    if !event.state.contains(xproto::KeyButMask::BUTTON1) {
                        // The button was released outside the window.
                        self.indicator_drag = None;
                    } else {
                        let (x, y) = self.clamp_indicator(
                            base_x + (event.root_x - start_x),
                            base_y + (event.root_y - start_y),
                        );
                        if (x, y) != self.indicator_position {
                            self.indicator_position = (x, y);
                            if let Some(accessible) = &self.indicator_accessible {
                                if let Some(indicator) = &self.indicator {
                                    accessible.set_extents(x, y, indicator.width, indicator.height);
                                }
                            }
                            if let Some(indicator) = &self.indicator {
                                let moved = self.conn.configure_window(
                                    indicator.window,
                                    &xproto::ConfigureWindowAux::new()
                                        .x(i32::from(x))
                                        .y(i32::from(y)),
                                );
                                match moved.map(|cookie| cookie.check()) {
                                    Ok(Ok(())) => {}
                                    Ok(Err(error)) => {
                                        eprintln!("retype: cannot move the indicator: {error}");
                                    }
                                    Err(error) => {
                                        eprintln!("retype: cannot move the indicator: {error}");
                                    }
                                }
                            }
                        }
                    }
                }
                None
            }
            Event::ButtonRelease(event)
                if Some(event.event) == indicator_window && event.detail == 1 =>
            {
                match self.indicator_drag.take() {
                    Some((start_x, start_y, _, _))
                        if (event.root_x - start_x).abs() + (event.root_y - start_y).abs() >= 3 =>
                    {
                        Some(X11Event::IndicatorMoved(
                            self.indicator_position.0,
                            self.indicator_position.1,
                        ))
                    }
                    _ => Some(X11Event::IndicatorClicked),
                }
            }
            Event::XkbStateNotify(event) => {
                let group = u8::from(event.group) as usize;
                self.group = group;
                self.modifiers.caps_lock = read_xkb_modifiers(&self.conn)
                    .map(|mods| mods.contains(xproto::ModMask::LOCK))
                    .unwrap_or_else(|_| event.mods.contains(xproto::ModMask::LOCK));
                Some(X11Event::LayoutChanged(group))
            }
            _ => None,
        }
    }

    /// Enable or disable the floating layout indicator.
    pub fn set_indicator_enabled(&mut self, enabled: bool) {
        self.indicator_enabled = enabled;
        if let Some(accessible) = &self.indicator_accessible {
            accessible.set_visible(enabled);
        }
        if !enabled {
            if let Some(indicator) = &self.indicator {
                let _ = self.conn.unmap_window(indicator.window);
            }
        }
    }

    /// Keep the floating indicator at full brightness while auto-switch is off.
    pub fn set_indicator_bright(&mut self, bright: bool) {
        self.indicator_bright = bright;
    }

    /// Draw country flags instead of the layout text in the floating indicator.
    pub fn set_indicator_flags(&mut self, flags: bool) {
        self.indicator_flags = flags;
    }

    /// Place the floating indicator, clamped to the visible screen.
    pub fn set_indicator_position(&mut self, x: i16, y: i16) {
        let (x, y) = self.clamp_indicator(x, y);
        self.indicator_position = (x, y);
        if let Some(accessible) = &self.indicator_accessible {
            if let Some(indicator) = &self.indicator {
                accessible.set_extents(x, y, indicator.width, indicator.height);
            }
        }
        if let Some(indicator) = &self.indicator {
            let _ = self
                .conn
                .configure_window(
                    indicator.window,
                    &xproto::ConfigureWindowAux::new()
                        .x(i32::from(x))
                        .y(i32::from(y)),
                )
                .map_err(xerr)
                .and_then(|cookie| cookie.check().map_err(xerr));
        }
    }

    /// Localize the indicator's accessible name.
    pub fn set_indicator_language(&mut self, russian: bool) {
        self.indicator_russian = russian;
    }

    /// Keep the floating indicator above other windows.
    pub fn set_indicator_pinned(&mut self, pinned: bool) {
        self.indicator_pinned = pinned;
        if pinned {
            self.stack_indicator_above();
        }
    }

    /// Raise the indicator to the top of the stacking order.
    fn stack_indicator_above(&self) {
        if let Some(indicator) = &self.indicator {
            let _ = self
                .conn
                .configure_window(
                    indicator.window,
                    &xproto::ConfigureWindowAux::new().stack_mode(xproto::StackMode::ABOVE),
                )
                .map_err(xerr)
                .and_then(|cookie| cookie.check().map_err(xerr));
        }
    }

    /// Keep the indicator inside the screen, so a saved position from a
    /// disconnected display does not hide it.
    fn clamp_indicator(&self, x: i16, y: i16) -> (i16, i16) {
        let screen = &self.conn.setup().roots[self.screen_num];
        let (width, height) = self.indicator_size();
        let max_x = i32::from(screen.width_in_pixels)
            .saturating_sub(i32::from(width))
            .max(0);
        let max_y = i32::from(screen.height_in_pixels)
            .saturating_sub(i32::from(height))
            .max(0);
        (
            i32::from(x).clamp(0, max_x) as i16,
            i32::from(y).clamp(0, max_y) as i16,
        )
    }

    /// Create and show the floating layout indicator.
    pub fn show_indicator(&mut self, auto_switch: bool) -> Result<()> {
        if !self.indicator_enabled {
            return Ok(());
        }
        if self.indicator.is_none() {
            self.create_indicator()?;
        }
        self.update_indicator(auto_switch)
    }

    /// Redraw the indicator with the current layout and auto-switch state.
    pub fn update_indicator(&mut self, auto_switch: bool) -> Result<()> {
        if !self.indicator_enabled {
            return Ok(());
        }
        let group = read_group(&self.conn)?;
        let text = match self
            .layout_infos
            .get(group)
            .and_then(|layout| layout.language.as_deref())
        {
            Some("ru") => "RU".to_string(),
            Some("en") => "EN".to_string(),
            Some(lang) if lang.len() == 2 && lang.chars().all(|c| c.is_ascii_alphabetic()) => {
                lang.to_uppercase()
            }
            Some(lang) => lang.chars().take(2).collect::<String>().to_uppercase(),
            None => "??".to_string(),
        };
        if let Some(indicator) = &mut self.indicator {
            indicator.text = text;
            indicator.auto_switch = auto_switch;
        }
        self.draw_indicator()
    }

    /// Scale factor of the indicator: 1 at 96 dpi, up to 3 on dense screens.
    fn indicator_scale(&self) -> u16 {
        let screen = &self.conn.setup().roots[self.screen_num];
        let width_mm = u32::from(screen.width_in_millimeters).max(1);
        let dpi = u32::from(screen.width_in_pixels) * 254 / (width_mm * 10);
        ((f32::from(dpi as u16) / 96.0).round() as u16).clamp(1, 3)
    }

    /// Width and height of the indicator at the current scale.
    fn indicator_size(&self) -> (u16, u16) {
        let scale = self.indicator_scale();
        (80 * scale, 32 * scale)
    }

    fn create_indicator(&mut self) -> Result<()> {
        let screen = &self.conn.setup().roots[self.screen_num];
        let (x, y) = self.clamp_indicator(self.indicator_position.0, self.indicator_position.1);
        self.indicator_position = (x, y);
        let (width, height) = self.indicator_size();
        let scale = self.indicator_scale();
        let window = self.conn.generate_id().map_err(xerr)?;
        let gc = self.conn.generate_id().map_err(xerr)?;
        let font = self.conn.generate_id().map_err(xerr)?;
        self.conn
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                window,
                self.root,
                x,
                y,
                width,
                height,
                0,
                xproto::WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &xproto::CreateWindowAux::new()
                    .background_pixel(screen.white_pixel)
                    .override_redirect(1)
                    .event_mask(
                        xproto::EventMask::EXPOSURE
                            | xproto::EventMask::BUTTON_PRESS
                            | xproto::EventMask::BUTTON_RELEASE
                            | xproto::EventMask::POINTER_MOTION,
                    ),
            )
            .map_err(xerr)?
            .check()
            .map_err(xerr)?;
        // Prefer a pixel size that matches the scale; core X fonts are the
        // only ones available without extra dependencies.
        let font_name: &[u8] = match scale {
            1 => b"fixed",
            2 => b"10x20",
            _ => b"12x24",
        };
        let opened = self.conn.open_font(font, font_name).map_err(xerr)?.check();
        if opened.is_err() && scale > 1 {
            self.conn
                .open_font(font, b"fixed")
                .map_err(xerr)?
                .check()
                .map_err(xerr)?;
        }
        self.conn
            .create_gc(
                gc,
                window,
                &xproto::CreateGCAux::new()
                    .foreground(screen.black_pixel)
                    .font(font),
            )
            .map_err(xerr)?
            .check()
            .map_err(xerr)?;
        self.conn
            .map_window(window)
            .map_err(xerr)?
            .check()
            .map_err(xerr)?;
        self.indicator = Some(IndicatorWindow {
            window,
            gc,
            font,
            width,
            height,
            text: "??".into(),
            auto_switch: true,
        });
        if self.indicator_accessible.is_none() {
            self.indicator_accessible = Some(IndicatorAccessible::start());
        }
        if let Some(accessible) = &self.indicator_accessible {
            accessible.set_extents(
                self.indicator_position.0,
                self.indicator_position.1,
                width,
                height,
            );
        }
        if self.indicator_pinned {
            self.stack_indicator_above();
        }
        Ok(())
    }

    /// Report whether secure input is active in the floating indicator.
    ///
    /// The state is kept even when the indicator is not shown yet, so a
    /// later [`Self::show_indicator`] draws the current state.
    pub fn set_indicator_secure(&mut self, secure: bool) -> Result<()> {
        if self.indicator_secure == secure {
            return Ok(());
        }
        self.indicator_secure = secure;
        if self.indicator.is_some() {
            self.draw_indicator()?;
        }
        Ok(())
    }

    /// Publish the indicator state as its window name, so window lists and
    /// assistive tooling can read the layout and the auto-switch state.
    fn set_indicator_name(&self, window: u32, name: &str) -> Result<()> {
        let utf8 = self
            .conn
            .intern_atom(false, b"UTF8_STRING")
            .map_err(xerr)?
            .reply()
            .map_err(xerr)?
            .atom;
        let net_name = self
            .conn
            .intern_atom(false, b"_NET_WM_NAME")
            .map_err(xerr)?
            .reply()
            .map_err(xerr)?
            .atom;
        self.conn
            .change_property8(
                xproto::PropMode::REPLACE,
                window,
                xproto::AtomEnum::WM_NAME,
                xproto::AtomEnum::STRING,
                name.as_bytes(),
            )
            .map_err(xerr)?
            .check()
            .map_err(xerr)?;
        self.conn
            .change_property8(
                xproto::PropMode::REPLACE,
                window,
                net_name,
                utf8,
                name.as_bytes(),
            )
            .map_err(xerr)?
            .check()
            .map_err(xerr)?;
        Ok(())
    }

    fn draw_indicator(&mut self) -> Result<()> {
        let Some(indicator) = &self.indicator else {
            return Ok(());
        };
        let window = indicator.window;
        let gc = indicator.gc;
        let font = indicator.font;
        let width = indicator.width;
        let height = indicator.height;
        let text = indicator.text.clone();
        let background = if self.indicator_secure {
            // A distinct tint reports secure input at a glance.
            0x00ff_d9d9
        } else if indicator.auto_switch || self.indicator_bright {
            0x00ff_ffff
        } else {
            0x00cc_cccc
        };
        self.conn
            .change_window_attributes(
                window,
                &xproto::ChangeWindowAttributesAux::new().background_pixel(background),
            )
            .map_err(xerr)?;
        self.conn
            .clear_area(false, window, 0, 0, width, height)
            .map_err(xerr)?;
        let name = indicator_name(
            &text,
            indicator.auto_switch,
            self.indicator_secure,
            self.indicator_russian,
        );
        let _ = self.set_indicator_name(window, &name);
        if let Some(accessible) = &self.indicator_accessible {
            accessible.set_name(name);
        }
        let mut flag_drawn = false;
        if self.indicator_flags {
            flag_drawn = self.draw_indicator_flag(window, gc, &text)?;
        }
        if !flag_drawn {
            self.draw_indicator_text(window, gc, font, width, height, &text)?;
        }
        self.conn.flush().map_err(xerr)?;
        Ok(())
    }

    /// Draw the layout text centered in the indicator.
    fn draw_indicator_text(
        &self,
        window: u32,
        gc: u32,
        font: u32,
        width: u16,
        height: u16,
        text: &str,
    ) -> Result<()> {
        // Center the text on its real metrics instead of a fixed offset.
        let chars: Vec<xproto::Char2b> = text
            .chars()
            .map(|c| xproto::Char2b {
                byte1: 0,
                byte2: c as u8,
            })
            .collect();
        let extents = self
            .conn
            .query_text_extents(font, &chars)
            .map_err(xerr)?
            .reply()
            .map_err(xerr)?;
        let x = ((i32::from(width) - extents.overall_width) / 2).max(0) as i16;
        let y = ((i32::from(height) + i32::from(extents.font_ascent)
            - i32::from(extents.font_descent))
            / 2)
        .max(0) as i16;
        self.conn
            .image_text8(window, gc, x, y, text.as_bytes())
            .map_err(xerr)?;
        Ok(())
    }

    /// Draw a simple country flag for the layout in the indicator window.
    ///
    /// Returns whether a flag was drawn; unknown layouts fall back to text.
    fn draw_indicator_flag(&self, window: u32, gc: u32, text: &str) -> Result<bool> {
        let Some(indicator) = &self.indicator else {
            return Ok(false);
        };
        let (width, height) = (indicator.width, indicator.height);
        let fill = |color: u32, x: i16, y: i16, width: u16, height: u16| -> Result<()> {
            self.conn
                .change_gc(gc, &xproto::ChangeGCAux::new().foreground(color))
                .map_err(xerr)?
                .check()
                .map_err(xerr)?;
            self.conn
                .poly_fill_rectangle(
                    window,
                    gc,
                    &[xproto::Rectangle {
                        x,
                        y,
                        width,
                        height,
                    }],
                )
                .map_err(xerr)?
                .check()
                .map_err(xerr)?;
            Ok(())
        };
        match text {
            // White, blue, red horizontal bands.
            "RU" => {
                let band = height / 3;
                fill(0x00ff_ffff, 0, 0, width, band)?;
                fill(0x0000_00ff, 0, band as i16, width, band)?;
                fill(0x00ff_0000, 0, (band * 2) as i16, width, height - band * 2)?;
            }
            // Blue over yellow.
            "UK" => {
                let half = height / 2;
                fill(0x0000_5bbb, 0, 0, width, half)?;
                fill(0x00ff_d500, 0, half as i16, width, height - half)?;
            }
            // The flag of England: a red cross on white.
            "EN" => {
                fill(0x00ff_ffff, 0, 0, width, height)?;
                let cross_width = (width / 7).max(4);
                let cross_height = (height / 6).max(3);
                fill(
                    0x00ff_0000,
                    (width / 2 - cross_width / 2) as i16,
                    0,
                    cross_width,
                    height,
                )?;
                fill(
                    0x00ff_0000,
                    0,
                    (height / 2 - cross_height / 2) as i16,
                    width,
                    cross_height,
                )?;
            }
            // No flag for other languages: the text is drawn instead.
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Pop one raw key event if one is queued.
    pub fn poll_raw_key(&self) -> Result<Option<RawKey>> {
        while let Some(event) = self.conn.poll_for_event().map_err(xerr)? {
            if let Some(raw) = raw_key(&event, self.xtest_device) {
                return Ok(Some(raw));
            }
        }
        Ok(None)
    }

    /// Block until the next raw key event.
    pub fn wait_raw_key(&self) -> Result<RawKey> {
        loop {
            let event = self.conn.wait_for_event().map_err(xerr)?;
            if let Some(raw) = raw_key(&event, self.xtest_device) {
                return Ok(raw);
            }
        }
    }

    /// Translate a raw key using the cached group and modifier state.
    pub fn translate(&mut self, raw: RawKey) -> KeyEvent {
        if self.keymap.shift_left == Some(raw.keycode) {
            self.track_modifier_key(raw);
            self.modifiers.shift = self.modifier_held(Modifier::Shift);
            return KeyEvent {
                key: Key::ShiftLeft,
                pressed: raw.pressed,
                ctrl: self.modifiers.ctrl,
                alt: self.modifiers.alt,
                shift: self.modifiers.shift,
                meta: self.modifiers.meta,
            };
        }
        if self.keymap.shift_right == Some(raw.keycode) {
            self.track_modifier_key(raw);
            self.modifiers.shift = self.modifier_held(Modifier::Shift);
            return KeyEvent {
                key: Key::ShiftRight,
                pressed: raw.pressed,
                ctrl: self.modifiers.ctrl,
                alt: self.modifiers.alt,
                shift: self.modifiers.shift,
                meta: self.modifiers.meta,
            };
        }
        if Some(raw.keycode) == self.keymap.altgr {
            // AltGr is a level modifier, not an agent-visible modifier.
            self.modifiers.altgr = raw.pressed;
            return KeyEvent {
                key: Key::Other,
                pressed: raw.pressed,
                ctrl: self.modifiers.ctrl,
                alt: self.modifiers.alt,
                shift: self.modifiers.shift,
                meta: self.modifiers.meta,
            };
        }
        if let Some(modifier) = self.keymap.modifiers.get(&raw.keycode).copied() {
            self.track_modifier_key(raw);
            match modifier {
                Modifier::Shift => self.modifiers.shift = self.modifier_held(Modifier::Shift),
                Modifier::Ctrl => self.modifiers.ctrl = self.modifier_held(Modifier::Ctrl),
                Modifier::Alt => self.modifiers.alt = self.modifier_held(Modifier::Alt),
                Modifier::Meta => self.modifiers.meta = self.modifier_held(Modifier::Meta),
                Modifier::CapsLock => {}
            }
            return KeyEvent {
                key: Key::Modifier(modifier),
                pressed: raw.pressed,
                ctrl: self.modifiers.ctrl,
                alt: self.modifiers.alt,
                shift: self.modifiers.shift,
                meta: self.modifiers.meta,
            };
        }

        let key = if let Some(special) = self.keymap.special.get(&raw.keycode) {
            special.clone()
        } else if let Some(character) = self.character_for_keycode(
            raw.keycode,
            self.modifiers.shift,
            self.modifiers.caps_lock,
            self.modifiers.altgr,
            self.group,
        ) {
            Key::Char(character)
        } else {
            Key::Other
        };

        KeyEvent {
            key,
            pressed: raw.pressed,
            ctrl: self.modifiers.ctrl,
            alt: self.modifiers.alt,
            shift: self.modifiers.shift,
            meta: self.modifiers.meta,
        }
    }

    fn fake_key(&mut self, keycode: Keycode, press: bool) -> Result<()> {
        let event_type = if press {
            xproto::KEY_PRESS_EVENT
        } else {
            xproto::KEY_RELEASE_EVENT
        };
        // No per-event round trip: checking every request lets the user's
        // next key slip between the injected ones and scramble the
        // replacement (reproduced by the soak). Key codes come from the
        // keymap, so a server error is not expected here; the whole burst is
        // flushed at the end of the operation instead.
        self.conn
            .xtest_fake_input(event_type, keycode, 0, self.root, 0, 0, 0)
            .map_err(xerr)?;
        self.injected.push(RawKey {
            keycode,
            pressed: press,
            synthetic: true,
        });
        Ok(())
    }

    fn send_key(&mut self, keycode: Keycode, shift: bool, altgr: bool) -> Result<()> {
        if shift {
            self.fake_key(self.keymap.shift, true)?;
        }
        if altgr {
            if let Some(altgr) = self.keymap.altgr {
                self.fake_key(altgr, true)?;
            }
        }
        self.fake_key(keycode, true)?;
        self.fake_key(keycode, false)?;
        if altgr {
            if let Some(altgr) = self.keymap.altgr {
                self.fake_key(altgr, false)?;
            }
        }
        if shift {
            self.fake_key(self.keymap.shift, false)?;
        }
        self.conn.flush().map_err(xerr)?;
        Ok(())
    }
}

/// A key Retype would send to produce one character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlannedKey {
    /// X11 keycode to press.
    pub keycode: Keycode,
    /// Whether Shift is needed for the character.
    pub shift: bool,
    /// Whether AltGr is needed for the character.
    pub altgr: bool,
}

impl X11Platform {
    /// Character produced by a keycode in a layout group.
    ///
    /// `caps_lock` inverts shift for alphabetic keys, matching X11 behavior.
    pub fn character_for_keycode(
        &self,
        keycode: Keycode,
        shift: bool,
        caps_lock: bool,
        altgr: bool,
        group: usize,
    ) -> Option<char> {
        let layout = if altgr {
            self.altgr_layouts.get(group)?
        } else {
            self.layouts.get(group)?
        };
        self.keymap.char_for(keycode, layout, shift, caps_lock)
    }

    /// Layout metadata for a group index.
    pub fn layout_info(&self, group: usize) -> Option<LayoutInfo> {
        self.layout_infos.get(group).cloned()
    }

    /// AltGr (level 3) keycode, when the layout maps one.
    pub fn altgr_keycode(&self) -> Option<Keycode> {
        self.keymap.altgr
    }

    /// Every X11 keycode used by the layout slots and the injector.
    pub fn all_keycodes(&self) -> Vec<Keycode> {
        let mut codes: Vec<Keycode> = self
            .keymap
            .slot_keycodes
            .iter()
            .flatten()
            .copied()
            .collect();
        codes.push(self.keymap.shift);
        codes.push(self.keymap.backspace);
        if let Some(altgr) = self.keymap.altgr {
            codes.push(altgr);
        }
        codes.sort_unstable();
        codes.dedup();
        codes
    }

    /// Plan the key events needed to type `text` in the active layout.
    pub fn plan_text(&self, text: &str) -> Result<Vec<PlannedKey>> {
        let group = read_group(&self.conn)?;
        self.plan_text_in(group, text)
    }

    /// Plan the key events needed to type `text` in an explicit layout group.
    pub fn plan_text_in(&self, group: usize, text: &str) -> Result<Vec<PlannedKey>> {
        let layout = self
            .layouts
            .get(group)
            .ok_or_else(|| PlatformError::new(format!("X11: unknown layout group {group}")))?;
        let altgr_layout = self.altgr_layouts.get(group).unwrap_or(layout);
        let caps_lock = self.modifiers.caps_lock;
        text.chars()
            .map(|c| {
                let (keycode, shift, altgr) =
                    if let Some((keycode, shift)) = self.keymap.lookup(layout, c) {
                        (keycode, shift, false)
                    } else if let Some((keycode, shift)) = self.keymap.lookup(altgr_layout, c) {
                        (keycode, shift, true)
                    } else {
                        return Err(PlatformError::new(format!(
                            "X11: character {c:?} is not reachable in layout `{}`",
                            layout.name
                        )));
                    };
                // Caps Lock inverts Shift by the key's base symbol, exactly
                // like the X server and `character_for_keycode`.
                let base_layout = if altgr { altgr_layout } else { layout };
                let base = self
                    .keymap
                    .keycode_to_slot
                    .get(&keycode)
                    .and_then(|slot| base_layout.keys.get(*slot))
                    .map(|key| key.unshifted)
                    .unwrap_or(NO_CHAR);
                let shift = caps_inverts_shift(shift, caps_lock, base);
                Ok(PlannedKey {
                    keycode,
                    shift,
                    altgr,
                })
            })
            .collect()
    }
}

impl KeyCapture for X11Platform {
    fn next_input(&mut self) -> Result<InputEvent> {
        loop {
            match self.next_event()? {
                X11Event::Key(raw) => return Ok(InputEvent::Key(self.translate(raw))),
                X11Event::Hotkey(id) => return Ok(InputEvent::Hotkey(id)),
                X11Event::IndicatorClicked => return Ok(InputEvent::IndicatorClicked),
                X11Event::IndicatorMoved(_, _) => continue,
                X11Event::IndicatorPinned(_) => continue,
                X11Event::LayoutChanged(_) => continue,
                X11Event::MouseButton(_) => continue,
            }
        }
    }
}

impl LayoutController for X11Platform {
    fn layouts(&self) -> Result<Vec<LayoutInfo>> {
        Ok(self.layout_infos.clone())
    }

    fn active_layout(&self) -> Result<LayoutInfo> {
        let group = read_group(&self.conn)?;
        self.layout_infos
            .get(group)
            .cloned()
            .ok_or_else(|| PlatformError::new(format!("X11: unknown layout group {group}")))
    }

    fn set_layout(&mut self, id: &str) -> Result<()> {
        let group: usize = id.parse().map_err(|_| {
            PlatformError::new(format!("X11: layout id `{id}` is not a group index"))
        })?;
        self.set_group(group)?;
        if self.refresh_group()? != group {
            return Err(PlatformError::new(format!(
                "X11: group switch to {group} was not confirmed"
            )));
        }
        Ok(())
    }
}

impl TextInjector for X11Platform {
    fn prepare_text(&mut self, text: &str) -> Result<()> {
        // Validate before the caller deletes anything: type_text would
        // otherwise fail in the middle of a replacement.
        let group = self.active_group()?;
        self.plan_text_in(group, text).map(|_| ())
    }

    fn type_text(&mut self, text: &str) -> Result<()> {
        let group = self.active_group()?;
        // Validate the whole string first so a failure happens before any
        // key is injected.
        let keys = self.plan_text_in(group, text)?;
        for (typed_count, key) in keys.iter().enumerate() {
            if let Err(error) = self.send_key(key.keycode, key.shift, key.altgr) {
                let _ = self.send_backspaces(typed_count);
                return Err(error);
            }
        }
        Ok(())
    }

    fn send_backspaces(&mut self, count: usize) -> Result<()> {
        // The caller only replaces after the input went idle, so the key that
        // ended the token is already in the field. Sleeping here would leave a
        // window in which the next user key can arrive and be deleted.
        for _ in 0..count {
            self.send_key(self.keymap.backspace, false, false)?;
        }
        Ok(())
    }

    fn move_caret_left(&mut self, count: usize) -> Result<()> {
        for _ in 0..count {
            self.send_key(self.keymap.left_arrow, false, false)?;
        }
        Ok(())
    }

    fn input_pending(&mut self) -> bool {
        if self.key_held() {
            return true;
        }
        // Peek into the connection buffer without losing events: pull them
        // into `buffered_events`, which `poll_event`/`next_event` serve first.
        loop {
            match self.conn.poll_for_event() {
                Ok(Some(event)) => {
                    let is_user_press = raw_key(&event, self.xtest_device)
                        .is_some_and(|raw| raw.pressed && !raw.synthetic);
                    self.buffered_events.push_back(event);
                    if is_user_press {
                        return true;
                    }
                }
                Ok(None) => return false,
                Err(_) => return true,
            }
        }
    }
}

impl Clipboard for X11Platform {
    fn get_text(&mut self) -> Result<Option<String>> {
        SystemClipboard::open()?.get_text()
    }

    fn set_text(&mut self, text: &str) -> Result<()> {
        SystemClipboard::open()?.set_text(text)
    }

    fn clear(&mut self) -> Result<()> {
        SystemClipboard::open()?.clear()
    }
}

impl AppContextProvider for X11Platform {
    fn foreground(&self) -> Result<AppContext> {
        let window = get_window_property(&self.conn, self.root, self.atoms.active_window)?
            .and_then(|value| first_window(&value))
            .unwrap_or(self.root);
        let pid = get_window_property(&self.conn, window, self.atoms.wm_pid)?
            .and_then(|value| first_cardinal(&value));
        let window_title = get_window_property(&self.conn, window, self.atoms.net_wm_name)?
            .map(|value| String::from_utf8_lossy(&value).into_owned())
            .or_else(|| {
                get_window_property(&self.conn, window, AtomEnum::WM_NAME.into())
                    .ok()
                    .flatten()
                    .map(|value| String::from_utf8_lossy(&value).into_owned())
            });

        let (executable, process_name) = match pid {
            Some(pid) => (
                fs::read_link(format!("/proc/{pid}/exe")).ok(),
                fs::read_to_string(format!("/proc/{pid}/comm"))
                    .ok()
                    .map(|name| name.trim().to_string()),
            ),
            None => (None, None),
        };

        Ok(AppContext {
            executable,
            process_name,
            process_id: pid,
            window_id: Some(u64::from(window)),
            window_title,
        })
    }
}

impl SecureInputProvider for X11Platform {
    fn is_secure(&self) -> Result<bool> {
        // X11 has no standard secure-input signal. Password fields are
        // handled by field heuristics in the application layer.
        Ok(false)
    }
}

fn raw_button(event: &Event) -> Option<RawButton> {
    match event {
        Event::XinputRawButtonPress(event) => Some(RawButton {
            button: event.detail as u8,
            pressed: true,
        }),
        Event::XinputRawButtonRelease(event) => Some(RawButton {
            button: event.detail as u8,
            pressed: false,
        }),
        _ => None,
    }
}

/// Best-effort key release used when a chord fails midway.
fn this_release(conn: &RustConnection, root: Window, keycode: Keycode) -> std::io::Result<()> {
    conn.xtest_fake_input(xproto::KEY_RELEASE_EVENT, keycode, 0, root, 0, 0, 0)
        .map(|_| ())
        .map_err(|error| std::io::Error::other(error.to_string()))
}

fn raw_key(event: &Event, xtest_device: Option<u16>) -> Option<RawKey> {
    let (keycode, pressed, source) = match event {
        Event::XinputRawKeyPress(event) => (event.detail as Keycode, true, event.sourceid),
        Event::XinputRawKeyRelease(event) => (event.detail as Keycode, false, event.sourceid),
        _ => return None,
    };
    Some(RawKey {
        keycode,
        pressed,
        // Without a known XTEST device every event is treated as synthetic.
        synthetic: xtest_device.is_none_or(|id| source == id),
    })
}

/// Device id of the XTEST virtual keyboard, when the server has one.
///
/// XTest-injected key events are attributed to it, while a physical
/// keyboard has its own device id, so the synthetic guard can tell them
/// apart.
fn find_xtest_keyboard(conn: &RustConnection) -> Option<u16> {
    let reply = conn
        .xinput_xi_query_device(xinput::Device::ALL)
        .ok()?
        .reply()
        .ok()?;
    reply
        .infos
        .iter()
        .find(|info| info.name == b"Virtual core XTEST keyboard")
        .map(|info| info.deviceid)
}

fn normalize_modifiers(mask: xproto::KeyButMask) -> u16 {
    u16::from(mask) & !(u16::from(xproto::KeyButMask::LOCK) | u16::from(xproto::KeyButMask::MOD2))
}

fn read_xkb_modifiers(conn: &RustConnection) -> Result<xproto::ModMask> {
    let reply = conn
        .xkb_get_state(XKB_CORE_KEYBOARD)
        .map_err(xerr)?
        .reply()
        .map_err(xerr)?;
    Ok(reply.locked_mods)
}

fn read_group(conn: &RustConnection) -> Result<usize> {
    let reply = conn
        .xkb_get_state(XKB_CORE_KEYBOARD)
        .map_err(xerr)?
        .reply()
        .map_err(xerr)?;
    Ok(u8::from(reply.group) as usize)
}

fn intern(conn: &RustConnection, name: &[u8]) -> Result<Atom> {
    Ok(conn
        .intern_atom(false, name)
        .map_err(xerr)?
        .reply()
        .map_err(xerr)?
        .atom)
}

fn get_window_property(
    conn: &RustConnection,
    window: Window,
    atom: Atom,
) -> Result<Option<Vec<u8>>> {
    let reply = conn
        .get_property(false, window, atom, AtomEnum::ANY, 0, u32::MAX)
        .map_err(xerr)?
        .reply()
        .map_err(xerr)?;
    if reply.format == 0 {
        Ok(None)
    } else {
        Ok(Some(reply.value))
    }
}

fn first_window(value: &[u8]) -> Option<Window> {
    let bytes: [u8; 4] = value.get(0..4)?.try_into().ok()?;
    Some(u32::from_ne_bytes(bytes))
}

fn first_cardinal(value: &[u8]) -> Option<u32> {
    let bytes: [u8; 4] = value.get(0..4)?.try_into().ok()?;
    Some(u32::from_ne_bytes(bytes))
}

fn default_group_layouts() -> (Vec<Layout>, Vec<LayoutInfo>, Vec<Layout>) {
    let layouts = vec![english_layout(), russian_layout()];
    let infos = layouts
        .iter()
        .enumerate()
        .map(|(index, layout)| LayoutInfo {
            id: index.to_string(),
            name: layout.name.clone(),
            language: Some(layout.language.clone()),
        })
        .collect();
    let altgr = layouts
        .iter()
        .map(|layout| {
            let mut altgr = layout.clone();
            altgr.id = format!("{}-altgr", layout.id);
            altgr.keys = vec![KeySlot::new(NO_CHAR, NO_CHAR); SLOT_KEYCODES.len()];
            altgr
        })
        .collect();
    (layouts, infos, altgr)
}

fn group_layouts(conn: &RustConnection) -> Result<(Vec<Layout>, Vec<LayoutInfo>, Vec<Layout>)> {
    // XWayland can deny XKB GetNames even when the rest of XKB works. Fall
    // back to the built-in pair instead of refusing to start.
    let reply = match conn
        .xkb_get_names(XKB_CORE_KEYBOARD, NameDetail::GROUP_NAMES)
        .map_err(xerr)
        .and_then(|cookie| cookie.reply().map_err(xerr))
    {
        Ok(reply) => reply,
        Err(_) => return Ok(default_group_layouts()),
    };
    let atoms = reply.value_list.groups.unwrap_or_default();
    let mut names = Vec::new();
    for (index, atom) in atoms.into_iter().enumerate() {
        let name = if atom == x11rb::NONE {
            format!("Group {index}")
        } else {
            let reply = conn
                .get_atom_name(atom)
                .map_err(xerr)?
                .reply()
                .map_err(xerr)?;
            String::from_utf8_lossy(&reply.name).into_owned()
        };
        names.push(name);
    }
    if names.is_empty() {
        return Ok(default_group_layouts());
    }
    // The XKB keymap is the source of truth for the characters each group
    // produces; the names only provide the language tag.
    let keys = xkb_group_keys(conn, names.len());
    let mut layouts = Vec::new();
    let mut altgr_layouts = Vec::new();
    let mut infos = Vec::new();
    for (index, name) in names.iter().enumerate() {
        let mut layout = layout_for_name(name, index);
        if let Some(Some(group_keys)) = keys.get(index) {
            layout.keys = group_keys.base.clone();
            layout.name = name.clone();
        }
        let mut altgr = layout.clone();
        altgr.id = format!("{}-altgr", layout.id);
        altgr.keys = vec![KeySlot::new(NO_CHAR, NO_CHAR); SLOT_KEYCODES.len()];
        if let Some(Some(group_keys)) = keys.get(index) {
            altgr.keys = group_keys.altgr.clone();
        }
        infos.push(LayoutInfo {
            id: index.to_string(),
            name: name.clone(),
            language: Some(layout.language.clone()),
        });
        layouts.push(layout);
        altgr_layouts.push(altgr);
    }
    Ok((layouts, infos, altgr_layouts))
}

/// Placeholder for a slot whose character is not available.
///
/// Used for dead keys and unconvertible keysyms; capture reports no character
/// and injection skips the slot.
const NO_CHAR: char = '\0';

/// Characters of one XKB group: the plain and the AltGr levels.
#[derive(Clone, Debug, PartialEq, Eq)]
struct GroupKeys {
    base: Vec<KeySlot>,
    altgr: Vec<KeySlot>,
}

/// Slot key maps for each XKB group, when the server keymap can be read.
///
/// A group is used only when enough of its slots convert to letters; groups
/// that are mostly dead keys or unconvertible keysyms keep the bundled layout.
fn xkb_group_keys(conn: &RustConnection, groups: usize) -> Vec<Option<GroupKeys>> {
    let min = conn.setup().min_keycode;
    let max = conn.setup().max_keycode;
    let reply = conn
        .xkb_get_map(
            XKB_CORE_KEYBOARD,
            xkb::MapPart::from(0u16),
            xkb::MapPart::KEY_SYMS,
            0,
            0,
            min,
            max - min + 1,
            0,
            0,
            0,
            0,
            xkb::VMod::from(0u16),
            0,
            0,
            0,
            0,
            0,
            0,
        )
        .map_err(xerr)
        .and_then(|cookie| cookie.reply().map_err(xerr));
    let Ok(reply) = reply else {
        return vec![None; groups];
    };
    let Some(syms) = reply.map.syms_rtrn else {
        return vec![None; groups];
    };
    group_keys_from_syms(&syms, min, groups)
}

/// Slot key maps per group from the XKB symbol maps, one per keycode.
fn group_keys_from_syms(
    syms: &[xkb::KeySymMap],
    min: Keycode,
    groups: usize,
) -> Vec<Option<GroupKeys>> {
    let mut result = Vec::with_capacity(groups);
    for group in 0..groups {
        let mut keys = Vec::with_capacity(SLOT_KEYCODES.len());
        let mut altgr = Vec::with_capacity(SLOT_KEYCODES.len());
        let mut letters = 0usize;
        for keycode in SLOT_KEYCODES {
            let (key, alternate) = syms
                .get((keycode - min) as usize)
                .map(|map| {
                    // Groups are padded to the widest key type, so each group
                    // starts at `group * width`; levels 0/1 are the plain and
                    // shifted characters, 2/3 the AltGr ones. A key may
                    // define fewer groups than the keyboard; XKB then wraps
                    // around, like the server does.
                    let width = (map.width as usize).max(1);
                    let key_groups = (map.syms.len() / width).max(1);
                    let base = (group % key_groups) * width;
                    let level = |offset: usize| {
                        map.syms
                            .get(base + offset)
                            .copied()
                            .and_then(keysym_char)
                            .unwrap_or(NO_CHAR)
                    };
                    let unshifted = level(0);
                    if unshifted.is_alphabetic() {
                        letters += 1;
                    }
                    (
                        KeySlot::new(unshifted, level(1)),
                        KeySlot::new(level(2), level(3)),
                    )
                })
                .unwrap_or((
                    KeySlot::new(NO_CHAR, NO_CHAR),
                    KeySlot::new(NO_CHAR, NO_CHAR),
                ));
            keys.push(key);
            altgr.push(alternate);
        }
        // Reject groups without enough real letters, keeping the bundled
        // layout for them.
        result
            .push((letters >= SLOT_KEYCODES.len() / 3).then_some(GroupKeys { base: keys, altgr }));
    }
    result
}

fn layout_for_name(name: &str, index: usize) -> Layout {
    let lower = name.to_lowercase();
    match language_for_name(&lower) {
        Some("uk") => ukrainian_layout(),
        Some("ru") => russian_layout(),
        Some("en") => english_layout(),
        Some(code) => {
            // No bundled key map for this language yet: report the language
            // so switching and the indicator work, with English keys as a
            // placeholder for injection.
            let mut layout = english_layout();
            layout.id = format!("group-{index}");
            layout.name = name.to_string();
            layout.language = code.to_string();
            layout
        }
        None => {
            let mut layout = if index == 1 {
                russian_layout()
            } else {
                english_layout()
            };
            layout.id = format!("group-{index}");
            layout.name = name.to_string();
            layout.language = "unknown".to_string();
            layout
        }
    }
}

/// ISO language code for a known XKB group name.
///
/// Group names are a language name with an optional variant in parentheses,
/// for example `German (no dead keys)`, or a bare layout code such as `us`.
fn language_for_name(lower: &str) -> Option<&'static str> {
    // English and native language names used by XKB symbols files.
    const NAMES: &[(&str, &str)] = &[
        ("english", "en"),
        ("англ", "en"),
        ("russian", "ru"),
        ("рус", "ru"),
        ("ukrainian", "uk"),
        ("укра", "uk"),
        ("german", "de"),
        ("deutsch", "de"),
        ("french", "fr"),
        ("français", "fr"),
        ("spanish", "es"),
        ("español", "es"),
        ("italian", "it"),
        ("italiano", "it"),
        ("portuguese", "pt"),
        ("português", "pt"),
        ("polish", "pl"),
        ("polski", "pl"),
        ("dutch", "nl"),
        ("nederlands", "nl"),
        ("turkish", "tr"),
        ("türkçe", "tr"),
        ("swedish", "sv"),
        ("svenska", "sv"),
        ("czech", "cs"),
        ("čeština", "cs"),
        ("romanian", "ro"),
        ("hungarian", "hu"),
        ("magyar", "hu"),
        ("finnish", "fi"),
        ("suomi", "fi"),
        ("danish", "da"),
        ("dansk", "da"),
        ("norwegian", "no"),
        ("norsk", "no"),
        ("greek", "el"),
        ("ελληνικά", "el"),
        ("hebrew", "he"),
        ("arabic", "ar"),
        ("japanese", "ja"),
        ("korean", "ko"),
        ("chinese", "zh"),
        ("belarusian", "be"),
        ("bulgarian", "bg"),
        ("serbian", "sr"),
        ("kazakh", "kk"),
        ("georgian", "ka"),
        ("armenian", "hy"),
    ];
    // Bare layout/country codes, including the ones whose code is not the
    // language code (`us` and `gb` are English, `ua` is Ukrainian).
    const CODES: &[(&str, &str)] = &[
        ("us", "en"),
        ("gb", "en"),
        ("ua", "uk"),
        ("de", "de"),
        ("at", "de"),
        ("fr", "fr"),
        ("es", "es"),
        ("it", "it"),
        ("pt", "pt"),
        ("br", "pt"),
        ("pl", "pl"),
        ("nl", "nl"),
        ("tr", "tr"),
        ("se", "sv"),
        ("cz", "cs"),
        ("ro", "ro"),
        ("hu", "hu"),
        ("fi", "fi"),
        ("dk", "da"),
        ("no", "no"),
        ("gr", "el"),
        ("il", "he"),
        ("jp", "ja"),
        ("kr", "ko"),
        ("cn", "zh"),
        ("by", "be"),
        ("bg", "bg"),
        ("rs", "sr"),
        ("kz", "kk"),
        ("ge", "ka"),
        ("am", "hy"),
        ("en", "en"),
        ("ru", "ru"),
        ("uk", "uk"),
    ];
    // Variant suffixes like "(no dead keys)" do not change the language.
    let base = lower.split('(').next().unwrap_or(lower).trim();
    let matches = |name: &str| base == name || base.starts_with(&format!("{name} "));
    if let Some((_, code)) = NAMES.iter().find(|(name, _)| matches(name)) {
        return Some(code);
    }
    CODES
        .iter()
        .find(|(code, _)| *code == base)
        .map(|(_, language)| *language)
}

/// Path to the executable of a process, if readable.
pub fn process_executable(pid: u32) -> Option<PathBuf> {
    fs::read_link(format!("/proc/{pid}/exe")).ok()
}

/// Whether Caps Lock inverts Shift for a key, as the X server does.
///
/// Only keys whose unshifted symbol is a letter are affected.
fn caps_inverts_shift(shift: bool, caps_lock: bool, unshifted: char) -> bool {
    if unshifted.is_alphabetic() {
        shift ^ caps_lock
    } else {
        shift
    }
}

/// Name of the indicator state, used for the window and AT-SPI.
fn indicator_name(text: &str, auto_switch: bool, secure: bool, russian: bool) -> String {
    let state = match (russian, auto_switch) {
        (true, true) => "автопереключение вкл",
        (true, false) => "автопереключение выкл",
        (false, true) => "auto-switch on",
        (false, false) => "auto-switch off",
    };
    let secure = match (russian, secure) {
        (true, true) => ", защищённый ввод",
        (false, true) => ", secure input",
        _ => "",
    };
    format!("Retype: {text} ({state}{secure})")
}

/// Spawn a background thread that keeps an `AppContext` snapshot of the
/// X11 foreground window fresh without ever touching a caller's input thread.
///
/// The thread owns its own X11 connection; if XWayland or the server stalls
/// (e.g. waking from suspend), only this background thread blocks on replies.
pub fn spawn_foreground_cache() -> std::sync::Arc<std::sync::Mutex<AppContext>> {
    let cache = std::sync::Arc::new(std::sync::Mutex::new(AppContext::default()));
    let writer = std::sync::Arc::clone(&cache);
    let _ = std::thread::Builder::new()
        .name("retype-x11-fg-cache".into())
        .spawn(move || loop {
            if let Ok((conn, screen)) = connect_x11() {
                let root = conn.setup().roots[screen].root;
                let intern = |name: &[u8]| -> Option<Atom> {
                    conn.intern_atom(false, name)
                        .ok()?
                        .reply()
                        .ok()
                        .map(|reply| reply.atom)
                };
                let (Some(active_atom), Some(pid_atom), Some(title_atom)) = (
                    intern(b"_NET_ACTIVE_WINDOW"),
                    intern(b"_NET_WM_PID"),
                    intern(b"_NET_WM_NAME"),
                ) else {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    continue;
                };
                'conn: loop {
                    let active_prop = match get_window_property(&conn, root, active_atom) {
                        Ok(prop) => prop,
                        Err(_) => break 'conn,
                    };
                    let window = active_prop
                        .and_then(|value| first_window(&value))
                        .unwrap_or(root);
                    let pid = get_window_property(&conn, window, pid_atom)
                        .ok()
                        .flatten()
                        .and_then(|value| first_cardinal(&value));
                    let window_title = get_window_property(&conn, window, title_atom)
                        .ok()
                        .flatten()
                        .map(|value| String::from_utf8_lossy(&value).into_owned())
                        .or_else(|| {
                            get_window_property(&conn, window, AtomEnum::WM_NAME.into())
                                .ok()
                                .flatten()
                                .map(|value| String::from_utf8_lossy(&value).into_owned())
                        });
                    let (executable, process_name) = match pid {
                        Some(pid) => (
                            std::fs::read_link(format!("/proc/{pid}/exe")).ok(),
                            std::fs::read_to_string(format!("/proc/{pid}/comm"))
                                .ok()
                                .map(|name| name.trim().to_string()),
                        ),
                        None => (None, None),
                    };
                    if let Ok(mut slot) = writer.lock() {
                        *slot = AppContext {
                            executable,
                            process_name,
                            process_id: pid,
                            window_id: Some(u64::from(window)),
                            window_title,
                        };
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        });
    cache
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn local_display_parser_accepts_only_local_unix_displays() {
        assert_eq!(local_display_index(":0"), Some((0, 0)));
        assert_eq!(local_display_index(":1.2"), Some((1, 2)));
        assert_eq!(local_display_index("unix:0"), Some((0, 0)));
        assert_eq!(local_display_index("localhost:0"), None);
        assert_eq!(local_display_index("bad"), None);
    }

    #[test]
    fn the_indicator_name_reports_layout_and_state() {
        assert_eq!(
            indicator_name("EN", true, false, false),
            "Retype: EN (auto-switch on)"
        );
        assert_eq!(
            indicator_name("RU", false, true, false),
            "Retype: RU (auto-switch off, secure input)"
        );
        assert_eq!(
            indicator_name("RU", true, true, true),
            "Retype: RU (автопереключение вкл, защищённый ввод)"
        );
    }

    #[test]
    fn session_summary_is_never_empty() {
        // Pure helper check; no X server needed.
        assert_eq!(layout_for_name("English (US)", 0).language, "en");
        assert_eq!(layout_for_name("Russian", 1).language, "ru");
        assert_eq!(layout_for_name("Ukrainian", 2).language, "uk");
        assert_eq!(layout_for_name("German (no dead keys)", 3).language, "de");
        assert_eq!(layout_for_name("French", 4).language, "fr");
        assert_eq!(layout_for_name("us", 5).language, "en");
        assert_eq!(layout_for_name("ua", 6).language, "uk");
        assert_eq!(layout_for_name("Klingon", 7).language, "unknown");
    }

    #[test]
    fn keysyms_convert_to_characters() {
        assert_eq!(keysym_char(0x61), Some('a'));
        assert_eq!(keysym_char(0xf6), Some('ö'));
        assert_eq!(keysym_char(0x20ac), Some('€'));
        assert_eq!(keysym_char(0x0100_0436), Some('ж'));
        // Legacy Cyrillic keysyms convert too.
        assert_eq!(keysym_char(0x06ca), Some('й'));
        // Dead keys are not plain characters.
        assert_eq!(keysym_char(0xfe52), None);
    }

    #[test]
    fn xkb_syms_build_group_layouts() {
        let en = english_layout();
        let min = 8u8;
        let mut maps = vec![xkb::KeySymMap::default(); 256 - min as usize];
        for (slot, keycode) in SLOT_KEYCODES.iter().enumerate() {
            let key = &en.keys[slot];
            maps[(*keycode - min) as usize] = xkb::KeySymMap {
                kt_index: [2, 2, 0, 0],
                group_info: 2,
                width: 4,
                syms: vec![
                    key.unshifted as Keysym,
                    key.shifted as Keysym,
                    0x1b3, // XK_lstroke
                    0x1a3, // XK_Lstroke
                    // A group of dead keys has no letters and is rejected.
                    0xfe52,
                    0xfe52,
                    0xfe52,
                    0xfe52,
                ],
            };
        }
        let groups = group_keys_from_syms(&maps, min, 2);
        let first = groups[0].as_ref().unwrap();
        assert_eq!(first.base, en.keys);
        assert_eq!(first.altgr[0], KeySlot::new('ł', 'Ł'));
        assert_eq!(groups[1], None);
    }

    #[test]
    fn canonical_slots_have_standard_keycodes() {
        let en = english_layout();
        assert_eq!(SLOT_KEYCODES.len(), en.keys.len());
        // Slot order is the physical order of the built-in layout strings.
        assert_eq!(en.keys[0].unshifted, '`');
        assert_eq!(SLOT_KEYCODES[0], 49);
        assert_eq!(en.keys[1].unshifted, '1');
        assert_eq!(SLOT_KEYCODES[1], 10);
        let q = en.keys.iter().position(|k| k.unshifted == 'q').unwrap();
        assert_eq!(SLOT_KEYCODES[q], 24);
        let z = en.keys.iter().position(|k| k.unshifted == 'z').unwrap();
        assert_eq!(SLOT_KEYCODES[z], 52);
        // Every keycode is unique.
        let unique: std::collections::HashSet<_> = SLOT_KEYCODES.iter().collect();
        assert_eq!(unique.len(), SLOT_KEYCODES.len());
    }

    #[test]
    fn caps_lock_inverts_shift_only_for_letter_keys() {
        // A letter key: Caps Lock swaps the shift level.
        assert!(!caps_inverts_shift(true, true, 'a'));
        assert!(caps_inverts_shift(false, true, 'a'));
        // A digit key: Caps Lock changes nothing.
        assert!(caps_inverts_shift(true, true, '1'));
        assert!(!caps_inverts_shift(false, true, '1'));
        // Without Caps Lock the shift level is kept.
        assert!(caps_inverts_shift(true, false, 'a'));
    }

    #[test]
    #[ignore = "requires a running X server"]
    fn live_layout_and_keymap() {
        let platform = X11Platform::connect().expect("X server");
        let layouts = platform.layouts().unwrap();
        assert!(!layouts.is_empty());
        let active = platform.active_layout().unwrap();
        assert!(!active.name.is_empty());
        assert!(platform.keymap.shift != 0);
        assert!(platform.keymap.backspace != 0);
        assert!(platform.keymap.slot_keycodes.iter().all(Option::is_some));
        for layout in &platform.layouts {
            assert_eq!(layout.keys.len(), SLOT_KEYCODES.len(), "{}", layout.name);
            if layout.name == "Russian" {
                assert_eq!(layout.keys, russian_layout().keys);
            }
        }
        if platform.layouts[0].name.contains("English") {
            assert_eq!(platform.layouts[0].keys, english_layout().keys);
        }
        if platform.layouts[0].name.contains("German") {
            // Independently derived from the XKB de(nodeadkeys) symbols.
            let german = Layout::from_key_strings(
                "de",
                "German",
                "de",
                "^1234567890ß´qwertzuiopü+#asdfghjklöäyxcvbnm,.-",
                "°!\"§$%&/()=?`QWERTZUIOPÜ*'ASDFGHJKLÖÄYXCVBNM;:_",
            );
            assert_eq!(platform.layouts[0].keys, german.keys);
            // AltGr selects the level-3 characters.
            assert_eq!(
                platform.character_for_keycode(24, false, false, true, 0),
                Some('@')
            );
            assert_eq!(
                platform.character_for_keycode(26, false, false, true, 0),
                Some('€')
            );
            let planned = platform.plan_text_in(0, "@").unwrap();
            assert_eq!(
                planned,
                vec![PlannedKey {
                    keycode: 24,
                    shift: false,
                    altgr: true,
                }]
            );
        }

        // Caps Lock inverts Shift for letters, in capture and in planning.
        let layout = platform.layouts[0].clone();
        let (a_code, _) = platform.keymap.lookup(&layout, 'a').unwrap();
        assert_eq!(
            platform.keymap.char_for(a_code, &layout, false, false),
            Some('a')
        );
        assert_eq!(
            platform.keymap.char_for(a_code, &layout, false, true),
            Some('A')
        );
        assert_eq!(
            platform.keymap.char_for(a_code, &layout, true, true),
            Some('a')
        );
        let mut platform = platform;
        platform.modifiers.caps_lock = true;
        let planned = platform.plan_text_in(0, "A").unwrap();
        assert!(!planned[0].shift, "caps lock should invert shift");
        platform.modifiers.caps_lock = false;
        let planned = platform.plan_text_in(0, "A").unwrap();
        assert!(planned[0].shift);
    }

    #[test]
    #[ignore = "requires a running X server"]
    fn live_button_events_are_reported() {
        use std::time::{Duration, Instant};

        let mut platform = X11Platform::connect().expect("X server");
        platform.select_raw_keys().unwrap();
        for event_type in [xproto::BUTTON_PRESS_EVENT, xproto::BUTTON_RELEASE_EVENT] {
            platform
                .conn
                .xtest_fake_input(event_type, 1, 0, platform.root, 0, 0, 0)
                .unwrap();
        }
        platform.conn.flush().unwrap();

        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && seen.is_empty() {
            while let Ok(Some(event)) = platform.poll_event() {
                if let X11Event::MouseButton(button) = event {
                    seen.push(button);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            seen.first(),
            Some(&RawButton {
                button: 1,
                pressed: true
            })
        );
    }

    #[test]
    #[ignore = "requires a running X server"]
    fn live_pause_and_function_chords_are_grabbed() {
        use std::time::{Duration, Instant};

        let mut platform = X11Platform::connect().expect("X server");
        for (id, key, shift) in [
            ("convert-last-word", HotkeyKey::Pause, false),
            ("convert-selection", HotkeyKey::Pause, true),
            ("function", HotkeyKey::Function(9), false),
        ] {
            platform
                .register_hotkey_chord(id, key, false, false, shift, false)
                .unwrap_or_else(|error| panic!("{id}: {error}"));
        }
        platform.conn.flush().unwrap();

        for (keysym, expected) in [(XK_PAUSE, "convert-last-word"), (XK_F1 + 8, "function")] {
            let keycode = platform
                .keymap
                .keycode_for_keysym(keysym)
                .unwrap_or_else(|| panic!("no keycode for keysym 0x{keysym:x}"));
            platform.fake_key(keycode, true).unwrap();
            platform.fake_key(keycode, false).unwrap();
            // Injection is batched now: flush before polling for the event.
            platform.conn.flush().unwrap();

            let deadline = Instant::now() + Duration::from_secs(2);
            let mut fired = None;
            while Instant::now() < deadline && fired.is_none() {
                if let Some(X11Event::Hotkey(id)) = platform.poll_event().unwrap() {
                    fired = Some(id);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(fired.as_deref(), Some(expected));
        }
    }

    #[test]
    #[ignore = "requires a running X server"]
    fn live_injection_is_captured_as_raw_key_events() {
        use std::time::{Duration, Instant};

        let mut platform = X11Platform::connect().expect("X server");
        assert!(
            platform.xtest_device.is_some(),
            "the XTEST virtual keyboard should be identifiable"
        );
        platform.select_raw_keys().unwrap();
        platform.conn.flush().unwrap();

        let layout = platform.layouts[platform.group].clone();
        let (a_code, _) = platform.keymap.lookup(&layout, 'a').unwrap();
        let (b_code, _) = platform.keymap.lookup(&layout, 'b').unwrap();

        platform.type_text("ab").unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut pressed = Vec::new();
        while Instant::now() < deadline && pressed.len() < 2 {
            if let Some(raw) = platform.poll_raw_key().unwrap() {
                if raw.pressed {
                    assert!(raw.synthetic, "XTest injection should be marked synthetic");
                    pressed.push(raw.keycode);
                }
            } else {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        if pressed.is_empty()
            && crate::session::SessionInfo::detect().display_server
                == crate::session::DisplayServer::Wayland
        {
            eprintln!("XWayland did not deliver injected events; skipping delivery assertion");
            return;
        }
        assert_eq!(pressed, vec![a_code, b_code]);
    }

    #[test]
    #[ignore = "requires a running X server"]
    fn live_group_change_is_reported() {
        use std::time::{Duration, Instant};

        let mut platform = X11Platform::connect().expect("X server");
        platform.select_raw_keys().unwrap();
        if platform.layouts.len() < 2 {
            return;
        }
        let original = platform.group;
        let target = (original + 1) % platform.layouts.len();
        platform.set_group(target).unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut observed = false;
        while Instant::now() < deadline {
            match platform.poll_event().unwrap() {
                Some(X11Event::LayoutChanged(group)) if group == target => {
                    observed = true;
                    break;
                }
                Some(_) => continue,
                None => std::thread::sleep(Duration::from_millis(2)),
            }
        }
        platform.set_group(original).unwrap();
        assert!(observed, "no layout change event for group {target}");
    }

    #[test]
    #[ignore = "requires a running X server"]
    fn live_caps_lock_and_left_right_shift_are_tracked() {
        use std::time::{Duration, Instant};

        let mut platform = X11Platform::connect().expect("X server");
        platform.select_raw_keys().unwrap();
        assert!(
            !platform.modifiers.caps_lock,
            "expected Caps Lock off at start"
        );

        let caps_kc = platform
            .keymap
            .modifiers
            .iter()
            .find_map(|(kc, m)| (*m == Modifier::CapsLock).then_some(*kc))
            .unwrap_or(66);
        let pump_for = |platform: &mut X11Platform, until: &dyn Fn(&X11Platform) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline && !until(platform) {
                match platform.poll_event().unwrap() {
                    Some(X11Event::Key(raw)) => {
                        platform.translate(raw);
                    }
                    Some(_) | None => std::thread::sleep(Duration::from_millis(2)),
                }
            }
        };

        platform.fake_key(caps_kc, true).unwrap();
        platform.fake_key(caps_kc, false).unwrap();
        platform.conn.flush().unwrap();
        pump_for(&mut platform, &|p| p.modifiers.caps_lock);
        assert!(
            platform.modifiers.caps_lock,
            "Caps Lock press was not observed"
        );

        // Verify translate() sees the inverted case on a letter key.
        let letter_kc = platform
            .keymap
            .lookup(&english_layout(), 'a')
            .map(|(kc, _)| kc);
        if let Some(kc) = letter_kc {
            let translated = platform.translate(RawKey {
                keycode: kc,
                pressed: true,
                synthetic: false,
            });
            assert_eq!(translated.key, Key::Char('A'));
        }

        platform.fake_key(caps_kc, true).unwrap();
        platform.fake_key(caps_kc, false).unwrap();
        platform.conn.flush().unwrap();
        pump_for(&mut platform, &|p| !p.modifiers.caps_lock);
        assert!(
            !platform.modifiers.caps_lock,
            "Caps Lock release toggle was missed"
        );

        // Two shifts: releasing only one must keep Shift active.
        let left = platform.keymap.shift_left.unwrap_or(50);
        let right = platform.keymap.shift_right.unwrap_or(62);
        platform.fake_key(left, true).unwrap();
        platform.fake_key(right, true).unwrap();
        platform.fake_key(left, false).unwrap();
        platform.fake_key(right, false).unwrap();
        platform.conn.flush().unwrap();
        let mut seen_left_release = false;
        let mut after_left_release = true;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Ok(Some(X11Event::Key(raw))) = platform.poll_event() {
                if raw.keycode == left || raw.keycode == right {
                    let event = platform.translate(raw);
                    if raw.keycode == left && !raw.pressed {
                        seen_left_release = true;
                        after_left_release = event.shift;
                    }
                }
            } else {
                std::thread::sleep(Duration::from_millis(2));
            }
            if seen_left_release {
                break;
            }
        }
        assert!(seen_left_release);
        assert!(
            after_left_release,
            "releasing one Shift cleared the other Shift"
        );
    }
}
