//! Low-level keyboard capture for Windows.
//!
//! The hook runs on a dedicated thread with a message pump. Events are sent to
//! the owning [`WindowsKeyCapture`] through a channel. Injected events are
//! ignored using the `LLKHF_INJECTED` flag.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::thread::{self, JoinHandle};

use retype_platform::{InputEvent, Key, KeyCapture, KeyEvent, PlatformError, Result};
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, RegisterHotKey, ToUnicodeEx,
    UnregisterHotKey, VK_CAPITAL, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
    VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, PostThreadMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
    LLKHF_LOWER_IL_INJECTED, LLMHF_INJECTED, LLMHF_LOWER_IL_INJECTED, MSG, MSLLHOOKSTRUCT,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_HOTKEY, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_MBUTTONDOWN, WM_QUIT, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN,
};

use crate::keys::{modifier_bit, special_key};

/// Windows modifier flag for a hotkey.
pub const HOTKEY_MOD_CTRL: u32 = 0x0002;
/// Windows modifier flag for a hotkey.
pub const HOTKEY_MOD_ALT: u32 = 0x0001;
/// Windows modifier flag for a hotkey.
pub const HOTKEY_MOD_SHIFT: u32 = 0x0004;
/// Windows modifier flag for a hotkey.
pub const HOTKEY_MOD_WIN: u32 = 0x0008;

pub(crate) static SENDER: Mutex<Option<Sender<InputEvent>>> = Mutex::new(None);
/// Replacement hotkey list waiting for the hook thread to pick it up.
static HOTKEYS_UPDATE: Mutex<Option<Vec<(String, u32, u32)>>> = Mutex::new(None);
/// Reply channel filled by the hook thread with the hotkeys that actually
/// registered after a replacement request.
static HOTKEYS_REPLY: Mutex<Option<mpsc::Sender<Vec<String>>>> = Mutex::new(None);
/// Posted to the hook thread to re-register global hotkeys.
const WM_REPLACE_HOTKEYS: u32 = WM_APP + 10;
/// Set when the owner asked the hook thread to stop.
static STOP: AtomicBool = AtomicBool::new(false);
/// How often a dying hook is reinstalled before giving up.
const HOOK_RETRY_LIMIT: usize = 3;
static MODIFIERS: AtomicU8 = AtomicU8::new(0);
/// User key events that have been captured but not consumed yet.
static PENDING: AtomicUsize = AtomicUsize::new(0);
const SHIFT: u8 = 1;
const CTRL: u8 = 2;
const ALT: u8 = 4;
const META: u8 = 8;

/// Whether the user pressed a key that the agent has not handled yet.
pub(crate) fn input_pending() -> bool {
    PENDING.load(Ordering::SeqCst) > 0
}

/// Extra-info marker for synthetic input from the end-to-end test harness.
pub const TEST_INJECTED_MAGIC: usize = 0x5245_5459_5445_5354;

/// Whether synthetic input is opt-in for automated end-to-end checks.
///
/// Production agents always ignore injected events (otherwise Retype would
/// process its own replacement input). `RETYPE_ALLOW_INJECTED=1` only accepts
/// injected events carrying [`TEST_INJECTED_MAGIC`], so Retype's own
/// `SendInput` calls still stay invisible to the hook.
fn allow_injected(extra_info: usize) -> bool {
    static ALLOWED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let allowed =
        *ALLOWED.get_or_init(|| std::env::var("RETYPE_ALLOW_INJECTED").as_deref() == Ok("1"));
    allowed && extra_info == TEST_INJECTED_MAGIC
}

fn debug_enabled() -> bool {
    static DEBUG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DEBUG.get_or_init(|| std::env::var_os("RETYPE_DEBUG").is_some())
}

/// A running low-level keyboard hook.
pub struct WindowsKeyCapture {
    receiver: Receiver<InputEvent>,
    thread_id: u32,
    join: Option<JoinHandle<()>>,
    registered_hotkeys: Vec<String>,
}

impl WindowsKeyCapture {
    /// Install the hook and start the message-pump thread.
    pub fn start() -> Result<Self> {
        Self::start_with_hotkeys(Vec::new())
    }

    /// Install the hook and register global hotkeys.
    ///
    /// Each entry is `(id, modifier flags, virtual key)`. The `id` is returned
    /// as [`InputEvent::Hotkey`] when the chord is pressed.
    pub fn start_with_hotkeys(hotkeys: Vec<(String, u32, u32)>) -> Result<Self> {
        STOP.store(false, Ordering::SeqCst);
        PENDING.store(0, Ordering::SeqCst);
        MODIFIERS.store(0, Ordering::SeqCst);
        if let Ok(mut pending) = HOTKEYS_UPDATE.lock() {
            *pending = None;
        }
        if let Ok(mut reply) = HOTKEYS_REPLY.lock() {
            *reply = None;
        }
        let (sender, receiver) = mpsc::channel();
        *SENDER
            .lock()
            .map_err(|_| PlatformError::new("keyboard hook state is poisoned"))? = Some(sender);

        let (ready_tx, ready_rx) = mpsc::channel();
        let join = thread::Builder::new()
            .name("retype-win-hook".into())
            .spawn(move || unsafe {
                // SAFETY: the hook uses a valid callback and null module
                // handle for the current thread, the MSG storage is
                // initialized by the message APIs, and every hook and hotkey
                // is released below.
                // Supervise the hook: a message pump that ends on its own is
                // reinstalled, up to a bounded number of times.
                let mut restarts = 0usize;
                let mut ready = false;
                let mut current_hotkeys = hotkeys;
                loop {
                    let hook = SetWindowsHookExW(
                        WH_KEYBOARD_LL,
                        Some(keyboard_proc),
                        std::ptr::null_mut(),
                        0,
                    );
                    let thread_id = GetCurrentThreadId();
                    if hook.is_null() {
                        if !ready {
                            let _ = ready_tx.send(None);
                            return;
                        }
                        eprintln!("retype: cannot reinstall the Windows keyboard hook");
                    } else {
                        // A mouse click moves the caret; watching button
                        // presses lets the agent drop its token mirror instead
                        // of backspacing the wrong text later.
                        let mouse_hook = SetWindowsHookExW(
                            WH_MOUSE_LL,
                            Some(mouse_proc),
                            std::ptr::null_mut(),
                            0,
                        );
                        let mut hotkey_names = register_hotkeys(&current_hotkeys);
                        if !ready {
                            let registered: Vec<String> = hotkey_names.values().cloned().collect();
                            let _ = ready_tx.send(Some((thread_id, registered)));
                            ready = true;
                        }

                        let mut message: MSG = std::mem::zeroed();
                        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                            if message.message == WM_REPLACE_HOTKEYS {
                                let next = HOTKEYS_UPDATE
                                    .lock()
                                    .ok()
                                    .and_then(|mut pending| pending.take());
                                if let Some(next) = next {
                                    unregister_hotkeys(&hotkey_names);
                                    current_hotkeys = next;
                                    hotkey_names = register_hotkeys(&current_hotkeys);
                                    let registered: Vec<String> =
                                        hotkey_names.values().cloned().collect();
                                    if let Ok(mut reply) = HOTKEYS_REPLY.lock() {
                                        if let Some(sender) = reply.take() {
                                            let _ = sender.send(registered);
                                        }
                                    }
                                }
                                continue;
                            }
                            if message.message != WM_HOTKEY {
                                continue;
                            }
                            let Some(name) = hotkey_names.get(&(message.wParam as i32)) else {
                                continue;
                            };
                            if let Ok(sender) = SENDER.lock() {
                                if let Some(sender) = sender.as_ref() {
                                    let _ = sender.send(InputEvent::Hotkey(name.clone()));
                                }
                            }
                        }

                        unregister_hotkeys(&hotkey_names);
                        if !mouse_hook.is_null() {
                            UnhookWindowsHookEx(mouse_hook);
                        }
                        UnhookWindowsHookEx(hook);
                    }
                    if STOP.load(Ordering::SeqCst) {
                        break;
                    }
                    restarts += 1;
                    if restarts > HOOK_RETRY_LIMIT {
                        eprintln!(
                            "retype: the keyboard hook keeps failing; automatic \
                             features are off and the tray stays available"
                        );
                        // The daemon handles this as an action id.
                        if let Ok(sender) = SENDER.lock() {
                            if let Some(sender) = sender.as_ref() {
                                let _ = sender
                                    .send(InputEvent::Hotkey("input-unavailable".to_string()));
                            }
                        }
                        break;
                    }
                    thread::sleep(std::time::Duration::from_millis(500 * restarts as u64));
                }
            })
            .map_err(|error| PlatformError::new(error.to_string()))?;

        match ready_rx.recv() {
            Ok(Some((thread_id, registered_hotkeys))) => Ok(Self {
                receiver,
                thread_id,
                join: Some(join),
                registered_hotkeys,
            }),
            _ => Err(PlatformError::new(
                "cannot install the Windows keyboard hook",
            )),
        }
    }

    /// Hotkey action ids that RegisterHotKey accepted.
    pub fn registered_hotkeys(&self) -> &[String] {
        &self.registered_hotkeys
    }

    /// Replace the registered global hotkeys without reinstalling the hook.
    ///
    /// The hook thread picks the new list up through a posted message.
    pub fn replace_hotkeys(&mut self, hotkeys: Vec<(String, u32, u32)>) -> Result<()> {
        let (reply_tx, reply_rx) = mpsc::channel();
        *HOTKEYS_REPLY
            .lock()
            .map_err(|_| PlatformError::new("keyboard hook state is poisoned"))? = Some(reply_tx);
        *HOTKEYS_UPDATE
            .lock()
            .map_err(|_| PlatformError::new("keyboard hook state is poisoned"))? = Some(hotkeys);
        // SAFETY: the thread id belongs to the running hook thread and the
        // custom message carries no pointer payload.
        let posted = unsafe { PostThreadMessageW(self.thread_id, WM_REPLACE_HOTKEYS, 0, 0) };
        if posted == 0 {
            if let Ok(mut reply) = HOTKEYS_REPLY.lock() {
                *reply = None;
            }
            return Err(PlatformError::new("cannot update the Windows hotkeys"));
        }
        // Wait for the hook thread's actual registration result; a chord that
        // another application owns must not be swallowed by the agent.
        self.registered_hotkeys = reply_rx
            .recv_timeout(std::time::Duration::from_millis(500))
            .unwrap_or_default();
        Ok(())
    }

    /// Block until the next input event.
    pub fn next_event(&self) -> Result<InputEvent> {
        self.receiver
            .recv()
            .map(take_event)
            .map_err(|_| PlatformError::new("the keyboard hook stopped"))
    }

    /// Wait for the next input event, or return `None` when `timeout` expires.
    ///
    /// Lets the shell refresh foreground context, secure-input state, and
    /// clipboard capture while the user is idle.
    pub fn next_event_timeout(&self, timeout: std::time::Duration) -> Result<Option<InputEvent>> {
        match self.receiver.recv_timeout(timeout) {
            Ok(event) => Ok(Some(take_event(event))),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(PlatformError::new("the keyboard hook stopped"))
            }
        }
    }

    /// Take a queued event without blocking.
    pub fn try_next_event(&self) -> Option<InputEvent> {
        self.receiver.try_recv().ok().map(take_event)
    }

    /// Remove the hook and join the message-pump thread.
    pub fn stop(&mut self) {
        STOP.store(true, Ordering::SeqCst);
        // SAFETY: the thread id belongs to the hook thread and WM_QUIT
        // carries no payload.
        unsafe {
            PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        if let Ok(mut sender) = SENDER.lock() {
            *sender = None;
        }
        PENDING.store(0, Ordering::SeqCst);
        MODIFIERS.store(0, Ordering::SeqCst);
    }
}

fn register_hotkeys(hotkeys: &[(String, u32, u32)]) -> HashMap<i32, String> {
    let mut hotkey_names = HashMap::new();
    for (index, (name, modifiers, key)) in hotkeys.iter().enumerate() {
        let id = index as i32 + 1;
        // SAFETY: the hotkey thread is the caller; null is the thread-wide
        // registration and the ids/keys are plain integers.
        if unsafe { RegisterHotKey(std::ptr::null_mut(), id, *modifiers, *key) } != 0 {
            hotkey_names.insert(id, name.clone());
        } else {
            eprintln!(
                "retype: cannot register hotkey `{name}`; \
                 another application may own it"
            );
        }
    }
    hotkey_names
}

fn unregister_hotkeys(hotkey_names: &HashMap<i32, String>) {
    for id in hotkey_names.keys() {
        // SAFETY: only ids registered by this thread in register_hotkeys are
        // passed, and UnregisterHotKey takes no pointers.
        unsafe {
            UnregisterHotKey(std::ptr::null_mut(), *id);
        }
    }
}

fn decrement_pending() {
    let mut current = PENDING.load(Ordering::SeqCst);
    while current > 0 {
        match PENDING.compare_exchange(current, current - 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return,
            Err(actual) => current = actual,
        }
    }
}

fn take_event(event: InputEvent) -> InputEvent {
    if matches!(
        event,
        InputEvent::Key(KeyEvent { pressed: true, .. }) | InputEvent::PointerClick
    ) {
        decrement_pending();
    }
    event
}

impl KeyCapture for WindowsKeyCapture {
    fn next_input(&mut self) -> Result<InputEvent> {
        self.next_event()
    }
}

impl Drop for WindowsKeyCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Low-level keyboard hook callback.
///
/// # Safety
///
/// Called by Windows, which passes a valid `lparam` for keyboard messages.
unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = &*(lparam as *const KBDLLHOOKSTRUCT);
        let injected = info.flags & (LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED) != 0;
        if !injected || allow_injected(info.dwExtraInfo) {
            let message = wparam as u32;
            let pressed = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
            let released = message == WM_KEYUP || message == WM_SYSKEYUP;
            if pressed || released {
                let vk = info.vkCode as u16;
                update_modifiers(vk, pressed);
                let event = make_event(vk, info.scanCode, pressed);
                if debug_enabled() {
                    eprintln!(
                        "retype: raw key {vk} {} {}",
                        if pressed { "down" } else { "up" },
                        if injected { "injected" } else { "user" }
                    );
                }
                if pressed {
                    PENDING.fetch_add(1, Ordering::SeqCst);
                }
                let delivered = match SENDER.lock() {
                    Ok(sender) => sender
                        .as_ref()
                        .is_some_and(|sender| sender.send(InputEvent::Key(event)).is_ok()),
                    Err(_) => false,
                };
                if !delivered && pressed {
                    decrement_pending();
                }
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

/// Low-level mouse hook callback: reports button presses as pointer clicks.
///
/// # Safety
///
/// Called by Windows, which passes a valid `lparam` for mouse messages.
unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = &*(lparam as *const MSLLHOOKSTRUCT);
        let injected = info.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) != 0;
        if (!injected || allow_injected(info.dwExtraInfo))
            && matches!(
                wparam as u32,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
            )
        {
            PENDING.fetch_add(1, Ordering::SeqCst);
            let delivered = match SENDER.lock() {
                Ok(sender) => sender
                    .as_ref()
                    .is_some_and(|sender| sender.send(InputEvent::PointerClick).is_ok()),
                Err(_) => false,
            };
            if !delivered {
                decrement_pending();
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

fn update_modifiers(vk: u16, pressed: bool) {
    // A low-level hook reports the left/right virtual keys for physical
    // modifier keys, so both the specific and the generic codes are accepted.
    let Some(bit) = modifier_bit(vk) else {
        return;
    };
    if pressed {
        MODIFIERS.fetch_or(bit, Ordering::SeqCst);
    } else {
        MODIFIERS.fetch_and(!bit, Ordering::SeqCst);
    }
}

fn make_event(vk: u16, scan: u32, pressed: bool) -> KeyEvent {
    let modifiers = MODIFIERS.load(Ordering::SeqCst);
    let key = special_key(vk, scan).unwrap_or_else(|| {
        if pressed {
            char_from_key(vk, scan).map(Key::Char).unwrap_or(Key::Other)
        } else {
            Key::Other
        }
    });
    KeyEvent {
        key,
        pressed,
        ctrl: modifiers & CTRL != 0,
        alt: modifiers & ALT != 0,
        shift: modifiers & SHIFT != 0,
        meta: modifiers & META != 0,
    }
}

/// Current modifier and lock state for `ToUnicodeEx`.
///
/// A low-level hook runs on its own thread, whose `GetKeyboardState` buffer is
/// not fed by keys typed into other windows. Reading the async state of the
/// physical modifier keys and the Caps Lock toggle directly gives the same
/// answer regardless of which thread handled the key.
fn current_key_state() -> [u8; 256] {
    let mut state = [0u8; 256];
    // SAFETY: both calls have no preconditions and only read global key state.
    unsafe {
        for vk in [
            VK_LSHIFT,
            VK_RSHIFT,
            VK_LCONTROL,
            VK_RCONTROL,
            VK_LMENU,
            VK_RMENU,
            VK_LWIN,
            VK_RWIN,
        ] {
            if GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0 {
                state[vk as usize] = 0x80;
            }
        }
        if state[VK_LSHIFT as usize] != 0 || state[VK_RSHIFT as usize] != 0 {
            state[VK_SHIFT as usize] = 0x80;
        }
        if state[VK_LCONTROL as usize] != 0 || state[VK_RCONTROL as usize] != 0 {
            state[VK_CONTROL as usize] = 0x80;
        }
        if state[VK_LMENU as usize] != 0 || state[VK_RMENU as usize] != 0 {
            state[VK_MENU as usize] = 0x80;
        }
        if GetKeyState(VK_CAPITAL as i32) & 1 != 0 {
            state[VK_CAPITAL as usize] = 1;
        }
    }
    state
}

#[cfg(windows)]
fn char_from_key(vk: u16, scan: u32) -> Option<char> {
    let state = current_key_state();
    // SAFETY: all buffers are valid locals passed with their lengths, and the
    // window and thread ids come from the foreground window.
    unsafe {
        let hwnd = GetForegroundWindow();
        let thread = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
        let layout = GetKeyboardLayout(thread);
        let mut buffer = [0u16; 8];
        let count = ToUnicodeEx(
            vk as u32,
            scan,
            state.as_ptr(),
            buffer.as_mut_ptr(),
            buffer.len() as i32,
            0x4,
            layout,
        );
        if count > 0 {
            String::from_utf16_lossy(&buffer[..count as usize])
                .chars()
                .next()
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
fn char_from_key(_vk: u16, _scan: u32) -> Option<char> {
    None
}
