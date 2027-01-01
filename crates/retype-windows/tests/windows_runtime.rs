//! Live Windows runtime checks against a real Win32 Edit control.
//!
//! These tests need an interactive desktop: they create a real window on its
//! own UI thread, focus it, and drive the actual `SendInput`, layout,
//! clipboard, and UI Automation paths. Run them explicitly with:
//!
//! ```text
//! cargo test -p retype-windows --test windows_runtime -- --ignored --test-threads=1
//! ```
//!
//! They are ignored by default so headless CI and non-interactive sessions are
//! not affected.

#![cfg(windows)]

use std::ptr;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use retype_agent::replacement::{
    ReplacementConfig, ReplacementExecutor, ReplacementOutcome, ReplacementRequest,
};
use retype_agent::{Agent, AgentAction, ExclusionSet};
use retype_platform::{
    AppContextProvider, Clipboard, Key, KeyEvent, LayoutController, SecureInputProvider,
    TextInjector,
};
use retype_windows::WindowsPlatform;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::UpdateWindow;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, SetFocus, KEYEVENTF_KEYUP, VK_MENU,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetForegroundWindow,
    GetMessageW, GetWindowLongW, GetWindowThreadProcessId, PostMessageW, RegisterClassW,
    SendMessageW, SetForegroundWindow, SetWindowLongW, ShowWindow, TranslateMessage,
    ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_PASSWORD, ES_READONLY, GWL_STYLE, MSG,
    SW_SHOW, WM_CLOSE, WM_GETTEXT, WM_GETTEXTLENGTH, WM_SETTEXT, WNDCLASSW, WS_BORDER, WS_CHILD,
    WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

struct TestWindow {
    top: HWND,
    edit: HWND,
    join: Option<JoinHandle<()>>,
}

// The raw window handles are only used from the test thread through Win32
// calls while the UI thread keeps the window alive until Drop asks it to close.
unsafe impl Send for TestWindow {}

impl TestWindow {
    fn create() -> Self {
        let (ready_tx, ready_rx) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("retype-win-test-ui".into())
            .spawn(move || unsafe {
                let class_name = wide("RetypeWindowsRuntimeTest");
                let title = wide("Retype Windows runtime test");
                let instance = GetModuleHandleW(ptr::null());
                let class = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(window_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: instance,
                    hIcon: ptr::null_mut(),
                    hCursor: ptr::null_mut(),
                    hbrBackground: ptr::null_mut(),
                    lpszMenuName: ptr::null(),
                    lpszClassName: class_name.as_ptr(),
                };
                RegisterClassW(&class);
                let top = CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    title.as_ptr(),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    80,
                    80,
                    640,
                    400,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    instance,
                    ptr::null(),
                );
                assert!(!top.is_null(), "CreateWindowExW top failed");
                let edit_class = wide("EDIT");
                let edit = CreateWindowExW(
                    0,
                    edit_class.as_ptr(),
                    ptr::null(),
                    WS_CHILD
                        | WS_VISIBLE
                        | WS_BORDER
                        | ES_MULTILINE as u32
                        | ES_AUTOHSCROLL as u32
                        | ES_AUTOVSCROLL as u32,
                    10,
                    10,
                    600,
                    300,
                    top,
                    ptr::null_mut(),
                    instance,
                    ptr::null(),
                );
                assert!(!edit.is_null(), "CreateWindowExW edit failed");
                ShowWindow(top, SW_SHOW);
                UpdateWindow(top);
                bring_to_foreground(top, edit);
                let _ = ready_tx.send((top as usize, edit as usize));

                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            })
            .expect("spawn UI thread");
        let (top, edit) = ready_rx.recv().expect("UI thread ready");
        let window = Self {
            top: top as HWND,
            edit: edit as HWND,
            join: Some(join),
        };
        window.focus();
        window
    }

    /// Bring the window to the foreground and focus the edit control.
    ///
    /// The UI thread performs the activation itself so it can attach to the
    /// current foreground thread, which is the reliable way to take focus
    /// from a background process.
    fn focus(&self) {
        const WM_FORCE_FOREGROUND: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 1;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            unsafe {
                SendMessageW(self.top, WM_FORCE_FOREGROUND, 0, self.edit as LPARAM);
            }
            // Make sure the foreground change stuck: another application may
            // try to take focus right after activation.
            std::thread::sleep(Duration::from_millis(30));
            if unsafe { GetForegroundWindow() } == self.top {
                std::thread::sleep(Duration::from_millis(30));
                if unsafe { GetForegroundWindow() } == self.top {
                    return;
                }
            }
            assert!(
                Instant::now() < deadline,
                "cannot bring the test window to the foreground"
            );
        }
    }

    fn text(&self) -> String {
        let length = unsafe { SendMessageW(self.edit, WM_GETTEXTLENGTH, 0, 0) } as usize;
        let mut buffer = vec![0u16; length + 1];
        unsafe {
            SendMessageW(
                self.edit,
                WM_GETTEXT,
                buffer.len(),
                buffer.as_mut_ptr() as LPARAM,
            );
        }
        buffer.truncate(length);
        String::from_utf16_lossy(&buffer)
    }

    fn set_text(&self, text: &str) {
        let end = text.encode_utf16().count();
        let text = wide(text);
        unsafe {
            SendMessageW(self.edit, WM_SETTEXT, 0, text.as_ptr() as LPARAM);
            // Move the caret to the end with EM_SETSEL(end, end).
            SendMessageW(self.edit, 0x00B1, end, end as LPARAM);
        }
    }

    fn style(&self) -> i32 {
        unsafe { GetWindowLongW(self.edit, GWL_STYLE) }
    }

    fn set_style(&self, style: i32) {
        unsafe {
            SetWindowLongW(self.edit, GWL_STYLE, style);
        }
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        unsafe {
            PostMessageW(self.top, WM_CLOSE, 0, 0);
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == windows_sys::Win32::UI::WindowsAndMessaging::WM_DESTROY {
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostQuitMessage(0) };
        return 0;
    }
    if message == windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 1 {
        let edit = lparam as HWND;
        // SAFETY: the only sender is TestWindow::focus on the test thread, which
        // keeps both the top-level window and the edit control alive.
        unsafe { bring_to_foreground(hwnd, edit) };
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

unsafe fn bring_to_foreground(top: HWND, edit: HWND) {
    let foreground = GetForegroundWindow();
    let current = GetCurrentThreadId();
    let foreground_thread = if foreground.is_null() {
        0
    } else {
        GetWindowThreadProcessId(foreground, ptr::null_mut())
    };
    let attached = foreground_thread != 0
        && foreground_thread != current
        && AttachThreadInput(current, foreground_thread, 1) != 0;
    BringWindowToTop(top);
    SetForegroundWindow(top);
    SetFocus(edit);
    if attached {
        AttachThreadInput(current, foreground_thread, 0);
    }
    if GetForegroundWindow() != top {
        // Foreground lock can reject SetForegroundWindow while the user is
        // active; a synthetic Alt tap unlocks it (test harness only).
        keybd_event(VK_MENU as u8, 0, 0, 0);
        SetForegroundWindow(top);
        SetFocus(edit);
        keybd_event(VK_MENU as u8, 0, KEYEVENTF_KEYUP, 0);
    }
}

/// Give injected input time to arrive and be processed by the UI thread.
fn settle() {
    std::thread::sleep(Duration::from_millis(100));
}

fn key_event(key: Key, pressed: bool) -> KeyEvent {
    KeyEvent {
        key,
        pressed,
        ctrl: false,
        alt: false,
        shift: false,
        meta: false,
    }
}

fn layout_id_for(platform: &mut WindowsPlatform, language: &str) -> String {
    platform
        .layouts()
        .expect("layouts")
        .into_iter()
        .find(|layout| layout.language.as_deref() == Some(language))
        .unwrap_or_else(|| panic!("no layout for `{language}`"))
        .id
}

#[test]
#[ignore = "needs an interactive Windows desktop"]
fn edit_control_primitives_and_replacement() {
    retype_windows::initialize_com();
    let window = TestWindow::create();
    let mut platform = WindowsPlatform::new();

    // The foreground context and editable/secure classification.
    window.focus();
    let context = platform.foreground().expect("foreground context");
    assert_eq!(context.window_id, Some(window.top as usize as u64));
    assert!(
        platform.focused_is_editable().expect("editable"),
        "plain Edit control must be editable"
    );
    assert!(
        !platform.is_secure().expect("secure state"),
        "plain Edit control must not be secure"
    );

    // Password and read-only styles are recognized.
    let plain_style = window.style();
    window.set_style(plain_style | ES_PASSWORD);
    window.focus();
    assert!(
        platform.is_secure().expect("secure state"),
        "ES_PASSWORD must be reported as secure input"
    );
    assert!(
        !platform.focused_is_editable().expect("editable"),
        "ES_PASSWORD must not be editable"
    );
    window.set_style(plain_style | ES_READONLY);
    window.focus();
    assert!(!platform.is_secure().expect("secure state"));
    assert!(
        !platform.focused_is_editable().expect("editable"),
        "ES_READONLY must not be editable"
    );
    window.set_style(plain_style);
    window.focus();
    assert!(platform.focused_is_editable().expect("editable"));
    assert!(!platform.is_secure().expect("secure state"));

    // Unicode injection, backspaces, and caret movement.
    window.set_text("abc");
    window.focus();
    window.focus();
    platform.type_text("привет").expect("type Cyrillic");
    settle();
    assert_eq!(window.text(), "abcпривет");
    window.focus();
    platform.type_text(" мир").expect("type suffix");
    settle();
    assert_eq!(window.text(), "abcпривет мир");
    window.focus();
    platform.send_backspaces(4).expect("backspaces");
    settle();
    assert_eq!(window.text(), "abcпривет");
    window.focus();
    platform.move_caret_left(2).expect("caret left");
    settle();
    window.focus();
    platform.type_text("X").expect("type at caret");
    settle();
    assert_eq!(window.text(), "abcпривXет");

    // Layout switching through WM_INPUTLANGCHANGEREQUEST.
    let russian = layout_id_for(&mut platform, "ru");
    let english = layout_id_for(&mut platform, "en");
    window.focus();
    platform.set_layout(&russian).expect("switch to Russian");
    assert_eq!(
        platform
            .active_layout()
            .expect("active")
            .language
            .as_deref(),
        Some("ru")
    );
    platform.set_layout(&english).expect("switch to English");
    assert_eq!(
        platform
            .active_layout()
            .expect("active")
            .language
            .as_deref(),
        Some("en")
    );

    // Full replacement: "ghbdtn" -> "привет" with the layout switch.
    window.set_text("ghbdtn");
    window.focus();
    platform
        .set_layout(&english)
        .expect("English before replace");
    window.focus();
    let request = ReplacementRequest {
        target_layout: russian.clone(),
        typed: "ghbdtn".into(),
        converted: "привет".into(),
        cursor_from_end: None,
    };
    let outcome =
        ReplacementExecutor::new(&mut platform, ReplacementConfig::default()).execute(&request);
    settle();
    assert_eq!(outcome, ReplacementOutcome::Replaced);
    assert_eq!(window.text(), "привет");
    assert_eq!(
        platform
            .active_layout()
            .expect("active")
            .language
            .as_deref(),
        Some("ru")
    );

    // Snippet-style caret placement after the replacement.
    window.set_text("ghbdtn");
    window.focus();
    platform
        .set_layout(&english)
        .expect("English before snippet");
    window.focus();
    let request = ReplacementRequest {
        target_layout: russian.clone(),
        typed: "ghbdtn".into(),
        converted: "привет мир".into(),
        cursor_from_end: Some(3),
    };
    let outcome =
        ReplacementExecutor::new(&mut platform, ReplacementConfig::default()).execute(&request);
    settle();
    assert_eq!(outcome, ReplacementOutcome::Replaced);
    assert_eq!(window.text(), "привет мир");
    window.focus();
    platform.type_text("!").expect("type at moved caret");
    settle();
    // "привет мир" with the caret 3 characters from the end is between the
    // space and "мир".
    assert_eq!(window.text(), "привет !мир");

    // Full agent decision + replacement for the Russian -> English direction:
    // "руддщ " typed in Russian becomes "hello " and switches to English.
    window.set_text("руддщ ");
    window.focus();
    platform
        .set_layout(&russian)
        .expect("Russian before auto-switch");
    let mut agent = Agent::new(ExclusionSet::default());
    agent.set_active_layout("ru");
    agent.set_context(&platform.foreground().expect("context"));
    agent.set_secure(false);
    for c in "руддщ".chars() {
        assert_eq!(
            agent.on_key(key_event(Key::Char(c), true)),
            AgentAction::None
        );
        assert_eq!(
            agent.on_key(key_event(Key::Char(c), false)),
            AgentAction::None
        );
    }
    let action = agent.on_key(key_event(Key::Space, true));
    let AgentAction::Switch {
        target_language,
        typed,
        converted,
        ..
    } = action
    else {
        panic!("expected a Switch action, got {action:?}");
    };
    assert_eq!(target_language, "en");
    assert_eq!(typed, "руддщ ");
    assert_eq!(converted, "hello ");
    window.focus();
    let request = ReplacementRequest {
        target_layout: english.clone(),
        typed,
        converted,
        cursor_from_end: None,
    };
    let outcome =
        ReplacementExecutor::new(&mut platform, ReplacementConfig::default()).execute(&request);
    settle();
    assert_eq!(outcome, ReplacementOutcome::Replaced);
    assert_eq!(window.text(), "hello ");
    assert_eq!(
        platform
            .active_layout()
            .expect("active")
            .language
            .as_deref(),
        Some("en")
    );

    // Clipboard round trip (previous text is restored).
    let previous = platform.get_text().expect("read clipboard");
    platform
        .set_text("retype-clipboard")
        .expect("set clipboard");
    assert_eq!(
        platform.get_text().expect("read clipboard").as_deref(),
        Some("retype-clipboard")
    );
    match previous {
        Some(text) => platform.set_text(&text).expect("restore clipboard"),
        None => platform.clear().expect("clear clipboard"),
    }

    // Copy the focused control's selection and replace it by typing.
    window.set_text("hello world");
    window.focus();
    // EM_SETSEL(6, 11) selects "world".
    unsafe {
        SendMessageW(window.edit, 0x00B1, 6, 11);
    }
    window.focus();
    unsafe {
        SendMessageW(window.edit, 0x00B1, 6, 11);
    }
    let selected = platform.copy_selection();
    assert_eq!(
        selected.as_deref(),
        Some("world"),
        "copy_selection must read the focused control's selection"
    );
    window.focus();
    platform.type_text("мир").expect("type over selection");
    settle();
    assert_eq!(window.text(), "hello мир");
}
