//! Mapping from hotkey keys to platform key codes.
//!
//! Kept free of platform APIs so the tables are testable on every host; the
//! shells combine them with their modifier flags.

use retype_platform::HotkeyKey;

/// Windows virtual-key code for a hotkey key.
///
/// Covers letters, digits, space, the punctuation keys a US keyboard has,
/// F1-F24, Pause, and Scroll Lock.
pub fn windows_virtual_key(key: HotkeyKey) -> Option<u32> {
    Some(match key {
        HotkeyKey::Char(c) => match c.to_ascii_uppercase() {
            'A'..='Z' | '0'..='9' => u32::from(c.to_ascii_uppercase()),
            ' ' => 0x20,
            ';' => 0xBA,
            '=' => 0xBB,
            ',' => 0xBC,
            '-' => 0xBD,
            '.' => 0xBE,
            '/' => 0xBF,
            '`' => 0xC0,
            '[' => 0xDB,
            '\\' => 0xDC,
            ']' => 0xDD,
            '\'' => 0xDE,
            _ => return None,
        },
        HotkeyKey::Function(number) if (1..=24).contains(&number) => 0x70 + u32::from(number) - 1,
        HotkeyKey::Pause => 0x13,
        HotkeyKey::ScrollLock => 0x91,
        HotkeyKey::Function(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_windows_virtual_keys() {
        assert_eq!(windows_virtual_key(HotkeyKey::Char('k')), Some(0x4B));
        assert_eq!(windows_virtual_key(HotkeyKey::Char('1')), Some(0x31));
        assert_eq!(windows_virtual_key(HotkeyKey::Char(' ')), Some(0x20));
        assert_eq!(windows_virtual_key(HotkeyKey::Function(9)), Some(0x78));
        assert_eq!(windows_virtual_key(HotkeyKey::Pause), Some(0x13));
        assert_eq!(windows_virtual_key(HotkeyKey::ScrollLock), Some(0x91));
        assert_eq!(windows_virtual_key(HotkeyKey::Char('ж')), None);
    }
}
