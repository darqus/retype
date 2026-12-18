//! Clipboard transformations shared by every platform shell.

use crate::text;
use retype_core::layout::LayoutPair;

/// Tool applied to clipboard text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardTool {
    /// Convert between the layout pair.
    Convert,
    /// Transliterate Russian to Latin or back.
    Transliterate,
    /// Invert letter case.
    Case,
}

/// Transform clipboard text. `from` is the active layout, when known.
pub fn transform(tool: ClipboardTool, text: &str, from: Option<&str>) -> Result<String, String> {
    transform_with_pair(tool, text, from, &retype_core::layout::default_pair())
}

/// Like [`transform`], but with an explicit layout pair.
pub fn transform_with_pair(
    tool: ClipboardTool,
    text: &str,
    from: Option<&str>,
    pair: &LayoutPair,
) -> Result<String, String> {
    match tool {
        ClipboardTool::Convert => {
            text::force_convert_with_pair(pair, from.unwrap_or_default(), text)
        }
        ClipboardTool::Transliterate => {
            let direction = if text.chars().any(|c| ('\u{0400}'..='\u{04ff}').contains(&c)) {
                "ru"
            } else {
                "en"
            };
            text::transliterate(direction, text)
        }
        ClipboardTool::Case => Ok(retype_core::text_tools::invert_case(text)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_layout() {
        assert_eq!(
            transform(ClipboardTool::Convert, "ghbdtn", Some("en")).unwrap(),
            "привет"
        );
    }

    #[test]
    fn converts_with_configured_pair() {
        let pair = retype_core::layout::LayoutPair::new(
            retype_core::layout::english_layout(),
            retype_core::layout::ukrainian_layout(),
        );
        assert_eq!(
            transform_with_pair(ClipboardTool::Convert, "ghbdsn", Some("en"), &pair).unwrap(),
            "привіт"
        );
        assert_eq!(
            transform_with_pair(ClipboardTool::Convert, "привіт", Some("uk"), &pair).unwrap(),
            "ghbdsn"
        );
    }

    #[test]
    fn transliterates_by_script() {
        assert_eq!(
            transform(ClipboardTool::Transliterate, "Привет", None).unwrap(),
            "Privet"
        );
        assert_eq!(
            transform(ClipboardTool::Transliterate, "Privet", None).unwrap(),
            "Привет"
        );
    }

    #[test]
    fn inverts_case() {
        assert_eq!(
            transform(ClipboardTool::Case, "пРИВЕТ", None).unwrap(),
            "Привет"
        );
    }
}
