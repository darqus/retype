//! Windows backend (first slice).

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::ptr;

use retype_platform::{
    AppContext, AppContextProvider, LayoutController, LayoutInfo, PlatformError, Result,
    SecureInputProvider, TextInjector,
};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::System::Variant::{VariantClear, VariantInit, VARIANT, VT_BOOL};
use windows_sys::Win32::UI::Accessibility::{
    UIA_IsEnabledPropertyId, UIA_IsPasswordPropertyId, UIA_ValueIsReadOnlyPropertyId,
    UiaGetPropertyValue, UiaNodeFromHandle, UiaNodeRelease, HUIANODE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ActivateKeyboardLayout, GetKeyboardLayout, GetKeyboardLayoutList, SendInput, HKL, INPUT,
    INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, KLF_ACTIVATE,
    VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_LEFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, PostMessageW, ES_PASSWORD, ES_READONLY,
    GUITHREADINFO, GWL_STYLE, WM_INPUTLANGCHANGEREQUEST,
};

/// Windows platform handle.
#[derive(Debug, Default)]
pub struct WindowsPlatform;

impl WindowsPlatform {
    pub fn new() -> Self {
        Self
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
pub fn restart_elevated() -> Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let exe = std::env::current_exe().map_err(|error| PlatformError::new(error.to_string()))?;
    let exe: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let operation = wide("runas");
    // SAFETY: every pointer is a NUL-terminated wide string (or null) that
    // outlives the call.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            exe.as_ptr(),
            std::ptr::null(),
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
    let primary = lang_id & 0x3ff;
    match primary {
        0x09 => ("English".into(), Some("en".into())),
        0x19 => ("Russian".into(), Some("ru".into())),
        _ => (format!("Language 0x{primary:03x}"), None),
    }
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
        // SAFETY: `hkl` comes from the configured layout id and the window is
        // checked before the message is posted.
        unsafe {
            ActivateKeyboardLayout(hkl, KLF_ACTIVATE);
            let hwnd = foreground_window();
            if hwnd as usize != 0 {
                PostMessageW(hwnd, WM_INPUTLANGCHANGEREQUEST, 0, hkl as isize);
            }
        }
        Ok(())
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
        send_chord(VK_CONTROL, b'C' as VIRTUAL_KEY).ok()?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(300);
        let mut selected = None;
        while std::time::Instant::now() < deadline {
            if let Ok(text) = clipboard.get_text() {
                if !text.is_empty() && Some(&text) != previous.as_ref() {
                    selected = Some(text);
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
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

impl TextInjector for WindowsPlatform {
    fn type_text(&mut self, text: &str) -> Result<()> {
        for unit in text.encode_utf16() {
            send_unicode(unit, false)?;
            send_unicode(unit, true)?;
        }
        Ok(())
    }

    fn send_backspaces(&mut self, count: usize) -> Result<()> {
        for _ in 0..count {
            send_virtual_key(VK_BACK)?;
        }
        Ok(())
    }

    fn move_caret_left(&mut self, count: usize) -> Result<()> {
        for _ in 0..count {
            send_virtual_key(VK_LEFT)?;
        }
        Ok(())
    }
}

impl SecureInputProvider for WindowsPlatform {
    fn is_secure(&self) -> Result<bool> {
        let Some(focus) = focused_window() else {
            return Err(PlatformError::new("Windows: foreground window unavailable"));
        };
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

fn uia_focus_editable(hwnd: HWND) -> Result<bool> {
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

/// The focused child window of the foreground thread, if any.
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

fn send_input(input: &INPUT) -> Result<()> {
    // SAFETY: `input` is a valid INPUT and the element count matches the
    // length passed.
    let sent = unsafe { SendInput(1, input, std::mem::size_of::<INPUT>() as i32) };
    if sent == 1 {
        Ok(())
    } else {
        Err(PlatformError::new("SendInput failed"))
    }
}

fn send_unicode(unit: u16, key_up: bool) -> Result<()> {
    let mut flags = KEYEVENTF_UNICODE;
    if key_up {
        flags |= KEYEVENTF_KEYUP;
    }
    send_input(&key_input(0, unit, flags))
}

/// Press a modifier, tap a key, and release the modifier.
fn send_chord(modifier: VIRTUAL_KEY, key: VIRTUAL_KEY) -> Result<()> {
    send_input(&key_input(modifier, 0, 0))?;
    send_virtual_key(key)?;
    send_input(&key_input(modifier, 0, KEYEVENTF_KEYUP))
}

fn send_virtual_key(key: VIRTUAL_KEY) -> Result<()> {
    send_input(&key_input(key, 0, 0))?;
    send_input(&key_input(key, 0, KEYEVENTF_KEYUP))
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
