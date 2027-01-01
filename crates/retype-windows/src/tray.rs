//! Windows tray icon and menu.
//!
//! The tray runs on its own thread with a hidden window and message loop.
//! Menu actions are delivered to the agent through the same channel as
//! hotkeys.

use std::mem;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{mpsc, Mutex};
use std::thread;

use retype_platform::{InputEvent, PlatformError, Result};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{DeleteObject, HBITMAP};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, LoadIconW, PostMessageW,
    PostQuitMessage, RegisterClassW, SendMessageTimeoutW, SetForegroundWindow, SetMenuItemBitmaps,
    TrackPopupMenu, TranslateMessage, HMENU, IDI_APPLICATION, MF_BITMAP, MF_STRING, MSG,
    SMTO_ABORTIFHUNG, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_CONTEXTMENU, WM_COPYDATA,
    WM_DESTROY, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
};

use crate::capture::SENDER;
use crate::icons::{self, MenuIcon};

const TRAY_ID: u32 = 1;
/// `dwData` marker for control commands sent to the tray window.
const COMMAND_MAGIC: usize = 0x5245_5459;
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
const MENU_CONVERT_CLIPBOARD: usize = 11;
const MENU_SEARCH: usize = 12;
const MENU_RELOAD: usize = 13;
const MENU_RESTART: usize = 14;

/// The auto-switch state shown in the tray menu and tooltip.
static AUTO_SWITCH_ENABLED: AtomicBool = AtomicBool::new(true);
/// Interface language for the tray menu and tooltip (0 = English, 1 = Russian).
static UI_LANGUAGE: AtomicU8 = AtomicU8::new(0);
/// Active layout language tag shown on the tray icon (`en`, `ru`, ...).
static LAYOUT_LABEL: Mutex<Option<String>> = Mutex::new(None);

fn layout_code() -> String {
    LAYOUT_LABEL
        .lock()
        .ok()
        .and_then(|label| label.clone())
        .filter(|label| !label.is_empty())
        .map(|label| label.to_uppercase())
        .unwrap_or_else(|| "RT".to_string())
}

/// Set the layout shown on the tray icon, for example `en` or `ru`.
pub fn set_layout_label(language: &str) {
    let label = language.trim().to_ascii_lowercase();
    let label = if label.is_empty() || label == "?" {
        None
    } else {
        Some(label)
    };
    let changed = LAYOUT_LABEL.lock().ok().is_some_and(|mut current| {
        let changed = *current != label;
        *current = label.clone();
        changed
    });
    if changed {
        update_tray_icon();
        update_tray_tip(auto_switch_enabled());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UiLanguage {
    En,
    Ru,
}

fn ui_language() -> UiLanguage {
    if UI_LANGUAGE.load(Ordering::SeqCst) == 1 {
        UiLanguage::Ru
    } else {
        UiLanguage::En
    }
}

/// Set the tray interface language (`en` or `ru`).
pub fn set_ui_language(language: &str) {
    let value = u8::from(!language.trim().eq_ignore_ascii_case("en"));
    if UI_LANGUAGE.swap(value, Ordering::SeqCst) != value {
        update_tray_tip(auto_switch_enabled());
    }
}

fn tr(language: UiLanguage, en: &'static str, ru: &'static str) -> &'static str {
    match language {
        UiLanguage::En => en,
        UiLanguage::Ru => ru,
    }
}

/// Whether automatic switching is currently enabled, as last reported by the
/// agent.
pub fn auto_switch_enabled() -> bool {
    AUTO_SWITCH_ENABLED.load(Ordering::SeqCst)
}

/// Update the auto-switch state shown in the tray icon, menu, and tooltip.
pub fn set_auto_switch_state(enabled: bool) {
    let changed = AUTO_SWITCH_ENABLED.swap(enabled, Ordering::SeqCst) != enabled;
    if changed {
        update_tray_icon();
        update_tray_tip(enabled);
    }
}

fn toggle_label(enabled: bool) -> &'static str {
    match (ui_language(), enabled) {
        (UiLanguage::En, true) => "Auto-switch: on",
        (UiLanguage::En, false) => "Auto-switch: off",
        (UiLanguage::Ru, true) => "Автопереключение: вкл",
        (UiLanguage::Ru, false) => "Автопереключение: выкл",
    }
}

fn tray_tip(enabled: bool) -> String {
    let language = ui_language();
    format!(
        "Retype - {} - {} {}",
        layout_code(),
        tr(language, "auto-switch", "автопереключение"),
        if enabled {
            tr(language, "on", "вкл")
        } else {
            tr(language, "off", "выкл")
        }
    )
}

fn update_tray_icon() {
    let class = wide("RetypeTrayWindow");
    let title = wide("Retype");
    // SAFETY: both pointers are NUL-terminated UTF-16 strings that outlive
    // the call.
    let window = unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) };
    if window.is_null() {
        return;
    }
    let Some(icon) = icons::tray_icon(&layout_code(), auto_switch_enabled()) else {
        return;
    };
    // SAFETY: NOTIFYICONDATAW is a plain C struct that is safe to zero.
    let mut data: NOTIFYICONDATAW = unsafe { mem::zeroed() };
    data.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = TRAY_ID;
    data.uFlags = NIF_ICON;
    data.hIcon = icon;
    // SAFETY: `data` describes this process's tray icon and stays alive for
    // the synchronous shell call, which copies the icon.
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &data);
        DestroyIcon(icon);
    }
}

fn fill_tip(data: &mut NOTIFYICONDATAW, text: &str) {
    let wide = wide(text);
    for (slot, value) in data.szTip.iter_mut().zip(wide.iter()) {
        *slot = *value;
    }
}

fn update_tray_tip(enabled: bool) {
    let class = wide("RetypeTrayWindow");
    let title = wide("Retype");
    // SAFETY: both pointers are NUL-terminated UTF-16 strings that outlive
    // the call.
    let window = unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) };
    if window.is_null() {
        return;
    }
    // SAFETY: NOTIFYICONDATAW is a plain C struct that is safe to zero.
    let mut data: NOTIFYICONDATAW = unsafe { mem::zeroed() };
    data.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = TRAY_ID;
    data.uFlags = NIF_TIP;
    fill_tip(&mut data, &tray_tip(enabled));
    // SAFETY: `data` describes this process's tray icon and stays alive for
    // the synchronous shell call.
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

/// Send a control command (`reload`, `restart`, `switch-layout ...`) to the
/// running agent's tray window.
pub fn send_command(command: &str) -> bool {
    if command.is_empty() || command.contains('\0') {
        return false;
    }
    let class = wide("RetypeTrayWindow");
    let title = wide("Retype");
    // SAFETY: both pointers are NUL-terminated UTF-16 strings that outlive
    // the call.
    let window = unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) };
    if window.is_null() {
        return false;
    }
    let bytes = command.as_bytes();
    let data = COPYDATASTRUCT {
        dwData: COMMAND_MAGIC,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut std::ffi::c_void,
    };
    let mut result = 0usize;
    // SAFETY: the destination window belongs to this session, and `data`
    // points to a live byte slice for the synchronous message call.
    let sent = unsafe {
        SendMessageTimeoutW(
            window,
            WM_COPYDATA,
            0,
            &data as *const COPYDATASTRUCT as isize,
            SMTO_ABORTIFHUNG,
            1000,
            &mut result,
        )
    };
    sent != 0
}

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

    let custom_icon = icons::tray_icon(&layout_code(), auto_switch_enabled());
    let mut data: NOTIFYICONDATAW = mem::zeroed();
    data.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = TRAY_ID;
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = TRAY_CALLBACK;
    data.hIcon = match custom_icon {
        Some(icon) => icon,
        None => LoadIconW(std::ptr::null_mut(), IDI_APPLICATION),
    };
    fill_tip(&mut data, &tray_tip(auto_switch_enabled()));

    if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
        // Keep the hidden window and its message loop alive: the tray icon
        // may be unavailable (for example while Explorer restarts), but the
        // control channel for reload/restart still works.
        let _ = ready.send(false);
    } else {
        let _ = ready.send(true);
    }

    let mut message: MSG = mem::zeroed();
    while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }

    Shell_NotifyIconW(NIM_DELETE, &data);
    if let Some(icon) = custom_icon {
        DestroyIcon(icon);
    }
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
        WM_COPYDATA => {
            let data = &*(lparam as *const COPYDATASTRUCT);
            if data.dwData == COMMAND_MAGIC && !data.lpData.is_null() && data.cbData > 0 {
                let bytes =
                    std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize);
                let command = String::from_utf8_lossy(bytes);
                let command = command.trim_end_matches('\0').trim();
                if !command.is_empty() {
                    send_action(command);
                }
            }
            1
        }
        TRAY_CALLBACK => {
            match (lparam as u32) & 0xffff {
                // Both clicks open the menu: left click no longer toggles
                // auto-switch invisibly, and the menu shows the current state.
                WM_LBUTTONUP | WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(window),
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
/// Apply the Windows light/dark app theme to native popup menus.
///
/// `SetPreferredAppMode` (uxtheme ordinal 135), `AllowDarkModeForWindow`
/// (133), and `FlushMenuThemes` (136) are undocumented but are what Windows
/// itself uses for dark context menus. They exist on Windows 10 1903+; if any
/// export is missing the native default (light) menu is kept.
fn apply_menu_theme(window: HWND, dark: bool) {
    let name = wide("uxtheme.dll");
    // SAFETY: `name` is a NUL-terminated UTF-16 string that outlives both calls.
    let module = unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            LoadLibraryW(name.as_ptr())
        } else {
            module
        }
    };
    if module.is_null() {
        return;
    }

    // SAFETY: the ordinal is the documented-by-usage uxtheme export and the
    // loaded module stays alive for the lifetime of the process.
    if let Some(proc) = unsafe { GetProcAddress(module, 135usize as *const u8) } {
        // SAFETY: `PreferredAppMode` takes one integer (0=Default,
        // 2=ForceDark) and returns the previous mode.
        let set_preferred_app_mode: unsafe extern "system" fn(i32) -> i32 =
            unsafe { mem::transmute(proc) };
        // SAFETY: see above.
        unsafe {
            set_preferred_app_mode(if dark { 2 } else { 0 });
        }
    }
    // SAFETY: ordinal 133 is AllowDarkModeForWindow(HWND, BOOL).
    if let Some(proc) = unsafe { GetProcAddress(module, 133usize as *const u8) } {
        // SAFETY: the signature matches the uxtheme export.
        let allow_dark_mode_for_window: unsafe extern "system" fn(HWND, BOOL) -> BOOL =
            unsafe { mem::transmute(proc) };
        // SAFETY: `window` is the live tray window.
        unsafe {
            allow_dark_mode_for_window(window, i32::from(dark));
        }
    }
    // SAFETY: ordinal 136 is FlushMenuThemes(), which has no arguments.
    if let Some(proc) = unsafe { GetProcAddress(module, 136usize as *const u8) } {
        // SAFETY: the signature matches the uxtheme export.
        let flush_menu_themes: unsafe extern "system" fn() = unsafe { mem::transmute(proc) };
        // SAFETY: no arguments or pointers involved.
        unsafe {
            flush_menu_themes();
        }
    }
}

/// `window` must be the live tray window handle.
unsafe fn show_menu(window: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let dark_menu = icons::system_uses_dark_theme();
    apply_menu_theme(window, dark_menu);
    let language = ui_language();
    let toggle = wide(toggle_label(auto_switch_enabled()));
    let undo = wide(tr(language, "Undo last switch", "Отменить переключение"));
    let convert = wide(tr(language, "Convert last word", "Преобразовать слово"));
    let convert_clipboard = wide(tr(language, "Convert clipboard", "Преобразовать буфер"));
    let switch = wide(tr(language, "Switch layout", "Переключить раскладку"));
    let settings = wide(tr(language, "Settings", "Настройки"));
    let history = wide(tr(language, "Clipboard history", "История буфера"));
    let diary = wide(tr(language, "Diary", "Дневник"));
    let search = wide(tr(language, "Open search", "Открыть поиск"));
    let reload = wide(tr(
        language,
        "Reload configuration",
        "Перезагрузить настройки",
    ));
    let restart = wide(tr(language, "Restart Retype", "Перезапустить Retype"));
    let elevate = wide(tr(
        language,
        "Restart as administrator",
        "Перезапустить от имени администратора",
    ));
    let update = wide(tr(language, "Check for updates", "Проверить обновления"));
    let quit = wide(tr(language, "Quit Retype", "Выйти из Retype"));
    AppendMenuW(menu, MF_STRING, MENU_TOGGLE, toggle.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_UNDO, undo.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_CONVERT, convert.as_ptr());
    AppendMenuW(
        menu,
        MF_STRING,
        MENU_CONVERT_CLIPBOARD,
        convert_clipboard.as_ptr(),
    );
    AppendMenuW(menu, MF_STRING, MENU_SWITCH, switch.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_SEARCH, search.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_SETTINGS, settings.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_HISTORY, history.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_DIARY, diary.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_RELOAD, reload.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_RESTART, restart.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_ELEVATE, elevate.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_UPDATE, update.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_QUIT, quit.as_ptr());

    let mut point: POINT = mem::zeroed();
    GetCursorPos(&mut point);
    SetForegroundWindow(window);
    let icons = attach_menu_icons(menu, dark_menu);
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
    for bitmap in icons {
        DeleteObject(bitmap);
    }
    PostMessageW(window, WM_NULL, 0, 0);

    match command {
        MENU_TOGGLE => send_action("toggle-auto-switch"),
        MENU_UNDO => send_action("undo-conversion"),
        MENU_CONVERT => send_action("convert-last-word"),
        MENU_CONVERT_CLIPBOARD => send_action("convert-clipboard"),
        MENU_SWITCH => send_action("switch-layout"),
        MENU_SEARCH => send_action("open-search"),
        MENU_SETTINGS => send_action("open-settings"),
        MENU_HISTORY => send_action("clipboard-history"),
        MENU_DIARY => send_action("open-diary"),
        MENU_RELOAD => send_action("reload-config"),
        MENU_RESTART => send_action("restart-agent"),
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

/// Attach Retype's own icon to every tray menu item.
///
/// Returns the bitmaps so they can be released after the menu is destroyed.
fn attach_menu_icons(menu: HMENU, dark_menu: bool) -> Vec<HBITMAP> {
    let mut bitmaps = Vec::new();
    let toggle = if auto_switch_enabled() {
        MenuIcon::ToggleOn
    } else {
        MenuIcon::ToggleOff
    };
    let entries: [(usize, MenuIcon); 14] = [
        (MENU_TOGGLE, toggle),
        (MENU_UNDO, MenuIcon::Undo),
        (MENU_CONVERT, MenuIcon::ConvertLast),
        (MENU_CONVERT_CLIPBOARD, MenuIcon::ConvertClipboard),
        (MENU_SWITCH, MenuIcon::SwitchLayout),
        (MENU_SEARCH, MenuIcon::Search),
        (MENU_SETTINGS, MenuIcon::Settings),
        (MENU_HISTORY, MenuIcon::History),
        (MENU_DIARY, MenuIcon::Diary),
        (MENU_RELOAD, MenuIcon::Reload),
        (MENU_RESTART, MenuIcon::Restart),
        (MENU_ELEVATE, MenuIcon::Admin),
        (MENU_UPDATE, MenuIcon::Update),
        (MENU_QUIT, MenuIcon::Quit),
    ];
    for (id, icon) in entries {
        let Some(bitmap) = icons::menu_bitmap(icon, dark_menu) else {
            continue;
        };
        // SAFETY: `menu` is the live popup menu and `bitmap` is a valid
        // 16x16 bitmap owned by this function until after the menu is
        // destroyed.
        if unsafe { SetMenuItemBitmaps(menu, id as u32, MF_BITMAP, bitmap, bitmap) } != 0 {
            bitmaps.push(bitmap);
        } else {
            // SAFETY: the bitmap was not attached to the menu.
            unsafe {
                DeleteObject(bitmap);
            }
        }
    }
    bitmaps
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetMenuItemInfoW, MENUITEMINFOW, MIIM_CHECKMARKS,
    };

    #[test]
    fn tray_text_follows_the_ui_language() {
        set_layout_label("en");
        set_ui_language("en");
        assert_eq!(toggle_label(true), "Auto-switch: on");
        assert_eq!(toggle_label(false), "Auto-switch: off");
        assert_eq!(tray_tip(true), "Retype - EN - auto-switch on");

        set_ui_language("ru");
        assert_eq!(toggle_label(true), "Автопереключение: вкл");
        assert_eq!(toggle_label(false), "Автопереключение: выкл");
        assert_eq!(tray_tip(true), "Retype - EN - автопереключение вкл");

        set_layout_label("ru");
        assert_eq!(tray_tip(false), "Retype - RU - автопереключение выкл");

        set_ui_language("en");
    }

    #[test]
    fn custom_icons_attach_to_every_tray_menu_item() {
        let ids = [
            MENU_TOGGLE,
            MENU_UNDO,
            MENU_CONVERT,
            MENU_CONVERT_CLIPBOARD,
            MENU_SWITCH,
            MENU_SEARCH,
            MENU_SETTINGS,
            MENU_HISTORY,
            MENU_DIARY,
            MENU_RELOAD,
            MENU_RESTART,
            MENU_ELEVATE,
            MENU_UPDATE,
            MENU_QUIT,
        ];
        // SAFETY: creates a private popup menu owned by this test.
        let menu = unsafe { CreatePopupMenu() };
        assert!(!menu.is_null());
        let label = wide("item");
        for id in ids {
            // SAFETY: `menu` is live, `label` is a NUL-terminated wide string
            // that outlives the call, and ids are unique constants.
            unsafe {
                assert_ne!(AppendMenuW(menu, MF_STRING, id, label.as_ptr()), 0);
            }
        }
        let icons = attach_menu_icons(menu, false);
        assert_eq!(
            icons.len(),
            ids.len(),
            "every tray menu item must get a Retype icon"
        );
        for id in ids {
            // SAFETY: `info` is a zeroed local of the expected size and the
            // API only reads `menu` and writes into `info`.
            unsafe {
                let mut info: MENUITEMINFOW = mem::zeroed();
                info.cbSize = mem::size_of::<MENUITEMINFOW>() as u32;
                info.fMask = MIIM_CHECKMARKS;
                assert_ne!(GetMenuItemInfoW(menu, id as u32, 0, &mut info), 0);
                assert!(
                    !info.hbmpUnchecked.is_null() && !info.hbmpChecked.is_null(),
                    "menu item {id} has no icon"
                );
            }
        }
        // SAFETY: the menu is no longer needed; release it before the bitmaps
        // it referenced.
        unsafe {
            DestroyMenu(menu);
        }
        for bitmap in icons {
            // SAFETY: the menu has been destroyed and this is the only owner.
            unsafe {
                DeleteObject(bitmap);
            }
        }
    }
}
