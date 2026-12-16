//! Learn from repeated undos.
//!
//! When the user undoes the automatic switch of the same token several times,
//! Retype offers to add a "do not switch" rule. This type only counts and
//! reports; creating the rule is always the user's decision.

use std::collections::BTreeMap;

/// Undos before a suggestion is offered.
pub const DEFAULT_THRESHOLD: usize = 3;
/// Tokens tracked at once.
pub const DEFAULT_CAPACITY: usize = 64;
/// Longer tokens are probably not words worth a rule.
const MAX_TOKEN_CHARS: usize = 64;

/// A rule the user may want to add.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// The token as the user typed it.
    pub token: String,
}

/// Bounded undo counter.
#[derive(Clone, Debug)]
pub struct Learning {
    counts: BTreeMap<String, u32>,
    threshold: usize,
    capacity: usize,
    enabled: bool,
}

impl Default for Learning {
    fn default() -> Self {
        Self::new(DEFAULT_THRESHOLD)
    }
}

impl Learning {
    /// Learning with the given suggestion threshold.
    pub fn new(threshold: usize) -> Self {
        Self {
            counts: BTreeMap::new(),
            threshold: threshold.max(1),
            capacity: DEFAULT_CAPACITY,
            enabled: true,
        }
    }

    /// Whether undos are counted.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Enable or disable counting; disabling forgets the counts.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.counts.clear();
        }
    }

    /// Undos needed for a suggestion.
    pub fn threshold(&self) -> usize {
        self.threshold
    }

    /// Change the suggestion threshold.
    pub fn set_threshold(&mut self, threshold: usize) {
        self.threshold = threshold.max(1);
    }

    /// Tokens currently being counted.
    pub fn tracked(&self) -> usize {
        self.counts.len()
    }

    /// Forget every count.
    pub fn clear(&mut self) {
        self.counts.clear();
    }

    /// Count one undo of `typed`. Returns a suggestion once the threshold is
    /// reached, and resets that token's count.
    pub fn record_undo(&mut self, typed: &str) -> Option<Suggestion> {
        if !self.enabled {
            return None;
        }
        let token = typed.trim();
        if token.is_empty() || token.chars().count() > MAX_TOKEN_CHARS {
            return None;
        }
        let key = token.to_lowercase();
        if !self.counts.contains_key(&key) && self.counts.len() >= self.capacity {
            // Bounded: forget the least recently useful entry.
            if let Some(first) = self.counts.keys().next().cloned() {
                self.counts.remove(&first);
            }
        }
        let count = self.counts.entry(key.clone()).or_insert(0);
        *count += 1;
        // u32 to usize is lossless; the other direction would truncate a
        // large configured threshold and suggest after the first undo.
        if *count as usize >= self.threshold {
            self.counts.remove(&key);
            return Some(Suggestion {
                token: token.to_string(),
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_after_the_threshold() {
        let mut learning = Learning::new(3);
        assert_eq!(learning.record_undo("ghbdtn"), None);
        assert_eq!(learning.record_undo("ghbdtn"), None);
        assert_eq!(
            learning.record_undo("ghbdtn"),
            Some(Suggestion {
                token: "ghbdtn".into()
            })
        );
    }

    #[test]
    fn the_count_resets_after_a_suggestion() {
        let mut learning = Learning::new(2);
        assert!(learning.record_undo("word").is_none());
        assert!(learning.record_undo("word").is_some());
        assert!(learning.record_undo("word").is_none());
    }

    #[test]
    fn matching_ignores_case_and_surrounding_space() {
        let mut learning = Learning::new(2);
        learning.record_undo(" Ghbdtn ");
        assert_eq!(
            learning.record_undo("ghbdtn"),
            Some(Suggestion {
                token: "ghbdtn".into()
            })
        );
    }

    #[test]
    fn disabled_or_empty_input_is_ignored() {
        let mut learning = Learning::new(1);
        assert_eq!(learning.record_undo(""), None);
        learning.set_enabled(false);
        assert_eq!(learning.record_undo("word"), None);
        assert_eq!(learning.tracked(), 0);
    }

    #[test]
    fn a_huge_threshold_never_suggests_early() {
        // Above u32 on 64-bit targets: the old cast wrapped to a small value.
        let mut learning = Learning::new(usize::MAX / 2 + 2);
        assert_eq!(learning.record_undo("word"), None);
    }

    #[test]
    fn stays_bounded() {
        let mut learning = Learning::new(100);
        for index in 0..(DEFAULT_CAPACITY + 10) {
            learning.record_undo(&format!("word{index}"));
        }
        assert!(learning.tracked() <= DEFAULT_CAPACITY);
    }
}
