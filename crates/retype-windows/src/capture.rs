//! Low-level keyboard capture for Windows.
//!
//! The hook runs on a dedicated thread with a message pump. Events are sent to
//! the owning [`WindowsKeyCapture`] through a channel. Injected events are
//! ignored using the `LLKHF_INJECTED` flag.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::thread::{self, JoinHandle};

use retype_platform::{InputEvent, Key, KeyCapture, KeyEvent, Modifier, PlatformError, Result};
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, GetKeyboardState, RegisterHotKey, ToUnicodeEx, UnregisterHotKey, VK_BACK,
    VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
    VK_PAUSE, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SCROLL, VK_SHIFT,
    VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, PostThreadMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, WH_KEYBOARD_LL,
    WM_HOTKEY, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

/// Windows modifier flag for a hotkey.
pub const HOTKEY_MOD_CTRL: u32 = 0x0002;
/// Windows modifier flag for a hotkey.
pub const HOTKEY_MOD_ALT: u32 = 0x0001;
/// Windows modifier flag for a hotkey.
pub const HOTKEY_MOD_SHIFT: u32 = 0x0004;
/// Windows modifier flag for a hotkey.
pub const HOTKEY_MOD_WIN: u32 = 0x0008;

pub(crate) static SENDER: Mutex<Option<Sender<InputEvent>>> = Mutex::new(None);
/// Set when the owner asked the hook thread to stop.
static STOP: AtomicBool = AtomicBool::new(false);
/// How often a dying hook is reinstalled before giving up.
const HOOK_RETRY_LIMIT: usize = 3;
static MODIFIERS: AtomicU8 = AtomicU8::new(0);
const SHIFT: u8 = 1;
const CTRL: u8 = 2;
const ALT: u8 = 4;
const META: u8 = 8;

/// A running low-level keyboard hook.
pub struct WindowsKeyCapture {
    receiver: Receiver<InputEvent>,
    thread_id: u32,
    join: Option<JoinHandle<()>>,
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
                        let mut hotkey_names = HashMap::new();
                        for (index, (name, modifiers, key)) in hotkeys.iter().enumerate() {
                            let id = index as i32 + 1;
                            if RegisterHotKey(std::ptr::null_mut(), id, *modifiers, *key) != 0 {
                                hotkey_names.insert(id, name.clone());
                            } else {
                                eprintln!(
                                    "retype: cannot register hotkey `{name}`; \
                                     another application may own it"
                                );
                            }
                        }
                        if !ready {
                            let _ = ready_tx.send(Some(thread_id));
                            ready = true;
                        }

                        let mut message: MSG = std::mem::zeroed();
                        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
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

                        for id in hotkey_names.keys() {
                            UnregisterHotKey(std::ptr::null_mut(), *id);
                        }
                        UnhookWindowsHookEx(hook);
                    }
                    if STOP.load(Ordering::Relaxed) {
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
            Ok(Some(thread_id)) => Ok(Self {
                receiver,
                thread_id,
                join: Some(join),
            }),
            _ => Err(PlatformError::new(
                "cannot install the Windows keyboard hook",
            )),
        }
    }

    /// Block until the next input event.
    pub fn next_event(&self) -> Result<InputEvent> {
        self.receiver
            .recv()
            .map_err(|_| PlatformError::new("the keyboard hook stopped"))
    }

    /// Take a queued event without blocking.
    pub fn try_next_event(&self) -> Option<InputEvent> {
        self.receiver.try_recv().ok()
    }

    /// Remove the hook and join the message-pump thread.
    pub fn stop(&mut self) {
        STOP.store(true, Ordering::Relaxed);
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
    }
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
        if info.flags & LLKHF_INJECTED == 0 {
            let message = wparam as u32;
            let pressed = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
            let released = message == WM_KEYUP || message == WM_SYSKEYUP;
            if pressed || released {
                let vk = info.vkCode as u16;
                update_modifiers(vk, pressed);
                let event = make_event(vk, info.scanCode, pressed);
                if let Ok(sender) = SENDER.lock() {
                    if let Some(sender) = sender.as_ref() {
                        let _ = sender.send(InputEvent::Key(event));
                    }
                }
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

fn update_modifiers(vk: u16, pressed: bool) {
    // A low-level hook reports the left/right virtual keys for physical
    // modifier keys, so both the specific and the generic codes are accepted.
    let bit = match vk {
        VK_LSHIFT | VK_RSHIFT | VK_SHIFT => SHIFT,
        VK_LCONTROL | VK_RCONTROL | VK_CONTROL => CTRL,
        VK_LMENU | VK_RMENU | VK_MENU => ALT,
        VK_LWIN | VK_RWIN => META,
        _ => return,
    };
    if pressed {
        MODIFIERS.fetch_or(bit, Ordering::Relaxed);
    } else {
        MODIFIERS.fetch_and(!bit, Ordering::Relaxed);
    }
}

fn make_event(vk: u16, scan: u32, pressed: bool) -> KeyEvent {
    let modifiers = MODIFIERS.load(Ordering::Relaxed);
    let key = special_key(vk).unwrap_or_else(|| {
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

fn special_key(vk: u16) -> Option<Key> {
    Some(match vk {
        VK_BACK => Key::Backspace,
        VK_RETURN => Key::Enter,
        VK_TAB => Key::Tab,
        VK_ESCAPE => Key::Escape,
        VK_SPACE => Key::Space,
        VK_LEFT => Key::ArrowLeft,
        VK_RIGHT => Key::ArrowRight,
        VK_UP => Key::ArrowUp,
        VK_DOWN => Key::ArrowDown,
        VK_PAUSE => Key::Pause,
        VK_SCROLL => Key::ScrollLock,
        VK_LSHIFT => Key::ShiftLeft,
        VK_RSHIFT => Key::ShiftRight,
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => Key::Modifier(Modifier::Ctrl),
        VK_MENU | VK_LMENU | VK_RMENU => Key::Modifier(Modifier::Alt),
        VK_LWIN | VK_RWIN => Key::Modifier(Modifier::Meta),
        _ => return None,
    })
}

fn char_from_key(vk: u16, scan: u32) -> Option<char> {
    // SAFETY: all buffers are valid locals passed with their lengths, and the
    // window and thread ids come from the foreground window.
    unsafe {
        let mut state = [0u8; 256];
        if GetKeyboardState(state.as_mut_ptr()) == 0 {
            return None;
        }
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
            char::from_u32(buffer[0] as u32)
        } else {
            None
        }
    }
}
