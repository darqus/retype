//! Loading of large system dictionaries for better detection.
//!
//! The bundled models are small on purpose. At startup the app supplements
//! them with the user's installed Hunspell dictionaries when available.

use std::fs;
use std::io;
use std::path::Path;

use retype_core::prelude::*;

/// Detector with system dictionary words added.
pub fn detector() -> Detector {
    let english = load_first(&[
        "/usr/share/hunspell/en_US.dic",
        "/usr/share/myspell/dicts/en_US.dic",
        "/usr/share/dict/words",
    ]);
    let russian = load_first(&[
        "/usr/share/hunspell/ru_RU.dic",
        "/usr/share/myspell/dicts/ru_RU.dic",
    ]);
    Detector::with_extra_words(english, russian)
}

fn load_first(paths: &[&str]) -> Vec<String> {
    for path in paths {
        if let Ok(words) = load_words(Path::new(path)) {
            return words;
        }
    }
    Vec::new()
}

/// Load words from a Hunspell `.dic` file or a plain one-word-per-line list.
pub fn load_words(path: &Path) -> io::Result<Vec<String>> {
    let text = fs::read_to_string(path)?;
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    let mut words = Vec::new();
    if first.trim().parse::<usize>().is_err() {
        words.extend(normalize(first));
    }
    for line in lines {
        words.extend(normalize(line));
    }
    Ok(words)
}

fn normalize(line: &str) -> Option<String> {
    let word = line
        .trim()
        .trim_start_matches('\u{feff}')
        .split('/')
        .next()?
        .trim();
    if word.is_empty() || word.chars().any(char::is_whitespace) {
        return None;
    }
    Some(word.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("retype-dict-{}-{name}.dic", std::process::id()))
    }

    #[test]
    fn loads_hunspell_dictionary() {
        let path = temp("hunspell");
        fs::write(&path, "3\nпривет/ABC\nдела\nзвуки\n").unwrap();
        let words = load_words(&path).unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!(words, vec!["привет", "дела", "звуки"]);
    }

    #[test]
    fn loads_plain_word_list() {
        let path = temp("plain");
        fs::write(&path, "hello\nWorld\n").unwrap();
        let words = load_words(&path).unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!(words, vec!["hello", "world"]);
    }

    #[test]
    fn skips_lines_with_spaces() {
        let path = temp("spaces");
        fs::write(&path, "1\ntwo words\nok\n").unwrap();
        let words = load_words(&path).unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!(words, vec!["ok"]);
    }

    #[test]
    fn detector_has_both_languages() {
        let detector = detector();
        assert!(detector.lang_index("en").is_some());
        assert!(detector.lang_index("ru").is_some());
    }
}
