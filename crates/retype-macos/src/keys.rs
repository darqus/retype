//! Pure key and input-source helpers for the macOS backend.
//!
//! Kept free of platform APIs so the tables are testable on every host.

use retype_platform::{Key, Modifier};

/// Virtual key code of the macOS delete/backspace key.
pub const K_VK_DELETE: u16 = 0x33;
/// Virtual key code of Return.
pub const K_VK_RETURN: u16 = 0x24;
/// Virtual key code of Tab.
pub const K_VK_TAB: u16 = 0x30;
/// Virtual key code of Space.
pub const K_VK_SPACE: u16 = 0x31;
/// Virtual key code of Escape.
pub const K_VK_ESCAPE: u16 = 0x35;
/// Virtual key code of the left arrow.
pub const K_VK_LEFT: u16 = 0x7b;
/// Virtual key code of the right arrow.
pub const K_VK_RIGHT: u16 = 0x7c;
/// Virtual key code of the down arrow.
pub const K_VK_DOWN: u16 = 0x7d;
/// Virtual key code of the up arrow.
pub const K_VK_UP: u16 = 0x7e;

/// Platform-neutral key for a special macOS key code.
pub fn special_keycode(code: u16) -> Key {
    match code {
        K_VK_RETURN => Key::Enter,
        K_VK_TAB => Key::Tab,
        K_VK_SPACE => Key::Space,
        K_VK_DELETE => Key::Backspace,
        K_VK_ESCAPE => Key::Escape,
        K_VK_LEFT => Key::ArrowLeft,
        K_VK_RIGHT => Key::ArrowRight,
        K_VK_DOWN => Key::ArrowDown,
        K_VK_UP => Key::ArrowUp,
        0x7a => Key::Function(1),
        0x78 => Key::Function(2),
        0x63 => Key::Function(3),
        0x76 => Key::Function(4),
        0x60 => Key::Function(5),
        0x61 => Key::Function(6),
        0x62 => Key::Function(7),
        0x64 => Key::Function(8),
        0x65 => Key::Function(9),
        0x6d => Key::Function(10),
        0x67 => Key::Function(11),
        0x6f => Key::Function(12),
        0x69 => Key::Function(13),
        0x6b => Key::Function(14),
        0x71 => Key::Function(15),
        0x6a => Key::Function(16),
        0x40 => Key::Function(17),
        0x4f => Key::Function(18),
        0x50 => Key::Function(19),
        0x5a => Key::Function(20),
        _ => Key::Other,
    }
}

/// Platform-neutral key for a captured key event.
///
/// Modifiers and special keys win over the Unicode string the system attaches
/// to the event, so Backspace/Enter/Tab/Escape/Space never turn into control
/// characters or punctuation.
pub fn key_for_event(keycode: u16, typed: Option<char>) -> Key {
    modifier_keycode(keycode)
        .or_else(|| {
            let special = special_keycode(keycode);
            if special != Key::Other {
                Some(special)
            } else {
                typed.map(Key::Char)
            }
        })
        .unwrap_or(Key::Other)
}

/// Platform-neutral key for a modifier key code reported by `flagsChanged`.
pub fn modifier_keycode(code: u16) -> Option<Key> {
    Some(match code {
        0x38 => Key::ShiftLeft,
        0x3c => Key::ShiftRight,
        0x3b | 0x3e => Key::Modifier(Modifier::Ctrl),
        0x3a | 0x3d => Key::Modifier(Modifier::Alt),
        0x37 | 0x36 => Key::Modifier(Modifier::Meta),
        0x39 => Key::Modifier(Modifier::CapsLock),
        _ => return None,
    })
}

/// Retype language tag for a macOS input source id.
///
/// Apple input source ids look like `com.apple.keylayout.Russian` or
/// `com.apple.keylayout.US`; input methods add extra suffixes. Matching is
/// case-insensitive and checks the more specific Cyrillic layouts first.
pub fn language_for_id(id: &str) -> Option<&'static str> {
    let lower = id.to_lowercase();
    let checks: &[(&[&str], &str)] = &[
        (&["russian", "cyrillic"], "ru"),
        (&["ukrainian"], "uk"),
        (&["belarusian"], "be"),
        (&["bulgarian"], "bg"),
        (&["macedonian"], "mk"),
        (&["serbian"], "sr"),
        (&["kazakh"], "kk"),
        (&["kyrgyz"], "ky"),
        (&["mongolian"], "mn"),
        (&["greek"], "el"),
        (&["hebrew"], "he"),
        (&["japanese"], "ja"),
        (&["korean"], "ko"),
        (&["arabic"], "ar"),
        (&["thai"], "th"),
        (&["vietnamese"], "vi"),
        (&["hindi"], "hi"),
        (&["german"], "de"),
        (&["french"], "fr"),
        (&["spanish"], "es"),
        (&["italian"], "it"),
        (&["portuguese"], "pt"),
        (&["polish"], "pl"),
        (&["dutch"], "nl"),
        (&["turkish"], "tr"),
        (&["swedish"], "sv"),
        (&["czech"], "cs"),
        (&["romanian"], "ro"),
        (&["hungarian"], "hu"),
        (&["finnish"], "fi"),
        (&["danish"], "da"),
        (
            &[
                "english",
                "british",
                "australian",
                "canadian",
                "irish",
                "newzealand",
                ".us",
                ".us.",
                "abc",
            ],
            "en",
        ),
    ];
    for (needles, language) in checks {
        if needles.iter().any(|needle| lower.contains(needle)) {
            return Some(language);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_special_keycodes() {
        assert_eq!(special_keycode(0x24), Key::Enter);
        assert_eq!(special_keycode(0x30), Key::Tab);
        assert_eq!(special_keycode(0x31), Key::Space);
        assert_eq!(special_keycode(0x33), Key::Backspace);
        assert_eq!(special_keycode(0x7b), Key::ArrowLeft);
        assert_eq!(special_keycode(0x7a), Key::Function(1));
        assert_eq!(special_keycode(0xff), Key::Other);
    }

    #[test]
    fn special_keys_win_over_unicode_strings() {
        assert_eq!(key_for_event(0x33, Some('\u{7f}')), Key::Backspace);
        assert_eq!(key_for_event(0x24, Some('\r')), Key::Enter);
        assert_eq!(key_for_event(0x31, Some(' ')), Key::Space);
        assert_eq!(key_for_event(0x35, Some('\u{1b}')), Key::Escape);
        assert_eq!(key_for_event(0x00, Some('a')), Key::Char('a'));
        assert_eq!(key_for_event(0x38, None), Key::ShiftLeft);
    }

    #[test]
    fn maps_modifier_keycodes() {
        assert_eq!(modifier_keycode(0x38), Some(Key::ShiftLeft));
        assert_eq!(modifier_keycode(0x3c), Some(Key::ShiftRight));
        assert_eq!(modifier_keycode(0x3b), Some(Key::Modifier(Modifier::Ctrl)));
        assert_eq!(modifier_keycode(0x3d), Some(Key::Modifier(Modifier::Alt)));
        assert_eq!(modifier_keycode(0x37), Some(Key::Modifier(Modifier::Meta)));
        assert_eq!(
            modifier_keycode(0x39),
            Some(Key::Modifier(Modifier::CapsLock))
        );
        assert_eq!(modifier_keycode(0x00), None);
    }

    #[test]
    fn maps_input_source_ids_to_languages() {
        assert_eq!(language_for_id("com.apple.keylayout.Russian"), Some("ru"));
        assert_eq!(
            language_for_id("com.apple.keylayout.RussianWin"),
            Some("ru")
        );
        assert_eq!(language_for_id("com.apple.keylayout.US"), Some("en"));
        assert_eq!(language_for_id("com.apple.keylayout.British"), Some("en"));
        assert_eq!(language_for_id("com.apple.keylayout.Ukrainian"), Some("uk"));
        assert_eq!(language_for_id("com.apple.keylayout.German"), Some("de"));
        assert_eq!(language_for_id("com.apple.keylayout.Dutch"), Some("nl"));
        assert_eq!(language_for_id("com.apple.keylayout.Swedish"), Some("sv"));
        assert_eq!(language_for_id("com.apple.keylayout.Unknown"), None);
    }
}
