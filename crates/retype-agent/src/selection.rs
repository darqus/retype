//! Tools applied to selected text, shared by the desktop shells.
//!
//! The shells only differ in how they read and replace the selection; the
//! conversion itself is the same on every platform.

use crate::text;
use retype_core::layout::LayoutPair;

/// Upper bound for manual selection conversion.
pub const MAX_SELECTION_CHARS: usize = 4096;

/// Tool applied to the selected text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionTool {
    /// Convert between the layout pair.
    Convert,
    /// Transliterate Russian to Latin or back.
    Transliterate,
    /// Invert letter case.
    Case,
    /// Spell a number in Russian words.
    Number,
}

impl SelectionTool {
    /// Tool for a hotkey action id, if the id is a selection action.
    pub fn from_hotkey(id: &str) -> Option<Self> {
        match id {
            "convert-selection" => Some(Self::Convert),
            "transliterate-selection" => Some(Self::Transliterate),
            "case-selection" => Some(Self::Case),
            "number-selection" => Some(Self::Number),
            _ => None,
        }
    }

    /// Apply the tool to `selection`.
    ///
    /// Returns the replacement when the text changes, `None` when it stays the
    /// same, and an error for text that cannot be converted.
    pub fn apply(
        self,
        selection: &str,
        from_layout: Option<&str>,
    ) -> Result<Option<String>, String> {
        self.apply_with_pair(selection, from_layout, &retype_core::layout::default_pair())
    }

    /// Like [`apply`], but with an explicit layout pair.
    pub fn apply_with_pair(
        self,
        selection: &str,
        from_layout: Option<&str>,
        pair: &LayoutPair,
    ) -> Result<Option<String>, String> {
        if selection.chars().count() > MAX_SELECTION_CHARS {
            return Err(format!(
                "selection is too long (limit {MAX_SELECTION_CHARS} characters)"
            ));
        }
        let from = from_layout.unwrap_or_default();
        let converted = match self {
            Self::Convert => text::force_convert_with_pair(pair, from, selection),
            Self::Transliterate => {
                let direction = if selection
                    .chars()
                    .any(|c| ('\u{0400}'..='\u{04ff}').contains(&c))
                {
                    "ru"
                } else {
                    "en"
                };
                text::transliterate(direction, selection)
            }
            Self::Case => Ok(text::invert_case(selection)),
            Self::Number => text::number_to_words(selection.trim()),
        }?;
        Ok((converted != selection).then_some(converted))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_ids_map_to_tools() {
        assert_eq!(
            SelectionTool::from_hotkey("convert-selection"),
            Some(SelectionTool::Convert)
        );
        assert_eq!(
            SelectionTool::from_hotkey("transliterate-selection"),
            Some(SelectionTool::Transliterate)
        );
        assert_eq!(
            SelectionTool::from_hotkey("case-selection"),
            Some(SelectionTool::Case)
        );
        assert_eq!(
            SelectionTool::from_hotkey("number-selection"),
            Some(SelectionTool::Number)
        );
        assert_eq!(SelectionTool::from_hotkey("toggle-auto-switch"), None);
    }

    #[test]
    fn converts_the_selection() {
        assert_eq!(
            SelectionTool::Convert.apply("ghbdtn", Some("en")).unwrap(),
            Some("привет".to_string())
        );
        assert_eq!(
            SelectionTool::Convert.apply("привет", Some("ru")).unwrap(),
            Some("ghbdtn".to_string())
        );
    }

    #[test]
    fn converts_with_configured_pair() {
        let pair = retype_core::layout::LayoutPair::new(
            retype_core::layout::english_layout(),
            retype_core::layout::ukrainian_layout(),
        );
        assert_eq!(
            SelectionTool::Convert
                .apply_with_pair("ghbdsn", Some("en"), &pair)
                .unwrap(),
            Some("привіт".to_string())
        );
        assert_eq!(
            SelectionTool::Convert
                .apply_with_pair("привіт", Some("uk"), &pair)
                .unwrap(),
            Some("ghbdsn".to_string())
        );
    }

    #[test]
    fn transliterates_in_the_text_direction() {
        assert_eq!(
            SelectionTool::Transliterate.apply("привет", None).unwrap(),
            Some("privet".to_string())
        );
        assert_eq!(
            SelectionTool::Transliterate.apply("privet", None).unwrap(),
            Some("привет".to_string())
        );
    }

    #[test]
    fn inverts_case_and_spells_numbers() {
        assert_eq!(
            SelectionTool::Case.apply("Hello Мир", None).unwrap(),
            Some("hELLO мИР".to_string())
        );
        assert_eq!(
            SelectionTool::Number.apply(" 21 ", None).unwrap(),
            Some("Двадцать один".to_string())
        );
    }

    #[test]
    fn unchanged_text_returns_none() {
        assert_eq!(SelectionTool::Case.apply("", None).unwrap(), None);
    }

    #[test]
    fn rejects_text_over_the_limit() {
        let long = "a".repeat(MAX_SELECTION_CHARS + 1);
        assert!(SelectionTool::Convert.apply(&long, Some("en")).is_err());
    }
}
