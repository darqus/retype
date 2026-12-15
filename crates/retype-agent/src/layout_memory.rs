//! Remembers the last layout used in each running application.
//!
//! Memory is keyed by process id, so it only covers the running instance: a
//! restarted application gets a new process id and no stale layout is
//! restored. Entries are bounded and the oldest one is dropped first.

use std::collections::{HashMap, VecDeque};

/// Default number of applications remembered at once.
pub const DEFAULT_CAPACITY: usize = 32;

/// Per-application layout memory.
#[derive(Debug)]
pub struct LayoutMemory {
    layouts: HashMap<u32, String>,
    order: VecDeque<u32>,
    current: Option<u32>,
    capacity: usize,
}

impl Default for LayoutMemory {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY)
    }
}

impl LayoutMemory {
    /// Memory for at most `capacity` applications (at least one).
    pub fn new(capacity: usize) -> Self {
        Self {
            layouts: HashMap::new(),
            order: VecDeque::new(),
            current: None,
            capacity: capacity.max(1),
        }
    }

    /// Whether `process_id` is already the focused application.
    pub fn is_current(&self, process_id: u32) -> bool {
        self.current == Some(process_id)
    }

    /// Note that `process_id` is focused with `layout` active.
    ///
    /// Saves the layout for the application that just lost focus and returns
    /// the layout remembered for the newly focused one, if any. Repeating the
    /// same process id is a no-op.
    pub fn focus(&mut self, process_id: u32, layout: &str) -> Option<String> {
        if self.current == Some(process_id) {
            return None;
        }
        if let Some(previous) = self.current {
            self.remember(previous, layout);
        }
        self.current = Some(process_id);
        self.layouts.get(&process_id).cloned()
    }

    /// Forget everything, for example when an excluded application is focused.
    pub fn clear(&mut self) {
        self.layouts.clear();
        self.order.clear();
        self.current = None;
    }

    fn remember(&mut self, process_id: u32, layout: &str) {
        if !self.layouts.contains_key(&process_id) {
            if self.order.len() >= self.capacity {
                if let Some(oldest) = self.order.pop_front() {
                    self.layouts.remove(&oldest);
                }
            }
            self.order.push_back(process_id);
        }
        self.layouts.insert(process_id, layout.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_the_layout_of_a_previous_application() {
        let mut memory = LayoutMemory::default();
        // Browser focused in English.
        assert_eq!(memory.focus(10, "en"), None);
        // Editor focused, the user switches it to Russian.
        assert_eq!(memory.focus(20, "en"), None);
        // Browser regains focus: English is restored, the editor is saved as
        // Russian.
        assert_eq!(memory.focus(10, "ru"), Some("en".into()));
        assert_eq!(memory.focus(20, "en"), Some("ru".into()));
    }

    #[test]
    fn repeated_focus_is_a_no_op() {
        let mut memory = LayoutMemory::default();
        memory.focus(10, "en");
        assert_eq!(memory.focus(10, "ru"), None);
        assert_eq!(memory.focus(10, "ru"), None);
    }

    #[test]
    fn a_restarted_application_has_no_stale_memory() {
        let mut memory = LayoutMemory::default();
        memory.focus(10, "en");
        memory.focus(20, "ru");
        // A new instance of the same application gets a new process id.
        assert_eq!(memory.focus(11, "ru"), None);
    }

    #[test]
    fn entries_are_bounded() {
        let mut memory = LayoutMemory::new(2);
        memory.focus(1, "en");
        memory.focus(2, "en");
        memory.focus(3, "en");
        // Process 1 was the oldest and is gone.
        assert_eq!(memory.focus(1, "ru"), None);
        // Process 3 kept the layout it had when it lost focus.
        assert_eq!(memory.focus(3, "en"), Some("ru".into()));
    }

    #[test]
    fn clear_forgets_everything() {
        let mut memory = LayoutMemory::default();
        memory.focus(1, "en");
        memory.focus(2, "en");
        memory.clear();
        assert_eq!(memory.focus(1, "ru"), None);
    }
}
