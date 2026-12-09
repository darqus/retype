//! Platform-neutral agent state machine.
//!
//! The OS adapter feeds normalized input events and applies the returned
//! actions. All decision logic lives here so every platform behaves the same.

use retype_core::prelude::*;
use retype_platform::{AppContext, Key, KeyEvent};

use crate::exclusion::ExclusionSet;

/// A platform-neutral action produced by the agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentAction {
    None,
    Switch {
        target_language: String,
        typed: String,
        converted: String,
    },
}

impl AgentAction {
    pub fn is_none(&self) -> bool {
        matches!(self, AgentAction::None)
    }
}

/// The cross-platform decision state.
#[derive(Debug)]
pub struct Agent {
    engine: Engine,
    exclusions: ExclusionSet,
    auto_switch: bool,
    secure: bool,
    excluded: bool,
}

impl Agent {
    pub fn new(exclusions: ExclusionSet) -> Self {
        Self::new_with_detector(exclusions, Detector::default_ru_en())
    }

    pub fn new_with_detector(exclusions: ExclusionSet, detector: Detector) -> Self {
        Self {
            engine: Engine::new(default_pair(), RuleSet::default(), detector, "en"),
            exclusions,
            auto_switch: true,
            secure: false,
            excluded: false,
        }
    }

    pub fn with_auto_switch(mut self, enabled: bool) -> Self {
        self.auto_switch = enabled;
        self
    }

    pub fn auto_switch(&self) -> bool {
        self.auto_switch
    }

    pub fn is_secure(&self) -> bool {
        self.secure
    }

    pub fn is_excluded(&self) -> bool {
        self.excluded
    }

    pub fn set_auto_switch(&mut self, enabled: bool) {
        self.auto_switch = enabled;
    }

    pub fn toggle_auto_switch(&mut self) -> bool {
        self.auto_switch = !self.auto_switch;
        self.engine.reset();
        self.auto_switch
    }

    pub fn set_secure(&mut self, secure: bool) {
        if secure && !self.secure {
            self.engine.reset();
        }
        self.secure = secure;
    }

    pub fn set_context(&mut self, app: &AppContext) {
        self.excluded = self.exclusions.is_excluded(app);
        if self.excluded {
            self.engine.reset();
        }
    }

    /// Update the active layout without discarding the current token.
    pub fn set_active_layout(&mut self, language: &str) {
        self.engine.update_active_layout(language);
    }

    pub fn active_layout(&self) -> &str {
        self.engine.active_layout()
    }

    /// Drop the current token and any pending undo state.
    pub fn reset(&mut self) {
        self.engine.reset();
    }

    pub fn set_autocorrect(&mut self, enabled: bool) {
        self.engine.set_autocorrect(enabled);
    }

    pub fn set_snippets(&mut self, snippets: SnippetSet) {
        self.engine.set_snippets(snippets);
    }

    /// Process one normalized key event.
    pub fn on_key(&mut self, event: KeyEvent) -> AgentAction {
        if self.excluded || self.secure {
            self.engine.reset();
            return AgentAction::None;
        }
        if !event.pressed {
            return AgentAction::None;
        }
        if (event.ctrl || event.alt || event.meta) && !(event.ctrl && event.alt && event.meta) {
            self.engine.reset();
            return AgentAction::None;
        }
        if !self.auto_switch {
            self.engine.reset();
            return AgentAction::None;
        }

        let action = match event.key {
            Key::Char(c) => self.engine.on_char(c),
            Key::Backspace => {
                self.engine.on_backspace();
                EngineAction::None
            }
            Key::Space => self.engine.on_char(' '),
            Key::Enter => self.engine.on_char('\n'),
            Key::Tab => self.engine.on_char('\t'),
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Escape => {
                self.engine.reset();
                EngineAction::None
            }
            _ => EngineAction::None,
        };
        match action {
            EngineAction::None => AgentAction::None,
            EngineAction::Switch {
                target_layout,
                typed,
                converted,
            } => AgentAction::Switch {
                target_language: target_layout,
                typed,
                converted,
            },
        }
    }

    /// Process a registered global hotkey by id.
    pub fn on_hotkey(&mut self, id: &str) -> AgentAction {
        match id {
            "toggle-auto-switch" => {
                self.toggle_auto_switch();
                AgentAction::None
            }
            "undo-conversion" => match self.engine.undo() {
                EngineAction::None => AgentAction::None,
                EngineAction::Switch {
                    target_layout,
                    typed,
                    converted,
                } => AgentAction::Switch {
                    target_language: target_layout,
                    typed,
                    converted,
                },
            },
            _ => AgentAction::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use retype_platform::Modifier;
    use std::path::PathBuf;

    fn press(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            pressed: true,
            ctrl: false,
            alt: false,
            shift: false,
            meta: false,
        }
    }

    fn typed(agent: &mut Agent, text: &str) -> AgentAction {
        let mut last = AgentAction::None;
        for c in text.chars() {
            last = agent.on_key(press(Key::Char(c)));
        }
        last
    }

    fn excluded_app() -> AppContext {
        AppContext {
            executable: Some(PathBuf::from("/usr/bin/keeper")),
            process_name: Some("keeper".into()),
            window_title: Some("Keeper".into()),
        }
    }

    #[test]
    fn switches_a_wrong_layout_word() {
        let mut agent = Agent::new(ExclusionSet::default());
        let action = typed(&mut agent, "ghbdtn ");
        assert_eq!(
            action,
            AgentAction::Switch {
                target_language: "ru".into(),
                typed: "ghbdtn ".into(),
                converted: "привет ".into(),
            }
        );
        assert_eq!(agent.active_layout(), "ru");
    }

    #[test]
    fn keeps_correct_text() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_active_layout("ru");
        assert_eq!(typed(&mut agent, "привет "), AgentAction::None);
    }

    #[test]
    fn secure_input_blocks_and_resets() {
        let mut agent = Agent::new(ExclusionSet::default());
        typed(&mut agent, "ghb");
        agent.set_secure(true);
        assert_eq!(agent.on_key(press(Key::Char('d'))), AgentAction::None);
        assert_eq!(agent.on_key(press(Key::Space)), AgentAction::None);
        agent.set_secure(false);
        assert_eq!(
            typed(&mut agent, "ghbdtn "),
            AgentAction::Switch {
                target_language: "ru".into(),
                typed: "ghbdtn ".into(),
                converted: "привет ".into(),
            }
        );
    }

    #[test]
    fn excluded_application_blocks() {
        use crate::exclusion::{ExclusionEntry, ExclusionKind};
        let exclusions = ExclusionSet::new(
            vec![ExclusionEntry::new(ExclusionKind::Executable, "keeper")],
            false,
        );
        let mut agent = Agent::new(exclusions);
        agent.set_context(&excluded_app());
        assert!(agent.is_excluded());
        assert_eq!(typed(&mut agent, "ghbdtn "), AgentAction::None);
    }

    #[test]
    fn ctrl_chords_reset_without_switching() {
        let mut agent = Agent::new(ExclusionSet::default());
        typed(&mut agent, "ghb");
        let mut event = press(Key::Char('c'));
        event.ctrl = true;
        assert_eq!(agent.on_key(event), AgentAction::None);
        assert_eq!(typed(&mut agent, "dtn "), AgentAction::None);
    }

    #[test]
    fn auto_switch_off_blocks() {
        let mut agent = Agent::new(ExclusionSet::default()).with_auto_switch(false);
        assert_eq!(typed(&mut agent, "ghbdtn "), AgentAction::None);
        assert!(!agent.auto_switch());
    }

    #[test]
    fn hotkey_toggles_auto_switch() {
        let mut agent = Agent::new(ExclusionSet::default());
        assert_eq!(agent.on_hotkey("toggle-auto-switch"), AgentAction::None);
        assert!(!agent.auto_switch());
        agent.on_hotkey("toggle-auto-switch");
        assert!(agent.auto_switch());
    }

    #[test]
    fn undo_hotkey_reverses_the_last_switch() {
        let mut agent = Agent::new(ExclusionSet::default());
        typed(&mut agent, "ghbdtn ");
        assert_eq!(
            agent.on_hotkey("undo-conversion"),
            AgentAction::Switch {
                target_language: "en".into(),
                typed: "привет ".into(),
                converted: "ghbdtn ".into(),
            }
        );
    }

    #[test]
    fn enter_does_not_switch() {
        let mut agent = Agent::new(ExclusionSet::default());
        assert_eq!(typed(&mut agent, "ghbdtn\n"), AgentAction::None);
    }

    #[test]
    fn backspace_edits_the_buffer() {
        let mut agent = Agent::new(ExclusionSet::default());
        typed(&mut agent, "ghbdtnx");
        agent.on_key(press(Key::Backspace));
        assert_eq!(
            typed(&mut agent, " "),
            AgentAction::Switch {
                target_language: "ru".into(),
                typed: "ghbdtn ".into(),
                converted: "привет ".into(),
            }
        );
    }

    #[test]
    fn arrow_resets_the_buffer() {
        let mut agent = Agent::new(ExclusionSet::default());
        typed(&mut agent, "ghb");
        agent.on_key(press(Key::ArrowLeft));
        assert_eq!(typed(&mut agent, "dtn "), AgentAction::None);
    }

    #[test]
    fn modifier_events_are_ignored() {
        let mut agent = Agent::new(ExclusionSet::default());
        assert_eq!(
            agent.on_key(press(Key::Modifier(Modifier::Shift))),
            AgentAction::None
        );
    }
}
