//! Text expansion snippets.
//!
//! A snippet is an exact trigger that expands into a replacement at a word
//! boundary. Matching is case-insensitive by default and preserves the case of
//! the typed trigger.

/// One expansion rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    pub trigger: String,
    pub replacement: String,
    pub case_sensitive: bool,
    pub enabled: bool,
}

impl Snippet {
    pub fn new(trigger: impl Into<String>, replacement: impl Into<String>) -> Self {
        Self {
            trigger: trigger.into(),
            replacement: replacement.into(),
            case_sensitive: false,
            enabled: true,
        }
    }

    pub fn case_sensitive(mut self) -> Self {
        self.case_sensitive = true;
        self
    }
}

/// The result of a successful match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expansion {
    pub trigger: String,
    pub replacement: String,
}

/// A collection of snippets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnippetSet {
    snippets: Vec<Snippet>,
}

impl SnippetSet {
    pub fn new(snippets: Vec<Snippet>) -> Self {
        Self { snippets }
    }

    pub fn is_empty(&self) -> bool {
        self.snippets.is_empty()
    }

    pub fn push(&mut self, snippet: Snippet) {
        self.snippets.push(snippet);
    }

    pub fn expand(&self, token: &str) -> Option<Expansion> {
        self.expand_as(token, token)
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
            .map(|snippet| Expansion {
                trigger: snippet.trigger.clone(),
                replacement: apply_case(case_source, &snippet.replacement),
            })
    }
}

fn apply_case(typed: &str, replacement: &str) -> String {
    let all_caps = typed
        .chars()
        .filter(|c| c.is_alphabetic())
        .all(|c| c.is_uppercase())
        && typed.chars().any(|c| c.is_uppercase());
    if all_caps {
        return replacement.to_uppercase();
    }
    if typed.chars().next().is_some_and(|c| c.is_uppercase()) {
        let mut chars = replacement.chars();
        if let Some(first) = chars.next() {
            return first.to_uppercase().collect::<String>() + chars.as_str();
        }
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
    fn disabled_and_empty_triggers_are_ignored() {
        let mut snippet = Snippet::new("x", "y");
        snippet.enabled = false;
        assert_eq!(SnippetSet::new(vec![snippet]).expand("x"), None);
        assert_eq!(
            SnippetSet::new(vec![Snippet::new("", "y")]).expand(""),
            None
        );
    }
}
