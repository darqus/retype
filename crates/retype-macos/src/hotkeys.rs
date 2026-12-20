//! Mapping from hotkey keys to macOS hardware key codes.
//!
//! Uses the ANSI layout codes from the Carbon virtual-key constants. Kept
//! free of platform APIs so the table is testable on every host; the macOS
//! shell combines it with its modifier flags. macOS has no Pause or Scroll
//! Lock key, so those return `None` and the shell falls back.

use retype_platform::HotkeyKey;

/// macOS hardware key code for a hotkey key.
pub fn macos_keycode(key: HotkeyKey) -> Option<u16> {
    Some(match key {
        HotkeyKey::Char(c) => match c.to_ascii_lowercase() {
            'a' => 0x00,
            's' => 0x01,
            'd' => 0x02,
            'f' => 0x03,
            'h' => 0x04,
            'g' => 0x05,
            'z' => 0x06,
            'x' => 0x07,
            'c' => 0x08,
            'v' => 0x09,
            'b' => 0x0B,
            'q' => 0x0C,
            'w' => 0x0D,
            'e' => 0x0E,
            'r' => 0x0F,
            'y' => 0x10,
            't' => 0x11,
            '1' => 0x12,
            '2' => 0x13,
            '3' => 0x14,
            '4' => 0x15,
            '6' => 0x16,
            '5' => 0x17,
            '=' => 0x18,
            '9' => 0x19,
            '7' => 0x1A,
            '-' => 0x1B,
            '8' => 0x1C,
            '0' => 0x1D,
            ']' => 0x1E,
            'o' => 0x1F,
            'u' => 0x20,
            '[' => 0x21,
            'i' => 0x22,
            'p' => 0x23,
            'l' => 0x25,
            'j' => 0x26,
            '\'' => 0x27,
            'k' => 0x28,
            ';' => 0x29,
            '\\' => 0x2A,
            ',' => 0x2B,
            '/' => 0x2C,
            'n' => 0x2D,
            'm' => 0x2E,
            '.' => 0x2F,
            ' ' => 0x31,
            '`' => 0x32,
            _ => return None,
        },
        HotkeyKey::Function(number) => match number {
            1 => 0x7A,
            2 => 0x78,
            3 => 0x63,
            4 => 0x76,
            5 => 0x60,
            6 => 0x61,
            7 => 0x62,
            8 => 0x64,
            9 => 0x65,
            10 => 0x6D,
            11 => 0x67,
            12 => 0x6F,
            13 => 0x69,
            14 => 0x6B,
            15 => 0x71,
            16 => 0x6A,
            17 => 0x40,
            18 => 0x4F,
            19 => 0x50,
            20 => 0x5A,
            _ => return None,
        },
        // macOS keyboards have neither key.
        HotkeyKey::Pause | HotkeyKey::ScrollLock => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_macos_keycodes() {
        // Anchors shared with the chords the macOS shell registered before.
        assert_eq!(macos_keycode(HotkeyKey::Char('k')), Some(0x28));
        assert_eq!(macos_keycode(HotkeyKey::Char('z')), Some(0x06));
        assert_eq!(macos_keycode(HotkeyKey::Char('p')), Some(0x23));
        assert_eq!(macos_keycode(HotkeyKey::Char('x')), Some(0x07));
        assert_eq!(macos_keycode(HotkeyKey::Char('t')), Some(0x11));
        assert_eq!(macos_keycode(HotkeyKey::Char('n')), Some(0x2D));
        assert_eq!(macos_keycode(HotkeyKey::Function(1)), Some(0x7A));
        assert_eq!(macos_keycode(HotkeyKey::Function(9)), Some(0x65));
        assert_eq!(macos_keycode(HotkeyKey::Pause), None);
        assert_eq!(macos_keycode(HotkeyKey::ScrollLock), None);
        assert_eq!(macos_keycode(HotkeyKey::Function(24)), None);
    }
}
