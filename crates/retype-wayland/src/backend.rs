//! Privileged evdev capture and uinput injection.
//!
//! This backend bypasses the Wayland compositor: it reads physical keyboards
//! and emits through a virtual keyboard. That is why it requires explicit
//! device access and why it can see everything, including passwords.

use std::collections::VecDeque;
use std::os::fd::{AsRawFd, RawFd};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, AttributeSetRef, EventType, InputEvent, KeyCode};
use retype_linux::clipboard::SystemClipboard;
use retype_platform::{
    restore_clipboard, AppContext, AppContextProvider, Clipboard as _, InjectionMode,
    InputEvent as PlatformInputEvent, Key, KeyCapture, KeyEvent, LayoutController, LayoutInfo,
    LayoutSwitchShortcut, Modifier, PasteShortcut, PlatformError, Result, SecureInputProvider,
    TextInjector,
};

use crate::access::InputAccess;
use crate::keymap::WaylandKeymap;
use crate::layout_group;
use crate::modifiers::{ModifierState, TrackedKey};

pub const VIRTUAL_DEVICE_NAME: &str = "Retype virtual keyboard";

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
const KEY_LEFTMETA: u16 = 125;
const KEY_LEFTALT: u16 = 56;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_LEFTCTRL: u16 = 29;
const KEY_K: u16 = 37;
const KEY_V: u16 = 47;
const KEY_INSERT: u16 = 110;

/// A key event as delivered by evdev.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawKey {
    pub keycode: u16,
    pub value: i32,
}

/// Privileged Wayland input backend.
pub struct WaylandInput {
    receiver: Receiver<RawKey>,
    /// Events moved out of the channel and waiting to be processed again.
    pending: VecDeque<RawKey>,
    /// Whether the physical keyboards are grabbed, so the app only receives
    /// what this backend forwards.
    grabbed: bool,
    /// Decides whether a captured event is forwarded now or held.
    queue: ForwardQueue,
    virtual_keyboard: VirtualDevice,
    keymap: WaylandKeymap,
    modifiers: ModifierState,
    group: usize,
    last_group_check: Instant,
    pending_text: Option<String>,
    /// Text Retype last staged in the clipboard for a paste.
    staged_text: Option<String>,
    /// Clipboard text from before the first staging, restored after the paste.
    previous_clipboard: Option<String>,
    paste_shortcut: PasteShortcut,
    injection: InjectionMode,
    layout_switch: LayoutSwitchShortcut,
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
        let (sender, receiver) = mpsc::channel();

        let mut keyboards: Vec<(std::path::PathBuf, evdev::Device)> = Vec::new();
        for (path, device) in evdev::enumerate() {
            if device.name() == Some(VIRTUAL_DEVICE_NAME) {
                continue;
            }
            let Some(keys) = device.supported_keys() else {
                continue;
            };
            if !is_keyboard(keys) {
                continue;
            }
            keyboards.push((path, device));
        }
        if keyboards.is_empty() {
            return Err(PlatformError::new(
                "Wayland input: no readable keyboard devices",
            ));
        }

        // Own the input path when possible: while a replacement is injected the
        // focused app must not also receive the user's keys.
        let mut grabbed = true;
        for (_, device) in &keyboards {
            if !grab_device(device) {
                grabbed = false;
            }
        }
        if !grabbed {
            for (_, device) in &keyboards {
                unsafe { libc::ioctl(device.as_raw_fd(), EVIOCGRAB, 0usize) };
            }
        }

        for (path, mut device) in keyboards {
            let sender = sender.clone();
            thread::Builder::new()
                .name(format!("retype-evdev-{}", path.display()))
                .spawn(move || loop {
                    let Ok(events) = device.fetch_events() else {
                        return;
                    };
                    for event in events {
                        if event.event_type() != EventType::KEY {
                            continue;
                        }
                        let key = RawKey {
                            keycode: event.code(),
                            value: event.value(),
                        };
                        if sender.send(key).is_err() {
                            return;
                        }
                    }
                })
                .map_err(|error| PlatformError::new(error.to_string()))?;
        }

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
            KEY_INSERT,
            KEY_SPACE,
            KEY_K,
            KEY_RIGHT,
        ]);
        let virtual_keyboard = create_virtual_keyboard(&virtual_keys)?;

        Ok(Self {
            receiver,
            pending: VecDeque::new(),
            grabbed,
            queue: ForwardQueue::default(),
            virtual_keyboard,
            keymap,
            modifiers: ModifierState::default(),
            group,
            last_group_check: Instant::now() - Duration::from_secs(1),
            pending_text: None,
            staged_text: None,
            previous_clipboard: None,
            paste_shortcut: PasteShortcut::CtrlV,
            injection: InjectionMode::Paste,
            layout_switch: LayoutSwitchShortcut::SuperSpace,
        })
    }

    /// Block until the next translated key event.
    pub fn next_key(&mut self) -> Result<KeyEvent> {
        loop {
            let raw = match self.pending.pop_front() {
                Some(raw) => raw,
                None => self
                    .receiver
                    .recv()
                    .map_err(|_| PlatformError::new("Wayland input: capture stopped"))?,
            };

            // When the keyboards are grabbed the app only sees what we
            // forward; during a replacement events are held and replayed.
            if self.grabbed && self.queue.push(raw) {
                self.emit(raw)?;
            }

            self.refresh_group();

            let pressed = raw.value == 1;
            if let Some(tracked) = self.modifiers.update(raw.keycode, pressed) {
                if tracked == TrackedKey::CapsLock || !pressed {
                    continue;
                }
                let modifier = match tracked {
                    TrackedKey::Shift => Modifier::Shift,
                    TrackedKey::Ctrl => Modifier::Ctrl,
                    TrackedKey::Alt => Modifier::Alt,
                    TrackedKey::Meta => Modifier::Meta,
                    TrackedKey::CapsLock => unreachable!(),
                };
                return Ok(self.event(Key::Modifier(modifier), true));
            }

            // Only key presses matter to the agent; releases update modifiers.
            if !pressed {
                continue;
            }

            let key = match raw.keycode {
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
                _ => match self.keymap.char_for(
                    raw.keycode,
                    self.modifiers.shift,
                    self.modifiers.caps_lock,
                    self.group,
                ) {
                    Some(c) => Key::Char(c),
                    None => Key::Other,
                },
            };
            return Ok(self.event(key, true));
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

    /// Put inspected events back at the end of the queue, after anything that
    /// was already waiting.
    pub fn push_back(&mut self, events: Vec<RawKey>) {
        for raw in events {
            self.pending.push_back(raw);
        }
    }

    /// Whether this backend owns the input path (keyboards grabbed).
    pub fn owns_input(&self) -> bool {
        self.grabbed
    }

    /// Stop forwarding keys to the application until [`end_hold`] runs.
    ///
    /// Used around a replacement: the app must not receive the user's keys
    /// while backspaces and the paste are injected.
    pub fn begin_hold(&mut self) {
        self.queue.begin_hold();
    }

    /// Forward held events in order and return them so the agent can process
    /// them as normal input afterwards.
    pub fn end_hold(&mut self) -> Vec<RawKey> {
        let held = self.queue.end_hold();
        if self.grabbed {
            for raw in &held {
                let _ = self.emit(*raw);
            }
        }
        held
    }

    fn emit(&mut self, raw: RawKey) -> Result<()> {
        let event = InputEvent::new(EventType::KEY.0, raw.keycode, raw.value);
        self.virtual_keyboard
            .emit(&[event])
            .map_err(|error| PlatformError::new(format!("uinput: {error}")))
    }

    /// Put text into the clipboard and remember the previous contents.
    ///
    /// Called before any text is deleted, so a clipboard failure cannot
    /// destroy the typed word.
    pub fn stage_text(&mut self, text: &str) -> Result<()> {
        let mut clipboard = SystemClipboard::open()?;
        let current = clipboard.get_text().ok().flatten();
        // A previous stage may still be waiting for its restore; keep the
        // original clipboard text instead of saving our own staged text.
        if self.staged_text.as_deref() != current.as_deref() {
            self.previous_clipboard = current;
        }
        clipboard.set_text(text)?;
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

    /// Paste text through the clipboard and a synthetic paste chord.
    pub fn paste_text(&mut self, text: &str) -> Result<()> {
        if self.pending_text.as_deref() != Some(text) {
            self.stage_text(text)?;
        }

        // Short delays make the chord reliable in toolkits that process
        // press/release events asynchronously.
        match self.paste_shortcut {
            PasteShortcut::CtrlV => {
                self.chord(&[KeyCode::KEY_LEFTCTRL], KeyCode::KEY_V)?;
            }
            PasteShortcut::CtrlShiftV => {
                self.chord(
                    &[KeyCode::KEY_LEFTCTRL, KeyCode::KEY_LEFTSHIFT],
                    KeyCode::KEY_V,
                )?;
            }
            PasteShortcut::ShiftInsert => {
                self.chord(&[KeyCode::KEY_LEFTSHIFT], KeyCode::KEY_INSERT)?;
            }
        }

        // Terminal paste shortcuts often leave the pasted text selected.
        // Right collapses a selection to its end and is a no-op at end of line.
        if matches!(
            self.paste_shortcut,
            PasteShortcut::CtrlShiftV | PasteShortcut::ShiftInsert
        ) {
            // Let the app consume the paste before moving the caret.
            thread::sleep(Duration::from_millis(150));
            self.tap(KeyCode(KEY_RIGHT))?;
        }

        // The clipboard is shared: the target reads it while handling the
        // paste. Do not return (and let the next replacement stage new text)
        // until it has had time to consume it.
        thread::sleep(Duration::from_millis(120));

        self.pending_text = None;
        let staged = text.to_string();
        let previous = self.previous_clipboard.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(1500));
            if let Ok(mut clipboard) = SystemClipboard::open() {
                let _ = restore_clipboard(&mut clipboard, &staged, previous.as_deref());
            }
        });
        Ok(())
    }

    /// Block until every held modifier is released.
    ///
    /// Key events read while waiting are discarded. This is used after a
    /// chord is pressed so the injected paste is not modified by a still-held
    /// Shift.
    pub fn wait_modifiers_released(&mut self) -> Result<()> {
        while self.modifiers.any() {
            let raw = match self.pending.pop_front() {
                Some(raw) => raw,
                None => self
                    .receiver
                    .recv()
                    .map_err(|_| PlatformError::new("Wayland input: capture stopped"))?,
            };
            if self.grabbed {
                self.emit(raw)?;
            }
            self.modifiers.update(raw.keycode, raw.value == 1);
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
        for modifier in modifiers {
            self.key(*modifier, 1)?;
            thread::sleep(Duration::from_millis(5));
        }
        self.key(key, 1)?;
        thread::sleep(Duration::from_millis(10));
        self.key(key, 0)?;
        for modifier in modifiers.iter().rev() {
            thread::sleep(Duration::from_millis(5));
            self.key(*modifier, 0)?;
        }
        Ok(())
    }

    fn tap(&mut self, code: KeyCode) -> Result<()> {
        self.key(code, 1)?;
        self.key(code, 0)
    }

    fn key(&mut self, code: KeyCode, value: i32) -> Result<()> {
        let event = InputEvent::new(EventType::KEY.0, code.code(), value);
        self.virtual_keyboard
            .emit(&[event])
            .map_err(|error| PlatformError::new(format!("uinput: {error}")))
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
                    // The compositor ignored the synthetic shortcut. Clipboard
                    // paste does not depend on the layout, so degrade instead
                    // of failing every conversion for the rest of the session.
                    self.injection = InjectionMode::Paste;
                    eprintln!("retype: layout switch unavailable; falling back to clipboard paste");
                    if self.layouts()?.iter().any(|layout| layout.id == id) {
                        Ok(())
                    } else {
                        Err(error)
                    }
                }
            },
        }
    }
}

impl WaylandInput {
    fn refresh_group(&mut self) {
        if self.last_group_check.elapsed() < Duration::from_millis(200) {
            return;
        }
        self.last_group_check = Instant::now();
        if let Some(group) = layout_group::current_group() {
            self.group = group;
        } else if let Ok(group) = self.keymap.group() {
            self.group = group;
        }
    }

    fn current_group(&self) -> Result<usize> {
        if let Some(group) = layout_group::current_group() {
            Ok(group)
        } else {
            self.keymap.group()
        }
    }

    fn switch_to_group(&mut self, id: &str) -> Result<()> {
        let target: usize = id
            .parse()
            .map_err(|_| PlatformError::new(format!("invalid layout id `{id}`")))?;
        if self.current_group()? == target {
            return Ok(());
        }
        for _ in 0..3 {
            self.send_layout_shortcut()?;
            let deadline = Instant::now() + Duration::from_millis(500);
            while Instant::now() < deadline {
                if self.current_group()? == target {
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(20));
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
    fn layout_chord(&mut self, modifiers: &[KeyCode], key: KeyCode) -> Result<()> {
        for modifier in modifiers {
            self.key(*modifier, 1)?;
            thread::sleep(Duration::from_millis(30));
        }
        self.key(key, 1)?;
        thread::sleep(Duration::from_millis(60));
        self.key(key, 0)?;
        thread::sleep(Duration::from_millis(30));
        for modifier in modifiers.iter().rev() {
            self.key(*modifier, 0)?;
            thread::sleep(Duration::from_millis(30));
        }
        Ok(())
    }

    fn modifier_combo(&mut self, keys: &[KeyCode]) -> Result<()> {
        for key in keys {
            self.key(*key, 1)?;
            thread::sleep(Duration::from_millis(30));
        }
        for key in keys.iter().rev() {
            self.key(*key, 0)?;
            thread::sleep(Duration::from_millis(30));
        }
        Ok(())
    }

    fn type_direct(&mut self, text: &str) -> Result<()> {
        for key in self.keymap.plan_text(text)? {
            if key.shift {
                self.key(KeyCode(KEY_LEFTSHIFT), 1)?;
            }
            self.key(KeyCode(key.keycode), 1)?;
            self.key(KeyCode(key.keycode), 0)?;
            if key.shift {
                self.key(KeyCode(KEY_LEFTSHIFT), 0)?;
            }
        }
        Ok(())
    }
}

impl TextInjector for WaylandInput {
    fn prepare_text(&mut self, text: &str) -> Result<()> {
        match self.injection {
            InjectionMode::Paste => self.stage_text(text),
            InjectionMode::LayoutSwitch => Ok(()),
        }
    }

    fn type_text(&mut self, text: &str) -> Result<()> {
        match self.injection {
            InjectionMode::Paste => self.paste_text(text),
            InjectionMode::LayoutSwitch => self.type_direct(text),
        }
    }

    fn send_backspaces(&mut self, count: usize) -> Result<()> {
        for _ in 0..count {
            self.tap(KeyCode::KEY_BACKSPACE)?;
        }
        Ok(())
    }
}

impl AppContextProvider for WaylandInput {
    fn foreground(&self) -> Result<AppContext> {
        // Best effort: the XWayland foreground window. Native Wayland windows
        // are not visible here.
        self.keymap.x11().foreground()
    }
}

impl SecureInputProvider for WaylandInput {
    fn is_secure(&self) -> Result<bool> {
        // AT-SPI secure-input monitoring lives in the application layer.
        Ok(false)
    }
}

/// `EVIOCGRAB` from `linux/input.h`: `_IOW('E', 0x90, int)`.
const EVIOCGRAB: libc::c_ulong = 0x4004_4590;
/// `EVIOCGKEY(KEY_MAX/8+1)` from `linux/input.h`.
const EVIOCGKEY: libc::c_ulong = 0x8060_4518;
/// Size of the key-state bitmap (`KEY_MAX / 8 + 1`).
const KEY_STATE_LEN: usize = 96;

/// Decides whether a captured key event is forwarded now or held until a
/// replacement finishes.
#[derive(Debug, Default)]
struct ForwardQueue {
    holding: bool,
    held: Vec<RawKey>,
}

impl ForwardQueue {
    /// Returns true when the event should be forwarded immediately.
    fn push(&mut self, raw: RawKey) -> bool {
        if self.holding {
            self.held.push(raw);
            false
        } else {
            true
        }
    }

    fn begin_hold(&mut self) {
        self.holding = true;
    }

    fn end_hold(&mut self) -> Vec<RawKey> {
        self.holding = false;
        std::mem::take(&mut self.held)
    }
}

/// Grab one keyboard after waiting for a neutral key state and draining
/// events queued before the grab.
fn grab_device(device: &evdev::Device) -> bool {
    let fd = device.as_raw_fd();
    if !wait_for_neutral_keys(fd) {
        return false;
    }
    if unsafe { libc::ioctl(fd, EVIOCGRAB, 1usize) } != 0 {
        return false;
    }
    drain_events(fd);
    true
}

/// Wait until no key is held, so no key-up is left behind after the grab.
fn wait_for_neutral_keys(fd: RawFd) -> bool {
    let mut state = [0u8; KEY_STATE_LEN];
    for _ in 0..200 {
        if unsafe { libc::ioctl(fd, EVIOCGKEY, state.as_mut_ptr()) } < 0 {
            return false;
        }
        if state.iter().all(|byte| *byte == 0) {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Discard events that were queued before the grab.
fn drain_events(fd: RawFd) {
    loop {
        let mut pollfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        if unsafe { libc::poll(&mut pollfd, 1, 0) } <= 0 {
            return;
        }
        let mut buffer = [0u8; 32];
        let read =
            unsafe { libc::read(fd, buffer.as_mut_ptr() as *mut libc::c_void, buffer.len()) };
        if read <= 0 {
            return;
        }
    }
}

/// A device is treated as a keyboard when it can produce ordinary text.
pub fn is_keyboard(keys: &AttributeSetRef<KeyCode>) -> bool {
    keys.contains(KeyCode::KEY_A)
        && keys.contains(KeyCode::KEY_Z)
        && keys.contains(KeyCode::KEY_SPACE)
        && keys.contains(KeyCode::KEY_ENTER)
}

fn create_virtual_keyboard(codes: &[u16]) -> Result<VirtualDevice> {
    let mut keys = AttributeSet::<KeyCode>::new();
    for code in codes {
        keys.insert(KeyCode(*code));
    }
    VirtualDevice::builder()
        .and_then(|builder| builder.name(VIRTUAL_DEVICE_NAME).with_keys(&keys)?.build())
        .map_err(|error| PlatformError::new(format!("uinput: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_events_are_returned_in_order() {
        let mut queue = ForwardQueue::default();
        assert!(queue.push(RawKey {
            keycode: 30,
            value: 1
        }));

        queue.begin_hold();
        assert!(!queue.push(RawKey {
            keycode: 31,
            value: 1
        }));
        assert!(!queue.push(RawKey {
            keycode: 31,
            value: 0
        }));

        assert_eq!(
            queue.end_hold(),
            [
                RawKey {
                    keycode: 31,
                    value: 1
                },
                RawKey {
                    keycode: 31,
                    value: 0
                },
            ]
        );
        assert!(queue.push(RawKey {
            keycode: 32,
            value: 1
        }));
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
}
