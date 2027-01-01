//! Cross-platform configuration for Retype.
//!
//! Format: one `key = value` per line, `#` comments. Unknown keys are errors
//! so a typo never silently disables a setting.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use retype_agent::{ExclusionEntry, ExclusionKind};
use retype_core::{MatchMode, RuleAction};

pub use retype_core::snippets::SnippetTrigger;

pub mod dictionaries;
pub mod layouts;
pub mod suggestions;
pub mod words;
use retype_platform::{HotkeyChord, InjectionMode, LayoutSwitchShortcut, Modifier, PasteShortcut};

/// Current settings schema version, written as `version = N`.
pub const SCHEMA_VERSION: u32 = 1;

/// Per-event sound choices.
///
/// Values are `off`, `beep` (the system bell), a bundled sound name
/// (`click`, `tick`, `chime`, `pop`), `system:<theme>/<name>` for an
/// installed sound theme, or a path to a sound file. An event that was never
/// set uses its default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SoundSettings {
    events: Vec<(String, String)>,
}

impl SoundSettings {
    /// Events the interface knows, in display order.
    pub const EVENTS: &'static [&'static str] = &[
        "switch",
        "cancelled",
        "to-ru",
        "to-en",
        "typo",
        "selection",
        "keypress",
    ];

    /// Chosen sound for an event id (`off`, `click`, `beep`, or a WAV path).
    pub fn get(&self, event: &str) -> String {
        self.events
            .iter()
            .find(|(name, _)| name == event)
            .map(|(_, value)| value.clone())
            .unwrap_or_else(|| default_sound(event).to_string())
    }

    /// Explicitly configured entries, in the order they were set.
    pub fn entries(&self) -> impl Iterator<Item = (&str, &str)> {
        self.events
            .iter()
            .map(|(event, value)| (event.as_str(), value.as_str()))
    }

    /// Set one event; an unknown event or an empty value is an error.
    pub fn set(&mut self, event: &str, value: &str) -> Result<(), ConfigError> {
        if !Self::EVENTS.contains(&event) {
            return Err(ConfigError::at(0, format!("unknown sound event `{event}`")));
        }
        if value.contains(['\n', '\r']) {
            return Err(ConfigError::at(
                0,
                format!("sound for `{event}` cannot contain a line break"),
            ));
        }
        let value = value.trim();
        if value.is_empty() {
            return Err(ConfigError::at(0, format!("empty sound for `{event}`")));
        }
        match self.events.iter_mut().find(|(name, _)| name == event) {
            Some(entry) => entry.1 = value.to_string(),
            None => self.events.push((event.to_string(), value.to_string())),
        }
        Ok(())
    }
}

/// Default sound for an event: the switch tick, silence for the rest.
fn default_sound(event: &str) -> &'static str {
    if event == "switch" {
        "click"
    } else {
        "off"
    }
}

/// Language of the user interface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiLanguage {
    /// English.
    #[default]
    En,
    /// Russian.
    Ru,
}

impl UiLanguage {
    /// `en` or `ru`.
    pub fn as_str(self) -> &'static str {
        match self {
            UiLanguage::En => "en",
            UiLanguage::Ru => "ru",
        }
    }
}

impl std::str::FromStr for UiLanguage {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_lowercase().as_str() {
            "en" | "english" => Ok(UiLanguage::En),
            "ru" | "russian" => Ok(UiLanguage::Ru),
            other => Err(format!("unknown UI language `{other}`; expected en or ru")),
        }
    }
}

/// One configured text-expansion snippet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetEntry {
    /// Text that is expanded.
    pub trigger: String,
    /// Expansion; `|` marks the caret position.
    pub replacement: String,
    /// Whether the snippet fires.
    pub enabled: bool,
}

/// One persisted user conversion rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleEntry {
    /// Text the rule matches.
    pub pattern: String,
    /// How the pattern is matched (exact, prefix, contains).
    pub mode: MatchMode,
    /// Convert or leave the token alone.
    pub action: RuleAction,
    /// Whether letter case matters.
    pub case_sensitive: bool,
    /// Higher priorities are evaluated first.
    pub priority: i32,
    /// Whether the rule applies.
    pub enabled: bool,
}

/// Runtime configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// Switch the layout automatically when a word looks wrong.
    pub auto_switch: bool,
    /// Never touch excluded applications, even for hotkeys.
    pub hard_exclusions: bool,
    /// Chord used to paste staged text.
    pub paste_shortcut: PasteShortcut,
    /// How converted text is delivered.
    pub injection: InjectionMode,
    /// Shortcut that switches the layout on this desktop.
    pub layout_switch: LayoutSwitchShortcut,
    /// Repair doubled capitals and Caps Lock accidents.
    pub autocorrect_caps: bool,
    /// Switch all-caps abbreviations typed in the other layout.
    pub autocorrect_abbreviations: bool,
    /// Replace words with their single nearest dictionary word.
    pub autocorrect_nearest: bool,
    /// Master sound toggle.
    pub sound: bool,
    /// Sound choices per feedback event.
    pub sounds: SoundSettings,
    /// Paste when the target layout cannot type the converted text.
    pub unreachable_paste: bool,
    /// Left/right Shift tapped alone selects the layout.
    pub shift_switch: bool,
    /// Tap Alt alone converts the pending word or undoes the last switch.
    pub alt_tap_undo: bool,
    /// Pressing an arrow key right after an automatic switch reverts it.
    pub arrow_undo: bool,
    /// Switch the layout before the word ends when the prefix is hopeless.
    ///
    /// Opt-in: the replacement runs while the key that triggered it is still
    /// held, and a backend can lose the injected key in that window.
    pub early_switch: bool,
    /// Switch the layout to the converted selection's language.
    pub selection_layout: bool,
    /// Suppress hotkey actions while automatic switching is off.
    pub ignore_hotkeys_paused: bool,
    /// Check for updates (off: no network activity).
    pub update_check: bool,
    /// Where the signed update manifest lives.
    pub update_url: String,
    /// Hex Ed25519 public key that must sign the manifest.
    pub update_key: String,
    /// URL template used by the search-selection hotkey.
    pub search_url: String,
    /// Show the tray and floating layout indicators.
    pub indicator: bool,
    /// Keep the floating indicator at full brightness while auto-switch is off.
    pub indicator_bright: bool,
    /// Draw country flags instead of the layout text in the floating indicator.
    pub indicator_flags: bool,
    /// Floating indicator position.
    pub indicator_x: i16,
    /// Floating indicator Y position.
    pub indicator_y: i16,
    /// Keep the floating indicator above other windows.
    pub indicator_pinned: bool,
    /// Optional floating X11 layout indicator.
    pub floating_indicator: bool,
    /// Correct typos and snippets automatically.
    pub autocorrect: bool,
    /// Optional custom English dictionary (.dic or plain word list).
    pub dictionary_en: Option<String>,
    /// Extra transliteration table for English to Russian.
    pub translit_en: Option<String>,
    /// Extra transliteration table for Russian to English.
    pub translit_ru: Option<String>,
    /// Optional custom Russian dictionary (.dic or plain word list).
    pub dictionary_ru: Option<String>,
    /// Extra per-language dictionary paths (`dictionary-<lang>`).
    pub dictionary_extra: Vec<(String, String)>,
    /// Layout ids used as the conversion pair.
    pub layout_a: String,
    /// Second layout of the conversion pair.
    pub layout_b: String,
    /// Restore the last layout used in each running application.
    pub per_app_layout: bool,
    /// Configured text expansions.
    pub snippets: Vec<SnippetEntry>,
    /// Key that expands a snippet at a word boundary.
    pub snippet_trigger: SnippetTrigger,
    /// Applications that are left alone.
    pub exclusions: Vec<ExclusionEntry>,
    /// Opt-in clipboard history.
    pub clipboard_history: bool,
    /// Maximum clipboard entries kept.
    pub clipboard_capacity: usize,
    /// Maximum characters per clipboard entry.
    pub clipboard_max_entry: usize,
    /// Keep the clipboard history on disk instead of memory only.
    pub clipboard_persist: bool,
    /// Show the converted clipboard text in a window.
    pub clipboard_result: bool,
    /// Opt-in typing diary.
    pub diary: bool,
    /// Also record copied text in the diary.
    pub diary_clipboard: bool,
    /// Record in excluded applications too.
    pub diary_in_excluded: bool,
    /// Words needed before a diary line is recorded.
    pub diary_min_words: usize,
    /// Delete diary records older than this many days; 0 disables it.
    pub diary_retention_days: u32,
    /// Do not record diary lines that look like a password.
    pub diary_skip_passwords: bool,
    /// Offer a rule after the same switch is undone repeatedly.
    pub learn_suggestions: bool,
    /// Offer words typed repeatedly for the user's dictionary.
    pub learn_words: bool,
    /// Undos before the suggestion is offered.
    pub learn_threshold: usize,
    /// Tokens that are never switched.
    pub no_switch: Vec<String>,
    /// User-defined conversion rules.
    pub rules: Vec<RuleEntry>,
    /// Global hotkeys by action id; `None` disables the action.
    pub hotkeys: Vec<(String, Option<HotkeyChord>)>,
    /// Modifier that switches the layout when tapped alone.
    pub short_press_switch: Option<Modifier>,
    /// Longest tap that still counts as a short press.
    pub short_press_ms: u64,
    /// Language of the user interface.
    pub ui_language: UiLanguage,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            auto_switch: true,
            autocorrect_caps: true,
            autocorrect_abbreviations: true,
            autocorrect_nearest: false,
            hard_exclusions: false,
            paste_shortcut: PasteShortcut::CtrlV,
            injection: InjectionMode::LayoutSwitch,
            layout_switch: LayoutSwitchShortcut::SuperSpace,
            sound: true,
            sounds: SoundSettings::default(),
            unreachable_paste: false,
            shift_switch: true,
            alt_tap_undo: true,
            // On X11 the arrow key races with the replacement injection, so the
            // feature is opt-in until the platform can suppress or serialize
            // the original arrow event. It is safe on Wayland/evdev backends.
            arrow_undo: false,
            // Switch as soon as the word is complete instead of waiting for
            // Space, so a word typed right before Enter/Send still converts.
            early_switch: true,
            selection_layout: true,
            ignore_hotkeys_paused: false,
            update_check: false,
            update_url: String::new(),
            update_key: String::new(),
            search_url: "https://duckduckgo.com/?q={query}".to_string(),
            indicator: true,
            indicator_bright: false,
            indicator_flags: false,
            indicator_x: 20,
            indicator_y: 20,
            indicator_pinned: false,
            floating_indicator: false,
            autocorrect: true,
            dictionary_en: None,
            translit_en: None,
            translit_ru: None,
            dictionary_ru: None,
            dictionary_extra: Vec::new(),
            layout_a: "en".to_string(),
            layout_b: "ru".to_string(),
            per_app_layout: false,
            snippets: Vec::new(),
            snippet_trigger: SnippetTrigger::Space,
            exclusions: Vec::new(),
            clipboard_history: false,
            clipboard_capacity: 30,
            clipboard_max_entry: 100_000,
            clipboard_persist: false,
            clipboard_result: false,
            diary: false,
            diary_clipboard: false,
            diary_in_excluded: false,
            diary_min_words: 2,
            diary_retention_days: 0,
            diary_skip_passwords: true,
            learn_suggestions: true,
            learn_words: false,
            learn_threshold: 3,
            no_switch: Vec::new(),
            rules: Vec::new(),
            hotkeys: default_hotkeys(),
            short_press_switch: None,
            short_press_ms: 250,
            ui_language: UiLanguage::En,
        }
    }
}

/// The built-in hotkeys: every action is listed but disabled.
///
/// Nothing is bound globally by default. A global chord is taken away from
/// every application, so the user opts in to each action explicitly.
const HOTKEY_ACTIONS: &[&str] = &[
    "toggle-auto-switch",
    "undo-conversion",
    "transliterate-selection",
    "case-selection",
    "number-selection",
    "save-selection",
    "expand-snippet",
    "paste-plain",
    "open-settings",
    "convert-clipboard",
    "clipboard-history",
    "open-diary",
    "search-selection",
    "open-search",
    "convert-selection",
    "convert-last-word",
];

pub fn default_hotkeys() -> Vec<(String, Option<HotkeyChord>)> {
    HOTKEY_ACTIONS
        .iter()
        .map(|action| (action.to_string(), None))
        .collect()
}

impl Config {
    /// Hotkey chords used by more than one action, as `(chord, first, second)`.
    ///
    /// Both actions are grabbed, so only the first one ever fires.
    pub fn hotkey_collisions(&self) -> Vec<(String, String, String)> {
        let mut collisions = Vec::new();
        let mut seen: Vec<(&retype_platform::HotkeyChord, &str)> = Vec::new();
        for (id, chord) in &self.hotkeys {
            let Some(chord) = chord else {
                continue;
            };
            match seen.iter().find(|(known, _)| *known == chord) {
                Some((_, first)) => {
                    collisions.push((chord.to_string(), first.to_string(), id.clone()))
                }
                None => seen.push((chord, id)),
            }
        }
        collisions
    }
}

/// A configuration error. `line` is `None` for I/O errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    /// Line of the configuration file, when the error is about its content.
    pub line: Option<usize>,
    /// What went wrong.
    pub message: String,
}

impl ConfigError {
    fn at(line: usize, message: impl Into<String>) -> Self {
        Self {
            line: Some(line),
            message: message.into(),
        }
    }

    fn io(message: impl Into<String>) -> Self {
        Self {
            line: None,
            message: message.into(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "config line {line}: {}", self.message),
            None => write!(f, "config: {}", self.message),
        }
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    /// Dictionary path configured for a language tag.
    pub fn dictionary_for(&self, language: &str) -> Option<&str> {
        if let Some((_, path)) = self.dictionary_extra.iter().find(|(l, _)| l == language) {
            return Some(path.as_str());
        }
        match language {
            "en" => self.dictionary_en.as_deref(),
            "ru" => self.dictionary_ru.as_deref(),
            _ => None,
        }
    }

    /// Parse the configuration file format, rejecting invalid values.
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        // Windows editors may add a UTF-8 BOM; it is not part of the first key.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut config = Self::default();
        for (index, raw) in text.lines().enumerate() {
            let line_no = index + 1;
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                return Err(ConfigError::at(line_no, "expected `key = value`"));
            };
            config.apply(line_no, key.trim(), value.trim())?;
        }
        Ok(config)
    }

    /// Apply one `key = value` setting.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), ConfigError> {
        // The file format is one setting per line with no escaping, so a line
        // break in the value would silently split it into a broken config.
        if value.contains(['\n', '\r']) {
            return Err(ConfigError::at(
                0,
                "a setting value cannot contain a line break",
            ));
        }
        self.apply(0, key.trim(), value.trim())
    }

    fn apply(&mut self, line: usize, key: &str, value: &str) -> Result<(), ConfigError> {
        match key {
            "version" => {
                let version: u32 = value.parse().map_err(|_| {
                    ConfigError::at(line, format!("expected a number, got `{value}`"))
                })?;
                if version > SCHEMA_VERSION {
                    return Err(ConfigError::at(
                        line,
                        format!(
                            "settings were written by a newer Retype \
                             (schema {version}, this build supports {SCHEMA_VERSION})"
                        ),
                    ));
                }
                // Older schemas need no conversion yet: keys that did not
                // exist then fall back to the documented defaults.
            }
            "auto-switch" => self.auto_switch = parse_bool(line, value)?,
            "hard-exclusions" => self.hard_exclusions = parse_bool(line, value)?,
            "sound" => self.sound = parse_bool(line, value)?,
            "unreachable-paste" => self.unreachable_paste = parse_bool(line, value)?,
            "shift-switch" => self.shift_switch = parse_bool(line, value)?,
            "alt-tap-undo" => self.alt_tap_undo = parse_bool(line, value)?,
            "arrow-undo" => self.arrow_undo = parse_bool(line, value)?,
            "early-switch" => self.early_switch = parse_bool(line, value)?,
            "selection-layout" => self.selection_layout = parse_bool(line, value)?,
            "ignore-hotkeys-paused" => self.ignore_hotkeys_paused = parse_bool(line, value)?,
            "update-check" => self.update_check = parse_bool(line, value)?,
            "update-url" => self.update_url = value.trim().to_string(),
            "update-key" => self.update_key = value.trim().to_string(),
            "search-url" => self.search_url = value.trim().to_string(),
            key if key.starts_with("sound-") => {
                self.sounds
                    .set(&key["sound-".len()..], value)
                    .map_err(|error| ConfigError::at(line, error.message))?;
            }
            "indicator" => self.indicator = parse_bool(line, value)?,
            "indicator-bright" => self.indicator_bright = parse_bool(line, value)?,
            "indicator-flags" => self.indicator_flags = parse_bool(line, value)?,
            "indicator-x" => self.indicator_x = parse_i16(line, value)?,
            "indicator-y" => self.indicator_y = parse_i16(line, value)?,
            "indicator-pinned" => self.indicator_pinned = parse_bool(line, value)?,
            "floating-indicator" => self.floating_indicator = parse_bool(line, value)?,
            "autocorrect" => self.autocorrect = parse_bool(line, value)?,
            "autocorrect-caps" => self.autocorrect_caps = parse_bool(line, value)?,
            "autocorrect-abbreviations" => {
                self.autocorrect_abbreviations = parse_bool(line, value)?;
            }
            "autocorrect-nearest" => self.autocorrect_nearest = parse_bool(line, value)?,
            "dictionary-en" => self.dictionary_en = parse_optional_path(value),
            "translit-en" => self.translit_en = parse_optional_path(value),
            "translit-ru" => self.translit_ru = parse_optional_path(value),
            "dictionary-ru" => self.dictionary_ru = parse_optional_path(value),
            key if key.starts_with("dictionary-") => {
                let lang = &key["dictionary-".len()..];
                parse_language_tag(line, lang)?;
                if let Some(path) = parse_optional_path(value) {
                    if let Some(entry) = self.dictionary_extra.iter_mut().find(|(l, _)| l == lang) {
                        entry.1 = path;
                    } else {
                        self.dictionary_extra.push((lang.to_string(), path));
                    }
                } else {
                    self.dictionary_extra.retain(|(l, _)| l != lang);
                }
            }
            "layout-a" => self.layout_a = parse_layout_id(line, value)?,
            "layout-b" => self.layout_b = parse_layout_id(line, value)?,
            "per-app-layout" => self.per_app_layout = parse_bool(line, value)?,
            "clipboard-history" => self.clipboard_history = parse_bool(line, value)?,
            "clipboard-capacity" => self.clipboard_capacity = parse_usize(line, value)?,
            "clipboard-max-entry" => self.clipboard_max_entry = parse_usize(line, value)?,
            "clipboard-persist" => self.clipboard_persist = parse_bool(line, value)?,
            "clipboard-result" => self.clipboard_result = parse_bool(line, value)?,
            "diary" => self.diary = parse_bool(line, value)?,
            "diary-clipboard" => self.diary_clipboard = parse_bool(line, value)?,
            "diary-in-excluded" => self.diary_in_excluded = parse_bool(line, value)?,
            "diary-min-words" => self.diary_min_words = parse_usize(line, value)?,
            "diary-retention-days" => self.diary_retention_days = parse_u32(line, value)?,
            "diary-skip-passwords" => self.diary_skip_passwords = parse_bool(line, value)?,
            "learn-suggestions" => self.learn_suggestions = parse_bool(line, value)?,
            "learn-words" => self.learn_words = parse_bool(line, value)?,
            "learn-threshold" => self.learn_threshold = parse_usize(line, value)?,
            "no-switch" => {
                if value.is_empty() {
                    return Err(ConfigError::at(line, "empty no-switch token"));
                }
                if !self.no_switch.iter().any(|word| word == value) {
                    self.no_switch.push(value.to_string());
                }
            }
            "rule" | "rule-off" => {
                let rule = parse_rule(line, value, key == "rule")?;
                if !self.rules.iter().any(|existing| existing == &rule) {
                    self.rules.push(rule);
                }
            }
            "short-press-switch" => {
                self.short_press_switch = parse_modifier(line, value)?;
            }
            "ui-language" => {
                self.ui_language = value
                    .parse()
                    .map_err(|error| ConfigError::at(line, error))?;
            }
            "short-press-ms" => {
                self.short_press_ms = value.parse().map_err(|_| {
                    ConfigError::at(line, format!("expected a number, got `{value}`"))
                })?;
            }
            key if key.starts_with("hotkey-") => {
                let action = &key["hotkey-".len()..];
                if action.is_empty() {
                    return Err(ConfigError::at(line, "empty hotkey action"));
                }
                if !HOTKEY_ACTIONS.contains(&action) {
                    return Err(ConfigError::at(
                        line,
                        format!("unknown hotkey action `{action}`"),
                    ));
                }
                let chord = if value.is_empty() || value.eq_ignore_ascii_case("none") {
                    None
                } else {
                    Some(
                        value
                            .parse()
                            .map_err(|error| ConfigError::at(line, error))?,
                    )
                };
                match self.hotkeys.iter_mut().find(|(id, _)| id == action) {
                    Some(entry) => entry.1 = chord,
                    None => self.hotkeys.push((action.to_string(), chord)),
                }
            }
            "paste-shortcut" => {
                self.paste_shortcut = value
                    .parse()
                    .map_err(|error| ConfigError::at(line, error))?;
            }
            "injection" => {
                self.injection = value
                    .parse()
                    .map_err(|error| ConfigError::at(line, error))?;
            }
            "layout-switch" => {
                self.layout_switch = value
                    .parse()
                    .map_err(|error| ConfigError::at(line, error))?;
            }
            "snippet-trigger" => {
                self.snippet_trigger = value
                    .parse()
                    .map_err(|error| ConfigError::at(line, error))?;
            }
            "snippet" | "snippet-off" => {
                let (trigger, replacement) = value
                    .split_once("=>")
                    .ok_or_else(|| ConfigError::at(line, "expected `trigger => replacement`"))?;
                let trigger = trigger.trim();
                let replacement = replacement.trim();
                if trigger.is_empty() || replacement.is_empty() {
                    return Err(ConfigError::at(
                        line,
                        "empty snippet trigger or replacement",
                    ));
                }
                self.snippets.push(SnippetEntry {
                    trigger: trigger.to_string(),
                    replacement: replacement.to_string(),
                    enabled: key == "snippet",
                });
            }
            "exclude-exe" | "exclude-exe-off" => self.exclusions.push(entry(
                line,
                value,
                ExclusionKind::Executable,
                key == "exclude-exe",
            )?),
            "exclude-title" | "exclude-title-off" => self.exclusions.push(entry(
                line,
                value,
                ExclusionKind::Title,
                key == "exclude-title",
            )?),
            "exclude-folder" | "exclude-folder-off" => self.exclusions.push(entry(
                line,
                value,
                ExclusionKind::Folder,
                key == "exclude-folder",
            )?),
            other => {
                return Err(ConfigError::at(line, format!("unknown key `{other}`")));
            }
        }
        Ok(())
    }

    /// Value of a scalar setting, if known.
    pub fn get(&self, key: &str) -> Option<String> {
        match key {
            "auto-switch" => Some(self.auto_switch.to_string()),
            "hard-exclusions" => Some(self.hard_exclusions.to_string()),
            "sound" => Some(self.sound.to_string()),
            "unreachable-paste" => Some(self.unreachable_paste.to_string()),
            "shift-switch" => Some(self.shift_switch.to_string()),
            "alt-tap-undo" => Some(self.alt_tap_undo.to_string()),
            "arrow-undo" => Some(self.arrow_undo.to_string()),
            "early-switch" => Some(self.early_switch.to_string()),
            "selection-layout" => Some(self.selection_layout.to_string()),
            "ignore-hotkeys-paused" => Some(self.ignore_hotkeys_paused.to_string()),
            "update-check" => Some(self.update_check.to_string()),
            "update-url" => Some(self.update_url.clone()),
            "update-key" => Some(self.update_key.clone()),
            "search-url" => Some(self.search_url.clone()),
            key if key.starts_with("sound-") => Some(self.sounds.get(&key["sound-".len()..])),
            "indicator" => Some(self.indicator.to_string()),
            "indicator-bright" => Some(self.indicator_bright.to_string()),
            "indicator-flags" => Some(self.indicator_flags.to_string()),
            "indicator-x" => Some(self.indicator_x.to_string()),
            "indicator-y" => Some(self.indicator_y.to_string()),
            "indicator-pinned" => Some(self.indicator_pinned.to_string()),
            "floating-indicator" => Some(self.floating_indicator.to_string()),
            "autocorrect" => Some(self.autocorrect.to_string()),
            "autocorrect-caps" => Some(self.autocorrect_caps.to_string()),
            "autocorrect-abbreviations" => Some(self.autocorrect_abbreviations.to_string()),
            "autocorrect-nearest" => Some(self.autocorrect_nearest.to_string()),
            "dictionary-en" => self.dictionary_en.clone(),
            "translit-en" => self.translit_en.clone(),
            "translit-ru" => self.translit_ru.clone(),
            "dictionary-ru" => self.dictionary_ru.clone(),
            key if key.starts_with("dictionary-") => {
                let lang = &key["dictionary-".len()..];
                self.dictionary_extra
                    .iter()
                    .find(|(l, _)| l == lang)
                    .map(|(_, path)| path.clone())
            }
            "layout-a" => Some(self.layout_a.clone()),
            "layout-b" => Some(self.layout_b.clone()),
            "per-app-layout" => Some(self.per_app_layout.to_string()),
            "snippet-trigger" => Some(self.snippet_trigger.to_string()),
            "clipboard-history" => Some(self.clipboard_history.to_string()),
            "clipboard-capacity" => Some(self.clipboard_capacity.to_string()),
            "clipboard-max-entry" => Some(self.clipboard_max_entry.to_string()),
            "clipboard-persist" => Some(self.clipboard_persist.to_string()),
            "clipboard-result" => Some(self.clipboard_result.to_string()),
            "diary" => Some(self.diary.to_string()),
            "diary-clipboard" => Some(self.diary_clipboard.to_string()),
            "diary-in-excluded" => Some(self.diary_in_excluded.to_string()),
            "diary-min-words" => Some(self.diary_min_words.to_string()),
            "diary-retention-days" => Some(self.diary_retention_days.to_string()),
            "diary-skip-passwords" => Some(self.diary_skip_passwords.to_string()),
            "learn-suggestions" => Some(self.learn_suggestions.to_string()),
            "learn-words" => Some(self.learn_words.to_string()),
            "learn-threshold" => Some(self.learn_threshold.to_string()),
            "short-press-switch" => Some(
                self.short_press_switch
                    .map_or_else(|| "none".to_string(), modifier_name),
            ),
            "short-press-ms" => Some(self.short_press_ms.to_string()),
            "ui-language" => Some(self.ui_language.as_str().to_string()),
            key if key.starts_with("hotkey-") => self
                .hotkeys
                .iter()
                .find(|(action, _)| action == &key["hotkey-".len()..])
                .map(|(_, chord)| {
                    chord.map_or_else(|| "none".to_string(), |chord| chord.to_string())
                }),
            "paste-shortcut" => Some(self.paste_shortcut.as_str().to_string()),
            "injection" => Some(self.injection.as_str().to_string()),
            "layout-switch" => Some(self.layout_switch.as_str().to_string()),
            "version" => Some(SCHEMA_VERSION.to_string()),
            _ => None,
        }
    }

    /// Serialize to the configuration format.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("version = {SCHEMA_VERSION}\n"));
        out.push_str(&format!("auto-switch = {}\n", self.auto_switch));
        out.push_str(&format!("hard-exclusions = {}\n", self.hard_exclusions));
        out.push_str(&format!("sound = {}\n", self.sound));
        out.push_str(&format!("unreachable-paste = {}\n", self.unreachable_paste));
        out.push_str(&format!("shift-switch = {}\n", self.shift_switch));
        out.push_str(&format!("alt-tap-undo = {}\n", self.alt_tap_undo));
        out.push_str(&format!("selection-layout = {}\n", self.selection_layout));
        out.push_str(&format!(
            "ignore-hotkeys-paused = {}\n",
            self.ignore_hotkeys_paused
        ));
        out.push_str(&format!("arrow-undo = {}\n", self.arrow_undo));
        out.push_str(&format!("early-switch = {}\n", self.early_switch));
        out.push_str(&format!("update-check = {}\n", self.update_check));
        out.push_str(&format!("update-url = {}\n", self.update_url));
        out.push_str(&format!("update-key = {}\n", self.update_key));
        out.push_str(&format!("search-url = {}\n", self.search_url));
        for (event, value) in self.sounds.entries() {
            out.push_str(&format!("sound-{event} = {value}\n"));
        }
        out.push_str(&format!("indicator = {}\n", self.indicator));
        out.push_str(&format!("indicator-bright = {}\n", self.indicator_bright));
        out.push_str(&format!("indicator-flags = {}\n", self.indicator_flags));
        out.push_str(&format!("indicator-x = {}\n", self.indicator_x));
        out.push_str(&format!("indicator-y = {}\n", self.indicator_y));
        out.push_str(&format!("indicator-pinned = {}\n", self.indicator_pinned));
        out.push_str(&format!(
            "floating-indicator = {}\n",
            self.floating_indicator
        ));
        out.push_str(&format!("autocorrect = {}\n", self.autocorrect));
        out.push_str(&format!("autocorrect-caps = {}\n", self.autocorrect_caps));
        out.push_str(&format!(
            "autocorrect-abbreviations = {}\n",
            self.autocorrect_abbreviations
        ));
        out.push_str(&format!(
            "autocorrect-nearest = {}\n",
            self.autocorrect_nearest
        ));
        if let Some(path) = &self.dictionary_en {
            out.push_str(&format!("dictionary-en = {path}\n"));
        }
        if let Some(path) = &self.translit_en {
            out.push_str(&format!("translit-en = {path}\n"));
        }
        if let Some(path) = &self.translit_ru {
            out.push_str(&format!("translit-ru = {path}\n"));
        }
        if let Some(path) = &self.dictionary_ru {
            out.push_str(&format!("dictionary-ru = {path}\n"));
        }
        for (lang, path) in &self.dictionary_extra {
            out.push_str(&format!("dictionary-{lang} = {path}\n"));
        }
        out.push_str(&format!("layout-a = {}\n", self.layout_a));
        out.push_str(&format!("layout-b = {}\n", self.layout_b));
        out.push_str(&format!("per-app-layout = {}\n", self.per_app_layout));
        out.push_str(&format!("clipboard-history = {}\n", self.clipboard_history));
        out.push_str(&format!(
            "clipboard-capacity = {}\n",
            self.clipboard_capacity
        ));
        out.push_str(&format!(
            "clipboard-max-entry = {}\n",
            self.clipboard_max_entry
        ));
        out.push_str(&format!("clipboard-persist = {}\n", self.clipboard_persist));
        out.push_str(&format!("clipboard-result = {}\n", self.clipboard_result));
        out.push_str(&format!("diary = {}\n", self.diary));
        out.push_str(&format!("diary-clipboard = {}\n", self.diary_clipboard));
        out.push_str(&format!("diary-in-excluded = {}\n", self.diary_in_excluded));
        out.push_str(&format!("diary-min-words = {}\n", self.diary_min_words));
        out.push_str(&format!(
            "diary-retention-days = {}\n",
            self.diary_retention_days
        ));
        out.push_str(&format!(
            "diary-skip-passwords = {}\n",
            self.diary_skip_passwords
        ));
        out.push_str(&format!("learn-suggestions = {}\n", self.learn_suggestions));
        out.push_str(&format!("learn-words = {}\n", self.learn_words));
        out.push_str(&format!("learn-threshold = {}\n", self.learn_threshold));
        for word in &self.no_switch {
            out.push_str(&format!("no-switch = {word}\n"));
        }
        for rule in &self.rules {
            let key = if rule.enabled { "rule" } else { "rule-off" };
            let mode = match rule.mode {
                MatchMode::Exact => "exact",
                MatchMode::Prefix => "prefix",
                MatchMode::Contains => "contains",
            };
            let action = match rule.action {
                RuleAction::Convert => "convert",
                RuleAction::DoNotConvert => "deny",
            };
            let case = if rule.case_sensitive {
                "sensitive"
            } else {
                "insensitive"
            };
            out.push_str(&format!(
                "{key} = {} => {action}, {mode}, {case}, priority={}\n",
                rule.pattern, rule.priority
            ));
        }
        for (action, chord) in &self.hotkeys {
            if !HOTKEY_ACTIONS.contains(&action.as_str()) {
                continue;
            }
            let value = chord.map_or_else(|| "none".to_string(), |chord| chord.to_string());
            out.push_str(&format!("hotkey-{action} = {value}\n"));
        }
        out.push_str(&format!(
            "short-press-switch = {}\n",
            self.short_press_switch
                .map_or_else(|| "none".to_string(), modifier_name)
        ));
        out.push_str(&format!("short-press-ms = {}\n", self.short_press_ms));
        out.push_str(&format!("ui-language = {}\n", self.ui_language.as_str()));
        out.push_str(&format!(
            "paste-shortcut = {}\n",
            self.paste_shortcut.as_str()
        ));
        out.push_str(&format!("injection = {}\n", self.injection.as_str()));
        out.push_str(&format!(
            "layout-switch = {}\n",
            self.layout_switch.as_str()
        ));
        out.push_str(&format!(
            "snippet-trigger = {}\n",
            self.snippet_trigger.as_str()
        ));
        for snippet in &self.snippets {
            let key = if snippet.enabled {
                "snippet"
            } else {
                "snippet-off"
            };
            out.push_str(&format!(
                "{key} = {} => {}\n",
                snippet.trigger, snippet.replacement
            ));
        }
        for exclusion in &self.exclusions {
            let key = match (exclusion.kind, exclusion.enabled) {
                (ExclusionKind::Executable, true) => "exclude-exe",
                (ExclusionKind::Executable, false) => "exclude-exe-off",
                (ExclusionKind::Title, true) => "exclude-title",
                (ExclusionKind::Title, false) => "exclude-title-off",
                (ExclusionKind::Folder, true) => "exclude-folder",
                (ExclusionKind::Folder, false) => "exclude-folder-off",
            };
            out.push_str(&format!("{key} = {}\n", exclusion.pattern));
        }
        out
    }

    /// Check that serializing `text` never writes a file that fails `load` or
    /// silently changes public fields on the next load.
    fn validate_text(&self, text: &str) -> Result<(), ConfigError> {
        let strings = self
            .no_switch
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(self.update_url.as_str()))
            .chain(std::iter::once(self.update_key.as_str()))
            .chain(std::iter::once(self.search_url.as_str()))
            .chain(std::iter::once(self.layout_a.as_str()))
            .chain(std::iter::once(self.layout_b.as_str()))
            .chain(
                self.snippets
                    .iter()
                    .flat_map(|s| [s.trigger.as_str(), s.replacement.as_str()]),
            )
            .chain(self.rules.iter().map(|r| r.pattern.as_str()))
            .chain(self.exclusions.iter().map(|e| e.pattern.as_str()))
            .chain(self.dictionary_en.iter().map(String::as_str))
            .chain(self.dictionary_ru.iter().map(String::as_str))
            .chain(self.translit_en.iter().map(String::as_str))
            .chain(self.translit_ru.iter().map(String::as_str))
            .chain(
                self.dictionary_extra
                    .iter()
                    .flat_map(|(lang, path)| [lang.as_str(), path.as_str()]),
            )
            .chain(self.sounds.entries().map(|(_, value)| value));
        if strings.into_iter().any(|s| s.contains(['\n', '\r'])) {
            return Err(ConfigError::at(
                0,
                "a serialized setting cannot contain a line break",
            ));
        }
        for snippet in &self.snippets {
            if snippet.trigger.contains("=>")
                || snippet.trigger.trim() != snippet.trigger
                || snippet.replacement.trim() != snippet.replacement
            {
                return Err(ConfigError::at(
                    0,
                    "snippet trigger or replacement is ambiguous in `key = trigger => value`",
                ));
            }
        }
        for rule in &self.rules {
            if rule.pattern.contains("=>") || rule.pattern.trim() != rule.pattern {
                return Err(ConfigError::at(
                    0,
                    "rule pattern is ambiguous in `rule = pattern => options`",
                ));
            }
        }
        for (action, _) in &self.hotkeys {
            if !HOTKEY_ACTIONS.contains(&action.as_str()) {
                return Err(ConfigError::at(
                    0,
                    format!("unknown hotkey action `{action}`"),
                ));
            }
        }
        let parsed = Self::parse(text).map_err(|error| {
            ConfigError::at(
                0,
                format!("settings do not serialize cleanly: {}", error.message),
            )
        })?;
        if &parsed != self {
            return Err(ConfigError::at(
                0,
                "settings contain values that change on a text round-trip",
            ));
        }
        Ok(())
    }

    /// Save to `path` or to the platform default. The write is atomic.
    pub fn save(&self, path: Option<&Path>) -> Result<PathBuf, ConfigError> {
        let path = match path {
            Some(path) => path.to_path_buf(),
            None => default_path().ok_or_else(|| ConfigError::io("no configuration directory"))?,
        };
        // Validate before touching the filesystem so invalid public fields
        // can never produce a partial or unparseable settings file.
        let text = self.to_text();
        self.validate_text(&text)?;

        // Write through a symlink to its target instead of replacing the
        // symlink inode itself.
        let target = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => fs::canonicalize(&path)
                .map_err(|error| ConfigError::io(format!("{}: {error}", path.display())))?,
            _ => path.clone(),
        };
        if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            ensure_private_dir_all(parent)
                .map_err(|error| ConfigError::io(format!("{}: {error}", parent.display())))?;
        }

        static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
        let mut opened = None;
        for _ in 0..100 {
            let temporary = target.with_extension(format!(
                "conf.tmp.{}.{}",
                std::process::id(),
                TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&temporary) {
                Ok(file) => {
                    opened = Some((file, temporary));
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(ConfigError::io(format!("{}: {error}", temporary.display())));
                }
            }
        }
        let (mut file, temporary) =
            opened.ok_or_else(|| ConfigError::io("could not create a temporary config file"))?;
        use std::io::Write as _;
        let write_result: io::Result<()> = (|| {
            file.write_all(text.as_bytes())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(0o600))?;
            }
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &target)
        })();
        if let Err(error) = write_result {
            let _ = fs::remove_file(&temporary);
            return Err(ConfigError::io(format!("{}: {error}", target.display())));
        }
        if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            // Best effort directory fsync so the rename survives a crash.
            if let Ok(dir) = fs::File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(path)
    }

    /// Load from `path`, or from the default location. A missing file is not
    /// an error and yields the defaults.
    pub fn load(path: Option<&Path>) -> Result<Self, ConfigError> {
        let path = match path {
            Some(path) => Some(path.to_path_buf()),
            None => default_path(),
        };
        let Some(path) = path else {
            return Ok(Self::default());
        };
        match fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(ConfigError::io(format!("{}: {error}", path.display()))),
        }
    }

    /// Load, moving aside only confirmed content errors.
    ///
    /// Returns a fail-closed fallback (`auto_switch = false` so a corrupt file
    /// never silently enables rewriting or drops exclusions), the error, and -
    /// when the file was moved aside - the backup path. I/O errors (including
    /// directories and permission failures) never move the file. A file
    /// declaring a newer schema version is also left untouched.
    pub fn load_recovering(path: Option<&Path>) -> (Self, Option<ConfigError>, Option<PathBuf>) {
        match Self::load(path) {
            Ok(config) => (config, None, None),
            Err(error) => {
                let fallback = Self {
                    auto_switch: false,
                    ..Self::default()
                };
                let target = path.map(Path::to_path_buf).or_else(default_path);
                let newer = target
                    .as_deref()
                    .and_then(|path| fs::read_to_string(path).ok())
                    .and_then(|text| declared_version(&text))
                    .is_some_and(|version| version > u64::from(SCHEMA_VERSION));
                let quarantine =
                    error.line.is_some() && !newer && target.as_deref().is_some_and(Path::is_file);
                let backup = if quarantine {
                    target.as_deref().and_then(backup_corrupt)
                } else {
                    None
                };
                (fallback, Some(error), backup)
            }
        }
    }
}

/// Highest schema version declared on a `version = N` line, if any.
///
/// Any newer declaration protects the file from quarantine, even alongside
/// duplicate version lines.
fn declared_version(text: &str) -> Option<u64> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with('#') {
                return None;
            }
            let (key, value) = line.split_once('=')?;
            if key.trim() != "version" {
                return None;
            }
            value.trim().parse::<u64>().ok()
        })
        .max()
}

/// Move a corrupt settings file to a unique timestamped sibling.
fn backup_corrupt(path: &Path) -> Option<PathBuf> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    for attempt in 0..100u32 {
        let backup = path.with_extension(format!(
            "conf.corrupt-{stamp}-{}-{}-{attempt}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        // Reserve the candidate name atomically so an existing backup is
        // never overwritten by rename.
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&backup)
        {
            Ok(reservation) => {
                drop(reservation);
                if fs::rename(path, &backup).is_ok() {
                    return Some(backup);
                }
                let _ = fs::remove_file(&backup);
                return None;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

/// Create missing directories as private (0700) without changing the
/// permissions of directories that already exist.
pub(crate) fn ensure_private_dir_all(dir: &Path) -> io::Result<()> {
    if dir.as_os_str().is_empty() {
        return Ok(());
    }
    match fs::symlink_metadata(dir) {
        Ok(metadata) if metadata.is_dir() => return Ok(()),
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} is not a directory", dir.display()),
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn entry(
    line: usize,
    value: &str,
    kind: ExclusionKind,
    enabled: bool,
) -> Result<ExclusionEntry, ConfigError> {
    if value.is_empty() {
        return Err(ConfigError::at(line, "empty exclusion pattern"));
    }
    let mut entry = ExclusionEntry::new(kind, value);
    entry.enabled = enabled;
    Ok(entry)
}

fn parse_optional_path(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(value.to_string())
    }
}

fn parse_rule(line: usize, value: &str, enabled: bool) -> Result<RuleEntry, ConfigError> {
    let (pattern, options) = value
        .split_once("=>")
        .ok_or_else(|| ConfigError::at(line, "expected `pattern => deny|convert, ...`"))?;
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return Err(ConfigError::at(line, "empty rule pattern"));
    }

    let mut mode = MatchMode::Exact;
    let mut action = None;
    let mut case_sensitive = false;
    let mut priority = 0;
    for option in options.split(',') {
        let option = option.trim();
        if option.is_empty() {
            continue;
        }
        match option.to_lowercase().as_str() {
            "exact" => mode = MatchMode::Exact,
            "prefix" => mode = MatchMode::Prefix,
            "contains" => mode = MatchMode::Contains,
            "deny" | "do-not-convert" => action = Some(RuleAction::DoNotConvert),
            "convert" => action = Some(RuleAction::Convert),
            "sensitive" | "case-sensitive" => case_sensitive = true,
            "insensitive" | "case-insensitive" => case_sensitive = false,
            _ if option.to_lowercase().starts_with("priority=") => {
                priority = option
                    .split_once('=')
                    .and_then(|(_, value)| value.trim().parse().ok())
                    .ok_or_else(|| ConfigError::at(line, "rule priority must be an integer"))?;
            }
            other => {
                return Err(ConfigError::at(
                    line,
                    format!("unknown rule option `{other}`"),
                ));
            }
        }
    }
    let action =
        action.ok_or_else(|| ConfigError::at(line, "rule needs `deny` or `convert` action"))?;
    Ok(RuleEntry {
        pattern: pattern.to_string(),
        mode,
        action,
        case_sensitive,
        priority,
        enabled,
    })
}

fn parse_usize(line: usize, value: &str) -> Result<usize, ConfigError> {
    value
        .parse()
        .map_err(|_| ConfigError::at(line, format!("expected a number, got `{value}`")))
}

fn parse_u32(line: usize, value: &str) -> Result<u32, ConfigError> {
    value
        .parse()
        .map_err(|_| ConfigError::at(line, format!("expected a number, got `{value}`")))
}

fn parse_i16(line: usize, value: &str) -> Result<i16, ConfigError> {
    value
        .parse()
        .map_err(|_| ConfigError::at(line, format!("expected a number, got `{value}`")))
}

fn parse_layout_id(line: usize, value: &str) -> Result<String, ConfigError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(ConfigError::at(line, "empty layout id"));
    }
    Ok(value.to_string())
}

fn parse_language_tag(line: usize, value: &str) -> Result<(), ConfigError> {
    let ok = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(())
    } else {
        Err(ConfigError::at(
            line,
            format!("invalid language tag `{value}`"),
        ))
    }
}

fn parse_modifier(line: usize, value: &str) -> Result<Option<Modifier>, ConfigError> {
    match value.to_lowercase().as_str() {
        "" | "none" | "off" => Ok(None),
        "ctrl" | "control" => Ok(Some(Modifier::Ctrl)),
        "alt" | "option" => Ok(Some(Modifier::Alt)),
        "shift" => Ok(Some(Modifier::Shift)),
        "meta" | "super" | "win" => Ok(Some(Modifier::Meta)),
        "capslock" | "caps-lock" | "caps" => Ok(Some(Modifier::CapsLock)),
        other => Err(ConfigError::at(
            line,
            format!(
                "unknown modifier `{other}`; expected ctrl, alt, shift, meta, capslock, or none"
            ),
        )),
    }
}

fn modifier_name(modifier: Modifier) -> String {
    match modifier {
        Modifier::Ctrl => "ctrl",
        Modifier::Alt => "alt",
        Modifier::Shift => "shift",
        Modifier::Meta => "meta",
        Modifier::CapsLock => "capslock",
    }
    .to_string()
}

fn parse_bool(line: usize, value: &str) -> Result<bool, ConfigError> {
    match value {
        "true" | "yes" | "1" => Ok(true),
        "false" | "no" | "0" => Ok(false),
        other => Err(ConfigError::at(
            line,
            format!("expected a boolean, got `{other}`"),
        )),
    }
}

/// The configuration path for the current platform.
#[cfg(target_os = "linux")]
pub fn default_path() -> Option<PathBuf> {
    linux_path(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

#[cfg(target_os = "macos")]
pub fn default_path() -> Option<PathBuf> {
    macos_path(std::env::var_os("HOME").as_deref())
}

#[cfg(target_os = "windows")]
pub fn default_path() -> Option<PathBuf> {
    windows_path(std::env::var_os("APPDATA").as_deref())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub fn default_path() -> Option<PathBuf> {
    None
}

/// The platform data directory for Retype (clipboard history, diary).
#[cfg(target_os = "linux")]
pub fn data_dir() -> Option<PathBuf> {
    linux_data_dir(
        std::env::var_os("XDG_DATA_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

#[cfg(target_os = "macos")]
pub fn data_dir() -> Option<PathBuf> {
    macos_data_dir(std::env::var_os("HOME").as_deref())
}

#[cfg(target_os = "windows")]
pub fn data_dir() -> Option<PathBuf> {
    windows_data_dir(std::env::var_os("APPDATA").as_deref())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub fn data_dir() -> Option<PathBuf> {
    None
}

#[cfg_attr(not(test), allow(dead_code))]
fn linux_data_dir(xdg_data_home: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    // The XDG spec treats an empty variable as unset.
    if let Some(dir) = xdg_data_home.filter(|dir| !dir.is_empty()) {
        return Some(PathBuf::from(dir).join("retype"));
    }
    home.map(|home| {
        PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("retype")
    })
}

#[cfg_attr(not(test), allow(dead_code))]
fn macos_data_dir(home: Option<&OsStr>) -> Option<PathBuf> {
    home.map(|home| {
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("Retype")
    })
}

#[cfg_attr(not(test), allow(dead_code))]
fn windows_data_dir(appdata: Option<&OsStr>) -> Option<PathBuf> {
    appdata.map(|dir| PathBuf::from(dir).join("Retype"))
}

#[cfg_attr(not(test), allow(dead_code))]
fn linux_path(xdg_config_home: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    // The XDG spec treats an empty variable as unset.
    if let Some(dir) = xdg_config_home.filter(|dir| !dir.is_empty()) {
        return Some(PathBuf::from(dir).join("retype").join("config.conf"));
    }
    home.map(|home| {
        PathBuf::from(home)
            .join(".config")
            .join("retype")
            .join("config.conf")
    })
}

#[cfg_attr(not(test), allow(dead_code))]
fn macos_path(home: Option<&OsStr>) -> Option<PathBuf> {
    home.map(|home| {
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("Retype")
            .join("config.conf")
    })
}

#[cfg_attr(not(test), allow(dead_code))]
fn windows_path(appdata: Option<&OsStr>) -> Option<PathBuf> {
    appdata.map(|dir| PathBuf::from(dir).join("Retype").join("config.conf"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_collisions_are_reported() {
        let config = Config::parse(
            "hotkey-undo-conversion = ctrl-alt-super-z\nhotkey-paste-plain = ctrl-alt-super-z\n",
        )
        .unwrap();
        assert_eq!(
            config.hotkey_collisions(),
            [(
                "ctrl-alt-super-z".to_string(),
                "undo-conversion".to_string(),
                "paste-plain".to_string()
            )]
        );
        assert!(Config::default().hotkey_collisions().is_empty());
    }

    #[test]
    fn no_hotkey_is_bound_by_default() {
        // A global chord steals the key from every application, so nothing
        // may be grabbed until the user chooses it.
        assert!(default_hotkeys().iter().all(|(_, chord)| chord.is_none()));
    }

    #[test]
    fn default_hotkeys_do_not_collide() {
        // Modifier order does not matter, so compare parsed chords.
        let mut seen: Vec<(String, HotkeyChord)> = Vec::new();
        for (id, chord) in default_hotkeys() {
            let Some(chord) = chord else {
                continue;
            };
            if let Some((other, _)) = seen.iter().find(|(_, seen_chord)| *seen_chord == chord) {
                panic!("`{id}` uses the same chord as `{other}`: {chord}");
            }
            seen.push((id, chord));
        }
    }

    #[test]
    fn setting_a_value_with_a_line_break_is_refused() {
        let mut config = Config::default();
        let error = config.set("update-url", "https://a\nb").unwrap_err();
        assert!(error.to_string().contains("line break"), "{error}");
        // The saved text always parses back.
        config.set("update-url", "https://a").unwrap();
        assert_eq!(Config::parse(&config.to_text()).unwrap(), config);
    }

    #[test]
    fn a_byte_order_mark_is_ignored() {
        let config = Config::parse("\u{feff}version = 1\nauto-switch = false\n").unwrap();
        assert!(!config.auto_switch);
    }

    #[test]
    fn parsing_random_text_never_panics() {
        fn next(state: &mut u64) -> u32 {
            *state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (*state >> 33) as u32
        }

        // Separators, comments, escapes, and multi-byte text: the parser must
        // return an error instead of panicking.
        let alphabet: Vec<char> = "abcABCF0123456789-=,<>[] #\n\t\r\"'АБВ😀🎛️"
            .chars()
            .collect();
        let mut state = 17u64;
        for _ in 0..2_000 {
            let len = (next(&mut state) as usize) % 160;
            let text: String = (0..len)
                .map(|_| alphabet[(next(&mut state) as usize) % alphabet.len()])
                .collect();
            let _ = Config::parse(&text);
        }
    }

    #[test]
    fn schema_version_round_trips() {
        let config = Config::parse("auto-switch = false\n").unwrap();
        let text = config.to_text();
        assert!(text.starts_with("version = 1\n"), "{text}");
        assert_eq!(Config::parse(&text).unwrap(), config);
        assert_eq!(config.get("version").as_deref(), Some("1"));
    }

    #[test]
    fn a_newer_schema_is_refused() {
        let error = Config::parse("version = 99\nauto-switch = true\n").unwrap_err();
        assert!(error.to_string().contains("newer Retype"), "{error}");
    }

    #[test]
    fn a_newer_schema_file_is_left_in_place() {
        let path =
            std::env::temp_dir().join(format!("retype-newer-schema-{}.conf", std::process::id()));
        fs::write(&path, "version = 99\nauto-switch = true\n").unwrap();
        let (config, error, backup) = Config::load_recovering(Some(&path));
        assert!(!config.auto_switch, "recovery fallback must fail closed");
        assert!(error.is_some());
        assert!(backup.is_none());
        assert!(path.exists());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "version = 99\nauto-switch = true\n"
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn per_event_sounds_round_trip() {
        let mut config = Config::default();
        assert_eq!(config.get("sound-switch").as_deref(), Some("click"));
        assert_eq!(config.get("sound-typo").as_deref(), Some("off"));
        config.set("sound-typo", "beep").unwrap();
        config.set("sound-selection", "/tmp/custom.wav").unwrap();
        let text = config.to_text();
        let parsed = Config::parse(&text).unwrap();
        assert_eq!(parsed.get("sound-typo").as_deref(), Some("beep"));
        assert_eq!(
            parsed.get("sound-selection").as_deref(),
            Some("/tmp/custom.wav")
        );
        assert!(Config::parse("sound-mystery = click\n").is_err());
    }

    #[test]
    fn data_dir_follows_the_platform_convention() {
        assert_eq!(
            linux_data_dir(Some(OsStr::new("/xdg")), Some(OsStr::new("/home/u"))),
            Some(PathBuf::from("/xdg/retype"))
        );
        assert_eq!(
            linux_data_dir(None, Some(OsStr::new("/home/u"))),
            Some(PathBuf::from("/home/u/.local/share/retype"))
        );
        // An empty XDG_DATA_HOME means unset, not the current directory.
        assert_eq!(
            linux_data_dir(Some(OsStr::new("")), Some(OsStr::new("/home/u"))),
            Some(PathBuf::from("/home/u/.local/share/retype"))
        );
        assert_eq!(linux_data_dir(None, None), None);
    }

    #[test]
    fn parses_a_full_config() {
        let config = Config::parse(
            "\
# comment
auto-switch = false
hard-exclusions = yes
exclude-exe = keeper
exclude-title = Банк
exclude-folder = /opt/games
",
        )
        .unwrap();
        assert!(!config.auto_switch);
        assert!(config.hard_exclusions);
        assert_eq!(config.exclusions.len(), 3);
        assert_eq!(config.exclusions[0].kind, ExclusionKind::Executable);
        assert_eq!(config.exclusions[1].pattern, "Банк");
        assert_eq!(config.exclusions[2].kind, ExclusionKind::Folder);
    }

    #[test]
    fn dictionary_paths_roundtrip() {
        let config = Config {
            dictionary_en: Some("/usr/share/hunspell/en_US.dic".to_string()),
            dictionary_ru: Some("/usr/share/hunspell/ru_RU.dic".to_string()),
            ..Config::default()
        };
        let parsed = Config::parse(&config.to_text()).unwrap();
        assert_eq!(parsed.dictionary_en, config.dictionary_en);
        assert_eq!(parsed.dictionary_ru, config.dictionary_ru);
    }

    #[test]
    fn generic_dictionary_paths_roundtrip() {
        let mut config = Config::parse("dictionary-de = /usr/share/hunspell/de_DE.dic\n").unwrap();
        assert_eq!(
            config.dictionary_for("de"),
            Some("/usr/share/hunspell/de_DE.dic")
        );
        config.set("dictionary-uk", "/tmp/uk.dic").unwrap();
        assert_eq!(config.dictionary_for("uk"), Some("/tmp/uk.dic"));
        let parsed = Config::parse(&config.to_text()).unwrap();
        assert_eq!(
            parsed.dictionary_for("de"),
            Some("/usr/share/hunspell/de_DE.dic")
        );
        assert_eq!(parsed.dictionary_for("uk"), Some("/tmp/uk.dic"));
        assert_eq!(
            parsed.get("dictionary-de").as_deref(),
            Some("/usr/share/hunspell/de_DE.dic")
        );
    }

    #[test]
    fn text_history_settings_roundtrip() {
        let config = Config {
            clipboard_history: true,
            clipboard_capacity: 100,
            clipboard_max_entry: 500,
            clipboard_persist: true,
            diary: true,
            diary_min_words: 3,
            diary_retention_days: 7,
            ..Config::default()
        };
        let parsed = Config::parse(&config.to_text()).unwrap();
        assert_eq!(parsed, config);
        assert_eq!(parsed.get("clipboard-capacity").as_deref(), Some("100"));
        assert_eq!(parsed.get("diary-retention-days").as_deref(), Some("7"));
    }

    #[test]
    fn invalid_number_is_an_error() {
        assert!(Config::parse("clipboard-capacity = many\n").is_err());
    }

    #[test]
    fn empty_config_is_default() {
        assert_eq!(Config::parse("").unwrap(), Config::default());
        assert_eq!(
            Config::parse("# only a comment\n\n").unwrap(),
            Config::default()
        );
    }

    #[test]
    fn early_switch_defaults_on_and_round_trips() {
        let mut config = Config::default();
        assert!(config.early_switch);
        config.set("early-switch", "false").unwrap();
        assert!(!Config::parse(&config.to_text()).unwrap().early_switch);
    }

    #[test]
    fn unknown_key_is_an_error() {
        let error = Config::parse("auto-swich = true\n").unwrap_err();
        assert_eq!(error.line, Some(1));
        assert!(error.message.contains("unknown key"));
    }

    #[test]
    fn invalid_boolean_is_an_error() {
        let error = Config::parse("auto-switch = maybe\n").unwrap_err();
        assert_eq!(error.line, Some(1));
        assert!(error.message.contains("boolean"));
    }

    #[test]
    fn empty_exclusion_is_an_error() {
        let error = Config::parse("exclude-exe = \n").unwrap_err();
        assert!(error.message.contains("empty exclusion"));
    }

    #[test]
    fn missing_line_separator_is_an_error() {
        let error = Config::parse("auto-switch true\n").unwrap_err();
        assert!(error.message.contains("key = value"));
    }

    #[test]
    fn values_may_contain_equals() {
        let config = Config::parse("exclude-title = a=b\n").unwrap();
        assert_eq!(config.exclusions[0].pattern, "a=b");
    }

    #[test]
    fn missing_file_yields_defaults() {
        let path = std::env::temp_dir().join(format!("retype-missing-{}.conf", std::process::id()));
        let _ = fs::remove_file(&path);
        assert_eq!(Config::load(Some(&path)).unwrap(), Config::default());
    }

    #[test]
    fn loads_an_existing_file() {
        let path =
            std::env::temp_dir().join(format!("retype-existing-{}.conf", std::process::id()));
        fs::write(&path, "auto-switch = false\n").unwrap();
        let config = Config::load(Some(&path)).unwrap();
        let _ = fs::remove_file(&path);
        assert!(!config.auto_switch);
    }

    #[test]
    fn linux_path_prefers_xdg() {
        let path = linux_path(Some(OsStr::new("/xdg")), Some(OsStr::new("/home/u"))).unwrap();
        assert_eq!(path, PathBuf::from("/xdg/retype/config.conf"));
        // An empty XDG_CONFIG_HOME means unset, not the current directory.
        let path = linux_path(Some(OsStr::new("")), Some(OsStr::new("/home/u"))).unwrap();
        assert_eq!(path, PathBuf::from("/home/u/.config/retype/config.conf"));
    }

    #[test]
    fn linux_path_falls_back_to_home() {
        let path = linux_path(None, Some(OsStr::new("/home/u"))).unwrap();
        assert_eq!(path, PathBuf::from("/home/u/.config/retype/config.conf"));
    }

    #[test]
    fn macos_path_uses_application_support() {
        let path = macos_path(Some(OsStr::new("/Users/u"))).unwrap();
        assert_eq!(
            path,
            PathBuf::from("/Users/u/Library/Application Support/Retype/config.conf")
        );
    }

    #[test]
    fn windows_path_uses_appdata() {
        let path = windows_path(Some(OsStr::new("C:\\Users\\u\\AppData\\Roaming"))).unwrap();
        assert_eq!(
            path,
            PathBuf::from("C:\\Users\\u\\AppData\\Roaming")
                .join("Retype")
                .join("config.conf")
        );
    }

    #[test]
    fn macos_data_dir_uses_application_support() {
        let path = macos_data_dir(Some(OsStr::new("/Users/u"))).unwrap();
        assert_eq!(
            path,
            PathBuf::from("/Users/u")
                .join("Library")
                .join("Application Support")
                .join("Retype")
        );
    }

    #[test]
    fn windows_data_dir_uses_appdata() {
        let path = windows_data_dir(Some(OsStr::new("C:\\Users\\u\\AppData\\Roaming"))).unwrap();
        assert_eq!(
            path,
            PathBuf::from("C:\\Users\\u\\AppData\\Roaming").join("Retype")
        );
    }

    #[test]
    fn no_data_dir_without_environment() {
        assert_eq!(linux_data_dir(None, None), None);
        assert_eq!(macos_data_dir(None), None);
        assert_eq!(windows_data_dir(None), None);
    }

    #[test]
    fn no_path_without_environment() {
        assert_eq!(linux_path(None, None), None);
        assert_eq!(macos_path(None), None);
        assert_eq!(windows_path(None), None);
    }

    #[test]
    fn set_updates_scalars_and_appends_exclusions() {
        let mut config = Config::default();
        config.set("auto-switch", "false").unwrap();
        config.set("exclude-exe", "keeper").unwrap();
        assert!(!config.auto_switch);
        assert_eq!(config.exclusions.len(), 1);
        assert_eq!(config.get("auto-switch").as_deref(), Some("false"));
        assert_eq!(config.get("exclude-exe"), None);
    }

    #[test]
    fn set_rejects_bad_values_without_changing_state() {
        let mut config = Config::default();
        assert!(config.set("auto-switch", "maybe").is_err());
        assert!(config.auto_switch);
        assert!(config.set("exclude-exe", "").is_err());
        assert!(config.exclusions.is_empty());
        assert!(config.set("nope", "1").is_err());
    }

    #[test]
    fn parses_indicator_setting() {
        assert!(Config::default().indicator);
        assert!(!Config::parse("indicator = false\n").unwrap().indicator);
        assert_eq!(
            Config::parse("indicator = false\n")
                .unwrap()
                .get("indicator"),
            Some("false".to_string())
        );
    }

    #[test]
    fn parses_sound_setting() {
        assert!(Config::default().sound);
        assert!(!Config::parse("sound = false\n").unwrap().sound);
    }

    #[test]
    fn parses_autocorrect_setting() {
        assert!(Config::default().autocorrect);
        assert!(!Config::parse("autocorrect = false\n").unwrap().autocorrect);
    }

    #[test]
    fn parses_injection_settings() {
        let config = Config::parse(
            "injection = layout-switch\nlayout-switch = alt-shift\npaste-shortcut = ctrl-shift-v\n",
        )
        .unwrap();
        assert_eq!(config.injection, InjectionMode::LayoutSwitch);
        assert_eq!(config.layout_switch, LayoutSwitchShortcut::AltShift);
        assert_eq!(config.paste_shortcut, PasteShortcut::CtrlShiftV);
        assert_eq!(config.get("injection").as_deref(), Some("layout-switch"));
    }

    #[test]
    fn parses_snippets() {
        let config =
            Config::parse("snippet = снп => С наилучшими пожеланиями\nsnippet-off = м => мир\n")
                .unwrap();
        assert_eq!(
            config.snippets,
            vec![
                SnippetEntry {
                    trigger: "снп".into(),
                    replacement: "С наилучшими пожеланиями".into(),
                    enabled: true,
                },
                SnippetEntry {
                    trigger: "м".into(),
                    replacement: "мир".into(),
                    enabled: false,
                },
            ]
        );
        assert_eq!(Config::parse(&config.to_text()).unwrap(), config);
        assert!(Config::parse("snippet = broken\n").is_err());
        assert!(Config::parse("snippet = a => \n").is_err());
    }

    #[test]
    fn snippet_trigger_defaults_to_space_and_round_trips() {
        let config = Config::default();
        assert_eq!(config.snippet_trigger, SnippetTrigger::Space);
        let parsed = Config::parse(&config.to_text()).unwrap();
        assert_eq!(parsed.snippet_trigger, SnippetTrigger::Space);
    }

    #[test]
    fn parses_snippet_trigger() {
        for (text, expected) in [
            ("snippet-trigger = enter\n", SnippetTrigger::Enter),
            ("snippet-trigger = tab\n", SnippetTrigger::Tab),
            ("snippet-trigger = hotkey\n", SnippetTrigger::Hotkey),
            ("snippet-trigger = return\n", SnippetTrigger::Enter),
        ] {
            let config = Config::parse(text).unwrap();
            assert_eq!(config.snippet_trigger, expected);
        }
        assert!(Config::parse("snippet-trigger = unknown\n").is_err());
    }

    #[test]
    fn parses_rules_with_precedence_options() {
        let config = Config::parse(
            "\
rule = внж => deny, exact, sensitive, priority=10
rule = ы => convert, prefix, insensitive
rule-off = пример => deny, contains
",
        )
        .unwrap();
        assert_eq!(config.rules.len(), 3);
        assert_eq!(config.rules[0].pattern, "внж");
        assert_eq!(config.rules[0].mode, MatchMode::Exact);
        assert_eq!(config.rules[0].action, RuleAction::DoNotConvert);
        assert!(config.rules[0].case_sensitive);
        assert_eq!(config.rules[0].priority, 10);
        assert_eq!(config.rules[1].mode, MatchMode::Prefix);
        assert_eq!(config.rules[1].action, RuleAction::Convert);
        assert!(!config.rules[2].enabled);
        assert_eq!(Config::parse(&config.to_text()).unwrap(), config);
    }

    #[test]
    fn rejects_malformed_rules() {
        assert!(Config::parse("rule = внж\n").is_err());
        assert!(Config::parse("rule = внж => deny, sideways\n").is_err());
        assert!(Config::parse("rule = => deny, exact\n").is_err());
        assert!(Config::parse("rule = внж => convert, exact, priority=big\n").is_err());
    }

    #[test]
    fn every_emitted_key_is_readable_and_settable() {
        let mut config = Config::default();
        for line in Config::default().to_text().lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            assert!(
                config.get(key).is_some(),
                "{key} is written but not readable"
            );
            config
                .set(key, value)
                .unwrap_or_else(|error| panic!("{key} is written but not settable: {error}"));
        }
    }

    #[test]
    fn every_changed_setting_survives_a_text_round_trip() {
        let mut config = Config::default();
        for line in Config::default().to_text().lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            if key == "version" {
                // A newer schema is refused on purpose.
                continue;
            }
            let changed = match value {
                "true" => "false".to_string(),
                "false" => "true".to_string(),
                other => match other.parse::<i64>() {
                    Ok(number) => (number + 1).to_string(),
                    // Enums and paths keep their default.
                    Err(_) => continue,
                },
            };
            config
                .set(key, &changed)
                .unwrap_or_else(|error| panic!("{key} rejects `{changed}`: {error}"));
        }
        assert_eq!(Config::parse(&config.to_text()).unwrap(), config);
    }

    #[test]
    fn text_round_trips() {
        let mut config = Config::default();
        config.set("hard-exclusions", "true").unwrap();
        config.set("exclude-title", "Банк").unwrap();
        config.set("exclude-folder", "/opt/games").unwrap();
        assert_eq!(Config::parse(&config.to_text()).unwrap(), config);
    }

    #[test]
    fn save_and_load_round_trip() {
        let path = std::env::temp_dir().join(format!("retype-save-{}.conf", std::process::id()));
        let _ = fs::remove_file(&path);
        let mut config = Config::default();
        config.set("auto-switch", "false").unwrap();
        config.set("exclude-exe", "keeper").unwrap();
        assert_eq!(config.save(Some(&path)).unwrap(), path);
        assert_eq!(Config::load(Some(&path)).unwrap(), config);
        assert!(!path.with_extension("conf.tmp").exists());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn garbage_never_panics() {
        let mut inputs: Vec<String> = vec![
            "\u{0}\u{1}\u{2}".into(),
            "version = 9999999999999999999999".into(),
            "rule = => ,,,".into(),
            "hotkey-x = f0".into(),
            "sound-switch =".into(),
            "layout-a =".into(),
            "exclude-title = \u{0}".into(),
            "key = \u{1F980}\u{1F980}".into(),
            "version = ".to_string() + &"9".repeat(100_000),
        ];
        inputs.push("rule = x => convert, exact\n".repeat(10_000));
        // Deterministic pseudo-random text.
        let mut state = 11u64;
        let mut next = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as u32
        };
        for _ in 0..500 {
            let len = next() as usize % 120;
            let text: String = (0..len)
                .map(|_| char::from_u32(next() % 0x10ffff).unwrap_or('x'))
                .collect();
            inputs.push(text);
        }
        for text in inputs {
            let _ = Config::parse(&text);
        }
    }

    #[test]
    fn saved_config_is_private() {
        let dir = std::env::temp_dir().join(format!("retype-private-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("config.conf");
        Config::default().save(Some(&path)).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            let file_mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn repeated_saves_leave_no_temporary_files() {
        let path =
            std::env::temp_dir().join(format!("retype-repeated-save-{}.conf", std::process::id()));
        let mut config = Config::default();
        for index in 0..20 {
            config.set("learn-threshold", &index.to_string()).unwrap();
            assert_eq!(config.save(Some(&path)).unwrap(), path);
        }
        let prefix = path.file_name().unwrap().to_string_lossy();
        let leftovers = std::env::temp_dir()
            .read_dir()
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(&*prefix))
            .filter(|entry| entry.file_name().to_string_lossy().contains(".conf.tmp."))
            .count();
        let _ = fs::remove_file(&path);
        assert_eq!(leftovers, 0);
    }

    fn test_dir(name: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "retype-config-test-{}-{}-{name}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn bom_and_duplicate_newer_versions_are_never_quarantined() {
        let dir = test_dir("newer-versions");
        fs::create_dir_all(&dir).unwrap();
        let texts = [
            "\u{feff}version = 99\nnot a setting\n",
            "version = 1\nversion = 99\nnot a setting\n",
            "version = 99\nversion = 1\nnot a setting\n",
        ];
        for (index, text) in texts.iter().enumerate() {
            let path = dir.join(format!("config-{index}.conf"));
            fs::write(&path, text).unwrap();
            let (config, error, backup) = Config::load_recovering(Some(&path));
            assert!(!config.auto_switch);
            assert!(error.is_some());
            assert!(backup.is_none(), "newer schema file must not be moved");
            assert_eq!(fs::read_to_string(&path).unwrap(), *text);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn directory_path_is_not_quarantined() {
        let dir = test_dir("is-a-directory");
        fs::create_dir_all(&dir).unwrap();
        let (config, error, backup) = Config::load_recovering(Some(&dir));
        assert!(!config.auto_switch);
        assert!(error.is_some());
        assert_eq!(error.as_ref().and_then(|e| e.line), None);
        assert!(backup.is_none());
        assert!(dir.is_dir());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn content_errors_are_quarantined_with_fail_closed_fallback() {
        let dir = test_dir("quarantine");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.conf");
        let original = "auto-switch = true\nsound-typo = \n";
        fs::write(&path, original).unwrap();

        let (config, error, backup) = Config::load_recovering(Some(&path));
        assert!(!config.auto_switch);
        assert_eq!(error.as_ref().and_then(|e| e.line), Some(2));
        let first_backup = backup.expect("content error must be quarantined");
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(&first_backup).unwrap(), original);

        // Recreate at the same path within the same second: backups must be
        // distinct and the first backup must not be overwritten.
        let second_original = "auto-switch = true\nunknown-key = 1\n";
        fs::write(&path, second_original).unwrap();
        let (_, _, second) = Config::load_recovering(Some(&path));
        let second_backup = second.expect("second corrupt file quarantined");
        assert_ne!(first_backup, second_backup);
        assert_eq!(
            fs::read_to_string(&first_backup).unwrap(),
            original,
            "first backup must not be overwritten"
        );
        assert_eq!(fs::read_to_string(&second_backup).unwrap(), second_original);
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn save_keeps_existing_parent_mode_and_uses_0700_for_new_dirs() {
        use std::os::unix::fs::PermissionsExt;

        let base = test_dir("parent-mode");
        fs::create_dir_all(&base).unwrap();
        fs::set_permissions(&base, fs::Permissions::from_mode(0o755)).unwrap();

        let path = base.join("config.conf");
        Config::default().save(Some(&path)).unwrap();
        assert_eq!(
            fs::metadata(&base).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );

        let nested = base.join("nested");
        Config::default()
            .save(Some(&nested.join("config.conf")))
            .unwrap();
        assert_eq!(
            fs::metadata(&nested).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn save_through_symlink_updates_target_and_keeps_symlink() {
        let dir = test_dir("symlink-save");
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("real.conf");
        let link = dir.join("link.conf");
        Config::default().save(Some(&target)).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let mut config = Config::default();
        config.set("auto-switch", "false").unwrap();
        assert_eq!(config.save(Some(&link)).unwrap(), link);
        assert!(fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(Config::load(Some(&target)).unwrap(), config);
        assert_eq!(Config::load(Some(&link)).unwrap(), config);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn exclusions_snippets_and_rules_round_trip_enabled_state() {
        let config = Config {
            exclusions: vec![
                ExclusionEntry::new(ExclusionKind::Executable, "keeper"),
                ExclusionEntry::new(ExclusionKind::Title, "Bank").disabled(),
                ExclusionEntry::new(ExclusionKind::Folder, "/opt/games"),
                ExclusionEntry::new(ExclusionKind::Folder, "/opt/disabled").disabled(),
            ],
            snippets: vec![
                SnippetEntry {
                    trigger: "sn".into(),
                    replacement: "snippet text".into(),
                    enabled: true,
                },
                SnippetEntry {
                    trigger: "off".into(),
                    replacement: "disabled snippet".into(),
                    enabled: false,
                },
            ],
            rules: vec![
                RuleEntry {
                    pattern: "ghbdtn".into(),
                    mode: MatchMode::Exact,
                    action: RuleAction::Convert,
                    case_sensitive: false,
                    priority: 5,
                    enabled: true,
                },
                RuleEntry {
                    pattern: "rfr".into(),
                    mode: MatchMode::Prefix,
                    action: RuleAction::DoNotConvert,
                    case_sensitive: true,
                    priority: 10,
                    enabled: false,
                },
            ],
            ..Config::default()
        };
        let text = config.to_text();
        assert!(text.contains("exclude-title-off = Bank\n"), "{text}");
        assert!(text.contains("exclude-exe = keeper\n"), "{text}");
        assert_eq!(Config::parse(&text).unwrap(), config);

        // Existing plain exclusion lines still parse as enabled.
        let legacy = Config::parse("exclude-exe = foo\nexclude-title = bar\n").unwrap();
        assert!(legacy.exclusions.iter().all(|e| e.enabled));
        assert_eq!(Config::parse(&legacy.to_text()).unwrap(), legacy);

        let dir = test_dir("roundtrip-save");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.conf");
        config.save(Some(&path)).unwrap();
        assert_eq!(Config::load(Some(&path)).unwrap(), config);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn newline_and_ambiguous_fields_fail_save_without_touching_file() {
        let dir = test_dir("invalid-save");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.conf");
        Config::default().save(Some(&path)).unwrap();
        let original = fs::read_to_string(&path).unwrap();

        let with_newline = Config {
            update_url: "https://example\nauto-switch = true".to_string(),
            ..Config::default()
        };
        assert!(with_newline.save(Some(&path)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);

        let with_cr = Config {
            search_url: "https://a\rb".to_string(),
            ..Config::default()
        };
        assert!(with_cr.save(Some(&path)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);

        let mut sound = SoundSettings::default();
        assert!(sound.set("switch", "a\nb").is_err());

        let bad_snippet = Config {
            snippets: vec![SnippetEntry {
                trigger: "a => b".to_string(),
                replacement: "value".to_string(),
                enabled: true,
            }],
            ..Config::default()
        };
        assert!(bad_snippet.save(Some(&path)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);

        // A field that injects a valid-looking key line is still rejected.
        let inject_key = Config {
            no_switch: vec!["word\nlearn-words = false".to_string()],
            ..Config::default()
        };
        assert!(inject_key.save(Some(&path)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_hotkeys_are_rejected_by_parse_and_set() {
        assert!(Config::parse("hotkey-typo = ctrl-alt-x\n").is_err());
        assert!(Config::parse("hotkey-typo = none\n").is_err());
        let mut config = Config::default();
        assert!(config.set("hotkey-typo", "none").is_err());
        assert!(config.set("hotkey-typo", "ctrl-alt-x").is_err());
        assert!(config.set("hotkey-", "none").is_err());
        assert_eq!(config.hotkeys, default_hotkeys());

        config.set("hotkey-open-settings", "ctrl-alt-s").unwrap();
        assert_eq!(Config::parse(&config.to_text()).unwrap(), config);
    }
}
