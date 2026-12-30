//! Privileged evdev capture and uinput injection.
//!
//! This backend bypasses the Wayland compositor: it reads physical keyboards
//! and emits through a virtual keyboard. That is why it requires explicit
//! device access and why it can see everything, including passwords.

use std::collections::{HashMap, HashSet, VecDeque};
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use evdev::uinput::VirtualDevice;
use evdev::{
    AttributeSet, AttributeSetRef, EventType, InputEvent, KeyCode, SynchronizationCode,
    SynchronizationEvent,
};
use retype_linux::clipboard::SystemClipboard;
use retype_linux::clipboard_owner::{ClipboardService, ReadSignal};
use retype_platform::{
    AppContext, AppContextProvider, Clipboard as _, InjectionMode,
    InputEvent as PlatformInputEvent, Key, KeyCapture, KeyEvent, LayoutController, LayoutInfo,
    LayoutSwitchShortcut, Modifier, PasteShortcut, PlatformError, Result, SecureInputProvider,
    TextInjector,
};

use crate::access::InputAccess;
use crate::keymap::WaylandKeymap;
use crate::layout_group;
use crate::modifiers::{ModifierState, TrackedKey};

/// Name of the uinput keyboard, also used to skip it when scanning devices.
pub const VIRTUAL_DEVICE_NAME: &str = "Retype virtual keyboard";
/// Maximum raw key events retained while a replacement owns input.
pub const HELD_KEY_QUEUE_LIMIT: usize = 256;
const MAX_GROUP_COUNT_FALLBACK: usize = 16;
/// How often a keyboard reader may be restarted within the window.
const READER_RETRY_LIMIT: usize = 5;
const READER_RETRY_WINDOW: Duration = Duration::from_secs(60);
/// Two reads of the applied XKB group separated by this delay must agree
/// before we start deleting/retyping, so a bouncing group is never trusted.
const GROUP_CONFIRM_STABLE: Duration = Duration::from_millis(5);

// linux/input-event-codes.h
const KEY_ESC: u16 = 1;
const KEY_BACKSPACE: u16 = 14;
const KEY_TAB: u16 = 15;
const KEY_ENTER: u16 = 28;
const KEY_SPACE: u16 = 57;
const KEY_LEFT: u16 = 105;
const KEY_RIGHT: u16 = 106;
const KEY_UP: u16 = 103;
const KEY_DOWN: u16 = 108;
const KEY_PAUSE: u16 = 119;
const KEY_SCROLLLOCK: u16 = 70;

/// Function key number for an evdev keycode (F1 is 1).
fn function_key(keycode: u16) -> Option<u8> {
    match keycode {
        // F1..F10
        59..=68 => Some((keycode - 58) as u8),
        // F11..F12
        87..=88 => Some((keycode - 76) as u8),
        // F13..F24
        183..=194 => Some((keycode - 170) as u8),
        _ => None,
    }
}
const KEY_LEFTMETA: u16 = 125;
const KEY_RIGHTMETA: u16 = 126;
const KEY_LEFTALT: u16 = 56;
const KEY_RIGHTALT: u16 = 100;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_RIGHTSHIFT: u16 = 54;
const KEY_LEFTCTRL: u16 = 29;
const KEY_RIGHTCTRL: u16 = 97;
const KEY_CAPSLOCK: u16 = 58;
const KEY_K: u16 = 37;
const KEY_V: u16 = 47;
const KEY_E: u16 = 18;
const KEY_INSERT: u16 = 110;

/// A key event as delivered by evdev.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawKey {
    /// evdev key code.
    pub keycode: u16,
    /// 0 release, 1 press, 2 autorepeat.
    pub value: i32,
}

/// Shared settings for keyboard reader threads and hotplug watcher.
#[derive(Clone)]
struct ReaderConfig {
    allowlist: Option<Arc<HashSet<PathBuf>>>,
    virtual_name: String,
    reader_generation: Arc<AtomicU64>,
    owns_input: bool,
    /// Monotonic ms of the last physical key event read by any reader thread.
    last_key_ms: Arc<AtomicU64>,
}

/// Privileged Wayland input backend.
pub struct WaylandInput {
    receiver: Receiver<RawKey>,
    /// Events moved out of the channel and waiting to be processed again.
    pending: VecDeque<RawKey>,
    /// Events already consumed while waiting for a clean keyboard. The bool is
    /// true when the event was already forwarded to the virtual keyboard.
    agent_pending: VecDeque<(RawKey, bool)>,
    /// Physical keys pressed and not released yet.
    held: Vec<u16>,
    /// Duplicated keyboard fds, used to grab input during a replacement.
    grab_fds: Arc<Mutex<Vec<OwnedFd>>>,
    /// Serializes reader spawning between reopen and the hotplug watcher.
    reader_spawn_lock: Arc<Mutex<()>>,
    /// Nesting depth of the keyboard grab.
    grab_holds: usize,
    /// True while replaying captured user keys in short ring-safe chunks.
    replay_fast: bool,
    /// Ignore mirror raw input read before this monotonic ms (focus change tail).
    ignore_raw_until_ms: u64,
    /// Keys held back until the token they ended is decided.
    held_forward: Vec<RawKey>,
    grab_started: Option<Instant>,
    /// Watchdog deadline of the current grab, shared with its thread.
    grab_deadline: Arc<Mutex<Option<Instant>>>,
    virtual_keyboard: VirtualDevice,
    keymap: WaylandKeymap,
    modifiers: ModifierState,
    group: usize,
    last_key_repeat: bool,
    last_group_check: Instant,
    pending_text: Option<String>,
    /// Text Retype last staged in the clipboard for a paste.
    staged_text: Option<String>,
    /// Clipboard text from before the first staging, restored after the paste.
    previous_clipboard: Option<String>,
    last_clipboard_read: Option<Instant>,
    /// Owns the X11 clipboard so a paste can be observed.
    clipboard: Option<ClipboardService>,
    /// Read signal for the text currently staged.
    pending_signal: Option<ReadSignal>,
    /// When the last paste chord was sent.
    last_paste: Option<Instant>,
    paste_shortcut: PasteShortcut,
    injection: InjectionMode,
    layout_switch: LayoutSwitchShortcut,
    /// Key codes pressed through the virtual keyboard and not released yet.
    injected: Vec<u16>,
    /// Synthetic input events emitted since the last short pacing pause.
    injected_events_since_pause: usize,
    /// True when the backend grabbed the keyboards for its lifetime and
    /// forwards every captured event itself.
    owns_input: bool,
    /// Set when direct typing cannot produce the text and a paste was staged.
    paste_override: bool,
    /// Whether an unreachable character may fall back to a clipboard paste.
    unreachable_paste: bool,
    /// Set when all keyboard readers have failed (never for one bad device).
    readers_exhausted: Arc<AtomicBool>,
    /// Opened keyboard paths, shared with reader threads and hotplug watcher.
    opened: Arc<Mutex<HashSet<PathBuf>>>,
    sender: Sender<RawKey>,
    reader_config: ReaderConfig,
    cached_foreground: Arc<Mutex<AppContext>>,
}

impl WaylandInput {
    /// Open keyboards and the virtual keyboard.
    ///
    /// Fails with actionable guidance when device access has not been
    /// granted.
    pub fn open() -> Result<Self> {
        let access = InputAccess::detect();
        access
            .require()
            .map_err(|error| PlatformError::new(error.message))?;

        let keymap = WaylandKeymap::connect()?;
        let group = keymap.group()?;
        // Unbounded on purpose: dropping a key would be worse than a short
        // memory spike. The replacement path has its own bounded queue.
        let (sender, receiver) = mpsc::channel();

        let grab_fds = Arc::new(Mutex::new(Vec::new()));
        let grab_deadline: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
        start_grab_watchdog(Arc::clone(&grab_fds), Arc::clone(&grab_deadline));
        let opened = Arc::new(Mutex::new(HashSet::new()));
        let reader_spawn_lock = Arc::new(Mutex::new(()));
        let readers_exhausted = Arc::new(AtomicBool::new(false));
        let reader_config = ReaderConfig {
            allowlist: device_allowlist_from_env().map(Arc::new),
            virtual_name: virtual_device_name(),
            reader_generation: Arc::new(AtomicU64::new(0)),
            owns_input: false,
            last_key_ms: Arc::new(AtomicU64::new(mono_ms())),
        };
        let keyboards = spawn_allowed_keyboards(&sender, &opened, &grab_fds, &reader_config);
        if keyboards == 0 {
            return Err(PlatformError::new(
                "Wayland input: no readable keyboard devices",
            ));
        }
        // The keyboards stay with the compositor. Owning the input path
        // makes every keystroke depend on this process forwarding it, and a
        // single lost event means a lost key. A replacement grabs the
        // keyboard only for its own bounded duration.
        let owns_input = false;
        let mut watch_config = reader_config.clone();
        watch_config.owns_input = false;
        watch_keyboards(
            sender.clone(),
            Arc::clone(&opened),
            Arc::clone(&grab_fds),
            Arc::clone(&readers_exhausted),
            Arc::clone(&reader_spawn_lock),
            watch_config,
        );

        let mut virtual_keys: Vec<u16> = keymap
            .x11()
            .all_keycodes()
            .into_iter()
            .filter_map(|code| code.checked_sub(8))
            .map(u16::from)
            .collect();
        virtual_keys.extend([
            KEY_BACKSPACE,
            KEY_LEFTCTRL,
            KEY_LEFTSHIFT,
            KEY_LEFTALT,
            KEY_LEFTMETA,
            KEY_V,
            KEY_E,
            KEY_INSERT,
            KEY_SPACE,
            KEY_K,
            KEY_LEFT,
            KEY_RIGHT,
        ]);
        // With input ownership every physical key is forwarded, so the
        // virtual device must be able to emit any key code.
        virtual_keys.extend(1..=0x2ffu16);
        let virtual_keyboard = create_virtual_keyboard(&virtual_keys, &reader_config.virtual_name)?;

        Ok(Self {
            receiver,
            pending: VecDeque::new(),
            agent_pending: VecDeque::new(),
            held: Vec::new(),
            grab_fds,
            grab_holds: 0,
            replay_fast: false,
            ignore_raw_until_ms: 0,
            held_forward: Vec::new(),
            grab_started: None,
            grab_deadline,
            virtual_keyboard,
            keymap,
            modifiers: ModifierState::default(),
            group,
            last_key_repeat: false,
            last_group_check: Instant::now() - Duration::from_secs(1),
            pending_text: None,
            staged_text: None,
            previous_clipboard: None,
            last_clipboard_read: None,
            clipboard: None,
            pending_signal: None,
            last_paste: None,
            paste_shortcut: PasteShortcut::CtrlV,
            injection: InjectionMode::Paste,
            layout_switch: LayoutSwitchShortcut::SuperSpace,
            injected: Vec::new(),
            injected_events_since_pause: 0,
            owns_input,
            paste_override: false,
            unreachable_paste: false,
            readers_exhausted,
            reader_spawn_lock,
            opened,
            sender,
            reader_config,
            cached_foreground: retype_linux::x11::spawn_foreground_cache(),
        })
    }

    /// Whether this backend owns the input path (keyboards are grabbed).
    pub fn owns_input(&self) -> bool {
        self.owns_input
    }

    /// Whether a key is waiting for the token decision.
    pub fn has_held_forward(&self) -> bool {
        !self.held_forward.is_empty()
    }

    /// Forward the keys held back while a token was being decided.
    pub fn flush_held_forward(&mut self) {
        for raw in std::mem::take(&mut self.held_forward) {
            if let Err(error) = self.forward(&raw) {
                eprintln!("retype: cannot forward held key {}: {error}", raw.keycode);
            }
        }
    }

    /// Whether a keyboard reader gave up after repeated failures.
    ///
    /// The daemon then turns automatic switching off but keeps running, so
    /// the tray and settings stay available.
    pub fn readers_exhausted(&self) -> bool {
        self.readers_exhausted.load(Ordering::Relaxed)
    }

    /// Close and reopen all keyboard readers from a fresh generation.
    ///
    /// Called after system resume / clock jumps and available for recovery:
    /// old reader threads exit within one poll timeout and are prevented from
    /// touching the new generation's path/fd bookkeeping on their way out.
    pub fn reopen_keyboards(&mut self) -> usize {
        while self.grab_holds > 0 {
            self.ungrab();
        }
        let new_gen = self
            .reader_config
            .reader_generation
            .fetch_add(1, Ordering::SeqCst)
            + 1;
        // Serialize with the hotplug watcher so it cannot claim devices in
        // `opened` between our clear() and spawn (which used to log
        // "reopened 0 keyboard reader(s)" while the watcher spawned them).
        let spawn_lock = Arc::clone(&self.reader_spawn_lock);
        let _spawn_guard = spawn_lock.lock().unwrap_or_else(|err| err.into_inner());
        if let Ok(mut open) = self.opened.lock() {
            open.clear();
        }
        if let Ok(mut fds) = self.grab_fds.lock() {
            fds.clear();
        }
        self.held.clear();
        self.held_forward.clear();
        self.pending.clear();
        self.agent_pending.clear();
        self.modifiers = ModifierState::default();

        // Drop stale pre-resume events ONCE, strictly before starting fresh
        // readers. Old threads cannot send after the generation bump (they
        // check it before every send), and events arriving after spawn are
        // real keys the user types right after wake: keep them.
        self.discard_queued_input();
        let count = spawn_allowed_keyboards(
            &self.sender,
            &self.opened,
            &self.grab_fds,
            &self.reader_config,
        );
        if count > 0 {
            self.readers_exhausted.store(false, Ordering::Relaxed);
        }
        eprintln!("retype: reopened {count} keyboard reader(s) (generation {new_gen})");
        count
    }

    /// Drop raw key events still waiting in the channel or local queues.
    ///
    /// Used on session resume and right after the lock screen closes, when
    /// queued lock-screen keys must never reach the token mirror. Release
    /// events still clear `held` so a physically released key does not look
    /// pressed forever.
    /// Drop mirror-queued raw keys on a window focus change and ignore
    /// stragglers arriving from kernel queues for a few ms afterwards.
    /// Prevents keys typed in window A but read late from being attributed to
    /// window B and converted there. Mirror bookkeeping only: nothing is
    /// emitted or suppressed for the application.
    pub fn suppress_queued_input_after_focus_change(&mut self) {
        self.ignore_raw_until_ms = mono_ms() + 25;
        self.discard_queued_input();
    }

    pub fn discard_queued_input(&mut self) {
        let mut drained = Vec::new();
        while let Ok(raw) = self.receiver.try_recv() {
            drained.push(raw);
        }
        for raw in drained {
            if raw.value == 0 {
                self.held.retain(|code| *code != raw.keycode);
                self.held_forward.retain(|ev| ev.keycode != raw.keycode);
                if let Some(tracked) = self.tracked_key(raw.keycode) {
                    self.update_modifiers(raw.keycode, tracked, false);
                }
            }
        }
        self.pending.clear();
        self.agent_pending.clear();
    }

    /// Block until the next translated key event.
    pub fn next_key(&mut self) -> Result<KeyEvent> {
        loop {
            self.check_grab_watchdog();
            let raw = match self.pending.pop_front() {
                Some(raw) => raw,
                None => self
                    .receiver
                    .recv()
                    .map_err(|_| PlatformError::new("Wayland input: capture stopped"))?,
            };
            if !self.owns_input && mono_ms() < self.ignore_raw_until_ms {
                continue;
            }
            self.track_held(&raw);
            self.forward(&raw)?;
            if std::env::var_os("RETYPE_DEBUG").is_some() {
                eprintln!("retype: raw key {} value {}", raw.keycode, raw.value);
            }

            self.refresh_group();

            if let Some(tracked) = self.tracked_key(raw.keycode) {
                // Autorepeat (value 2) keeps the state; only 1 and 0 change it.
                if let Some(down) = modifier_change(raw.value) {
                    self.update_modifiers(raw.keycode, tracked, down);
                }
                if matches!(tracked, TrackedKey::CapsLock | TrackedKey::AltGr) {
                    continue;
                }
                // A held modifier repeats in evdev; a repeat is neither a
                // release nor a fresh tap and must not trigger Shift-switch.
                let Some(pressed) = tracked_press(&raw) else {
                    continue;
                };
                let key = match tracked {
                    TrackedKey::Shift if raw.keycode == KEY_LEFTSHIFT => Key::ShiftLeft,
                    TrackedKey::Shift if raw.keycode == KEY_RIGHTSHIFT => Key::ShiftRight,
                    TrackedKey::Shift => Key::Modifier(Modifier::Shift),
                    TrackedKey::Ctrl => Key::Modifier(Modifier::Ctrl),
                    TrackedKey::Alt => Key::Modifier(Modifier::Alt),
                    TrackedKey::Meta => Key::Modifier(Modifier::Meta),
                    TrackedKey::AltGr => Key::Other,
                    TrackedKey::CapsLock => Key::Modifier(Modifier::CapsLock),
                };
                if !pressed && matches!(key, Key::Modifier(_)) {
                    let modifier = match tracked {
                        TrackedKey::Shift => Modifier::Shift,
                        TrackedKey::Ctrl => Modifier::Ctrl,
                        TrackedKey::Alt => Modifier::Alt,
                        TrackedKey::Meta => Modifier::Meta,
                        // Handled above; keep the match total.
                        TrackedKey::AltGr | TrackedKey::CapsLock => Modifier::CapsLock,
                    };
                    return Ok(self.event(Key::Modifier(modifier), false));
                }
                return Ok(self.event(key, pressed));
            }

            // Only key presses matter to the agent; releases update modifiers.
            // Autorepeat (value 2) is a press: the target types the character
            // again, so the agent's view of the field must count it too.
            if raw.value == 0 {
                continue;
            }

            let key = self.translate_key(raw.keycode);
            return Ok(self.event(key, true));
        }
    }

    /// Next translated key, or `None` when `timeout` expires first.
    pub fn next_key_timeout(&mut self, timeout: Duration) -> Result<Option<KeyEvent>> {
        let mut deadline = Instant::now() + timeout;
        loop {
            self.check_grab_watchdog();
            let (raw, already_forwarded) = match self.agent_pending.pop_front() {
                Some((raw, already_forwarded)) => (raw, already_forwarded),
                None => match self.pending.pop_front() {
                    Some(raw) => (raw, false),
                    None => {
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            return Ok(None);
                        }
                        match self.receiver.recv_timeout(remaining) {
                            Ok(raw) => (raw, false),
                            Err(RecvTimeoutError::Timeout) => return Ok(None),
                            Err(RecvTimeoutError::Disconnected) => {
                                return Err(PlatformError::new("Wayland input: capture stopped"))
                            }
                        }
                    }
                },
            };
            // Every physical key event — including modifier presses/releases
            // such as Shift while composing the next character — resets the
            // quiet deadline. Otherwise a user pressing Shift inside the 120 ms
            // window gets a replacement started underneath the Shift chord.
            if !already_forwarded {
                deadline = Instant::now() + timeout;
            }
            if !self.owns_input && mono_ms() < self.ignore_raw_until_ms {
                continue;
            }

            let is_enter_tab = self.owns_input && matches!(raw.keycode, KEY_ENTER | KEY_TAB);
            if !already_forwarded {
                self.track_held(&raw);
                let held_forward = should_hold_forward(self.owns_input, &raw, &self.held_forward);
                if held_forward {
                    self.held_forward.push(raw);
                } else {
                    self.forward(&raw)?;
                }
                if std::env::var_os("RETYPE_DEBUG").is_some() {
                    eprintln!("retype: raw key {} value {}", raw.keycode, raw.value);
                }
            }
            // The timeout loop is the one the daemon uses, so the group must
            // be refreshed here too: otherwise characters are translated
            // with the group from startup.
            self.refresh_group();
            let pressed = raw.value == 1;
            if let Some(tracked) = self.tracked_key(raw.keycode) {
                if !already_forwarded {
                    if let Some(down) = modifier_change(raw.value) {
                        self.update_modifiers(raw.keycode, tracked, down);
                    }
                }
                if tracked == TrackedKey::AltGr {
                    continue;
                }
                if tracked == TrackedKey::CapsLock {
                    if raw.value == 2 {
                        continue;
                    }
                    self.last_key_repeat = false;
                    return Ok(Some(self.event(Key::Modifier(Modifier::CapsLock), pressed)));
                }
                // A held modifier repeats in evdev; a repeat is neither a
                // release nor a fresh tap and must not trigger Shift-switch.
                let Some(pressed) = tracked_press(&raw) else {
                    continue;
                };
                let key = match tracked {
                    TrackedKey::Shift if raw.keycode == KEY_LEFTSHIFT => Key::ShiftLeft,
                    TrackedKey::Shift if raw.keycode == KEY_RIGHTSHIFT => Key::ShiftRight,
                    TrackedKey::Shift => Key::Modifier(Modifier::Shift),
                    TrackedKey::Ctrl => Key::Modifier(Modifier::Ctrl),
                    TrackedKey::Alt => Key::Modifier(Modifier::Alt),
                    TrackedKey::Meta => Key::Modifier(Modifier::Meta),
                    // Handled above; keep the match total.
                    TrackedKey::AltGr | TrackedKey::CapsLock => Key::Modifier(Modifier::CapsLock),
                };
                self.last_key_repeat = false;
                return Ok(Some(self.event(key, pressed)));
            }

            // Only the press of a parked Enter/Tab is a decision point; its
            // repeat/release were either parked or already forwarded above.
            if !already_forwarded && is_enter_tab && raw.value != 1 {
                continue;
            }

            // Autorepeat (value 2) is a press: the target types the character
            // again, so the agent's view of the field must count it too.
            if raw.value == 0 {
                continue;
            }

            self.last_key_repeat = raw.value == 2;
            let key = self.translate_key(raw.keycode);
            return Ok(Some(self.event(key, true)));
        }
    }

    /// Whether the event just returned by `next_key_timeout` is an evdev
    /// autorepeat (`value == 2`) rather than a fresh physical press.
    pub fn last_key_repeat(&self) -> bool {
        self.last_key_repeat
    }

    /// Modifier a key code controls, treating the layout's AltGr key as
    /// level 3 rather than Alt.
    fn tracked_key(&self, keycode: u16) -> Option<TrackedKey> {
        if self.keymap.is_altgr(keycode) {
            Some(TrackedKey::AltGr)
        } else {
            ModifierState::tracked(keycode)
        }
    }

    /// Update the modifier state for one key event.
    fn update_modifiers(&mut self, keycode: u16, tracked: TrackedKey, pressed: bool) {
        if tracked == TrackedKey::AltGr {
            self.modifiers.altgr = pressed;
        } else {
            self.modifiers.update(keycode, pressed);
        }
    }

    /// Translate an evdev keycode into the agent's key.
    fn translate_key(&self, keycode: u16) -> Key {
        if let Some(number) = function_key(keycode) {
            return Key::Function(number);
        }
        match keycode {
            KEY_BACKSPACE => Key::Backspace,
            KEY_TAB => Key::Tab,
            KEY_ENTER => Key::Enter,
            KEY_SPACE => Key::Space,
            KEY_ESC => Key::Escape,
            KEY_LEFT => Key::ArrowLeft,
            KEY_RIGHT => Key::ArrowRight,
            KEY_UP => Key::ArrowUp,
            KEY_DOWN => Key::ArrowDown,
            KEY_PAUSE => Key::Pause,
            KEY_SCROLLLOCK => Key::ScrollLock,
            _ => match self.keymap.char_for(
                keycode,
                self.modifiers.shift,
                self.modifiers.caps_lock,
                self.modifiers.altgr,
                self.group,
            ) {
                Some(c) => Key::Char(c),
                None => Key::Other,
            },
        }
    }

    fn event(&self, key: Key, pressed: bool) -> KeyEvent {
        KeyEvent {
            key,
            pressed,
            ctrl: self.modifiers.ctrl,
            alt: self.modifiers.alt,
            shift: self.modifiers.shift,
            meta: self.modifiers.meta,
        }
    }

    /// Move queued raw events out of the channel so the caller can inspect
    /// them before injecting anything.
    pub fn take_pending(&mut self) -> Vec<RawKey> {
        let mut events = Vec::new();
        while events.len() < HELD_KEY_QUEUE_LIMIT {
            let Ok(raw) = self.receiver.try_recv() else {
                break;
            };
            events.push(raw);
        }
        events
    }

    /// Put inspected events back at the end of the queue, after anything that
    /// was already waiting.
    pub fn push_back(&mut self, events: Vec<RawKey>) {
        for raw in events {
            self.pending.push_back(raw);
        }
    }

    /// Remember a physical key event for the release checks.
    fn track_held(&mut self, raw: &RawKey) {
        if raw.value == 0 {
            self.held.retain(|keycode| *keycode != raw.keycode);
        } else if !self.held.contains(&raw.keycode) {
            self.held.push(raw.keycode);
        }
    }

    /// Whether a physical key is still held down.
    pub fn key_held(&self) -> bool {
        !self.held.is_empty()
    }

    /// Whether a key that the target can see is still held down.
    ///
    /// Parked Enter/Tab are not visible to the target yet, so they must not
    /// block a replacement that has to happen before them.
    pub fn key_held_for_replacement(&self) -> bool {
        key_is_held(&self.held, &self.held_forward)
    }

    /// Whether a non-modifier key press is already queued.
    ///
    /// Modifier presses do not move the caret, so they must not block a
    /// replacement. The events are left in the queue.
    pub fn pending_text_input(&mut self) -> bool {
        if self
            .agent_pending
            .iter()
            .any(|(raw, _)| raw.value == 1 && !is_modifier(raw.keycode))
        {
            return true;
        }
        if self
            .pending
            .iter()
            .any(|raw| raw.value == 1 && !is_modifier(raw.keycode))
        {
            return true;
        }
        let events = self.take_pending();
        let busy = has_text_input(&events);
        self.push_back(events);
        // Cover keys still in flight between the kernel/uinput reader and the
        // focused window: a press read <10 ms ago may not be in our channel or
        // may just have landed in the field at the caret.
        let recent =
            mono_ms().saturating_sub(self.reader_config.last_key_ms.load(Ordering::Relaxed)) < 10;
        busy || recent
    }

    /// Release one keyboard grab; the keyboard is released at the last one.
    pub fn ungrab(&mut self) {
        if self.grab_holds == 0 {
            return;
        }
        self.grab_holds -= 1;
        if self.grab_holds > 0 {
            return;
        }
        self.grab_started = None;
        if let Ok(mut deadline) = self.grab_deadline.lock() {
            *deadline = None;
        }
        if self.owns_input {
            // The lifetime grab must never be released here.
            return;
        }
        let fds = Arc::clone(&self.grab_fds);
        let Ok(fds) = fds.lock() else {
            return;
        };
        for fd in fds.iter() {
            // SAFETY: as above; releasing takes no pointer argument either.
            unsafe { libc::ioctl(fd.as_raw_fd(), EVIOCGRAB, 0usize) };
        }
    }

    /// Grab the physical keyboards so the focused app stops receiving keys
    /// while a replacement is injected. Returns false when nothing was
    /// grabbed.
    pub fn grab(&mut self) -> bool {
        if self.grab_holds > 0 {
            self.grab_holds += 1;
            return true;
        }
        if self.owns_input {
            // The keyboards are already grabbed for the backend's lifetime;
            // only the nested hold is tracked, so `ungrab` keeps the grab.
            self.grab_holds = 1;
            self.grab_started = Some(Instant::now());
            return true;
        }
        let mut grabbed = false;
        let fds = Arc::clone(&self.grab_fds);
        let Ok(fds) = fds.lock() else {
            return false;
        };
        for fd in fds.iter() {
            // SAFETY: `fd` is an open descriptor owned by the vector, and
            // EVIOCGRAB takes an integer argument rather than a pointer.
            let result = unsafe { libc::ioctl(fd.as_raw_fd(), EVIOCGRAB, 1usize) };
            if result == 0 {
                grabbed = true;
            }
        }
        drop(fds);
        if grabbed {
            self.grab_holds = 1;
            self.grab_started = Some(Instant::now());
            // A separate thread releases the grab even if the replacement
            // thread hangs: the user's keyboard must never stay blocked.
            if let Ok(mut deadline) = self.grab_deadline.lock() {
                *deadline = Some(Instant::now() + GRAB_DEADLINE);
            }
        }
        grabbed
    }

    /// Release a grab that remained held longer than a bounded transaction.
    pub fn check_grab_watchdog(&mut self) -> bool {
        const WATCHDOG_MS: u128 = 500;
        if self.grab_holds == 0 {
            return false;
        }
        let expired = self
            .grab_started
            .is_some_and(|started| started.elapsed().as_millis() >= WATCHDOG_MS);
        if expired {
            self.grab_holds = 1;
            self.ungrab();
            eprintln!("retype: Wayland input grab watchdog released stale ownership");
        }
        expired
    }

    /// Take the keyboard for a whole replacement.
    ///
    /// Returns the keys that were queued before the grab, so the caller can
    /// hand them to [`Self::release_input`] afterwards. `None` when no
    /// keyboard could be grabbed: input keeps flowing and the replacement
    /// runs best-effort instead.
    ///
    /// The grab is bounded: [`start_grab_watchdog`] releases it at
    /// [`GRAB_DEADLINE`] even if this thread stops.
    pub fn hold_input(&mut self) -> Option<Vec<RawKey>> {
        if !self.owns_input
            && (self.pending_text_input() || key_is_held(&self.held, &self.held_forward))
        {
            return None;
        }
        // Move events that were already delivered to the compositor out of
        // the way before grabbing. They are handed back to the agent after
        // the replacement WITHOUT replaying, or the target would get them
        // twice. Only keys arriving after EVIOCGRAB are replayed.
        let mut before: Vec<RawKey> = Vec::new();
        while let Some((raw, _)) = self.agent_pending.pop_front() {
            before.push(raw);
        }
        before.extend(self.pending.drain(..));
        before.extend(self.take_pending());
        if !self.owns_input
            && (has_text_input(&before) || key_is_held(&self.held, &self.held_forward))
        {
            self.push_back(before);
            return None;
        }
        if !self.grab() {
            self.push_back(before);
            return None;
        }
        // Anything read by the reader thread between the first drain and
        // EVIOCGRAB completion was already delivered to compositor clients:
        // mirror it to the agent via `before`, never replay it a second time.
        before.extend(self.take_pending());
        Some(before)
    }

    /// Release the keyboard and replay keys captured under the grab in order.
    pub fn release_input(&mut self, before: Vec<RawKey>) {
        // Replay captured keys while physical keyboards are still grabbed,
        // then keep the grab for a short quiet window with no new user keys.
        // Compositor/libinput dispatches ready evdev fds in batches (not by
        // cross-device timestamp), so ungrabbing while virtual replay events
        // are still queued lets fresh physical keys overtake them. Waiting for
        // a 35 ms quiet gap lets the compositor drain the virtual keyboard
        // completely before physical input flows again. Bounded at 450 ms so
        // non-stop typing never holds the keyboard (grab watchdog is higher).
        const QUIET_BEFORE_UNGRAB: Duration = Duration::from_millis(35);
        const MAX_QUIET_WAIT: Duration = Duration::from_millis(450);
        let started = Instant::now();
        let mut last_activity = Instant::now();
        let mut mirror: Vec<RawKey> = before;
        loop {
            let mut batch: Vec<RawKey> = Vec::new();
            while let Some((raw, _)) = self.agent_pending.pop_front() {
                batch.push(raw);
            }
            batch.extend(self.pending.drain(..));
            batch.extend(self.take_pending());
            if !batch.is_empty() {
                mirror.extend(batch.iter().copied());
                if let Err(error) = self.replay(&batch) {
                    eprintln!("retype: could not replay held keys: {error}");
                }
                last_activity = Instant::now();
            } else if last_activity.elapsed() >= QUIET_BEFORE_UNGRAB
                || started.elapsed() >= MAX_QUIET_WAIT
            {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        let mut last: Vec<RawKey> = Vec::new();
        while let Some((raw, _)) = self.agent_pending.pop_front() {
            last.push(raw);
        }
        last.extend(self.pending.drain(..));
        last.extend(self.take_pending());
        if !last.is_empty() {
            mirror.extend(last.iter().copied());
            let _ = self.replay(&last);
        }
        self.release_injected();
        self.ungrab();
        let (keys, over_limit) = merge_held_keys(Vec::new(), mirror);
        if over_limit {
            eprintln!(
                "retype: held-key backlog over the limit; replaying it to avoid losing input"
            );
        }
        self.push_back(keys);
    }

    /// Re-emit raw events through the virtual keyboard, preserving order.
    pub fn replay(&mut self, events: &[RawKey]) -> Result<()> {
        self.replay_fast = true;
        self.injected_events_since_pause = 0;
        let result = (|| {
            for (idx, raw) in events.iter().enumerate() {
                if idx > 0 && idx % 10 == 0 {
                    // Ring-safe yield only for large backlogs (~30 evdev events).
                    thread::sleep(Duration::from_millis(3));
                }
                // Keep `held` in step so the physical-held release guard never
                // swallows a release that is part of this very replay batch.
                self.track_held(raw);
                self.key(KeyCode(raw.keycode), raw.value)?;
            }
            Ok(())
        })();
        self.replay_fast = false;
        if result.is_err() {
            self.release_injected();
        }
        result
    }

    /// Pass a captured event on to the compositor when the backend owns input.
    ///
    /// Without ownership the compositor already delivered the event, so
    /// forwarding it would duplicate the key.
    fn forward(&mut self, raw: &RawKey) -> Result<()> {
        if !self.owns_input {
            return Ok(());
        }
        let event = InputEvent::new(EventType::KEY.0, raw.keycode, raw.value);
        self.virtual_keyboard
            .emit(&[event])
            .map_err(|error| PlatformError::new(format!("uinput: {error}")))
    }

    /// Put text into the clipboard and remember the previous contents.
    ///
    /// Called before any text is deleted, so a clipboard failure cannot
    /// destroy the typed word. The clipboard is owned by this backend, so a
    /// later paste can wait for the target to actually read it.
    pub fn stage_text(&mut self, text: &str) -> Result<()> {
        // Reading the previous clipboard crosses X11 round-trips whose owner
        // can be stuck for seconds: bound it to 120 ms and never block the
        // input loop waiting for a hung clipboard manager. Skip when we
        // already read it very recently.
        let current = if self
            .last_clipboard_read
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(2))
        {
            self.last_clipboard_read = Some(Instant::now());
            read_clipboard_bounded(Duration::from_millis(120))
        } else {
            None
        };
        // A previous stage may still be waiting for its restore; keep the
        // original clipboard text instead of saving our own staged text.
        if self.staged_text.as_deref() != current.as_deref() {
            self.previous_clipboard = current;
        }
        if self.clipboard.is_none() {
            self.clipboard = Some(ClipboardService::start()?);
        }
        let Some(clipboard) = &self.clipboard else {
            return Err(PlatformError::new("clipboard service unavailable"));
        };
        let signal = clipboard.offer(text)?;
        self.pending_signal = Some(signal);
        self.staged_text = Some(text.to_string());
        self.pending_text = Some(text.to_string());
        Ok(())
    }

    /// Select the paste chord. Terminals often need `ctrl-shift-v`.
    pub fn set_paste_shortcut(&mut self, shortcut: PasteShortcut) {
        self.paste_shortcut = shortcut;
    }

    /// Select clipboard paste or layout-switch plus direct typing.
    pub fn set_injection_mode(&mut self, mode: InjectionMode) {
        self.injection = mode;
    }

    /// Select the compositor shortcut used in layout-switch mode.
    pub fn set_layout_switch(&mut self, shortcut: LayoutSwitchShortcut) {
        self.layout_switch = shortcut;
    }

    /// Allow a clipboard paste when the target layout cannot type the text.
    pub fn set_unreachable_paste(&mut self, enabled: bool) {
        self.unreachable_paste = enabled;
    }

    /// Paste text through the clipboard and a synthetic paste chord.
    pub fn paste_text(&mut self, text: &str) -> Result<()> {
        if self.pending_text.as_deref() != Some(text) {
            self.stage_text(text)?;
        }

        // The chord presses and releases Ctrl and Shift itself. If the user
        // still holds one of them, the release would desync the target's
        // modifier state, so wait for a clean keyboard first.
        self.wait_modifiers_released()?;

        // Reads before the chord belong to clipboard managers, reads after it
        // to the target that consumes the paste. Give XWayland's clipboard
        // bridge a brief moment to publish the new offer to Wayland clients
        // before sending Ctrl+V (bounded, paste-only).
        let baseline = self.pending_signal.as_ref().map(ReadSignal::count);
        thread::sleep(Duration::from_millis(25));

        // Short delays make the chord reliable in toolkits that process
        // press/release events asynchronously.
        let chord_result = match self.paste_shortcut {
            PasteShortcut::CtrlV => self.chord(&[KeyCode::KEY_LEFTCTRL], KeyCode::KEY_V),
            PasteShortcut::CtrlShiftV => self.chord(
                &[KeyCode::KEY_LEFTCTRL, KeyCode::KEY_LEFTSHIFT],
                KeyCode::KEY_V,
            ),
            PasteShortcut::ShiftInsert => {
                self.chord(&[KeyCode::KEY_LEFTSHIFT], KeyCode::KEY_INSERT)
            }
        };
        if chord_result.is_err() {
            self.pending_text = None;
            self.release_injected();
        }
        chord_result?;

        // Do not claim Replaced just because Ctrl+V was emitted: XWayland
        // ownership can lag behind for native Wayland apps and the target can
        // paste an old offer (or nothing). Wait (bounded) until the target
        // actually requests data from THIS staged offer.
        if let (Some(signal), Some(baseline)) = (&self.pending_signal, baseline) {
            let deadline = Instant::now() + Duration::from_millis(400);
            while signal.count() <= baseline && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(8));
            }
            if signal.count() <= baseline {
                eprintln!("retype: paste target did not read the staged clipboard in time");
                self.pending_text = None;
                self.release_injected();
                return Err(PlatformError::new(
                    "paste target did not read the staged clipboard in time",
                ));
            }
        }

        // Hand the clipboard back once the target has read it. The owner
        // thread does the waiting, so a slow or silent target cannot freeze
        // input, and the pasted text stays available until it is consumed.
        self.pending_text = None;
        self.last_paste = Some(Instant::now());
        if let (Some(signal), Some(baseline), Some(clipboard)) =
            (self.pending_signal.take(), baseline, &self.clipboard)
        {
            clipboard.restore_when_read(
                signal,
                baseline,
                self.previous_clipboard.as_deref(),
                Duration::from_millis(250),
                Duration::from_secs(2),
            );
        }
        Ok(())
    }

    /// Whether the last paste had time to be inserted by the target.
    ///
    /// The paste is asynchronous: the chord is delivered long before the
    /// target writes the text. Starting another replacement too early makes
    /// its backspaces land in front of the pasted text.
    pub fn paste_settled(&self, settle: Duration) -> bool {
        match self.last_paste {
            Some(at) => at.elapsed() >= settle,
            None => true,
        }
    }

    /// Block until every held modifier is released.
    ///
    /// Key events read while waiting are kept for the agent instead of being
    /// discarded. Gives up after a short timeout so a lost release event
    /// cannot freeze the daemon.
    pub fn wait_modifiers_released(&mut self) -> Result<()> {
        // Modifier events may already be queued: apply them first, without
        // dropping the other keys.
        let queued: Vec<RawKey> = self.pending.drain(..).collect();
        for raw in queued {
            self.track_held(&raw);
            if let Some(tracked) = self.tracked_key(raw.keycode) {
                // With ownership these events have not reached the compositor
                // yet. Consuming them without forwarding would leave the
                // target's modifier state stuck after the replacement.
                self.forward(&raw)?;
                if let Some(down) = modifier_change(raw.value) {
                    self.update_modifiers(raw.keycode, tracked, down);
                }
                self.agent_pending.push_back((raw, true));
            } else {
                self.agent_pending.push_back((raw, false));
            }
        }
        // Also drain events that arrived in the channel but not in pending.
        // A regular key release here keeps `held` accurate for press cycling.
        while let Ok(raw) = self.receiver.try_recv() {
            self.track_held(&raw);
            if let Some(tracked) = self.tracked_key(raw.keycode) {
                self.forward(&raw)?;
                if let Some(down) = modifier_change(raw.value) {
                    self.update_modifiers(raw.keycode, tracked, down);
                }
                self.agent_pending.push_back((raw, true));
            } else {
                self.agent_pending.push_back((raw, false));
            }
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        while self.modifiers.any() || self.held.iter().any(|code| is_modifier(*code)) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                eprintln!("retype: modifier still held; skipping injection");
                return Err(PlatformError::new("modifier still held; injection skipped"));
            }
            let raw = match self.receiver.recv_timeout(remaining) {
                Ok(raw) => raw,
                Err(RecvTimeoutError::Timeout) => {
                    eprintln!("retype: modifier still held; skipping injection");
                    return Err(PlatformError::new("modifier still held; injection skipped"));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(PlatformError::new("Wayland input: capture stopped"))
                }
            };
            self.track_held(&raw);
            if let Some(tracked) = self.tracked_key(raw.keycode) {
                self.forward(&raw)?;
                if let Some(down) = modifier_change(raw.value) {
                    self.update_modifiers(raw.keycode, tracked, down);
                }
                self.agent_pending.push_back((raw, true));
            } else {
                self.agent_pending.push_back((raw, false));
            }
        }
        Ok(())
    }

    /// Read the primary selection, which usually holds selected text.
    pub fn read_primary_selection(&self) -> Result<Option<String>> {
        use arboard::GetExtLinux;
        let mut clipboard = arboard::Clipboard::new()
            .map_err(|error| PlatformError::new(format!("clipboard: {error}")))?;
        let text = clipboard
            .get()
            .clipboard(arboard::LinuxClipboardKind::Primary)
            .text()
            .map_err(|error| {
                PlatformError::new(format!("cannot read the primary selection: {error}"))
            })?;
        Ok((!text.is_empty()).then_some(text))
    }

    /// Paste `text` over the current selection and restore the clipboard.
    pub fn replace_selection(&mut self, text: &str) -> Result<()> {
        self.stage_text(text)?;
        self.paste_text(text)
    }

    fn chord(&mut self, modifiers: &[KeyCode], key: KeyCode) -> Result<()> {
        let result = (|this: &mut Self| -> Result<()> {
            for modifier in modifiers {
                this.key(*modifier, 1)?;
                thread::sleep(Duration::from_millis(5));
            }
            this.key(key, 1)?;
            thread::sleep(Duration::from_millis(10));
            this.key(key, 0)?;
            for modifier in modifiers.iter().rev() {
                thread::sleep(Duration::from_millis(5));
                this.key(*modifier, 0)?;
            }
            Ok(())
        })(self);
        if result.is_err() {
            // Release any synthetic modifier that got stuck mid-chord.
            self.release_injected();
        }
        result
    }

    fn tap(&mut self, code: KeyCode) -> Result<()> {
        self.key(code, 1)?;
        self.key(code, 0)
    }

    /// Release every key this backend still holds down.
    ///
    /// A failed emit in the middle of a replacement must not leave a key
    /// pressed: the application would see it held (or repeat it) forever.
    pub fn release_injected(&mut self) {
        for code in std::mem::take(&mut self.injected) {
            if self.owns_input && self.held.contains(&code) {
                // The physical key is still down; releasing it here would
                // drop a real keystroke. Its physical release will be forwarded.
                continue;
            }
            let event = InputEvent::new(EventType::KEY.0, code, 0);
            self.pace_injected(2);
            let _ = self.virtual_keyboard.emit(&[event]);
            if let Some(tracked) = self.tracked_key(code) {
                self.update_modifiers(code, tracked, false);
            }
        }
    }

    /// Keep synthetic input below the kernel evdev client buffer (64 events)
    /// so a fast replacement burst cannot overflow it and drop typed text.
    /// `events` is the exact count `VirtualDevice::emit` will write.
    fn pace_injected(&mut self, events: usize) {
        if self.replay_fast {
            return;
        }
        if self.injected_events_since_pause > 0
            && self.injected_events_since_pause + events > MAX_BURST_EVENTS
        {
            thread::sleep(Duration::from_millis(INJECT_PAUSE_MS));
            self.injected_events_since_pause = 0;
        }
        self.injected_events_since_pause += events;
    }

    fn key(&mut self, code: KeyCode, value: i32) -> Result<()> {
        if value == 0 && is_modifier(code.code()) && self.held.contains(&code.code()) {
            // Never emit a release for a physically held modifier: it would
            // drop the user's Shift/Ctrl. Non-modifier keys (Space, letters)
            // pressed on the virtual device MUST get their release: if a
            // virtual key stays DOWN in kernel state, input core ignores the
            // next press of that code as redundant, silently eating spaces.
            return Ok(());
        }
        if needs_press_cycle(self.owns_input, &self.held, code.code()) && value == 1 {
            // This virtual device already delivered the physical press. A
            // second press for the same code is a repeat, not a new character:
            // cycle it so the replacement produces its character.
            let release = InputEvent::new(EventType::KEY.0, code.code(), 0);
            self.pace_injected(2);
            self.virtual_keyboard
                .emit(&[release])
                .map_err(|error| PlatformError::new(format!("uinput: {error}")))?;
        }
        if should_defer_modifier(self.owns_input, &self.held, code.code()) {
            // The physical modifier is already down. A second press changes
            // nothing, and a synthetic release would drop the user's held
            // modifier before the next key. Let the physical events own it.
            match value {
                0 => self.injected.retain(|pressed| *pressed != code.code()),
                _ if !self.injected.contains(&code.code()) => self.injected.push(code.code()),
                _ => {}
            }
            return Ok(());
        }
        let event = InputEvent::new(EventType::KEY.0, code.code(), value);
        self.pace_injected(2);
        self.virtual_keyboard
            .emit(&[event])
            .map_err(|error| PlatformError::new(format!("uinput: {error}")))?;
        // Keep our modifier view in sync with modifier events WE inject: a
        // physical key typed while our synthetic Super is down reaches the
        // app as Super+key (a shortcut, not a text character). Without this
        // the mirror recorded a character the field never received.
        if let Some(tracked) = self.tracked_key(code.code()) {
            if value == 1 {
                self.update_modifiers(code.code(), tracked, true);
            } else if value == 0 && !self.held.contains(&code.code()) {
                self.update_modifiers(code.code(), tracked, false);
            }
        }
        match value {
            0 => self.injected.retain(|pressed| *pressed != code.code()),
            _ if !self.injected.contains(&code.code()) => self.injected.push(code.code()),
            _ => {}
        }
        Ok(())
    }
}

impl KeyCapture for WaylandInput {
    fn next_input(&mut self) -> Result<PlatformInputEvent> {
        self.next_key().map(PlatformInputEvent::Key)
    }
}

impl LayoutController for WaylandInput {
    fn layouts(&self) -> Result<Vec<LayoutInfo>> {
        self.keymap.x11().layouts()
    }

    fn active_layout(&self) -> Result<LayoutInfo> {
        let group = self.current_group()?;
        self.keymap
            .x11()
            .layout_info(group)
            .ok_or_else(|| PlatformError::new(format!("unknown layout group {group}")))
    }

    fn set_layout(&mut self, id: &str) -> Result<()> {
        match self.injection {
            InjectionMode::Paste => {
                // The compositor owns the layout. We paste converted text
                // instead of changing it, but we still validate the id.
                if self.layouts()?.iter().any(|layout| layout.id == id) {
                    Ok(())
                } else {
                    Err(PlatformError::new(format!("unknown layout `{id}`")))
                }
            }
            InjectionMode::LayoutSwitch => match self.switch_to_group(id) {
                Ok(()) => Ok(()),
                Err(error) => {
                    // Do not degrade to an asynchronous paste here: while it
                    // is read, the user's next keys land in the middle of it
                    // and corrupt the text. Leave the text unchanged instead.
                    eprintln!("retype: could not switch layout: {error}");
                    Err(error)
                }
            },
        }
    }
}

impl WaylandInput {
    fn refresh_group(&mut self) {
        // The exact per-window source is a tiny file read and can change
        // between any two keys, so it is checked every time. The gsettings
        // fallback spawns processes and stays throttled.
        if let Some(group) = layout_group::exact_group() {
            self.group = group;
            return;
        }
        if self.last_group_check.elapsed() < Duration::from_millis(50) {
            return;
        }
        self.last_group_check = Instant::now();
        // Prefer the background-cached GNOME group over XWayland's group,
        // which can lag behind a manual compositor switch. Never spawn a
        // process here.
        if let Some(group) = layout_group::current_group() {
            self.group = group;
        } else if !layout_group::exact_source_available() {
            if let Ok(group) = self.keymap.group() {
                self.group = group;
            }
        }
    }

    fn current_group(&self) -> Result<usize> {
        if let Some(group) = layout_group::current_group() {
            return Ok(group);
        }
        if self.group < MAX_GROUP_COUNT_FALLBACK {
            return Ok(self.group);
        }
        self.keymap.group()
    }

    /// Language of the group last used to translate keys.
    ///
    /// The agent must use the same layout as the translation of the key it
    /// processes; the external layout source can lag behind it.
    pub fn current_language(&self) -> Option<String> {
        self.keymap
            .x11()
            .layout_info(self.group)
            .and_then(|layout| layout.language)
    }

    /// Make XWayland use `group`, when it is not already there.
    ///
    /// The compositor does not always push a layout change to XWayland
    /// without a focus change, so X11 clients can receive the previous
    /// layout while Retype follows the compositor. Mirroring keeps both
    /// stacks on the same group.
    pub fn mirror_group(&mut self, group: usize) -> Result<bool> {
        if self.keymap.x11().active_group()? == group {
            return Ok(false);
        }
        self.keymap.x11_mut().set_group(group)?;
        Ok(true)
    }

    /// Switch the compositor layout, best effort.
    ///
    /// Paste mode inserts layout-independent text, so the executor does not
    /// switch the layout itself. Following the conversion keeps the next word
    /// typed in the right layout, like the X11 backend.
    pub fn switch_layout(&mut self, id: &str) -> Result<()> {
        self.switch_to_group(id)
    }

    fn switch_to_group(&mut self, id: &str) -> Result<()> {
        let target: usize = id
            .parse()
            .map_err(|_| PlatformError::new(format!("invalid layout id `{id}`")))?;
        // Confirm against BOTH the shell-reported source and XWayland's real
        // XKB group. The extension file is written on GNOME's JS
        // `current-source-changed` signal, which can lead Mutter's applied
        // keyboard group by tens of milliseconds (first typed key lands in
        // the old group -> `r` instead of `к`, i.e. `rак`). XWayland receives
        // `wl_keyboard.modifiers` from Mutter when the compositor group is
        // actually applied, so its `XkbGetState` group is causally after it.
        let exact_ok = || layout_group::exact_group().is_none_or(|group| group == target);
        let has_exact = layout_group::exact_source_available();
        if self.keymap.group().ok() == Some(target) && exact_ok() {
            self.group = target;
            return Ok(());
        }
        let confirm_budget = if has_exact {
            Duration::from_millis(180)
        } else {
            Duration::from_millis(400)
        };
        let natural_budget = if has_exact {
            Duration::from_millis(120)
        } else {
            confirm_budget
        };
        for attempt in 0..2 {
            layout_group::request_gnome_refresh();
            let already_requested = attempt > 0 && exact_ok() && self.current_group()? == target;
            if already_requested {
                // Shell accepted our shortcut and Mutter switched, but XWayland
                // did not follow (no focus change on a native Wayland client):
                // push the group into XWayland so both stacks agree.
                if self.keymap.group().ok() != Some(target) {
                    let _ = self.keymap.x11_mut().set_group(target);
                }
            } else {
                self.send_layout_shortcut()?;
            }
            let budget = if attempt == 0 {
                natural_budget
            } else {
                confirm_budget
            };
            let deadline = Instant::now() + budget;
            while Instant::now() < deadline {
                if self.current_group()? == target && self.keymap.group().ok() == Some(target) {
                    thread::sleep(GROUP_CONFIRM_STABLE);
                    if self.current_group()? == target
                        && self.keymap.group().ok() == Some(target)
                        && exact_ok()
                    {
                        self.group = target;
                        let _ = self.mirror_group(target);
                        return Ok(());
                    }
                }
                thread::sleep(Duration::from_millis(2));
            }
        }
        Err(PlatformError::new(format!(
            "Wayland input: could not switch to layout group {target}; \
             check the `layout-switch` setting"
        )))
    }

    fn send_layout_shortcut(&mut self) -> Result<()> {
        match self.layout_switch {
            LayoutSwitchShortcut::SuperSpace => {
                self.layout_chord(&[KeyCode(KEY_LEFTMETA)], KeyCode(KEY_SPACE))
            }
            LayoutSwitchShortcut::AltShift => {
                self.modifier_combo(&[KeyCode(KEY_LEFTALT), KeyCode(KEY_LEFTSHIFT)])
            }
            LayoutSwitchShortcut::CtrlAltK => self.layout_chord(
                &[KeyCode(KEY_LEFTCTRL), KeyCode(KEY_LEFTALT)],
                KeyCode(KEY_K),
            ),
        }
    }

    /// Slower chord for compositor shortcuts, which expect a human-like hold.
    ///
    /// Releases every key it pressed even when a step fails: a key left down
    /// repeats forever in the focused application. Kept as short as the
    /// compositor accepts: it blocks the input loop, and every millisecond is
    /// a window where the user's next key lands in the wrong layout.
    fn layout_chord(&mut self, modifiers: &[KeyCode], key: KeyCode) -> Result<()> {
        let mut result = Ok(());
        let mut pressed = Vec::new();
        for modifier in modifiers {
            pressed.push(*modifier);
            if let Err(error) = self.key(*modifier, 1) {
                result = Err(error);
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        if result.is_ok() {
            if let Err(error) = self.key(key, 1) {
                result = Err(error);
            } else {
                thread::sleep(Duration::from_millis(10));
                if let Err(error) = self.key(key, 0) {
                    result = Err(error);
                }
            }
        }
        for modifier in pressed.iter().rev() {
            if let Err(error) = self.key(*modifier, 0) {
                if result.is_ok() {
                    result = Err(error);
                }
            }
            thread::sleep(Duration::from_millis(3));
        }
        result
    }

    fn modifier_combo(&mut self, keys: &[KeyCode]) -> Result<()> {
        let mut result = Ok(());
        let mut pressed = Vec::new();
        for key in keys {
            pressed.push(*key);
            if let Err(error) = self.key(*key, 1) {
                result = Err(error);
                break;
            }
            thread::sleep(Duration::from_millis(30));
        }
        for key in pressed.iter().rev() {
            if let Err(error) = self.key(*key, 0) {
                if result.is_ok() {
                    result = Err(error);
                }
            }
            thread::sleep(Duration::from_millis(30));
        }
        result
    }

    fn type_direct(&mut self, text: &str) -> Result<()> {
        // Plan against the real applied XKB group, never the extension file
        // (which can report the target group before Mutter has applied it).
        if let Ok(actual) = self.keymap.group() {
            self.group = actual;
        }
        let planned = self.keymap.plan_text_in(self.group, text)?;
        for (completed, key) in planned.iter().enumerate() {
            let step = (|this: &mut Self| -> Result<()> {
                if key.shift {
                    this.key(KeyCode(KEY_LEFTSHIFT), 1)?;
                }
                if key.altgr {
                    this.key(KeyCode(KEY_RIGHTALT), 1)?;
                }
                this.key(KeyCode(key.keycode), 1)?;
                this.key(KeyCode(key.keycode), 0)?;
                if key.altgr {
                    this.key(KeyCode(KEY_RIGHTALT), 0)?;
                }
                if key.shift {
                    this.key(KeyCode(KEY_LEFTSHIFT), 0)?;
                }
                Ok(())
            })(self);
            if let Err(error) = step {
                // Remove any characters already typed from this batch so
                // the executor's rollback starts from a clean prefix.
                self.release_injected();
                let _ = self.emit_backspaces(completed);
                return Err(error);
            }
        }
        Ok(())
    }

    /// Emit `count` backspaces in bounded uinput writes, one SYN_REPORT per
    /// key, pausing between chunks so libinput can drain its evdev buffer.
    fn emit_backspaces(&mut self, count: usize) -> Result<()> {
        const BACKSPACES_PER_CHUNK: usize = 4;
        let syn = *SynchronizationEvent::new(SynchronizationCode::SYN_REPORT, 0);
        let mut remaining = count;
        while remaining > 0 {
            let chunk = remaining.min(BACKSPACES_PER_CHUNK);
            let mut burst = Vec::with_capacity(chunk * 3);
            for _ in 0..chunk {
                burst.push(InputEvent::new(EventType::KEY.0, KEY_BACKSPACE, 1));
                burst.push(InputEvent::new(EventType::KEY.0, KEY_BACKSPACE, 0));
                burst.push(syn);
            }
            // VirtualDevice::emit appends one trailing SYN_REPORT.
            self.pace_injected(burst.len() + 1);
            self.virtual_keyboard
                .emit(&burst)
                .map_err(|error| PlatformError::new(format!("uinput: {error}")))?;
            remaining -= chunk;
        }
        Ok(())
    }
}

impl TextInjector for WaylandInput {
    fn prepare_text(&mut self, text: &str) -> Result<()> {
        self.paste_override = false;
        match self.injection {
            InjectionMode::Paste => self.stage_text(text),
            InjectionMode::LayoutSwitch => {
                if let Ok(actual) = self.keymap.group() {
                    self.group = actual;
                }
                let group = self.group;
                match self.keymap.plan_text_in(group, text) {
                    Ok(_) => Ok(()),
                    Err(_) if self.unreachable_paste => {
                        // Delete and retype would fail after the deletion; paste
                        // is layout-independent, but only with consent.
                        self.paste_override = true;
                        self.stage_text(text)
                    }
                    Err(error) => Err(error),
                }
            }
        }
    }

    fn type_text(&mut self, text: &str) -> Result<()> {
        if self.paste_override {
            self.paste_override = false;
            return self.paste_text(text);
        }
        match self.injection {
            InjectionMode::Paste => self.paste_text(text),
            InjectionMode::LayoutSwitch => self.type_direct(text),
        }
    }

    fn send_backspaces(&mut self, count: usize) -> Result<()> {
        if count == 0 {
            return Ok(());
        }
        // Never delete when a new key arrived since the executor's pre-check:
        // the user's key would be swallowed by this burst. Returning Err
        // before any backspace lets the executor leave the field untouched.
        if self.grab_holds == 0 && self.pending_text_input() {
            return Err(PlatformError::new(
                "Wayland input: input pending right before backspaces",
            ));
        }
        // A held Shift would turn the deletes into delete-forward in many
        // applications, and a held Ctrl into delete-word: wait for clean
        // modifiers before the destructive burst.
        self.wait_modifiers_released()?;
        // No settle sleep here: the caller only replaces after the input went
        // idle, so the key that ended the token is already in the field. A
        // sleep would be a window in which the next user key arrives, gets
        // deleted by this burst, and desyncs the agent's mirror.

        // Keys already queued were delivered to the app; keep them for the
        // agent but do not replay them.
        let queued = self.take_pending();
        self.push_back(queued);

        // One uinput write for the whole burst keeps per-key frame boundaries
        // (SYN_REPORT) and minimizes time inside the destructive section.
        self.emit_backspaces(count)
    }

    fn move_caret_left(&mut self, count: usize) -> Result<()> {
        for _ in 0..count {
            if let Err(error) = self.tap(KeyCode::KEY_LEFT) {
                self.release_injected();
                return Err(error);
            }
        }
        Ok(())
    }

    fn move_caret_right(&mut self, count: usize) -> Result<()> {
        for _ in 0..count {
            if let Err(error) = self.tap(KeyCode(KEY_RIGHT)) {
                self.release_injected();
                return Err(error);
            }
        }
        Ok(())
    }

    fn input_pending(&mut self) -> bool {
        // A press that arrived after the switch decision would be deleted by
        // the backspace burst, so the executor checks this before deleting.
        // Under our own EVIOCGRAB those keys never reach the target and are
        // replayed after the transaction, so they must not abort it.
        self.grab_holds == 0 && self.pending_text_input()
    }
}

impl AppContextProvider for WaylandInput {
    fn foreground(&self) -> Result<AppContext> {
        // Snapshot maintained on a background thread: never do an X11
        // round trip on the input thread (XWayland can stall after resume).
        let snapshot = self
            .cached_foreground
            .lock()
            .map(|cache| cache.clone())
            .unwrap_or_default();
        Ok(snapshot)
    }
}

impl SecureInputProvider for WaylandInput {
    fn is_secure(&self) -> Result<bool> {
        // AT-SPI secure-input monitoring lives in the application layer.
        Ok(false)
    }
}

impl Drop for WaylandInput {
    fn drop(&mut self) {
        self.reader_config
            .reader_generation
            .fetch_add(1, Ordering::SeqCst);
        // A key left pressed keeps repeating in the focused application.
        for code in std::mem::take(&mut self.injected) {
            let event = InputEvent::new(EventType::KEY.0, code, 0);
            let _ = self.virtual_keyboard.emit(&[event]);
        }
        while self.grab_holds > 0 {
            self.ungrab();
        }
    }
}

/// `EVIOCGRAB` from `linux/input.h`: `_IOW('E', 0x90, int)`.
const EVIOCGRAB: libc::c_ulong = 0x4004_4590;

/// Hard limit for holding the keyboard during one replacement.
///
/// The watchdog thread releases the grab at this point even if the
/// replacement is stuck, so the keyboard is never blocked for long.
const GRAB_DEADLINE: Duration = Duration::from_millis(1500);

/// Max evdev events (including SYN_REPORT) per pacing window and pause length.
///
/// The kernel evdev per-client ring holds 64 events. At 16 events per 1 ms a
/// compositor stall longer than 4 ms overflowed it and GNOME dropped letters
/// via SYN_DROPPED. With 8 events per 18 ms (~0.44 events/ms) even a 120 ms
/// compositor stall queues at most ~56 events and stays below 64.
const MAX_BURST_EVENTS: usize = 8;
const INJECT_PAUSE_MS: u64 = 18;

/// Release a keyboard grab that outlived its deadline.
///
/// Runs on its own thread: the replacement runs on the input thread, and a
/// bug or blocked target there must not keep the user's keyboard grabbed.
fn start_grab_watchdog(fds: Arc<Mutex<Vec<OwnedFd>>>, deadline: Arc<Mutex<Option<Instant>>>) {
    let _ = thread::Builder::new()
        .name("retype-grab-watchdog".into())
        .spawn(move || loop {
            thread::sleep(Duration::from_millis(5));
            let expired = deadline
                .lock()
                .map(|deadline| deadline.is_some_and(|at| Instant::now() >= at))
                .unwrap_or(false);
            if !expired {
                continue;
            }
            if let Ok(fds) = fds.lock() {
                for fd in fds.iter() {
                    // SAFETY: `fd` is owned by the vector and open for the
                    // whole loop; releasing takes an integer argument.
                    unsafe { libc::ioctl(fd.as_raw_fd(), EVIOCGRAB, 0usize) };
                }
            }
            if let Ok(mut deadline) = deadline.lock() {
                *deadline = None;
            }
            eprintln!("retype: grab watchdog released the keyboard");
        });
}

/// Key codes that only change modifier state.
fn is_modifier(keycode: u16) -> bool {
    matches!(
        keycode,
        KEY_LEFTSHIFT
            | KEY_RIGHTSHIFT
            | KEY_LEFTCTRL
            | KEY_RIGHTCTRL
            | KEY_LEFTALT
            | KEY_RIGHTALT
            | KEY_LEFTMETA
            | KEY_RIGHTMETA
            | KEY_CAPSLOCK
    )
}

/// True when any event is a non-modifier key press.
fn has_text_input(events: &[RawKey]) -> bool {
    events
        .iter()
        .any(|raw| raw.value == 1 && !is_modifier(raw.keycode))
}

/// Physical keys still held, excluding events the backend suppressed.
fn key_is_held(held: &[u16], held_forward: &[RawKey]) -> bool {
    held.iter()
        .any(|keycode| !held_forward.iter().any(|raw| raw.keycode == *keycode))
}

/// Whether an Enter/Tab event must wait for the token decision.
///
/// Press is parked so the daemon can decide the token first. Repeat/release
/// are parked only while that press is still waiting; once the press was
/// forwarded, they must go straight through or the app sees a stuck key / a
/// lost repeat.
fn should_hold_forward(owns_input: bool, raw: &RawKey, held_forward: &[RawKey]) -> bool {
    if !owns_input || !matches!(raw.keycode, KEY_ENTER | KEY_TAB) {
        return false;
    }
    let press_pending = held_forward
        .iter()
        .any(|held| held.keycode == raw.keycode && held.value == 1);
    match raw.value {
        1 => true,
        2 | 0 => press_pending,
        _ => false,
    }
}

/// Merge the keys held back before and during a replacement.
///
/// The result can exceed [`HELD_KEY_QUEUE_LIMIT`] by one drain's worth; it is
/// still returned (in order) and the flag says so, because the events were
/// already captured and dropping them would lose input.
fn merge_held_keys(before: Vec<RawKey>, after: Vec<RawKey>) -> (Vec<RawKey>, bool) {
    let mut keys = before;
    keys.extend(after);
    let over_limit = keys.len() > HELD_KEY_QUEUE_LIMIT;
    (keys, over_limit)
}

/// Modifier state change for a raw key value: press (1), release (0), or
/// `None` for autorepeat (2), which must keep the current state.
fn modifier_change(value: i32) -> Option<bool> {
    match value {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Whether a tracked modifier event should reach the agent, and whether it is
/// a press. Autorepeat (2) is not a release and must not look like a tap.
fn tracked_press(raw: &RawKey) -> Option<bool> {
    match raw.value {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// A device is treated as a keyboard when it can produce ordinary text.
pub fn is_keyboard(keys: &AttributeSetRef<KeyCode>) -> bool {
    keys.contains(KeyCode::KEY_A)
        && keys.contains(KeyCode::KEY_Z)
        && keys.contains(KeyCode::KEY_SPACE)
        && keys.contains(KeyCode::KEY_ENTER)
}

/// Discard events queued on a device without blocking.///
/// The device fd is blocking, so poll with a zero timeout before each read;
/// a plain read would wait for the next key forever.
fn drain_device(fd: &OwnedFd) {
    let mut buffer = [0u8; 4096];
    loop {
        let mut pollfd = libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `pollfd` is a valid local struct and the length is one.
        let ready = unsafe { libc::poll(&mut pollfd, 1, 0) };
        if ready <= 0 {
            break;
        }
        // SAFETY: `fd` is open and `buffer` is a local array whose length is
        // passed, so the kernel writes only inside it.
        let read = unsafe { libc::read(fd.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len()) };
        if read <= 0 {
            break;
        }
    }
}

/// Whether a synthetic press must cycle the key first.
///
/// With input ownership the physical press was already delivered through the
/// same virtual device. A second press of a still-held key is a repeat and
/// produces no character, so the replacement has to cycle it. Modifiers are
/// excluded: their state is tracked separately and cycling one would break
/// the chord being injected.
fn needs_press_cycle(owns_input: bool, held: &[u16], code: u16) -> bool {
    owns_input && held.contains(&code) && !is_modifier(code)
}

/// Whether a synthetic modifier event must be left to the physical key.
///
/// With input ownership the physical press was already delivered by the
/// virtual device. Pressing it again cannot change state, while releasing it
/// would drop a modifier the user is still holding. Such keys are tracked in
/// `injected` only so cleanup does not emit a stray release later.
fn should_defer_modifier(owns_input: bool, held: &[u16], code: u16) -> bool {
    owns_input && held.contains(&code) && is_modifier(code)
}

/// Parse the optional `RETYPE_EVDEV_DEVICES` allowlist (comma/colon separated
/// `/dev/input/eventX` paths). Restricting capture to chosen devices is useful
/// for macro-keyboard setups and lets tests never touch real keyboards.
pub fn device_allowlist_from_env() -> Option<HashSet<PathBuf>> {
    let raw = std::env::var_os("RETYPE_EVDEV_DEVICES")?;
    let list: HashSet<PathBuf> = raw
        .to_string_lossy()
        .split([',', ':'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(PathBuf::from)
        .collect();
    Some(list)
}

fn path_in_allowlist(path: &Path, allowlist: Option<&HashSet<PathBuf>>) -> bool {
    allowlist.is_none_or(|list| list.contains(path))
}

/// Name of the virtual keyboard this backend creates (`RETYPE_UINPUT_NAME`
/// overrides the default, useful for isolated tests with a udev ignore rule).
pub fn virtual_device_name() -> String {
    resolve_virtual_name(std::env::var("RETYPE_UINPUT_NAME").ok())
}

fn resolve_virtual_name(candidate: Option<String>) -> String {
    candidate
        .filter(|name| !name.trim().is_empty() && name.len() <= 70)
        .unwrap_or_else(|| VIRTUAL_DEVICE_NAME.to_string())
}

fn is_selected_keyboard(path: &Path, device: &evdev::Device, config: &ReaderConfig) -> bool {
    if !path_in_allowlist(path, config.allowlist.as_deref()) {
        return false;
    }
    // An explicit `RETYPE_EVDEV_DEVICES` opts into exact devices (isolated
    // tests); otherwise `Retype E2E` keyboards are never captured.
    let explicit = config.allowlist.is_some();
    is_keyboard_device(device, &config.virtual_name, explicit)
}

/// Whether a device is a keyboard worth capturing.
fn is_keyboard_device(
    device: &evdev::Device,
    virtual_name: &str,
    allow_reserved_test: bool,
) -> bool {
    // `Retype E2E` is reserved for isolated test uinput keyboards: a running
    // daemon must never capture them and react by injecting into user windows.
    let reserved_test_name = !allow_reserved_test
        && device
            .name()
            .is_some_and(|name| name.starts_with("Retype E2E"));
    !reserved_test_name
        && device.name() != Some(virtual_name)
        && device.name() != Some(VIRTUAL_DEVICE_NAME)
        && device.supported_keys().is_some_and(is_keyboard)
}

/// Monotonic milliseconds since an arbitrary process-lifetime epoch.
fn mono_ms() -> u64 {
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    EPOCH
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
}

/// Start reading one keyboard into the shared event channel.
///
/// The path is removed from `opened` when the reader stops, so the hotplug
/// watcher reopens a device whose thread died while it is still present.
fn spawn_keyboard(
    path: PathBuf,
    mut device: evdev::Device,
    sender: Sender<RawKey>,
    grab_fds: Arc<Mutex<Vec<OwnedFd>>>,
    opened: Arc<Mutex<HashSet<PathBuf>>>,
    config: &ReaderConfig,
) -> Result<()> {
    let my_generation = config.reader_generation.load(Ordering::SeqCst);
    // Nonblocking fd + poll lets a reader stop cleanly on unplug, daemon
    // drop, or a generation bump (suspend/resume) instead of hanging forever.
    // SAFETY: `device` owns a valid open fd; fcntl takes no pointers.
    unsafe {
        let fd = device.as_raw_fd();
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags >= 0 {
            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }

    let mut grab_raw_fd = None;
    // SAFETY: `device` owns the descriptor and outlives the borrow, which is
    // cloned immediately.
    if let Ok(fd) = unsafe { BorrowedFd::borrow_raw(device.as_raw_fd()) }.try_clone_to_owned() {
        if let Ok(mut fds) = grab_fds.lock() {
            // SAFETY: `fd` is the owned duplicate and EVIOCGRAB takes an
            // integer argument.
            if config.owns_input && unsafe { libc::ioctl(fd.as_raw_fd(), EVIOCGRAB, 1usize) } == 0 {
                drain_device(&fd);
            }
            grab_raw_fd = Some(fd.as_raw_fd());
            fds.push(fd);
        }
    }
    let thread_path = path.clone();
    let thread_grab_fds = Arc::clone(&grab_fds);
    let thread_gen = Arc::clone(&config.reader_generation);
    let thread_last_key_ms = Arc::clone(&config.last_key_ms);
    thread::Builder::new()
        .name(format!("retype-evdev-{}", path.display()))
        .spawn(move || {
            let debug = std::env::var_os("RETYPE_DEBUG").is_some();
            'reader: loop {
                if thread_gen.load(Ordering::Relaxed) != my_generation {
                    break;
                }
                let mut pollfd = libc::pollfd {
                    fd: device.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: pollfd points to a valid local array for its lifetime.
                let ready = unsafe { libc::poll(&mut pollfd, 1, 500) };
                if thread_gen.load(Ordering::Relaxed) != my_generation {
                    break;
                }
                if ready < 0 {
                    let err = std::io::Error::last_os_error();
                    if err.kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    break;
                }
                if ready == 0 {
                    continue;
                }
                if pollfd.revents & libc::POLLNVAL != 0 {
                    break;
                }
                // Drain every available batch until EAGAIN like libinput: one
                // fetch_events() reads at most 32 events and a busy keyboard
                // ring buffer holds only 64 before dropping input.
                loop {
                    let events = match device.fetch_events() {
                        Ok(events) => events,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(_) => break 'reader,
                    };
                    for event in events {
                        if event.event_type() != EventType::KEY {
                            continue;
                        }
                        if debug {
                            let lag = std::time::SystemTime::now()
                                .duration_since(event.timestamp())
                                .unwrap_or_default();
                            eprintln!("retype: evdev lag {} us", lag.as_micros());
                        }
                        let key = RawKey {
                            keycode: event.code(),
                            value: event.value(),
                        };
                        if thread_gen.load(Ordering::Relaxed) != my_generation {
                            break 'reader;
                        }
                        thread_last_key_ms.store(mono_ms(), Ordering::Relaxed);
                        if sender.send(key).is_err() {
                            break 'reader;
                        }
                    }
                }
            }
            if thread_gen.load(Ordering::Relaxed) == my_generation {
                if let Ok(mut open) = opened.lock() {
                    open.remove(&thread_path);
                }
                if let Some(raw) = grab_raw_fd {
                    if let Ok(mut fds) = thread_grab_fds.lock() {
                        fds.retain(|fd| fd.as_raw_fd() != raw);
                    }
                }
            }
        })
        .map_err(|error| PlatformError::new(error.to_string()))?;
    Ok(())
}

/// Enumerate and spawn readers for all not-yet-open selected keyboards.
fn spawn_allowed_keyboards(
    sender: &Sender<RawKey>,
    opened: &Arc<Mutex<HashSet<PathBuf>>>,
    grab_fds: &Arc<Mutex<Vec<OwnedFd>>>,
    config: &ReaderConfig,
) -> usize {
    let mut spawned = 0usize;
    for (path, device) in evdev::enumerate() {
        if !is_selected_keyboard(&path, &device, config) {
            continue;
        }
        let inserted = opened
            .lock()
            .map(|mut open| open.insert(path.clone()))
            .unwrap_or(false);
        if !inserted {
            continue;
        }
        if spawn_keyboard(
            path.clone(),
            device,
            sender.clone(),
            Arc::clone(grab_fds),
            Arc::clone(opened),
            config,
        )
        .is_ok()
        {
            spawned += 1;
        } else if let Ok(mut open) = opened.lock() {
            open.remove(&path);
        }
    }
    spawned
}

/// How often to look for keyboards plugged in after startup.
const HOTPLUG_INTERVAL: Duration = Duration::from_secs(2);

/// Whether a keyboard reader may be restarted now, recording the attempt.
fn may_restart(attempts: &mut Vec<Instant>, now: Instant) -> bool {
    attempts.retain(|attempt| now.duration_since(*attempt) < READER_RETRY_WINDOW);
    if attempts.len() >= READER_RETRY_LIMIT {
        return false;
    }
    attempts.push(now);
    true
}

/// Pick up keyboards that appear later, so a new device does not need a
/// daemon restart.
fn watch_keyboards(
    sender: Sender<RawKey>,
    opened: Arc<Mutex<HashSet<PathBuf>>>,
    grab_fds: Arc<Mutex<Vec<OwnedFd>>>,
    readers_exhausted: Arc<AtomicBool>,
    spawn_lock: Arc<Mutex<()>>,
    config: ReaderConfig,
) {
    let _ = thread::Builder::new()
        .name("retype-evdev-watch".into())
        .spawn(move || {
            let mut attempts: HashMap<PathBuf, Vec<Instant>> = HashMap::new();
            let mut seen_generation = config.reader_generation.load(Ordering::SeqCst);
            loop {
                thread::sleep(HOTPLUG_INTERVAL);
                let current_gen = config.reader_generation.load(Ordering::SeqCst);
                if current_gen != seen_generation {
                    attempts.clear();
                    seen_generation = current_gen;
                }
                let _spawn_guard = spawn_lock.lock().unwrap_or_else(|err| err.into_inner());
                let found: Vec<(PathBuf, evdev::Device)> = evdev::enumerate()
                    .filter(|(path, device)| is_selected_keyboard(path, device, &config))
                    .collect();
                let present: HashSet<PathBuf> =
                    found.iter().map(|(path, _)| path.clone()).collect();
                attempts.retain(|path, _| present.contains(path));
                if let Ok(mut open) = opened.lock() {
                    open.retain(|path| present.contains(path));
                }

                let mut active_open = 0usize;
                for (path, device) in found {
                    let already_open = opened
                        .lock()
                        .map(|open| open.contains(&path))
                        .unwrap_or(true);
                    if already_open {
                        active_open += 1;
                        continue;
                    }
                    let tries = attempts.entry(path.clone()).or_default();
                    if !may_restart(tries, Instant::now()) {
                        eprintln!(
                            "retype: keyboard {} keeps failing; skipping only this device",
                            path.display()
                        );
                        continue;
                    }
                    if let Ok(mut open) = opened.lock() {
                        open.insert(path.clone());
                    }
                    if spawn_keyboard(
                        path.clone(),
                        device,
                        sender.clone(),
                        Arc::clone(&grab_fds),
                        Arc::clone(&opened),
                        &config,
                    )
                    .is_err()
                    {
                        if let Ok(mut open) = opened.lock() {
                            open.remove(&path);
                        }
                    } else {
                        active_open += 1;
                    }
                }
                readers_exhausted.store(!present.is_empty() && active_open == 0, Ordering::Relaxed);
            }
        });
}

/// Read CLIPBOARD on a short-lived helper thread with a hard timeout.
fn read_clipboard_bounded(timeout: Duration) -> Option<String> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("retype-clip-read".into())
        .spawn(move || {
            let text = SystemClipboard::open()
                .ok()
                .and_then(|mut clipboard| clipboard.get_text().ok().flatten());
            let _ = tx.send(text);
        })
        .ok()?;
    rx.recv_timeout(timeout).ok().flatten()
}

fn create_virtual_keyboard(codes: &[u16], name: &str) -> Result<VirtualDevice> {
    let mut keys = AttributeSet::<KeyCode>::new();
    for code in codes {
        keys.insert(KeyCode(*code));
    }
    VirtualDevice::builder()
        .and_then(|builder| builder.name(name).with_keys(&keys)?.build())
        .map_err(|error| PlatformError::new(format!("uinput: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injection_rate_survives_120ms_compositor_stall() {
        // Simulate compositor not reading for `stall_ms` while we emit back-to-back
        // key events of `per_key` evdev events (4 = press, SYN, release, SYN).
        for per_key in [4usize, 6, 8] {
            for stall_ms in [50u64, 100, 120] {
                let mut t_ms = 0.0f64;
                let mut in_window = 0usize;
                let mut total_emitted = 0usize;
                while t_ms < stall_ms as f64 {
                    if in_window > 0 && in_window + per_key > MAX_BURST_EVENTS {
                        t_ms += INJECT_PAUSE_MS as f64;
                        in_window = 0;
                        if t_ms >= stall_ms as f64 {
                            break;
                        }
                    }
                    in_window += per_key;
                    total_emitted += per_key;
                    t_ms += 0.05; // uinput write syscall cost (~50 us)
                }
                assert!(
                    total_emitted <= 64,
                    "evdev ring of 64 overflows after {stall_ms}ms stall with {per_key}-event keys: emitted {total_emitted}"
                );
            }
        }
        assert!(GRAB_DEADLINE >= Duration::from_millis(1500));
    }

    /// Russian `е` shares the English `t` keycode; it is the letter from the
    /// report that a replacement dropped.
    const KEY_T: u16 = 20;

    #[test]
    fn reader_restarts_are_bounded_and_expire() {
        let start = Instant::now();
        let mut attempts = Vec::new();
        for step in 0..READER_RETRY_LIMIT {
            assert!(may_restart(
                &mut attempts,
                start + Duration::from_secs(step as u64)
            ));
        }
        assert!(!may_restart(&mut attempts, start + Duration::from_secs(10)));
        // The window has passed, so the old failures no longer count.
        assert!(may_restart(
            &mut attempts,
            start + READER_RETRY_WINDOW + Duration::from_secs(1)
        ));
    }

    #[test]
    fn function_keys_map_from_evdev_codes() {
        assert_eq!(function_key(59), Some(1));
        assert_eq!(function_key(68), Some(10));
        assert_eq!(function_key(87), Some(11));
        assert_eq!(function_key(88), Some(12));
        assert_eq!(function_key(183), Some(13));
        assert_eq!(function_key(194), Some(24));
        assert_eq!(function_key(60), Some(2));
        assert_eq!(function_key(KEY_PAUSE), None);
        assert_eq!(function_key(30), None);
    }

    #[test]
    fn held_key_queue_rejects_overflow_and_preserves_order() {
        let before: Vec<RawKey> = (0..HELD_KEY_QUEUE_LIMIT)
            .map(|keycode| RawKey {
                keycode: keycode as u16,
                value: 1,
            })
            .collect();
        let after = vec![RawKey {
            keycode: 999,
            value: 1,
        }];
        let (keys, over_limit) = merge_held_keys(before.clone(), after);
        assert!(over_limit);
        assert_eq!(keys.len(), HELD_KEY_QUEUE_LIMIT + 1);

        let (keys, over_limit) = merge_held_keys(
            before[..2].to_vec(),
            vec![
                RawKey {
                    keycode: 30,
                    value: 1,
                },
                RawKey {
                    keycode: 31,
                    value: 1,
                },
            ],
        );
        assert!(!over_limit);
        assert_eq!(keys[0].keycode, before[0].keycode);
        assert_eq!(keys[1].keycode, before[1].keycode);
        assert_eq!(keys[2].keycode, 30);
        assert_eq!(keys[3].keycode, 31);
    }

    #[test]
    fn only_a_pending_press_parks_its_release() {
        let key = |keycode: u16, value: i32| RawKey { keycode, value };
        let press = key(KEY_ENTER, 1);
        assert!(should_hold_forward(true, &press, &[]));
        assert!(should_hold_forward(true, &key(KEY_ENTER, 2), &[press]));
        assert!(should_hold_forward(true, &key(KEY_ENTER, 0), &[press]));
        assert!(!should_hold_forward(true, &key(KEY_ENTER, 0), &[]));
        assert!(!should_hold_forward(
            true,
            &key(KEY_ENTER, 0),
            &[key(KEY_ENTER, 0)]
        ));
        assert!(!should_hold_forward(true, &key(30, 1), &[]));
        assert!(!should_hold_forward(false, &press, &[]));
    }

    #[test]
    fn synthetic_press_cycles_only_held_regular_keys() {
        assert!(needs_press_cycle(true, &[KEY_T], KEY_T));
        assert!(!needs_press_cycle(false, &[KEY_T], KEY_T));
        assert!(!needs_press_cycle(true, &[], KEY_T));
        assert!(!needs_press_cycle(true, &[KEY_LEFTSHIFT], KEY_LEFTSHIFT));
    }

    #[test]
    fn synthetic_modifier_is_deferred_only_while_physically_held() {
        assert!(should_defer_modifier(true, &[KEY_LEFTSHIFT], KEY_LEFTSHIFT));
        assert!(!should_defer_modifier(
            false,
            &[KEY_LEFTSHIFT],
            KEY_LEFTSHIFT
        ));
        assert!(!should_defer_modifier(true, &[], KEY_LEFTSHIFT));
        assert!(!should_defer_modifier(true, &[KEY_T], KEY_T));
    }

    #[test]
    fn held_key_ignores_keys_suppressed_by_the_backend() {
        let forward = vec![
            RawKey {
                keycode: KEY_ENTER,
                value: 1,
            },
            RawKey {
                keycode: KEY_TAB,
                value: 0,
            },
        ];
        assert!(!key_is_held(&[KEY_ENTER, KEY_TAB], &forward));
        assert!(key_is_held(&[KEY_ENTER, KEY_LEFTSHIFT], &forward));
        assert!(key_is_held(&[KEY_LEFTSHIFT], &[]));
    }

    #[test]
    fn text_input_ignores_modifiers() {
        let key = |keycode: u16, value: i32| RawKey { keycode, value };
        assert!(!has_text_input(&[]));
        assert!(!has_text_input(&[key(KEY_LEFTSHIFT, 1)]));
        assert!(!has_text_input(&[key(KEY_LEFTSHIFT, 0)]));
        assert!(!has_text_input(&[
            key(KEY_LEFTCTRL, 1),
            key(KEY_CAPSLOCK, 1)
        ]));
        assert!(has_text_input(&[key(30, 1)])); // KEY_A press
        assert!(!has_text_input(&[key(30, 0)])); // KEY_A release
        assert!(has_text_input(&[key(KEY_LEFTSHIFT, 1), key(KEY_SPACE, 1)]));
    }

    #[test]
    fn autorepeat_keeps_modifier_state() {
        let mut state = ModifierState::default();
        for value in [1, 2, 2, 2] {
            if let Some(down) = modifier_change(value) {
                state.update(KEY_LEFTSHIFT, down);
            }
        }
        assert!(state.shift, "autorepeat must not release Shift");
        state.update(KEY_LEFTSHIFT, modifier_change(0).unwrap());
        assert!(!state.shift);
    }

    #[test]
    fn modifier_autorepeat_is_not_a_release_or_tap() {
        let key = |value| RawKey {
            keycode: KEY_RIGHTSHIFT,
            value,
        };
        assert_eq!(tracked_press(&key(1)), Some(true));
        assert_eq!(tracked_press(&key(0)), Some(false));
        assert_eq!(tracked_press(&key(2)), None);
    }

    #[test]
    fn keyboard_detection_requires_text_keys() {
        let mut keys = AttributeSet::<KeyCode>::new();
        keys.insert(KeyCode::KEY_A);
        keys.insert(KeyCode::KEY_Z);
        keys.insert(KeyCode::KEY_SPACE);
        assert!(!is_keyboard(&keys));
        keys.insert(KeyCode::KEY_ENTER);
        assert!(is_keyboard(&keys));
    }

    #[test]
    #[ignore = "requires input-device access"]
    fn live_open_succeeds_with_access() {
        if !InputAccess::detect().is_ready() {
            return;
        }
        if let Err(error) = WaylandInput::open() {
            panic!("{error}");
        }
    }

    #[test]
    #[ignore = "requires a graphical clipboard"]
    fn clipboard_round_trip() {
        let mut clipboard = arboard::Clipboard::new().unwrap();
        let previous = clipboard.get_text().ok();
        clipboard
            .set_text("retype-clipboard-test".to_string())
            .unwrap();
        assert_eq!(clipboard.get_text().unwrap(), "retype-clipboard-test");
        match previous {
            Some(previous) => clipboard.set_text(previous).unwrap(),
            None => clipboard.clear().unwrap(),
        }
    }

    #[test]
    fn open_fails_cleanly_without_access() {
        if InputAccess::detect().is_ready() {
            return;
        }
        let Err(error) = WaylandInput::open() else {
            return;
        };
        assert!(error.to_string().contains("input-access request"));
    }

    #[test]
    fn allowlist_restricts_selected_paths() {
        let a = PathBuf::from("/dev/input/event10");
        let b = PathBuf::from("/dev/input/event11");
        assert!(path_in_allowlist(&a, None));
        let list: HashSet<PathBuf> = [a.clone()].into_iter().collect();
        assert!(path_in_allowlist(&a, Some(&list)));
        assert!(!path_in_allowlist(&b, Some(&list)));
    }

    #[test]
    fn virtual_name_override_is_bounded_and_defaults_cleanly() {
        assert_eq!(resolve_virtual_name(None), VIRTUAL_DEVICE_NAME);
        assert_eq!(resolve_virtual_name(Some("".into())), VIRTUAL_DEVICE_NAME);
        assert_eq!(
            resolve_virtual_name(Some("Retype E2E VKB".into())),
            "Retype E2E VKB"
        );
        assert_eq!(
            resolve_virtual_name(Some("x".repeat(100))),
            VIRTUAL_DEVICE_NAME
        );
    }
}
