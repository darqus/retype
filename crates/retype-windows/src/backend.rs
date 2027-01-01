//! Windows backend (first slice).

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::ptr;
use std::sync::Once;
use std::time::{Duration, Instant};

use retype_platform::{
    AppContext, AppContextProvider, Clipboard, LayoutController, LayoutInfo, PlatformError, Result,
    SecureInputProvider, TextInjector,
};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows_sys::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::System::Variant::{VariantClear, VariantInit, VARIANT, VT_BOOL};
use windows_sys::Win32::UI::Accessibility::{
    UIA_IsEnabledPropertyId, UIA_IsPasswordPropertyId, UIA_ValueIsReadOnlyPropertyId,
    UiaGetPropertyValue, UiaNodeFromHandle, UiaNodeRelease, HUIANODE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayout, GetKeyboardLayoutList, MapVirtualKeyW, SendInput, HKL,
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_LCONTROL, VK_LEFT,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, PostMessageW, ES_PASSWORD, ES_READONLY,
    GUITHREADINFO, GWL_STYLE, WM_INPUTLANGCHANGEREQUEST,
};

use crate::capture::input_pending;
use crate::keys::{language_name, language_tag};

static COM_INIT: Once = Once::new();

/// Initialize the COM apartment used by UI Automation on the calling thread.
///
/// Safe to call more than once. Failures are ignored: the backend falls back
/// to Win32 checks when UI Automation is unavailable.
pub fn initialize_com() {
    COM_INIT.call_once(|| {
        // SAFETY: no pointer arguments; the process owns the initialization
        // for its lifetime and never calls CoUninitialize while threads use it.
        unsafe {
            CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32);
        }
    });
}

/// Detach from the console when this process is its only user.
///
/// Started from Explorer, the Start Menu, or autostart, Windows creates a
/// console window just for Retype; detaching closes it, including the Windows
/// Terminal window/tab used as the default terminal on Windows 11. When
/// launched from a terminal the console belongs to the shell too, so the
/// window and its log output stay visible.
pub fn hide_owned_console() {
    use windows_sys::Win32::System::Console::{
        FreeConsole, GetConsoleProcessList, GetConsoleWindow,
    };

    // SAFETY: all calls only inspect or detach this process's console and use
    // a valid local buffer of the length passed.
    unsafe {
        let window = GetConsoleWindow();
        if window.is_null() {
            return;
        }
        let mut processes = [0u32; 2];
        let count = GetConsoleProcessList(processes.as_mut_ptr(), processes.len() as u32);
        let owned = match count {
            // On Windows 11 ConPTY (Windows Terminal) GetConsoleProcessList
            // reports no processes at all; fall back to the parent process to
            // tell a shortcut/autostart launch from a shell inside a terminal.
            0 => !parent_is_terminal(),
            1 => true,
            _ => false,
        };
        if owned {
            FreeConsole();
        }
    }
}

/// Whether this process was started from an existing terminal shell.
fn parent_is_terminal() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    fn exe_name(entry: &PROCESSENTRY32W) -> String {
        let end = entry
            .szExeFile
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(entry.szExeFile.len());
        String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase()
    }

    fn find(snapshot: windows_sys::Win32::Foundation::HANDLE, pid: u32) -> Option<String> {
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        // SAFETY: the snapshot handle comes from CreateToolhelp32Snapshot and
        // the entry is a valid local structure with dwSize initialized.
        unsafe {
            if Process32FirstW(snapshot, &mut entry) == 0 {
                return None;
            }
            loop {
                if entry.th32ProcessID == pid {
                    return Some(exe_name(&entry));
                }
                if Process32NextW(snapshot, &mut entry) == 0 {
                    return None;
                }
            }
        }
    }

    let current = std::process::id();
    // SAFETY: the snapshot handle is checked before use and closed on every path.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return false;
        }
        let parent = find(snapshot, current).and_then(|_| {
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snapshot, &mut entry) == 0 {
                return None;
            }
            let parent_id = loop {
                if entry.th32ProcessID == current {
                    break entry.th32ParentProcessID;
                }
                if Process32NextW(snapshot, &mut entry) == 0 {
                    return None;
                }
            };
            find(snapshot, parent_id)
        });
        CloseHandle(snapshot);
        parent.is_some_and(|name| {
            matches!(
                name.as_str(),
                "cmd.exe"
                    | "powershell.exe"
                    | "pwsh.exe"
                    | "bash.exe"
                    | "sh.exe"
                    | "zsh.exe"
                    | "fish.exe"
                    | "mintty.exe"
                    | "wt.exe"
                    | "windowsterminal.exe"
                    | "openconsole.exe"
                    | "conhost.exe"
                    | "code.exe"
                    | "code - insiders.exe"
                    | "cursor.exe"
                    | "far.exe"
                    | "totalcmd.exe"
                    | "totalcmd64.exe"
            )
        })
    }
}

/// Windows platform handle.
#[derive(Debug, Default)]
pub struct WindowsPlatform;

impl WindowsPlatform {
    pub fn new() -> Self {
        Self
    }

    /// Stable id of the current foreground window, when one exists.
    pub fn foreground_window_id(&self) -> Option<u64> {
        let hwnd = foreground_window();
        (hwnd as usize != 0).then_some(hwnd as usize as u64)
    }

    /// Wait until no keyboard modifier is held down, or the timeout expires.
    ///
    /// Hotkey chords arrive while their modifiers are still physically held.
    /// Injecting text then would be interpreted as a shortcut by the target
    /// application, so callers wait before deleting or typing.
    pub fn wait_modifiers_released(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            let held = [
                VK_SHIFT,
                VK_LSHIFT,
                VK_RSHIFT,
                VK_CONTROL,
                VK_LCONTROL,
                VK_RCONTROL,
                VK_MENU,
                VK_LMENU,
                VK_RMENU,
                VK_LWIN,
                VK_RWIN,
            ]
            .iter()
            .any(|vk| {
                // SAFETY: GetAsyncKeyState has no preconditions and only reads
                // the async key state; the high bit means the key is down.
                unsafe { GetAsyncKeyState(*vk as i32) as u16 & 0x8000 != 0 }
            });
            if !held {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Whether the focused control accepts text input.
    ///
    /// Unknown controls are treated as editable so browser and custom-drawn
    /// fields are not rejected.
    pub fn focused_is_editable(&self) -> Result<bool> {
        let Some(focus) = focused_window() else {
            return Ok(true);
        };
        if let Ok(editable) = uia_focus_editable(focus) {
            if !editable {
                return Ok(false);
            }
        }
        // SAFETY: `focus` is a window handle from the foreground thread, the
        // class buffer is a valid local array with its length, and the style
        // query only reads window attributes.
        unsafe {
            let mut buffer = [0u16; 256];
            let length = GetClassNameW(focus, buffer.as_mut_ptr(), buffer.len() as i32);
            let class = String::from_utf16_lossy(&buffer[..length.max(0) as usize]);
            let style = GetWindowLongW(focus, GWL_STYLE);
            let read_only = style & ES_READONLY != 0;
            let password = style & ES_PASSWORD != 0;
            if password {
                return Ok(false);
            }
            if class.starts_with("Edit")
                || class.contains("RichEdit")
                || class.contains("Scintilla")
            {
                Ok(!read_only)
            } else {
                Ok(true)
            }
        }
    }

    /// Whether the foreground window's process runs elevated.
    pub fn foreground_is_elevated(&self) -> Result<bool> {
        let hwnd = foreground_window();
        if hwnd as usize == 0 {
            return Ok(false);
        }
        let mut pid = 0u32;
        // SAFETY: `hwnd` comes from GetForegroundWindow and `pid` is a valid
        // local for the out parameter.
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if pid == 0 {
            return Ok(false);
        }
        process_is_elevated(pid)
    }

    /// Whether Retype itself runs elevated.
    pub fn current_is_elevated(&self) -> bool {
        process_is_elevated(std::process::id()).unwrap_or(false)
    }
}

/// Restart Retype elevated through the UAC prompt.
///
/// The custom `--config` path, when used, is passed to the elevated process
/// as well so it keeps reading the same settings.
pub fn restart_elevated(config_path: Option<&std::path::Path>) -> Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let exe = std::env::current_exe().map_err(|error| PlatformError::new(error.to_string()))?;
    let exe: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let operation = wide("runas");
    // The new process may start before this one releases the single-instance
    // mutex; `--elevated` makes it retry the guard briefly instead of exiting.
    let mut parameters = String::from("--elevated");
    if let Some(path) = config_path {
        let raw = path.to_string_lossy();
        if raw.contains([' ', '\t', '"']) {
            let escaped = raw.replace('"', "\\\"");
            parameters.push_str(&format!(" --config \"{escaped}\""));
        } else {
            parameters.push_str(&format!(" --config {raw}"));
        }
    }
    let parameters = wide(&parameters);
    // SAFETY: every pointer is a NUL-terminated wide string (or null) that
    // outlives the call.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            exe.as_ptr(),
            parameters.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        ) as usize
    };
    // ShellExecuteW returns a value above 32 on success.
    if result <= 32 {
        return Err(PlatformError::new(format!(
            "cannot restart elevated (ShellExecuteW returned {result})"
        )));
    }
    Ok(())
}

/// Open an HTTP(S) URL in the user's default browser.
pub fn open_url(url: &str) -> Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let operation = wide("open");
    let url = wide(url);
    // SAFETY: every pointer is a NUL-terminated wide string (or null) that
    // outlives the call.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        ) as usize
    };
    if result <= 32 {
        return Err(PlatformError::new(format!(
            "cannot open the URL (ShellExecuteW returned {result})"
        )));
    }
    Ok(())
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn process_is_elevated(pid: u32) -> Result<bool> {
    // SAFETY: the process handle is checked and closed, the token handle is
    // closed, and the out parameters are valid locals of the expected size.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(PlatformError::new(format!(
                "cannot open process {pid} for elevation check"
            )));
        }
        let mut token: HANDLE = std::ptr::null_mut();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        CloseHandle(process);
        if opened == 0 {
            return Err(PlatformError::new("OpenProcessToken failed"));
        }
        let mut elevation: TOKEN_ELEVATION = std::mem::zeroed();
        let mut size = 0u32;
        let queried = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut std::ffi::c_void,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        CloseHandle(token);
        if queried == 0 {
            return Err(PlatformError::new("GetTokenInformation failed"));
        }
        Ok(elevation.TokenIsElevated != 0)
    }
}

fn language(hkl: HKL) -> (String, Option<String>) {
    let lang_id = (hkl as usize as u32) & 0xffff;
    let primary = (lang_id & 0x03ff) as u16;
    (
        language_name(primary),
        language_tag(primary).map(str::to_string),
    )
}

fn layout_info(hkl: HKL) -> LayoutInfo {
    let (name, language) = language(hkl);
    LayoutInfo {
        id: (hkl as usize).to_string(),
        name,
        language,
    }
}

fn foreground_window() -> HWND {
    // SAFETY: the call takes no arguments and returns a borrowed handle.
    unsafe { GetForegroundWindow() }
}

fn window_title(hwnd: HWND) -> Option<String> {
    if hwnd as usize == 0 {
        return None;
    }
    // SAFETY: `hwnd` is a valid window handle, and the buffer is sized from
    // the length the API reports and passed with its capacity.
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return None;
        }
        let mut buffer = vec![0u16; len as usize + 1];
        let copied = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
        if copied <= 0 {
            return None;
        }
        buffer.truncate(copied as usize);
        Some(String::from_utf16_lossy(&buffer))
    }
}

fn process_info(hwnd: HWND) -> (Option<PathBuf>, Option<String>) {
    if hwnd as usize == 0 {
        return (None, None);
    }
    // SAFETY: `hwnd` is valid, the out parameters are locals, and the process
    // handle is checked and closed below.
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return (None, None);
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle as usize == 0 {
            return (None, None);
        }
        let mut buffer = [0u16; 32_768];
        let mut size = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 || size == 0 {
            return (None, None);
        }
        let path = PathBuf::from(OsString::from_wide(&buffer[..size as usize]));
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        (Some(path), name)
    }
}

impl AppContextProvider for WindowsPlatform {
    fn foreground(&self) -> Result<AppContext> {
        let hwnd = foreground_window();
        let (executable, process_name) = process_info(hwnd);
        let mut process_id = 0u32;
        // SAFETY: `hwnd` comes from GetForegroundWindow and `process_id` is a
        // valid local.
        unsafe { GetWindowThreadProcessId(hwnd, &mut process_id) };
        Ok(AppContext {
            executable,
            process_name,
            process_id: (process_id != 0).then_some(process_id),
            window_id: Some(hwnd as usize as u64),
            window_title: window_title(hwnd),
        })
    }
}

impl LayoutController for WindowsPlatform {
    fn layouts(&self) -> Result<Vec<LayoutInfo>> {
        // SAFETY: the first call only asks for the count, and the second
        // writes at most `count` entries into a vector of that size.
        unsafe {
            let count = GetKeyboardLayoutList(0, ptr::null_mut());
            if count <= 0 {
                return Ok(Vec::new());
            }
            let mut list: Vec<HKL> = vec![std::mem::zeroed(); count as usize];
            let written = GetKeyboardLayoutList(count, list.as_mut_ptr());
            list.truncate(written.max(0) as usize);
            Ok(list.into_iter().map(layout_info).collect())
        }
    }

    fn active_layout(&self) -> Result<LayoutInfo> {
        let hwnd = foreground_window();
        if hwnd as usize == 0 {
            return Err(PlatformError::new("no foreground window"));
        }
        // SAFETY: `hwnd` is valid, the thread id out parameter may be null,
        // and GetKeyboardLayout accepts any thread id.
        unsafe {
            let thread = GetWindowThreadProcessId(hwnd, ptr::null_mut());
            let hkl = GetKeyboardLayout(thread);
            Ok(layout_info(hkl))
        }
    }

    fn set_layout(&mut self, id: &str) -> Result<()> {
        let raw: usize = id
            .parse()
            .map_err(|_| PlatformError::new(format!("invalid Windows layout id `{id}`")))?;
        let hkl: HKL = raw as HKL;
        let hwnd = foreground_window();
        if hwnd as usize == 0 {
            return Err(PlatformError::new("no foreground window"));
        }
        // SAFETY: `hwnd` is the foreground window and the message carries a
        // layout handle returned by GetKeyboardLayoutList.
        let posted = unsafe { PostMessageW(hwnd, WM_INPUTLANGCHANGEREQUEST, 0, hkl as isize) };
        if posted == 0 {
            return Err(PlatformError::new(
                "cannot request a Windows keyboard layout change",
            ));
        }
        // WM_INPUTLANGCHANGEREQUEST is asynchronous. Confirm that the target
        // thread actually switched before a replacement deletes any text.
        let deadline = Instant::now() + Duration::from_millis(200);
        loop {
            if self.active_layout().is_ok_and(|active| active.id == id) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(PlatformError::new(format!(
                    "Windows did not activate layout `{id}`"
                )));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

impl WindowsPlatform {
    /// Copy and return the focused control's selection.
    ///
    /// The clipboard is the only portable way to read a selection on
    /// Windows; it is restored afterwards. Terminals are skipped because
    /// Ctrl+C would interrupt the running command.
    pub fn copy_selection(&mut self) -> Option<String> {
        if foreground_is_terminal() {
            return None;
        }
        let mut clipboard = arboard::Clipboard::new().ok()?;
        let previous = clipboard.get_text().ok();
        // SAFETY: GetClipboardSequenceNumber has no preconditions; the value
        // is only compared for equality.
        let sequence_before = unsafe { GetClipboardSequenceNumber() };
        send_chord(VK_CONTROL, b'C' as VIRTUAL_KEY).ok()?;
        let deadline = Instant::now() + Duration::from_millis(400);
        let mut selected = None;
        while Instant::now() < deadline {
            // SAFETY: GetClipboardSequenceNumber has no preconditions.
            if unsafe { GetClipboardSequenceNumber() } != sequence_before {
                if let Ok(text) = clipboard.get_text() {
                    if !text.is_empty() {
                        selected = Some(text);
                        break;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        match previous {
            Some(previous) => {
                let _ = clipboard.set_text(previous);
            }
            None => {
                let _ = clipboard.clear();
            }
        }
        selected
    }
}

impl Clipboard for WindowsPlatform {
    fn get_text(&mut self) -> Result<Option<String>> {
        let mut clipboard =
            arboard::Clipboard::new().map_err(|error| PlatformError::new(error.to_string()))?;
        match clipboard.get_text() {
            Ok(text) => Ok(Some(text)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(error) => Err(PlatformError::new(error.to_string())),
        }
    }

    fn set_text(&mut self, text: &str) -> Result<()> {
        let mut clipboard =
            arboard::Clipboard::new().map_err(|error| PlatformError::new(error.to_string()))?;
        clipboard
            .set_text(text.to_string())
            .map_err(|error| PlatformError::new(error.to_string()))
    }

    fn clear(&mut self) -> Result<()> {
        let mut clipboard =
            arboard::Clipboard::new().map_err(|error| PlatformError::new(error.to_string()))?;
        clipboard
            .clear()
            .map_err(|error| PlatformError::new(error.to_string()))
    }
}

impl TextInjector for WindowsPlatform {
    fn prepare_text(&mut self, _text: &str) -> Result<()> {
        // The key that completed the token is still being delivered to the
        // target window when the hook returns. Give it time to arrive before
        // injecting Backspace/Unicode events, so the replacement cannot race
        // ahead of the boundary character.
        std::thread::sleep(Duration::from_millis(10));
        Ok(())
    }

    fn type_text(&mut self, text: &str) -> Result<()> {
        let units: Vec<u16> = text.encode_utf16().collect();
        // Two inputs (key down and key up) per UTF-16 code unit. Sending a
        // batch keeps characters in order and makes replacements fast; on a
        // partial failure the already sent prefix is removed again.
        let mut inputs = Vec::with_capacity(units.len() * 2);
        for unit in &units {
            inputs.push(key_input(0, *unit, KEYEVENTF_UNICODE));
            inputs.push(key_input(0, *unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
        }
        let (sent, error) = send_inputs_prefix(&inputs);
        if let Some(error) = error {
            let touched = sent.div_ceil(2).min(units.len());
            rollback_typed(&units[..touched]);
            return Err(error);
        }
        Ok(())
    }

    fn send_backspaces(&mut self, count: usize) -> Result<()> {
        let mut inputs = Vec::with_capacity(count.saturating_mul(2));
        for _ in 0..count {
            push_virtual_key(&mut inputs, VK_BACK);
        }
        send_inputs(&inputs)
    }

    fn move_caret_left(&mut self, count: usize) -> Result<()> {
        let mut inputs = Vec::with_capacity(count.saturating_mul(2));
        for _ in 0..count {
            push_virtual_key(&mut inputs, VK_LEFT);
        }
        send_inputs(&inputs)
    }

    fn input_pending(&mut self) -> bool {
        input_pending()
    }
}

fn rollback_typed(units: &[u16]) {
    let completed = String::from_utf16_lossy(units).chars().count();
    if completed > 0 {
        let mut inputs = Vec::with_capacity(completed.saturating_mul(2));
        for _ in 0..completed {
            push_virtual_key(&mut inputs, VK_BACK);
        }
        let _ = send_inputs(&inputs);
    }
}

impl SecureInputProvider for WindowsPlatform {
    fn is_secure(&self) -> Result<bool> {
        let focus = focused_window().or_else(|| {
            let foreground = foreground_window();
            (foreground as usize != 0).then_some(foreground)
        });
        let Some(focus) = focus else {
            return Err(PlatformError::new("Windows: foreground window unavailable"));
        };
        if uia_focus_password(focus) == Some(true) {
            return Ok(true);
        }
        // SAFETY: `focus` is a valid window handle and the style query only
        // reads attributes.
        unsafe {
            let style = GetWindowLongW(focus, GWL_STYLE);
            Ok((style & ES_PASSWORD) != 0)
        }
    }
}

fn uia_property_bool(node: HUIANODE, property: i32) -> Option<bool> {
    // SAFETY: `node` is a live UIA node, the VARIANT is initialized before use
    // and cleared on every path.
    unsafe {
        let mut value: VARIANT = std::mem::zeroed();
        VariantInit(&mut value);
        if UiaGetPropertyValue(node, property, &mut value) != 0 {
            VariantClear(&mut value);
            return None;
        }
        let inner = value.Anonymous.Anonymous;
        let result = if inner.vt == VT_BOOL {
            inner.Anonymous.boolVal != 0
        } else {
            false
        };
        VariantClear(&mut value);
        (inner.vt == VT_BOOL).then_some(result)
    }
}

fn uia_focus_password(hwnd: HWND) -> Option<bool> {
    initialize_com();
    let mut node: HUIANODE = std::ptr::null_mut();
    // SAFETY: `hwnd` is a valid window handle and `node` is a valid out
    // parameter; the node is released on every path below.
    let hr = unsafe { UiaNodeFromHandle(hwnd, &mut node) };
    if hr != 0 || node.is_null() {
        return None;
    }
    let password = uia_property_bool(node, UIA_IsPasswordPropertyId);
    // SAFETY: the node was obtained above and is released once here.
    unsafe { UiaNodeRelease(node) };
    password
}

fn uia_focus_editable(hwnd: HWND) -> Result<bool> {
    initialize_com();
    let mut node: HUIANODE = std::ptr::null_mut();
    // SAFETY: `hwnd` is a valid window handle and `node` is a valid out
    // parameter; the node is released on every path below.
    let hr = unsafe { UiaNodeFromHandle(hwnd, &mut node) };
    if hr != 0 || node.is_null() {
        return Err(PlatformError::new("UIA focus node unavailable"));
    }
    if let Some(password) = uia_property_bool(node, UIA_IsPasswordPropertyId) {
        if password {
            // SAFETY: the node was obtained above and is released once here.
            unsafe { UiaNodeRelease(node) };
            return Ok(false);
        }
    }
    if let Some(enabled) = uia_property_bool(node, UIA_IsEnabledPropertyId) {
        if !enabled {
            // SAFETY: the node was obtained above and is released once here.
            unsafe { UiaNodeRelease(node) };
            return Ok(false);
        }
    }
    if let Some(read_only) = uia_property_bool(node, UIA_ValueIsReadOnlyPropertyId) {
        if read_only {
            // SAFETY: the node was obtained above and is released once here.
            unsafe { UiaNodeRelease(node) };
            return Ok(false);
        }
    }
    // SAFETY: the node was obtained above and is released once here.
    unsafe { UiaNodeRelease(node) };
    Ok(true)
}

/// Class name of the foreground window.
fn foreground_class() -> Option<String> {
    // SAFETY: the window handle is checked and the class buffer is a local
    // array passed with its length.
    unsafe {
        let window = GetForegroundWindow();
        if window as usize == 0 {
            return None;
        }
        let mut buffer = [0u16; 256];
        let length = GetClassNameW(window, buffer.as_mut_ptr(), buffer.len() as i32);
        (length > 0).then(|| String::from_utf16_lossy(&buffer[..length as usize]))
    }
}

/// Whether the foreground window is a terminal, where Ctrl+C interrupts.
fn foreground_is_terminal() -> bool {
    matches!(
        foreground_class().as_deref(),
        Some(
            "ConsoleWindowClass"
                | "CASCADIA_HOSTING_WINDOW_CLASS"
                | "mintty"
                | "gnome-terminal-server"
        )
    )
}

fn focused_window() -> Option<HWND> {
    // SAFETY: all out parameters are valid locals, and the thread id comes
    // from the foreground window.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd as usize == 0 {
            return None;
        }
        let thread = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
        let mut info: GUITHREADINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(thread, &mut info) == 0 {
            return None;
        }
        if info.hwndFocus as usize == 0 {
            None
        } else {
            Some(info.hwndFocus)
        }
    }
}

/// Send inputs and report how many were accepted before a failure.
fn send_inputs_prefix(inputs: &[INPUT]) -> (usize, Option<PlatformError>) {
    let mut offset = 0;
    while offset < inputs.len() {
        let chunk = &inputs[offset..inputs.len().min(offset + 128)];
        // SAFETY: `chunk` is a valid slice of INPUT with its exact length
        // passed to SendInput.
        let sent = unsafe {
            SendInput(
                chunk.len() as u32,
                chunk.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        };
        offset += sent as usize;
        if sent as usize != chunk.len() {
            return (offset, Some(PlatformError::new("SendInput failed")));
        }
    }
    (offset, None)
}

fn send_inputs(inputs: &[INPUT]) -> Result<()> {
    match send_inputs_prefix(inputs) {
        (_, Some(error)) => Err(error),
        (_, None) => Ok(()),
    }
}

/// Press a modifier, tap a key, and release the modifier.
fn send_chord(modifier: VIRTUAL_KEY, key: VIRTUAL_KEY) -> Result<()> {
    let mut inputs = Vec::with_capacity(4);
    inputs.push(virtual_key_input(modifier, false));
    push_virtual_key(&mut inputs, key);
    inputs.push(virtual_key_input(modifier, true));
    send_inputs(&inputs)
}

fn push_virtual_key(inputs: &mut Vec<INPUT>, key: VIRTUAL_KEY) {
    inputs.push(virtual_key_input(key, false));
    inputs.push(virtual_key_input(key, true));
}

fn virtual_key_input(key: VIRTUAL_KEY, key_up: bool) -> INPUT {
    let mut flags = 0;
    if key_up {
        flags |= KEYEVENTF_KEYUP;
    }
    if is_extended_key(key) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    // SAFETY: MapVirtualKeyW has no pointer arguments; an unknown key maps to 0.
    let scan = unsafe { MapVirtualKeyW(key as u32, MAPVK_VK_TO_VSC) } as u16;
    key_input(key, scan, flags)
}

fn is_extended_key(key: VIRTUAL_KEY) -> bool {
    matches!(key, VK_LEFT)
}

fn key_input(vk: VIRTUAL_KEY, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}
