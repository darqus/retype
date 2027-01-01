//! Windows tray icon and menu.
//!
//! The tray runs on its own thread with a hidden window and message loop.
//! Menu actions are delivered to the agent through the same channel as
//! hotkeys.

use std::mem;
use std::sync::mpsc;
use std::thread;

use retype_platform::{InputEvent, PlatformError, Result};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetCursorPos, GetMessageW, LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, TrackPopupMenu, TranslateMessage, IDI_APPLICATION, MF_STRING, MSG,
    TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONUP,
    WM_NULL, WM_RBUTTONUP, WNDCLASSW,
};

use crate::capture::SENDER;

const TRAY_ID: u32 = 1;
const TRAY_CALLBACK: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 1;
const MENU_TOGGLE: usize = 1;
const MENU_QUIT: usize = 2;
const MENU_UNDO: usize = 3;
const MENU_ELEVATE: usize = 4;
const MENU_UPDATE: usize = 5;
const MENU_CONVERT: usize = 6;
const MENU_SWITCH: usize = 7;
const MENU_SETTINGS: usize = 8;
const MENU_HISTORY: usize = 9;
const MENU_DIARY: usize = 10;

/// Start the tray on a background thread.
pub fn start() -> Result<()> {
    let (ready_tx, ready_rx) = mpsc::channel();
    thread::Builder::new()
        .name("retype-win-tray".into())
        .spawn(move || {
            // SAFETY: the tray thread only touches Win32 objects it creates
            // itself, and they are released when its message loop ends.
            unsafe { tray_thread(ready_tx) }
        })
        .map_err(|error| PlatformError::new(error.to_string()))?;
    match ready_rx.recv() {
        Ok(true) => Ok(()),
        _ => Err(PlatformError::new("cannot create the Windows tray icon")),
    }
}

/// Create the tray icon and run its message loop.
///
/// # Safety
///
/// Runs on its own thread and only uses Win32 objects it creates; callers
/// must not rely on any handle after it returns.
unsafe fn tray_thread(ready: mpsc::Sender<bool>) {
    let instance = GetModuleHandleW(std::ptr::null());
    let class_name = wide("RetypeTrayWindow");
    let window_name = wide("Retype");

    let mut class: WNDCLASSW = mem::zeroed();
    class.lpfnWndProc = Some(window_proc);
    class.hInstance = instance;
    class.lpszClassName = class_name.as_ptr();
    if RegisterClassW(&class) == 0 {
        let _ = ready.send(false);
        return;
    }

    let window = CreateWindowExW(
        0,
        class_name.as_ptr(),
        window_name.as_ptr(),
        0,
        0,
        0,
        0,
        0,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        instance,
        std::ptr::null(),
    );
    if window.is_null() {
        let _ = ready.send(false);
        return;
    }

    let mut data: NOTIFYICONDATAW = mem::zeroed();
    data.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = TRAY_ID;
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = TRAY_CALLBACK;
    data.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
    let tip = wide("Retype");
    for (slot, value) in data.szTip.iter_mut().zip(tip.iter()) {
        *slot = *value;
    }

    if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
        let _ = ready.send(false);
        return;
    }
    let _ = ready.send(true);

    let mut message: MSG = mem::zeroed();
    while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }

    Shell_NotifyIconW(NIM_DELETE, &data);
}

/// Tray icon window procedure.
///
/// # Safety
///
/// Called by Windows with valid message parameters for the tray window.
unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        TRAY_CALLBACK => {
            match (lparam as u32) & 0xffff {
                WM_LBUTTONUP => send_action("toggle-auto-switch"),
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(window),
                _ => {}
            }
            0
        }
        WM_DESTROY => {
            let mut data: NOTIFYICONDATAW = mem::zeroed();
            data.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = window;
            data.uID = TRAY_ID;
            Shell_NotifyIconW(NIM_DELETE, &data);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(window, message, wparam, lparam),
    }
}

/// Show the tray menu and run the chosen action.
///
/// # Safety
///
/// `window` must be the live tray window handle.
unsafe fn show_menu(window: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let toggle = wide("Toggle auto-switch");
    let undo = wide("Undo last switch");
    let convert = wide("Convert last word");
    let switch = wide("Switch layout");
    let settings = wide("Settings");
    let history = wide("Clipboard history");
    let diary = wide("Diary");
    let elevate = wide("Restart as administrator");
    let update = wide("Check for updates");
    let quit = wide("Quit Retype");
    AppendMenuW(menu, MF_STRING, MENU_TOGGLE, toggle.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_UNDO, undo.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_CONVERT, convert.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_SWITCH, switch.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_SETTINGS, settings.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_HISTORY, history.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_DIARY, diary.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_ELEVATE, elevate.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_UPDATE, update.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_QUIT, quit.as_ptr());

    let mut point: POINT = mem::zeroed();
    GetCursorPos(&mut point);
    SetForegroundWindow(window);
    let command = TrackPopupMenu(
        menu,
        TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RETURNCMD,
        point.x,
        point.y,
        0,
        window,
        std::ptr::null(),
    ) as usize;
    DestroyMenu(menu);
    PostMessageW(window, WM_NULL, 0, 0);

    match command {
        MENU_TOGGLE => send_action("toggle-auto-switch"),
        MENU_UNDO => send_action("undo-conversion"),
        MENU_CONVERT => send_action("convert-last-word"),
        MENU_SWITCH => send_action("switch-layout"),
        MENU_SETTINGS => send_action("open-settings"),
        MENU_HISTORY => send_action("clipboard-history"),
        MENU_DIARY => send_action("open-diary"),
        MENU_ELEVATE => send_action("restart-elevated"),
        MENU_UPDATE => send_action("update-check"),
        MENU_QUIT => {
            send_action("quit");
            PostQuitMessage(0);
        }
        _ => {}
    }
}

fn send_action(id: &str) {
    if let Ok(sender) = SENDER.lock() {
        if let Some(sender) = sender.as_ref() {
            let _ = sender.send(InputEvent::Hotkey(id.to_string()));
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
