//! Safe text replacement.
//!
//! The executor verifies the target, switches the layout *before* deleting
//! text, deletes by grapheme cluster, types the replacement, and attempts a
//! rollback if a step fails.

use retype_platform::{LayoutController, PlatformError, SecureInputProvider, TextInjector};
use unicode_segmentation::UnicodeSegmentation;

/// What to replace and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplacementRequest {
    pub target_layout: String,
    /// Text currently in the field.
    pub typed: String,
    /// Text that should replace it.
    pub converted: String,
}

/// Why a replacement was not attempted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    SecureInput,
    /// Secure-input state could not be determined; fail closed.
    SecureInputUnknown,
    EmptyText,
    NoChange,
    TooLong,
}

/// Result of a replacement attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplacementOutcome {
    Replaced,
    Skipped(SkipReason),
    LayoutReadFailed(PlatformError),
    LayoutSwitchFailed(PlatformError),
    DeleteFailed {
        error: PlatformError,
        layout_restored: bool,
    },
    TypeFailed {
        error: PlatformError,
        layout_restored: bool,
        text_restored: bool,
    },
}

/// Bounds for the replacement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplacementConfig {
    pub max_typed_len: usize,
}

impl Default for ReplacementConfig {
    fn default() -> Self {
        Self { max_typed_len: 256 }
    }
}

/// Performs one replacement using platform primitives.
pub struct ReplacementExecutor<'a> {
    layout: &'a mut dyn LayoutController,
    injector: &'a mut dyn TextInjector,
    secure_input: &'a dyn SecureInputProvider,
    config: ReplacementConfig,
}

impl<'a> ReplacementExecutor<'a> {
    pub fn new(
        layout: &'a mut dyn LayoutController,
        injector: &'a mut dyn TextInjector,
        secure_input: &'a dyn SecureInputProvider,
        config: ReplacementConfig,
    ) -> Self {
        Self {
            layout,
            injector,
            secure_input,
            config,
        }
    }

    pub fn execute(&mut self, request: &ReplacementRequest) -> ReplacementOutcome {
        match self.secure_input.is_secure() {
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

        let previous = match self.layout.active_layout() {
            Ok(layout) => layout.id,
            Err(error) => return ReplacementOutcome::LayoutReadFailed(error),
        };
        if let Err(error) = self.layout.set_layout(&request.target_layout) {
            return ReplacementOutcome::LayoutSwitchFailed(error);
        }

        if let Err(error) = self.injector.send_backspaces(graphemes) {
            let layout_restored = self.layout.set_layout(&previous).is_ok();
            return ReplacementOutcome::DeleteFailed {
                error,
                layout_restored,
            };
        }

        if let Err(error) = self.injector.type_text(&request.converted) {
            let layout_restored = self.layout.set_layout(&previous).is_ok();
            let text_restored = self.injector.type_text(&request.typed).is_ok();
            return ReplacementOutcome::TypeFailed {
                error,
                layout_restored,
                text_restored,
            };
        }

        ReplacementOutcome::Replaced
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use retype_platform::testing::{FakeLayout, FakeSecureInput, RecordingInjector};
    use retype_platform::{LayoutInfo, Result};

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
        }
    }

    fn fake_layout() -> FakeLayout {
        FakeLayout::new([layout("en"), layout("ru")], "en")
    }

    #[test]
    fn successful_replacement() {
        let mut layout = fake_layout();
        let mut injector = RecordingInjector::default();
        let secure = FakeSecureInput::default();
        let mut executor = ReplacementExecutor::new(
            &mut layout,
            &mut injector,
            &secure,
            ReplacementConfig::default(),
        );
        let outcome = executor.execute(&request("ru", "ghbdtn", "привет"));
        assert_eq!(outcome, ReplacementOutcome::Replaced);
        assert_eq!(injector.backspaces, 6);
        assert_eq!(injector.text, "привет");
        assert_eq!(layout.active, "ru");
    }

    #[test]
    fn secure_input_skips_everything() {
        let mut layout = fake_layout();
        let mut injector = RecordingInjector::default();
        let secure = FakeSecureInput { secure: true };
        let mut executor = ReplacementExecutor::new(
            &mut layout,
            &mut injector,
            &secure,
            ReplacementConfig::default(),
        );
        let outcome = executor.execute(&request("ru", "ghbdtn", "привет"));
        assert_eq!(
            outcome,
            ReplacementOutcome::Skipped(SkipReason::SecureInput)
        );
        assert_eq!(injector.backspaces, 0);
        assert!(injector.text.is_empty());
        assert_eq!(layout.active, "en");
    }

    #[test]
    fn unknown_secure_state_fails_closed() {
        struct BrokenSecure;
        impl SecureInputProvider for BrokenSecure {
            fn is_secure(&self) -> Result<bool> {
                Err(PlatformError::new("no idea"))
            }
        }
        let mut layout = fake_layout();
        let mut injector = RecordingInjector::default();
        let secure = BrokenSecure;
        let mut executor = ReplacementExecutor::new(
            &mut layout,
            &mut injector,
            &secure,
            ReplacementConfig::default(),
        );
        assert_eq!(
            executor.execute(&request("ru", "ghbdtn", "привет")),
            ReplacementOutcome::Skipped(SkipReason::SecureInputUnknown)
        );
    }

    #[test]
    fn layout_switch_failure_leaves_text_alone() {
        let mut layout = fake_layout();
        let mut injector = RecordingInjector::default();
        let secure = FakeSecureInput::default();
        let mut executor = ReplacementExecutor::new(
            &mut layout,
            &mut injector,
            &secure,
            ReplacementConfig::default(),
        );
        let outcome = executor.execute(&request("de", "ghbdtn", "привет"));
        assert!(matches!(outcome, ReplacementOutcome::LayoutSwitchFailed(_)));
        assert_eq!(injector.backspaces, 0);
        assert!(injector.text.is_empty());
        assert_eq!(layout.active, "en");
    }

    #[test]
    fn type_failure_restores_layout_and_text() {
        struct FlakyInjector {
            fail_type_calls: usize,
            text: String,
            backspaces: usize,
        }
        impl TextInjector for FlakyInjector {
            fn type_text(&mut self, text: &str) -> Result<()> {
                if self.fail_type_calls > 0 {
                    self.fail_type_calls -= 1;
                    return Err(PlatformError::new("boom"));
                }
                self.text.push_str(text);
                Ok(())
            }

            fn send_backspaces(&mut self, count: usize) -> Result<()> {
                self.backspaces += count;
                Ok(())
            }
        }

        let mut layout = fake_layout();
        let mut injector = FlakyInjector {
            fail_type_calls: 1,
            text: String::new(),
            backspaces: 0,
        };
        let secure = FakeSecureInput::default();
        let mut executor = ReplacementExecutor::new(
            &mut layout,
            &mut injector,
            &secure,
            ReplacementConfig::default(),
        );
        let outcome = executor.execute(&request("ru", "ghbdtn", "привет"));
        assert_eq!(
            outcome,
            ReplacementOutcome::TypeFailed {
                error: PlatformError::new("boom"),
                layout_restored: true,
                text_restored: true,
            }
        );
        assert_eq!(injector.backspaces, 6);
        assert_eq!(injector.text, "ghbdtn");
        assert_eq!(layout.active, "en");
    }

    #[test]
    fn delete_failure_restores_layout() {
        struct FailingBackspace;
        impl TextInjector for FailingBackspace {
            fn type_text(&mut self, _text: &str) -> Result<()> {
                Ok(())
            }

            fn send_backspaces(&mut self, _count: usize) -> Result<()> {
                Err(PlatformError::new("no backspace"))
            }
        }

        let mut layout = fake_layout();
        let mut injector = FailingBackspace;
        let secure = FakeSecureInput::default();
        let mut executor = ReplacementExecutor::new(
            &mut layout,
            &mut injector,
            &secure,
            ReplacementConfig::default(),
        );
        let outcome = executor.execute(&request("ru", "ghbdtn", "привет"));
        assert_eq!(
            outcome,
            ReplacementOutcome::DeleteFailed {
                error: PlatformError::new("no backspace"),
                layout_restored: true,
            }
        );
        assert_eq!(layout.active, "en");
    }

    #[test]
    fn no_change_and_empty_are_skipped() {
        let mut layout = fake_layout();
        let mut injector = RecordingInjector::default();
        let secure = FakeSecureInput::default();
        let mut executor = ReplacementExecutor::new(
            &mut layout,
            &mut injector,
            &secure,
            ReplacementConfig::default(),
        );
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
        let mut layout = fake_layout();
        let mut injector = RecordingInjector::default();
        let secure = FakeSecureInput::default();
        let mut executor = ReplacementExecutor::new(
            &mut layout,
            &mut injector,
            &secure,
            ReplacementConfig { max_typed_len: 3 },
        );
        assert_eq!(
            executor.execute(&request("ru", "abcdef", "x")),
            ReplacementOutcome::Skipped(SkipReason::TooLong)
        );
        assert_eq!(injector.backspaces, 0);
    }

    #[test]
    fn counts_grapheme_clusters_not_chars() {
        let mut layout = fake_layout();
        let mut injector = RecordingInjector::default();
        let secure = FakeSecureInput::default();
        let mut executor = ReplacementExecutor::new(
            &mut layout,
            &mut injector,
            &secure,
            ReplacementConfig::default(),
        );
        let family = "👩‍👩‍👧‍👦";
        assert!(family.chars().count() > 1);
        let outcome = executor.execute(&request("ru", family, "x"));
        assert_eq!(outcome, ReplacementOutcome::Replaced);
        assert_eq!(injector.backspaces, 1);
    }
}
