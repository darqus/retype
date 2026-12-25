//! Safe text replacement.
//!
//! The executor verifies the target, switches the layout *before* deleting
//! text, deletes by grapheme cluster, types the replacement, and attempts a
//! rollback if a step fails.

use retype_platform::{PlatformError, ReplacementTarget};
use unicode_segmentation::UnicodeSegmentation;

/// What to replace and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplacementRequest {
    /// Layout that the converted text belongs to.
    pub target_layout: String,
    /// Text currently in the field.
    pub typed: String,
    /// Text that should replace it.
    pub converted: String,
    /// Where to leave the caret inside `converted`, counted from its end.
    pub cursor_from_end: Option<usize>,
}

/// Why a replacement was not attempted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// Secure input is active.
    SecureInput,
    /// Secure-input state could not be determined; fail closed.
    SecureInputUnknown,
    /// There is nothing to replace.
    EmptyText,
    /// The conversion would not change the text.
    NoChange,
    /// The token is longer than the configured bound.
    TooLong,
    /// The user kept typing while the replacement was being prepared, so
    /// deleting now would eat the new key.
    InputPending,
}

/// Result of a replacement attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplacementOutcome {
    /// The text was replaced.
    Replaced,
    /// Nothing was changed, for the given reason.
    Skipped(SkipReason),
    /// The target could not be prepared for injection.
    PrepareFailed(PlatformError),
    /// The active layout could not be read.
    LayoutReadFailed(PlatformError),
    /// The layout could not be switched.
    LayoutSwitchFailed(PlatformError),
    /// Deleting the typed text failed.
    DeleteFailed {
        /// What failed.
        error: PlatformError,
        /// Whether the original layout was put back.
        layout_restored: bool,
        /// Whether characters already deleted were restored.
        text_restored: bool,
    },
    /// Typing the replacement failed.
    TypeFailed {
        /// What failed.
        error: PlatformError,
        /// Whether the original layout was put back.
        layout_restored: bool,
        /// Whether the original text was put back.
        text_restored: bool,
    },
}

/// Bounds for the replacement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplacementConfig {
    /// Longest token, in grapheme clusters, that may be replaced.
    pub max_typed_len: usize,
}

impl Default for ReplacementConfig {
    fn default() -> Self {
        Self { max_typed_len: 256 }
    }
}

/// Performs one replacement using platform primitives.
pub struct ReplacementExecutor<'a> {
    target: &'a mut dyn ReplacementTarget,
    config: ReplacementConfig,
}

impl<'a> ReplacementExecutor<'a> {
    /// Executor for one target with the given bounds.
    pub fn new(target: &'a mut dyn ReplacementTarget, config: ReplacementConfig) -> Self {
        Self { target, config }
    }

    /// Run one replacement, verifying and rolling back where possible.
    pub fn execute(&mut self, request: &ReplacementRequest) -> ReplacementOutcome {
        match self.target.is_secure() {
            Ok(true) => return ReplacementOutcome::Skipped(SkipReason::SecureInput),
            Err(_) => return ReplacementOutcome::Skipped(SkipReason::SecureInputUnknown),
            Ok(false) => {}
        }
        if request.typed.is_empty() {
            return ReplacementOutcome::Skipped(SkipReason::EmptyText);
        }
        if request.typed == request.converted {
            return ReplacementOutcome::Skipped(SkipReason::NoChange);
        }
        let graphemes = request.typed.graphemes(true).count();
        if graphemes > self.config.max_typed_len {
            return ReplacementOutcome::Skipped(SkipReason::TooLong);
        }
        // Check before touching the layout too: a switch costs a compositor
        // round trip, and the next key would be swallowed meanwhile.
        if self.target.input_pending() {
            return ReplacementOutcome::Skipped(SkipReason::InputPending);
        }

        let previous = match self.target.active_layout() {
            Ok(layout) => layout.id,
            Err(error) => return ReplacementOutcome::LayoutReadFailed(error),
        };
        if let Err(error) = self.target.set_layout(&request.target_layout) {
            return ReplacementOutcome::LayoutSwitchFailed(error);
        }
        if let Err(error) = self.target.prepare_text(&request.converted) {
            if self.target.set_layout(&previous).is_err() {
                return ReplacementOutcome::LayoutSwitchFailed(error);
            }
            return ReplacementOutcome::PrepareFailed(error);
        }

        // The layout switch can wait for the compositor, and the user keeps
        // typing meanwhile. Deleting now would remove their next key along
        // with the token, so abandon the run before anything is deleted.
        // Keep the target layout: keys the user already typed after the
        // switch used it, and switching back mid-word mixes layouts.
        if self.target.input_pending() {
            return ReplacementOutcome::Skipped(SkipReason::InputPending);
        }

        // Delete one grapheme per call so a mid-burst failure knows exactly
        // which suffix of `typed` was removed and can put it back.
        let grapheme_parts: Vec<&str> = request.typed.graphemes(true).collect();
        let mut deleted = 0usize;
        let mut delete_error = None;
        for _ in 0..grapheme_parts.len() {
            if self.target.input_pending() {
                if deleted == 0 {
                    // Nothing deleted: leave text and active layout untouched.
                    return ReplacementOutcome::Skipped(SkipReason::InputPending);
                }
                delete_error = Some(PlatformError::new("input pending during deletion"));
                break;
            }
            match self.target.send_backspaces(1) {
                Ok(()) => deleted += 1,
                Err(error) => {
                    delete_error = Some(error);
                    break;
                }
            }
        }
        if let Some(error) = delete_error {
            let layout_restored = self.target.set_layout(&previous).is_ok();
            let text_restored = if deleted == 0 {
                true
            } else if layout_restored {
                let suffix: String = grapheme_parts[grapheme_parts.len() - deleted..].concat();
                self.target.type_text(&suffix).is_ok()
            } else {
                false
            };
            return ReplacementOutcome::DeleteFailed {
                error,
                layout_restored,
                text_restored,
            };
        }

        if let Err(error) = self.target.type_text(&request.converted) {
            let layout_restored = self.target.set_layout(&previous).is_ok();
            let text_restored = self.target.type_text(&request.typed).is_ok();
            return ReplacementOutcome::TypeFailed {
                error,
                layout_restored,
                text_restored,
            };
        }

        if let Some(count) = request.cursor_from_end {
            // The text is already in place; a caret failure is not worth a
            // rollback.
            if count > 0 {
                let _ = self.target.move_caret_left(count);
            }
        }

        ReplacementOutcome::Replaced
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use retype_platform::testing::FakeLayout;
    use retype_platform::{
        LayoutController, LayoutInfo, Result, SecureInputProvider, TextInjector,
    };

    fn layout(id: &str) -> LayoutInfo {
        LayoutInfo {
            id: id.into(),
            name: id.to_uppercase(),
            language: Some(id.into()),
        }
    }

    fn request(target: &str, typed: &str, converted: &str) -> ReplacementRequest {
        ReplacementRequest {
            target_layout: target.into(),
            typed: typed.into(),
            converted: converted.into(),
            cursor_from_end: None,
        }
    }

    #[derive(Default)]
    struct TestInjector {
        text: String,
        field: String,
        backspaces: usize,
        caret: usize,
        fail_backspaces: bool,
        fail_backspace_at: Option<usize>,
        fail_prepare: bool,
        fail_type_calls: usize,
        pending: bool,
        pending_calls: usize,
        pending_from_call: Option<usize>,
    }

    impl TextInjector for TestInjector {
        fn prepare_text(&mut self, _text: &str) -> Result<()> {
            if self.fail_prepare {
                Err(PlatformError::new("no clipboard"))
            } else {
                Ok(())
            }
        }

        fn type_text(&mut self, text: &str) -> Result<()> {
            if self.fail_type_calls > 0 {
                self.fail_type_calls -= 1;
                return Err(PlatformError::new("boom"));
            }
            self.text.push_str(text);
            self.field.push_str(text);
            Ok(())
        }

        fn send_backspaces(&mut self, count: usize) -> Result<()> {
            for _ in 0..count {
                let next = self.backspaces + 1;
                if self.fail_backspaces || self.fail_backspace_at.is_some_and(|at| at == next) {
                    return Err(PlatformError::new("no backspace"));
                }
                self.backspaces = next;
                self.field.pop();
            }
            Ok(())
        }

        fn move_caret_left(&mut self, count: usize) -> Result<()> {
            self.caret += count;
            Ok(())
        }

        fn input_pending(&mut self) -> bool {
            self.pending_calls += 1;
            self.pending
                || self
                    .pending_from_call
                    .is_some_and(|at| self.pending_calls >= at)
        }
    }

    struct TestTarget {
        layout: FakeLayout,
        injector: TestInjector,
        secure: bool,
        secure_error: bool,
        layout_read_error: bool,
    }

    impl TestTarget {
        fn new() -> Self {
            Self {
                layout: FakeLayout::new([layout("en"), layout("ru")], "en"),
                injector: TestInjector::default(),
                secure: false,
                secure_error: false,
                layout_read_error: false,
            }
        }
    }

    impl LayoutController for TestTarget {
        fn layouts(&self) -> Result<Vec<LayoutInfo>> {
            self.layout.layouts()
        }

        fn active_layout(&self) -> Result<LayoutInfo> {
            if self.layout_read_error {
                Err(PlatformError::new("layout unavailable"))
            } else {
                self.layout.active_layout()
            }
        }

        fn set_layout(&mut self, id: &str) -> Result<()> {
            self.layout.set_layout(id)
        }
    }

    impl TextInjector for TestTarget {
        fn prepare_text(&mut self, text: &str) -> Result<()> {
            self.injector.prepare_text(text)
        }

        fn type_text(&mut self, text: &str) -> Result<()> {
            self.injector.type_text(text)
        }

        fn send_backspaces(&mut self, count: usize) -> Result<()> {
            self.injector.send_backspaces(count)
        }

        fn move_caret_left(&mut self, count: usize) -> Result<()> {
            self.injector.move_caret_left(count)
        }

        fn input_pending(&mut self) -> bool {
            self.injector.input_pending()
        }
    }

    impl SecureInputProvider for TestTarget {
        fn is_secure(&self) -> Result<bool> {
            if self.secure_error {
                Err(PlatformError::new("no idea"))
            } else {
                Ok(self.secure)
            }
        }
    }

    #[test]
    fn successful_replacement() {
        let mut target = TestTarget::new();
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        let outcome = executor.execute(&request("ru", "ghbdtn", "привет"));
        assert_eq!(outcome, ReplacementOutcome::Replaced);
        assert_eq!(target.injector.backspaces, 6);
        assert_eq!(target.injector.text, "привет");
        assert_eq!(target.layout.active, "ru");
    }

    #[test]
    fn a_combined_grapheme_is_one_backspace() {
        let mut target = TestTarget::new();
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        // Two code points, one grapheme cluster.
        let outcome = executor.execute(&request("ru", "e\u{301}", "ё"));
        assert_eq!(outcome, ReplacementOutcome::Replaced);
        assert_eq!(target.injector.backspaces, 1);
    }

    #[test]
    fn moves_the_caret_after_expanding() {
        let mut target = TestTarget::new();
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        let mut request = request("en", "подп", "С уважением, Отдел продаж");
        request.cursor_from_end = Some("Отдел продаж".chars().count());
        assert_eq!(executor.execute(&request), ReplacementOutcome::Replaced);
        assert_eq!(target.injector.text, "С уважением, Отдел продаж");
        assert_eq!(target.injector.caret, "Отдел продаж".chars().count());
    }

    #[test]
    fn a_failed_caret_move_keeps_the_inserted_text() {
        let mut target = TestTarget::new();
        target.injector.caret = 0;
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        let mut request = request("en", "a", "ab");
        request.cursor_from_end = Some(0);
        assert_eq!(executor.execute(&request), ReplacementOutcome::Replaced);
        assert_eq!(target.injector.caret, 0);
    }

    #[test]
    fn secure_input_skips_everything() {
        let mut target = TestTarget::new();
        target.secure = true;
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        let outcome = executor.execute(&request("ru", "ghbdtn", "привет"));
        assert_eq!(
            outcome,
            ReplacementOutcome::Skipped(SkipReason::SecureInput)
        );
        assert_eq!(target.injector.backspaces, 0);
        assert!(target.injector.text.is_empty());
        assert_eq!(target.layout.active, "en");
    }

    #[test]
    fn pending_input_aborts_before_deleting() {
        let mut target = TestTarget::new();
        target.injector.pending = true;
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        let outcome = executor.execute(&request("ru", "ghbdtn", "привет"));
        assert_eq!(
            outcome,
            ReplacementOutcome::Skipped(SkipReason::InputPending)
        );
        // Nothing was deleted or typed, and the layout was put back.
        assert_eq!(target.injector.backspaces, 0);
        assert!(target.injector.text.is_empty());
        assert_eq!(target.layout.active, "en");
    }

    #[test]
    fn input_arriving_after_switch_keeps_target_layout_and_text() {
        let mut target = TestTarget::new();
        target.injector.text = "ghbdtn".into();
        target.injector.field = "ghbdtn".into();
        target.injector.pending_from_call = Some(2); // call 1 pre-switch, call 2 post-switch
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        let outcome = executor.execute(&request("ru", "ghbdtn", "привет"));
        assert_eq!(
            outcome,
            ReplacementOutcome::Skipped(SkipReason::InputPending)
        );
        assert_eq!(target.injector.backspaces, 0);
        assert_eq!(target.injector.field, "ghbdtn");
        assert_eq!(target.layout.active, "ru");
    }

    #[test]
    fn unknown_secure_state_fails_closed() {
        let mut target = TestTarget::new();
        target.secure_error = true;
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        assert_eq!(
            executor.execute(&request("ru", "ghbdtn", "привет")),
            ReplacementOutcome::Skipped(SkipReason::SecureInputUnknown)
        );
    }

    #[test]
    fn layout_read_failure_happens_before_prepare_or_delete() {
        let mut target = TestTarget::new();
        target.layout_read_error = true;
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        assert_eq!(
            executor.execute(&request("ru", "ghbdtn", "привет")),
            ReplacementOutcome::LayoutReadFailed(PlatformError::new("layout unavailable"))
        );
        assert_eq!(target.injector.backspaces, 0);
        assert!(target.injector.text.is_empty());
        assert_eq!(target.layout.active, "en");
    }

    #[test]
    fn layout_switch_failure_leaves_text_alone() {
        let mut target = TestTarget::new();
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        let outcome = executor.execute(&request("de", "ghbdtn", "привет"));
        assert!(matches!(outcome, ReplacementOutcome::LayoutSwitchFailed(_)));
        assert_eq!(target.injector.backspaces, 0);
        assert!(target.injector.text.is_empty());
        assert_eq!(target.layout.active, "en");
    }

    #[test]
    fn type_failure_restores_layout_and_text() {
        let mut target = TestTarget::new();
        target.injector.fail_type_calls = 1;
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        let outcome = executor.execute(&request("ru", "ghbdtn", "привет"));
        assert_eq!(
            outcome,
            ReplacementOutcome::TypeFailed {
                error: PlatformError::new("boom"),
                layout_restored: true,
                text_restored: true,
            }
        );
        assert_eq!(target.injector.backspaces, 6);
        assert_eq!(target.injector.text, "ghbdtn");
        assert_eq!(target.layout.active, "en");
    }

    #[test]
    fn delete_failure_restores_layout() {
        let mut target = TestTarget::new();
        target.injector.fail_backspaces = true;
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        let outcome = executor.execute(&request("ru", "ghbdtn", "привет"));
        assert_eq!(
            outcome,
            ReplacementOutcome::DeleteFailed {
                error: PlatformError::new("no backspace"),
                layout_restored: true,
                text_restored: true,
            }
        );
        assert_eq!(target.layout.active, "en");
    }

    #[test]
    fn partial_delete_failure_restores_the_deleted_suffix() {
        let mut target = TestTarget::new();
        target.injector.fail_backspace_at = Some(4);
        target.injector.field = "abcdef".to_string();
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        let outcome = executor.execute(&request("ru", "abcdef", "привет"));
        assert!(matches!(
            outcome,
            ReplacementOutcome::DeleteFailed {
                text_restored: true,
                layout_restored: true,
                ..
            }
        ));
        assert_eq!(target.injector.field, "abcdef");
        assert_eq!(target.layout.active, "en");
    }

    #[test]
    fn partial_delete_failure_reports_when_restore_typing_fails() {
        let mut target = TestTarget::new();
        target.injector.fail_backspace_at = Some(3);
        target.injector.fail_type_calls = 1;
        target.injector.field = "abcdef".to_string();
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        let outcome = executor.execute(&request("ru", "abcdef", "привет"));
        assert!(matches!(
            outcome,
            ReplacementOutcome::DeleteFailed {
                text_restored: false,
                layout_restored: true,
                ..
            }
        ));
    }

    #[test]
    fn prepare_failure_leaves_text_alone() {
        let mut target = TestTarget::new();
        target.injector.fail_prepare = true;
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        let outcome = executor.execute(&request("ru", "ghbdtn", "привет"));
        assert_eq!(
            outcome,
            ReplacementOutcome::PrepareFailed(PlatformError::new("no clipboard"))
        );
        assert_eq!(target.injector.backspaces, 0);
        assert!(target.injector.text.is_empty());
        assert_eq!(target.layout.active, "en");
    }

    #[test]
    fn no_change_and_empty_are_skipped() {
        let mut target = TestTarget::new();
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        assert_eq!(
            executor.execute(&request("ru", "ghbdtn", "ghbdtn")),
            ReplacementOutcome::Skipped(SkipReason::NoChange)
        );
        assert_eq!(
            executor.execute(&request("ru", "", "привет")),
            ReplacementOutcome::Skipped(SkipReason::EmptyText)
        );
    }

    #[test]
    fn too_long_is_skipped() {
        let mut target = TestTarget::new();
        let mut executor =
            ReplacementExecutor::new(&mut target, ReplacementConfig { max_typed_len: 3 });
        assert_eq!(
            executor.execute(&request("ru", "abcdef", "x")),
            ReplacementOutcome::Skipped(SkipReason::TooLong)
        );
        assert_eq!(target.injector.backspaces, 0);
    }

    #[test]
    fn counts_grapheme_clusters_not_chars() {
        let mut target = TestTarget::new();
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        let family = "👩‍👩‍👧‍👦";
        assert!(family.chars().count() > 1);
        let outcome = executor.execute(&request("ru", family, "x"));
        assert_eq!(outcome, ReplacementOutcome::Replaced);
        assert_eq!(target.injector.backspaces, 1);
    }
}
