//! Text expansion snippets.
//!
//! A snippet is an exact trigger that expands into a replacement at a word
//! boundary. Matching is case-insensitive by default and preserves the case of
//! the typed trigger.

/// One expansion rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    /// Text that is expanded.
    pub trigger: String,
    /// Expansion; `|` marks the caret position.
    pub replacement: String,
    /// Whether the trigger's case must match.
    pub case_sensitive: bool,
    /// Whether the snippet fires.
    pub enabled: bool,
}

/// Key that expands a snippet at a word boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SnippetTrigger {
    /// The Space bar (default).
    #[default]
    Space,
    /// The Enter/Return key.
    Enter,
    /// The Tab key.
    Tab,
    /// Only the configured `expand-snippet` hotkey.
    Hotkey,
}

impl SnippetTrigger {
    /// Canonical text used in the configuration file.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Space => "space",
            Self::Enter => "enter",
            Self::Tab => "tab",
            Self::Hotkey => "hotkey",
        }
    }
}

impl std::fmt::Display for SnippetTrigger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for SnippetTrigger {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.trim().to_lowercase().as_str() {
            "space" => Ok(Self::Space),
            "enter" | "return" => Ok(Self::Enter),
            "tab" => Ok(Self::Tab),
            "hotkey" => Ok(Self::Hotkey),
            other => Err(format!("unknown snippet trigger `{other}`")),
        }
    }
}

impl Snippet {
    /// Enabled, case-insensitive snippet.
    pub fn new(trigger: impl Into<String>, replacement: impl Into<String>) -> Self {
        Self {
            trigger: trigger.into(),
            replacement: replacement.into(),
            case_sensitive: false,
            enabled: true,
        }
    }

    /// Require the trigger to match exactly.
    pub fn case_sensitive(mut self) -> Self {
        self.case_sensitive = true;
        self
    }
}

/// Marks where the caret goes inside an expanded snippet.
///
/// Only the first marker is special; it is removed from the typed text.
pub const CURSOR_MARKER: char = '|';

/// The result of a successful match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expansion {
    /// The matched trigger.
    pub trigger: String,
    /// Final replacement text, without the cursor marker.
    pub replacement: String,
    /// Characters between the caret and the end of `replacement`.
    pub cursor_from_end: Option<usize>,
}

/// A collection of snippets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnippetSet {
    snippets: Vec<Snippet>,
}

impl SnippetSet {
    /// Set from the given snippets.
    pub fn new(snippets: Vec<Snippet>) -> Self {
        Self { snippets }
    }

    /// Whether there are no snippets.
    pub fn is_empty(&self) -> bool {
        self.snippets.is_empty()
    }

    /// Add one snippet.
    pub fn push(&mut self, snippet: Snippet) {
        self.snippets.push(snippet);
    }

    /// Expand a completed token, preserving its case.
    pub fn expand(&self, token: &str) -> Option<Expansion> {
        self.expand_as(token, token)
    }

    /// Whether an enabled trigger starts with `text`, so a snippet could
    /// still match once the word is complete.
    pub fn may_match_prefix(&self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        self.snippets
            .iter()
            .filter(|snippet| snippet.enabled && !snippet.trigger.is_empty())
            .any(|snippet| {
                if snippet.case_sensitive {
                    snippet.trigger.starts_with(text)
                } else {
                    snippet
                        .trigger
                        .to_lowercase()
                        .starts_with(&text.to_lowercase())
                }
            })
    }

    /// Expand `token`, but take the replacement case from `case_source`.
    ///
    /// This lets a trigger match after layout conversion while the case still
    /// follows what the user actually typed.
    pub fn expand_as(&self, token: &str, case_source: &str) -> Option<Expansion> {
        if token.is_empty() {
            return None;
        }
        self.snippets
            .iter()
            .filter(|snippet| snippet.enabled && !snippet.trigger.is_empty())
            .find(|snippet| {
                if snippet.case_sensitive {
                    token == snippet.trigger
                } else {
                    token.to_lowercase() == snippet.trigger.to_lowercase()
                }
            })
            .map(|snippet| {
                let (replacement, cursor_from_end) =
                    split_cursor(&apply_case(case_source, &snippet.replacement));
                Expansion {
                    trigger: snippet.trigger.clone(),
                    replacement,
                    cursor_from_end,
                }
            })
    }
}

/// Remove the first cursor marker and count what follows it.
fn split_cursor(text: &str) -> (String, Option<usize>) {
    let Some(index) = text.find(CURSOR_MARKER) else {
        return (text.to_string(), None);
    };
    let before = &text[..index];
    let after = &text[index + CURSOR_MARKER.len_utf8()..];
    (format!("{before}{after}"), Some(after.chars().count()))
}

/// Give `replacement` the case pattern of `typed`.
pub(crate) fn apply_case(typed: &str, replacement: &str) -> String {
    let all_caps = typed
        .chars()
        .filter(|c| c.is_alphabetic())
        .all(|c| c.is_uppercase())
        && typed.chars().any(|c| c.is_uppercase());
    if all_caps {
        return replacement.to_uppercase();
    }
    if typed.chars().next().is_some_and(|c| c.is_uppercase()) {
        // Capitalize the first letter, not a leading marker or punctuation.
        let mut out = String::with_capacity(replacement.len());
        let mut done = false;
        for c in replacement.chars() {
            if !done && c.is_alphabetic() {
                out.extend(c.to_uppercase());
                done = true;
            } else {
                out.push(c);
            }
        }
        return out;
    }
    replacement.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_an_exact_trigger() {
        let set = SnippetSet::new(vec![Snippet::new("снп", "С наилучшими пожеланиями")]);
        let expansion = set.expand("снп").unwrap();
        assert_eq!(expansion.replacement, "С наилучшими пожеланиями");
    }

    #[test]
    fn partial_match_does_not_expand() {
        let set = SnippetSet::new(vec![Snippet::new("снп", "x")]);
        assert_eq!(set.expand("снпп"), None);
    }

    #[test]
    fn preserves_leading_capital() {
        let set = SnippetSet::new(vec![Snippet::new("дд", "добрый день")]);
        assert_eq!(set.expand("Дд").unwrap().replacement, "Добрый день");
    }

    #[test]
    fn all_caps_stays_all_caps() {
        let set = SnippetSet::new(vec![Snippet::new("дд", "добрый день")]);
        assert_eq!(set.expand("ДД").unwrap().replacement, "ДОБРЫЙ ДЕНЬ");
    }

    #[test]
    fn case_sensitive_requires_exact_case() {
        let set = SnippetSet::new(vec![Snippet::new("API", "application").case_sensitive()]);
        assert!(set.expand("API").is_some());
        assert!(set.expand("api").is_none());
    }

    #[test]
    fn cross_layout_match_uses_the_typed_case() {
        let set = SnippetSet::new(vec![Snippet::new("привет", "здравствуйте")]);
        // The engine converts `ghbdtn` to `привет` before matching.
        let expansion = set.expand_as("привет", "ghbdtn").unwrap();
        assert_eq!(expansion.replacement, "здравствуйте");
        let expansion = set.expand_as("привет", "Ghbdtn").unwrap();
        assert_eq!(expansion.replacement, "Здравствуйте");
    }

    #[test]
    fn cursor_marker_is_removed_and_counted() {
        let set = SnippetSet::new(vec![Snippet::new("подп", "С уважением, |Отдел продаж")]);
        let expansion = set.expand("подп").unwrap();
        assert_eq!(expansion.replacement, "С уважением, Отдел продаж");
        assert_eq!(
            expansion.cursor_from_end,
            Some("Отдел продаж".chars().count())
        );
    }

    #[test]
    fn only_the_first_marker_is_special() {
        let set = SnippetSet::new(vec![Snippet::new("x", "a|b|c")]);
        let expansion = set.expand("x").unwrap();
        assert_eq!(expansion.replacement, "ab|c");
        assert_eq!(expansion.cursor_from_end, Some(3));
    }

    #[test]
    fn no_marker_leaves_the_cursor_alone() {
        let set = SnippetSet::new(vec![Snippet::new("x", "plain")]);
        assert_eq!(set.expand("x").unwrap().cursor_from_end, None);
    }

    #[test]
    fn a_marker_at_the_start_still_gets_the_leading_capital() {
        let set = SnippetSet::new(vec![Snippet::new("xy", "|hello")]);
        let expansion = set.expand("Xy").unwrap();
        assert_eq!(expansion.replacement, "Hello");
        assert_eq!(expansion.cursor_from_end, Some(5));
    }

    #[test]
    fn disabled_and_empty_triggers_are_ignored() {
        let mut snippet = Snippet::new("x", "y");
        snippet.enabled = false;
        assert_eq!(SnippetSet::new(vec![snippet]).expand("x"), None);
        assert_eq!(
            SnippetSet::new(vec![Snippet::new("", "y")]).expand(""),
            None
        );
    }

    #[test]
    fn prefix_matching_tracks_pending_triggers() {
        let set = SnippetSet::new(vec![
            Snippet::new("привет", "здравствуйте"),
            Snippet::new("API", "application").case_sensitive(),
        ]);
        assert!(set.may_match_prefix("прив"));
        assert!(set.may_match_prefix("ПРИВ"));
        assert!(!set.may_match_prefix("приветик"));
        assert!(set.may_match_prefix("API"));
        assert!(!set.may_match_prefix("api"));
        assert!(!set.may_match_prefix(""));
    }
}
