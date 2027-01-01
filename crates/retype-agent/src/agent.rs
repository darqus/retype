//! Platform-neutral agent state machine.
//!
//! The OS adapter feeds normalized input events and applies the returned
//! actions. All decision logic lives here so every platform behaves the same.

use std::time::{Duration, Instant};

use std::collections::HashSet;

use retype_core::buffer::is_token_terminator;
use retype_core::prelude::*;
use retype_core::snippets::SnippetTrigger;
use retype_platform::{AppContext, Key, KeyEvent, Modifier};

use crate::exclusion::ExclusionSet;

/// Script of the characters typed so far in the current token.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Script {
    #[default]
    Unknown,
    Latin,
    Cyrillic,
    Other,
}

impl Script {
    fn of(c: char) -> Self {
        if c.is_ascii_alphabetic() {
            Script::Latin
        } else if ('\u{0400}'..='\u{04ff}').contains(&c) {
            Script::Cyrillic
        } else if c.is_alphabetic() {
            Script::Other
        } else {
            Script::Unknown
        }
    }

    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Script::Unknown, other) => other,
            (this, Script::Unknown) => this,
            (a, b) if a == b => a,
            _ => Script::Other,
        }
    }
}

/// A platform-neutral action produced by the agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentAction {
    /// Nothing to do.
    None,
    /// Convert the last token and switch the layout.
    Switch {
        /// Layout to switch to.
        target_language: String,
        /// Exactly what the user typed, as it should be in the field.
        typed: String,
        /// What it should become.
        converted: String,
        /// Decided before the word ended; the switch must happen right away.
        early: bool,
        /// Where to leave the caret inside `converted`, counted from its end.
        cursor_from_end: Option<usize>,
    },
    /// Switch the layout without converting text.
    SwitchLayout {
        /// Layout to switch to.
        target_language: String,
    },
}

impl AgentAction {
    /// Whether there is nothing to do.
    pub fn is_none(&self) -> bool {
        matches!(self, AgentAction::None)
    }
}

/// The cross-platform decision state.
#[derive(Debug)]
pub struct Agent {
    engine: Engine,
    exclusions: ExclusionSet,
    last_context: Option<AppContext>,
    auto_switch: bool,
    secure: bool,
    /// True when the current field is heuristically treated as a password
    /// field because a completed token looked like a password.
    heuristic_secure: bool,
    excluded: bool,
    script: Script,
    learning: Learning,
    pending_suggestion: Option<Suggestion>,
    /// Modifier that switches the layout when tapped alone.
    short_press: Option<Modifier>,
    short_press_window: Duration,
    short_press_start: Option<Instant>,
    /// Tap Alt alone to convert the pending word or undo the last switch.
    alt_tap_undo: bool,
    alt_press_start: Option<Instant>,
    /// Pressing an arrow key right after an automatic switch reverts it.
    arrow_undo: bool,
    shift_used_for_text: bool,
    /// Bitmask of currently pressed Shift keys: 1 = left, 2 = right.
    shift_mask: u8,
    shift_overlap: bool,
    shift_first_left: bool,
    /// Rules added by `set_no_switch`, kept separate from explicit rules.
    no_switch_rules: Vec<Rule>,
    /// Map left/right Shift tapped alone to the two layouts.
    shift_switch: bool,
    /// Suppress hotkey actions while automatic switching is off.
    ignore_hotkeys_when_paused: bool,
}

impl Agent {
    /// Agent with the built-in RU/EN pair and detector.
    pub fn new(exclusions: ExclusionSet) -> Self {
        Self::new_with_detector(exclusions, Detector::default_ru_en())
    }

    /// Agent with a custom detector, for example one using user dictionaries.
    pub fn new_with_detector(exclusions: ExclusionSet, detector: Detector) -> Self {
        Self {
            engine: Engine::new(default_pair(), RuleSet::default(), detector, "en"),
            exclusions,
            last_context: None,
            auto_switch: true,
            secure: false,
            heuristic_secure: false,
            excluded: false,
            script: Script::Unknown,
            learning: Learning::default(),
            pending_suggestion: None,
            short_press: None,
            short_press_window: Duration::from_millis(250),
            short_press_start: None,
            alt_tap_undo: true,
            alt_press_start: None,
            arrow_undo: false,
            shift_used_for_text: false,
            shift_mask: 0,
            shift_overlap: false,
            shift_first_left: false,
            no_switch_rules: Vec::new(),
            shift_switch: true,
            ignore_hotkeys_when_paused: false,
        }
    }

    /// Start with automatic switching on or off.
    pub fn with_auto_switch(mut self, enabled: bool) -> Self {
        self.auto_switch = enabled;
        self
    }

    /// Whether automatic switching is on.
    pub fn auto_switch(&self) -> bool {
        self.auto_switch
    }

    /// Whether the focused target is secure input.
    pub fn is_secure(&self) -> bool {
        self.secure || self.heuristic_secure
    }

    /// Whether a password-shaped token marked the current field secure.
    pub fn heuristic_secure(&self) -> bool {
        self.heuristic_secure
    }

    /// Clear the password-shaped-token guard (used on session resume/unlock,
    /// where the previous token belonged to the lock screen rather than the app).
    pub fn clear_heuristic_secure(&mut self) {
        self.heuristic_secure = false;
        self.engine.reset();
    }

    /// Whether the focused application is excluded.
    pub fn is_excluded(&self) -> bool {
        self.excluded
    }

    /// Turn automatic switching on or off, dropping pending state when off.
    pub fn set_auto_switch(&mut self, enabled: bool) {
        if self.auto_switch && !enabled {
            self.engine.reset();
            self.script = Script::Unknown;
        }
        self.auto_switch = enabled;
    }

    /// Flip automatic switching; returns the new state.
    pub fn toggle_auto_switch(&mut self) -> bool {
        self.auto_switch = !self.auto_switch;
        self.engine.reset();
        self.script = Script::Unknown;
        self.auto_switch
    }

    /// Mark the focused target as secure input, dropping pending state.
    pub fn set_secure(&mut self, secure: bool) {
        if secure && !self.secure {
            self.engine.reset();
        }
        self.secure = secure;
    }

    /// Replace the exclusion set, for example after a configuration reload.
    pub fn set_exclusions(&mut self, exclusions: ExclusionSet) {
        self.exclusions = exclusions;
        if let Some(app) = &self.last_context {
            self.excluded = self.exclusions.is_excluded(app);
        }
    }

    /// Update the foreground application, resetting on a window change.
    ///
    /// A title change of the same window does not reset the token; when the
    /// platform supplies no `window_id`, a different title of another pid or
    /// a different executable is treated as a new window.
    pub fn set_context(&mut self, app: &AppContext) {
        let changed = self
            .last_context
            .as_ref()
            .is_none_or(|prev| !same_window(prev, app));
        if changed {
            self.reset_transient();
            self.engine.reset();
            self.script = Script::Unknown;
            self.heuristic_secure = false;
        }
        self.last_context = Some(app.clone());
        self.excluded = self.exclusions.is_excluded(app);
        if self.excluded {
            self.engine.reset();
        }
    }

    /// Update the active layout without discarding the current token.
    pub fn set_active_layout(&mut self, language: &str) {
        self.engine.update_active_layout(language);
    }

    /// Layout the engine believes is active.
    pub fn active_layout(&self) -> &str {
        self.engine.active_layout()
    }

    /// Drop the current token and any pending undo state.
    pub fn reset(&mut self) {
        self.reset_transient();
        self.engine.reset();
    }

    fn reset_transient(&mut self) {
        self.shift_mask = 0;
        self.shift_overlap = false;
        self.shift_used_for_text = false;
        self.shift_first_left = false;
        self.short_press_start = None;
        self.alt_press_start = None;
    }

    /// A mouse click moved the caret or changed the selection outside key
    /// events: drop the token mirror and any pending undo.
    pub fn on_pointer_click(&mut self) {
        self.reset();
    }

    /// A configured hotkey chord was pressed.
    ///
    /// The chord itself is not typed text: clear pending short-press state so
    /// holding a modifier that is also a short-press binding cannot switch the
    /// layout when it is released, while keeping the current token and undo.
    pub fn on_hotkey_chord(&mut self) {
        self.short_press_start = None;
        self.alt_press_start = None;
        // A Shift that is part of a chord is not a bare Shift tap.
        self.shift_used_for_text = true;
    }

    /// An editing or navigation shortcut (paste, cut, undo, select-all, etc.)
    /// that is not one of Retype's own hotkeys: it changes the field or caret,
    /// so neither the token mirror nor the last switch can be trusted.
    pub fn on_editing_shortcut(&mut self) {
        self.script = Script::Unknown;
        self.engine.cancel_context();
    }

    fn hard_excluded(&self) -> bool {
        self.excluded && self.exclusions.hard()
    }

    /// Enable or disable typo correction and snippet expansion.
    pub fn set_autocorrect(&mut self, enabled: bool) {
        self.engine.set_autocorrect(enabled);
    }

    /// Whether autocorrection is enabled.
    pub fn autocorrect(&self) -> bool {
        self.engine.autocorrect()
    }

    /// Enable or disable capital and Caps Lock repair.
    pub fn set_autocorrect_caps(&mut self, enabled: bool) {
        self.engine.set_autocorrect_caps(enabled);
    }

    /// Enable or disable abbreviation switching.
    pub fn set_autocorrect_abbreviations(&mut self, enabled: bool) {
        self.engine.set_autocorrect_abbreviations(enabled);
    }

    /// Enable or disable nearest-word correction.
    pub fn set_autocorrect_nearest(&mut self, enabled: bool) {
        self.engine.set_autocorrect_nearest(enabled);
    }

    /// Decide before a word ends when its prefix is hopeless. Only safe where
    /// the platform switches the layout immediately.
    pub fn set_early_switch(&mut self, enabled: bool) {
        self.engine.set_early_switch(enabled);
    }

    /// Replace the configured text expansions.
    pub fn set_snippets(&mut self, snippets: SnippetSet) {
        self.engine.set_snippets(snippets);
    }

    /// Set the key that expands snippets at a word boundary.
    pub fn set_snippet_trigger(&mut self, trigger: SnippetTrigger) {
        self.engine.set_snippet_trigger(trigger);
    }

    /// Set which terminators the current platform can safely replace.
    pub fn set_snippet_terminators(&mut self, terminators: HashSet<char>) {
        self.engine.set_snippet_terminators(terminators);
    }

    /// Set which terminators may end a converted token.
    pub fn set_switch_terminators(&mut self, terminators: HashSet<char>) {
        self.engine.set_switch_terminators(terminators);
    }

    /// Replace the "do not switch" rules for the given tokens.
    ///
    /// Repeated calls replace the previous `set_no_switch` rules instead of
    /// accumulating duplicates on configuration reloads.
    pub fn set_no_switch(&mut self, words: &[String]) {
        let mut rules = self.engine.rules().rules().to_vec();
        if rules.len() >= self.no_switch_rules.len() {
            let split = rules.len() - self.no_switch_rules.len();
            if rules[split..] == self.no_switch_rules[..] {
                rules.truncate(split);
            }
        }
        let mut added = Vec::with_capacity(words.len());
        for word in words {
            let rule = Rule::new(word.clone(), MatchMode::Exact, RuleAction::DoNotConvert);
            rules.push(rule.clone());
            added.push(rule);
        }
        self.no_switch_rules = added;
        self.engine.set_rules(RuleSet::new(rules));
    }

    /// Replace the configured rule set.
    pub fn set_rules(&mut self, rules: RuleSet) {
        self.no_switch_rules.clear();
        self.engine.set_rules(rules);
    }

    /// Configure tapping a modifier alone to switch the layout.
    pub fn set_short_press(&mut self, modifier: Option<Modifier>, window: Duration) {
        self.short_press = modifier;
        self.short_press_window = window;
        self.short_press_start = None;
    }

    /// Enable or disable Alt-tap conversion/undo.
    pub fn set_alt_tap_undo(&mut self, enabled: bool) {
        self.alt_tap_undo = enabled;
        self.alt_press_start = None;
    }

    /// Enable or disable arrow-key undo of the last automatic switch.
    pub fn set_arrow_undo(&mut self, enabled: bool) {
        self.arrow_undo = enabled;
    }

    /// Enable or disable left/right Shift switching the layout when tapped.
    pub fn set_shift_switch(&mut self, enabled: bool) {
        self.shift_switch = enabled;
    }

    /// Replace the conversion layout pair.
    pub fn set_pair(&mut self, pair: LayoutPair) {
        self.engine.set_pair(pair);
    }

    /// The configured conversion pair.
    pub fn pair(&self) -> &LayoutPair {
        self.engine.pair()
    }

    /// The detector with its active dictionaries.
    pub fn detector(&self) -> &Detector {
        self.engine.detector()
    }

    /// Whether Escape would undo the last switch right now.
    pub fn can_undo(&self) -> bool {
        self.engine.can_undo()
    }

    /// Suppress hotkey actions while automatic switching is off.
    pub fn set_ignore_hotkeys_when_paused(&mut self, enabled: bool) {
        self.ignore_hotkeys_when_paused = enabled;
    }

    /// Configure the repeated-undo learning.
    pub fn set_learning(&mut self, enabled: bool, threshold: usize) {
        self.learning.set_enabled(enabled);
        self.learning.set_threshold(threshold);
    }

    /// Enable or disable offering repeated unknown words.
    pub fn set_learn_words(&mut self, enabled: bool) {
        self.engine.set_learn_words(enabled);
    }

    /// Take a word typed often enough to be offered for the dictionary.
    pub fn take_learnable_word(&mut self) -> Option<String> {
        self.engine.take_learnable_word()
    }

    /// Take the last token that ended.
    pub fn take_last_token(&mut self) -> Option<String> {
        self.engine.take_last_token()
    }

    /// Teach the detector a word of the active language.
    pub fn learn_word(&mut self, word: &str) -> bool {
        self.engine.learn_word(word)
    }

    /// Language tag of the active layout.
    pub fn active_language(&self) -> Option<String> {
        self.engine.active_language()
    }

    /// Take a rule suggestion produced by the last undo, if any.
    pub fn take_suggestion(&mut self) -> Option<Suggestion> {
        self.pending_suggestion.take()
    }

    /// Process one normalized key event.
    pub fn on_key(&mut self, event: KeyEvent) -> AgentAction {
        if self.excluded || self.is_secure() {
            self.script = Script::Unknown;
            if self.heuristic_secure && !self.secure && !self.excluded {
                // Key releases must never be observed as new characters:
                // doubling letters corrupts the observed token shape.
                if !event.pressed {
                    return AgentAction::None;
                }
                if event.ctrl || event.alt || event.meta {
                    self.engine.reset();
                    return AgentAction::None;
                }
                // Keep observing token shapes: one plain word proves this is
                // not a password field, and a guard that never lifts would
                // disable switching for the whole application.
                match &event.key {
                    Key::Char(c) => self.engine.observe_char(*c),
                    Key::Space => self.engine.observe_char(' '),
                    Key::Enter => self.engine.observe_char('\n'),
                    Key::Tab => self.engine.observe_char('\t'),
                    Key::Backspace => self.engine.observe_backspace(),
                    _ => {}
                }
                let is_boundary =
                    matches!(event.key, Key::Space | Key::Enter | Key::Tab | Key::Char(_));
                if is_boundary
                    && self.engine.take_token_shape() == retype_core::engine::TokenShape::PlainWord
                {
                    // Do not swallow the word that proved this field is prose:
                    // lift the guard and run the plain token plus its boundary
                    // through normal detection so it switches right away.
                    let word = self.engine.take_last_token();
                    self.heuristic_secure = false;
                    self.engine.reset();
                    if let Some(word) = word.filter(|w| !w.is_empty()) {
                        for c in word.chars() {
                            let _ = self.on_key(KeyEvent {
                                key: Key::Char(c),
                                pressed: true,
                                ctrl: false,
                                alt: false,
                                shift: false,
                                meta: false,
                            });
                        }
                        return self.on_key(event);
                    }
                } else {
                    let _ = self.engine.take_token_shape();
                }
            } else {
                self.engine.reset();
            }
            return AgentAction::None;
        }
        match (&event.key, event.pressed) {
            (Key::ShiftLeft | Key::ShiftRight, true) => {
                let bit = if event.key == Key::ShiftLeft { 1 } else { 2 };
                self.short_press_start = None;
                if self.shift_mask == 0 {
                    self.shift_used_for_text = false;
                    self.shift_overlap = false;
                    self.shift_first_left = bit == 1;
                } else if self.shift_mask & bit == 0 {
                    // Overlapping LShift+RShift is a chord, not a bare tap.
                    self.shift_overlap = true;
                }
                self.shift_mask |= bit;
                return AgentAction::None;
            }
            (key @ (Key::ShiftLeft | Key::ShiftRight), false) => {
                let bit = if *key == Key::ShiftLeft { 1 } else { 2 };
                if self.shift_mask & bit == 0 {
                    return AgentAction::None;
                }
                self.shift_mask &= !bit;
                if self.shift_mask != 0 {
                    return AgentAction::None;
                }
                let used = std::mem::take(&mut self.shift_used_for_text);
                let overlap = std::mem::replace(&mut self.shift_overlap, false);
                let left = self.shift_first_left;
                // Only a lone tap counts: with another modifier or Shift held
                // this is a chord (often the system layout shortcut).
                if !used
                    && !overlap
                    && self.shift_switch
                    && !event.ctrl
                    && !event.alt
                    && !event.meta
                {
                    let target = if left {
                        self.engine.pair().b.id.clone()
                    } else {
                        self.engine.pair().a.id.clone()
                    };
                    if self.engine.active_layout() != target {
                        return AgentAction::SwitchLayout {
                            target_language: target,
                        };
                    }
                }
                return AgentAction::None;
            }
            _ => {}
        }
        if event.pressed && (self.shift_mask != 0 || event.shift) {
            self.shift_used_for_text = true;
        }
        if let Key::Modifier(modifier) = &event.key {
            if Some(*modifier) == self.short_press {
                let alone = match modifier {
                    Modifier::Ctrl => !event.alt && !event.shift && !event.meta,
                    Modifier::Alt => !event.ctrl && !event.shift && !event.meta,
                    Modifier::Shift => !event.ctrl && !event.alt && !event.meta,
                    Modifier::Meta => !event.ctrl && !event.alt && !event.shift,
                    Modifier::CapsLock => !event.ctrl && !event.alt && !event.shift && !event.meta,
                };
                if event.pressed {
                    self.short_press_start = alone.then(Instant::now);
                } else if let Some(start) = self.short_press_start.take() {
                    if start.elapsed() <= self.short_press_window {
                        let active = self.engine.active_layout().to_string();
                        if let Some(other) = self.engine.pair().other(&active) {
                            return AgentAction::SwitchLayout {
                                target_language: other.id.clone(),
                            };
                        }
                    }
                }
                return AgentAction::None;
            }
            if *modifier == Modifier::Alt && self.alt_tap_undo {
                let alone = !event.ctrl && !event.shift && !event.meta;
                if event.pressed {
                    self.alt_press_start = alone.then(Instant::now);
                } else if let Some(start) = self.alt_press_start.take() {
                    if start.elapsed() <= self.short_press_window {
                        // Like Pause: convert the pending word, or undo the
                        // conversion that just happened.
                        return agent_action(self.engine.convert_last());
                    }
                }
                return AgentAction::None;
            }
            // A pure modifier press does not change the field text and must
            // not wipe the token being typed.
            return AgentAction::None;
        }
        if event.pressed {
            // Any other key breaks a pending short press.
            self.short_press_start = None;
            self.alt_press_start = None;
        }
        if !event.pressed {
            return AgentAction::None;
        }
        if event.ctrl || event.alt || event.meta {
            self.script = Script::Unknown;
            // A shortcut ends the token, but undo stays available: the raw key
            // of a global undo hotkey can arrive before the hotkey itself.
            // The daemon distinguishes its own hotkey chords from editing
            // shortcuts and calls `cancel_editing_chord` for the latter.
            self.engine.cancel_token();
            return AgentAction::None;
        }
        if !self.auto_switch {
            self.script = Script::Unknown;
            // Keep the token so the manual conversion hotkey still works.
            match event.key {
                Key::Char(c) => self.engine.observe_char(c),
                Key::Space => self.engine.observe_char(' '),
                Key::Backspace => self.engine.observe_backspace(),
                _ => {}
            }
            let _ = self.engine.take_token_shape();
            return AgentAction::None;
        }

        let boundary = match &event.key {
            Key::Space | Key::Enter | Key::Tab => true,
            Key::Char(c) => is_token_terminator(*c) || c.is_whitespace(),
            Key::Backspace
            | Key::ArrowLeft
            | Key::ArrowRight
            | Key::ArrowUp
            | Key::ArrowDown
            | Key::Escape => {
                self.script = Script::Unknown;
                false
            }
            Key::Other => {
                self.script = Script::Unknown;
                self.engine.reset();
                return AgentAction::None;
            }
            _ => false,
        };

        if let Key::Char(c) = &event.key {
            if c.is_alphabetic() {
                self.script = self.script.merge(Script::of(*c));
            }
        }

        if boundary {
            self.apply_script_layout();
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
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown => {
                if self.arrow_undo && self.engine.can_undo() {
                    let action = self.engine.undo();
                    self.engine.cancel_token();
                    return agent_action(action);
                }
                self.engine.reset();
                EngineAction::None
            }
            Key::Escape => {
                self.engine.reset();
                EngineAction::None
            }
            _ => EngineAction::None,
        };

        if boundary {
            self.script = Script::Unknown;
        }

        match self.engine.take_token_shape() {
            retype_core::engine::TokenShape::PasswordLike => {
                // A completed token looked like a password; treat the current
                // field as secure until it shows ordinary prose again or the
                // focus changes.
                self.heuristic_secure = true;
                self.engine.reset();
                return AgentAction::None;
            }
            retype_core::engine::TokenShape::PlainWord => {
                // A password field rarely contains plain words; keeping the
                // guard would silently disable switching for the whole app
                // after one false positive.
                self.heuristic_secure = false;
            }
            retype_core::engine::TokenShape::Neutral => {}
        }

        match action {
            EngineAction::None => AgentAction::None,
            EngineAction::Switch {
                target_layout,
                typed,
                converted,
                early,
                cursor_from_end,
            } => AgentAction::Switch {
                target_language: target_layout,
                typed,
                converted,
                early,
                cursor_from_end,
            },
        }
    }

    /// Prefer the script that was actually typed over a possibly stale OS
    /// layout.
    fn apply_script_layout(&mut self) {
        let script = self.script;
        if matches!(script, Script::Unknown | Script::Other) {
            return;
        }
        let id = {
            let pair = self.engine.pair();
            let mut matches = [&pair.a, &pair.b]
                .into_iter()
                .filter(|layout| layout_script(layout) == script);
            let Some(first) = matches.next() else {
                return;
            };
            // Only apply when the script uniquely identifies one layout in the pair.
            if matches.next().is_some() {
                return;
            }
            first.id.clone()
        };
        self.engine.update_active_layout(id);
    }

    /// Roll back the last engine action without executing it.
    ///
    /// Used when the platform layer decides the replacement is no longer safe
    /// (for example, more input arrived and the caret moved).
    pub fn cancel_last_action(&mut self) {
        let _ = self.engine.undo();
        self.engine.reset();
        self.script = Script::Unknown;
    }

    /// Process a registered global hotkey by id.
    pub fn on_hotkey(&mut self, id: &str) -> AgentAction {
        // The toggle must keep working, otherwise the user could not turn
        // automatic switching back on.
        if self.ignore_hotkeys_when_paused && !self.auto_switch && id != "toggle-auto-switch" {
            return AgentAction::None;
        }
        if id != "toggle-auto-switch" && (self.hard_excluded() || self.is_secure()) {
            // Never inject or undo in a hard-excluded app or a secure field,
            // not even via a global hotkey.
            return AgentAction::None;
        }
        match id {
            "toggle-auto-switch" => {
                self.toggle_auto_switch();
                AgentAction::None
            }
            "convert-last-word" => {
                self.apply_script_layout();
                agent_action(self.engine.convert_last())
            }
            "expand-snippet" => agent_action(self.engine.expand_current()),
            "undo-conversion" => {
                let action = self.engine.undo();
                if let EngineAction::Switch { converted, .. } = &action {
                    // On undo, `converted` is what the user originally typed.
                    self.pending_suggestion = self.learning.record_undo(converted);
                }
                agent_action(action)
            }
            _ => AgentAction::None,
        }
    }
}

/// Pure predicate for non-hotkey shortcuts that move the caret or edit text.
pub fn is_editing_chord(key: &Key, ctrl: bool, alt: bool, meta: bool) -> bool {
    let _ = alt;
    (ctrl || meta)
        && matches!(
            key,
            Key::Char('v' | 'V' | 'x' | 'X' | 'z' | 'Z' | 'a' | 'A' | 'u' | 'U' | 'y' | 'Y')
                | Key::Backspace
        )
}

fn same_window(a: &AppContext, b: &AppContext) -> bool {
    match (a.window_id, b.window_id) {
        (Some(wa), Some(wb)) => return wa == wb,
        (Some(_), None) | (None, Some(_)) => return false,
        (None, None) => {}
    }
    a.executable == b.executable
        && a.process_name == b.process_name
        && a.process_id == b.process_id
        && (a.window_title == b.window_title || a.process_id.is_some())
}

/// Map an engine action onto the agent surface.
fn layout_script(layout: &retype_core::layout::Layout) -> Script {
    // Prefer the declared language tag when it is known.
    match layout.language.as_str() {
        "en" | "de" | "fr" | "es" | "it" | "pt" | "pl" | "nl" | "tr" | "sv" | "cs" | "ro"
        | "hu" | "fi" | "da" => return Script::Latin,
        "ru" | "uk" | "be" | "bg" | "sr" | "mk" | "kk" | "ky" | "mn" => return Script::Cyrillic,
        _ => {}
    }
    // Fall back to the layout's letters.
    let mut latin = 0usize;
    let mut cyrillic = 0usize;
    for slot in &layout.keys {
        for c in [slot.unshifted, slot.shifted] {
            if c.is_ascii_alphabetic() {
                latin += 1;
            } else if ('\u{0400}'..='\u{04ff}').contains(&c) {
                cyrillic += 1;
            }
        }
    }
    if cyrillic > latin {
        Script::Cyrillic
    } else if latin > 0 {
        Script::Latin
    } else {
        Script::Other
    }
}

fn agent_action(action: EngineAction) -> AgentAction {
    match action {
        EngineAction::None => AgentAction::None,
        EngineAction::Switch {
            target_layout,
            typed,
            converted,
            early,
            cursor_from_end,
        } => AgentAction::Switch {
            target_language: target_layout,
            typed,
            converted,
            early,
            cursor_from_end,
        },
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

    fn release(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            pressed: false,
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
            process_id: None,
            window_id: None,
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
                early: false,
                cursor_from_end: None,
            }
        );
        assert_eq!(agent.active_layout(), "ru");
    }

    #[test]
    fn switches_a_wrong_layout_word_with_punctuation_keys() {
        let mut agent = Agent::new(ExclusionSet::default());
        let action = typed(&mut agent, "hf,jnftn ");
        assert_eq!(
            action,
            AgentAction::Switch {
                target_language: "ru".into(),
                typed: "hf,jnftn ".into(),
                converted: "работает ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
        assert_eq!(agent.active_language().as_deref(), Some("ru"));
    }

    #[test]
    fn switches_a_wrong_layout_word_starting_with_a_punctuation_key() {
        // `[` is `х` on the Russian layout: "[jhjij " is "хорошо ".
        let mut agent = Agent::new(ExclusionSet::default());
        let action = typed(&mut agent, "[jhjij ");
        assert_eq!(
            action,
            AgentAction::Switch {
                target_language: "ru".into(),
                typed: "[jhjij ".into(),
                converted: "хорошо ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
        assert_eq!(agent.active_language().as_deref(), Some("ru"));
    }

    #[test]
    fn early_switch_converts_a_known_word_at_the_end() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_early_switch(true);
        let action = typed(&mut agent, "[jhjij");
        assert_eq!(
            action,
            AgentAction::Switch {
                target_language: "ru".into(),
                typed: "[jhjij".into(),
                converted: "хорошо".into(),
                early: true,
                cursor_from_end: None,
            }
        );
        assert_eq!(agent.active_language().as_deref(), Some("ru"));
    }

    #[test]
    fn early_switch_uses_the_bundled_common_words() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_early_switch(true);
        let mut switches = Vec::new();
        for c in "hf,jnftn".chars() {
            if let AgentAction::Switch {
                typed, converted, ..
            } = agent.on_key(press(Key::Char(c)))
            {
                switches.push((typed, converted));
            }
        }
        // "hf,jn" is "работ"; the remaining keys complete "работает" after
        // the layout switch.
        assert_eq!(switches, [("hf,jn".to_string(), "работ".to_string())]);
        assert_eq!(agent.active_language().as_deref(), Some("ru"));
    }

    #[test]
    fn switches_every_word_of_a_multi_word_run() {
        let mut agent = Agent::new(ExclusionSet::default());
        let mut switches = Vec::new();
        for c in "ghbdtn rfr ghbdtn ".chars() {
            if let AgentAction::Switch {
                typed, converted, ..
            } = agent.on_key(press(Key::Char(c)))
            {
                switches.push((typed, converted));
            }
        }
        assert_eq!(
            switches,
            vec![
                ("ghbdtn ".to_string(), "привет ".to_string()),
                ("rfr ".to_string(), "как ".to_string()),
                ("ghbdtn ".to_string(), "привет ".to_string()),
            ]
        );
    }

    #[test]
    fn early_switch_does_not_fire_on_correct_words() {
        let english = [
            "hello", "world", "keyboard", "layout", "switcher", "function", "because", "problem",
            "language", "terminal", "window", "settings",
        ];
        let russian = [
            "привет",
            "раскладка",
            "клавиатура",
            "переключение",
            "проблема",
            "язык",
            "терминал",
            "настройки",
        ];
        for word in english {
            let mut agent = Agent::new(ExclusionSet::default());
            agent.set_active_layout("en");
            agent.set_early_switch(true);
            for c in word.chars() {
                assert_eq!(
                    agent.on_key(press(Key::Char(c))),
                    AgentAction::None,
                    "early switch on English {word}"
                );
            }
        }
        for word in russian {
            let mut agent = Agent::new(ExclusionSet::default());
            agent.set_active_layout("ru");
            agent.set_early_switch(true);
            for c in word.chars() {
                assert_eq!(
                    agent.on_key(press(Key::Char(c))),
                    AgentAction::None,
                    "early switch on Russian {word}"
                );
            }
        }
    }

    #[test]
    fn hotkey_expands_a_snippet() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_snippets(SnippetSet::new(vec![Snippet::new("btw", "by the way")]));
        assert_eq!(typed(&mut agent, "btw"), AgentAction::None);
        assert_eq!(
            agent.on_hotkey("expand-snippet"),
            AgentAction::Switch {
                target_language: "en".into(),
                typed: "btw".into(),
                converted: "by the way".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn escape_undoes_the_last_switch_until_more_text() {
        let mut agent = Agent::new(ExclusionSet::default());
        assert!(matches!(
            typed(&mut agent, "ghbdtn "),
            AgentAction::Switch { .. }
        ));
        assert!(agent.can_undo());
        assert_eq!(
            agent.on_hotkey("undo-conversion"),
            AgentAction::Switch {
                target_language: "en".into(),
                typed: "привет ".into(),
                converted: "ghbdtn ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
        assert!(!agent.can_undo());
    }

    #[test]
    fn hotkeys_can_be_ignored_while_paused() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_ignore_hotkeys_when_paused(true);
        agent.set_auto_switch(false);
        for c in "ghbdtn".chars() {
            let _ = agent.on_key(press(Key::Char(c)));
        }
        assert_eq!(agent.on_hotkey("convert-last-word"), AgentAction::None);
        // The toggle must stay available to turn switching back on.
        assert_eq!(agent.on_hotkey("toggle-auto-switch"), AgentAction::None);
        assert!(agent.auto_switch());
    }

    #[test]
    fn manual_conversion_works_with_auto_switch_off() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_auto_switch(false);
        for c in "ghbdtn".chars() {
            assert_eq!(agent.on_key(press(Key::Char(c))), AgentAction::None);
        }
        assert_eq!(
            agent.on_hotkey("convert-last-word"),
            AgentAction::Switch {
                target_language: "ru".into(),
                typed: "ghbdtn".into(),
                converted: "привет".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn shift_switch_can_be_disabled() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_active_layout("en");
        agent.set_shift_switch(false);
        assert_eq!(agent.on_key(press(Key::ShiftLeft)), AgentAction::None);
        assert_eq!(agent.on_key(release(Key::ShiftLeft)), AgentAction::None);
    }

    #[test]
    fn caps_lock_short_press_switches_layout() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_active_layout("en");
        agent.set_short_press(Some(Modifier::CapsLock), Duration::from_millis(250));
        assert_eq!(
            agent.on_key(press(Key::Modifier(Modifier::CapsLock))),
            AgentAction::None
        );
        assert_eq!(
            agent.on_key(release(Key::Modifier(Modifier::CapsLock))),
            AgentAction::SwitchLayout {
                target_language: "ru".into()
            }
        );
    }

    #[test]
    fn autocorrects_a_misspelled_word() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_autocorrect_nearest(true);
        agent.set_active_layout("en");
        assert_eq!(
            typed(&mut agent, "teh "),
            AgentAction::Switch {
                target_language: "en".into(),
                typed: "teh ".into(),
                converted: "the ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn a_space_boundary_keeps_the_typed_script() {
        let mut agent = Agent::new(ExclusionSet::default());
        // The OS reports a layout that does not match what was typed.
        agent.set_active_layout("ru");
        assert_eq!(
            typed(&mut agent, "ghbdtn "),
            AgentAction::Switch {
                target_language: "ru".into(),
                typed: "ghbdtn ".into(),
                converted: "привет ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn script_overrides_a_stale_os_layout_for_latin() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_active_layout("ru");
        for c in "ghbdtn".chars() {
            assert_eq!(agent.on_key(press(Key::Char(c))), AgentAction::None);
        }
        assert_eq!(
            agent.on_key(press(Key::Char('&'))),
            AgentAction::Switch {
                target_language: "ru".into(),
                typed: "ghbdtn&".into(),
                converted: "привет?".into(),
                early: false,
                cursor_from_end: None,
            }
        );
        assert_eq!(agent.on_key(press(Key::Space)), AgentAction::None);
    }

    #[test]
    fn script_overrides_a_stale_os_layout_for_cyrillic() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_active_layout("en");
        for c in "руддщ".chars() {
            assert_eq!(agent.on_key(press(Key::Char(c))), AgentAction::None);
        }
        assert_eq!(
            agent.on_key(press(Key::Char('&'))),
            AgentAction::Switch {
                target_language: "en".into(),
                typed: "руддщ&".into(),
                converted: "hello&".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn correct_cyrillic_is_not_switched_with_a_stale_layout() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_active_layout("en");
        assert_eq!(typed(&mut agent, "привет "), AgentAction::None);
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
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn password_shape_marks_field_heuristically_secure() {
        let mut agent = Agent::new(ExclusionSet::default());
        // A password-shaped token is not switched and arms heuristic secure.
        assert_eq!(typed(&mut agent, "Passw0rd "), AgentAction::None);
        assert!(agent.is_secure());
        // Another password-shaped token keeps it armed.
        assert_eq!(typed(&mut agent, "abc123 "), AgentAction::None);
        assert!(agent.is_secure());
    }

    #[test]
    fn a_plain_word_lifts_the_password_heuristic() {
        let mut agent = Agent::new(ExclusionSet::default());
        assert_eq!(typed(&mut agent, "Passw0rd "), AgentAction::None);
        assert!(agent.is_secure());
        // A normal word proves the field is prose and switches right away.
        assert!(matches!(
            typed(&mut agent, "ghbdtn "),
            AgentAction::Switch { .. }
        ));
        assert!(!agent.is_secure());
    }

    #[test]
    fn context_change_clears_heuristic_secure() {
        let mut agent = Agent::new(ExclusionSet::default());
        assert_eq!(typed(&mut agent, "Passw0rd "), AgentAction::None);
        assert!(agent.is_secure());
        agent.set_context(&AppContext {
            executable: Some(PathBuf::from("/usr/bin/other")),
            process_name: Some("other".into()),
            process_id: None,
            window_id: None,
            window_title: Some("Other".into()),
        });
        assert!(!agent.is_secure());
        assert_eq!(
            typed(&mut agent, "ghbdtn "),
            AgentAction::Switch {
                target_language: "ru".into(),
                typed: "ghbdtn ".into(),
                converted: "привет ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn plain_word_enter_or_tab_clears_heuristic_secure() {
        for terminator in [Key::Enter, Key::Tab] {
            let mut agent = Agent::new(ExclusionSet::default());
            assert_eq!(typed(&mut agent, "Passw0rd "), AgentAction::None);
            assert!(agent.is_secure());
            for c in "hello".chars() {
                let _ = agent.on_key(press(Key::Char(c)));
            }
            assert_eq!(agent.on_key(press(terminator.clone())), AgentAction::None);
            assert!(
                !agent.is_secure(),
                "plain word + {terminator:?} must lift guard"
            );
            assert!(matches!(
                typed(&mut agent, "ghbdtn "),
                AgentAction::Switch { .. }
            ));
        }
    }

    #[test]
    fn wrong_layout_plain_word_lifting_guard_is_switched_not_swallowed() {
        for terminator in [Key::Space, Key::Char(' ')] {
            let mut agent = Agent::new(ExclusionSet::default());
            assert_eq!(typed(&mut agent, "Passw0rd "), AgentAction::None);
            assert!(agent.is_secure());
            for c in "ghbdtn".chars() {
                let _ = agent.on_key(press(Key::Char(c)));
                let _ = agent.on_key(release(Key::Char(c)));
            }
            let outcome = agent.on_key(press(terminator));
            assert!(
                matches!(outcome, AgentAction::Switch { ref target_language, .. } if target_language == "ru"),
                "proving plain word must switch immediately (got {outcome:?})"
            );
            assert!(!agent.is_secure());
        }
    }

    #[test]
    fn clear_heuristic_secure_lets_next_word_switch_immediately() {
        let mut agent = Agent::new(ExclusionSet::default());
        assert_eq!(typed(&mut agent, "Passw0rd "), AgentAction::None);
        assert!(agent.is_secure());
        agent.clear_heuristic_secure();
        assert!(matches!(
            typed(&mut agent, "ghbdtn "),
            AgentAction::Switch { .. }
        ));
    }

    #[test]
    fn platform_secure_false_does_not_clear_heuristic_secure() {
        let mut agent = Agent::new(ExclusionSet::default());
        assert_eq!(typed(&mut agent, "Passw0rd "), AgentAction::None);
        assert!(agent.is_secure());
        agent.set_secure(false);
        assert!(agent.is_secure());
    }

    #[test]
    fn excluded_application_blocks() {
        use crate::exclusion::ExclusionKind;
        let exclusions = ExclusionSet::new(
            vec![crate::exclusion::ExclusionEntry::new(
                ExclusionKind::Executable,
                "keeper",
            )],
            false,
        );
        let mut agent = Agent::new(exclusions);
        agent.set_context(&excluded_app());
        assert!(agent.is_excluded());
        assert_eq!(typed(&mut agent, "ghbdtn "), AgentAction::None);
    }

    #[test]
    fn exclusions_can_be_replaced_while_running() {
        use crate::exclusion::ExclusionKind;
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_context(&excluded_app());
        assert!(!agent.is_excluded());
        agent.set_exclusions(ExclusionSet::new(
            vec![crate::exclusion::ExclusionEntry::new(
                ExclusionKind::Executable,
                "keeper",
            )],
            false,
        ));
        assert!(agent.is_excluded());
        // Removing them again takes effect on the same context.
        agent.set_exclusions(ExclusionSet::default());
        assert!(!agent.is_excluded());
    }

    #[test]
    fn paused_switching_mirrors_a_backspace() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_auto_switch(false);
        typed(&mut agent, "ghbtn");
        assert_eq!(agent.engine.buffer_len(), 5);
        agent.on_key(press(Key::Backspace));
        // The buffer must match the field for a manual conversion.
        assert_eq!(agent.engine.buffer_len(), 4);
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
    fn disabling_auto_switch_invalidates_pending_undo() {
        let mut agent = Agent::new(ExclusionSet::default());
        typed(&mut agent, "ghbdtn ");
        agent.set_auto_switch(false);
        assert_eq!(agent.on_hotkey("undo-conversion"), AgentAction::None);
    }

    #[test]
    fn context_change_invalidates_pending_undo() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_context(&AppContext {
            executable: Some(PathBuf::from("/usr/bin/first")),
            process_name: Some("first".into()),
            process_id: Some(10),
            window_id: None,
            window_title: Some("First".into()),
        });
        typed(&mut agent, "ghbdtn ");
        agent.set_context(&AppContext {
            executable: Some(PathBuf::from("/usr/bin/second")),
            process_name: Some("second".into()),
            process_id: Some(20),
            window_id: None,
            window_title: Some("Second".into()),
        });
        assert_eq!(agent.on_hotkey("undo-conversion"), AgentAction::None);
    }

    #[test]
    fn short_press_switches_the_layout() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_short_press(Some(Modifier::Ctrl), Duration::from_millis(200));
        assert_eq!(
            agent.on_key(press(Key::Modifier(Modifier::Ctrl))),
            AgentAction::None
        );
        assert_eq!(
            agent.on_key(release(Key::Modifier(Modifier::Ctrl))),
            AgentAction::SwitchLayout {
                target_language: "ru".into()
            }
        );
    }

    #[test]
    fn hotkey_chord_keeps_token_and_cancels_short_press() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_short_press(Some(Modifier::Ctrl), Duration::from_millis(200));
        typed(&mut agent, "ghb");
        agent.on_key(press(Key::Modifier(Modifier::Ctrl)));
        agent.on_hotkey_chord();
        assert_eq!(
            agent.on_key(release(Key::Modifier(Modifier::Ctrl))),
            AgentAction::None
        );
        assert_eq!(
            typed(&mut agent, "dtn "),
            AgentAction::Switch {
                target_language: "ru".into(),
                typed: "ghbdtn ".into(),
                converted: "привет ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn short_press_is_cancelled_by_a_chord() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_short_press(Some(Modifier::Ctrl), Duration::from_millis(200));
        agent.on_key(press(Key::Modifier(Modifier::Ctrl)));
        agent.on_key(press(Key::Char('c')));
        assert_eq!(
            agent.on_key(release(Key::Modifier(Modifier::Ctrl))),
            AgentAction::None
        );
    }

    #[test]
    fn a_long_press_does_not_switch() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_short_press(Some(Modifier::Ctrl), Duration::from_millis(5));
        agent.on_key(press(Key::Modifier(Modifier::Ctrl)));
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(
            agent.on_key(release(Key::Modifier(Modifier::Ctrl))),
            AgentAction::None
        );
    }

    #[test]
    fn short_press_is_off_by_default() {
        let mut agent = Agent::new(ExclusionSet::default());
        assert_eq!(
            agent.on_key(press(Key::Modifier(Modifier::Ctrl))),
            AgentAction::None
        );
        assert_eq!(
            agent.on_key(release(Key::Modifier(Modifier::Ctrl))),
            AgentAction::None
        );
    }

    #[test]
    fn left_shift_selects_the_second_layout() {
        let mut agent = Agent::new(ExclusionSet::default());
        assert_eq!(
            agent.on_key(KeyEvent {
                key: Key::ShiftLeft,
                pressed: true,
                ctrl: false,
                alt: false,
                shift: true,
                meta: false,
            }),
            AgentAction::None
        );
        assert_eq!(
            agent.on_key(release(Key::ShiftLeft)),
            AgentAction::SwitchLayout {
                target_language: "ru".into()
            }
        );
    }

    #[test]
    fn right_shift_selects_the_first_layout() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_active_layout("ru");
        assert_eq!(
            agent.on_key(KeyEvent {
                key: Key::ShiftRight,
                pressed: true,
                ctrl: false,
                alt: false,
                shift: true,
                meta: false,
            }),
            AgentAction::None
        );
        assert_eq!(
            agent.on_key(release(Key::ShiftRight)),
            AgentAction::SwitchLayout {
                target_language: "en".into()
            }
        );
    }

    #[test]
    fn script_preference_matches_the_pair_by_language() {
        // Layouts with custom ids still have the en/ru languages.
        let pair = default_pair();
        let mut a = pair.a.clone();
        a.id = "us".into();
        let mut b = pair.b.clone();
        b.id = "russian".into();
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_pair(LayoutPair::new(a, b));
        agent.set_active_layout("russian");
        agent.on_key(press(Key::Char('a')));
        agent.apply_script_layout();
        assert_eq!(agent.active_layout(), "us");
    }

    #[test]
    fn abbreviation_like_intl_is_not_switched() {
        let mut agent = Agent::new(ExclusionSet::default());
        for c in "Intl ".chars() {
            assert!(
                agent.on_key(press(Key::Char(c))).is_none(),
                "Intl should stay in English"
            );
        }
    }

    #[test]
    fn all_caps_abbreviation_switches_when_target_knows_it() {
        // "ГЫФ" typed while the engine thinks the layout is Russian is really
        // the English abbreviation "USA"; the autocorrect-abbreviation path
        // switches it back because English knows the token and Russian does not.
        let detector = Detector::with_extra_words(["usa".to_string()], std::iter::empty());
        let mut agent = Agent::new_with_detector(ExclusionSet::default(), detector);
        agent.set_active_layout("ru");
        let action = typed(&mut agent, "ГЫФ ");
        assert!(
            matches!(action, AgentAction::Switch { target_language: ref t, .. } if t == "en"),
            "ГЫФ should become USA: {action:?}"
        );
    }

    #[test]
    fn alt_tap_converts_the_pending_word() {
        let mut agent = Agent::new(ExclusionSet::default());
        for c in "ltkf".chars() {
            agent.on_key(press(Key::Char(c)));
        }
        assert_eq!(
            agent.on_key(press(Key::Modifier(Modifier::Alt))),
            AgentAction::None
        );
        assert!(matches!(
            agent.on_key(release(Key::Modifier(Modifier::Alt))),
            AgentAction::Switch { .. }
        ));
    }

    #[test]
    fn alt_in_a_chord_does_not_convert() {
        let mut agent = Agent::new(ExclusionSet::default());
        for c in "ltkf".chars() {
            agent.on_key(press(Key::Char(c)));
        }
        agent.on_key(press(Key::Modifier(Modifier::Alt)));
        // A key pressed while Alt is held cancels the tap.
        agent.on_key(KeyEvent {
            key: Key::Char('x'),
            pressed: true,
            ctrl: false,
            alt: true,
            shift: false,
            meta: false,
        });
        assert_eq!(
            agent.on_key(release(Key::Modifier(Modifier::Alt))),
            AgentAction::None
        );
    }

    #[test]
    fn shift_in_a_chord_does_not_switch_layout() {
        let mut agent = Agent::new(ExclusionSet::default());
        assert_eq!(
            agent.on_key(press(Key::Modifier(Modifier::Ctrl))),
            AgentAction::None
        );
        assert_eq!(agent.on_key(press(Key::ShiftLeft)), AgentAction::None);
        // Releasing Shift while Ctrl is still held is a chord, not a tap.
        // The backend reports the held modifiers on the release event.
        assert_eq!(
            agent.on_key(KeyEvent {
                key: Key::ShiftLeft,
                pressed: false,
                ctrl: true,
                alt: false,
                shift: false,
                meta: false,
            }),
            AgentAction::None
        );
        assert_eq!(
            agent.on_key(release(Key::Modifier(Modifier::Ctrl))),
            AgentAction::None
        );
    }

    #[test]
    fn shift_used_for_punctuation_does_not_switch_layout() {
        let mut agent = Agent::new(ExclusionSet::default());
        assert_eq!(
            agent.on_key(KeyEvent {
                key: Key::ShiftLeft,
                pressed: true,
                ctrl: false,
                alt: false,
                shift: true,
                meta: false,
            }),
            AgentAction::None
        );
        assert_eq!(
            agent.on_key(KeyEvent {
                key: Key::Char('&'),
                pressed: true,
                ctrl: false,
                alt: false,
                shift: true,
                meta: false,
            }),
            AgentAction::None
        );
        assert_eq!(agent.on_key(release(Key::ShiftLeft)), AgentAction::None);
        assert_eq!(agent.on_key(release(Key::ShiftLeft)), AgentAction::None);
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
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn repeated_undos_suggest_a_rule_and_never_add_it() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_learning(true, 2);
        for round in 0..2 {
            typed(&mut agent, "ghbdtn ");
            agent.on_hotkey("undo-conversion");
            if round == 0 {
                assert_eq!(agent.take_suggestion(), None);
            }
        }
        assert_eq!(
            agent.take_suggestion(),
            Some(retype_core::learning::Suggestion {
                token: "ghbdtn".into()
            })
        );
        assert_eq!(agent.take_suggestion(), None);
    }

    #[test]
    fn no_switch_rules_stop_conversion() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_no_switch(&["ghbdtn".to_string()]);
        assert_eq!(typed(&mut agent, "ghbdtn "), AgentAction::None);
    }

    #[test]
    fn exact_rule_exception_beats_prefix_deny() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_rules(RuleSet::new(vec![
            Rule::new("вн", MatchMode::Prefix, RuleAction::DoNotConvert),
            Rule::new("внж", MatchMode::Exact, RuleAction::Convert),
        ]));
        assert_eq!(
            agent.engine.rules().decide("внж"),
            Some(RuleAction::Convert)
        );
        for c in "внж".chars() {
            assert_eq!(agent.on_key(press(Key::Char(c))), AgentAction::None);
        }
        assert_eq!(agent.script, Script::Cyrillic);
        assert_eq!(
            agent.on_key(press(Key::Space)),
            AgentAction::Switch {
                target_language: "en".into(),
                typed: "внж ".into(),
                converted: "dy; ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn convert_hotkey_uses_the_typed_script_over_a_stale_layout() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_active_layout("ru");
        typed(&mut agent, "ltkf");
        assert_eq!(
            agent.on_hotkey("convert-last-word"),
            AgentAction::Switch {
                target_language: "ru".into(),
                typed: "ltkf".into(),
                converted: "дела".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn convert_hotkey_without_a_word_does_nothing() {
        let mut agent = Agent::new(ExclusionSet::default());
        assert_eq!(agent.on_hotkey("convert-last-word"), AgentAction::None);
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
                early: false,
                cursor_from_end: None,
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
    fn arrow_right_after_switch_undoes_it() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_arrow_undo(true);
        let switch = typed(&mut agent, "ghbdtn ");
        assert!(matches!(switch, AgentAction::Switch { .. }));
        let undo = agent.on_key(press(Key::ArrowRight));
        assert!(matches!(undo, AgentAction::Switch { .. }));
    }

    #[test]
    fn arrow_does_not_undo_when_disabled() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_arrow_undo(false);
        let switch = typed(&mut agent, "ghbdtn ");
        assert!(matches!(switch, AgentAction::Switch { .. }));
        assert_eq!(agent.on_key(press(Key::ArrowRight)), AgentAction::None);
    }

    #[test]
    fn modifier_events_are_ignored() {
        let mut agent = Agent::new(ExclusionSet::default());
        assert_eq!(
            agent.on_key(press(Key::Modifier(Modifier::Shift))),
            AgentAction::None
        );
    }

    #[test]
    fn editing_shortcut_invalidates_undo() {
        let mut agent = Agent::new(ExclusionSet::default());
        typed(&mut agent, "ghbdtn ");
        assert!(agent.can_undo());
        agent.on_editing_shortcut();
        assert!(!agent.can_undo());
        assert_eq!(agent.on_hotkey("undo-conversion"), AgentAction::None);
    }

    #[test]
    fn pointer_click_invalidates_token_and_undo() {
        let mut agent = Agent::new(ExclusionSet::default());
        typed(&mut agent, "ghbdtn ");
        assert!(agent.can_undo());
        agent.on_pointer_click();
        assert!(!agent.can_undo());
        assert_eq!(typed(&mut agent, "dtn "), AgentAction::None);
    }

    #[test]
    fn hotkeys_do_not_inject_in_hard_exclusions_or_secure_fields() {
        let mut agent = Agent::new(ExclusionSet::new(
            vec![crate::exclusion::ExclusionEntry::new(
                crate::exclusion::ExclusionKind::Executable,
                "keeper",
            )],
            true,
        ));
        let app = excluded_app();
        agent.set_context(&app);
        assert!(agent.is_excluded());
        assert_eq!(agent.on_hotkey("convert-last-word"), AgentAction::None);
        assert_eq!(agent.on_hotkey("undo-conversion"), AgentAction::None);
        // The global toggle still works so auto-switch can be re-enabled.
        agent.on_hotkey("toggle-auto-switch");
        assert!(!agent.auto_switch());
    }

    #[test]
    fn hotkeys_do_not_inject_in_secure_fields() {
        let mut agent = Agent::new(ExclusionSet::default());
        typed(&mut agent, "ghbdtn ");
        agent.set_secure(true);
        assert_eq!(agent.on_hotkey("undo-conversion"), AgentAction::None);
        assert_eq!(agent.on_hotkey("convert-last-word"), AgentAction::None);
    }

    #[test]
    fn overlapping_shifts_and_ctrl_chords_do_not_trigger_shift_tap() {
        // LShift down, RShift down, RShift up, LShift up -> nothing.
        let mut agent = Agent::new(ExclusionSet::default());
        assert_eq!(agent.on_key(press(Key::ShiftLeft)), AgentAction::None);
        assert_eq!(agent.on_key(press(Key::ShiftRight)), AgentAction::None);
        assert_eq!(agent.on_key(release(Key::ShiftRight)), AgentAction::None);
        assert_eq!(agent.on_key(release(Key::ShiftLeft)), AgentAction::None);

        // LShift down, type letter, RShift down/up, LShift up -> nothing.
        agent.set_active_layout("en");
        assert_eq!(agent.on_key(press(Key::ShiftLeft)), AgentAction::None);
        agent.on_key(press(Key::Char('A')));
        assert_eq!(agent.on_key(press(Key::ShiftRight)), AgentAction::None);
        assert_eq!(agent.on_key(release(Key::ShiftRight)), AgentAction::None);
        assert_eq!(agent.on_key(release(Key::ShiftLeft)), AgentAction::None);

        // Ctrl pressed and released before Shift -> chord, not a bare tap.
        assert_eq!(agent.on_key(press(Key::ShiftLeft)), AgentAction::None);
        assert_eq!(
            agent.on_key(press(Key::Modifier(Modifier::Ctrl))),
            AgentAction::None
        );
        assert_eq!(
            agent.on_key(release(Key::Modifier(Modifier::Ctrl))),
            AgentAction::None
        );
        assert_eq!(agent.on_key(release(Key::ShiftLeft)), AgentAction::None);
    }

    #[test]
    fn set_no_switch_replaces_previous_words_instead_of_accumulating() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_no_switch(&["ghbdtn".to_string(), "rfr".to_string()]);
        agent.set_no_switch(&["rfr".to_string()]);
        let rules = agent.engine.rules().rules();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].pattern, "rfr");
        assert_eq!(
            typed(&mut agent, "ghbdtn "),
            AgentAction::Switch {
                target_language: "ru".into(),
                typed: "ghbdtn ".into(),
                converted: "привет ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn token_shape_does_not_leak_out_of_paused_mode() {
        let mut agent = Agent::new(ExclusionSet::default());
        agent.set_auto_switch(false);
        typed(&mut agent, "Passw0rd ");
        agent.set_auto_switch(true);
        assert_eq!(
            typed(&mut agent, "ghbdtn "),
            AgentAction::Switch {
                target_language: "ru".into(),
                typed: "ghbdtn ".into(),
                converted: "привет ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }
}
