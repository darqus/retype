//! Bounded clipboard history.
//!
//! Capture is opt-in at the application layer; this type only implements the
//! storage rules: text entries, most-recent-first, de-duplicated, bounded by a
//! capacity and a per-entry size limit.

use std::collections::VecDeque;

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
    pub fn new(capacity: usize, max_entry_chars: usize) -> Self {
        Self {
            capacity,
            max_entry_chars,
            paused: false,
            entries: VecDeque::new(),
        }
    }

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

    pub fn max_entry_chars(&self) -> usize {
        self.max_entry_chars
    }

    pub fn set_max_entry_chars(&mut self, max: usize) {
        self.max_entry_chars = max;
        self.entries
            .retain(|entry| entry.chars().count() <= self.max_entry_chars);
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Pause capture. Existing entries are kept.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Entries from newest to oldest.
    pub fn entries(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(String::as_str)
    }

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

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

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
    fn max_entry_change_drops_oversized_entries() {
        let mut history = ClipboardHistory::new(5, 100);
        history.push("short");
        history.push("a very long entry");
        history.set_max_entry_chars(10);
        assert_eq!(history.entries().collect::<Vec<_>>(), ["short"]);
    }
}
