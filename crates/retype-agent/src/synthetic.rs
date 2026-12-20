//! Guard against Retype's own injected key events.
//!
//! Injection is asynchronous: the backend's synthetic events come back through
//! the capture path. The guard arms with the exact sequence it is about to
//! inject and drops matching events. Unmatched events are user input and pass
//! through untouched.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// A platform-neutral key signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeySignature {
    /// Platform key code.
    pub code: u32,
    /// Whether the key went down.
    pub pressed: bool,
}

impl KeySignature {
    /// Signature for one key event.
    pub fn new(code: u32, pressed: bool) -> Self {
        Self { code, pressed }
    }
}

/// Matches expected injected events within a time window.
#[derive(Clone, Debug)]
pub struct SyntheticGuard {
    expected: VecDeque<KeySignature>,
    deadline: Option<Instant>,
    window: Duration,
}

impl SyntheticGuard {
    /// Guard that forgets armed events after `window`.
    pub fn new(window: Duration) -> Self {
        Self {
            expected: VecDeque::new(),
            deadline: None,
            window,
        }
    }

    /// Arm the guard with the sequence that is about to be injected.
    pub fn arm(&mut self, expected: impl IntoIterator<Item = KeySignature>, now: Instant) {
        self.expected.clear();
        self.expected.extend(expected);
        self.deadline = if self.expected.is_empty() {
            None
        } else {
            Some(now + self.window)
        };
    }

    /// Whether injected events are still expected.
    pub fn is_armed(&self) -> bool {
        !self.expected.is_empty()
    }

    /// Drop the event if it is one of the expected injected events.
    ///
    /// The X server can swallow a single injected event (for example a press
    /// for a key that is still held). Waiting strictly for the next expected
    /// event would then let every later injected event through as user input
    /// and garble the replacement. Match anywhere in the queue instead and
    /// discard the events that can no longer arrive.
    pub fn should_drop(&mut self, key: KeySignature, now: Instant) -> bool {
        self.expire(now);
        let Some(position) = self.expected.iter().position(|expected| *expected == key) else {
            return false;
        };
        self.expected.drain(..=position);
        if self.expected.is_empty() {
            self.deadline = None;
        }
        true
    }

    fn expire(&mut self, now: Instant) {
        if self.deadline.is_some_and(|deadline| now >= deadline) {
            self.expected.clear();
            self.deadline = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: u32, pressed: bool) -> KeySignature {
        KeySignature::new(code, pressed)
    }

    #[test]
    fn drops_the_expected_sequence() {
        let now = Instant::now();
        let mut guard = SyntheticGuard::new(Duration::from_millis(500));
        guard.arm([key(10, true), key(10, false)], now);
        assert!(guard.should_drop(key(10, true), now));
        assert!(guard.should_drop(key(10, false), now));
        assert!(!guard.is_armed());
    }

    #[test]
    fn passes_user_events_through() {
        let now = Instant::now();
        let mut guard = SyntheticGuard::new(Duration::from_millis(500));
        guard.arm([key(10, true), key(10, false)], now);
        assert!(!guard.should_drop(key(11, true), now));
        assert!(guard.should_drop(key(10, true), now));
        assert!(guard.should_drop(key(10, false), now));
    }

    #[test]
    fn user_event_between_expected_events_does_not_break_matching() {
        let now = Instant::now();
        let mut guard = SyntheticGuard::new(Duration::from_millis(500));
        guard.arm([key(10, true), key(10, false)], now);
        assert!(guard.should_drop(key(10, true), now));
        assert!(!guard.should_drop(key(11, true), now));
        assert!(guard.should_drop(key(10, false), now));
    }

    #[test]
    fn same_code_with_wrong_press_state_passes() {
        let now = Instant::now();
        let mut guard = SyntheticGuard::new(Duration::from_millis(500));
        guard.arm([key(10, true)], now);
        assert!(!guard.should_drop(key(10, false), now));
        assert!(guard.should_drop(key(10, true), now));
    }

    #[test]
    fn a_swallowed_event_does_not_leak_the_rest() {
        let now = Instant::now();
        let mut guard = SyntheticGuard::new(Duration::from_millis(500));
        guard.arm(
            [key(10, true), key(10, false), key(11, true), key(11, false)],
            now,
        );
        // The press for 10 never comes back (swallowed by the server).
        assert!(guard.should_drop(key(10, false), now));
        assert!(guard.should_drop(key(11, true), now));
        assert!(guard.should_drop(key(11, false), now));
        assert!(!guard.is_armed());
        // A user event after the burst is no longer swallowed.
        assert!(!guard.should_drop(key(12, true), now));
    }

    #[test]
    fn expires_after_the_window() {
        let now = Instant::now();
        let mut guard = SyntheticGuard::new(Duration::from_millis(500));
        guard.arm([key(10, true)], now);
        let later = now + Duration::from_millis(501);
        assert!(!guard.should_drop(key(10, true), later));
        assert!(!guard.is_armed());
    }

    #[test]
    fn rearming_replaces_the_sequence() {
        let now = Instant::now();
        let mut guard = SyntheticGuard::new(Duration::from_millis(500));
        guard.arm([key(10, true)], now);
        guard.arm([key(20, true)], now);
        assert!(!guard.should_drop(key(10, true), now));
        assert!(guard.should_drop(key(20, true), now));
    }
}
