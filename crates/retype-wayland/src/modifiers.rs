//! Modifier and Caps Lock tracking from evdev key codes.

/// A key that changes modifier state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackedKey {
    /// Shift.
    Shift,
    /// Control.
    Ctrl,
    /// Alt.
    Alt,
    /// Super/Windows/Command.
    Meta,
    /// AltGr (level 3), when the layout maps Right Alt to it.
    AltGr,
    /// Caps Lock.
    CapsLock,
}

/// Current modifier state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModifierState {
    /// Shift is held or latched.
    pub shift: bool,
    /// Control is held.
    pub ctrl: bool,
    /// Alt is held.
    pub alt: bool,
    /// AltGr (level 3) is held.
    pub altgr: bool,
    /// Super is held.
    pub meta: bool,
    /// Caps Lock is on.
    pub caps_lock: bool,
    /// Physical modifier keys currently held, one bit each.
    held: u8,
}

/// Bits for the physical modifier keys.
const SHIFT_LEFT_BIT: u8 = 1 << 0;
const SHIFT_RIGHT_BIT: u8 = 1 << 1;
const CTRL_LEFT_BIT: u8 = 1 << 2;
const CTRL_RIGHT_BIT: u8 = 1 << 3;
const ALT_LEFT_BIT: u8 = 1 << 4;
const ALT_RIGHT_BIT: u8 = 1 << 5;
const META_LEFT_BIT: u8 = 1 << 6;
const META_RIGHT_BIT: u8 = 1 << 7;
const SHIFT_MASK: u8 = SHIFT_LEFT_BIT | SHIFT_RIGHT_BIT;
const CTRL_MASK: u8 = CTRL_LEFT_BIT | CTRL_RIGHT_BIT;
const ALT_MASK: u8 = ALT_LEFT_BIT | ALT_RIGHT_BIT;
const META_MASK: u8 = META_LEFT_BIT | META_RIGHT_BIT;

// linux/input-event-codes.h
const KEY_LEFTSHIFT: u16 = 42;
const KEY_RIGHTSHIFT: u16 = 54;
const KEY_LEFTCTRL: u16 = 29;
const KEY_RIGHTCTRL: u16 = 97;
const KEY_LEFTALT: u16 = 56;
const KEY_RIGHTALT: u16 = 100;
const KEY_LEFTMETA: u16 = 125;
const KEY_RIGHTMETA: u16 = 126;
const KEY_CAPSLOCK: u16 = 58;

/// Bit of one physical modifier key.
fn key_bit(keycode: u16) -> Option<u8> {
    Some(match keycode {
        KEY_LEFTSHIFT => SHIFT_LEFT_BIT,
        KEY_RIGHTSHIFT => SHIFT_RIGHT_BIT,
        KEY_LEFTCTRL => CTRL_LEFT_BIT,
        KEY_RIGHTCTRL => CTRL_RIGHT_BIT,
        KEY_LEFTALT => ALT_LEFT_BIT,
        KEY_RIGHTALT => ALT_RIGHT_BIT,
        KEY_LEFTMETA => META_LEFT_BIT,
        KEY_RIGHTMETA => META_RIGHT_BIT,
        _ => return None,
    })
}

impl ModifierState {
    /// Modifier a key code controls, if any.
    pub fn tracked(keycode: u16) -> Option<TrackedKey> {
        match keycode {
            KEY_LEFTSHIFT | KEY_RIGHTSHIFT => Some(TrackedKey::Shift),
            KEY_LEFTCTRL | KEY_RIGHTCTRL => Some(TrackedKey::Ctrl),
            KEY_LEFTALT | KEY_RIGHTALT => Some(TrackedKey::Alt),
            KEY_LEFTMETA | KEY_RIGHTMETA => Some(TrackedKey::Meta),
            KEY_CAPSLOCK => Some(TrackedKey::CapsLock),
            _ => None,
        }
    }

    /// True while any non-lock modifier is held.
    pub fn any(&self) -> bool {
        self.shift || self.ctrl || self.alt || self.meta || self.altgr
    }

    /// Update state from a key event. Returns the tracked key, if any.
    ///
    /// Caps Lock toggles on press only; the other modifiers follow press and
    /// release.
    pub fn update(&mut self, keycode: u16, pressed: bool) -> Option<TrackedKey> {
        let key = Self::tracked(keycode)?;
        if key == TrackedKey::CapsLock {
            if pressed {
                self.caps_lock = !self.caps_lock;
            }
            return Some(key);
        }
        let Some(bit) = key_bit(keycode) else {
            return Some(key);
        };
        // Both Shift keys (or both Ctrl keys) can be held at once, so the
        // state follows the set of held physical keys, not the last event.
        if pressed {
            self.held |= bit;
        } else {
            self.held &= !bit;
        }
        self.shift = self.held & SHIFT_MASK != 0;
        self.ctrl = self.held & CTRL_MASK != 0;
        self.alt = self.held & ALT_MASK != 0;
        self.meta = self.held & META_MASK != 0;
        Some(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_press_and_release() {
        let mut state = ModifierState::default();
        assert_eq!(state.update(KEY_LEFTSHIFT, true), Some(TrackedKey::Shift));
        assert!(state.shift);
        state.update(KEY_LEFTSHIFT, false);
        assert!(!state.shift);
    }

    #[test]
    fn releasing_one_shift_key_keeps_the_other() {
        let mut state = ModifierState::default();
        state.update(KEY_LEFTSHIFT, true);
        state.update(KEY_RIGHTSHIFT, true);
        state.update(KEY_LEFTSHIFT, false);
        assert!(state.shift);
        state.update(KEY_RIGHTSHIFT, false);
        assert!(!state.shift);
    }

    #[test]
    fn releasing_one_ctrl_key_keeps_the_other() {
        let mut state = ModifierState::default();
        state.update(KEY_LEFTCTRL, true);
        state.update(KEY_RIGHTCTRL, true);
        state.update(KEY_RIGHTCTRL, false);
        assert!(state.ctrl);
        state.update(KEY_LEFTCTRL, false);
        assert!(!state.ctrl);
    }

    #[test]
    fn either_shift_key_works() {
        let mut state = ModifierState::default();
        state.update(KEY_RIGHTSHIFT, true);
        assert!(state.shift);
    }

    #[test]
    fn caps_lock_toggles_on_press_only() {
        let mut state = ModifierState::default();
        state.update(KEY_CAPSLOCK, true);
        assert!(state.caps_lock);
        state.update(KEY_CAPSLOCK, false);
        assert!(state.caps_lock);
        state.update(KEY_CAPSLOCK, true);
        assert!(!state.caps_lock);
    }

    #[test]
    fn ctrl_alt_meta() {
        let mut state = ModifierState::default();
        state.update(KEY_LEFTCTRL, true);
        state.update(KEY_LEFTALT, true);
        state.update(KEY_LEFTMETA, true);
        assert!(state.ctrl && state.alt && state.meta);
        state.update(KEY_LEFTCTRL, false);
        assert!(!state.ctrl);
    }

    #[test]
    fn any_modifier_reports_held_keys() {
        let mut state = ModifierState::default();
        assert!(!state.any());
        state.update(KEY_LEFTCTRL, true);
        assert!(state.any());
        state.update(KEY_LEFTCTRL, false);
        assert!(!state.any());
        state.update(KEY_CAPSLOCK, true);
        assert!(!state.any());
    }

    #[test]
    fn altgr_is_a_held_modifier_without_alt() {
        let state = ModifierState {
            altgr: true,
            ..ModifierState::default()
        };
        assert!(state.any());
        assert!(!state.alt);
    }

    #[test]
    fn ordinary_key_is_not_tracked() {
        let mut state = ModifierState::default();
        assert_eq!(state.update(30, true), None); // KEY_A
        assert_eq!(state, ModifierState::default());
    }
}
