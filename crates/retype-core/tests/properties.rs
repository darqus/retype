//! Dependency-free property-style tests using a small deterministic PRNG.

use retype_core::detect::Decision;
use retype_core::prelude::*;

fn next(state: &mut u64) -> u32 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*state >> 33) as u32
}

fn pick(state: &mut u64, alphabet: &str) -> char {
    let count = alphabet.chars().count();
    alphabet
        .chars()
        .nth((next(state) as usize) % count)
        .unwrap()
}

fn random_text(state: &mut u64, alphabet: &str, max_len: usize) -> String {
    let len = (next(state) as usize) % (max_len + 1);
    (0..len).map(|_| pick(state, alphabet)).collect()
}

#[test]
fn layout_round_trip_for_letters() {
    let pair = default_pair();
    let alphabet = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut state = 42;
    for _ in 0..2_000 {
        let original = random_text(&mut state, alphabet, 24);
        let converted = pair
            .convert_from(&original, "en", ConversionMode::Text)
            .unwrap();
        let back = pair
            .convert_from(&converted, "ru", ConversionMode::Text)
            .unwrap();
        assert_eq!(back, original, "round trip failed for {original:?}");
    }
}

#[test]
fn layout_round_trip_for_cyrillic() {
    let pair = default_pair();
    let alphabet = "абвгдеёжзийклмнопрстуфхцчшщъыьэюяАБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ";
    let mut state = 84;
    for _ in 0..2_000 {
        let original = random_text(&mut state, alphabet, 24);
        let converted = pair
            .convert_from(&original, "ru", ConversionMode::Text)
            .unwrap();
        let back = pair
            .convert_from(&converted, "en", ConversionMode::Text)
            .unwrap();
        assert_eq!(
            back, original,
            "Cyrillic round trip failed for {original:?}"
        );
    }
}

#[test]
fn buffer_never_exceeds_its_limit() {
    let limit = 8;
    let mut buffer = TokenBuffer::new(limit);
    let alphabet = "abc ,.!?-_@:/\\ 123Привет";
    let mut state = 7;
    for _ in 0..20_000 {
        let c = pick(&mut state, alphabet);
        if let Some(token) = buffer.push(c) {
            assert!(token.raw.chars().count() <= limit, "token {:?}", token.raw);
        }
    }
}

#[test]
fn buffer_backspace_invariants_hold_for_random_edits() {
    let limit = 8;
    let mut buffer = TokenBuffer::new(limit);
    let mut state = 11;
    let alphabet = "abcxyz ,.!?-";
    for _ in 0..30_000 {
        match next(&mut state) & 3 {
            0..=2 => {
                let c = pick(&mut state, alphabet);
                let _ = buffer.push(c);
            }
            _ => {
                let changed = buffer.backspace();
                if !changed {
                    assert!(buffer.is_empty());
                }
            }
        }
        assert!(buffer.len() <= limit);
        if let Some(token) = buffer.current() {
            assert!(token.raw.chars().count() <= limit);
        }
        if buffer.is_empty() {
            assert_eq!(buffer.len(), 0);
        }
    }
}

#[test]
fn detector_never_switches_conservative_tokens() {
    let pair = default_pair();
    let detector = Detector::default_ru_en();
    let en = detector.lang_index("en").unwrap();
    let ru = detector.lang_index("ru").unwrap();
    let alphabet = "abcdefghijklmnopqrstuvwxyz0123456789!@._-/:";
    let mut state = 99;
    for _ in 0..5_000 {
        let typed = random_text(&mut state, alphabet, 20);
        if typed.is_empty() {
            continue;
        }
        let converted = pair
            .convert_from(&typed, "en", ConversionMode::Text)
            .unwrap();
        let decision = detector.decide(&typed, &converted, en, ru, true);
        let conservative = typed
            .chars()
            .any(|c| c.is_ascii_digit() || (!c.is_alphanumeric() && c != '-' && c != '\''));
        if conservative {
            assert_eq!(
                decision,
                Decision::None,
                "switched conservative token {typed:?}"
            );
        }
    }
}

#[test]
fn detector_never_switches_known_words_in_their_own_language() {
    let pair = default_pair();
    let detector = Detector::default_ru_en();
    let en = detector.lang_index("en").unwrap();
    let ru = detector.lang_index("ru").unwrap();
    let mut state = 123;
    for _ in 0..2_000 {
        let (active, target, model) = if next(&mut state) & 1 == 0 {
            (en, ru, detector.models()[en].words())
        } else {
            (ru, en, detector.models()[ru].words())
        };
        if model.is_empty() {
            continue;
        }
        let word = &model[(next(&mut state) as usize) % model.len()];
        if !word.chars().all(|c| c.is_alphabetic()) {
            continue;
        }
        let converted = pair
            .convert_from(
                word,
                if active == en { "en" } else { "ru" },
                ConversionMode::Text,
            )
            .unwrap();
        let decision = detector.decide(word, &converted, active, target, true);
        assert_eq!(
            decision,
            Decision::None,
            "switched known {} word {:?}",
            if active == en { "en" } else { "ru" },
            word
        );
    }
}

#[test]
fn detector_decisions_are_deterministic() {
    let pair = default_pair();
    let detector = Detector::default_ru_en();
    let en = detector.lang_index("en").unwrap();
    let ru = detector.lang_index("ru").unwrap();
    let alphabet = "abcdefghijklmnopqrstuvwxyzабвгдеёжзийклмнопрстуфхцчшщъыьэюя";
    let mut state = 202;
    for _ in 0..1_000 {
        let typed = random_text(&mut state, alphabet, 16);
        if typed.is_empty() {
            continue;
        }
        let converted = pair
            .convert_from(&typed, "en", ConversionMode::Text)
            .unwrap();
        let first = detector.decide(&typed, &converted, en, ru, true);
        let second = detector.decide(&typed, &converted, en, ru, true);
        assert_eq!(first, second, "non-deterministic for {typed:?}");
    }
}

#[test]
fn detector_only_switches_to_the_other_language() {
    let pair = default_pair();
    let detector = Detector::default_ru_en();
    let en = detector.lang_index("en").unwrap();
    let ru = detector.lang_index("ru").unwrap();
    let alphabet = "abcdefghijklmnopqrstuvwxyzабвгдеёжзийклмнопрстуфхцчшщъыьэюя";
    let mut state = 303;
    for _ in 0..1_000 {
        let typed = random_text(&mut state, alphabet, 16);
        if typed.is_empty() {
            continue;
        }
        let converted_en_ru = pair
            .convert_from(&typed, "en", ConversionMode::Text)
            .unwrap();
        if let Decision::Switch { target } = detector.decide(&typed, &converted_en_ru, en, ru, true)
        {
            assert_eq!(target, ru, "switched en -> {target} for {typed:?}");
        }
        let converted_ru_en = pair
            .convert_from(&typed, "ru", ConversionMode::Text)
            .unwrap();
        if let Decision::Switch { target } = detector.decide(&typed, &converted_ru_en, ru, en, true)
        {
            assert_eq!(target, en, "switched ru -> {target} for {typed:?}");
        }
    }
}

#[test]
fn parsers_never_panic_on_random_text() {
    use retype_core::diary::Diary;
    use retype_core::history::ClipboardHistory;

    // Structural characters, escapes, and multi-byte text: the parsers must
    // return an error rather than panic.
    let alphabet = "abcdefABCDEF0123456789АБВГДабвгд \t\n\r\\=:;,./'\"[]{}()#%$@!?-_+*<>|~`^&€🦀";
    let mut state = 7;
    for _ in 0..1_000 {
        let text = random_text(&mut state, alphabet, 200);
        let _ = Diary::from_text(&text);
        let _ = ClipboardHistory::from_text(&text, 10, 100);
        let _ = Layout::from_text(&text);
        let _ = LanguageModel::from_text("en", &text);
        let _ = retype_core::text_tools::number_to_words(&text);
        let _ = retype_core::text_tools::transliterate("ru", &text);
        let _ = retype_core::text_tools::transliterate("en", &text);
        let _ = retype_core::text_tools::invert_case(&text);
        let _ = LanguageModel::from_text("x", &format!("[alphabet]\na\n[words]\n{text}\n"));
    }
}

#[test]
fn transliteration_terminates_on_unicode_and_hostile_user_patterns() {
    use retype_core::text_tools::transliterate_with;

    let alphabet = "shchji=> İiﬀFfΣσςЖжЩщ\0\u{301}\u{feff}🦀😀_ \n";
    let pattern_pool = [
        "", " ", "s", "sh", "shch", " => ", "=", "=>", "İ", "i", "İi", "ﬀ", "ff", "Σ", "σ", "ς",
        "\0", "\u{301}", "i\u{301}", "ж", "жш",
    ];
    let mut state = 0xbad_c0de;
    for round in 0..2_000 {
        let text = random_text(&mut state, alphabet, 32);
        let ru_to_en: Vec<(String, String)> = (0..8)
            .map(|_| {
                let p = pattern_pool[(next(&mut state) as usize) % pattern_pool.len()];
                (p.to_string(), "X".to_string())
            })
            .collect();
        let en_to_ru: Vec<(String, String)> = (0..8)
            .map(|_| {
                let p = pattern_pool[(next(&mut state) as usize) % pattern_pool.len()];
                let target = if round % 2 == 0 { "Ю" } else { "" };
                (p.to_string(), target.to_string())
            })
            .collect();
        // Bounded input length: reaching the next iteration proves termination.
        let en = transliterate_with("en", &text, &ru_to_en, &en_to_ru).unwrap();
        let ru = transliterate_with("ru", &text, &ru_to_en, &en_to_ru).unwrap();
        assert!(en.chars().count() <= text.chars().count() * 2 + 2);
        assert!(ru.chars().count() <= text.chars().count() * 8 + 8);
    }
}

#[test]
fn hunspell_affix_parsing_never_panics_on_random_flag_modes() {
    let alphabet = "FLAGlongnumUTF-8SPFX0123456789ABZЖЯ/[]^-\n \t.,#";
    let mut state = 77;
    for _ in 0..2_000 {
        let aff = random_text(&mut state, alphabet, 120);
        let dic = random_text(&mut state, alphabet, 120);
        let mut model = LanguageModel::from_text("en", "[alphabet]\nabc\n[words]\ncat\n").unwrap();
        model.extend_hunspell(&dic, &aff);
        let _ = model.has_word("cats");
        let _ = model.score("cat");
    }
}
