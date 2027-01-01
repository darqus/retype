//! Language models used by the plausibility detector.
//!
//! A model is intentionally small and data-driven: an alphabet, forbidden
//! word prefixes, forbidden character bigrams, and a word list. It is enough
//! to tell `ghbdtn` from `привет` without shipping a large statistical model.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;
use std::sync::OnceLock;

use crate::affix::Affixes;

/// A parse error in a model file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelError {
    /// Line of the model file.
    pub line: usize,
    /// What is wrong.
    pub message: String,
}

impl ModelError {
    fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "model error on line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ModelError {}

/// A compact language model.
#[derive(Clone, Debug)]
pub struct LanguageModel {
    /// Language id such as `en`.
    pub id: String,
    alphabet: HashSet<char>,
    forbidden_prefixes: Vec<String>,
    forbidden_bigrams: HashSet<(char, char)>,
    /// Trigrams that occur in at least one dictionary word. Used to recognize
    /// inflected forms that are not listed verbatim.
    plausible_trigrams: HashSet<u64>,
    /// Trigrams from the `[extra-words]` section. Kept separately so
    /// `extend_words` / `extend_hunspell` do not drop them when rebuilding.
    extra_trigrams: HashSet<u64>,
    /// Sorted words from `[extra-words]`. Used for early-switch completeness
    /// and prefix checks without marking them as dictionary entries.
    extra_words: Vec<String>,
    /// Sorted and deduplicated.
    words: Vec<String>,
    /// The curated entries of the model file, without user dictionaries.
    ///
    /// Short-token decisions use this: a big Hunspell dictionary lists
    /// abbreviations like `F` or `NS` as words, which would make every
    /// two-letter token look like a real word.
    core_words: Vec<String>,
    /// Affix rules from Hunspell `.aff` data, if any.
    affixes: Affixes,
    /// Dictionary stems with their sorted affix flag identifiers, sorted by stem.
    flagged_words: Vec<(String, Vec<u32>)>,
}

impl LanguageModel {
    /// Parse a model from text.
    ///
    /// Sections are `[alphabet]`, `[forbidden-prefixes]`,
    /// `[forbidden-bigrams]`, `[words]`, and `[extra-words]`. `[extra-words]`
    /// only contributes plausible trigrams; its entries are not treated as
    /// dictionary words. `#` starts a comment.
    pub fn from_text(id: impl Into<String>, text: &str) -> Result<Self, ModelError> {
        #[derive(Clone, Copy)]
        enum Section {
            None,
            Alphabet,
            ForbiddenPrefixes,
            ForbiddenBigrams,
            Words,
            /// Words used only to derive plausible trigrams, not recognized as
            /// dictionary entries themselves.
            ExtraWords,
        }

        // Windows editors may add a UTF-8 BOM before the first section.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut section = Section::None;
        let mut alphabet = HashSet::new();
        let mut forbidden_prefixes = Vec::new();
        let mut forbidden_bigrams = HashSet::new();
        let mut words = Vec::new();
        let mut extra_words = Vec::new();

        for (index, raw) in text.lines().enumerate() {
            let line_no = index + 1;
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            {
                section = match name {
                    "alphabet" => Section::Alphabet,
                    "forbidden-prefixes" => Section::ForbiddenPrefixes,
                    "forbidden-bigrams" => Section::ForbiddenBigrams,
                    "words" => Section::Words,
                    "extra-words" => Section::ExtraWords,
                    other => {
                        return Err(ModelError::new(
                            line_no,
                            format!("unknown section `[{other}]`"),
                        ))
                    }
                };
                continue;
            }

            match section {
                Section::None => {
                    return Err(ModelError::new(
                        line_no,
                        "content before the first section header",
                    ))
                }
                Section::Alphabet => {
                    for c in line.chars().filter(|c| !c.is_whitespace()) {
                        alphabet.insert(lower_char(c));
                    }
                }
                Section::ForbiddenPrefixes => {
                    forbidden_prefixes.push(line.to_lowercase());
                }
                Section::ForbiddenBigrams => {
                    let chars: Vec<char> = line.chars().collect();
                    if chars.len() != 2 {
                        return Err(ModelError::new(
                            line_no,
                            "a forbidden bigram must contain exactly two characters",
                        ));
                    }
                    forbidden_bigrams.insert((lower_char(chars[0]), lower_char(chars[1])));
                }
                Section::Words => {
                    words.push(line.to_lowercase());
                }
                Section::ExtraWords => {
                    extra_words.push(line.to_lowercase());
                }
            }
        }

        if alphabet.is_empty() {
            return Err(ModelError::new(0, "the alphabet is empty"));
        }
        words.sort_unstable();
        words.dedup();
        forbidden_prefixes.sort();
        forbidden_prefixes.dedup();
        extra_words.sort_unstable();
        extra_words.dedup();

        let mut model = Self {
            id: id.into(),
            alphabet,
            forbidden_prefixes,
            forbidden_bigrams,
            plausible_trigrams: HashSet::new(),
            extra_trigrams: HashSet::new(),
            extra_words,
            core_words: words.clone(),
            words,
            affixes: Affixes::default(),
            flagged_words: Vec::new(),
        };
        for word in &model.extra_words {
            insert_word_trigrams(&mut model.extra_trigrams, word);
        }
        model.rebuild_trigrams();
        Ok(model)
    }

    /// Size of the alphabet.
    pub fn alphabet_len(&self) -> usize {
        self.alphabet.len()
    }

    /// Number of dictionary words.
    pub fn word_count(&self) -> usize {
        self.words.len()
    }

    /// Add words and keep the list sorted and unique.
    /// Whether the curated model file (not user dictionaries) has `word`.
    pub fn has_core_word(&self, word: &str) -> bool {
        let lower = word.to_lowercase();
        self.core_words
            .binary_search_by(|entry| entry.as_str().cmp(lower.as_str()))
            .is_ok()
    }

    /// The curated words from the model file, without user dictionaries.
    pub fn core_words(&self) -> &[String] {
        &self.core_words
    }

    /// All dictionary words, bundled and from user or system dictionaries.
    pub fn words(&self) -> &[String] {
        &self.words
    }

    /// Common words from the `[extra-words]` section (used for trigram
    /// plausibility and early-switch checks, without being dictionary entries).
    pub fn extra_words(&self) -> &[String] {
        &self.extra_words
    }

    pub fn extend_words(&mut self, words: impl IntoIterator<Item = String>) {
        self.words.extend(words);
        self.words.sort_unstable();
        self.words.dedup();
        self.rebuild_trigrams();
    }

    /// Add a Hunspell dictionary with its affix rules.
    ///
    /// The stems are added to the word list and kept with their flags, so
    /// [`has_word`](Self::has_word) also accepts inflected forms without
    /// expanding every form in memory. The first affix file wins; later
    /// dictionaries reuse its flag mapping.
    pub fn extend_hunspell(&mut self, dictionary: &str, affix_file: &str) -> usize {
        if self.affixes.is_empty() {
            self.affixes = Affixes::parse(affix_file);
        }
        let entries = self.affixes.dictionary(dictionary);
        let count = entries.len();
        self.extend_words(entries.iter().map(|(word, _)| word.clone()));
        self.flagged_words.extend(entries);
        self.flagged_words.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        // A stem can be listed more than once with different flags.
        self.flagged_words.dedup_by(|later, kept| {
            if later.0 == kept.0 {
                kept.1.extend_from_slice(&later.1);
                kept.1.sort_unstable();
                kept.1.dedup();
                true
            } else {
                false
            }
        });
        count
    }

    fn rebuild_trigrams(&mut self) {
        self.plausible_trigrams.clear();
        for word in &self.words {
            insert_word_trigrams(&mut self.plausible_trigrams, word);
        }
        self.plausible_trigrams
            .extend(self.extra_trigrams.iter().copied());
    }

    fn all_trigrams_plausible(&self, chars: &[char]) -> bool {
        chars.windows(3).all(|window| {
            self.plausible_trigrams
                .contains(&encode_trigram(window[0], window[1], window[2]))
        })
    }

    /// Whether the dictionary contains the word (case-insensitive).
    pub fn has_word(&self, word: &str) -> bool {
        self.has_word_lower(&word.to_lowercase())
    }

    /// Whether a character belongs to this language's alphabet.
    pub fn in_alphabet(&self, c: char) -> bool {
        self.alphabet
            .contains(&c.to_lowercase().next().unwrap_or(c))
    }

    /// Closest dictionary word at edit distance one, when the choice is
    /// unambiguous.
    ///
    /// Same-length candidates (substitution or transposition) are preferred
    /// over insertions/deletions, so `звукт` prefers `звуки` over `звук`.
    pub fn nearest_word(&self, word: &str) -> Option<String> {
        let chars: Vec<char> = word.to_lowercase().chars().collect();
        if chars.len() < 3 {
            return None;
        }

        let mut same_length = Vec::new();
        let mut other = Vec::new();
        let mut transposed = Vec::new();

        for index in 0..chars.len() {
            for &letter in &self.alphabet {
                if letter == chars[index] {
                    continue;
                }
                let mut candidate = chars.clone();
                candidate[index] = letter;
                let candidate: String = candidate.into_iter().collect();
                if self.listed_lower(&candidate) {
                    same_length.push(candidate);
                }
            }
        }
        for index in 0..chars.len().saturating_sub(1) {
            if chars[index] == chars[index + 1] {
                continue;
            }
            let mut candidate = chars.clone();
            candidate.swap(index, index + 1);
            let candidate: String = candidate.into_iter().collect();
            if self.listed_lower(&candidate) {
                transposed.push(candidate.clone());
                same_length.push(candidate);
            }
        }
        for index in 0..chars.len() {
            let mut candidate = chars.clone();
            candidate.remove(index);
            let candidate: String = candidate.into_iter().collect();
            if self.listed_lower(&candidate) {
                other.push(candidate);
            }
        }
        for index in 0..=chars.len() {
            for &letter in &self.alphabet {
                let mut candidate = chars.clone();
                candidate.insert(index, letter);
                let candidate: String = candidate.into_iter().collect();
                if self.listed_lower(&candidate) {
                    other.push(candidate);
                }
            }
        }

        // Two swapped adjacent letters are almost always the intended word,
        // and large dictionaries make every typo look ambiguous otherwise.
        transposed.sort_unstable();
        transposed.dedup();
        if transposed.len() == 1 {
            return transposed.pop();
        }

        same_length.sort_unstable();
        same_length.dedup();
        if same_length.len() == 1 {
            return same_length.pop();
        }
        if same_length.is_empty() {
            other.sort_unstable();
            other.dedup();
            if other.len() == 1 {
                return other.pop();
            }
        }
        None
    }

    /// Whether a dictionary word starts with the prefix (case-insensitive).
    pub fn has_prefix(&self, prefix: &str) -> bool {
        self.has_prefix_lower(&prefix.to_lowercase())
    }

    /// Whether one of the `[extra-words]` entries is exactly this word.
    pub fn has_common_word(&self, word: &str) -> bool {
        let lower = word.to_lowercase();
        self.extra_words
            .binary_search_by(|entry| entry.as_str().cmp(lower.as_str()))
            .is_ok()
    }

    /// Whether one of the `[extra-words]` entries starts with the prefix.
    pub fn has_common_prefix(&self, prefix: &str) -> bool {
        let lower = prefix.to_lowercase();
        let index = self
            .extra_words
            .partition_point(|word| word.as_str() < lower.as_str());
        self.extra_words
            .get(index)
            .is_some_and(|word| word.starts_with(lower.as_str()))
    }

    /// Whether the prefix is impossible in this language (case-insensitive).
    pub fn has_forbidden_prefix(&self, word: &str) -> bool {
        self.has_forbidden_prefix_lower(&word.to_lowercase())
    }

    /// Whether the word list contains the word verbatim.
    ///
    /// Unlike [`has_word_lower`](Self::has_word_lower) this ignores affixed
    /// forms: nearest-word correction stays conservative, because affixes
    /// generate many obscure forms (`eth` from `e` + `th`).
    fn listed_lower(&self, word: &str) -> bool {
        self.words
            .binary_search_by(|entry| entry.as_str().cmp(word))
            .is_ok()
    }

    fn has_word_lower(&self, word: &str) -> bool {
        if self
            .words
            .binary_search_by(|entry| entry.as_str().cmp(word))
            .is_ok()
        {
            return true;
        }
        self.affixes.contains(word, |stem, flag| {
            self.flagged_words
                .binary_search_by(|(entry, _)| entry.as_str().cmp(stem))
                .ok()
                .is_some_and(|index| self.flagged_words[index].1.binary_search(&flag).is_ok())
        })
    }

    fn has_prefix_lower(&self, prefix: &str) -> bool {
        let index = self.words.partition_point(|word| word.as_str() < prefix);
        self.words
            .get(index)
            .is_some_and(|word| word.starts_with(prefix))
    }

    fn has_forbidden_prefix_lower(&self, word: &str) -> bool {
        self.forbidden_prefixes
            .iter()
            .any(|prefix| word.starts_with(prefix))
    }

    /// Plausibility score. Higher is more plausible. The absolute value is
    /// not meaningful; only comparisons between models on the same text are.
    pub fn score(&self, word: &str) -> i32 {
        if word.is_empty() {
            return 0;
        }
        let lower: Cow<'_, str> = if word.chars().any(char::is_uppercase) {
            Cow::Owned(word.to_lowercase())
        } else {
            Cow::Borrowed(word)
        };

        // Tokens are short; keep them on the stack instead of allocating.
        const MAX: usize = 64;
        let mut storage = ['\0'; MAX];
        let mut len = 0;
        for c in lower.chars() {
            if len == MAX {
                break;
            }
            storage[len] = c;
            len += 1;
        }
        let chars = &storage[..len];

        let mut score = 0i32;
        if self.has_forbidden_prefix_lower(&lower) {
            score -= 120;
        }

        let unknown = chars.iter().filter(|c| !self.alphabet.contains(c)).count();
        // A dictionary word is plausible by definition; heuristic penalties
        // (vowel balance, doubled first letter, forbidden bigrams) must not
        // cancel the dictionary bonus for real borrowings and abbreviations.
        if self.has_word_lower(&lower) {
            return 120 - (unknown as i32) * 40;
        }
        score -= (unknown as i32) * 40;

        let bad_bigrams = chars
            .windows(2)
            .filter(|pair| self.forbidden_bigrams.contains(&(pair[0], pair[1])))
            .count();
        score -= (bad_bigrams as i32) * 25;

        if is_vowel_heavy(chars) {
            score -= 40;
        }

        // No word begins with the same letter twice ("ппочту"): a conversion
        // that produces one is almost certainly wrong.
        if len > 1 && chars[0] == chars[1] && chars[0].is_alphabetic() {
            score -= 50;
        }

        // Penalize implausible vowel/consonant runs.
        let mut run = 0usize;
        let mut previous_vowel: Option<bool> = None;
        for &c in chars {
            if !c.is_alphabetic() {
                continue;
            }
            let vowel = is_vowel(c);
            if previous_vowel == Some(vowel) {
                run += 1;
            } else {
                run = 1;
                previous_vowel = Some(vowel);
            }
            if (vowel && run > 3) || (!vowel && run > 4) {
                score -= 10;
            }
        }

        let mut bonus = if self.has_prefix_lower(&lower) { 30 } else { 0 };
        if len >= 4 && self.all_trigrams_plausible(chars) {
            // Likely an inflected form of a known word; this must be able
            // to override the weaker prefix bonus.
            bonus = bonus.max(80);
        }
        if bonus == 0 && len >= 4 {
            score -= 5;
        }
        score += bonus;

        score
    }
}

fn insert_word_trigrams(trigrams: &mut HashSet<u64>, word: &str) {
    let chars: Vec<char> = word.chars().collect();
    for window in chars.windows(3) {
        trigrams.insert(encode_trigram(window[0], window[1], window[2]));
    }
}

fn encode_trigram(a: char, b: char, c: char) -> u64 {
    ((a as u64) << 42) | ((b as u64) << 21) | (c as u64)
}

fn lower_char(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn is_vowel_heavy(chars: &[char]) -> bool {
    let vowels = chars
        .iter()
        .filter(|c| c.is_alphabetic() && is_vowel(**c))
        .count();
    let consonants = chars
        .iter()
        .filter(|c| c.is_alphabetic() && !is_vowel(**c))
        .count();
    vowels > consonants + 1
}

fn is_vowel(c: char) -> bool {
    matches!(
        c,
        'а' | 'е'
            | 'ё'
            | 'и'
            | 'і'
            | 'ї'
            | 'о'
            | 'у'
            | 'ы'
            | 'э'
            | 'є'
            | 'ю'
            | 'я'
            // Latin vowels, including the accented forms of common
            // European layouts.
            | 'a' | 'e' | 'i' | 'o' | 'u' | 'y'
            | 'ä' | 'å' | 'æ' | 'ą'
            | 'è' | 'é' | 'ê' | 'ë' | 'ę' | 'ė'
            | 'ì' | 'í' | 'î' | 'ï' | 'į'
            | 'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ő'
            | 'ù' | 'ú' | 'û' | 'ü' | 'ű' | 'ų'
            | 'ý' | 'ÿ' | 'œ'
    )
}

/// Provider of language models for the detector.
///
/// A production loader searches bundled models first, then user-supplied
/// model files in `~/.config/retype/models`. For tests a simple closure or
/// a map is enough.
pub trait ModelProvider {
    /// Return the model for a language tag such as `en` or `ru`.
    fn model_for(&self, language: &str) -> Option<LanguageModel>;
}

/// A provider backed by a map.
impl ModelProvider for std::collections::HashMap<String, LanguageModel> {
    fn model_for(&self, language: &str) -> Option<LanguageModel> {
        self.get(language).cloned()
    }
}

/// A provider that only knows the bundled English and Russian models.
pub struct BundledModels;

impl ModelProvider for BundledModels {
    fn model_for(&self, language: &str) -> Option<LanguageModel> {
        bundled_model(language).cloned()
    }
}

/// The bundled model for a language, if one exists.
pub fn bundled_model(language: &str) -> Option<&'static LanguageModel> {
    match language {
        "en" => Some(english_model()),
        "ru" => Some(russian_model()),
        "uk" => Some(ukrainian_model()),
        _ => None,
    }
}

/// Built-in English model.
pub fn english_model() -> &'static LanguageModel {
    static MODEL: OnceLock<LanguageModel> = OnceLock::new();
    MODEL.get_or_init(|| {
        LanguageModel::from_text("en", include_str!("../data/en.txt"))
            .expect("built-in English model is valid")
    })
}

/// Built-in Russian model.
pub fn russian_model() -> &'static LanguageModel {
    static MODEL: OnceLock<LanguageModel> = OnceLock::new();
    MODEL.get_or_init(|| {
        LanguageModel::from_text("ru", include_str!("../data/ru.txt"))
            .expect("built-in Russian model is valid")
    })
}

/// Built-in Ukrainian model.
pub fn ukrainian_model() -> &'static LanguageModel {
    static MODEL: OnceLock<LanguageModel> = OnceLock::new();
    MODEL.get_or_init(|| {
        LanguageModel::from_text("uk", include_str!("../data/uk.txt"))
            .expect("built-in Ukrainian model is valid")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
[alphabet]
abc
[forbidden-prefixes]
x
[forbidden-bigrams]
ab
[words]
cab
back
";

    #[test]
    fn ignores_a_byte_order_mark() {
        let model = LanguageModel::from_text("en", &format!("\u{feff}{SAMPLE}")).unwrap();
        assert!(model.has_word("cab"));
    }

    #[test]
    fn a_leading_double_letter_is_penalized() {
        let ru = russian_model();
        assert!(ru.score("ппочту") < ru.score("почту"));
    }

    #[test]
    fn parses_sections() {
        let model = LanguageModel::from_text("test", SAMPLE).unwrap();
        assert_eq!(model.alphabet_len(), 3);
        assert_eq!(model.word_count(), 2);
        assert!(model.has_word("CAB"));
        assert!(model.has_prefix("ba"));
        assert!(model.has_forbidden_prefix("xyz"));
    }

    #[test]
    fn accented_latin_vowels_count_as_vowels() {
        for vowel in ['ä', 'ö', 'ü', 'é', 'ą', 'œ'] {
            assert!(is_vowel(vowel), "{vowel:?}");
        }
        for consonant in ['ß', 'ñ', 'ç'] {
            assert!(!is_vowel(consonant), "{consonant:?}");
        }
    }

    #[test]
    fn unknown_section_is_an_error() {
        let error = LanguageModel::from_text("test", "[nope]\nabc\n").unwrap_err();
        assert_eq!(error.line, 1);
        assert!(error.message.contains("unknown section"));
    }

    #[test]
    fn content_before_section_is_an_error() {
        let error = LanguageModel::from_text("test", "abc\n").unwrap_err();
        assert_eq!(error.line, 1);
    }

    #[test]
    fn bigram_must_have_two_chars() {
        let error = LanguageModel::from_text("test", "[alphabet]\nab\n[forbidden-bigrams]\nabc\n")
            .unwrap_err();
        assert_eq!(error.line, 4);
    }

    #[test]
    fn empty_alphabet_is_an_error() {
        let error = LanguageModel::from_text("test", "[words]\nabc\n").unwrap_err();
        assert!(error.message.contains("alphabet"));
    }

    #[test]
    fn built_in_models_load() {
        assert!(english_model().word_count() > 10);
        assert!(russian_model().word_count() > 10);
        assert!(english_model().has_word("hello"));
        assert!(russian_model().has_word("привет"));
    }

    #[test]
    fn bundled_ukrainian_model_is_available() {
        let model = ukrainian_model();
        assert_eq!(model.id, "uk");
        assert!(model.in_alphabet('і'));
        assert!(model.in_alphabet('ґ'));
        assert!(model.in_alphabet('є'));
        assert!(model.in_alphabet('ї'));
        assert!(!model.in_alphabet('ы'));
        assert!(model.has_word("привіт"));
        assert!(model.score("привіт") > model.score("привет"));
        assert!(bundled_model("uk").is_some());
    }

    #[test]
    fn extend_words_updates_lookup_and_trigrams() {
        let mut model = english_model().clone();
        assert!(!model.has_word("qqzz"));
        model.extend_words(["qqzz".to_string()]);
        assert!(model.has_word("qqzz"));
        assert!(model.all_trigrams_plausible(&['q', 'q', 'z', 'z']));
    }

    #[test]
    fn hunspell_with_more_than_sixty_four_flags_resolves_exact_flags() {
        let mut aff = String::new();
        for i in 0..75u32 {
            let flag = char::from_u32(0x100 + i).unwrap();
            aff.push_str(&format!("SFX {flag} Y 1\nSFX {flag} 0 x{i} .\n"));
        }
        let f0 = char::from_u32(0x100).unwrap();
        let f64 = char::from_u32(0x100 + 64).unwrap();
        let f10 = char::from_u32(0x100 + 10).unwrap();
        let dic = format!("3\nalpha/{f0}\nbeta/{f64}\nalpha/{f10}\n");

        let mut model = LanguageModel::from_text("en", SAMPLE).unwrap();
        assert_eq!(model.extend_hunspell(&dic, &aff), 3);
        assert!(model.has_word("alphax0"));
        assert!(model.has_word("alphax10"));
        assert!(model.has_word("betax64"));
        assert!(
            !model.has_word("alphax64"),
            "flag #64 must not alias flag #0"
        );
        assert!(!model.has_word("betax0"), "flag #0 must not alias flag #64");
    }

    #[test]
    fn nearest_word_prefers_same_length() {
        let mut model = russian_model().clone();
        model.extend_words(["звуки".to_string(), "звук".to_string()]);
        assert_eq!(model.nearest_word("звукт").as_deref(), Some("звуки"));
    }

    #[test]
    fn nearest_word_prefers_a_unique_transposition() {
        let mut model = english_model().clone();
        model.extend_words(["the".to_string(), "ten".to_string(), "tea".to_string()]);
        assert_eq!(model.nearest_word("teh").as_deref(), Some("the"));
    }

    #[test]
    fn nearest_word_is_none_when_ambiguous() {
        let mut model = russian_model().clone();
        model.extend_words(["звуки".to_string(), "звука".to_string(), "звук".to_string()]);
        assert_eq!(model.nearest_word("звукт"), None);
    }

    #[test]
    fn in_alphabet_checks_language_script() {
        assert!(english_model().in_alphabet('A'));
        assert!(!english_model().in_alphabet('п'));
        assert!(russian_model().in_alphabet('П'));
        assert!(!russian_model().in_alphabet('a'));
    }

    #[test]
    fn vowel_heavy_words_are_flagged() {
        assert!(is_vowel_heavy(&['у', 'е', 'т', 'а']));
        assert!(!is_vowel_heavy(&['д', 'е', 'л', 'а']));
        assert!(!is_vowel_heavy(&['п', 'р', 'и', 'в', 'е', 'т']));
    }

    #[test]
    fn plausible_scores_higher_than_garbage() {
        let ru = russian_model();
        assert!(ru.score("привет") > ru.score("ьщктштп"));
        let en = english_model();
        assert!(en.score("hello") > en.score("ghbdtn"));
    }
}
