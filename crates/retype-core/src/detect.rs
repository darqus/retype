//! Plausibility detector.
//!
//! The detector compares how plausible the typed token is in the active
//! language with how plausible its converted form is in the target language.
//! It is deliberately conservative: ambiguous, credential-like, and
//! identifier-like tokens are never switched automatically.

use crate::model::{english_model, russian_model, LanguageModel};

/// Result of a detection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Keep the text as typed.
    None,
    /// Convert the token and switch to another layout.
    Switch {
        /// Index of the target language in the detector.
        target: usize,
    },
}

/// Tunable thresholds for the detector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectorConfig {
    /// Tokens shorter than this are never switched.
    pub min_token_len: usize,
    /// Minimum length for a decision before the word boundary.
    pub early_min_len: usize,
    /// Required score difference between candidate and typed form.
    pub switch_margin: i32,
    /// Required score difference for an early decision.
    pub early_margin: i32,
    /// The candidate must score at least this much.
    pub candidate_min_score: i32,
    /// The typed form must score at most this much.
    pub original_max_score: i32,
    /// An early decision also needs the typed form to be this bad or worse.
    pub early_original_max_score: i32,
}

impl Default for DetectorConfig {
    fn default() -> Self {
        Self {
            min_token_len: 2,
            early_min_len: 3,
            switch_margin: 80,
            early_margin: 120,
            candidate_min_score: 40,
            original_max_score: 20,
            early_original_max_score: -80,
        }
    }
}

/// Compares a token against its converted form using two language models.
#[derive(Clone, Debug)]
pub struct Detector {
    models: Vec<LanguageModel>,
    config: DetectorConfig,
}

impl Detector {
    /// Detector over the given language models.
    pub fn new(models: Vec<LanguageModel>, config: DetectorConfig) -> Self {
        Self { models, config }
    }

    /// Detector with the built-in English and Russian models.
    pub fn default_ru_en() -> Self {
        Self::new(
            vec![english_model().clone(), russian_model().clone()],
            DetectorConfig::default(),
        )
    }

    /// Detector with extra dictionary words for English and Russian.
    pub fn with_extra_words(
        english: impl IntoIterator<Item = String>,
        russian: impl IntoIterator<Item = String>,
    ) -> Self {
        let mut english_model = english_model().clone();
        english_model.extend_words(english);
        let mut russian_model = russian_model().clone();
        russian_model.extend_words(russian);
        Self::new(
            vec![english_model, russian_model],
            DetectorConfig::default(),
        )
    }

    /// The thresholds in use.
    pub fn config(&self) -> &DetectorConfig {
        &self.config
    }

    /// The language models in use.
    pub fn models(&self) -> &[LanguageModel] {
        &self.models
    }

    /// Index of a language in this detector, for example `"ru"`.
    pub fn lang_index(&self, language: &str) -> Option<usize> {
        self.models.iter().position(|model| model.id == language)
    }

    /// Whether the model for `language` knows `word`.
    pub fn knows(&self, word: &str, language: &str) -> bool {
        self.lang_index(language)
            .and_then(|index| self.models.get(index))
            .is_some_and(|model| model.has_word(word))
    }

    /// Suggest a typo fix in the active language, if the word is unknown and
    /// has a single plausible neighbor.
    pub fn correct(&self, word: &str, active: usize) -> Option<String> {
        let model = self.models.get(active)?;
        if word.chars().count() < 3 || !word.chars().all(char::is_alphabetic) {
            return None;
        }
        if !word.chars().all(|c| model.in_alphabet(c)) {
            return None;
        }
        if model.has_word(word) {
            return None;
        }
        model.nearest_word(word)
    }

    /// Decide whether `typed` should be replaced by `converted`.
    ///
    /// `active` and `target` are model indices. `is_final` is true when the
    /// token ended at a word boundary.
    pub fn decide(
        &self,
        typed: &str,
        converted: &str,
        active: usize,
        target: usize,
        is_final: bool,
    ) -> Decision {
        if active == target || active >= self.models.len() || target >= self.models.len() {
            return Decision::None;
        }
        let typed_len = typed.chars().count();
        if is_conservative(typed) || is_conservative(converted) {
            return Decision::None;
        }
        // One or two complete letters: the score gates are too coarse there
        // ("f" gets a prefix bonus, "ns" is short), so the dictionaries alone
        // decide. A real short word stays, an impossible one becomes the
        // other layout's word ("f ns" -> "а ты").
        if is_final && typed_len <= 2 {
            let original_known = self.models[active].has_core_word(typed);
            let candidate_known = self.models[target].has_core_word(converted);
            if !original_known && candidate_known {
                return Decision::Switch { target };
            }
            return Decision::None;
        }
        if typed_len < self.config.min_token_len {
            return Decision::None;
        }

        let original = self.models[active].score(typed);
        let candidate = self.models[target].score(converted);

        if candidate < self.config.candidate_min_score {
            return Decision::None;
        }
        if original > self.config.original_max_score {
            return Decision::None;
        }

        let margin = candidate - original;
        if margin < self.config.switch_margin {
            return Decision::None;
        }

        if !is_final {
            if typed_len < self.config.early_min_len || margin < self.config.early_margin {
                return Decision::None;
            }
            let strong = self.models[active].has_forbidden_prefix(typed)
                || original <= self.config.early_original_max_score;
            if !strong {
                return Decision::None;
            }
        }

        Decision::Switch { target }
    }
}

/// Heuristic for tokens that must never be switched automatically.
fn is_conservative(token: &str) -> bool {
    let mut has_digit = false;
    let mut has_symbol = false;
    let mut has_latin = false;
    let mut has_cyrillic = false;
    let mut seen_lowercase = false;
    let mut suspicious_uppercase = false;

    for c in token.chars() {
        if c.is_ascii_digit() {
            has_digit = true;
            continue;
        }
        if c.is_alphabetic() {
            if c.is_ascii() {
                has_latin = true;
            } else if ('\u{0400}'..='\u{04FF}').contains(&c) {
                has_cyrillic = true;
            }
            if c.is_uppercase() && seen_lowercase {
                suspicious_uppercase = true;
            }
            if c.is_lowercase() {
                seen_lowercase = true;
            }
            continue;
        }
        // Hyphens and apostrophes are normal inside words.
        if matches!(c, '-' | '\'') {
            continue;
        }
        has_symbol = true;
    }

    has_digit || has_symbol || (has_latin && has_cyrillic) || suspicious_uppercase
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{default_pair, ConversionMode};

    fn detector() -> Detector {
        Detector::default_ru_en()
    }

    fn decide(typed: &str, active_layout: &str, target_layout: &str, is_final: bool) -> Decision {
        let converted = default_pair()
            .convert_from(typed, active_layout, ConversionMode::Text)
            .unwrap();
        let detector = detector();
        let active = detector.lang_index(active_layout).unwrap();
        let target = detector.lang_index(target_layout).unwrap();
        detector.decide(typed, &converted, active, target, is_final)
    }

    fn switch(target: &str) -> Decision {
        let detector = detector();
        Decision::Switch {
            target: detector.lang_index(target).unwrap(),
        }
    }

    #[test]
    fn short_words_switch_by_word_knowledge() {
        // "f ns" is meant to be "а ты": scores are too coarse for one or
        // two letters, so only the dictionaries decide.
        assert_eq!(decide("f", "en", "ru", true), switch("ru"));
        assert_eq!(decide("ns", "en", "ru", true), switch("ru"));
        assert_eq!(decide("yt", "en", "ru", true), switch("ru"));
        // Real one- and two-letter English words stay.
        assert_eq!(decide("a", "en", "ru", true), Decision::None);
        assert_eq!(decide("i", "en", "ru", true), Decision::None);
        assert_eq!(decide("to", "en", "ru", true), Decision::None);
        assert_eq!(decide("is", "en", "ru", true), Decision::None);
        // Before the word ends the normal gates still apply.
        assert_eq!(decide("f", "en", "ru", false), Decision::None);
    }

    #[test]
    fn probe_all_short_tokens() {
        let detector = detector();
        let en = detector.lang_index("en").unwrap();
        let ru = detector.lang_index("ru").unwrap();
        let pair = default_pair();
        let mut switches = Vec::new();
        let letters: Vec<char> = ('a'..='z').collect();
        let mut tokens: Vec<String> = letters.iter().map(|c| c.to_string()).collect();
        for a in &letters {
            for b in &letters {
                tokens.push(format!("{a}{b}"));
            }
        }
        for typed in &tokens {
            let converted = pair
                .convert_from(typed, "en", ConversionMode::Text)
                .unwrap();
            if detector.decide(typed, &converted, en, ru, true) == switch("ru") {
                switches.push(format!("{typed}->{converted}"));
            }
        }
        eprintln!(
            "switched {} of {}: {}",
            switches.len(),
            tokens.len(),
            switches.join(" ")
        );
    }

    /// Words of a bundled model file.
    fn bundled_words(kind: char) -> Vec<String> {
        let text = match kind {
            'e' => include_str!("../data/en.txt"),
            _ => include_str!("../data/ru.txt"),
        };
        let mut in_words = false;
        let mut words = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_words = line == "[words]";
            } else if in_words && !line.is_empty() && !line.starts_with('#') {
                words.push(line.to_string());
            }
        }
        words
    }

    #[test]
    fn sweep_bundled_dictionary() {
        let detector = detector();
        let pair = default_pair();
        let en = detector.lang_index("en").unwrap();
        let ru = detector.lang_index("ru").unwrap();

        let mut misses = Vec::new();
        for word in bundled_words('r') {
            // Every length: the one- and two-letter words are the riskiest.
            if word.is_empty() || !word.chars().all(char::is_alphabetic) {
                continue;
            }
            // Strict: the physical key, punctuation included, as typed.
            let typed = pair
                .convert_from(&word, "ru", ConversionMode::Strict)
                .unwrap();
            // Only pure Latin tokens: an edge punctuation sign would be
            // trimmed from the token core and change the comparison.
            if typed == word || !typed.chars().all(|c| c.is_ascii_alphabetic()) {
                continue;
            }
            if detector.decide(&typed, &word, en, ru, true) != switch("ru") {
                misses.push(format!("{typed} (want {word})"));
            }
        }
        let mut wrong = Vec::new();
        for word in bundled_words('e') {
            if word.chars().count() < 3 || !word.chars().all(char::is_alphabetic) {
                continue;
            }
            let converted = pair
                .convert_from(&word, "en", ConversionMode::Text)
                .unwrap();
            if detector.decide(&word, &converted, en, ru, true) == switch("ru") {
                wrong.push(format!("{word} -> {converted}"));
            }
        }
        assert!(misses.is_empty(), "not switched: {misses:?}");
        assert!(wrong.is_empty(), "wrongly switched: {wrong:?}");
    }

    #[test]
    fn switches_wrong_english_layout() {
        assert_eq!(decide("ghbdtn", "en", "ru", true), switch("ru"));
    }

    #[test]
    fn switches_wrong_russian_layout() {
        assert_eq!(decide("руддщ", "ru", "en", true), switch("en"));
    }

    #[test]
    fn keeps_correct_russian() {
        assert_eq!(decide("привет", "ru", "en", true), Decision::None);
    }

    #[test]
    fn keeps_correct_english() {
        assert_eq!(decide("hello", "en", "ru", true), Decision::None);
    }

    #[test]
    fn switches_windows_example() {
        assert_eq!(decide("Цштвщцы", "ru", "en", true), switch("en"));
    }

    #[test]
    fn switches_short_good_example() {
        assert_eq!(decide("пщщв", "ru", "en", true), switch("en"));
    }

    #[test]
    fn switches_to_plausible_inflected_candidate() {
        let converted = default_pair()
            .convert_from("ltkf", "en", ConversionMode::Text)
            .unwrap();
        assert_eq!(converted, "дела");
        let detector = Detector::with_extra_words(std::iter::empty(), ["дела".to_string()]);
        let en = detector.lang_index("en").unwrap();
        let ru = detector.lang_index("ru").unwrap();
        assert_eq!(
            detector.decide("ltkf", &converted, en, ru, true),
            Decision::Switch { target: ru }
        );
    }

    #[test]
    fn rejects_vowel_heavy_conversion_but_keeps_real_words() {
        let russian = LanguageModel::from_text(
            "ru",
            "[alphabet]\nабвгдеёжзийклмнопрстуфхцчшщъыьэюя\n[words]\nдует\nконфета\nделать\n",
        )
        .unwrap();
        let detector = Detector::new(
            vec![english_model().clone(), russian],
            DetectorConfig::default(),
        );
        let en = 0;
        let ru = 1;
        assert_eq!(
            detector.decide("etnf", "уета", en, ru, true),
            Decision::None
        );
        assert_eq!(
            detector.decide("ltkf", "дела", en, ru, true),
            Decision::Switch { target: ru }
        );
    }

    #[test]
    fn keeps_ambiguous_both_low() {
        assert_eq!(decide("zzzz", "en", "ru", true), Decision::None);
    }

    #[test]
    fn refuses_password_like() {
        assert_eq!(decide("Passw0rd", "en", "ru", true), Decision::None);
    }

    #[test]
    fn refuses_url() {
        assert_eq!(
            decide("https://example.com", "en", "ru", true),
            Decision::None
        );
    }

    #[test]
    fn refuses_mixed_script() {
        assert_eq!(decide("привet", "ru", "en", true), Decision::None);
    }

    #[test]
    fn early_switch_with_strong_evidence() {
        assert_eq!(decide("ьщктштп", "ru", "en", false), switch("en"));
    }

    #[test]
    fn no_early_switch_for_plausible_prefix() {
        assert_eq!(decide("прив", "ru", "en", false), Decision::None);
    }

    #[test]
    fn no_early_switch_without_candidate_confidence() {
        assert_eq!(decide("ghbd", "en", "ru", false), Decision::None);
    }

    #[test]
    fn conservative_shapes() {
        assert!(is_conservative("Passw0rd"));
        assert!(is_conservative("user@example.com"));
        assert!(is_conservative("https://example.com"));
        assert!(is_conservative("привet"));
        assert!(is_conservative("iPhone"));
        assert!(!is_conservative("Привет"));
        assert!(!is_conservative("ПРИВЕТ"));
        assert!(!is_conservative("Hello"));
        assert!(!is_conservative("по-русски"));
    }

    #[test]
    fn min_length_is_respected() {
        assert_eq!(decide("я", "ru", "en", true), Decision::None);
    }

    #[test]
    fn same_language_is_rejected() {
        let detector = detector();
        let index = detector.lang_index("en").unwrap();
        assert_eq!(
            detector.decide("ghbdtn", "привет", index, index, true),
            Decision::None
        );
    }
}
