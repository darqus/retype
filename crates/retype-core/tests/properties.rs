//! Dependency-free property-style tests using a small deterministic PRNG.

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
