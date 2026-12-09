//! Privileged evdev capture and uinput injection.
//!
//! This backend bypasses the Wayland compositor: it reads physical keyboards
//! and emits through a virtual keyboard. That is why it requires explicit
//! device access and why it can see everything, including passwords.

use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, AttributeSetRef, EventType, InputEvent, KeyCode};
use retype_platform::{
    AppContext, AppContextProvider, InputEvent as PlatformInputEvent, Key, KeyCapture, KeyEvent,
    LayoutController, LayoutInfo, Modifier, PasteShortcut, PlatformError, Result,
    SecureInputProvider, TextInjector,
};

use crate::access::InputAccess;
use crate::keymap::WaylandKeymap;
use crate::modifiers::{ModifierState, TrackedKey};

pub const VIRTUAL_DEVICE_NAME: &str = "Retype virtual keyboard";

// linux/input-event-codes.h
const KEY_ESC: u16 = 1;
const KEY_BACKSPACE: u16 = 14;
const KEY_TAB: u16 = 15;
const KEY_ENTER: u16 = 28;
const KEY_SPACE: u16 = 57;
const KEY_LEFT: u16 = 105;
const KEY_RIGHT: u16 = 106;
const KEY_UP: u16 = 103;
const KEY_DOWN: u16 = 108;

/// A key event as delivered by evdev.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawKey {
    pub keycode: u16,
    pub value: i32,
}

/// Privileged Wayland input backend.
pub struct WaylandInput {
    receiver: Receiver<RawKey>,
    virtual_keyboard: VirtualDevice,
    keymap: WaylandKeymap,
    modifiers: ModifierState,
    group: usize,
    events_since_group: usize,
    pending_text: Option<String>,
    previous_clipboard: Option<String>,
    paste_shortcut: PasteShortcut,
}

impl WaylandInput {
    /// Open keyboards and the virtual keyboard.
    ///
    /// Fails with actionable guidance when device access has not been
    /// granted.
    pub fn open() -> Result<Self> {
        let access = InputAccess::detect();
        access
            .require()
            .map_err(|error| PlatformError::new(error.message))?;

        let keymap = WaylandKeymap::connect()?;
        let group = keymap.group()?;
        let (sender, receiver) = mpsc::channel();

        let mut keyboards = 0usize;
        for (path, device) in evdev::enumerate() {
            if device.name() == Some(VIRTUAL_DEVICE_NAME) {
                continue;
            }
            let Some(keys) = device.supported_keys() else {
                continue;
            };
            if !is_keyboard(keys) {
                continue;
            }
            keyboards += 1;
            let sender = sender.clone();
            let mut device = device;
            thread::Builder::new()
                .name(format!("retype-evdev-{}", path.display()))
                .spawn(move || loop {
                    let Ok(events) = device.fetch_events() else {
                        return;
                    };
                    for event in events {
                        if event.event_type() != EventType::KEY {
                            continue;
                        }
                        let key = RawKey {
                            keycode: event.code(),
                            value: event.value(),
                        };
                        if sender.send(key).is_err() {
                            return;
                        }
                    }
                })
                .map_err(|error| PlatformError::new(error.to_string()))?;
        }
        if keyboards == 0 {
            return Err(PlatformError::new(
                "Wayland input: no readable keyboard devices",
            ));
        }

        Ok(Self {
            receiver,
            virtual_keyboard: create_virtual_keyboard()?,
            keymap,
            modifiers: ModifierState::default(),
            group,
            events_since_group: 0,
            pending_text: None,
            previous_clipboard: None,
            paste_shortcut: PasteShortcut::CtrlV,
        })
    }

    /// Block until the next translated key event.
    pub fn next_key(&mut self) -> Result<KeyEvent> {
        loop {
            let raw = self
                .receiver
                .recv()
                .map_err(|_| PlatformError::new("Wayland input: capture stopped"))?;

            self.events_since_group += 1;
            if self.events_since_group >= 32 {
                self.events_since_group = 0;
                if let Ok(group) = self.keymap.group() {
                    self.group = group;
                }
            }

            let pressed = raw.value == 1;
            if let Some(tracked) = self.modifiers.update(raw.keycode, pressed) {
                if tracked == TrackedKey::CapsLock || !pressed {
                    continue;
                }
                let modifier = match tracked {
                    TrackedKey::Shift => Modifier::Shift,
                    TrackedKey::Ctrl => Modifier::Ctrl,
                    TrackedKey::Alt => Modifier::Alt,
                    TrackedKey::Meta => Modifier::Meta,
                    TrackedKey::CapsLock => unreachable!(),
                };
                return Ok(self.event(Key::Modifier(modifier), true));
            }

            // Only key presses matter to the agent; releases update modifiers.
            if !pressed {
                continue;
            }

            let key = match raw.keycode {
                KEY_BACKSPACE => Key::Backspace,
                KEY_TAB => Key::Tab,
                KEY_ENTER => Key::Enter,
                KEY_SPACE => Key::Space,
                KEY_ESC => Key::Escape,
                KEY_LEFT => Key::ArrowLeft,
                KEY_RIGHT => Key::ArrowRight,
                KEY_UP => Key::ArrowUp,
                KEY_DOWN => Key::ArrowDown,
                _ => match self.keymap.char_for(
                    raw.keycode,
                    self.modifiers.shift,
                    self.modifiers.caps_lock,
                    self.group,
                ) {
                    Some(c) => Key::Char(c),
                    None => Key::Other,
                },
            };
            return Ok(self.event(key, true));
        }
    }

    fn event(&self, key: Key, pressed: bool) -> KeyEvent {
        KeyEvent {
            key,
            pressed,
            ctrl: self.modifiers.ctrl,
            alt: self.modifiers.alt,
            shift: self.modifiers.shift,
            meta: self.modifiers.meta,
        }
    }

    /// Put text into the clipboard and remember the previous contents.
    ///
    /// Called before any text is deleted, so a clipboard failure cannot
    /// destroy the typed word.
    pub fn stage_text(&mut self, text: &str) -> Result<()> {
        let mut clipboard = arboard::Clipboard::new()
            .map_err(|error| PlatformError::new(format!("clipboard: {error}")))?;
        self.previous_clipboard = clipboard.get_text().ok();
        clipboard
            .set_text(text.to_string())
            .map_err(|error| PlatformError::new(format!("clipboard: {error}")))?;
        self.pending_text = Some(text.to_string());
        Ok(())
    }

    /// Select the paste chord. Terminals often need `ctrl-shift-v`.
    pub fn set_paste_shortcut(&mut self, shortcut: PasteShortcut) {
        self.paste_shortcut = shortcut;
    }

    /// Paste text through the clipboard and a synthetic paste chord.
    pub fn paste_text(&mut self, text: &str) -> Result<()> {
        if self.pending_text.as_deref() != Some(text) {
            self.stage_text(text)?;
        }

        // Short delays make the chord reliable in toolkits that process
        // press/release events asynchronously.
        match self.paste_shortcut {
            PasteShortcut::CtrlV => {
                self.chord(&[KeyCode::KEY_LEFTCTRL], KeyCode::KEY_V)?;
            }
            PasteShortcut::CtrlShiftV => {
                self.chord(
                    &[KeyCode::KEY_LEFTCTRL, KeyCode::KEY_LEFTSHIFT],
                    KeyCode::KEY_V,
                )?;
            }
            PasteShortcut::ShiftInsert => {
                self.chord(&[KeyCode::KEY_LEFTSHIFT], KeyCode::KEY_INSERT)?;
            }
        }

        self.pending_text = None;
        if let Some(previous) = self.previous_clipboard.take() {
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(1500));
                if let Ok(mut clipboard) = arboard::Clipboard::new() {
                    let _ = clipboard.set_text(previous);
                }
            });
        }
        Ok(())
    }

    fn chord(&mut self, modifiers: &[KeyCode], key: KeyCode) -> Result<()> {
        for modifier in modifiers {
            self.key(*modifier, 1)?;
            thread::sleep(Duration::from_millis(5));
        }
        self.key(key, 1)?;
        thread::sleep(Duration::from_millis(10));
        self.key(key, 0)?;
        for modifier in modifiers.iter().rev() {
            thread::sleep(Duration::from_millis(5));
            self.key(*modifier, 0)?;
        }
        Ok(())
    }

    fn tap(&mut self, code: KeyCode) -> Result<()> {
        self.key(code, 1)?;
        self.key(code, 0)
    }

    fn key(&mut self, code: KeyCode, value: i32) -> Result<()> {
        let event = InputEvent::new(EventType::KEY.0, code.code(), value);
        self.virtual_keyboard
            .emit(&[event])
            .map_err(|error| PlatformError::new(format!("uinput: {error}")))
    }
}

impl KeyCapture for WaylandInput {
    fn next_input(&mut self) -> Result<PlatformInputEvent> {
        self.next_key().map(PlatformInputEvent::Key)
    }
}

impl LayoutController for WaylandInput {
    fn layouts(&self) -> Result<Vec<LayoutInfo>> {
        self.keymap.x11().layouts()
    }

    fn active_layout(&self) -> Result<LayoutInfo> {
        self.keymap.x11().active_layout()
    }

    fn set_layout(&mut self, id: &str) -> Result<()> {
        // The compositor owns the layout. We paste converted text instead of
        // changing it, but we still validate the requested id.
        if self.layouts()?.iter().any(|layout| layout.id == id) {
            Ok(())
        } else {
            Err(PlatformError::new(format!("unknown layout `{id}`")))
        }
    }
}

impl TextInjector for WaylandInput {
    fn prepare_text(&mut self, text: &str) -> Result<()> {
        self.stage_text(text)
    }

    fn type_text(&mut self, text: &str) -> Result<()> {
        self.paste_text(text)
    }

    fn send_backspaces(&mut self, count: usize) -> Result<()> {
        for _ in 0..count {
            self.tap(KeyCode::KEY_BACKSPACE)?;
        }
        Ok(())
    }
}

impl AppContextProvider for WaylandInput {
    fn foreground(&self) -> Result<AppContext> {
        // Best effort: the XWayland foreground window. Native Wayland windows
        // are not visible here.
        self.keymap.x11().foreground()
    }
}

impl SecureInputProvider for WaylandInput {
    fn is_secure(&self) -> Result<bool> {
        // AT-SPI secure-input monitoring lives in the application layer.
        Ok(false)
    }
}

/// A device is treated as a keyboard when it can produce ordinary text.
pub fn is_keyboard(keys: &AttributeSetRef<KeyCode>) -> bool {
    keys.contains(KeyCode::KEY_A)
        && keys.contains(KeyCode::KEY_Z)
        && keys.contains(KeyCode::KEY_SPACE)
        && keys.contains(KeyCode::KEY_ENTER)
}

fn create_virtual_keyboard() -> Result<VirtualDevice> {
    let mut keys = AttributeSet::<KeyCode>::new();
    for code in [
        KeyCode::KEY_BACKSPACE,
        KeyCode::KEY_LEFTCTRL,
        KeyCode::KEY_LEFTSHIFT,
        KeyCode::KEY_V,
        KeyCode::KEY_INSERT,
    ] {
        keys.insert(code);
    }
    VirtualDevice::builder()
        .and_then(|builder| builder.name(VIRTUAL_DEVICE_NAME).with_keys(&keys)?.build())
        .map_err(|error| PlatformError::new(format!("uinput: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_detection_requires_text_keys() {
        let mut keys = AttributeSet::<KeyCode>::new();
        keys.insert(KeyCode::KEY_A);
        keys.insert(KeyCode::KEY_Z);
        keys.insert(KeyCode::KEY_SPACE);
        assert!(!is_keyboard(&keys));
        keys.insert(KeyCode::KEY_ENTER);
        assert!(is_keyboard(&keys));
    }

    #[test]
    #[ignore = "requires a graphical clipboard"]
    fn clipboard_round_trip() {
        let mut clipboard = arboard::Clipboard::new().unwrap();
        let previous = clipboard.get_text().ok();
        clipboard
            .set_text("retype-clipboard-test".to_string())
            .unwrap();
        assert_eq!(clipboard.get_text().unwrap(), "retype-clipboard-test");
        match previous {
            Some(previous) => clipboard.set_text(previous).unwrap(),
            None => clipboard.clear().unwrap(),
        }
    }

    #[test]
    fn open_fails_cleanly_without_access() {
        if InputAccess::detect().is_ready() {
            return;
        }
        let Err(error) = WaylandInput::open() else {
            return;
        };
        assert!(error.to_string().contains("input-access request"));
    }
}
