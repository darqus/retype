//! User rules and exceptions.
//!
//! Rules are evaluated before the language model. More specific rules win:
//! exact over prefix over contains, then case-sensitive over insensitive,
//! then explicit priority, then "do not convert" over "convert".

/// How a rule pattern is matched against a token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchMode {
    Exact,
    Prefix,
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
    Convert,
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
    pub pattern: String,
    pub mode: MatchMode,
    pub case_sensitive: bool,
    pub action: RuleAction,
    pub enabled: bool,
    /// Higher values win when all other criteria are equal.
    pub priority: i32,
}

impl Rule {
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

    pub fn case_sensitive(mut self) -> Self {
        self.case_sensitive = true;
        self
    }

    pub fn with_priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }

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
}

/// An ordered collection of rules.
#[derive(Clone, Debug, Default)]
pub struct RuleSet {
    rules: Vec<Rule>,
}

impl RuleSet {
    pub fn new(rules: Vec<Rule>) -> Self {
        Self { rules }
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub fn push(&mut self, rule: Rule) {
        self.rules.push(rule);
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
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
            if best
                .as_ref()
                .map_or(true, |(_, best_rank)| rank > *best_rank)
            {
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
}
