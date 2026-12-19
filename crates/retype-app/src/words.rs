//! Words the user taught Retype, stored as extra dictionary entries.
//!
//! Each language keeps its own file under the models directory, one word per
//! line. They are extended dictionary entries, not curated core words, so a
//! learned short token does not start looking like a real word.

use std::fs;
use std::io;
use std::path::PathBuf;

/// Directory for user language models and learned words.
pub fn models_dir() -> Option<PathBuf> {
    Some(retype_config::default_path()?.parent()?.join("models"))
}

/// File with the learned words of one language.
pub fn learned_path(language: &str) -> Option<PathBuf> {
    Some(models_dir()?.join(format!("{language}.learned.txt")))
}

/// Learned words of one language, lowercased.
pub fn load(language: &str) -> Vec<String> {
    let Some(path) = learned_path(language) else {
        return Vec::new();
    };
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    parse(&text)
}

fn parse(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty() && !line.starts_with('#') && !line.chars().any(char::is_whitespace)
        })
        .map(str::to_lowercase)
        .collect()
}

/// Add a word. Returns whether it was new.
pub fn add(language: &str, word: &str) -> io::Result<bool> {
    let word = word.trim().to_lowercase();
    if word.is_empty() || word.chars().any(char::is_whitespace) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a word cannot be empty or contain spaces",
        ));
    }
    let mut words = load(language);
    if words.contains(&word) {
        return Ok(false);
    }
    words.push(word);
    save(language, &words)?;
    Ok(true)
}

/// Remove a word. Returns whether it was there.
pub fn remove(language: &str, word: &str) -> io::Result<bool> {
    let word = word.trim().to_lowercase();
    let mut words = load(language);
    let before = words.len();
    words.retain(|known| *known != word);
    if words.len() == before {
        return Ok(false);
    }
    save(language, &words)?;
    Ok(true)
}

/// Every learned word, grouped by language.
pub fn list_all() -> Vec<(String, Vec<String>)> {
    let Some(dir) = models_dir() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(language) = name.strip_suffix(".learned.txt") else {
            continue;
        };
        let words = load(language);
        if !words.is_empty() {
            result.push((language.to_string(), words));
        }
    }
    result.sort_by(|a, b| a.0.cmp(&b.0));
    result
}

fn save(language: &str, words: &[String]) -> io::Result<()> {
    let path = learned_path(language)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no config directory"))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    let mut text = String::from("# Words learned by the user; one per line.\n");
    for word in words {
        text.push_str(word);
        text.push('\n');
    }
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&temporary, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_words_and_skips_comments() {
        assert_eq!(
            parse("# comment\nСленг\n\nok go\n"),
            vec!["сленг".to_string()]
        );
    }

    #[test]
    fn rejects_empty_or_spaced_words() {
        assert!(add("xx-test", " ").is_err());
        assert!(add("xx-test", "two words").is_err());
    }
}
