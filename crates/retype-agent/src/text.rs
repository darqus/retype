//! Text-only commands for degraded environments and quick checks.
//!
//! These commands need no OS input access, so they work on Wayland as well.

use retype_core::prelude::*;

/// Convert text from one layout of the default pair to the other.
pub fn convert(from: &str, text: &str) -> Result<String, String> {
    convert_with_pair(&default_pair(), from, text)
}

/// Convert text from one layout of `pair` to the other.
pub fn convert_with_pair(pair: &LayoutPair, from: &str, text: &str) -> Result<String, String> {
    if pair.layout(from).is_none() {
        let (a, b) = (&pair.a.id, &pair.b.id);
        return Err(format!("unknown layout `{from}`; expected {a} or {b}"));
    }
    pair.convert_from(text, from, ConversionMode::Text)
        .ok_or_else(|| format!("cannot convert from `{from}`"))
}

/// Forcibly convert `text` to the other layout of the default pair.
///
/// `from` is the layout the text was typed in, usually the active one. When it
/// is not part of the pair the layout is inferred from the script. If the
/// conversion from `from` changes nothing, the opposite direction is tried, so
/// text that was already switched still converts.
pub fn force_convert(from: &str, text: &str) -> Result<String, String> {
    force_convert_with_pair(&default_pair(), from, text)
}

/// Like [`force_convert`], but for an explicit layout pair.
pub fn force_convert_with_pair(
    pair: &LayoutPair,
    from: &str,
    text: &str,
) -> Result<String, String> {
    let source = if pair.layout(from).is_some() {
        from.to_string()
    } else {
        infer_source_layout(pair, text)
    };
    let target = pair
        .other(&source)
        .ok_or_else(|| format!("layout `{source}` has no pair"))?;
    let converted = pair
        .convert_from(text, &source, ConversionMode::Text)
        .ok_or_else(|| format!("cannot convert from `{source}`"))?;
    if converted == text {
        Ok(pair
            .convert_from(text, target.id.as_str(), ConversionMode::Text)
            .unwrap_or(converted))
    } else {
        Ok(converted)
    }
}

fn infer_source_layout(pair: &LayoutPair, text: &str) -> String {
    let a_script = layout_script(&pair.a);
    let b_script = layout_script(&pair.b);
    if a_script != b_script && a_script != Script::Unknown && b_script != Script::Unknown {
        let text_script = dominant_script(text);
        if text_script == a_script {
            return pair.a.id.clone();
        }
        if text_script == b_script {
            return pair.b.id.clone();
        }
    }
    // Fallback: prefer a layout whose alphabetic chars can represent the text.
    // For the default/ambiguous case keep the historical ru/en behavior.
    if text.chars().any(is_cyrillic) {
        if pair.a.language == "ru" || layout_script(&pair.a) == Script::Cyrillic {
            return pair.a.id.clone();
        }
        if pair.b.language == "ru" || layout_script(&pair.b) == Script::Cyrillic {
            return pair.b.id.clone();
        }
    }
    if pair.a.language == "en" || layout_script(&pair.a) == Script::Latin {
        return pair.a.id.clone();
    }
    pair.b.id.clone()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Script {
    Latin,
    Cyrillic,
    Unknown,
}

fn dominant_script(text: &str) -> Script {
    let mut latin = 0usize;
    let mut cyrillic = 0usize;
    for c in text.chars() {
        if c.is_ascii_alphabetic() {
            latin += 1;
        } else if is_cyrillic(c) {
            cyrillic += 1;
        }
    }
    if latin == 0 && cyrillic == 0 {
        Script::Unknown
    } else if cyrillic >= latin {
        Script::Cyrillic
    } else {
        Script::Latin
    }
}

fn layout_script(layout: &Layout) -> Script {
    match layout.language.as_str() {
        "en" | "de" | "fr" | "es" | "it" | "pt" | "pl" | "nl" | "tr" | "sv" | "cs" | "ro"
        | "hu" | "fi" | "da" => return Script::Latin,
        "ru" | "uk" | "be" | "bg" | "sr" | "mk" | "kk" | "ky" | "mn" => return Script::Cyrillic,
        _ => {}
    }
    let mut latin = 0usize;
    let mut cyrillic = 0usize;
    for slot in &layout.keys {
        for c in [slot.unshifted, slot.shifted] {
            if c.is_ascii_alphabetic() {
                latin += 1;
            } else if is_cyrillic(c) {
                cyrillic += 1;
            }
        }
    }
    if cyrillic > latin {
        Script::Cyrillic
    } else if latin > 0 {
        Script::Latin
    } else {
        Script::Unknown
    }
}

fn is_cyrillic(character: char) -> bool {
    matches!(character, '\u{0400}'..='\u{04ff}')
}

/// Transliterate between Russian and English.
pub fn transliterate(from: &str, text: &str) -> Result<String, String> {
    retype_core::text_tools::transliterate(from, text)
}

/// Invert the case of every character.
pub fn invert_case(text: &str) -> String {
    retype_core::text_tools::invert_case(text)
}

/// Convert a number or currency pair to Russian words.
pub fn number_to_words(text: &str) -> Result<String, String> {
    retype_core::text_tools::number_to_words(text).map_err(|error| error.to_string())
}

/// Run a text tool command (`translit`, `case`, or `number`) on raw
/// command-line arguments (without the command itself).
pub fn run_tool(command: &str, args: &[String]) -> Result<String, String> {
    match command {
        "translit" => {
            let Some(from) = args.first() else {
                return Err("translit needs a direction (ru or en) and text".into());
            };
            let text = args[1..].join(" ");
            if text.is_empty() {
                return Err("translit needs text".into());
            }
            transliterate(from, &text)
        }
        "case" => {
            let text = args.join(" ");
            if text.is_empty() {
                return Err("case needs text".into());
            }
            Ok(invert_case(&text))
        }
        "number" => {
            let text = args.join(" ");
            if text.is_empty() {
                return Err("number needs a value".into());
            }
            number_to_words(&text)
        }
        other => Err(format!("unknown text tool `{other}`")),
    }
}

/// Parse text-command arguments and return the output line.
pub fn run(convert: bool, args: &[String]) -> Result<String, String> {
    let pair = default_pair();
    let detector = Detector::default_ru_en();
    run_with(convert, &pair, &detector, args)
}

/// Like [`run`], but with an explicit pair and detector.
pub fn run_with(
    convert: bool,
    pair: &LayoutPair,
    detector: &Detector,
    args: &[String],
) -> Result<String, String> {
    let Some(from) = args.first() else {
        return Err(format!(
            "expected a layout ({} or {}) and text",
            pair.a.id, pair.b.id
        ));
    };
    let text = args[1..].join(" ");
    if text.is_empty() {
        return Err("expected text".into());
    }
    if convert {
        convert_with_pair(pair, from, &text)
    } else {
        detect_with(pair, detector, from, &text)
    }
}

/// Decide whether `text` should be switched, without touching the OS.
pub fn detect(from: &str, text: &str) -> Result<String, String> {
    detect_with(&default_pair(), &Detector::default_ru_en(), from, text)
}

/// Like [`detect`] but with a caller-provided pair and detector.
pub fn detect_with(
    pair: &LayoutPair,
    detector: &Detector,
    from: &str,
    text: &str,
) -> Result<String, String> {
    let source = pair.layout(from).ok_or_else(|| {
        format!(
            "unknown layout `{from}`; expected {} or {}",
            pair.a.id, pair.b.id
        )
    })?;
    let target = pair
        .other(from)
        .ok_or_else(|| format!("layout `{from}` has no pair"))?;
    // Strict, like the daemon: a punctuation key is a letter in the other
    // layout, so `hf,jnftn` is judged as `работает`.
    let converted = pair
        .convert_from(text, from, ConversionMode::Strict)
        .ok_or_else(|| format!("cannot convert from `{from}`"))?;
    let active = detector
        .lang_index(&source.language)
        .ok_or_else(|| format!("no model for language `{}`", source.language))?;
    let target_index = detector
        .lang_index(&target.language)
        .ok_or_else(|| format!("no model for language `{}`", target.language))?;
    match detector.decide(text, &converted, active, target_index, true) {
        Decision::Switch { .. } => Ok(format!("switch to {} ({converted})", target.language)),
        Decision::None => Ok(format!("keep ({})", source.language)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_english_to_russian() {
        assert_eq!(convert("en", "ghbdtn").unwrap(), "привет");
    }

    #[test]
    fn converts_with_configured_pair() {
        let pair = LayoutPair::new(english_layout(), ukrainian_layout());
        assert_eq!(convert_with_pair(&pair, "en", "ghbdsn").unwrap(), "привіт");
        assert_eq!(
            force_convert_with_pair(&pair, "en", "ghbdsn").unwrap(),
            "привіт"
        );
        assert_eq!(
            force_convert_with_pair(&pair, "uk", "привіт").unwrap(),
            "ghbdsn"
        );
    }

    #[test]
    fn converts_russian_to_english() {
        assert_eq!(convert("ru", "привет").unwrap(), "ghbdtn");
    }

    #[test]
    fn preserves_punctuation() {
        assert_eq!(convert("en", "Ghbdtn, vbh!").unwrap(), "Привет, мир!");
    }

    #[test]
    fn converts_leading_command_punctuation() {
        assert_eq!(convert("ru", ".ьщв").unwrap(), "/mod");
        assert_eq!(force_convert("ru", ".ьщв").unwrap(), "/mod");
        assert_eq!(force_convert("ru", ";РЩЬУ").unwrap(), "$HOME");
        assert_eq!(force_convert("ru", "\"руддщ\"").unwrap(), "\"hello\"");
    }

    #[test]
    fn rejects_unknown_layout() {
        assert!(convert("de", "hallo").is_err());
        assert!(detect("de", "hallo").is_err());
    }

    #[test]
    fn detects_wrong_layout() {
        let result = detect("en", "ghbdtn").unwrap();
        assert!(result.starts_with("switch to ru"), "{result}");
    }

    #[test]
    fn detects_reverse_direction() {
        let result = detect("ru", "руддщ").unwrap();
        assert!(result.starts_with("switch to en"), "{result}");
    }

    #[test]
    fn keeps_correct_text() {
        assert!(detect("ru", "привет").unwrap().starts_with("keep"));
        assert!(detect("en", "hello").unwrap().starts_with("keep"));
    }

    #[test]
    fn run_tool_dispatches() {
        assert_eq!(
            run_tool("translit", &["ru".into(), "Привет".into()]).unwrap(),
            "Privet"
        );
        assert_eq!(run_tool("case", &["пРИВЕТ".into()]).unwrap(), "Привет");
        assert_eq!(
            run_tool("number", &["247-23".into()]).unwrap(),
            "Двести сорок семь рублей 23 копейки"
        );
        assert!(run_tool("translit", &[]).is_err());
        assert!(run_tool("case", &[]).is_err());
        assert!(run_tool("nope", &[]).is_err());
    }

    #[test]
    fn run_parses_arguments() {
        let args = vec!["en".to_string(), "ghbdtn".to_string()];
        assert_eq!(run(true, &args).unwrap(), "привет");
        assert!(run(false, &args).unwrap().starts_with("switch to ru"));
    }

    #[test]
    fn run_rejects_missing_arguments() {
        assert!(run(true, &[]).is_err());
        assert!(run(true, &["en".to_string()]).is_err());
    }

    #[test]
    fn force_convert_uses_the_active_layout() {
        assert_eq!(force_convert("en", "ghbdtn").unwrap(), "привет");
        assert_eq!(force_convert("ru", "привет").unwrap(), "ghbdtn");
    }

    #[test]
    fn force_convert_falls_back_to_the_opposite_direction() {
        // The text is already Russian while the active layout is English.
        assert_eq!(force_convert("en", "привет").unwrap(), "ghbdtn");
        assert_eq!(force_convert("ru", "ghbdtn").unwrap(), "привет");
    }

    #[test]
    fn force_convert_infers_the_layout_from_the_script() {
        assert_eq!(force_convert("de", "привет").unwrap(), "ghbdtn");
        assert_eq!(force_convert("", "ghbdtn").unwrap(), "привет");
    }
}
