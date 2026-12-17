//! User rules and exceptions.
//!
//! Rules are evaluated before the language model. More specific rules win:
//! exact over prefix over contains, then case-sensitive over insensitive,
//! then explicit priority, then "do not convert" over "convert".

/// How a rule pattern is matched against a token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchMode {
    /// The whole token must equal the pattern.
    Exact,
    /// The token must start with the pattern.
    Prefix,
    /// The pattern must occur in the token.
    Contains,
}

impl MatchMode {
    fn rank(self) -> u8 {
        match self {
            MatchMode::Exact => 2,
            MatchMode::Prefix => 1,
            MatchMode::Contains => 0,
        }
    }
}

/// What a matching rule says about conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleAction {
    /// Convert the token.
    Convert,
    /// Leave the token as typed.
    DoNotConvert,
}

impl RuleAction {
    fn rank(self) -> u8 {
        match self {
            RuleAction::DoNotConvert => 1,
            RuleAction::Convert => 0,
        }
    }
}

/// One user rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    /// Text to match.
    pub pattern: String,
    /// How the pattern is matched.
    pub mode: MatchMode,
    /// Whether letter case matters.
    pub case_sensitive: bool,
    /// What to do on a match.
    pub action: RuleAction,
    /// Whether the rule applies.
    pub enabled: bool,
    /// Higher values win when all other criteria are equal.
    pub priority: i32,
}

impl Rule {
    /// Enabled rule with case-insensitive matching and priority 0.
    pub fn new(pattern: impl Into<String>, mode: MatchMode, action: RuleAction) -> Self {
        Self {
            pattern: pattern.into(),
            mode,
            case_sensitive: false,
            action,
            enabled: true,
            priority: 0,
        }
    }

    /// Make the rule case-sensitive.
    pub fn case_sensitive(mut self) -> Self {
        self.case_sensitive = true;
        self
    }

    /// Set the priority.
    pub fn with_priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }

    /// Turn the rule off.
    pub fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }

    fn matches(&self, text: &str) -> bool {
        if self.pattern.is_empty() {
            return false;
        }
        if self.case_sensitive {
            match self.mode {
                MatchMode::Exact => text == self.pattern,
                MatchMode::Prefix => text.starts_with(&self.pattern),
                MatchMode::Contains => text.contains(&self.pattern),
            }
        } else {
            let text = text.to_lowercase();
            let pattern = self.pattern.to_lowercase();
            match self.mode {
                MatchMode::Exact => text == pattern,
                MatchMode::Prefix => text.starts_with(&pattern),
                MatchMode::Contains => text.contains(&pattern),
            }
        }
    }

    /// Whether `text` is still a possible prefix of the rule pattern.
    fn prefix_of_pattern(&self, text: &str) -> bool {
        if self.case_sensitive {
            self.pattern.starts_with(text)
        } else {
            self.pattern
                .to_lowercase()
                .starts_with(&text.to_lowercase())
        }
    }
}

/// An ordered collection of rules.
#[derive(Clone, Debug, Default)]
pub struct RuleSet {
    rules: Vec<Rule>,
}

impl RuleSet {
    /// Set from the given rules.
    pub fn new(rules: Vec<Rule>) -> Self {
        Self { rules }
    }

    /// The rules in order.
    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Add one rule.
    pub fn push(&mut self, rule: Rule) {
        self.rules.push(rule);
    }

    /// Whether there are no rules.
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Whether an enabled rule matches `text` or could match a longer token
    /// starting with it. Used to keep early layout switches from preempting
    /// explicit rules, which are evaluated at the word boundary.
    pub fn may_intercept_prefix(&self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        self.rules
            .iter()
            .filter(|rule| rule.enabled && !rule.pattern.is_empty())
            .any(|rule| rule.matches(text) || rule.prefix_of_pattern(text))
    }

    /// Return the action of the highest-priority matching rule.
    pub fn decide(&self, text: &str) -> Option<RuleAction> {
        let mut best: Option<(RuleAction, (i32, u8, u8, u8))> = None;
        for rule in self.rules.iter().filter(|rule| rule.enabled) {
            if !rule.matches(text) {
                continue;
            }
            let rank = (
                rule.priority,
                rule.mode.rank(),
                u8::from(rule.case_sensitive),
                rule.action.rank(),
            );
            if best.as_ref().is_none_or(|(_, best_rank)| rank > *best_rank) {
                best = Some((rule.action, rank));
            }
        }
        best.map(|(action, _)| action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_beats_prefix() {
        let set = RuleSet::new(vec![
            Rule::new("вн", MatchMode::Prefix, RuleAction::DoNotConvert),
            Rule::new("внж", MatchMode::Exact, RuleAction::Convert),
        ]);
        assert_eq!(set.decide("внж"), Some(RuleAction::Convert));
    }

    #[test]
    fn prefix_beats_contains() {
        let set = RuleSet::new(vec![
            Rule::new(":", MatchMode::Contains, RuleAction::DoNotConvert),
            Rule::new("Лог", MatchMode::Prefix, RuleAction::Convert),
        ]);
        assert_eq!(set.decide("Логин:"), Some(RuleAction::Convert));
    }

    #[test]
    fn case_sensitive_beats_insensitive() {
        let set = RuleSet::new(vec![
            Rule::new("ы", MatchMode::Exact, RuleAction::Convert),
            Rule::new("Ы", MatchMode::Exact, RuleAction::DoNotConvert).case_sensitive(),
        ]);
        assert_eq!(set.decide("Ы"), Some(RuleAction::DoNotConvert));
        assert_eq!(set.decide("ы"), Some(RuleAction::Convert));
    }

    #[test]
    fn deny_wins_a_tie() {
        let set = RuleSet::new(vec![
            Rule::new("abc", MatchMode::Exact, RuleAction::Convert),
            Rule::new("abc", MatchMode::Exact, RuleAction::DoNotConvert),
        ]);
        assert_eq!(set.decide("abc"), Some(RuleAction::DoNotConvert));
    }

    #[test]
    fn explicit_priority_wins() {
        let set = RuleSet::new(vec![
            Rule::new("abc", MatchMode::Exact, RuleAction::DoNotConvert),
            Rule::new("abc", MatchMode::Exact, RuleAction::Convert).with_priority(10),
        ]);
        assert_eq!(set.decide("abc"), Some(RuleAction::Convert));
    }

    #[test]
    fn disabled_rule_is_ignored() {
        let set = RuleSet::new(vec![Rule::new(
            "abc",
            MatchMode::Exact,
            RuleAction::DoNotConvert,
        )
        .disabled()]);
        assert_eq!(set.decide("abc"), None);
    }

    #[test]
    fn empty_pattern_never_matches() {
        let set = RuleSet::new(vec![Rule::new(
            "",
            MatchMode::Contains,
            RuleAction::DoNotConvert,
        )]);
        assert_eq!(set.decide("anything"), None);
    }

    #[test]
    fn prefix_interception_covers_matches_and_possible_matches() {
        let set = RuleSet::new(vec![
            Rule::new("ghbdtn", MatchMode::Exact, RuleAction::DoNotConvert),
            Rule::new("Case", MatchMode::Prefix, RuleAction::Convert).case_sensitive(),
        ]);
        assert!(set.may_intercept_prefix("ghb"));
        assert!(set.may_intercept_prefix("GHB"));
        assert!(!set.may_intercept_prefix("ghx"));
        assert!(set.may_intercept_prefix("Case"));
        assert!(!set.may_intercept_prefix("case"));
        let disabled = RuleSet::new(vec![Rule::new(
            "ghbdtn",
            MatchMode::Exact,
            RuleAction::DoNotConvert,
        )
        .disabled()]);
        assert!(!disabled.may_intercept_prefix("ghb"));
    }
}
