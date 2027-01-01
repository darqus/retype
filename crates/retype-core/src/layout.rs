//! Keyboard layouts and layout conversion.
//!
//! A layout is a list of physical key slots in a fixed order. Each slot has an
//! unshifted and a shifted character. Conversion between two layouts maps a
//! character through the same slot in the other layout.

use std::collections::BTreeMap;

/// How much text a conversion should rewrite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversionMode {
    /// Convert alphabetic characters and leading command-prefix punctuation,
    /// preserving other punctuation and spaces.
    Text,
    /// Map every character by its physical key.
    Strict,
}

/// One physical key and its two characters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeySlot {
    /// Character without Shift.
    pub unshifted: char,
    /// Character with Shift.
    pub shifted: char,
}

impl KeySlot {
    /// One key with its two characters.
    pub fn new(unshifted: char, shifted: char) -> Self {
        Self { unshifted, shifted }
    }
}

/// A keyboard layout: an ordered set of key slots plus identity metadata.
#[derive(Clone, Debug)]
pub struct Layout {
    /// Short id such as `en` or a user layout name.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Language tag used by the detector, for example `en` or `ru`.
    pub language: String,
    /// Keys in physical order.
    pub keys: Vec<KeySlot>,
}

impl Layout {
    /// Layout with the given identity and keys.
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

    /// Number of keys.
    pub fn key_count(&self) -> usize {
        self.keys.len()
    }

    /// Whether every character of `text` has a key on this layout.
    ///
    /// Used to keep learned words in the script of the layout they were
    /// typed in: a Latin word must not become a Russian dictionary entry
    /// just because the layout source lagged for a moment.
    pub fn can_type(&self, text: &str) -> bool {
        let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
        text.chars().all(|c| {
            let c = lower(c);
            self.keys
                .iter()
                .any(|slot| lower(slot.unshifted) == c || lower(slot.shifted) == c)
        })
    }

    /// Parse a layout definition.
    ///
    /// Format: one `key = value` per line, `#` for comments. Required are
    /// `id`, `keys` (unshifted characters) and `shifted`; `name` and
    /// `language` default to `id`. Each column is one physical key.
    pub fn from_text(text: &str) -> Result<Self, String> {
        // Windows editors may add a UTF-8 BOM; it is not part of the first key.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut id = None;
        let mut name = None;
        let mut language = None;
        let mut unshifted = None;
        let mut shifted = None;
        for (index, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                return Err(format!("line {}: expected `key = value`", index + 1));
            };
            let value = value.trim();
            match key.trim() {
                "id" => id = Some(value.to_string()),
                "name" => name = Some(value.to_string()),
                "language" => language = Some(value.to_string()),
                "keys" | "unshifted" => unshifted = Some(value.to_string()),
                "shifted" => shifted = Some(value.to_string()),
                other => {
                    return Err(format!("line {}: unknown key `{other}`", index + 1));
                }
            }
        }
        let id = id.ok_or("missing `id`")?;
        let unshifted = unshifted.ok_or("missing `keys`")?;
        let shifted = shifted.ok_or("missing `shifted`")?;
        if unshifted.is_empty() {
            return Err(format!("layout `{id}`: no keys"));
        }
        if unshifted.chars().count() != shifted.chars().count() {
            return Err(format!(
                "layout `{id}`: `keys` and `shifted` have different lengths"
            ));
        }
        Ok(Self::from_key_strings(
            id.clone(),
            name.unwrap_or_else(|| id.clone()),
            language.unwrap_or_else(|| id.clone()),
            &unshifted,
            &shifted,
        ))
    }
}

const EN_UNSHIFTED: &str = "`1234567890-=qwertyuiop[]\\asdfghjkl;'zxcvbnm,./";
const EN_SHIFTED: &str = "~!@#$%^&*()_+QWERTYUIOP{}|ASDFGHJKL:\"ZXCVBNM<>?";

const RU_UNSHIFTED: &str = "ё1234567890-=йцукенгшщзхъ\\фывапролджэячсмитьбю.";
const RU_SHIFTED: &str = "Ё!\"№;%:?*()_+ЙЦУКЕНГШЩЗХЪ/ФЫВАПРОЛДЖЭЯЧСМИТЬБЮ,";

const UK_UNSHIFTED: &str = "'1234567890-=йцукенгшщзхїґфівапролджєячсмитьбю.";
const UK_SHIFTED: &str = "ʼ!\"№;%:?*()_+ЙЦУКЕНГШЩЗХЇҐФІВАПРОЛДЖЄЯЧСМИТЬБЮ,";

/// Built-in English (US QWERTY) layout.
pub fn english_layout() -> Layout {
    Layout::from_key_strings("en", "English (QWERTY)", "en", EN_UNSHIFTED, EN_SHIFTED)
}

/// Built-in Russian (ЙЦУКЕН) layout.
pub fn russian_layout() -> Layout {
    Layout::from_key_strings("ru", "Русская (ЙЦУКЕН)", "ru", RU_UNSHIFTED, RU_SHIFTED)
}

/// Built-in Ukrainian (ЙЦУКЕН, Unicode) layout.
pub fn ukrainian_layout() -> Layout {
    Layout::from_key_strings("uk", "Українська (ЙЦУКЕН)", "uk", UK_UNSHIFTED, UK_SHIFTED)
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

/// Symbols that commonly start a command, variable, path, or mention in a
/// terminal or chat input.
///
/// A leading key typed in the wrong layout often lands on ordinary prose
/// punctuation: Russian `.` is `/`, `;` is `$`, and `"` is `@`. Converting
/// these only at the start of a token fixes commands such as `.ьщв` -> `/mod`
/// while trailing prose punctuation stays as typed.
pub(crate) fn is_command_prefix_symbol(c: char) -> bool {
    matches!(
        c,
        '/' | '\\' | '~' | '$' | '@' | '#' | '^' | '&' | '|' | '!' | '?' | '%' | '*' | '<' | '>'
    )
}

/// Whether `source` at `text[index..]` is an opening quote with a closing
/// quote later in the same token.
fn is_paired_quote(text: &str, index: usize, source: char) -> bool {
    if !matches!(source, '"' | '\'') {
        return false;
    }
    text[index + source.len_utf8()..]
        .chars()
        .take_while(|c| !c.is_whitespace())
        .any(|c| c == source)
}

fn convert_with(text: &str, map: &CharMap, mode: ConversionMode) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at_token_start = true;
    for (index, source) in text.char_indices() {
        let target = match mode {
            ConversionMode::Strict => {
                let target = map.get(source).unwrap_or(source);
                apply_case(source, target)
            }
            ConversionMode::Text => {
                if source.is_alphabetic() {
                    let target = map.get(source).unwrap_or(source);
                    if target.is_alphabetic() {
                        apply_case(source, target)
                    } else {
                        source
                    }
                } else if at_token_start && !is_paired_quote(text, index, source) {
                    match map.get(source) {
                        Some(target) if target != source && is_command_prefix_symbol(target) => {
                            target
                        }
                        _ => source,
                    }
                } else {
                    source
                }
            }
        };
        out.push(target);
        at_token_start = source.is_whitespace();
    }
    out
}

/// Two layouts and precomputed conversion maps in both directions.
#[derive(Clone, Debug)]
pub struct LayoutPair {
    /// First layout.
    pub a: Layout,
    /// Second layout.
    pub b: Layout,
    a_to_b: CharMap,
    b_to_a: CharMap,
}

impl LayoutPair {
    /// Pair two layouts and precompute both conversion maps.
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

    /// Layout with the given id.
    pub fn layout(&self, id: &str) -> Option<&Layout> {
        if self.a.id == id {
            Some(&self.a)
        } else if self.b.id == id {
            Some(&self.b)
        } else {
            None
        }
    }

    /// The other layout of the pair.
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

    /// Convert a leading token punctuation character when its key on the
    /// target layout produces a command-prefix symbol.
    pub(crate) fn convert_command_prefix(&self, c: char, from: &str) -> Option<char> {
        if c.is_alphanumeric() {
            return None;
        }
        let target = self.convert_char(c, from)?;
        (target != c && is_command_prefix_symbol(target)).then_some(target)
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
    fn can_type_follows_the_layout_keys() {
        let en = english_layout();
        let ru = russian_layout();
        assert!(en.can_type("hello"));
        assert!(!en.can_type("привет"));
        assert!(ru.can_type("Привет"));
        assert!(!ru.can_type("ghbdtn"));
    }

    #[test]
    fn parses_a_layout_definition() {
        let layout = Layout::from_text(
            "\
# test
id = de
name = German
keys = qwertz
shifted = QWERTZ
",
        )
        .unwrap();
        assert_eq!(layout.id, "de");
        assert_eq!(layout.name, "German");
        assert_eq!(layout.language, "de");
        assert_eq!(layout.key_count(), 6);
    }

    #[test]
    fn ignores_a_byte_order_mark() {
        let layout = Layout::from_text("\u{feff}id = x\nkeys = ab\nshifted = AB\n").unwrap();
        assert_eq!(layout.id, "x");
    }

    #[test]
    fn rejects_a_broken_layout_definition() {
        assert!(Layout::from_text("name = x\n").unwrap_err().contains("id"));
        assert!(Layout::from_text("id = x\nkeys = ab\n")
            .unwrap_err()
            .contains("shifted"));
        assert!(Layout::from_text("id = x\nkeys = ab\nshifted = ABC\n")
            .unwrap_err()
            .contains("different lengths"));
        assert!(
            Layout::from_text("id = x\nkeys = ab\nshifted = AB\nmystery = 1\n")
                .unwrap_err()
                .contains("unknown key")
        );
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
    fn known_punto_examples_round_trip() {
        let pair = pair();
        for (typed, expected) in [
            ("ghbdtn", "привет"),
            ("Ghbdtn", "Привет"),
            ("GHBDTN", "ПРИВЕТ"),
            ("rfr ltkf", "как дела"),
            ("ntcn", "тест"),
            ("руддщ", "hello"),
            ("Зщке", "Port"),
        ] {
            let source = if typed.chars().any(|c| c.is_ascii()) {
                "en"
            } else {
                "ru"
            };
            let target = if source == "en" { "ru" } else { "en" };
            assert_eq!(
                pair.convert_from(typed, source, ConversionMode::Text)
                    .unwrap(),
                expected,
                "{typed:?}"
            );
            assert_eq!(
                pair.convert_from(expected, target, ConversionMode::Text)
                    .unwrap(),
                typed,
                "{expected:?}"
            );
        }
    }

    #[test]
    fn ukrainian_layout_maps_common_words() {
        let pair = LayoutPair::new(english_layout(), ukrainian_layout());
        assert_eq!(
            pair.convert_from("ghbdsn", "en", ConversionMode::Strict)
                .unwrap(),
            "привіт"
        );
        assert_eq!(
            pair.convert_from("привіт", "uk", ConversionMode::Strict)
                .unwrap(),
            "ghbdsn"
        );
        assert_eq!(
            pair.convert_from("Ghbdsn, cdsn!", "en", ConversionMode::Text)
                .unwrap(),
            "Привіт, світ!"
        );
    }

    #[test]
    fn german_layout_swaps_the_physical_y_and_z() {
        let german = Layout::from_key_strings(
            "de",
            "Deutsch (QWERTZ)",
            "de",
            "^1234567890ß´qwertzuiopü+#asdfghjklöäyxcvbnm,.-",
            "°!\"§$%&/()=?`QWERTZUIOPÜ*'ASDFGHJKLÖÄYXCVBNM;:_",
        );
        let pair = LayoutPair::new(english_layout(), german);
        // The German `z` sits on the US `y` key, and the other way around.
        assert_eq!(
            pair.convert_from("zuerst", "de", ConversionMode::Text)
                .unwrap(),
            "yuerst"
        );
        assert_eq!(
            pair.convert_from("y", "en", ConversionMode::Text).unwrap(),
            "z"
        );
        assert_eq!(
            pair.convert_from("yuerst", "en", ConversionMode::Text)
                .unwrap(),
            "zuerst"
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
    fn text_mode_converts_leading_command_keys() {
        let pair = pair();
        assert_eq!(
            pair.convert_from(".ьщв", "ru", ConversionMode::Text)
                .unwrap(),
            "/mod"
        );
        assert_eq!(
            pair.convert_from(";РЩЬУ", "ru", ConversionMode::Text)
                .unwrap(),
            "$HOME"
        );
        assert_eq!(
            pair.convert_from("\"гыук", "ru", ConversionMode::Text)
                .unwrap(),
            "@user"
        );
        // Paired quotes and trailing punctuation stay prose.
        assert_eq!(
            pair.convert_from("\"руддщ\"", "ru", ConversionMode::Text)
                .unwrap(),
            "\"hello\""
        );
        assert_eq!(
            pair.convert_from("руддщ.", "ru", ConversionMode::Text)
                .unwrap(),
            "hello."
        );
        // Reverse conversion does not turn an English symbol into Russian
        // prose punctuation.
        assert_eq!(
            pair.convert_from("$ghbdtn", "en", ConversionMode::Text)
                .unwrap(),
            "$привет"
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
