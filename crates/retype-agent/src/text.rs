//! Text-only commands for degraded environments and quick checks.
//!
//! These commands need no OS input access, so they work on Wayland as well.

use retype_core::prelude::*;

/// Convert text from one layout of the default pair to the other.
pub fn convert(from: &str, text: &str) -> Result<String, String> {
    let pair = default_pair();
    if pair.layout(from).is_none() {
        return Err(format!("unknown layout `{from}`; expected en or ru"));
    }
    pair.convert_from(text, from, ConversionMode::Text)
        .ok_or_else(|| format!("cannot convert from `{from}`"))
}

/// Parse text-command arguments and return the output line.
pub fn run(convert: bool, args: &[String]) -> Result<String, String> {
    let Some(from) = args.first() else {
        return Err("expected a layout (en or ru) and text".into());
    };
    let text = args[1..].join(" ");
    if text.is_empty() {
        return Err("expected text".into());
    }
    if convert {
        self::convert(from, &text)
    } else {
        detect(from, &text)
    }
}

/// Decide whether `text` should be switched, without touching the OS.
pub fn detect(from: &str, text: &str) -> Result<String, String> {
    detect_with(&Detector::default_ru_en(), from, text)
}

/// Like [`detect`] but with a caller-provided detector.
pub fn detect_with(detector: &Detector, from: &str, text: &str) -> Result<String, String> {
    let pair = default_pair();
    let source = pair
        .layout(from)
        .ok_or_else(|| format!("unknown layout `{from}`; expected en or ru"))?;
    let target = pair
        .other(from)
        .ok_or_else(|| format!("layout `{from}` has no pair"))?;
    let converted = pair
        .convert_from(text, from, ConversionMode::Text)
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
    fn converts_russian_to_english() {
        assert_eq!(convert("ru", "привет").unwrap(), "ghbdtn");
    }

    #[test]
    fn preserves_punctuation() {
        assert_eq!(convert("en", "Ghbdtn, vbh!").unwrap(), "Привет, мир!");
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
}
