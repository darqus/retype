//! Pending learning suggestions.
//!
//! The agent only proposes rules; this file remembers the proposals until the
//! user accepts or dismisses them.

use std::fs;
use std::io;
use std::path::PathBuf;

/// Where suggestions are stored in the per-user data directory.
pub fn default_path() -> Option<PathBuf> {
    crate::data_dir().map(|dir| dir.join("suggestions.txt"))
}

/// A de-duplicated list of proposed tokens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Suggestions {
    path: Option<PathBuf>,
    items: Vec<String>,
}

impl Suggestions {
    /// Load from the default location. A missing file is empty.
    pub fn load() -> Self {
        match default_path() {
            Some(path) => Self::load_at(path),
            None => Self::default(),
        }
    }

    /// Read the suggestions from one file, or start empty.
    pub fn load_at(path: PathBuf) -> Self {
        let items = fs::read_to_string(&path)
            .map(|text| parse(&text))
            .unwrap_or_default();
        Self {
            path: Some(path),
            items,
        }
    }

    /// The suggested tokens.
    pub fn items(&self) -> &[String] {
        &self.items
    }

    /// Whether nothing is suggested.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Add a token. Returns whether it was new.
    pub fn add(&mut self, token: &str) -> bool {
        let token = token.trim();
        if token.is_empty() || self.items.iter().any(|item| item == token) {
            return false;
        }
        self.items.push(token.to_string());
        true
    }

    /// Remove a token. Returns whether it was present.
    pub fn remove(&mut self, token: &str) -> bool {
        let Some(index) = self.items.iter().position(|item| item == token) else {
            return false;
        };
        self.items.remove(index);
        true
    }

    /// Write the list back. Nothing happens without a path.
    pub fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if self.items.is_empty() {
            match fs::remove_file(path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => return Ok(()),
            }
        }
        let mut text = self.items.join("\n");
        text.push('\n');
        write_private(path, &text)
    }
}

/// Write with user-only permissions: the tokens come from typed text.
fn write_private(path: &std::path::Path, text: &str) -> io::Result<()> {
    use std::io::Write as _;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(text.as_bytes())
}

fn parse(text: &str) -> Vec<String> {
    // Windows editors may add a UTF-8 BOM; it is not part of the first token.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut items: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if !items.iter().any(|item| item == line) {
            items.push(line.to_string());
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "retype-suggestions-{}-{name}.txt",
            std::process::id()
        ))
    }

    #[test]
    fn adds_once_and_removes() {
        let mut list = Suggestions::default();
        assert!(list.add("ghbdtn"));
        assert!(!list.add("ghbdtn"));
        assert!(list.remove("ghbdtn"));
        assert!(!list.remove("ghbdtn"));
        assert!(list.is_empty());
    }

    #[test]
    fn round_trips_through_a_file() {
        let path = temp_path("roundtrip");
        let _ = fs::remove_file(&path);
        let mut list = Suggestions::load_at(path.clone());
        assert!(list.add("one"));
        assert!(list.add("two"));
        list.save().unwrap();
        let loaded = Suggestions::load_at(path.clone());
        assert_eq!(loaded.items(), ["one", "two"]);
        let mut loaded = loaded;
        loaded.remove("one");
        loaded.remove("two");
        loaded.save().unwrap();
        assert!(!path.exists());
        let _ = fs::remove_file(&path);
    }

    #[test]
    #[cfg(unix)]
    fn saved_file_is_private() {
        use std::os::unix::fs::PermissionsExt;

        let path = temp_path("private");
        let _ = fs::remove_file(&path);
        let mut list = Suggestions::load_at(path.clone());
        list.add("secret-token");
        list.save().unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn parses_deduplicated_lines() {
        assert_eq!(parse("a\n\nb\na\n"), ["a", "b"]);
        // A byte order mark is not glued to the first token.
        assert_eq!(parse("\u{feff}a\nb\n"), ["a", "b"]);
    }

    #[test]
    fn path_is_under_the_data_dir() {
        if let Some(path) = default_path() {
            assert_eq!(path.file_name().unwrap(), "suggestions.txt");
        }
    }

    #[test]
    fn no_path_is_not_an_error() {
        let list = Suggestions {
            path: None,
            items: vec!["x".into()],
        };
        list.save().unwrap();
    }

    #[test]
    fn load_missing_file_is_empty() {
        let path = temp_path("missing");
        let _ = fs::remove_file(&path);
        assert!(Suggestions::load_at(path).is_empty());
    }
}
