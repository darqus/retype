//! Bridges evdev key codes to the X11 keymap.
//!
//! Under XWayland the compositor still exposes the keymap through X11, so the
//! privileged backend reuses it instead of duplicating XKB parsing. evdev key
//! codes are X11 key codes minus 8.

use retype_linux::{PlannedKey, X11Platform};
use retype_platform::{PlatformError, Result};

/// X11 key codes start 8 above evdev key codes.
pub const X11_KEYCODE_OFFSET: u16 = 8;

/// A key to emit through uinput.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EvdevKey {
    /// evdev key code.
    pub keycode: u16,
    /// Whether Shift must be held.
    pub shift: bool,
    /// Whether AltGr must be held.
    pub altgr: bool,
}

/// Keymap view for the Wayland backend.
#[derive(Debug)]
pub struct WaylandKeymap {
    x11: X11Platform,
}

impl WaylandKeymap {
    /// Connect to XWayland's keymap.
    pub fn connect() -> Result<Self> {
        Ok(Self {
            x11: X11Platform::connect()?,
        })
    }

    /// The underlying X11 platform.
    pub fn x11(&self) -> &X11Platform {
        &self.x11
    }

    /// The X11 platform, for changing the XWayland group.
    pub fn x11_mut(&mut self) -> &mut X11Platform {
        &mut self.x11
    }

    /// Current XKB group index.
    pub fn group(&self) -> Result<usize> {
        self.x11.active_group()
    }

    /// Character for an evdev key code, given modifier state and group.
    pub fn char_for(
        &self,
        evdev_keycode: u16,
        shift: bool,
        caps_lock: bool,
        altgr: bool,
        group: usize,
    ) -> Option<char> {
        let x11 = x11_keycode(evdev_keycode)?;
        self.x11
            .character_for_keycode(x11, shift, caps_lock, altgr, group)
    }

    /// Whether an evdev key code is the layout's AltGr key.
    pub fn is_altgr(&self, evdev_keycode: u16) -> bool {
        self.x11
            .altgr_keycode()
            .and_then(|keycode| u16::from(keycode).checked_sub(X11_KEYCODE_OFFSET))
            == Some(evdev_keycode)
    }

    /// Plan the evdev keys needed to type `text` in the active layout.
    pub fn plan_text(&self, text: &str) -> Result<Vec<EvdevKey>> {
        self.x11
            .plan_text(text)?
            .into_iter()
            .map(evdev_key)
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| PlatformError::new("X11: key code below the evdev offset"))
    }

    /// Plan the evdev keys needed to type `text` in an explicit layout group.
    pub fn plan_text_in(&self, group: usize, text: &str) -> Result<Vec<EvdevKey>> {
        self.x11
            .plan_text_in(group, text)?
            .into_iter()
            .map(evdev_key)
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| PlatformError::new("X11: key code below the evdev offset"))
    }
}

fn x11_keycode(evdev_keycode: u16) -> Option<u8> {
    u8::try_from(evdev_keycode.checked_add(X11_KEYCODE_OFFSET)?).ok()
}

fn evdev_key(key: PlannedKey) -> Option<EvdevKey> {
    let keycode = key.keycode.checked_sub(X11_KEYCODE_OFFSET as u8)?;
    Some(EvdevKey {
        keycode: u16::from(keycode),
        shift: key.shift,
        altgr: key.altgr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_evdev_to_x11() {
        assert_eq!(x11_keycode(30), Some(38)); // KEY_A
        assert_eq!(x11_keycode(0), Some(8));
        assert_eq!(x11_keycode(255), None); // 263 does not fit u8
    }

    #[test]
    fn planned_key_round_trips() {
        let planned = PlannedKey {
            keycode: 38,
            shift: true,
            altgr: false,
        };
        assert_eq!(
            evdev_key(planned),
            Some(EvdevKey {
                keycode: 30,
                shift: true,
                altgr: false,
            })
        );
    }

    #[test]
    fn planned_key_below_offset_is_rejected() {
        assert_eq!(
            evdev_key(PlannedKey {
                keycode: 7,
                shift: false,
                altgr: false,
            }),
            None
        );
    }
}
