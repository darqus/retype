//! Platform boundary for Retype.
//!
//! Every OS backend implements these small traits. The core crate stays free
//! of OS types, and the application can be tested with the fakes in
//! [`testing`].

use std::fmt;
use std::path::PathBuf;

/// Result of a platform operation.
pub type Result<T> = std::result::Result<T, PlatformError>;

/// An error from a platform backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformError {
    /// What went wrong.
    pub message: String,
}

impl PlatformError {
    /// Error with the given message.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// Error for a feature this platform does not provide.
    pub fn unsupported(what: &str) -> Self {
        Self::new(format!("{what} is not supported on this platform"))
    }
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PlatformError {}

impl From<std::io::Error> for PlatformError {
    fn from(value: std::io::Error) -> Self {
        Self::new(value.to_string())
    }
}

/// A keyboard layout as reported by the OS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutInfo {
    /// Backend-specific id accepted by [`LayoutController::set_layout`].
    pub id: String,
    /// Human-readable layout name.
    pub name: String,
    /// BCP-47-style language tag when the backend can determine it.
    pub language: Option<String>,
}

/// A modifier key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modifier {
    /// Control.
    Ctrl,
    /// Alt/Option.
    Alt,
    /// Shift.
    Shift,
    /// Super/Windows/Command.
    Meta,
    /// Caps Lock.
    CapsLock,
}

/// A platform-neutral key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// A printable character.
    Char(char),
    /// Backspace.
    Backspace,
    /// Enter/Return.
    Enter,
    /// Tab.
    Tab,
    /// Escape.
    Escape,
    /// Space.
    Space,
    /// Pause/Break.
    Pause,
    /// Scroll Lock.
    ScrollLock,
    /// A function key, `Function(1)` is F1.
    Function(u8),
    /// Left arrow.
    ArrowLeft,
    /// Right arrow.
    ArrowRight,
    /// Up arrow.
    ArrowUp,
    /// Down arrow.
    ArrowDown,
    /// A modifier key.
    Modifier(Modifier),
    /// Left Shift, so a bare tap can select one layout of the pair.
    ShiftLeft,
    /// Right Shift, so a bare tap can select the other layout.
    ShiftRight,
    /// A key the backend does not model.
    Other,
}

/// A key event with the modifiers that were active.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    /// Which key.
    pub key: Key,
    /// Whether it went down.
    pub pressed: bool,
    /// Control was held.
    pub ctrl: bool,
    /// Alt was held.
    pub alt: bool,
    /// Shift was held.
    pub shift: bool,
    /// Super was held.
    pub meta: bool,
}

/// The foreground application.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppContext {
    /// Full path of the executable, when known.
    pub executable: Option<PathBuf>,
    /// Executable file name, when known.
    pub process_name: Option<String>,
    /// Process id of the foreground application, when the platform knows it.
    pub process_id: Option<u32>,
    /// Stable window identifier (X11 XID, or shell window serial on Wayland).
    ///
    /// Distinguishes two windows of the same process without reacting to a
    /// title change of the same window.
    pub window_id: Option<u64>,
    /// Title of the focused window, when known.
    pub window_title: Option<String>,
}

/// The chord used to paste staged text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PasteShortcut {
    /// Ctrl+V.
    #[default]
    CtrlV,
    /// Ctrl+Shift+V, the usual terminal paste.
    CtrlShiftV,
    /// Shift+Insert.
    ShiftInsert,
}

impl PasteShortcut {
    /// Configuration spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            PasteShortcut::CtrlV => "ctrl-v",
            PasteShortcut::CtrlShiftV => "ctrl-shift-v",
            PasteShortcut::ShiftInsert => "shift-insert",
        }
    }
}

impl std::str::FromStr for PasteShortcut {
    type Err = String;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value.trim().to_lowercase().as_str() {
            "ctrl-v" | "ctrl+v" => Ok(PasteShortcut::CtrlV),
            "ctrl-shift-v" | "ctrl+shift+v" => Ok(PasteShortcut::CtrlShiftV),
            "shift-insert" | "shift+insert" => Ok(PasteShortcut::ShiftInsert),
            other => Err(format!(
                "unknown paste shortcut `{other}`; expected ctrl-v, ctrl-shift-v, or shift-insert"
            )),
        }
    }
}

/// How converted text is delivered on a platform without layout control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InjectionMode {
    /// Put the text in the clipboard and send a paste chord.
    #[default]
    Paste,
    /// Switch the compositor layout and type the text with uinput.
    LayoutSwitch,
}

impl InjectionMode {
    /// Configuration spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            InjectionMode::Paste => "paste",
            InjectionMode::LayoutSwitch => "layout-switch",
        }
    }
}

impl std::str::FromStr for InjectionMode {
    type Err = String;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value.trim().to_lowercase().as_str() {
            "paste" | "clipboard" => Ok(InjectionMode::Paste),
            "layout-switch" | "layout" | "switch" => Ok(InjectionMode::LayoutSwitch),
            other => Err(format!(
                "unknown injection mode `{other}`; expected paste or layout-switch"
            )),
        }
    }
}

/// The key of a hotkey chord.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyKey {
    /// A printable ASCII character.
    Char(char),
    /// A function key, `Function(1)` is F1.
    Function(u8),
    /// The Pause/Break key.
    Pause,
    /// The Scroll Lock key.
    ScrollLock,
}

impl HotkeyKey {
    /// Parse `f9`, `pause`/`break`, or a single character.
    pub fn parse(value: &str) -> std::result::Result<Self, String> {
        let lower = value.to_lowercase();
        if lower == "pause" || lower == "break" {
            return Ok(Self::Pause);
        }
        if matches!(
            lower.replace(['-', '_'], "").as_str(),
            "scrolllock" | "scroll"
        ) {
            return Ok(Self::ScrollLock);
        }
        if let Some(digits) = lower.strip_prefix('f') {
            if let Ok(number) = digits.parse::<u8>() {
                if (1..=24).contains(&number) {
                    return Ok(Self::Function(number));
                }
            }
        }
        let mut chars = value.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_ascii() => Ok(Self::Char(c)),
            (Some(_), None) => Err("hotkey key must be ASCII".into()),
            _ => Err(format!(
                "hotkey key `{value}` must be one character, f1..f24, pause, or scrolllock"
            )),
        }
    }

    /// Whether a key event is this key.
    fn matches(self, key: &Key) -> bool {
        match (self, key) {
            (Self::Char(want), Key::Char(have)) => want.eq_ignore_ascii_case(have),
            (Self::Function(want), Key::Function(have)) => want == *have,
            (Self::Pause, Key::Pause) => true,
            (Self::ScrollLock, Key::ScrollLock) => true,
            _ => false,
        }
    }
}

impl fmt::Display for HotkeyKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Char(c) => write!(f, "{c}"),
            Self::Function(number) => write!(f, "f{number}"),
            Self::Pause => write!(f, "pause"),
            Self::ScrollLock => write!(f, "scrolllock"),
        }
    }
}

/// A global hotkey: one key plus modifiers.
///
/// Written as `ctrl-alt-super-z` (or with `+`). Modifier names are
/// `ctrl`/`control`, `alt`, `shift`, and `super`/`meta`/`win`/`cmd`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotkeyChord {
    /// The key itself.
    pub key: HotkeyKey,
    /// Control is part of the chord.
    pub ctrl: bool,
    /// Alt is part of the chord.
    pub alt: bool,
    /// Shift is part of the chord.
    pub shift: bool,
    /// Super is part of the chord.
    pub meta: bool,
}

impl HotkeyChord {
    /// Chord from one key and its modifier flags.
    pub const fn new(key: HotkeyKey, ctrl: bool, alt: bool, shift: bool, meta: bool) -> Self {
        Self {
            key,
            ctrl,
            alt,
            shift,
            meta,
        }
    }

    /// Whether a key event with these modifiers is this chord.
    pub fn matches(&self, key: &Key, ctrl: bool, alt: bool, shift: bool, meta: bool) -> bool {
        self.ctrl == ctrl
            && self.alt == alt
            && self.shift == shift
            && self.meta == meta
            && self.key.matches(key)
    }
}

impl fmt::Display for HotkeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (set, name) in [
            (self.ctrl, "ctrl"),
            (self.alt, "alt"),
            (self.shift, "shift"),
            (self.meta, "super"),
        ] {
            if set {
                write!(f, "{name}-")?;
            }
        }
        write!(f, "{}", self.key)
    }
}

impl std::str::FromStr for HotkeyChord {
    type Err = String;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        let parts: Vec<&str> = value
            .split(['+', '-'])
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect();
        if parts.is_empty() {
            return Err("empty hotkey chord".into());
        }
        let mut chord = HotkeyChord::new(HotkeyKey::Char(' '), false, false, false, false);
        let mut index = 0;
        while let Some(part) = parts.get(index) {
            match part.to_lowercase().as_str() {
                "ctrl" | "control" => chord.ctrl = true,
                "alt" | "option" => chord.alt = true,
                "shift" => chord.shift = true,
                "super" | "meta" | "win" | "cmd" | "command" => chord.meta = true,
                _ => break,
            }
            index += 1;
        }
        if index == parts.len() {
            return Err("hotkey chord needs a key".into());
        }
        // Multi-part key names (`scroll-lock`) follow the modifiers.
        chord.key = HotkeyKey::parse(&parts[index..].join("-"))?;
        Ok(chord)
    }
}

/// The compositor shortcut used to switch keyboard layouts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutSwitchShortcut {
    /// Super+Space.
    #[default]
    SuperSpace,
    /// Alt+Shift.
    AltShift,
    /// Ctrl+Alt+K.
    CtrlAltK,
}

impl LayoutSwitchShortcut {
    /// Configuration spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            LayoutSwitchShortcut::SuperSpace => "super-space",
            LayoutSwitchShortcut::AltShift => "alt-shift",
            LayoutSwitchShortcut::CtrlAltK => "ctrl-alt-k",
        }
    }
}

impl std::str::FromStr for LayoutSwitchShortcut {
    type Err = String;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value.trim().to_lowercase().as_str() {
            "super-space" | "meta-space" | "win-space" => Ok(LayoutSwitchShortcut::SuperSpace),
            "alt-shift" | "shift-alt" => Ok(LayoutSwitchShortcut::AltShift),
            "ctrl-alt-k" | "ctrl-alt+k" => Ok(LayoutSwitchShortcut::CtrlAltK),
            other => Err(format!(
                "unknown layout switch shortcut `{other}`; \
                 expected super-space, alt-shift, or ctrl-alt-k"
            )),
        }
    }
}

/// A platform-neutral input event delivered by a backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputEvent {
    /// A key press or release.
    Key(KeyEvent),
    /// A grabbed hotkey fired, with its action id.
    Hotkey(String),
    /// The floating indicator was clicked.
    IndicatorClicked,
    /// A mouse button was pressed; the caret may have moved.
    PointerClick,
}

/// Capture input events from the OS.
pub trait KeyCapture {
    /// Block until the next input event.
    fn next_input(&mut self) -> Result<InputEvent>;
}

/// Read and change the OS keyboard layout.
pub trait LayoutController {
    /// Installed layouts, in the backend's order.
    fn layouts(&self) -> Result<Vec<LayoutInfo>>;
    /// Layout of the focused application.
    fn active_layout(&self) -> Result<LayoutInfo>;
    /// Activate a layout by [`LayoutInfo::id`].
    fn set_layout(&mut self, id: &str) -> Result<()>;
}

/// Type text into the focused application.
pub trait TextInjector {
    /// Prepare text that will be injected next.
    ///
    /// Called before any text is deleted, so a failure here leaves the field
    /// untouched. Backends that inject directly may keep the default no-op.
    fn prepare_text(&mut self, _text: &str) -> Result<()> {
        Ok(())
    }

    /// Type text into the focused application.
    ///
    /// Contract: on `Err` a backend must make a best-effort attempt to remove
    /// any prefix of `text` it already injected, so the caller can roll back
    /// by typing `typed` without duplicating the partial replacement.
    fn type_text(&mut self, text: &str) -> Result<()>;
    /// Delete `count` characters before the caret.
    fn send_backspaces(&mut self, count: usize) -> Result<()>;

    /// Move the caret left by `count` positions, if the backend can.
    ///
    /// Used after a snippet expansion with a cursor marker. Backends that
    /// cannot move the caret keep the default; the text is inserted anyway.
    fn move_caret_left(&mut self, _count: usize) -> Result<()> {
        Err(PlatformError::unsupported("moving the caret"))
    }

    /// Move the caret right by `count` positions, if the backend can.
    fn move_caret_right(&mut self, _count: usize) -> Result<()> {
        Err(PlatformError::unsupported("moving the caret"))
    }

    /// Whether the user pressed a key that has not been handled yet.
    ///
    /// Checked right before destructive injection: a key that arrived after
    /// the switch decision would otherwise be deleted by the backspace burst.
    fn input_pending(&mut self) -> bool {
        false
    }
}

/// Read and write the system clipboard.
pub trait Clipboard {
    /// Current text, or `None` when the clipboard holds no text.
    fn get_text(&mut self) -> Result<Option<String>>;
    /// Replace the clipboard with text.
    fn set_text(&mut self, text: &str) -> Result<()>;
    /// Empty the clipboard.
    fn clear(&mut self) -> Result<()>;
}

/// What [`restore_clipboard`] did with the clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardRestore {
    /// The previous text was put back.
    Restored,
    /// The staged text was cleared because there was nothing to restore.
    Cleared,
    /// The clipboard no longer holds the staged text, so it was left alone.
    Skipped,
}

/// Put the clipboard back after Retype staged text for a paste.
///
/// Only acts when the clipboard still contains exactly `staged`. A screenshot
/// or other text copied in the meantime must never be overwritten by a delayed
/// restore.
pub fn restore_clipboard(
    clipboard: &mut impl Clipboard,
    staged: &str,
    previous: Option<&str>,
) -> Result<ClipboardRestore> {
    match clipboard.get_text() {
        Ok(Some(current)) if current == staged => {}
        _ => return Ok(ClipboardRestore::Skipped),
    }
    match previous {
        Some(previous) => {
            clipboard.set_text(previous)?;
            Ok(ClipboardRestore::Restored)
        }
        None => {
            clipboard.clear()?;
            Ok(ClipboardRestore::Cleared)
        }
    }
}

/// Identify the foreground application.
pub trait AppContextProvider {
    /// The application with keyboard focus.
    fn foreground(&self) -> Result<AppContext>;
}

/// Report whether the OS is in a secure-input state.
pub trait SecureInputProvider {
    /// Whether secure input (a password field or the lock screen) is active.
    fn is_secure(&self) -> Result<bool>;
}

/// Everything the replacement executor needs from one platform object.
pub trait ReplacementTarget: LayoutController + TextInjector + SecureInputProvider {}

impl<T: LayoutController + TextInjector + SecureInputProvider> ReplacementTarget for T {}

/// Fakes for tests and for the platform-independent application tests.
pub mod testing {
    use super::*;

    /// In-memory layout controller.
    #[derive(Clone, Debug, Default)]
    pub struct FakeLayout {
        /// Installed layouts.
        pub layouts: Vec<LayoutInfo>,
        /// Id of the active one.
        pub active: String,
    }

    impl FakeLayout {
        /// Fake with the given layouts and active id.
        pub fn new(
            layouts: impl IntoIterator<Item = LayoutInfo>,
            active: impl Into<String>,
        ) -> Self {
            Self {
                layouts: layouts.into_iter().collect(),
                active: active.into(),
            }
        }
    }

    impl LayoutController for FakeLayout {
        fn layouts(&self) -> Result<Vec<LayoutInfo>> {
            Ok(self.layouts.clone())
        }

        fn active_layout(&self) -> Result<LayoutInfo> {
            self.layouts
                .iter()
                .find(|layout| layout.id == self.active)
                .cloned()
                .ok_or_else(|| PlatformError::new(format!("unknown layout `{}`", self.active)))
        }

        fn set_layout(&mut self, id: &str) -> Result<()> {
            if self.layouts.iter().any(|layout| layout.id == id) {
                self.active = id.to_string();
                Ok(())
            } else {
                Err(PlatformError::new(format!("unknown layout `{id}`")))
            }
        }
    }

    /// Injector that records what it was asked to type.
    #[derive(Clone, Debug, Default)]
    pub struct RecordingInjector {
        /// Everything typed so far.
        pub text: String,
        /// Number of backspaces sent.
        pub backspaces: usize,
    }

    impl TextInjector for RecordingInjector {
        fn type_text(&mut self, text: &str) -> Result<()> {
            self.text.push_str(text);
            Ok(())
        }

        fn send_backspaces(&mut self, count: usize) -> Result<()> {
            self.backspaces += count;
            Ok(())
        }
    }

    /// Foreground provider returning a fixed context.
    #[derive(Clone, Debug, Default)]
    pub struct FakeAppContext {
        /// Context returned by [`AppContextProvider::foreground`].
        pub foreground: AppContext,
    }

    impl AppContextProvider for FakeAppContext {
        fn foreground(&self) -> Result<AppContext> {
            Ok(self.foreground.clone())
        }
    }

    /// Secure-input provider returning a fixed answer.
    #[derive(Clone, Debug, Default)]
    pub struct FakeSecureInput {
        /// Value returned by [`SecureInputProvider::is_secure`].
        pub secure: bool,
    }

    impl SecureInputProvider for FakeSecureInput {
        fn is_secure(&self) -> Result<bool> {
            Ok(self.secure)
        }
    }

    /// In-memory clipboard. `text: None` stands for empty or non-text content
    /// such as an image.
    #[derive(Clone, Debug, Default)]
    pub struct FakeClipboard {
        /// Current clipboard text.
        pub text: Option<String>,
        /// Make reads fail.
        pub fail_read: bool,
        /// Make writes fail.
        pub fail_write: bool,
    }

    impl FakeClipboard {
        /// Clipboard holding `text`.
        pub fn with_text(text: impl Into<String>) -> Self {
            Self {
                text: Some(text.into()),
                ..Self::default()
            }
        }
    }

    impl Clipboard for FakeClipboard {
        fn get_text(&mut self) -> Result<Option<String>> {
            if self.fail_read {
                return Err(PlatformError::new("clipboard unavailable"));
            }
            Ok(self.text.clone())
        }

        fn set_text(&mut self, text: &str) -> Result<()> {
            if self.fail_write {
                return Err(PlatformError::new("clipboard unavailable"));
            }
            self.text = Some(text.to_string());
            Ok(())
        }

        fn clear(&mut self) -> Result<()> {
            if self.fail_write {
                return Err(PlatformError::new("clipboard unavailable"));
            }
            self.text = None;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    fn layout(id: &str) -> LayoutInfo {
        LayoutInfo {
            id: id.into(),
            name: id.to_uppercase(),
            language: Some(id.into()),
        }
    }

    #[test]
    fn parses_hotkey_chords() {
        let chord: HotkeyChord = "ctrl-alt-super-z".parse().unwrap();
        assert_eq!(
            chord,
            HotkeyChord::new(HotkeyKey::Char('z'), true, true, false, true)
        );
        assert_eq!(chord.to_string(), "ctrl-alt-super-z");
        let function: HotkeyChord = "Ctrl+Shift+F9".parse().unwrap();
        assert_eq!(
            function,
            HotkeyChord::new(HotkeyKey::Function(9), true, false, true, false)
        );
        assert_eq!(function.to_string(), "ctrl-shift-f9");
        let pause: HotkeyChord = "shift+pause".parse().unwrap();
        assert_eq!(pause.to_string(), "shift-pause");
        let scroll: HotkeyChord = "alt+scroll-lock".parse().unwrap();
        assert_eq!(
            scroll,
            HotkeyChord::new(HotkeyKey::ScrollLock, false, true, false, false)
        );
        assert_eq!(scroll.to_string(), "alt-scrolllock");
        assert_eq!("alt-scrolllock".parse::<HotkeyChord>().unwrap(), scroll);
        assert!("ctrl-f25".parse::<HotkeyChord>().is_err());
        let chord: HotkeyChord = "ctrl+shift+v".parse().unwrap();
        assert_eq!(
            chord,
            HotkeyChord::new(HotkeyKey::Char('v'), true, false, true, false)
        );
        assert!("ctrl-nope-z".parse::<HotkeyChord>().is_err());
        assert!("".parse::<HotkeyChord>().is_err());
    }

    #[test]
    fn hotkey_chord_matches_modifiers_and_key() {
        let chord = HotkeyChord::new(HotkeyKey::Char('z'), true, true, false, true);
        assert!(chord.matches(&Key::Char('z'), true, true, false, true));
        assert!(chord.matches(&Key::Char('Z'), true, true, false, true));
        assert!(!chord.matches(&Key::Char('z'), true, false, false, true));
        assert!(!chord.matches(&Key::Char('y'), true, true, false, true));
        assert!(!chord.matches(&Key::Space, true, true, false, true));
        let function = HotkeyChord::new(HotkeyKey::Function(9), false, false, false, false);
        assert!(function.matches(&Key::Function(9), false, false, false, false));
        assert!(!function.matches(&Key::Function(8), false, false, false, false));
        let pause = HotkeyChord::new(HotkeyKey::Pause, false, false, false, false);
        assert!(pause.matches(&Key::Pause, false, false, false, false));
        let scroll = HotkeyChord::new(HotkeyKey::ScrollLock, false, true, false, false);
        assert!(scroll.matches(&Key::ScrollLock, false, true, false, false));
        assert!(!scroll.matches(&Key::Pause, false, true, false, false));
    }

    #[test]
    fn fake_layout_switches() {
        let mut layout = FakeLayout::new([layout("en"), layout("ru")], "en");
        layout.set_layout("ru").unwrap();
        assert_eq!(layout.active_layout().unwrap().id, "ru");
        assert!(layout.set_layout("de").is_err());
    }

    #[test]
    fn recording_injector_records() {
        let mut injector = RecordingInjector::default();
        injector.send_backspaces(3).unwrap();
        injector.type_text("привет").unwrap();
        assert_eq!(injector.backspaces, 3);
        assert_eq!(injector.text, "привет");
    }

    #[test]
    fn fake_secure_input() {
        let secure = FakeSecureInput { secure: true };
        assert!(secure.is_secure().unwrap());
    }

    #[test]
    fn restore_puts_the_previous_text_back() {
        let mut clipboard = FakeClipboard::with_text("привет");
        assert_eq!(
            restore_clipboard(&mut clipboard, "привет", Some("previous")).unwrap(),
            ClipboardRestore::Restored
        );
        assert_eq!(clipboard.text.as_deref(), Some("previous"));
    }

    #[test]
    fn restore_clears_when_there_was_no_previous_text() {
        let mut clipboard = FakeClipboard::with_text("привет");
        assert_eq!(
            restore_clipboard(&mut clipboard, "привет", None).unwrap(),
            ClipboardRestore::Cleared
        );
        assert_eq!(clipboard.text, None);
    }

    #[test]
    fn restore_does_not_overwrite_new_text() {
        let mut clipboard = FakeClipboard::with_text("something the user copied later");
        assert_eq!(
            restore_clipboard(&mut clipboard, "привет", Some("previous")).unwrap(),
            ClipboardRestore::Skipped
        );
        assert_eq!(
            clipboard.text.as_deref(),
            Some("something the user copied later")
        );
    }

    #[test]
    fn restore_does_not_overwrite_a_screenshot() {
        // An image in the clipboard reads as "no text".
        let mut clipboard = FakeClipboard::default();
        assert_eq!(
            restore_clipboard(&mut clipboard, "привет", Some("previous")).unwrap(),
            ClipboardRestore::Skipped
        );
        assert_eq!(clipboard.text, None);
    }

    #[test]
    fn restore_skips_when_the_clipboard_cannot_be_read() {
        let mut clipboard = FakeClipboard {
            fail_read: true,
            ..FakeClipboard::with_text("привет")
        };
        assert_eq!(
            restore_clipboard(&mut clipboard, "привет", Some("previous")).unwrap(),
            ClipboardRestore::Skipped
        );
        assert_eq!(clipboard.text.as_deref(), Some("привет"));
    }
}
