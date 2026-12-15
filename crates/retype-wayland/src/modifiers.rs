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
    /// Super is held.
    pub meta: bool,
    /// Caps Lock is on.
    pub caps_lock: bool,
}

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
        self.shift || self.ctrl || self.alt || self.meta
    }

    /// Update state from a key event. Returns the tracked key, if any.
    ///
    /// Caps Lock toggles on press only; the other modifiers follow press and
    /// release.
    pub fn update(&mut self, keycode: u16, pressed: bool) -> Option<TrackedKey> {
        let key = Self::tracked(keycode)?;
        match key {
            TrackedKey::Shift => self.shift = pressed,
            TrackedKey::Ctrl => self.ctrl = pressed,
            TrackedKey::Alt => self.alt = pressed,
            TrackedKey::Meta => self.meta = pressed,
            TrackedKey::CapsLock => {
                if pressed {
                    self.caps_lock = !self.caps_lock;
                }
            }
        }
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
    fn ordinary_key_is_not_tracked() {
        let mut state = ModifierState::default();
        assert_eq!(state.update(30, true), None); // KEY_A
        assert_eq!(state, ModifierState::default());
    }
}
