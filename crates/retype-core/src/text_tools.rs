//! Text tools that do not depend on the OS: transliteration, case inversion,
//! and Russian number-to-words.

use std::sync::Mutex;

/// Invert the case of every character.
pub fn invert_case(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_lowercase() {
            out.extend(c.to_uppercase());
        } else if c.is_uppercase() {
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

const RU_TO_EN: &[(char, &str)] = &[
    ('а', "a"),
    ('б', "b"),
    ('в', "v"),
    ('г', "g"),
    ('д', "d"),
    ('е', "e"),
    ('ё', "yo"),
    ('ж', "zh"),
    ('з', "z"),
    ('и', "i"),
    ('й', "y"),
    ('к', "k"),
    ('л', "l"),
    ('м', "m"),
    ('н', "n"),
    ('о', "o"),
    ('п', "p"),
    ('р', "r"),
    ('с', "s"),
    ('т', "t"),
    ('у', "u"),
    ('ф', "f"),
    ('х', "kh"),
    ('ц', "ts"),
    ('ч', "ch"),
    ('ш', "sh"),
    ('щ', "shch"),
    ('ъ', ""),
    ('ы', "y"),
    ('ь', ""),
    ('э', "e"),
    ('ю', "yu"),
    ('я', "ya"),
];

// Longest patterns first.
const EN_TO_RU: &[(&str, &str)] = &[
    ("shch", "щ"),
    ("sch", "щ"),
    ("sh", "ш"),
    ("ch", "ч"),
    ("zh", "ж"),
    ("kh", "х"),
    ("ts", "ц"),
    ("yo", "ё"),
    ("yu", "ю"),
    ("ya", "я"),
    ("ye", "е"),
    ("a", "а"),
    ("b", "б"),
    ("c", "ц"),
    ("d", "д"),
    ("e", "е"),
    ("f", "ф"),
    ("g", "г"),
    ("h", "х"),
    ("i", "и"),
    ("j", "й"),
    ("k", "к"),
    ("l", "л"),
    ("m", "м"),
    ("n", "н"),
    ("o", "о"),
    ("p", "п"),
    ("q", "к"),
    ("r", "р"),
    ("s", "с"),
    ("t", "т"),
    ("u", "у"),
    ("v", "в"),
    ("w", "в"),
    ("x", "кс"),
    ("y", "ы"),
    ("z", "з"),
    ("'", "ь"),
];

/// Transliterate Russian to Latin. `from` is `ru` or `en`; unknown characters
/// are copied unchanged.
pub fn transliterate(from: &str, text: &str) -> Result<String, String> {
    let (ru_to_en, en_to_ru) = user_tables();
    transliterate_with(from, text, &ru_to_en, &en_to_ru)
}

/// Transliterate with explicit user overrides, `(source, target)` entries.
///
/// A user entry wins over the built-in table and longer sources match first.
pub fn transliterate_with(
    from: &str,
    text: &str,
    ru_to_en: &[(String, String)],
    en_to_ru: &[(String, String)],
) -> Result<String, String> {
    match from {
        "ru" => Ok(ru_to_en_text(text, ru_to_en)),
        "en" => Ok(en_to_ru_text(text, en_to_ru)),
        other => Err(format!(
            "unknown transliteration direction `{other}`; expected ru or en"
        )),
    }
}

/// Transliteration overrides: `(source, target)`, longest source first.
type TranslitEntries = Vec<(String, String)>;

static USER_TABLES: Mutex<Option<(TranslitEntries, TranslitEntries)>> = Mutex::new(None);

/// Install user transliteration tables (Russian to English, English to
/// Russian). Later calls replace them.
pub fn set_user_transliteration(mut ru_to_en: TranslitEntries, mut en_to_ru: TranslitEntries) {
    ru_to_en.retain(|(source, _)| !source.is_empty());
    en_to_ru.retain(|(source, _)| !source.is_empty());
    if let Ok(mut tables) = USER_TABLES.lock() {
        *tables = Some((ru_to_en, en_to_ru));
    }
}

fn user_tables() -> (TranslitEntries, TranslitEntries) {
    USER_TABLES
        .lock()
        .ok()
        .and_then(|tables| tables.clone())
        .unwrap_or_default()
}

/// Parse a transliteration table: one `source = target` mapping per line,
/// `#` starts a comment, a UTF-8 BOM is ignored.
pub fn parse_translit_table(text: &str) -> Result<TranslitEntries, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut entries = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((source, target)) = line.split_once('=') else {
            return Err(format!("line {}: expected `source = target`", index + 1));
        };
        let (source, target) = (source.trim(), target.trim());
        if source.is_empty() || target.is_empty() {
            return Err(format!("line {}: empty source or target", index + 1));
        }
        entries.push((source.to_string(), target.to_string()));
    }
    Ok(entries)
}

/// Push a replacement, capitalizing it when the source was upper case.
fn push_with_case(out: &mut String, replacement: &str, uppercase: bool) {
    if uppercase {
        push_capitalized(out, replacement);
    } else {
        out.push_str(replacement);
    }
}

/// Lowercase expansions of the original characters and their boundaries.
///
/// `lower` is the concatenation of each character's lowercase expansion, so
/// its length may differ from the original (`'İ'` becomes `'i'` + `'\u{307}'`).
/// `origin_starts` has one entry per original character plus a trailing entry,
/// mapping original indices to offsets in `lower` and back. Matching always
/// advances by whole original characters through these boundaries.
struct LoweredText {
    original: Vec<char>,
    lower: Vec<char>,
    origin_starts: Vec<usize>,
}

impl LoweredText {
    fn new(text: &str) -> Self {
        let original: Vec<char> = text.chars().collect();
        let mut lower = Vec::with_capacity(original.len());
        let mut origin_starts = Vec::with_capacity(original.len() + 1);
        for c in &original {
            origin_starts.push(lower.len());
            lower.extend(c.to_lowercase());
        }
        origin_starts.push(lower.len());
        Self {
            original,
            lower,
            origin_starts,
        }
    }

    /// Number of original characters starting at `index` whose combined
    /// lowercase spans `lower_len` characters, if it ends on a character boundary.
    fn original_len(&self, index: usize, lower_len: usize) -> Option<usize> {
        let start = *self.origin_starts.get(index)?;
        let end = self
            .origin_starts
            .binary_search(&(start + lower_len))
            .ok()?;
        (end > index).then(|| end - index)
    }
}

/// Precompiled user patterns `(lowercase chars, target)`, longest source first.
type UserPatterns<'a> = Vec<(Vec<char>, &'a str)>;

fn prepare_user_patterns(user: &[(String, String)]) -> UserPatterns<'_> {
    let mut patterns: Vec<(Vec<char>, &str)> = user
        .iter()
        .filter(|(source, _)| !source.is_empty())
        .map(|(source, target)| {
            (
                source.to_lowercase().chars().collect::<Vec<char>>(),
                target.as_str(),
            )
        })
        .filter(|(lower, _)| !lower.is_empty())
        .collect();
    // Stable sort keeps table order for equally long sources.
    patterns.sort_by_key(|(lower, _)| std::cmp::Reverse(lower.len()));
    patterns
}

/// Longest user pattern matching at original character `index`, returning
/// `(original chars consumed, target)`. Consumed length is always at least 1.
fn match_user<'a>(
    patterns: &'a UserPatterns<'_>,
    text: &LoweredText,
    index: usize,
) -> Option<(usize, &'a str)> {
    let start = *text.origin_starts.get(index)?;
    patterns
        .iter()
        .filter(|(pattern, _)| !pattern.is_empty())
        .find_map(|(pattern, target)| {
            let end = start.checked_add(pattern.len())?;
            if end > text.lower.len() || text.lower[start..end] != pattern[..] {
                return None;
            }
            text.original_len(index, pattern.len())
                .map(|length| (length, *target))
        })
}

fn ru_to_en_text(text: &str, user: &[(String, String)]) -> String {
    let lowered = LoweredText::new(text);
    let patterns = prepare_user_patterns(user);
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < lowered.original.len() {
        if let Some((length, target)) = match_user(&patterns, &lowered, index) {
            push_with_case(&mut out, target, lowered.original[index].is_uppercase());
            index += length;
            continue;
        }
        let builtin = lowered.original_len(index, 1).and_then(|length| {
            let start = lowered.origin_starts[index];
            RU_TO_EN
                .iter()
                .find(|(source, _)| lowered.lower.get(start) == Some(source))
                .map(|(_, replacement)| (length, *replacement))
        });
        match builtin {
            Some((length, replacement)) => {
                push_with_case(
                    &mut out,
                    replacement,
                    lowered.original[index].is_uppercase(),
                );
                index += length;
            }
            None => {
                out.push(lowered.original[index]);
                index += 1;
            }
        }
    }
    out
}

fn en_to_ru_text(text: &str, user: &[(String, String)]) -> String {
    let lowered = LoweredText::new(text);
    let patterns = prepare_user_patterns(user);
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < lowered.original.len() {
        if let Some((length, target)) = match_user(&patterns, &lowered, index) {
            push_with_case(&mut out, target, lowered.original[index].is_uppercase());
            index += length;
            continue;
        }
        let start = lowered.origin_starts[index];
        let builtin = EN_TO_RU.iter().find_map(|(pattern, target)| {
            let mut pos = start;
            for c in pattern.chars() {
                if lowered.lower.get(pos) != Some(&c) {
                    return None;
                }
                pos += 1;
            }
            lowered
                .original_len(index, pos - start)
                .map(|length| (length, *target))
        });
        match builtin {
            Some((length, target)) => {
                push_with_case(&mut out, target, lowered.original[index].is_uppercase());
                index += length;
            }
            None => {
                out.push(lowered.original[index]);
                index += 1;
            }
        }
    }
    out
}

fn push_capitalized(out: &mut String, replacement: &str) {
    let mut chars = replacement.chars();
    if let Some(first) = chars.next() {
        out.extend(first.to_uppercase());
        out.push_str(chars.as_str());
    }
}

/// Number-to-words error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NumberError {
    /// What is wrong with the number.
    pub message: String,
}

impl NumberError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for NumberError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for NumberError {}

/// Convert a number, or a currency pair `247-23` / `247,23`, to Russian words.
pub fn number_to_words(input: &str) -> Result<String, NumberError> {
    let trimmed = input.trim();
    if let Some((rubles, kopecks)) = trimmed.split_once(['-', ',']) {
        if rubles.is_empty() || kopecks.is_empty() {
            // A leading minus is a sign, not a currency separator.
            return number_to_words_plain(trimmed);
        }
        let rubles: i64 = rubles
            .parse()
            .map_err(|_| NumberError::new(format!("invalid rubles `{rubles}`")))?;
        let kopecks: u32 = kopecks
            .parse()
            .map_err(|_| NumberError::new(format!("invalid kopecks `{kopecks}`")))?;
        if kopecks > 99 {
            return Err(NumberError::new("kopecks must be between 0 and 99"));
        }
        let negative = rubles < 0;
        let rubles_abs = rubles.unsigned_abs();
        let mut out = String::new();
        if negative {
            out.push_str("Минус ");
            out.push_str(&cardinal(rubles_abs));
        } else {
            out.push_str(&capitalize(&cardinal(rubles_abs)));
        }
        out.push(' ');
        out.push_str(&plural(rubles_abs, "рубль", "рубля", "рублей"));
        out.push_str(&format!(
            " {kopecks:02} {}",
            plural(kopecks as u64, "копейка", "копейки", "копеек")
        ));
        return Ok(out);
    }

    number_to_words_plain(trimmed)
}

fn number_to_words_plain(trimmed: &str) -> Result<String, NumberError> {
    let value: i64 = trimmed
        .parse()
        .map_err(|_| NumberError::new(format!("invalid number `{trimmed}`")))?;
    let negative = value < 0;
    let words = cardinal(value.unsigned_abs());
    Ok(if negative {
        format!("Минус {words}")
    } else {
        capitalize(&words)
    })
}

fn cardinal(n: u64) -> String {
    if n == 0 {
        return "ноль".into();
    }
    // Up to the top of i64, so every group below is smaller than 1000.
    const SCALES: &[(u64, bool, &str, &str, &str)] = &[
        (
            1_000_000_000_000_000_000,
            false,
            "квинтиллион",
            "квинтиллиона",
            "квинтиллионов",
        ),
        (
            1_000_000_000_000_000,
            false,
            "квадриллион",
            "квадриллиона",
            "квадриллионов",
        ),
        (
            1_000_000_000_000,
            false,
            "триллион",
            "триллиона",
            "триллионов",
        ),
        (1_000_000_000, false, "миллиард", "миллиарда", "миллиардов"),
        (1_000_000, false, "миллион", "миллиона", "миллионов"),
        (1_000, true, "тысяча", "тысячи", "тысяч"),
    ];
    let mut rest = n;
    let mut parts: Vec<String> = Vec::new();
    for &(value, feminine, one, few, many) in SCALES {
        if rest >= value {
            let count = rest / value;
            rest %= value;
            parts.push(format!(
                "{} {}",
                triad(count, feminine),
                plural(count, one, few, many)
            ));
        }
    }
    if rest > 0 {
        parts.push(triad(rest, false));
    }
    parts.join(" ")
}

fn triad(n: u64, feminine: bool) -> String {
    if n >= 1000 {
        // More than one group: let the full decomposition handle it.
        return cardinal(n);
    }
    const HUNDREDS: [&str; 10] = [
        "",
        "сто",
        "двести",
        "триста",
        "четыреста",
        "пятьсот",
        "шестьсот",
        "семьсот",
        "восемьсот",
        "девятьсот",
    ];
    const TENS: [&str; 10] = [
        "",
        "десять",
        "двадцать",
        "тридцать",
        "сорок",
        "пятьдесят",
        "шестьдесят",
        "семьдесят",
        "восемьдесят",
        "девяносто",
    ];
    const TEENS: [&str; 10] = [
        "десять",
        "одиннадцать",
        "двенадцать",
        "тринадцать",
        "четырнадцать",
        "пятнадцать",
        "шестнадцать",
        "семнадцать",
        "восемнадцать",
        "девятнадцать",
    ];
    const MASCULINE: [&str; 10] = [
        "",
        "один",
        "два",
        "три",
        "четыре",
        "пять",
        "шесть",
        "семь",
        "восемь",
        "девять",
    ];
    const FEMININE: [&str; 10] = [
        "",
        "одна",
        "две",
        "три",
        "четыре",
        "пять",
        "шесть",
        "семь",
        "восемь",
        "девять",
    ];

    let hundreds = (n / 100) as usize;
    let remainder = n % 100;
    let mut parts: Vec<&str> = Vec::new();
    if hundreds > 0 {
        parts.push(HUNDREDS[hundreds]);
    }
    if (10..20).contains(&remainder) {
        parts.push(TEENS[(remainder - 10) as usize]);
    } else {
        let tens = (remainder / 10) as usize;
        if tens > 0 {
            parts.push(TENS[tens]);
        }
        let units = (remainder % 10) as usize;
        if units > 0 {
            parts.push(if feminine {
                FEMININE[units]
            } else {
                MASCULINE[units]
            });
        }
    }
    parts.join(" ")
}

fn plural(n: u64, one: &str, few: &str, many: &str) -> String {
    let last_two = n % 100;
    if (11..=14).contains(&last_two) {
        return many.into();
    }
    match n % 10 {
        1 => one.into(),
        2..=4 => few.into(),
        _ => many.into(),
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverts_case() {
        assert_eq!(invert_case("пРИВЕТ"), "Привет");
        assert_eq!(invert_case("abc-123 Ж"), "ABC-123 ж");
    }

    #[test]
    fn transliterates_russian_to_latin() {
        assert_eq!(transliterate("ru", "Привет").unwrap(), "Privet");
        assert_eq!(transliterate("ru", "жук шум").unwrap(), "zhuk shum");
        assert_eq!(transliterate("ru", "Щука").unwrap(), "Shchuka");
    }

    #[test]
    fn transliterates_latin_to_russian() {
        assert_eq!(transliterate("en", "Privet").unwrap(), "Привет");
        assert_eq!(transliterate("en", "shchuka").unwrap(), "щука");
    }

    #[test]
    fn user_tables_override_the_builtins() {
        let ru_to_en = vec![("ж".to_string(), "j".to_string())];
        let en_to_ru = vec![("jo".to_string(), "ё".to_string())];
        assert_eq!(
            transliterate_with("ru", "жар", &ru_to_en, &en_to_ru).unwrap(),
            "jar"
        );
        assert_eq!(
            transliterate_with("en", "jo", &ru_to_en, &en_to_ru).unwrap(),
            "ё"
        );
        // Without overrides the built-in tables apply.
        assert_eq!(transliterate_with("ru", "жар", &[], &[]).unwrap(), "zhar");
    }

    #[test]
    fn longer_user_patterns_win() {
        let en_to_ru = vec![
            ("j".to_string(), "дж".to_string()),
            ("jo".to_string(), "ё".to_string()),
        ];
        assert_eq!(transliterate_with("en", "jo", &[], &en_to_ru).unwrap(), "ё");
        assert_eq!(transliterate_with("en", "j", &[], &en_to_ru).unwrap(), "дж");
    }

    #[test]
    fn transliteration_handles_multi_char_lowercase_expansions() {
        // 'İ' lowercases to two chars ("i\u{307}"); indexing must stay in
        // original character positions and never panic or skip neighbors.
        assert_eq!(transliterate("en", "İ").unwrap(), "İ");
        assert_eq!(transliterate("en", "shchİ").unwrap(), "щİ");
        assert_eq!(transliterate("en", "aİb").unwrap(), "аİб");
        assert_eq!(transliterate("ru", "İжuk").unwrap(), "İzhuk");
        // Ligatures, Greek sigmas, NUL, combining marks, emoji.
        assert_eq!(
            transliterate("en", "ﬀ shch Σ \0\u{301} 🦀").unwrap(),
            "ﬀ щ Σ \0\u{301} 🦀"
        );
        assert_eq!(
            transliterate("ru", "Ёж Σ\0\u{301}🦀").unwrap(),
            "Yozh Σ\0\u{301}🦀"
        );
    }

    #[test]
    fn empty_user_sources_are_ignored_and_never_loop() {
        let en_to_ru = vec![
            ("".to_string(), "баг".to_string()),
            (" => ".to_string(), "→".to_string()),
            ("a".to_string(), "а".to_string()),
        ];
        let ru_to_en = vec![
            ("".to_string(), "BAD".to_string()),
            (" => ".to_string(), "=>".to_string()),
        ];
        assert_eq!(
            transliterate_with("en", "a =>  b a", &ru_to_en, &en_to_ru).unwrap(),
            "а→ б а"
        );
        assert_eq!(
            transliterate_with("ru", "ж =>  ", &ru_to_en, &en_to_ru).unwrap(),
            "zh=> "
        );

        // Global table setters also drop empty sources.
        set_user_transliteration(vec![("".into(), "x".into())], vec![("".into(), "x".into())]);
        assert_eq!(transliterate("ru", "привет").unwrap(), "privet");
        assert_eq!(transliterate("en", "privet").unwrap(), "привет");
        set_user_transliteration(Vec::new(), Vec::new());
    }

    #[test]
    fn transliteration_tables_parse() {
        let table = parse_translit_table("# comment\nж = j\n\nshch=щ\n").unwrap();
        assert_eq!(
            table,
            [
                ("ж".to_string(), "j".to_string()),
                ("shch".to_string(), "щ".to_string())
            ]
        );
        let error = parse_translit_table("bad line\n").unwrap_err();
        assert!(error.contains("line 1"), "{error}");
        assert!(parse_translit_table("x =\n").is_err());
    }

    #[test]
    fn unknown_transliteration_direction_is_an_error() {
        assert!(transliterate("de", "Hallo").is_err());
    }

    #[test]
    fn huge_numbers_do_not_panic() {
        let mut values: Vec<String> = Vec::new();
        // Every power of ten and its neighbours are the group boundaries.
        for power in 0..=18u32 {
            let base = 10i64.pow(power.min(18));
            for value in [base.saturating_sub(1), base, base.saturating_add(1)] {
                values.push(value.to_string());
                values.push(format!("{value}-99"));
            }
        }
        values.push(i64::MAX.to_string());
        values.push(i64::MIN.to_string());
        values.push(format!("{}-99", i64::MAX));
        for value in values {
            let words = number_to_words(&value).unwrap_or_else(|error| panic!("{value}: {error}"));
            assert!(!words.is_empty(), "{value}");
        }
        assert_eq!(number_to_words("1000000000000").unwrap(), "Один триллион");
    }

    #[test]
    fn number_examples() {
        assert_eq!(number_to_words("58").unwrap(), "Пятьдесят восемь");
        assert_eq!(number_to_words("0").unwrap(), "Ноль");
        assert_eq!(number_to_words("-1").unwrap(), "Минус один");
        assert_eq!(number_to_words("1000").unwrap(), "Одна тысяча");
        assert_eq!(number_to_words("2000").unwrap(), "Две тысячи");
        assert_eq!(number_to_words("5000000").unwrap(), "Пять миллионов");
    }

    #[test]
    fn currency_examples() {
        assert_eq!(
            number_to_words("247-23").unwrap(),
            "Двести сорок семь рублей 23 копейки"
        );
        assert_eq!(
            number_to_words("247,23").unwrap(),
            "Двести сорок семь рублей 23 копейки"
        );
        assert_eq!(number_to_words("1-1").unwrap(), "Один рубль 01 копейка");
        assert_eq!(number_to_words("5-5").unwrap(), "Пять рублей 05 копеек");
    }

    #[test]
    fn invalid_numbers_are_errors() {
        assert!(number_to_words("abc").is_err());
        assert!(number_to_words("1-100").is_err());
        assert!(number_to_words("99999999999999999999").is_err());
    }
}
