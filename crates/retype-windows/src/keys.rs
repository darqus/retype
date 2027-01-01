//! Pure key and keyboard-layout helpers shared by the Windows backend.
//!
//! Kept free of platform APIs so the tables can be tested on every host.

use retype_platform::{Key, Modifier};

/// Bit for Shift in the modifier mask.
pub const MOD_SHIFT: u8 = 1;
/// Bit for Ctrl in the modifier mask.
pub const MOD_CTRL: u8 = 2;
/// Bit for Alt in the modifier mask.
pub const MOD_ALT: u8 = 4;
/// Bit for Win/Meta in the modifier mask.
pub const MOD_META: u8 = 8;

const VK_BACK: u16 = 0x08;
const VK_TAB: u16 = 0x09;
const VK_RETURN: u16 = 0x0D;
const VK_SHIFT: u16 = 0x10;
const VK_CONTROL: u16 = 0x11;
const VK_MENU: u16 = 0x12;
const VK_PAUSE: u16 = 0x13;
const VK_CAPITAL: u16 = 0x14;
const VK_ESCAPE: u16 = 0x1B;
const VK_SPACE: u16 = 0x20;
const VK_LEFT: u16 = 0x25;
const VK_UP: u16 = 0x26;
const VK_RIGHT: u16 = 0x27;
const VK_DOWN: u16 = 0x28;
const VK_LWIN: u16 = 0x5B;
const VK_RWIN: u16 = 0x5C;
const VK_F1: u16 = 0x70;
const VK_F24: u16 = 0x87;
const VK_SCROLL: u16 = 0x91;
const VK_LSHIFT: u16 = 0xA0;
const VK_RSHIFT: u16 = 0xA1;
const VK_LCONTROL: u16 = 0xA2;
const VK_RCONTROL: u16 = 0xA3;
const VK_LMENU: u16 = 0xA4;
const VK_RMENU: u16 = 0xA5;

/// Modifier bit affected by a virtual key, if any.
pub fn modifier_bit(vk: u16) -> Option<u8> {
    Some(match vk {
        VK_LSHIFT | VK_RSHIFT | VK_SHIFT => MOD_SHIFT,
        VK_LCONTROL | VK_RCONTROL | VK_CONTROL => MOD_CTRL,
        VK_LMENU | VK_RMENU | VK_MENU => MOD_ALT,
        VK_LWIN | VK_RWIN => MOD_META,
        _ => return None,
    })
}

/// Platform-neutral key for a virtual-key code.
///
/// `scan` disambiguates the generic Shift virtual key on the rare systems that
/// report `VK_SHIFT` instead of the left/right code.
pub fn special_key(vk: u16, scan: u32) -> Option<Key> {
    Some(match vk {
        VK_BACK => Key::Backspace,
        VK_RETURN => Key::Enter,
        VK_TAB => Key::Tab,
        VK_ESCAPE => Key::Escape,
        VK_SPACE => Key::Space,
        VK_LEFT => Key::ArrowLeft,
        VK_RIGHT => Key::ArrowRight,
        VK_UP => Key::ArrowUp,
        VK_DOWN => Key::ArrowDown,
        VK_PAUSE => Key::Pause,
        VK_SCROLL => Key::ScrollLock,
        VK_CAPITAL => Key::Modifier(Modifier::CapsLock),
        VK_LSHIFT => Key::ShiftLeft,
        VK_RSHIFT => Key::ShiftRight,
        VK_SHIFT => match scan {
            0x36 => Key::ShiftRight,
            _ => Key::ShiftLeft,
        },
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => Key::Modifier(Modifier::Ctrl),
        VK_MENU | VK_LMENU | VK_RMENU => Key::Modifier(Modifier::Alt),
        VK_LWIN | VK_RWIN => Key::Modifier(Modifier::Meta),
        VK_F1..=VK_F24 => Key::Function((vk - VK_F1 + 1) as u8),
        _ => return None,
    })
}

/// Whether a virtual key is one of the modifier keys tracked in the mask.
pub fn is_modifier_virtual_key(vk: u16) -> bool {
    modifier_bit(vk).is_some()
}

/// Primary-language tag for a Win32 LANGID.
///
/// The primary language id is the low 10 bits (for example `0x0419` is
/// Russian, primary `0x19`). Unknown languages return `None`.
pub fn language_tag(lang_id: u16) -> Option<&'static str> {
    match lang_id & 0x03ff {
        0x01 => Some("ar"),
        0x02 => Some("bg"),
        0x03 => Some("ca"),
        0x05 => Some("cs"),
        0x06 => Some("da"),
        0x07 => Some("de"),
        0x08 => Some("el"),
        0x09 => Some("en"),
        0x0a => Some("es"),
        0x0b => Some("fi"),
        0x0c => Some("fr"),
        0x0d => Some("he"),
        0x0e => Some("hu"),
        0x0f => Some("is"),
        0x10 => Some("it"),
        0x11 => Some("ja"),
        0x12 => Some("ko"),
        0x13 => Some("nl"),
        0x14 => Some("no"),
        0x15 => Some("pl"),
        0x16 => Some("pt"),
        0x18 => Some("ro"),
        0x19 => Some("ru"),
        0x1a => Some("hr"),
        0x1b => Some("sk"),
        0x1c => Some("sq"),
        0x1d => Some("sv"),
        0x1e => Some("th"),
        0x1f => Some("tr"),
        0x21 => Some("id"),
        0x22 => Some("uk"),
        0x23 => Some("be"),
        0x24 => Some("sl"),
        0x25 => Some("et"),
        0x26 => Some("lv"),
        0x27 => Some("lt"),
        0x29 => Some("fa"),
        0x2a => Some("vi"),
        0x2b => Some("hy"),
        0x2c => Some("az"),
        0x2d => Some("eu"),
        0x2f => Some("mk"),
        0x39 => Some("hi"),
        0x3f => Some("kk"),
        0x40 => Some("ky"),
        0x43 => Some("uz"),
        0x50 => Some("mn"),
        _ => None,
    }
}

/// Human-readable name for a primary language id.
pub fn language_name(lang_id: u16) -> String {
    match lang_id & 0x03ff {
        0x02 => "Bulgarian".into(),
        0x05 => "Czech".into(),
        0x06 => "Danish".into(),
        0x07 => "German".into(),
        0x08 => "Greek".into(),
        0x09 => "English".into(),
        0x0a => "Spanish".into(),
        0x0b => "Finnish".into(),
        0x0c => "French".into(),
        0x0e => "Hungarian".into(),
        0x10 => "Italian".into(),
        0x13 => "Dutch".into(),
        0x14 => "Norwegian".into(),
        0x15 => "Polish".into(),
        0x16 => "Portuguese".into(),
        0x18 => "Romanian".into(),
        0x19 => "Russian".into(),
        0x1d => "Swedish".into(),
        0x1f => "Turkish".into(),
        0x22 => "Ukrainian".into(),
        0x23 => "Belarusian".into(),
        0x2f => "Macedonian".into(),
        0x3f => "Kazakh".into(),
        0x40 => "Kyrgyz".into(),
        0x50 => "Mongolian".into(),
        other => format!("Language 0x{other:03x}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_modifier_virtual_keys() {
        assert_eq!(modifier_bit(0xA0), Some(MOD_SHIFT));
        assert_eq!(modifier_bit(0xA1), Some(MOD_SHIFT));
        assert_eq!(modifier_bit(0x11), Some(MOD_CTRL));
        assert_eq!(modifier_bit(0xA2), Some(MOD_CTRL));
        assert_eq!(modifier_bit(0xA5), Some(MOD_ALT));
        assert_eq!(modifier_bit(0x5C), Some(MOD_META));
        assert_eq!(modifier_bit(0x41), None);
    }

    #[test]
    fn maps_special_keys_and_functions() {
        assert_eq!(special_key(0x0D, 0), Some(Key::Enter));
        assert_eq!(special_key(0x09, 0), Some(Key::Tab));
        assert_eq!(
            special_key(0x14, 0),
            Some(Key::Modifier(Modifier::CapsLock))
        );
        assert_eq!(special_key(0x25, 0), Some(Key::ArrowLeft));
        assert_eq!(special_key(0x70, 0), Some(Key::Function(1)));
        assert_eq!(special_key(0x87, 0), Some(Key::Function(24)));
        assert_eq!(special_key(0x41, 0), None);
    }

    #[test]
    fn distinguishes_left_and_right_shift() {
        assert_eq!(special_key(0xA0, 0), Some(Key::ShiftLeft));
        assert_eq!(special_key(0xA1, 0), Some(Key::ShiftRight));
        assert_eq!(special_key(0x10, 0x2A), Some(Key::ShiftLeft));
        assert_eq!(special_key(0x10, 0x36), Some(Key::ShiftRight));
    }

    #[test]
    fn maps_win32_language_ids() {
        assert_eq!(language_tag(0x0409), Some("en"));
        assert_eq!(language_tag(0x0419), Some("ru"));
        assert_eq!(language_tag(0x0422), Some("uk"));
        assert_eq!(language_tag(0x0407), Some("de"));
        assert_eq!(language_tag(0xFFFF), None);
        assert_eq!(language_name(0x0419), "Russian");
        assert_eq!(language_name(0x0409), "English");
    }
}
