//! Bounded clipboard history.
//!
//! Capture is opt-in at the application layer; this type only implements the
//! storage rules: text entries, most-recent-first, de-duplicated, bounded by a
//! capacity and a per-entry size limit.

use std::collections::VecDeque;

use crate::escape::{escape_field, unescape_field};

/// Default number of retained entries.
pub const DEFAULT_CAPACITY: usize = 30;
/// Default maximum entry length in characters.
pub const DEFAULT_MAX_ENTRY_CHARS: usize = 100_000;

/// In-memory clipboard history, newest first.
#[derive(Clone, Debug)]
pub struct ClipboardHistory {
    capacity: usize,
    max_entry_chars: usize,
    paused: bool,
    entries: VecDeque<String>,
}

impl Default for ClipboardHistory {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY, DEFAULT_MAX_ENTRY_CHARS)
    }
}

impl ClipboardHistory {
    /// Empty history with the given bounds.
    pub fn new(capacity: usize, max_entry_chars: usize) -> Self {
        Self {
            capacity,
            max_entry_chars,
            paused: false,
            entries: VecDeque::new(),
        }
    }

    /// Maximum number of entries.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Change the capacity, dropping the oldest entries.
    pub fn set_capacity(&mut self, capacity: usize) {
        self.capacity = capacity;
        while self.entries.len() > self.capacity {
            self.entries.pop_back();
        }
    }

    /// Maximum characters per entry.
    pub fn max_entry_chars(&self) -> usize {
        self.max_entry_chars
    }

    /// Change the entry limit, dropping longer entries.
    pub fn set_max_entry_chars(&mut self, max: usize) {
        self.max_entry_chars = max;
        self.entries
            .retain(|entry| entry.chars().count() <= self.max_entry_chars);
    }

    /// Whether capture is paused.
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Pause capture. Existing entries are kept.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Number of stored entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is stored.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Entries from newest to oldest.
    pub fn entries(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(String::as_str)
    }

    /// Entry at `index`, newest first.
    pub fn get(&self, index: usize) -> Option<&str> {
        self.entries.get(index).map(String::as_str)
    }

    /// Record a copied text. Returns whether it was stored.
    ///
    /// Empty or oversized entries are rejected, and a duplicate is moved to
    /// the front instead of being stored twice.
    pub fn push(&mut self, text: &str) -> bool {
        if self.paused || self.capacity == 0 || text.is_empty() {
            return false;
        }
        if text.chars().count() > self.max_entry_chars {
            return false;
        }
        if let Some(position) = self.entries.iter().position(|entry| entry == text) {
            self.entries.remove(position);
        }
        self.entries.push_front(text.to_string());
        while self.entries.len() > self.capacity {
            self.entries.pop_back();
        }
        true
    }

    /// Drop every entry.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Serialize for optional persistence.
    pub fn to_text(&self) -> String {
        let mut out = String::from(HEADER);
        out.push('\n');
        for entry in &self.entries {
            out.push_str(&escape_field(entry));
            out.push('\n');
        }
        out
    }

    /// Parse persisted history with the given limits.
    pub fn from_text(text: &str, capacity: usize, max_entry_chars: usize) -> Result<Self, String> {
        // Windows editors may add a UTF-8 BOM before the header.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut lines = text.lines();
        match lines.next() {
            Some(HEADER) => {}
            _ => return Err("history: missing header".into()),
        }
        // The file is newest first; push oldest first so the newest ends up
        // at the front and the capacity keeps the newest entries.
        let entries: Vec<&str> = lines.filter(|line| !line.is_empty()).collect();
        let mut history = Self::new(capacity, max_entry_chars);
        for line in entries.into_iter().rev() {
            history.push(&unescape_field(line));
        }
        Ok(history)
    }
}

const HEADER: &str = "# retype clipboard history v1";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_and_bounded() {
        let mut history = ClipboardHistory::new(3, 100);
        for text in ["one", "two", "three", "four"] {
            assert!(history.push(text));
        }
        assert_eq!(
            history.entries().collect::<Vec<_>>(),
            ["four", "three", "two"]
        );
        assert_eq!(history.len(), 3);
    }

    #[test]
    fn duplicate_moves_to_the_front() {
        let mut history = ClipboardHistory::default();
        history.push("hello");
        history.push("world");
        assert!(history.push("hello"));
        assert_eq!(history.entries().collect::<Vec<_>>(), ["hello", "world"]);
    }

    #[test]
    fn capacity_can_grow() {
        let mut history = ClipboardHistory::new(2, 100);
        for text in ["a", "b", "c"] {
            history.push(text);
        }
        history.set_capacity(100);
        for index in 0..98 {
            history.push(&format!("x{index}"));
        }
        assert_eq!(history.len(), 100);
    }

    #[test]
    fn shrinking_capacity_evicts_the_oldest() {
        let mut history = ClipboardHistory::new(5, 100);
        for text in ["a", "b", "c"] {
            history.push(text);
        }
        history.set_capacity(2);
        assert_eq!(history.entries().collect::<Vec<_>>(), ["c", "b"]);
    }

    #[test]
    fn rejects_empty_and_oversized_entries() {
        let mut history = ClipboardHistory::new(5, 4);
        assert!(!history.push(""));
        assert!(!history.push("12345"));
        assert!(history.push("1234"));
        assert_eq!(history.len(), 1);
    }

    #[test]
    fn pause_keeps_existing_entries() {
        let mut history = ClipboardHistory::default();
        history.push("before");
        history.set_paused(true);
        assert!(!history.push("during"));
        assert_eq!(history.entries().collect::<Vec<_>>(), ["before"]);
        history.set_paused(false);
        assert!(history.push("after"));
    }

    #[test]
    fn zero_capacity_stores_nothing() {
        let mut history = ClipboardHistory::new(0, 100);
        assert!(!history.push("x"));
        assert!(history.is_empty());
    }

    #[test]
    fn clear_removes_everything() {
        let mut history = ClipboardHistory::default();
        history.push("x");
        history.clear();
        assert!(history.is_empty());
    }

    #[test]
    fn text_roundtrip() {
        let mut history = ClipboardHistory::new(5, 100);
        history.push("one line\ntwo");
        history.push("plain");
        let parsed = ClipboardHistory::from_text(&history.to_text(), 5, 100).unwrap();
        assert_eq!(
            parsed.entries().collect::<Vec<_>>(),
            ["plain", "one line\ntwo"]
        );
    }

    #[test]
    fn text_requires_the_header() {
        assert!(ClipboardHistory::from_text("entry\n", 5, 100).is_err());
    }

    #[test]
    fn a_byte_order_mark_before_the_header_is_ignored() {
        let text = format!("\u{feff}{HEADER}\nentry\n");
        let history = ClipboardHistory::from_text(&text, 5, 100).unwrap();
        assert_eq!(history.entries().collect::<Vec<_>>(), ["entry"]);
    }

    #[test]
    fn parsing_applies_the_limits() {
        let text = format!("{HEADER}\nlong entry\nx\n");
        let parsed = ClipboardHistory::from_text(&text, 5, 3).unwrap();
        assert_eq!(parsed.entries().collect::<Vec<_>>(), ["x"]);
    }

    #[test]
    fn max_entry_change_drops_oversized_entries() {
        let mut history = ClipboardHistory::new(5, 100);
        history.push("short");
        history.push("a very long entry");
        history.set_max_entry_chars(10);
        assert_eq!(history.entries().collect::<Vec<_>>(), ["short"]);
    }
}
