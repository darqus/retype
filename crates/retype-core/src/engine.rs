//! The decision engine that ties the buffer, rules, layout pair, and detector
//! together.
//!
//! It does not touch the OS. A platform agent feeds it user characters and
//! executes the returned action.

use std::collections::HashSet;

use crate::buffer::{Token, TokenBuffer};
use crate::detect::{looks_like_password, Decision, Detector};
use crate::layout::{default_pair, ConversionMode, LayoutPair};
use crate::learning::WordLearning;
use crate::rules::{RuleAction, RuleSet};
use crate::snippets::{Expansion, SnippetSet, SnippetTrigger};

/// An action the platform agent should perform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineAction {
    /// Nothing to do.
    None,
    /// Switch to `target_layout` and replace `typed` with `converted`.
    Switch {
        /// Layout to switch to.
        target_layout: String,
        /// Text currently in the field.
        typed: String,
        /// Text that should replace it.
        converted: String,
        /// Decided before the word ended: the rest of the word will be typed
        /// in the target layout, so the switch has to happen right away.
        early: bool,
        /// Where to leave the caret inside `converted`, counted from its end.
        cursor_from_end: Option<usize>,
    },
}

impl EngineAction {
    /// Whether there is nothing to do.
    pub fn is_none(&self) -> bool {
        matches!(self, EngineAction::None)
    }
}

#[derive(Clone, Debug)]
struct LastSwitch {
    from_layout: String,
    typed: String,
    converted: String,
}

/// Stateful core decision engine.
#[derive(Debug)]
pub struct Engine {
    pair: LayoutPair,
    rules: RuleSet,
    detector: Detector,
    buffer: TokenBuffer,
    active_layout: String,
    last_switch: Option<LastSwitch>,
    autocorrect: bool,
    /// Repair doubled capitals and Caps Lock accidents.
    autocorrect_caps: bool,
    /// Switch all-caps abbreviations typed in the other layout.
    autocorrect_abbreviations: bool,
    /// Also replace a word with its single nearest dictionary word.
    autocorrect_nearest: bool,
    /// Decide before a word ends when its prefix is hopeless, like Punto.
    /// Only safe where the platform can switch the layout immediately.
    early_switch: bool,
    snippets: SnippetSet,
    /// Key that expands a snippet at a word boundary.
    snippet_trigger: SnippetTrigger,
    /// Terminators the current platform can safely replace together with the
    /// token. Space is always safe; Enter/Tab need input ownership.
    snippet_terminators: HashSet<char>,
    /// Terminators after which a word may be converted without retyping the
    /// terminator: space is always safe; Enter/Tab need input ownership,
    /// where the backend holds the key until the replacement is done.
    switch_terminators: HashSet<char>,
    /// Shape of the last completed token. The agent uses it to decide
    /// whether the current field looks like a password field.
    token_shape: TokenShape,
    /// Offer repeated unknown words for the user's dictionary.
    learn_words: bool,
    word_learning: WordLearning,
    /// A word that reached the threshold, waiting for the daemon.
    pending_learn: Option<String>,
    /// The last token that ended, for the daemon's field check.
    last_token: Option<String>,
}

/// What the last completed token looked like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TokenShape {
    /// Says nothing about the field.
    #[default]
    Neutral,
    /// Letters with digits, or mixed case with symbols: likely a password.
    PasswordLike,
    /// A plain alphabetic word, which a password field rarely contains.
    PlainWord,
}

impl Engine {
    /// Engine over a layout pair with the given rules, detector, and active
    /// layout.
    pub fn new(
        pair: LayoutPair,
        rules: RuleSet,
        detector: Detector,
        active_layout: impl Into<String>,
    ) -> Self {
        let requested = active_layout.into();
        let active_layout = if pair.layout(&requested).is_some() {
            requested
        } else {
            pair.a.id.clone()
        };
        Self {
            pair,
            rules,
            detector,
            buffer: TokenBuffer::default(),
            active_layout,
            last_switch: None,
            autocorrect: true,
            autocorrect_caps: true,
            autocorrect_abbreviations: true,
            // The original only repairs capitals, Caps Lock, and
            // abbreviations; nearest-word replacement is opt-in.
            autocorrect_nearest: false,
            early_switch: false,
            snippets: SnippetSet::default(),
            snippet_trigger: SnippetTrigger::Space,
            snippet_terminators: HashSet::from([' ']),
            switch_terminators: HashSet::from([' ']),
            token_shape: TokenShape::Neutral,
            learn_words: false,
            word_learning: WordLearning::default(),
            pending_learn: None,
            last_token: None,
        }
    }

    /// Engine with built-in layouts and models, English active.
    pub fn default_ru_en() -> Self {
        let pair = default_pair();
        let active = pair.a.id.clone();
        Self::new(pair, RuleSet::default(), Detector::default_ru_en(), active)
    }

    /// The layout pair.
    pub fn pair(&self) -> &LayoutPair {
        &self.pair
    }

    /// Replace the layout pair, keeping the active layout when it is in it.
    pub fn set_pair(&mut self, pair: LayoutPair) {
        if pair.layout(&self.active_layout).is_none() {
            self.active_layout = pair.a.id.clone();
        }
        self.pair = pair;
        self.buffer.reset();
    }

    /// Whether the last switch can still be undone (nothing was typed since).
    pub fn can_undo(&self) -> bool {
        self.last_switch.is_some()
    }

    /// Configured user rules.
    pub fn rules(&self) -> &RuleSet {
        &self.rules
    }

    /// Replace the user rules.
    pub fn set_rules(&mut self, rules: RuleSet) {
        self.rules = rules;
    }

    /// The plausibility detector.
    pub fn detector(&self) -> &Detector {
        &self.detector
    }

    /// Layout the engine believes is active.
    pub fn active_layout(&self) -> &str {
        &self.active_layout
    }

    /// Enable or disable typo correction and snippet expansion.
    pub fn set_autocorrect(&mut self, enabled: bool) {
        self.autocorrect = enabled;
    }
    /// Whether autocorrection is enabled.
    pub fn autocorrect(&self) -> bool {
        self.autocorrect
    }

    /// Enable or disable capital and Caps Lock repair.
    pub fn set_autocorrect_caps(&mut self, enabled: bool) {
        self.autocorrect_caps = enabled;
    }

    /// Enable or disable abbreviation switching.
    pub fn set_autocorrect_abbreviations(&mut self, enabled: bool) {
        self.autocorrect_abbreviations = enabled;
    }

    /// Enable or disable nearest-word correction.
    pub fn set_autocorrect_nearest(&mut self, enabled: bool) {
        self.autocorrect_nearest = enabled;
    }

    /// Whether nearest-word correction is enabled.
    pub fn autocorrect_nearest(&self) -> bool {
        self.autocorrect_nearest
    }

    /// Allow switching before the word ends.
    pub fn set_early_switch(&mut self, enabled: bool) {
        self.early_switch = enabled;
    }

    /// Whether early switching is allowed.
    pub fn early_switch(&self) -> bool {
        self.early_switch
    }

    /// Replace the text expansions.
    pub fn set_snippets(&mut self, snippets: SnippetSet) {
        self.snippets = snippets;
    }

    /// The text expansions.
    pub fn snippets(&self) -> &SnippetSet {
        &self.snippets
    }

    /// Set the key that expands snippets at a word boundary.
    pub fn set_snippet_trigger(&mut self, trigger: SnippetTrigger) {
        self.snippet_trigger = trigger;
    }

    /// The configured snippet expansion trigger.
    pub fn snippet_trigger(&self) -> SnippetTrigger {
        self.snippet_trigger
    }

    /// Set the terminators the platform can safely replace.
    ///
    /// A backend that cannot suppress the original Enter/Tab event must not
    /// include them, even if the user requested them as triggers.
    pub fn set_snippet_terminators(&mut self, terminators: HashSet<char>) {
        self.snippet_terminators = terminators;
    }

    /// Set which terminators may end a converted token.
    pub fn set_switch_terminators(&mut self, terminators: HashSet<char>) {
        self.switch_terminators = terminators;
    }

    /// Terminators that may end a converted token.
    pub fn switch_terminators(&self) -> &HashSet<char> {
        &self.switch_terminators
    }

    /// Whether the backend holds `c` back until the token is decided.
    ///
    /// Space is always delivered as typed; Enter/Tab are only held when the
    /// backend owns the input pipeline and can forward them afterwards.
    fn terminator_is_held(&self, c: char) -> bool {
        matches!(c, '\n' | '\t') && self.switch_terminators.contains(&c)
    }

    /// Terminators the engine is allowed to expand snippets after.
    pub fn snippet_terminators(&self) -> &HashSet<char> {
        &self.snippet_terminators
    }

    /// Shape of the last completed token, clearing the latch.
    pub fn take_token_shape(&mut self) -> TokenShape {
        std::mem::take(&mut self.token_shape)
    }

    /// Characters in the current token.
    pub fn buffer_len(&self) -> usize {
        self.buffer.len()
    }

    /// Set the active layout and reset the buffer. Returns false for a layout
    /// outside the pair.
    pub fn set_active_layout(&mut self, layout: impl Into<String>) -> bool {
        if !self.update_active_layout(layout) {
            return false;
        }
        self.reset();
        true
    }

    /// Set the active layout without discarding the current token.
    pub fn update_active_layout(&mut self, layout: impl Into<String>) -> bool {
        let requested = layout.into();
        // Callers pass either the layout id or its language tag (the daemon
        // syncs from the OS layout's language). A user layout may have an id
        // that differs from its language, so accept both and keep the id.
        let resolved = if self.pair.layout(&requested).is_some() {
            requested
        } else if self.pair.a.language == requested {
            self.pair.a.id.clone()
        } else if self.pair.b.language == requested {
            self.pair.b.id.clone()
        } else {
            return false;
        };
        self.active_layout = resolved;
        true
    }

    /// Feed one user character.
    pub fn on_char(&mut self, c: char) -> EngineAction {
        self.last_switch = None;
        match self.buffer.push(c) {
            Some(token) => {
                self.token_shape = token_shape(&token.core);
                let core = token.core.clone();
                self.last_token = Some(core.clone());
                let action = self.evaluate(token, true);
                self.record_learnable(&core, &action);
                action
            }
            // Like Punto, decide before the word ends when the prefix is
            // impossible in the active language and clearly a word after
            // conversion. Rules, snippets and autocorrect still wait for the
            // whole token.
            None if self.early_switch => match self.buffer.current() {
                Some(token) => self.evaluate(token, false),
                None => EngineAction::None,
            },
            None => EngineAction::None,
        }
    }

    /// Count a completed token when it may deserve a dictionary entry.
    fn record_learnable(&mut self, token: &str, action: &EngineAction) {
        if !self.learn_words || self.token_shape == TokenShape::PasswordLike {
            return;
        }
        if !matches!(action, EngineAction::None) {
            return;
        }
        let Some(language) = self.active_language() else {
            return;
        };
        // Only learn what the active layout could have produced. A token in
        // the other script means the layout source was wrong for a moment;
        // learning it would poison the dictionary and suppress the switch
        // for exactly that word later.
        if !self
            .pair
            .layout(&self.active_layout)
            .is_some_and(|layout| layout.can_type(token))
        {
            return;
        }
        if self.detector.knows(token, &language) {
            return;
        }
        if let Some(word) = self.word_learning.record(token) {
            self.pending_learn = Some(word);
        }
    }

    /// Enable or disable offering repeated unknown words.
    pub fn set_learn_words(&mut self, enabled: bool) {
        self.learn_words = enabled;
        if !enabled {
            self.word_learning.clear();
            self.pending_learn = None;
        }
    }

    /// Take a word typed often enough to be offered.
    pub fn take_learnable_word(&mut self) -> Option<String> {
        self.pending_learn.take()
    }

    /// Take the last token that ended.
    pub fn take_last_token(&mut self) -> Option<String> {
        self.last_token.take()
    }

    /// Teach the detector a word of the active language.
    pub fn learn_word(&mut self, word: &str) -> bool {
        let Some(language) = self.active_language() else {
            return false;
        };
        self.detector.learn_word(&language, word)
    }

    /// Language tag of the active layout.
    pub fn active_language(&self) -> Option<String> {
        self.pair
            .layout(&self.active_layout)
            .map(|layout| layout.language.clone())
    }

    /// Feed one user character without letting the engine decide.
    ///
    /// Keeps the token buffer available for manual conversion while
    /// automatic switching is disabled.
    pub fn observe_char(&mut self, c: char) {
        self.last_switch = None;
        if let Some(token) = self.buffer.push(c) {
            self.token_shape = token_shape(&token.core);
            self.last_token = Some(token.core.clone());
        }
    }

    /// Feed a Backspace without letting the engine decide.
    ///
    /// Mirrors [`Self::observe_char`] so a manual conversion still matches
    /// what is in the field.
    pub fn observe_backspace(&mut self) {
        self.buffer.backspace();
    }

    /// Feed a Backspace. Returns whether the buffer changed.
    pub fn on_backspace(&mut self) -> bool {
        self.last_switch = None;
        self.buffer.backspace()
    }

    /// Cursor movement, focus change, or any event that invalidates context.
    pub fn reset(&mut self) {
        self.buffer.reset();
        self.last_switch = None;
        self.token_shape = TokenShape::Neutral;
    }

    /// Drop the token being typed but keep the last switch undoable.
    ///
    /// Use for Ctrl/Alt/Meta chords where raw key events may precede a global
    /// hotkey (such as the manual conversion hotkey, which undoes the last
    /// switch when its token buffer is empty). Prefer [`Self::cancel_context`]
    /// for editing chords where undo must not fire.
    pub fn cancel_token(&mut self) {
        self.buffer.reset();
    }

    /// Drop the token being typed and invalidate undo, keeping `active_layout`.
    ///
    /// Use for editing chords, caret movement, or other context changes after
    /// which reverting an earlier layout switch would touch the wrong text.
    pub fn cancel_context(&mut self) {
        self.buffer.reset();
        self.last_switch = None;
        self.token_shape = TokenShape::Neutral;
    }

    /// Invalidate the last switch for undo while keeping the token buffer.
    ///
    /// Use when typed input or an editing event makes reverting an earlier
    /// switch unsafe, but the token currently being typed should stay tracked.
    pub fn invalidate_undo(&mut self) {
        self.last_switch = None;
    }

    /// Force-convert the word currently being typed to the other layout.
    ///
    /// This is the manual conversion hotkey: it does not run detection, and
    /// it works before the word is finished.
    pub fn convert_last(&mut self) -> EngineAction {
        let Some(token) = self.buffer.current() else {
            // Nothing is being typed: like the original's Break key, also
            // undo the conversion that just happened.
            return self.undo();
        };
        // Punctuation between letters is a letter in the other layout
        // (`hf,jnftn` is `работает`), so it must not block manual conversion.
        // Addresses, identifiers and secrets still do.
        if !token.is_usable()
            || is_mixed_script(&token.core)
            || is_technical(&token.core)
            || looks_like_password(&token.core)
        {
            return EngineAction::None;
        }
        let Some(target) = self.pair.other(&self.active_layout) else {
            return EngineAction::None;
        };
        let target_id = target.id.clone();
        let Some(converted) =
            self.pair
                .convert_from(&token.core, &self.active_layout, ConversionMode::Strict)
        else {
            return EngineAction::None;
        };
        if converted == token.core {
            return EngineAction::None;
        }
        let active_id = self.active_layout.clone();
        let converted_raw =
            self.raw_with_surroundings(&token.raw, &token.core, &converted, &active_id, true);
        self.commit(target_id, token.raw, converted_raw, false)
    }

    /// Undo the last automatic switch, if it is still the last action.
    pub fn undo(&mut self) -> EngineAction {
        // Stale tokens from before the undo must never feed a later manual
        // `convert_last` or leak their shape into password heuristics.
        self.buffer.reset();
        self.token_shape = TokenShape::Neutral;
        let Some(last) = self.last_switch.take() else {
            return EngineAction::None;
        };
        self.active_layout = last.from_layout.clone();
        EngineAction::Switch {
            target_layout: last.from_layout,
            typed: last.converted,
            converted: last.typed,
            early: false,
            cursor_from_end: None,
        }
    }

    fn evaluate(&mut self, token: Token, is_final: bool) -> EngineAction {
        if !token.is_usable() {
            return EngineAction::None;
        }

        if is_final {
            match self.rules.decide(&token.raw) {
                Some(RuleAction::DoNotConvert) => return EngineAction::None,
                Some(RuleAction::Convert) => return self.force_switch(&token),
                None => {}
            }
        }

        let active_id = self.active_layout.clone();

        // Rules and snippets are evaluated on the completed token, so an
        // early layout switch must not preempt one that the typed prefix can
        // still turn into.
        if !is_final && self.prefix_waits_for_word_level(&token, &active_id) {
            return EngineAction::None;
        }

        if is_final && self.snippet_trigger_matches(&token) {
            if let Some(expansion) = self.snippet_expansion(&token.core, &active_id) {
                let replacement_raw = self.raw_with_surroundings(
                    &token.raw,
                    &token.core,
                    &expansion.replacement,
                    &active_id,
                    false,
                );
                let target = self.active_layout.clone();
                // A held terminator is forwarded by the backend after the
                // replacement: retyping it here would insert it twice.
                let snippet_suffix: String = match token.terminator {
                    Some(c) if !self.terminator_is_held(c) => c.to_string(),
                    _ => String::new(),
                };
                // The terminator follows the marker, so the caret stays after it.
                let cursor_from_end = expansion
                    .cursor_from_end
                    .map(|n| n + snippet_suffix.chars().count());
                return with_cursor(
                    self.commit(
                        target,
                        format!("{}{snippet_suffix}", token.raw),
                        format!("{replacement_raw}{snippet_suffix}"),
                        false,
                    ),
                    cursor_from_end,
                );
            }
        }

        // A space can be safely deleted and retyped with the word. Other
        // whitespace (Enter, Tab) is only replaced without a suffix when the
        // backend holds it back (`switch_terminators`). A snippet trigger
        // terminator that matched no snippet must not be silently dropped.
        let suffix = match token.terminator {
            Some(' ') => " ",
            Some(c) if self.switch_terminators.contains(&c) => "",
            Some(_) => return EngineAction::None,
            None => "",
        };

        // A token that mixes scripts was probably typed across a layout
        // change; converting it would garble one of the halves.
        if is_mixed_script(&token.core) || is_technical(&token.core) {
            return EngineAction::None;
        }

        let Some(active) = self.pair.layout(&active_id) else {
            return EngineAction::None;
        };
        let Some(active_lang) = self.detector.lang_index(&active.language) else {
            return EngineAction::None;
        };
        // A capitalization repair is deferred while the token may still be a
        // word typed in the wrong layout: `GHbdtn` should become `Привет`,
        // not `Ghbdtn`. Only a repair that yields a known word is final here.
        let caps_fixed = (is_final && self.autocorrect && self.autocorrect_caps)
            .then(|| crate::caps::fix_capitalization(&token.core))
            .flatten();
        if let Some(fixed) = &caps_fixed {
            // A Caps Lock signature is repaired in place, like the original;
            // a duplicated capital may still be a word in the other layout,
            // so that one needs the dictionary to agree.
            if self.detector.knows(fixed, &active.language)
                || crate::caps::is_caps_lock_accident(&token.core)
            {
                let fixed_raw = replace_core(&token.raw, &token.core, fixed);
                return self.commit(
                    self.active_layout.clone(),
                    format!("{}{suffix}", token.raw),
                    format!("{fixed_raw}{suffix}"),
                    false,
                );
            }
        }
        // Typo corrections come before layout switching, after rules and
        // snippets.
        if is_final && self.autocorrect && caps_fixed.is_none() {
            if let Some(corrected) = self
                .autocorrect_nearest
                .then(|| self.detector.correct(&token.core, active_lang))
                .flatten()
            {
                // The dictionary is lower-case; keep how the user typed it.
                let corrected = crate::snippets::apply_case(&token.core, &corrected);
                if corrected != token.core {
                    let corrected_raw = self.raw_with_surroundings(
                        &token.raw,
                        &token.core,
                        &corrected,
                        &active_id,
                        false,
                    );
                    let layout = self.active_layout.clone();
                    return self.commit(
                        layout,
                        format!("{}{suffix}", token.raw),
                        format!("{corrected_raw}{suffix}"),
                        false,
                    );
                }
            }
        }

        let Some(target) = self.pair.other(&active_id) else {
            return EngineAction::None;
        };
        let Some(target_lang) = self.detector.lang_index(&target.language) else {
            return EngineAction::None;
        };
        let target_id = target.id.clone();
        // Judge the word as the target layout reads it: punctuation between
        // letters is a letter there (`,` is `б`), so the strict mapping gives
        // the real word (`hf,jnftn` is `работает`) instead of a letters-only
        // approximation. Digits and real symbols survive the mapping, so the
        // detector still sees them and stays conservative.
        let Some(core_converted) =
            self.pair
                .convert_from(&token.core, &active_id, ConversionMode::Strict)
        else {
            return EngineAction::None;
        };
        // Edge keys such as `.` (`ю`) or `'` (`э`) are letters in the target
        // layout: if Strict-mapping the whole raw token turns them into letters
        // and forms a known target word, convert and replace the full raw
        // token (typed count matches the field); never glue raw punctuation.
        let full_converted = self
            .pair
            .convert_from(&token.raw, &active_id, ConversionMode::Strict);
        let target_lang_str = self
            .pair
            .layout(&target_id)
            .map(|l| l.language.clone())
            .unwrap_or_else(|| target_lang.to_string());
        let use_full = full_converted.as_ref().is_some_and(|full| {
            full.chars().all(char::is_alphabetic)
                && full.chars().count() > core_converted.chars().count()
                && self.detector.knows_core(full, &target_lang_str)
        });
        let converted = if use_full {
            full_converted.unwrap_or(core_converted)
        } else {
            core_converted
        };
        if converted.is_empty() || (!use_full && converted == token.core) {
            return EngineAction::None;
        }

        let decision = self.detector.decide(
            if use_full { &token.raw } else { &token.core },
            &converted,
            active_lang,
            target_lang,
            is_final,
        );
        if matches!(decision, Decision::Switch { .. }) {
            if use_full {
                return self.commit(
                    target_id,
                    format!("{}{suffix}", token.raw),
                    format!("{converted}{suffix}"),
                    !is_final,
                );
            }
            // The strict conversion already replaced internal punctuation
            // with the letters it stands for in the target layout.
            let converted_core = converted.clone();
            // Repair the capitalization of the switched word too, so the
            // doubled capital that came from the wrong layout is fixed.
            let converted_core = if caps_fixed.is_some() {
                crate::caps::fix_capitalization(&converted_core).unwrap_or(converted_core)
            } else {
                converted_core
            };
            let converted_raw = self.raw_with_surroundings(
                &token.raw,
                &token.core,
                &converted_core,
                &active_id,
                true,
            );
            // A decision before the word ends has to switch the layout now:
            // the rest of the word arrives in the target layout.
            return self.commit(
                target_id,
                format!("{}{suffix}", token.raw),
                format!("{converted_raw}{suffix}"),
                !is_final,
            );
        }

        // Short all-caps tokens are skipped as too short by the detector, but
        // they are often a whole abbreviation typed in the wrong layout. Like
        // other layout switches, wait for a word boundary so a prefix never
        // commits a non-early abbreviation switch mid-word.
        if is_final
            && self.autocorrect
            && self.autocorrect_abbreviations
            && is_abbreviation(&token.core)
            && !self.detector.knows(&token.core, &active.language)
            && self.detector.knows(&converted, &target.language)
        {
            let converted_core = converted.clone();
            let converted_raw = self.raw_with_surroundings(
                &token.raw,
                &token.core,
                &converted_core,
                &active_id,
                true,
            );
            return self.commit(
                target_id,
                format!("{}{suffix}", token.raw),
                format!("{converted_raw}{suffix}"),
                false,
            );
        }

        // No switch: keep the capitalization repair in the active layout.
        if let Some(fixed) = caps_fixed {
            let fixed_raw = replace_core(&token.raw, &token.core, &fixed);
            return self.commit(
                self.active_layout.clone(),
                format!("{}{suffix}", token.raw),
                format!("{fixed_raw}{suffix}"),
                false,
            );
        }

        EngineAction::None
    }

    /// Expand the snippet matching the token being typed.
    ///
    /// Used by the expansion hotkey, which works before a word boundary.
    pub fn expand_current(&mut self) -> EngineAction {
        let Some(token) = self.buffer.current() else {
            return EngineAction::None;
        };
        if !token.is_usable() {
            return EngineAction::None;
        }
        let active_id = self.active_layout.clone();
        let Some(expansion) = self.snippet_expansion(&token.core, &active_id) else {
            return EngineAction::None;
        };
        let replacement_raw = self.raw_with_surroundings(
            &token.raw,
            &token.core,
            &expansion.replacement,
            &active_id,
            false,
        );
        let target = self.active_layout.clone();
        with_cursor(
            self.commit(target, token.raw, replacement_raw, false),
            expansion.cursor_from_end,
        )
    }

    fn snippet_expansion(&self, core: &str, active: &str) -> Option<Expansion> {
        if let Some(expansion) = self.snippets.expand(core) {
            return Some(expansion);
        }
        // A trigger typed in the wrong layout still matches.
        let converted = self.pair.convert_from(core, active, ConversionMode::Text)?;
        if converted == core {
            return None;
        }
        self.snippets.expand_as(&converted, core)
    }

    /// Whether the configured snippet trigger matches the token's terminator
    /// and the platform can safely replace that terminator.
    fn snippet_trigger_matches(&self, token: &Token) -> bool {
        let expected = match self.snippet_trigger {
            SnippetTrigger::Space => Some(' '),
            SnippetTrigger::Enter => Some('\n'),
            SnippetTrigger::Tab => Some('\t'),
            SnippetTrigger::Hotkey => return false,
        };
        token.terminator == expected
            && expected.is_some_and(|c| self.snippet_terminators.contains(&c))
    }

    /// Whether the typed prefix may still become a rule or snippet match at
    /// the word boundary.
    fn prefix_waits_for_word_level(&self, token: &Token, active: &str) -> bool {
        if self.rules.may_intercept_prefix(&token.raw)
            || self.snippets.may_match_prefix(&token.core)
        {
            return true;
        }
        // A trigger typed in the other layout matches after conversion.
        self.pair
            .convert_from(&token.core, active, ConversionMode::Text)
            .is_some_and(|converted| {
                converted != token.core && self.snippets.may_match_prefix(&converted)
            })
    }

    fn force_switch(&mut self, token: &Token) -> EngineAction {
        if !token.core.chars().all(char::is_alphabetic) {
            return EngineAction::None;
        }
        let suffix = match token.terminator {
            Some(' ') => " ",
            Some(c) if self.switch_terminators.contains(&c) => "",
            Some(_) => return EngineAction::None,
            None => "",
        };
        let Some(target) = self.pair.other(&self.active_layout) else {
            return EngineAction::None;
        };
        let target_id = target.id.clone();
        let Some(converted) =
            self.pair
                .convert_from(&token.core, &self.active_layout, ConversionMode::Strict)
        else {
            return EngineAction::None;
        };
        if converted == token.core {
            return EngineAction::None;
        }
        let active_id = self.active_layout.clone();
        let converted_raw =
            self.raw_with_surroundings(&token.raw, &token.core, &converted, &active_id, true);
        self.commit(
            target_id,
            format!("{}{suffix}", token.raw),
            format!("{converted_raw}{suffix}"),
            false,
        )
    }

    /// Replace the core of `raw` and convert surrounding punctuation only
    /// when its counterpart is punctuation too (so `&` becomes `?`, but the
    /// comma that would become a letter stays a comma).
    ///
    /// With `command_prefix`, leading punctuation may also follow the layout
    /// when the target key is a command-prefix symbol, so a Russian-layout
    /// `.ьщв` becomes `/mod` while a trailing `.` stays prose punctuation.
    fn raw_with_surroundings(
        &self,
        raw: &str,
        core: &str,
        converted_core: &str,
        from: &str,
        command_prefix: bool,
    ) -> String {
        let Some(start) = raw.find(core) else {
            return converted_core.to_string();
        };
        let end = start + core.len();
        let prefix = &raw[..start];
        let suffix = &raw[end..];
        let mut out = String::with_capacity(raw.len());
        for (offset, c) in prefix.char_indices() {
            if command_prefix && !is_paired_prefix_quote(prefix, suffix, offset, c) {
                if let Some(target) = self.pair.convert_command_prefix(c, from) {
                    out.push(target);
                    continue;
                }
            }
            out.push(self.convert_surrounding(c, from));
        }
        out.push_str(converted_core);
        for c in suffix.chars() {
            out.push(self.convert_surrounding(c, from));
        }
        out
    }

    fn convert_surrounding(&self, c: char, from: &str) -> char {
        if c.is_alphanumeric() || keeps_punctuation(c) {
            return c;
        }
        match self.pair.convert_char(c, from) {
            Some(target) if !target.is_alphanumeric() => target,
            _ => c,
        }
    }

    fn commit(
        &mut self,
        target_layout: String,
        typed: String,
        converted: String,
        early: bool,
    ) -> EngineAction {
        let action = EngineAction::Switch {
            target_layout: target_layout.clone(),
            typed: typed.clone(),
            converted: converted.clone(),
            early,
            cursor_from_end: None,
        };
        self.last_switch = Some(LastSwitch {
            from_layout: self.active_layout.clone(),
            typed,
            converted,
        });
        self.active_layout = target_layout;
        self.buffer.reset();
        action
    }
}

/// Attach a caret position to a switch, if the source had one.
fn with_cursor(action: EngineAction, cursor_from_end: Option<usize>) -> EngineAction {
    match action {
        EngineAction::Switch {
            target_layout,
            typed,
            converted,
            early,
            ..
        } => EngineAction::Switch {
            target_layout,
            typed,
            converted,
            early,
            cursor_from_end,
        },
        other => other,
    }
}

/// True when a token is a short all-caps abbreviation like `USA` or `США`.
fn is_abbreviation(text: &str) -> bool {
    let count = text.chars().count();
    (2..=4).contains(&count) && text.chars().all(|c| c.is_uppercase())
}

/// Classify a completed token for the field heuristics.
fn token_shape(core: &str) -> TokenShape {
    if looks_like_password(core) {
        TokenShape::PasswordLike
    } else if core.chars().count() >= 2 && core.chars().all(char::is_alphabetic) {
        TokenShape::PlainWord
    } else {
        TokenShape::Neutral
    }
}

/// True when a token contains both Latin and Cyrillic letters.
fn is_mixed_script(text: &str) -> bool {
    let mut latin = false;
    let mut cyrillic = false;
    for c in text.chars() {
        if c.is_ascii_alphabetic() {
            latin = true;
        } else if ('\u{0400}'..='\u{04ff}').contains(&c) {
            cyrillic = true;
        }
    }
    latin && cyrillic
}

/// True for URLs, e-mail addresses, paths, and similar technical tokens.
fn is_technical(text: &str) -> bool {
    text.contains("://")
        || text.contains('@')
        || text.contains('/')
        || text.contains('\\')
        || text.starts_with("www.")
}

/// Whether a leading quote already has a closing match in the token.
///
/// Paired quotes are prose (`"руддщ"` -> `"hello"`), not the `@` key typed
/// in the wrong layout (`"гыук` -> `@user`).
fn is_paired_prefix_quote(prefix: &str, suffix: &str, offset: usize, c: char) -> bool {
    matches!(c, '"' | '\'') && (prefix[offset + c.len_utf8()..].contains(c) || suffix.contains(c))
}

/// Punctuation kept exactly as typed.
///
/// These characters mean the same in both layouts. Swapping them (Russian
/// `,` sits on the `?` key) would change what the user wrote, so only
/// symbols with no prose meaning are converted.
fn keeps_punctuation(c: char) -> bool {
    matches!(
        c,
        '.' | ','
            | ';'
            | ':'
            | '!'
            | '?'
            | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '"'
            | '\''
            | '«'
            | '»'
            | '…'
            | '—'
            | '–'
    )
}

/// Replace the first occurrence of `core` inside `raw`, keeping everything
/// around it unchanged.
fn replace_core(raw: &str, core: &str, replacement: &str) -> String {
    match raw.find(core) {
        Some(start) => {
            let mut out = String::with_capacity(raw.len());
            out.push_str(&raw[..start]);
            out.push_str(replacement);
            out.push_str(&raw[start + core.len()..]);
            out
        }
        None => replacement.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leading_dot_key_maps_to_yu_and_replaces_full_raw() {
        let mut engine = Engine::default_ru_en();
        for c in ".u".chars() {
            let _ = engine.on_char(c);
        }
        let action = engine.on_char(' ');
        assert!(
            matches!(action, EngineAction::Switch { ref typed, ref converted, .. } if typed == ".u " && converted == "юг "),
            "expected .u -> юг with exact raw count, got {action:?}"
        );
    }

    #[test]
    fn leading_apostrophe_russian_e_maps_word_and_backspace_count() {
        let mut engine = Engine::default_ru_en();
        for c in "'nj".chars() {
            let _ = engine.on_char(c);
        }
        let action = engine.on_char(' ');
        match action {
            EngineAction::Switch {
                typed, converted, ..
            } => {
                assert_eq!(typed, "'nj ", "backspace count must cover field characters");
                assert_eq!(converted, "это ", "leading ' is Russian э here");
            }
            other => panic!("expected switch for leading apostrophe token, got {other:?}"),
        }
    }
    use crate::detect::Detector;
    use crate::layout::default_pair;
    use crate::rules::{MatchMode, Rule, RuleAction, RuleSet};
    use crate::snippets::{Snippet, SnippetSet};

    fn type_text(engine: &mut Engine, text: &str) -> EngineAction {
        let mut last = EngineAction::None;
        for c in text.chars() {
            last = engine.on_char(c);
        }
        last
    }

    fn engine_with_rules(rules: Vec<Rule>, active: &str) -> Engine {
        Engine::new(
            default_pair(),
            RuleSet::new(rules),
            Detector::default_ru_en(),
            active,
        )
    }

    #[test]
    fn switches_a_wrong_layout_word() {
        let mut engine = Engine::default_ru_en();
        let action = type_text(&mut engine, "ghbdtn ");
        assert_eq!(
            action,
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "ghbdtn ".into(),
                converted: "привет ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
        assert_eq!(engine.active_layout(), "ru");
    }

    #[test]
    fn switches_a_word_with_punctuation_keys() {
        // `;` is `ж` on the Russian layout: the detector must judge the
        // converted word (`может`), not the punctuation-free approximation.
        let mut engine = Engine::default_ru_en();
        let action = type_text(&mut engine, "vj;tn ");
        assert_eq!(
            action,
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "vj;tn ".into(),
                converted: "может ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
        assert_eq!(engine.active_layout(), "ru");
    }

    #[test]
    fn manual_conversion_works_before_the_word_ends() {
        let mut engine = Engine::default_ru_en();
        type_text(&mut engine, "ltkf");
        assert_eq!(
            engine.convert_last(),
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "ltkf".into(),
                converted: "дела".into(),
                early: false,
                cursor_from_end: None,
            }
        );
        assert_eq!(engine.active_layout(), "ru");
    }

    #[test]
    fn manual_conversion_goes_back_to_the_previous_layout() {
        let mut engine = Engine::default_ru_en();
        assert!(engine.set_active_layout("ru"));
        type_text(&mut engine, "привет");
        assert_eq!(
            engine.convert_last(),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "привет".into(),
                converted: "ghbdtn".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn manual_conversion_handles_punctuation_keys() {
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("en");
        type_text(&mut engine, "hf,jnftn");
        assert_eq!(
            engine.convert_last(),
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "hf,jnftn".into(),
                converted: "работает".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn manual_conversion_still_refuses_technical_tokens() {
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("en");
        type_text(&mut engine, "https://example.com");
        assert_eq!(engine.convert_last(), EngineAction::None);
    }

    #[test]
    fn manual_conversion_needs_a_pending_word() {
        let mut engine = Engine::default_ru_en();
        assert_eq!(engine.convert_last(), EngineAction::None);
    }

    #[test]
    fn pause_after_a_switch_reverses_it() {
        let mut engine = Engine::default_ru_en();
        type_text(&mut engine, "ghbdtn ");
        assert_eq!(
            engine.convert_last(),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "привет ".into(),
                converted: "ghbdtn ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
        assert_eq!(engine.active_layout(), "en");
    }

    #[test]
    fn manual_conversion_can_be_undone() {
        let mut engine = Engine::default_ru_en();
        type_text(&mut engine, "ltkf");
        engine.convert_last();
        assert_eq!(
            engine.undo(),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "дела".into(),
                converted: "ltkf".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn cross_layout_snippet_matches() {
        let mut engine = Engine::default_ru_en();
        engine.set_snippets(SnippetSet::new(vec![Snippet::new(
            "привет",
            "здравствуйте",
        )]));
        assert_eq!(
            type_text(&mut engine, "ghbdtn "),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "ghbdtn ".into(),
                converted: "здравствуйте ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn enter_terminates_a_converted_word_when_owned() {
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("en");
        assert_eq!(type_text(&mut engine, "ghbdtn\n"), EngineAction::None);
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("en");
        engine.set_switch_terminators(HashSet::from([' ', '\n', '\t']));
        assert_eq!(
            type_text(&mut engine, "ghbdtn\n"),
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "ghbdtn".into(),
                converted: "привет".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn fixes_a_duplicated_capital() {
        let mut engine = Engine::default_ru_en();
        assert!(engine.set_active_layout("ru"));
        assert_eq!(
            type_text(&mut engine, "ПРивет "),
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "ПРивет ".into(),
                converted: "Привет ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn fixes_a_duplicated_capital_in_another_layout() {
        // `GHbdtn` is `Привет` typed on the English layout with a stuck Shift
        // on the first two letters: the layout switch wins over an in-place
        // `Ghbdtn` repair.
        let mut engine = Engine::default_ru_en();
        assert!(engine.set_active_layout("en"));
        assert_eq!(
            type_text(&mut engine, "GHbdtn "),
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "GHbdtn ".into(),
                converted: "Привет ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn keeps_short_mixed_case_abbreviations() {
        // The original leaves `СПб` and `МГц` alone.
        let mut engine = Engine::default_ru_en();
        assert!(engine.set_active_layout("ru"));
        assert_eq!(type_text(&mut engine, "СПб "), EngineAction::None);
        assert_eq!(type_text(&mut engine, "МГц "), EngineAction::None);
    }

    #[test]
    fn fixes_a_caps_lock_accident() {
        let mut engine = Engine::default_ru_en();
        assert!(engine.set_active_layout("ru"));
        assert_eq!(
            type_text(&mut engine, "пРИВЕТ "),
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "пРИВЕТ ".into(),
                converted: "Привет ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn a_caps_lock_accident_is_repaired_before_a_layout_switch() {
        let mut engine = Engine::default_ru_en();
        assert!(engine.set_active_layout("en"));
        // The Caps Lock signature wins over the (plausible) Russian word.
        assert_eq!(
            type_text(&mut engine, "gHBDTN "),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "gHBDTN ".into(),
                converted: "Ghbdtn ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn mixed_script_is_not_switched() {
        let mut engine = Engine::default_ru_en();
        assert_eq!(type_text(&mut engine, "ghbт "), EngineAction::None);
        assert_eq!(type_text(&mut engine, "приd "), EngineAction::None);
    }

    #[test]
    fn technical_tokens_are_not_switched() {
        let mut engine = Engine::default_ru_en();
        assert_eq!(
            type_text(&mut engine, "https://example.com "),
            EngineAction::None
        );
        assert_eq!(
            type_text(&mut engine, "user@example.com "),
            EngineAction::None
        );
        assert_eq!(
            type_text(&mut engine, "usr/bin/retype "),
            EngineAction::None
        );
        assert_eq!(type_text(&mut engine, "C:\\Temp "), EngineAction::None);
    }

    #[test]
    fn keeps_correct_text() {
        let mut engine = Engine::default_ru_en();
        assert!(engine.set_active_layout("ru"));
        assert_eq!(type_text(&mut engine, "привет "), EngineAction::None);
    }

    #[test]
    fn tokens_with_digits_are_not_switched() {
        let mut engine = Engine::default_ru_en();
        assert_eq!(type_text(&mut engine, "ghbdtn123 "), EngineAction::None);
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        assert_eq!(type_text(&mut engine, "руддщ123 "), EngineAction::None);
    }

    #[test]
    fn short_english_tokens_are_switched() {
        // "f ns" typed instead of "а ты".
        let mut engine = Engine::default_ru_en();
        assert_eq!(engine.on_char('f'), EngineAction::None);
        match engine.on_char(' ') {
            EngineAction::Switch { converted, .. } => assert_eq!(converted, "а "),
            other => panic!("expected a switch, got {other:?}"),
        }
        assert_eq!(engine.active_layout(), "ru");
        // The layout switched too, so the next keys arrive as Russian and
        // nothing else needs converting.
        for c in "ты ".chars() {
            assert_eq!(engine.on_char(c), EngineAction::None);
        }
    }

    #[test]
    fn documented_examples_match() {
        // Punto docs, "Автопереключение": ghbdtn -> привет.
        let mut engine = Engine::default_ru_en();
        assert!(matches!(
            type_text(&mut engine, "ghbdtn "),
            EngineAction::Switch { converted, .. } if converted == "привет "
        ));

        // "Цштвщцы" -> "Windows".
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        assert!(matches!(
            type_text(&mut engine, "Цштвщцы "),
            EngineAction::Switch { converted, .. } if converted == "Windows "
        ));

        // An exact deny rule keeps "внж".
        let mut engine = Engine::default_ru_en();
        engine.set_rules(RuleSet::new(vec![Rule::new(
            "внж",
            MatchMode::Exact,
            RuleAction::DoNotConvert,
        )]));
        assert_eq!(type_text(&mut engine, "внж "), EngineAction::None);

        // A prefix convert rule turns "ьщь" into "mom".
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        engine.set_rules(RuleSet::new(vec![Rule::new(
            "ь",
            MatchMode::Prefix,
            RuleAction::Convert,
        )]));
        match type_text(&mut engine, "ьщь ") {
            EngineAction::Switch { converted, .. } => assert_eq!(converted, "mom "),
            other => panic!("expected a conversion, got {other:?}"),
        }

        // A contains deny rule keeps "Логин:".
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        engine.set_rules(RuleSet::new(vec![Rule::new(
            ":",
            MatchMode::Contains,
            RuleAction::DoNotConvert,
        )]));
        assert_eq!(type_text(&mut engine, "Логин: "), EngineAction::None);

        // Caps Lock repair: "пРИВЕТ" and "ПРивет" both become "Привет".
        for text in ["пРИВЕТ ", "ПРивет "] {
            let mut engine = Engine::default_ru_en();
            engine.set_active_layout("ru");
            match type_text(&mut engine, text) {
                EngineAction::Switch { converted, .. } => assert_eq!(converted, "Привет "),
                other => panic!("{text:?}: expected a repair, got {other:?}"),
            }
        }
    }

    #[test]
    fn undo_reverses_the_last_switch() {
        let mut engine = Engine::default_ru_en();
        type_text(&mut engine, "ghbdtn ");
        let undo = engine.undo();
        assert_eq!(
            undo,
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "привет ".into(),
                converted: "ghbdtn ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
        assert_eq!(engine.active_layout(), "en");
        assert_eq!(engine.undo(), EngineAction::None);
    }

    #[test]
    fn typing_invalidates_undo() {
        let mut engine = Engine::default_ru_en();
        type_text(&mut engine, "ghbdtn ");
        engine.on_char('x');
        assert_eq!(engine.undo(), EngineAction::None);
    }

    #[test]
    fn converted_token_is_not_switched_back() {
        let mut engine = Engine::default_ru_en();
        assert!(matches!(
            type_text(&mut engine, "ghbdtn "),
            EngineAction::Switch { target_layout, .. } if target_layout == "ru"
        ));
        assert_eq!(engine.active_layout(), "ru");
        assert_eq!(engine.on_char('п'), EngineAction::None);
        assert_eq!(engine.on_char('р'), EngineAction::None);
        assert_eq!(engine.active_layout(), "ru");
    }

    #[test]
    fn reset_invalidates_undo() {
        let mut engine = Engine::default_ru_en();
        type_text(&mut engine, "ghbdtn ");
        engine.reset();
        assert_eq!(engine.undo(), EngineAction::None);
    }

    #[test]
    fn deny_rule_blocks_switch() {
        let mut engine = engine_with_rules(
            vec![Rule::new("внж", MatchMode::Exact, RuleAction::DoNotConvert)],
            "ru",
        );
        assert_eq!(type_text(&mut engine, "внж "), EngineAction::None);
    }

    #[test]
    fn convert_rule_forces_switch() {
        let mut engine = engine_with_rules(
            vec![Rule::new("внж", MatchMode::Exact, RuleAction::Convert)],
            "ru",
        );
        let action = type_text(&mut engine, "внж ");
        assert_eq!(
            action,
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "внж ".into(),
                converted: "dy; ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn refuses_password_like_token() {
        let mut engine = Engine::default_ru_en();
        assert_eq!(type_text(&mut engine, "Passw0rd "), EngineAction::None);
    }

    #[test]
    fn typo_correction_keeps_the_case() {
        let mut engine = Engine::default_ru_en();
        engine.set_autocorrect_nearest(true);
        engine.set_active_layout("ru");
        match type_text(&mut engine, "Привт ") {
            EngineAction::Switch { converted, .. } => assert_eq!(converted, "Привет "),
            other => panic!("expected a correction, got {other:?}"),
        }
    }

    #[test]
    fn offers_repeated_unknown_words() {
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        engine.set_learn_words(true);
        for _ in 0..9 {
            type_text(&mut engine, "фывап ");
            assert_eq!(engine.take_learnable_word(), None);
        }
        type_text(&mut engine, "фывап ");
        assert_eq!(engine.take_learnable_word(), Some("фывап".into()));
        // Offered once; the count starts over.
        assert_eq!(engine.take_learnable_word(), None);
    }

    #[test]
    fn words_from_the_other_script_are_not_learned() {
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        engine.set_learn_words(true);
        // Latin text while the engine believes Russian is active means the
        // layout source was wrong for a moment. Learning it as a Russian word
        // would suppress the switch for exactly that word forever.
        for _ in 0..12 {
            type_text(&mut engine, "ghbdtn ");
        }
        assert_eq!(engine.take_learnable_word(), None);
    }

    #[test]
    fn known_words_are_not_offered() {
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        engine.set_learn_words(true);
        for _ in 0..12 {
            type_text(&mut engine, "привет ");
        }
        assert_eq!(engine.take_learnable_word(), None);
    }

    #[test]
    fn learned_words_are_known() {
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        assert!(engine.learn_word("сленг"));
        assert_eq!(engine.active_language().as_deref(), Some("ru"));
    }

    #[test]
    fn caps_repair_can_be_disabled() {
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        engine.set_autocorrect_caps(false);
        assert_eq!(type_text(&mut engine, "пРИВЕТ "), EngineAction::None);
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        assert!(matches!(
            type_text(&mut engine, "пРИВЕТ "),
            EngineAction::Switch { converted, .. } if converted == "Привет "
        ));
    }

    #[test]
    fn abbreviation_switch_can_be_disabled() {
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        engine.set_autocorrect_abbreviations(false);
        assert_eq!(type_text(&mut engine, "США "), EngineAction::None);
    }

    #[test]
    fn nearest_correction_is_off_by_default() {
        let mut engine = Engine::default_ru_en();
        assert!(!engine.autocorrect_nearest());
        // "Intl" is a plausible abbreviation, not a typo.
        assert_eq!(type_text(&mut engine, "Intl "), EngineAction::None);
    }

    #[test]
    fn password_like_tokens_are_not_switched() {
        for token in ["Passw0rd", "Xk9#mP", "s3cr3t", "qwerty123", "abc123"] {
            let mut engine = Engine::default_ru_en();
            for c in format!("{token} ").chars() {
                assert_eq!(engine.on_char(c), EngineAction::None, "{token} at {c:?}");
            }
        }
    }

    #[test]
    fn a_punctuation_key_does_not_block_a_conversion() {
        // `;` is `ж` on the Russian layout, so this is a plain word. The
        // bundled dictionary need not contain it; a learned word is enough
        // to show that the password heuristic is not what blocks it.
        let mut detector = Detector::default_ru_en();
        detector.learn_word("ru", "продолжай");
        let mut engine = Engine::new(default_pair(), RuleSet::default(), detector, "en");
        assert_eq!(
            type_text(&mut engine, "ghjljk;fq "),
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "ghjljk;fq ".into(),
                converted: "продолжай ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn a_plausible_prefix_is_not_switched_early() {
        let mut engine = Engine::default_ru_en();
        engine.set_early_switch(true);
        for c in "Intl".chars() {
            let action = engine.on_char(c);
            assert!(action.is_none(), "switched early at {c:?}: {action:?}");
        }
    }

    #[test]
    fn punctuation_word_switches_early_on_the_final_character() {
        // `ghjljk;fq` maps to `продолжай`. The final `q` is the point at
        // which the whole converted word becomes a known word; the switch
        // must not wait for Space or Enter.
        let detector = Detector::with_extra_words(std::iter::empty(), ["продолжай".to_string()]);
        let mut engine = Engine::new(default_pair(), RuleSet::default(), detector, "en");
        engine.set_early_switch(true);

        for c in "ghjljk;f".chars() {
            assert_eq!(
                engine.on_char(c),
                EngineAction::None,
                "switched before final q at {c:?}"
            );
        }

        assert_eq!(
            engine.on_char('q'),
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "ghjljk;fq".into(),
                converted: "продолжай".into(),
                early: true,
                cursor_from_end: None,
            }
        );
        assert_eq!(engine.active_layout(), "ru");
        assert_eq!(engine.buffer_len(), 0);
    }

    #[test]
    fn known_converted_word_switches_early_on_the_final_character() {
        let detector = Detector::with_extra_words(["global".to_string()], std::iter::empty());
        let mut engine = Engine::new(default_pair(), RuleSet::default(), detector, "ru");
        engine.set_early_switch(true);

        for c in "Пдщиф".chars() {
            assert_eq!(
                engine.on_char(c),
                EngineAction::None,
                "switched before the final letter at {c:?}"
            );
        }
        assert_eq!(
            engine.on_char('д'),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "Пдщифд".into(),
                converted: "Global".into(),
                early: true,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn a_hopeless_prefix_switches_before_the_word_ends() {
        let mut engine = Engine::default_ru_en();
        engine.set_early_switch(true);
        // "ghbdt" cannot be English; after conversion it is a Russian word.
        let mut action = EngineAction::None;
        for c in "ghbdt".chars() {
            action = engine.on_char(c);
            if !action.is_none() {
                break;
            }
        }
        assert!(
            matches!(
                &action,
                EngineAction::Switch { target_layout, early: true, .. } if target_layout == "ru"
            ),
            "expected an early switch, got {action:?}"
        );
    }

    #[test]
    fn a_single_character_never_switches() {
        for early in [false, true] {
            for c in "abcdefghijklmnopqrstuvwxyzабвгдеёжзийклмнопрстуфхцчшщъыьэюя".chars()
            {
                let mut engine = Engine::default_ru_en();
                engine.set_early_switch(early);
                assert!(
                    engine.on_char(c).is_none(),
                    "switched on {c:?} (early {early})"
                );
            }
        }
    }

    #[test]
    fn a_plausible_prefix_waits() {
        let mut engine = Engine::default_ru_en();
        engine.set_early_switch(true);
        for c in "hell".chars() {
            assert_eq!(engine.on_char(c), EngineAction::None);
        }
    }

    #[test]
    fn early_switch_waits_for_a_rule() {
        let mut engine = engine_with_rules(
            vec![Rule::new(
                "ghbdtn",
                MatchMode::Exact,
                RuleAction::DoNotConvert,
            )],
            "en",
        );
        engine.set_early_switch(true);
        for c in "ghbdtn".chars() {
            assert_eq!(
                engine.on_char(c),
                EngineAction::None,
                "rule was preempted at {c:?}"
            );
        }
        assert_eq!(engine.on_char(' '), EngineAction::None);
        assert_eq!(engine.active_layout(), "en");
    }

    #[test]
    fn early_switch_waits_for_a_snippet() {
        let mut engine = Engine::default_ru_en();
        engine.set_snippets(SnippetSet::new(vec![Snippet::new(
            "привет",
            "здравствуйте",
        )]));
        engine.set_early_switch(true);
        for c in "ghbdtn".chars() {
            assert_eq!(
                engine.on_char(c),
                EngineAction::None,
                "snippet was preempted at {c:?}"
            );
        }
        assert_eq!(
            engine.on_char(' '),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "ghbdtn ".into(),
                converted: "здравствуйте ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn early_switch_still_fires_with_unrelated_rules_and_snippets() {
        let mut engine = engine_with_rules(
            vec![Rule::new("внж", MatchMode::Exact, RuleAction::DoNotConvert)],
            "en",
        );
        engine.set_snippets(SnippetSet::new(vec![Snippet::new("пока", "до свидания")]));
        engine.set_early_switch(true);
        let mut early = None;
        for c in "ghbdt".chars() {
            if let EngineAction::Switch {
                target_layout,
                early: true,
                ..
            } = engine.on_char(c)
            {
                early = Some(target_layout);
                break;
            }
        }
        assert_eq!(early.as_deref(), Some("ru"));
    }

    #[test]
    fn punctuation_is_preserved_in_replacement() {
        let mut engine = Engine::default_ru_en();
        let action = type_text(&mut engine, "ghbdtn, ");
        assert_eq!(
            action,
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "ghbdtn, ".into(),
                converted: "привет, ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn expands_a_snippet() {
        let mut engine = Engine::default_ru_en();
        engine.set_snippets(SnippetSet::new(vec![Snippet::new("дд", "добрый день")]));
        assert_eq!(
            type_text(&mut engine, "дд "),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "дд ".into(),
                converted: "добрый день ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn snippet_does_not_expand_on_space_when_trigger_is_hotkey() {
        let mut engine = Engine::default_ru_en();
        engine.set_snippets(SnippetSet::new(vec![Snippet::new("дд", "добрый день")]));
        engine.set_snippet_trigger(SnippetTrigger::Hotkey);
        assert_eq!(type_text(&mut engine, "дд "), EngineAction::None);
    }

    #[test]
    fn snippet_expands_on_enter_when_allowed() {
        let mut engine = Engine::default_ru_en();
        engine.set_snippets(SnippetSet::new(vec![Snippet::new("дд", "добрый день")]));
        engine.set_snippet_trigger(SnippetTrigger::Enter);
        engine.set_snippet_terminators(HashSet::from(['\n']));
        assert_eq!(
            type_text(&mut engine, "дд\n"),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "дд\n".into(),
                converted: "добрый день\n".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn a_held_enter_is_not_retyped_by_a_snippet() {
        let mut engine = Engine::default_ru_en();
        engine.set_snippets(SnippetSet::new(vec![Snippet::new("дд", "добрый день")]));
        engine.set_snippet_trigger(SnippetTrigger::Enter);
        engine.set_snippet_terminators(HashSet::from([' ', '\n']));
        // The backend parks Enter and forwards it after the expansion.
        engine.set_switch_terminators(HashSet::from([' ', '\n']));
        assert_eq!(
            type_text(&mut engine, "дд\n"),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "дд".into(),
                converted: "добрый день".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn snippet_ignores_enter_when_not_allowed() {
        let mut engine = Engine::default_ru_en();
        engine.set_snippets(SnippetSet::new(vec![Snippet::new("дд", "добрый день")]));
        engine.set_snippet_trigger(SnippetTrigger::Enter);
        engine.set_snippet_terminators(HashSet::from([' ']));
        assert_eq!(type_text(&mut engine, "дд\n"), EngineAction::None);
    }

    #[test]
    fn snippet_expansion_carries_the_cursor() {
        let mut engine = Engine::default_ru_en();
        engine.set_snippets(SnippetSet::new(vec![Snippet::new(
            "подп",
            "С уважением, |Отдел продаж",
        )]));
        let EngineAction::Switch {
            converted,
            cursor_from_end,
            ..
        } = type_text(&mut engine, "подп ")
        else {
            panic!("expected a switch");
        };
        assert_eq!(converted, "С уважением, Отдел продаж ");
        assert_eq!(cursor_from_end, Some("Отдел продаж ".chars().count()));
    }

    #[test]
    fn corrects_an_abbreviation_typed_in_the_wrong_layout() {
        let detector = Detector::with_extra_words(["usa".to_string()], std::iter::empty());
        let mut engine = Engine::new(default_pair(), RuleSet::default(), detector, "ru");
        match type_text(&mut engine, "ГЫФ ") {
            EngineAction::Switch {
                target_layout,
                converted,
                ..
            } => {
                assert_eq!(target_layout, "en");
                assert_eq!(converted, "USA ");
            }
            other => panic!("expected switch, got {other:?}"),
        }
    }

    #[test]
    fn a_known_abbreviation_is_not_corrected() {
        let detector = Detector::with_extra_words(std::iter::empty(), ["сша".to_string()]);
        let mut engine = Engine::new(default_pair(), RuleSet::default(), detector, "ru");
        assert_eq!(type_text(&mut engine, "США "), EngineAction::None);
    }

    #[test]
    fn autocorrects_a_typo_in_the_active_language() {
        let detector = Detector::with_extra_words(std::iter::empty(), ["звуки".to_string()]);
        let mut engine = Engine::new(default_pair(), RuleSet::default(), detector, "ru");
        engine.set_autocorrect_nearest(true);
        assert_eq!(
            type_text(&mut engine, "звукт "),
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "звукт ".into(),
                converted: "звуки ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn autocorrects_application_typo() {
        let mut engine = Engine::new(
            default_pair(),
            RuleSet::default(),
            Detector::default_ru_en(),
            "ru",
        );
        engine.set_autocorrect_nearest(true);
        assert_eq!(
            type_text(&mut engine, "прилдожения "),
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "прилдожения ".into(),
                converted: "приложения ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn autocorrect_can_be_disabled() {
        let detector = Detector::with_extra_words(std::iter::empty(), ["звуки".to_string()]);
        let mut engine = Engine::new(default_pair(), RuleSet::default(), detector, "ru");
        engine.set_autocorrect(false);
        assert_eq!(type_text(&mut engine, "звукт "), EngineAction::None);
    }

    #[test]
    fn expands_the_current_token_on_demand() {
        let mut engine = Engine::new(
            default_pair(),
            RuleSet::default(),
            Detector::default_ru_en(),
            "en",
        );
        engine.set_snippets(SnippetSet::new(vec![Snippet::new("btw", "by the way")]));
        assert_eq!(type_text(&mut engine, "btw"), EngineAction::None);
        match engine.expand_current() {
            EngineAction::Switch { converted, .. } => assert_eq!(converted, "by the way"),
            other => panic!("expected expansion, got {other:?}"),
        }
    }

    #[test]
    fn a_trailing_comma_stays_a_comma() {
        let mut engine = Engine::new(
            default_pair(),
            RuleSet::default(),
            Detector::default_ru_en(),
            "ru",
        );
        match type_text(&mut engine, "руддщ, ") {
            EngineAction::Switch { converted, .. } => assert_eq!(converted, "hello, "),
            other => panic!("expected switch, got {other:?}"),
        }
    }

    #[test]
    fn manual_conversion_maps_the_leading_slash_key() {
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        type_text(&mut engine, ".ьщв");
        assert_eq!(
            engine.convert_last(),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: ".ьщв".into(),
                converted: "/mod".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn automatic_conversion_maps_the_leading_slash_key() {
        let detector = Detector::with_extra_words(["mod".to_string()], std::iter::empty());
        let mut engine = Engine::new(default_pair(), RuleSet::default(), detector, "ru");
        assert_eq!(
            type_text(&mut engine, ".ьщв "),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: ".ьщв ".into(),
                converted: "/mod ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn leading_command_keys_convert_but_paired_quotes_stay_quotes() {
        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        type_text(&mut engine, ";РЩЬУ");
        assert_eq!(
            engine.convert_last(),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: ";РЩЬУ".into(),
                converted: "$HOME".into(),
                early: false,
                cursor_from_end: None,
            }
        );

        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        type_text(&mut engine, "\"руддщ\"");
        assert_eq!(
            engine.convert_last(),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "\"руддщ\"".into(),
                converted: "\"hello\"".into(),
                early: false,
                cursor_from_end: None,
            }
        );

        let mut engine = Engine::default_ru_en();
        engine.set_active_layout("ru");
        type_text(&mut engine, "\"гыук");
        assert_eq!(
            engine.convert_last(),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "\"гыук".into(),
                converted: "@user".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn surrounding_punctuation_converts_only_when_both_sides_are_punctuation() {
        let mut engine = engine_with_rules(
            vec![Rule::new("ltkf", MatchMode::Prefix, RuleAction::Convert)],
            "en",
        );
        for c in "ltkf".chars() {
            assert_eq!(engine.on_char(c), EngineAction::None);
        }
        assert_eq!(
            engine.on_char('&'),
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "ltkf&".into(),
                converted: "дела?".into(),
                early: false,
                cursor_from_end: None,
            }
        );

        let mut engine = engine_with_rules(
            vec![Rule::new("ghbdtn", MatchMode::Prefix, RuleAction::Convert)],
            "en",
        );
        assert_eq!(
            type_text(&mut engine, "ghbdtn, "),
            EngineAction::Switch {
                target_layout: "ru".into(),
                typed: "ghbdtn, ".into(),
                converted: "привет, ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
    }

    #[test]
    fn enter_and_tab_do_not_trigger_a_switch() {
        let mut engine = Engine::default_ru_en();
        assert_eq!(type_text(&mut engine, "ghbdtn\n"), EngineAction::None);
        assert_eq!(type_text(&mut engine, "ghbdtn\t"), EngineAction::None);
    }

    #[test]
    fn refuses_url() {
        let mut engine = Engine::default_ru_en();
        assert_eq!(
            type_text(&mut engine, "https://example.com "),
            EngineAction::None
        );
    }

    #[test]
    fn unknown_active_layout_falls_back_to_pair_start() {
        let engine = Engine::new(
            default_pair(),
            RuleSet::default(),
            Detector::default_ru_en(),
            "de",
        );
        assert_eq!(engine.active_layout(), "en");
    }

    #[test]
    fn fuzzed_input_never_panics_or_overflows() {
        let mut engine = Engine::new(
            default_pair(),
            RuleSet::default(),
            Detector::default_ru_en(),
            "en",
        );
        let pool: Vec<char> =
            "abcdefghijklmnopqrstuvwxyzабвгдеёжзийклмнопрстуфхцчшщъыьэюя ,.;:!?-_/@&0123456789"
                .chars()
                .collect();
        let mut seed: u64 = 0x5eed_1234;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize
        };
        for _ in 0..50_000 {
            if next() % 20 < 3 {
                engine.on_backspace();
            } else {
                let c = pool[next() % pool.len()];
                let _ = engine.on_char(c);
            }
            assert!(engine.buffer_len() <= crate::buffer::DEFAULT_MAX_TOKEN);
        }
    }

    #[test]
    fn fuzzed_conversion_never_panics() {
        let pair = default_pair();
        let pool: Vec<char> = "abcxyzабвгдеёжзий ,.;!?-_/&0123".chars().collect();
        let mut seed: u64 = 0xfeed_beef;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize
        };
        for _ in 0..5_000 {
            let len = next() % 64;
            let text: String = (0..len).map(|_| pool[next() % pool.len()]).collect();
            for from in ["en", "ru"] {
                for mode in [ConversionMode::Text, ConversionMode::Strict] {
                    let _ = pair.convert_from(&text, from, mode);
                }
            }
        }
    }

    #[test]
    fn the_layout_language_resolves_to_a_custom_id() {
        use crate::layout::{english_layout, russian_layout};

        let mut a = english_layout();
        a.id = "my-en".into();
        let mut b = russian_layout();
        b.id = "my-ru".into();
        let mut engine = Engine::new(
            LayoutPair::new(a, b),
            RuleSet::default(),
            Detector::default_ru_en(),
            "my-en",
        );
        assert!(engine.set_active_layout("ru"));
        assert_eq!(engine.active_layout(), "my-ru");
        assert!(engine.set_active_layout("my-en"));
        assert_eq!(engine.active_layout(), "my-en");
        assert!(!engine.set_active_layout("de"));
    }

    #[test]
    fn set_pair_replaces_the_active_layout_only_when_missing() {
        let mut engine = Engine::new(
            default_pair(),
            RuleSet::default(),
            Detector::default_ru_en(),
            "ru",
        );
        let mut custom = crate::layout::english_layout();
        custom.id = "de".into();
        custom.language = "de".into();
        let pair = LayoutPair::new(custom, crate::layout::english_layout());
        engine.set_pair(pair.clone());
        assert_eq!(engine.active_layout(), "de");
        engine.set_active_layout("en");
        engine.set_pair(pair);
        assert_eq!(engine.active_layout(), "en");
    }

    #[test]
    fn set_active_layout_rejects_unknown() {
        let mut engine = Engine::default_ru_en();
        assert!(!engine.set_active_layout("de"));
        assert_eq!(engine.active_layout(), "en");
    }

    #[test]
    fn cancel_context_drops_undo_and_buffer_but_keeps_layout() {
        let mut engine = Engine::default_ru_en();
        type_text(&mut engine, "ghbdtn ");
        assert!(engine.can_undo());
        type_text(&mut engine, "ltkf");
        engine.cancel_context();
        assert_eq!(engine.active_layout(), "ru");
        assert!(!engine.can_undo());
        assert_eq!(engine.buffer_len(), 0);
        assert_eq!(engine.convert_last(), EngineAction::None);

        // `cancel_token` intentionally keeps undo available for hotkeys.
        let mut engine = Engine::default_ru_en();
        type_text(&mut engine, "ghbdtn ");
        engine.cancel_token();
        assert!(engine.can_undo());
    }

    #[test]
    fn reset_and_undo_clear_token_shape_and_buffer() {
        let mut engine = Engine::default_ru_en();
        assert_eq!(type_text(&mut engine, "Passw0rd "), EngineAction::None);
        engine.reset();
        assert_eq!(engine.take_token_shape(), TokenShape::Neutral);

        let mut engine = Engine::default_ru_en();
        type_text(&mut engine, "ghbdtn ");
        assert!(engine.can_undo());
        // Simulate stale leftover state from before the switch.
        engine.token_shape = TokenShape::PasswordLike;
        for c in "ltkf".chars() {
            engine.buffer.push(c);
        }
        assert_eq!(
            engine.undo(),
            EngineAction::Switch {
                target_layout: "en".into(),
                typed: "привет ".into(),
                converted: "ghbdtn ".into(),
                early: false,
                cursor_from_end: None,
            }
        );
        assert_eq!(engine.take_token_shape(), TokenShape::Neutral);
        assert_eq!(engine.buffer_len(), 0);
        assert_eq!(engine.convert_last(), EngineAction::None);
    }

    #[test]
    fn abbreviation_never_switches_before_a_word_boundary() {
        // "РУ" is not an English prefix switch candidate, so only the
        // abbreviation rule could convert it. It must wait for the space.
        let detector = Detector::with_extra_words(["ru".to_string()], std::iter::empty());
        let mut engine = Engine::new(default_pair(), RuleSet::default(), detector, "ru");
        engine.set_early_switch(true);
        assert_eq!(engine.on_char('Р'), EngineAction::None);
        assert_eq!(engine.on_char('У'), EngineAction::None);
        assert_eq!(engine.active_layout(), "ru");
        match engine.on_char(' ') {
            EngineAction::Switch {
                target_layout,
                early,
                ..
            } => {
                assert_eq!(target_layout, "en");
                assert!(!early);
            }
            other => panic!("expected boundary abbreviation switch, got {other:?}"),
        }

        let detector = Detector::with_extra_words(["usa".to_string()], std::iter::empty());
        let mut engine = Engine::new(default_pair(), RuleSet::default(), detector, "ru");
        engine.set_early_switch(true);
        for c in "ГЫФ".chars() {
            assert_eq!(
                engine.on_char(c),
                EngineAction::None,
                "premature switch at {c}"
            );
        }
        match engine.on_char(' ') {
            EngineAction::Switch {
                target_layout,
                converted,
                early,
                ..
            } => {
                assert_eq!(target_layout, "en");
                assert_eq!(converted, "USA ");
                assert!(!early);
            }
            other => panic!("expected boundary abbreviation switch, got {other:?}"),
        }
    }

    #[test]
    fn non_held_snippet_terminator_is_not_dropped_on_word_switch() {
        let mut engine = Engine::default_ru_en();
        engine.set_snippet_trigger(SnippetTrigger::Enter);
        engine.set_snippet_terminators(HashSet::from(['\n']));
        // switch_terminators stays {' '}: the backend does not hold Enter.
        assert_eq!(type_text(&mut engine, "ghbdtn\n"), EngineAction::None);
        assert_eq!(type_text(&mut engine, "ghbdtn\t"), EngineAction::None);

        // A matching snippet still expands and retypes Enter safely.
        engine.set_snippets(SnippetSet::new(vec![Snippet::new("ghbdtn", "test")]));
        assert!(matches!(
            type_text(&mut engine, "ghbdtn\n"),
            EngineAction::Switch { .. }
        ));
    }

    #[test]
    fn manual_convert_after_overflow_backspace_matches_the_field() {
        let mut engine = Engine::default_ru_en();
        for _ in 0..70 {
            engine.on_char('l');
        }
        for _ in 0..5 {
            engine.on_backspace();
        }
        // 65 characters remain in the field (1 still unrepresented excess).
        assert_eq!(engine.convert_last(), EngineAction::None);
        engine.on_backspace();
        // Now 64 remain and all are represented by `raw`.
        match engine.convert_last() {
            EngineAction::Switch { typed, .. } => assert_eq!(typed, "l".repeat(64)),
            other => panic!("expected conversion of exact 64-char token, got {other:?}"),
        }
    }
}
