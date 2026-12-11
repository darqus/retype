//! Keyboard layouts and layout conversion.
//!
//! A layout is a list of physical key slots in a fixed order. Each slot has an
//! unshifted and a shifted character. Conversion between two layouts maps a
//! character through the same slot in the other layout.

use std::collections::BTreeMap;

/// How much text a conversion should rewrite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversionMode {
    /// Convert alphabetic characters only, preserving punctuation and spaces.
    Text,
    /// Map every character by its physical key.
    Strict,
}

/// One physical key and its two characters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeySlot {
    pub unshifted: char,
    pub shifted: char,
}

impl KeySlot {
    pub fn new(unshifted: char, shifted: char) -> Self {
        Self { unshifted, shifted }
    }
}

/// A keyboard layout: an ordered set of key slots plus identity metadata.
#[derive(Clone, Debug)]
pub struct Layout {
    pub id: String,
    pub name: String,
    /// Language tag used by the detector, for example `en` or `ru`.
    pub language: String,
    pub keys: Vec<KeySlot>,
}

impl Layout {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        language: impl Into<String>,
        keys: Vec<KeySlot>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            language: language.into(),
            keys,
        }
    }

    /// Build a layout from two strings of equal character count: unshifted
    /// characters followed by shifted characters, one pair per key.
    pub fn from_key_strings(
        id: impl Into<String>,
        name: impl Into<String>,
        language: impl Into<String>,
        unshifted: &str,
        shifted: &str,
    ) -> Self {
        let id = id.into();
        let name = name.into();
        let language = language.into();
        let unshifted: Vec<char> = unshifted.chars().collect();
        let shifted: Vec<char> = shifted.chars().collect();
        assert_eq!(
            unshifted.len(),
            shifted.len(),
            "layout `{id}` has mismatched unshifted/shifted key counts"
        );
        let keys = unshifted
            .into_iter()
            .zip(shifted)
            .map(|(u, s)| KeySlot::new(u, s))
            .collect();
        Self::new(id, name, language, keys)
    }

    pub fn key_count(&self) -> usize {
        self.keys.len()
    }
}

const EN_UNSHIFTED: &str = "`1234567890-=qwertyuiop[]\\asdfghjkl;'zxcvbnm,./";
const EN_SHIFTED: &str = "~!@#$%^&*()_+QWERTYUIOP{}|ASDFGHJKL:\"ZXCVBNM<>?";

const RU_UNSHIFTED: &str = "ё1234567890-=йцукенгшщзхъ\\фывапролджэячсмитьбю.";
const RU_SHIFTED: &str = "Ё!\"№;%:?*()_+ЙЦУКЕНГШЩЗХЪ|ФЫВАПРОЛДЖЭЯЧСМИТЬБЮ,";

/// Built-in English (US QWERTY) layout.
pub fn english_layout() -> Layout {
    Layout::from_key_strings("en", "English (QWERTY)", "en", EN_UNSHIFTED, EN_SHIFTED)
}

/// Built-in Russian (ЙЦУКЕН) layout.
pub fn russian_layout() -> Layout {
    Layout::from_key_strings("ru", "Русская (ЙЦУКЕН)", "ru", RU_UNSHIFTED, RU_SHIFTED)
}

/// The default English/Russian pair.
pub fn default_pair() -> LayoutPair {
    LayoutPair::new(english_layout(), russian_layout())
}

/// A sorted character-to-character map with binary-search lookup.
#[derive(Clone, Debug, Default)]
struct CharMap {
    entries: Vec<(char, char)>,
}

impl CharMap {
    fn between(from: &Layout, to: &Layout) -> Self {
        assert_eq!(
            from.keys.len(),
            to.keys.len(),
            "layouts `{}` and `{}` have different key counts",
            from.id,
            to.id
        );
        let mut map = BTreeMap::new();
        for (a, b) in from.keys.iter().zip(to.keys.iter()) {
            map.entry(a.unshifted).or_insert(b.unshifted);
            map.entry(a.shifted).or_insert(b.shifted);
        }
        Self {
            entries: map.into_iter().collect(),
        }
    }

    fn get(&self, c: char) -> Option<char> {
        self.entries
            .binary_search_by_key(&c, |(source, _)| *source)
            .ok()
            .map(|index| self.entries[index].1)
    }
}

fn apply_case(source: char, target: char) -> char {
    if source.is_uppercase() {
        target.to_uppercase().next().unwrap_or(target)
    } else if source.is_lowercase() {
        target.to_lowercase().next().unwrap_or(target)
    } else {
        target
    }
}

fn convert_with(text: &str, map: &CharMap, mode: ConversionMode) -> String {
    let mut out = String::with_capacity(text.len());
    for source in text.chars() {
        match mode {
            ConversionMode::Strict => {
                let target = map.get(source).unwrap_or(source);
                out.push(apply_case(source, target));
            }
            ConversionMode::Text => {
                if source.is_alphabetic() {
                    let target = map.get(source).unwrap_or(source);
                    if target.is_alphabetic() {
                        out.push(apply_case(source, target));
                    } else {
                        out.push(source);
                    }
                } else {
                    out.push(source);
                }
            }
        }
    }
    out
}

/// Two layouts and precomputed conversion maps in both directions.
#[derive(Clone, Debug)]
pub struct LayoutPair {
    pub a: Layout,
    pub b: Layout,
    a_to_b: CharMap,
    b_to_a: CharMap,
}

impl LayoutPair {
    pub fn new(a: Layout, b: Layout) -> Self {
        let a_to_b = CharMap::between(&a, &b);
        let b_to_a = CharMap::between(&b, &a);
        Self {
            a,
            b,
            a_to_b,
            b_to_a,
        }
    }

    pub fn layout(&self, id: &str) -> Option<&Layout> {
        if self.a.id == id {
            Some(&self.a)
        } else if self.b.id == id {
            Some(&self.b)
        } else {
            None
        }
    }

    pub fn other(&self, id: &str) -> Option<&Layout> {
        if self.a.id == id {
            Some(&self.b)
        } else if self.b.id == id {
            Some(&self.a)
        } else {
            None
        }
    }

    /// Convert one character from one layout of the pair to the other.
    pub fn convert_char(&self, c: char, from: &str) -> Option<char> {
        let map = if from == self.a.id {
            &self.a_to_b
        } else if from == self.b.id {
            &self.b_to_a
        } else {
            return None;
        };
        map.get(c).map(|target| apply_case(c, target))
    }

    /// Convert text from one layout of the pair to the other.
    ///
    /// Returns `None` when `from` is not part of this pair.
    pub fn convert_from(&self, text: &str, from: &str, mode: ConversionMode) -> Option<String> {
        let map = if from == self.a.id {
            &self.a_to_b
        } else if from == self.b.id {
            &self.b_to_a
        } else {
            return None;
        };
        Some(convert_with(text, map, mode))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> LayoutPair {
        default_pair()
    }

    #[test]
    fn strict_conversion_maps_internal_punctuation_to_letters() {
        let pair = pair();
        // `;` is the letter `ж`: a word typed on the wrong layout must come
        // out whole, while an edge comma stays a comma.
        assert_eq!(
            pair.convert_from("ghjljk;fq", "en", ConversionMode::Strict)
                .unwrap(),
            "продолжай"
        );
        assert_eq!(
            pair.convert_from("ghbdtn,", "en", ConversionMode::Strict)
                .unwrap(),
            "приветб"
        );
    }

    #[test]
    fn english_to_russian() {
        let pair = pair();
        assert_eq!(
            pair.convert_from("ghbdtn", "en", ConversionMode::Text)
                .unwrap(),
            "привет"
        );
    }

    #[test]
    fn russian_to_english() {
        let pair = pair();
        assert_eq!(
            pair.convert_from("привет", "ru", ConversionMode::Text)
                .unwrap(),
            "ghbdtn"
        );
    }

    #[test]
    fn case_is_preserved() {
        let pair = pair();
        assert_eq!(
            pair.convert_from("Ghbdtn", "en", ConversionMode::Text)
                .unwrap(),
            "Привет"
        );
        assert_eq!(
            pair.convert_from("GHBDTN", "en", ConversionMode::Text)
                .unwrap(),
            "ПРИВЕТ"
        );
    }

    #[test]
    fn text_mode_preserves_prose_punctuation() {
        let pair = pair();
        assert_eq!(
            pair.convert_from("Ghbdtn, vbh!", "en", ConversionMode::Text)
                .unwrap(),
            "Привет, мир!"
        );
    }

    #[test]
    fn text_mode_does_not_turn_unmatched_letters_into_punctuation() {
        let pair = pair();
        for text in ["э", "ъ", "ё", "ж", "ю"] {
            assert_eq!(
                pair.convert_from(text, "ru", ConversionMode::Text).unwrap(),
                text,
                "text conversion changed {text:?}"
            );
        }
    }

    #[test]
    fn strict_mode_maps_every_key() {
        let pair = pair();
        assert_eq!(
            pair.convert_from("Ghbdtn,", "en", ConversionMode::Strict)
                .unwrap(),
            "Приветб"
        );
    }

    #[test]
    fn unknown_layout_returns_none() {
        let pair = pair();
        assert_eq!(pair.convert_from("abc", "de", ConversionMode::Text), None);
    }

    #[test]
    fn round_trip_on_letters() {
        let pair = pair();
        let original = "qwerty asdf gh zxcv";
        let converted = pair
            .convert_from(original, "en", ConversionMode::Text)
            .unwrap();
        let back = pair
            .convert_from(&converted, "ru", ConversionMode::Text)
            .unwrap();
        assert_eq!(back, original);
    }

    #[test]
    #[should_panic(expected = "different key counts")]
    fn mismatched_layouts_panic() {
        let a = english_layout();
        let b = Layout::new("tiny", "Tiny", "xx", vec![KeySlot::new('a', 'A')]);
        let _ = LayoutPair::new(a, b);
    }
}
