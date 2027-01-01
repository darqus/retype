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
    /// Required score difference when the candidate is a known word and the
    /// typed form is not. Allows more aggressive switching for clear dictionary
    /// hits while keeping the wider margin for noisy trigram matches.
    pub known_word_margin: i32,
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
            // switch_margin is intentionally wide to avoid switching flimsy
            // trigram matches like "etnf" -> "уета". When the candidate is a
            // known dictionary word and the typed form is not, the narrower
            // known_word_margin is used instead, so real words typed in the
            // wrong layout still switch.
            switch_margin: 80,
            known_word_margin: 40,
            early_margin: 120,
            candidate_min_score: 40,
            // Raised from 20: a word may look like plausible trigram salad in
            // the active layout but be a real word in the target layout.
            original_max_score: 80,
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

    /// Whether the curated bundled model file (not Hunspell or user
    /// dictionaries) contains `word`.
    pub fn has_core_word(&self, word: &str, language: &str) -> bool {
        self.lang_index(language)
            .and_then(|index| self.models.get(index))
            .is_some_and(|model| model.has_core_word(word))
    }

    /// Whether either the curated core word list or the full dictionary knows `word`.
    pub fn knows_core(&self, word: &str, language: &str) -> bool {
        self.lang_index(language)
            .and_then(|index| self.models.get(index))
            .is_some_and(|model| model.has_core_word(word) || model.has_word(word))
    }

    /// Add a word to the dictionary of one language.
    ///
    /// Learned words are extended entries, not curated core words, so short
    /// abbreviations do not start looking like real words.
    pub fn learn_word(&mut self, language: &str, word: &str) -> bool {
        let Some(index) = self.lang_index(language) else {
            return false;
        };
        self.models[index].extend_words([word.to_lowercase()]);
        true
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
        // A punctuation key is a letter in the other layout (`,` is `б`), so
        // the typed form alone cannot tell a symbol from a mapped key. Only
        // the converted form can: a mapped key becomes a letter there, while
        // digits, mixed scripts and real symbols survive the mapping.
        if is_conservative(converted) {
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

        let active_model = &self.models[active];
        let target_model = &self.models[target];
        let original = active_model.score(typed);
        let candidate = target_model.score(converted);

        if candidate < self.config.candidate_min_score {
            return Decision::None;
        }
        if original > self.config.original_max_score {
            return Decision::None;
        }

        let margin = candidate - original;
        let target_known =
            target_model.has_word(converted) || target_model.has_common_word(converted);
        let active_known = active_model.has_word(typed) || active_model.has_common_word(typed);
        let required_margin = if target_known && !active_known {
            self.config.known_word_margin
        } else {
            self.config.switch_margin
        };
        if margin < required_margin {
            return Decision::None;
        }

        if !is_final {
            if typed_len < self.config.early_min_len || margin < self.config.early_margin {
                return Decision::None;
            }
            let strong = active_model.has_forbidden_prefix(typed)
                || original <= self.config.early_original_max_score
                // A complete word in the target layout whose active-layout
                // prefix cannot start any word: the last character is the
                // end of the word even without Space. Short words and
                // all-caps abbreviations wait for a boundary.
                || (target_known
                    && !active_known
                    && converted.chars().count() >= 4
                    && !typed.chars().all(char::is_uppercase)
                    && !active_model.has_prefix(typed)
                    && !active_model.has_common_prefix(typed));
            if !strong {
                return Decision::None;
            }
        }

        Decision::Switch { target }
    }
}

/// Best-effort guess that a token is a password or another secret.
///
/// One whitespace-free token of moderate length with a digit, or with mixed
/// case and a symbol. Prose with spaces never matches; a passphrase does.
/// Punctuation alone is not enough: `;` is `ж` on the Russian layout, so a
/// plain word typed in the wrong layout must stay convertible.
pub fn looks_like_password(text: &str) -> bool {
    let text = text.trim();
    let length = text.chars().count();
    if !(6..=256).contains(&length) || text.chars().any(char::is_whitespace) {
        return false;
    }
    let has_letter = text.chars().any(char::is_alphabetic);
    let has_digit = text.chars().any(|c| c.is_ascii_digit());
    let has_upper = text.chars().any(char::is_uppercase);
    let has_lower = text.chars().any(char::is_lowercase);
    let has_symbol = text.chars().any(|c| !c.is_alphanumeric());
    has_letter && (has_digit || (has_upper && has_lower && has_symbol))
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
            if typed == word {
                continue;
            }
            // An edge punctuation sign is trimmed from the token core and
            // would change the comparison; internal punctuation is a mapped
            // letter (`hf,jnftn` is `работает`) and must still switch.
            let internal_only = typed
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
                && typed
                    .chars()
                    .last()
                    .is_some_and(|c| c.is_ascii_alphabetic());
            if !internal_only {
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
    fn dictionary_words_ignore_heuristic_penalties() {
        let detector = Detector::with_extra_words(
            ["aud".to_string()],
            [
                "идея".to_string(),
                "ауди".to_string(),
                "ооо".to_string(),
                "дщерь".to_string(),
            ],
        );
        let en = detector.lang_index("en").unwrap();
        let ru = detector.lang_index("ru").unwrap();

        // Vowel-heavy words, abbreviations, and words with a forbidden bigram
        // are still real dictionary entries in the target layout.
        for (typed, converted) in [
            ("bltz", "идея"),
            ("felb", "ауди"),
            ("jjj", "ооо"),
            ("lothm", "дщерь"),
        ] {
            assert_eq!(
                detector.decide(typed, converted, en, ru, true),
                Decision::Switch { target: ru },
                "{typed} should switch to {converted}"
            );
        }
        // Known English words still stay put.
        assert_eq!(detector.decide("aud", "фгв", en, ru, true), Decision::None);
    }

    #[test]
    fn punctuation_keys_are_letters_after_conversion() {
        let detector = detector();
        let en = detector.lang_index("en").unwrap();
        let ru = detector.lang_index("ru").unwrap();
        // `;` is `ж` on the Russian layout, so the converted form is `может`.
        assert_eq!(
            detector.decide("vj;t", "может", en, ru, true),
            Decision::Switch { target: ru }
        );
        // Digits and real symbols survive the conversion and still block it.
        assert_eq!(
            detector.decide("a1b2", "ф1и2", en, ru, true),
            Decision::None
        );
    }

    /// Words of a Hunspell `.dic` file, or none when it is not installed.
    fn hunspell_words(path: &str) -> Vec<String> {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Vec::new();
        };
        text.lines()
            .skip(1)
            .filter_map(|line| line.split('/').next())
            .map(|word| word.trim().to_lowercase())
            .filter(|word| !word.is_empty() && word.chars().all(char::is_alphabetic))
            .collect()
    }

    /// Manual probe against system Hunspell dictionaries. Ignored because it
    /// depends on distribution-specific paths and is used only to tune the
    /// default thresholds.
    #[test]
    #[ignore]
    fn probe_hunspell_sweep() {
        let ru_system = hunspell_words("/usr/share/hunspell/ru_RU.dic");
        let en_system = hunspell_words("/usr/share/hunspell/en_US.dic");
        let pair = default_pair();
        for (label, extra_en, extra_ru) in [
            ("bundled", Vec::new(), Vec::new()),
            ("system", en_system.clone(), ru_system.clone()),
        ] {
            for config in [
                DetectorConfig::default(),
                DetectorConfig {
                    original_max_score: 80,
                    ..DetectorConfig::default()
                },
                DetectorConfig {
                    original_max_score: 80,
                    switch_margin: 40,
                    ..DetectorConfig::default()
                },
            ] {
                let mut detector = Detector::with_extra_words(extra_en.clone(), extra_ru.clone());
                detector.config = config.clone();
                let en = detector.lang_index("en").unwrap();
                let ru = detector.lang_index("ru").unwrap();
                let mut misses_list = Vec::new();
                let mut checked = 0;
                for word in extra_ru.iter().chain(bundled_words('r').iter()).step_by(7) {
                    if word.chars().count() < 3 {
                        continue;
                    }
                    let typed = pair
                        .convert_from(word, "ru", ConversionMode::Strict)
                        .unwrap();
                    if typed == *word || !typed.chars().all(|c| c.is_ascii_alphabetic()) {
                        continue;
                    }
                    checked += 1;
                    if detector
                        .decide(&typed, word, en, ru, true)
                        .ne(&Decision::Switch { target: ru })
                    {
                        misses_list.push(format!("{typed}->{word}"));
                    }
                }
                let mut wrong = 0;
                for word in extra_en.iter().chain(bundled_words('e').iter()).step_by(7) {
                    if word.chars().count() < 3 {
                        continue;
                    }
                    let converted = pair.convert_from(word, "en", ConversionMode::Text).unwrap();
                    if detector
                        .decide(word, &converted, en, ru, true)
                        .eq(&Decision::Switch { target: ru })
                    {
                        wrong += 1;
                    }
                }
                let intl = pair
                    .convert_from("Intl", "en", ConversionMode::Text)
                    .unwrap();
                let misses = misses_list.len();
                eprintln!(
                    "{label:8} margin={:3} max_score={:3}: misses={misses:3}/{checked:4} wrong={wrong} Intl->{intl:?} {:?} sample={}",
                    config.switch_margin,
                    config.original_max_score,
                    detector.decide("Intl", &intl, en, ru, true),
                    misses_list.join(", ")
                );
            }
        }
        // Full English dictionary wrong-switch check with the best config.
        let en_words = hunspell_words("/usr/share/hunspell/en_US.dic");
        let ru_words = hunspell_words("/usr/share/hunspell/ru_RU.dic");
        let mut detector = Detector::with_extra_words(en_words.clone(), ru_words.clone());
        detector.config = DetectorConfig {
            switch_margin: 40,
            original_max_score: 80,
            ..DetectorConfig::default()
        };
        let en = detector.lang_index("en").unwrap();
        let ru = detector.lang_index("ru").unwrap();
        let mut wrong = 0;
        let mut wrong_list = Vec::new();
        for word in &en_words {
            if word.chars().count() < 3 {
                continue;
            }
            let converted = pair.convert_from(word, "en", ConversionMode::Text).unwrap();
            if detector
                .decide(word, &converted, en, ru, true)
                .eq(&Decision::Switch { target: ru })
            {
                wrong += 1;
                if wrong_list.len() < 20 {
                    wrong_list.push(format!("{word}->{converted}"));
                }
            }
        }
        eprintln!("full en wrong={wrong} sample={}", wrong_list.join(", "));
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
    fn a_word_with_a_layout_punctuation_key_is_not_a_password() {
        // `;` is `ж` on the Russian layout: this is a plain word.
        assert!(!looks_like_password("ghjljk;fq"));
        assert!(!looks_like_password("hello!"));
        assert!(looks_like_password("Passw0rd"));
        assert!(looks_like_password("Xk9#mP"));
        assert!(looks_like_password("Hello!"));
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
    fn early_switch_for_a_known_converted_word_without_active_prefix() {
        let detector = Detector::with_extra_words(["global".to_string()], std::iter::empty());
        let en = detector.lang_index("en").unwrap();
        let ru = detector.lang_index("ru").unwrap();
        // `Пдщифд` -> `Global`; the Russian prefix cannot start a word, so
        // the final letter is enough without waiting for Space.
        assert_eq!(
            detector.decide("Пдщифд", "Global", ru, en, false),
            Decision::Switch { target: en }
        );
        // A valid active-layout prefix is not switched even when a shorter
        // conversion happens to be a known target word.
        let detector = Detector::with_extra_words(["ddt".to_string()], ["ввести".to_string()]);
        let en = detector.lang_index("en").unwrap();
        let ru = detector.lang_index("ru").unwrap();
        assert_eq!(detector.decide("вве", "ddt", ru, en, false), Decision::None);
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
    fn learned_words_join_the_dictionary() {
        let mut detector = Detector::default_ru_en();
        let index = detector.lang_index("ru").unwrap();
        assert!(!detector.models()[index].has_word("сленг"));
        assert!(detector.learn_word("ru", "сленг"));
        assert!(detector.models()[index].has_word("сленг"));
        assert!(!detector.learn_word("xx", "сленг"));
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
