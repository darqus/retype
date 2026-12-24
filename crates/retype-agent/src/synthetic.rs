//! Guard against Retype's own injected key events.
//!
//! Injection is asynchronous: the backend's synthetic events come back through
//! the capture path. The guard arms with the exact sequence it is about to
//! inject and drops matching events. Unmatched events are user input and pass
//! through untouched.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Upper bound of unmatched expected events kept by the guard.
const MAX_EXPECTED_EVENTS: usize = 8192;

/// A platform-neutral key signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeySignature {
    /// Platform key code.
    pub code: u32,
    /// Whether the key went down.
    pub pressed: bool,
    /// Whether the event was injected by Retype rather than typed by the user.
    pub synthetic: bool,
}

impl KeySignature {
    /// Signature for one injected key event.
    pub fn new(code: u32, pressed: bool) -> Self {
        Self {
            code,
            pressed,
            synthetic: true,
        }
    }

    /// Signature for a key event from the user's own keyboard.
    ///
    /// The guard never drops these, even when they match an injected event:
    /// a real key press must not be swallowed.
    pub fn user(code: u32, pressed: bool) -> Self {
        Self {
            code,
            pressed,
            synthetic: false,
        }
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

    /// Add another injection batch after already-armed events.
    ///
    /// Injection on X11 happens in stages (paste chord, backspaces, retype),
    /// and the tail of one stage can still be on its way when the next stage
    /// is sent. Replacing the queue there would leak the old tail as user
    /// input. The list stays bounded and expires on the original deadline.
    pub fn append(&mut self, more: impl IntoIterator<Item = KeySignature>, now: Instant) {
        self.expire(now);
        for signature in more {
            if self.expected.len() >= MAX_EXPECTED_EVENTS {
                break;
            }
            self.expected.push_back(signature);
        }
        self.deadline = if self.expected.is_empty() {
            None
        } else {
            let next = now + self.window;
            Some(match self.deadline {
                Some(existing) if existing >= next => existing,
                _ => next,
            })
        };
    }

    /// Whether injected events are still expected.
    pub fn is_armed(&self) -> bool {
        !self.expected.is_empty()
    }

    /// Drop the event if it is the next expected injected event.
    pub fn should_drop(&mut self, key: KeySignature, now: Instant) -> bool {
        self.expire(now);
        if !key.synthetic {
            // The user's own key can look like a later injected one; never
            // consume it, and leave the expected sequence untouched.
            return false;
        }
        match self.expected.front().copied() {
            Some(expected) if expected == key => {
                self.expected.pop_front();
                if self.expected.is_empty() {
                    self.deadline = None;
                }
                true
            }
            _ => false,
        }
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
    fn a_user_event_is_never_dropped() {
        let now = Instant::now();
        let mut guard = SyntheticGuard::new(Duration::from_millis(500));
        guard.arm([key(10, true), key(10, false)], now);
        assert!(!guard.should_drop(KeySignature::user(10, true), now));
        assert!(guard.is_armed());
        assert!(guard.should_drop(key(10, true), now));
        assert!(guard.should_drop(key(10, false), now));
    }

    #[test]
    fn a_later_match_does_not_consume_earlier_events() {
        let now = Instant::now();
        let mut guard = SyntheticGuard::new(Duration::from_millis(500));
        guard.arm(
            [key(10, true), key(10, false), key(11, true), key(11, false)],
            now,
        );
        // The user can press a key that also appears later in the injected
        // burst. Draining the earlier events would leak them as user input,
        // so only the next expected event matches.
        assert!(!guard.should_drop(key(11, true), now));
        assert!(guard.should_drop(key(10, true), now));
        assert!(guard.should_drop(key(10, false), now));
        assert!(guard.should_drop(key(11, true), now));
        assert!(guard.should_drop(key(11, false), now));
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
    fn append_keeps_unarrived_tail_before_new_batch() {
        let now = Instant::now();
        let mut guard = SyntheticGuard::new(Duration::from_millis(500));
        guard.arm([key(10, true), key(10, false)], now);
        // First release has not arrived yet when the second batch is sent.
        guard.append([key(11, true), key(11, false)], now);
        assert!(guard.should_drop(key(10, true), now));
        assert!(guard.should_drop(key(10, false), now));
        assert!(guard.should_drop(key(11, true), now));
        assert!(guard.should_drop(key(11, false), now));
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
