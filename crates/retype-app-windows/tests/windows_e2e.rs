//! End-to-end Windows agent test: real keyboard hook, real agent loop, real
//! replacement on a Win32 Edit control.
//!
//! Synthetic input is normally ignored by the hook (`LLKHF_INJECTED`). The
//! agent started here sets `RETYPE_ALLOW_INJECTED=1`, which only accepts
//! injected events tagged with `TEST_INJECTED_MAGIC`; Retype's own injected
//! replacement input stays invisible, exactly like in production.
//!
//! Run explicitly on an interactive Windows desktop:
//!
//! ```text
//! cargo test -p retype-app-windows --test windows_e2e -- --ignored --test-threads=1
//! ```

#![cfg(windows)]

use std::fs;
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use retype_windows::TEST_INJECTED_MAGIC;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::UpdateWindow;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, GetKeyboardLayout, GetKeyboardLayoutList, MapVirtualKeyW, SendInput, SetFocus,
    HKL, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, VIRTUAL_KEY,
    VK_MENU,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW,
    GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, PostMessageW, PostQuitMessage,
    RegisterClassW, SendMessageTimeoutW, SendMessageW, SetForegroundWindow, ShowWindow,
    TranslateMessage, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, MSG, SW_SHOW, WM_APP,
    WM_COPYDATA, WM_DESTROY, WM_GETTEXT, WM_GETTEXTLENGTH, WM_INPUTLANGCHANGEREQUEST, WM_SETTEXT,
    WNDCLASSW, WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

struct TestWindow {
    top: HWND,
    edit: HWND,
    join: Option<JoinHandle<()>>,
}

unsafe impl Send for TestWindow {}

impl TestWindow {
    fn create(text: &str) -> Self {
        let initial = text.to_string();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let join = std::thread::Builder::new()
            .name("retype-e2e-ui".into())
            .spawn(move || unsafe {
                let class_name = wide("RetypeWindowsE2eTest");
                let title = wide("Retype Windows E2E test");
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
                    120,
                    120,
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
                if !initial.is_empty() {
                    let text = wide(&initial);
                    SendMessageW(edit, WM_SETTEXT, 0, text.as_ptr() as LPARAM);
                }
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

    fn focus(&self) {
        const WM_FORCE_FOREGROUND: u32 = WM_APP + 1;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            unsafe {
                SendMessageW(self.top, WM_FORCE_FOREGROUND, 0, self.edit as LPARAM);
            }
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

    fn clear(&self) {
        let empty = wide("");
        unsafe {
            SendMessageW(self.edit, WM_SETTEXT, 0, empty.as_ptr() as LPARAM);
        }
    }

    fn thread_id(&self) -> u32 {
        unsafe { GetWindowThreadProcessId(self.top, ptr::null_mut()) }
    }

    fn layout_language(&self) -> u16 {
        let hkl = unsafe { GetKeyboardLayout(self.thread_id()) };
        (hkl as usize as u32 & 0xffff) as u16
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        unsafe {
            PostMessageW(
                self.top,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                0,
                0,
            );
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
    if message == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return 0;
    }
    if message == WM_APP + 1 {
        let edit = lparam as HWND;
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

fn layout_hkl(lang_id: u16) -> HKL {
    let count = unsafe { GetKeyboardLayoutList(0, ptr::null_mut()) };
    assert!(count > 0, "no keyboard layouts installed");
    let mut layouts: Vec<HKL> = vec![ptr::null_mut(); count as usize];
    let written = unsafe { GetKeyboardLayoutList(count, layouts.as_mut_ptr()) };
    layouts.truncate(written.max(0) as usize);
    layouts
        .into_iter()
        .find(|hkl| (*hkl as usize as u32 & 0xffff) as u16 == lang_id)
        .unwrap_or_else(|| panic!("no layout with language id 0x{lang_id:04x}"))
}

fn switch_layout(window: &TestWindow, lang_id: u16) {
    let hkl = layout_hkl(lang_id);
    unsafe {
        SendMessageW(window.top, WM_INPUTLANGCHANGEREQUEST, 0, hkl as LPARAM);
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while window.layout_language() != lang_id {
        assert!(
            Instant::now() < deadline,
            "layout did not switch to 0x{lang_id:04x}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn send_key(vk: VIRTUAL_KEY) {
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
    for key_up in [false, true] {
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: if key_up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: TEST_INJECTED_MAGIC,
                },
            },
        };
        let sent = unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
        assert_eq!(sent, 1, "SendInput failed");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// English-layout virtual keys whose Russian-layout characters spell "руддщ ".
const RUDDSH_KEYS: [VIRTUAL_KEY; 6] = [
    b'H' as VIRTUAL_KEY,
    b'E' as VIRTUAL_KEY,
    b'L' as VIRTUAL_KEY,
    b'L' as VIRTUAL_KEY,
    b'O' as VIRTUAL_KEY,
    0x20, // VK_SPACE
];

/// English-layout virtual keys spelling "hf,jnftn " ("работает " in Russian).
const RABOTAET_KEYS: [VIRTUAL_KEY; 9] = [
    b'H' as VIRTUAL_KEY,
    b'F' as VIRTUAL_KEY,
    0xBC, // VK_OEM_COMMA
    b'J' as VIRTUAL_KEY,
    b'N' as VIRTUAL_KEY,
    b'F' as VIRTUAL_KEY,
    b'T' as VIRTUAL_KEY,
    b'N' as VIRTUAL_KEY,
    0x20, // VK_SPACE
];

fn send_tray_command(command: &str) -> bool {
    let class = wide("RetypeTrayWindow");
    let title = wide("Retype");
    let window = unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) };
    if window.is_null() {
        return false;
    }
    let bytes = command.as_bytes();
    let data = COPYDATASTRUCT {
        dwData: 0x5245_5459,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut std::ffi::c_void,
    };
    let mut result = 0usize;
    let sent = unsafe {
        SendMessageTimeoutW(
            window,
            WM_COPYDATA,
            0,
            &data as *const COPYDATASTRUCT as isize,
            2,
            1000,
            &mut result,
        )
    };
    sent != 0
}

fn wait_for_tray(deadline: Instant) -> bool {
    let class = wide("RetypeTrayWindow");
    let title = wide("Retype");
    while Instant::now() < deadline {
        if !unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) }.is_null() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            if !send_tray_command("quit") {
                let _ = child.kill();
            }
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    _ if Instant::now() >= deadline => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return;
                    }
                    _ => std::thread::sleep(Duration::from_millis(50)),
                }
            }
        }
    }
}

#[test]
#[ignore = "needs an interactive Windows desktop and no other running Retype agent"]
fn agent_converts_russian_word_through_the_real_hook() {
    let exe = env!("CARGO_BIN_EXE_retype-win");
    let root = std::env::temp_dir().join(format!("retype-win-e2e-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("create temp dir");
    let config = root.join("config.conf");
    let log_path = root.join("agent.log");
    fs::write(&config, "version = 1\nauto-switch = true\n").expect("write config");

    let window = TestWindow::create("");
    window.focus();
    switch_layout(&window, 0x0419); // Russian

    let log = fs::File::create(&log_path).expect("create log");
    let log_err = log.try_clone().expect("clone log");
    let child = Command::new(exe)
        .arg("--config")
        .arg(&config)
        .arg("run")
        .env("RETYPE_ALLOW_INJECTED", "1")
        .env("RETYPE_DEBUG", "1")
        .env("APPDATA", &root)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(log_err)
        .spawn()
        .expect("spawn retype-win");
    let guard = ChildGuard(Some(child));

    assert!(
        wait_for_tray(Instant::now() + Duration::from_secs(5)),
        "the agent did not start its tray window; log:\n{}",
        fs::read_to_string(&log_path).unwrap_or_default()
    );
    // Let the initial context check settle, then make sure our window has focus.
    std::thread::sleep(Duration::from_millis(400));
    window.focus();
    switch_layout(&window, 0x0419);
    window.clear();

    for vk in RUDDSH_KEYS {
        send_key(vk);
    }

    let deadline = Instant::now() + Duration::from_secs(4);
    let mut text = String::new();
    while Instant::now() < deadline {
        text = window.text();
        if text == "hello " {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let log_text = fs::read_to_string(&log_path).unwrap_or_default();
    assert_eq!(
        text,
        "hello ",
        "expected conversion; layout=0x{:04x}, log:\n{log_text}",
        window.layout_language()
    );
    assert_eq!(
        window.layout_language(),
        0x0409,
        "the layout must switch to English after conversion; log:\n{log_text}"
    );
    assert!(
        log_text.contains("retype: raw key"),
        "the hook should report raw keys in debug mode; log:\n{log_text}"
    );
    assert!(
        log_text.contains("retype: action switch target=en"),
        "the agent should decide to switch to English; log:\n{log_text}"
    );

    // Reverse direction: "hf,jnftn " typed in English becomes "работает "
    // and switches back to Russian.
    window.focus();
    switch_layout(&window, 0x0409);
    window.clear();
    for vk in RABOTAET_KEYS {
        send_key(vk);
    }
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut text = String::new();
    while Instant::now() < deadline {
        text = window.text();
        if text == "работает " {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let log_text = fs::read_to_string(&log_path).unwrap_or_default();
    assert_eq!(
        text,
        "работает ",
        "expected reverse conversion; layout=0x{:04x}, log:\n{log_text}",
        window.layout_language()
    );
    assert_eq!(
        window.layout_language(),
        0x0419,
        "the layout must switch to Russian after conversion; log:\n{log_text}"
    );
    assert!(
        log_text.contains("retype: action switch target=ru"),
        "the agent should decide to switch to Russian; log:\n{log_text}"
    );

    // End-of-word early switch without a trailing space: "[jhjij" is
    // "хорошо" and must be replaced as soon as the final letter is typed.
    window.focus();
    switch_layout(&window, 0x0409);
    window.clear();
    for vk in [
        0xDB, // VK_OEM_4 -> '[' on the English layout
        b'J' as VIRTUAL_KEY,
        b'H' as VIRTUAL_KEY,
        b'J' as VIRTUAL_KEY,
        b'I' as VIRTUAL_KEY,
        b'J' as VIRTUAL_KEY,
    ] {
        send_key(vk);
    }
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut text = String::new();
    while Instant::now() < deadline {
        text = window.text();
        if text == "хорошо" {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let log_text = fs::read_to_string(&log_path).unwrap_or_default();
    assert_eq!(
        text,
        "хорошо",
        "expected early end-of-word conversion; layout=0x{:04x}, log:\n{log_text}",
        window.layout_language()
    );
    assert_eq!(
        window.layout_language(),
        0x0419,
        "the layout must switch to Russian after early conversion; log:\n{log_text}"
    );

    // The same early path with a word supplied only by the bundled common-word
    // list: "hf,jn" -> "работ", then the remaining keys finish "работает".
    window.focus();
    switch_layout(&window, 0x0409);
    window.clear();
    for vk in [
        b'H' as VIRTUAL_KEY,
        b'F' as VIRTUAL_KEY,
        0xBC, // VK_OEM_COMMA -> ',' on the English layout
        b'J' as VIRTUAL_KEY,
        b'N' as VIRTUAL_KEY,
        b'F' as VIRTUAL_KEY,
        b'T' as VIRTUAL_KEY,
        b'N' as VIRTUAL_KEY,
    ] {
        send_key(vk);
    }
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut text = String::new();
    while Instant::now() < deadline {
        text = window.text();
        if text == "работает" {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let log_text = fs::read_to_string(&log_path).unwrap_or_default();
    assert_eq!(
        text,
        "работает",
        "expected early common-word conversion; layout=0x{:04x}, log:\n{log_text}",
        window.layout_language()
    );
    assert_eq!(
        window.layout_language(),
        0x0419,
        "the layout must switch to Russian after common-word early conversion; log:\n{log_text}"
    );

    drop(guard);
    let _ = fs::remove_dir_all(&root);
}
