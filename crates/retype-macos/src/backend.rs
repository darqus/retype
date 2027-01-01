//! macOS platform primitives.
//!
//! Raw framework bindings are used so the crate stays dependency-free. The
//! shared agent never sees these types.

#![allow(non_snake_case, non_upper_case_globals)]

use std::ffi::{c_char, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use retype_platform::{
    AppContext, AppContextProvider, Clipboard, InputEvent, KeyCapture, KeyEvent, LayoutController,
    LayoutInfo, PlatformError, Result, SecureInputProvider, TextInjector,
};

use crate::keys::{key_for_event, language_for_id, modifier_keycode, K_VK_DELETE, K_VK_LEFT};

type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFArrayRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFIndex = isize;
type CFTypeID = usize;
type Boolean = u8;
type OSStatus = i32;
type AXUIElementRef = *const c_void;
type AXError = i32;
type TISInputSourceRef = *const c_void;
type CGEventRef = *const c_void;
type CGEventSourceRef = *const c_void;
type CGKeyCode = u16;
type CGEventTapLocation = u32;
type UniChar = u16;
type CGEventTapProxy = *const c_void;
type CGEventType = u32;
type CGEventFlags = u64;
type CGEventMask = u64;
type CGEventField = u32;
type CFMachPortRef = *const c_void;
type CFRunLoopSourceRef = *const c_void;
type CFRunLoopRef = *const c_void;
type CFAllocatorRef = *const c_void;
type CGEventTapCallBack = Option<
    unsafe extern "C" fn(
        proxy: CGEventTapProxy,
        type_: CGEventType,
        event: CGEventRef,
        user_info: *mut c_void,
    ) -> CGEventRef,
>;

static SENDER: Mutex<Option<Sender<InputEvent>>> = Mutex::new(None);
static TAP_PORT: AtomicUsize = AtomicUsize::new(0);
static HOTKEYS: Mutex<Vec<HotkeyBinding>> = Mutex::new(Vec::new());
static ACTIVE_HOTKEYS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// User key presses / pointer clicks captured but not consumed yet.
static PENDING: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn input_pending() -> bool {
    PENDING.load(Ordering::SeqCst) > 0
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

#[derive(Clone, Debug)]
struct HotkeyBinding {
    id: String,
    keycode: CGKeyCode,
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
}

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_AX_ERROR_FAILURE: AXError = -25200;
const K_CG_HID_EVENT_TAP: CGEventTapLocation = 0;
const K_CG_SESSION_EVENT_TAP: CGEventTapLocation = 1;
const K_CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
const K_CG_EVENT_TAP_OPTION_DEFAULT: u32 = 0;
const K_CG_EVENT_LEFT_MOUSE_DOWN: CGEventType = 1;
const K_CG_EVENT_RIGHT_MOUSE_DOWN: CGEventType = 3;
const K_CG_EVENT_KEY_DOWN: CGEventType = 10;
const K_CG_EVENT_KEY_UP: CGEventType = 11;
const K_CG_EVENT_FLAGS_CHANGED: CGEventType = 12;
const K_CG_EVENT_OTHER_MOUSE_DOWN: CGEventType = 25;
const K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT: CGEventType = 0xffff_fffe;
const K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT: CGEventType = 0xffff_ffff;
const K_CG_EVENT_SOURCE_STATE_HID_SYSTEM: u32 = 1;
const K_CG_KEYBOARD_EVENT_KEYCODE: CGEventField = 9;
/// `kCGEventSourceUserData`: a 64-bit field for the event's creator.
const K_CG_EVENT_SOURCE_USER_DATA: CGEventField = 42;
/// Marks the events Retype posts itself.
const INJECTED_EVENT_MAGIC: i64 = 0x5245_5459_5045;
const K_CG_EVENT_FLAG_MASK_SHIFT: CGEventFlags = 0x0002_0000;
const K_CG_EVENT_FLAG_MASK_CONTROL: CGEventFlags = 0x0004_0000;
const K_CG_EVENT_FLAG_MASK_ALTERNATE: CGEventFlags = 0x0008_0000;
const K_CG_EVENT_FLAG_MASK_COMMAND: CGEventFlags = 0x0010_0000;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: CFTypeRef);
    fn CFGetTypeID(value: CFTypeRef) -> CFTypeID;
    fn CFStringGetTypeID() -> CFTypeID;
    fn CFStringGetLength(value: CFStringRef) -> CFIndex;
    fn CFStringGetMaximumSizeForEncoding(length: CFIndex, encoding: u32) -> CFIndex;
    fn CFStringGetCString(
        value: CFStringRef,
        buffer: *mut c_char,
        buffer_size: CFIndex,
        encoding: u32,
    ) -> Boolean;
    fn CFArrayGetCount(array: CFArrayRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(array: CFArrayRef, index: CFIndex) -> *const c_void;
    fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: CFIndex,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    static kCFBooleanTrue: CFTypeRef;
    fn CFMachPortCreateRunLoopSource(
        allocator: CFAllocatorRef,
        port: CFMachPortRef,
        order: CFIndex,
    ) -> CFRunLoopSourceRef;
    fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    fn CFRunLoopAddSource(run_loop: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    fn CFRunLoopRun();
    static kCFRunLoopCommonModes: CFStringRef;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementGetTypeID() -> CFTypeID;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> AXError;
    fn AXUIElementGetPid(element: AXUIElementRef, pid: *mut i32) -> AXError;
    fn AXIsProcessTrusted() -> Boolean;
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> Boolean;
    static kAXTrustedCheckOptionPrompt: CFStringRef;
    fn AXUIElementIsAttributeSettable(
        element: AXUIElementRef,
        attribute: CFStringRef,
        settable: *mut Boolean,
    ) -> AXError;
    fn AXUIElementSetAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> AXError;
    fn CFStringCreateWithBytes(
        allocator: CFTypeRef,
        bytes: *const u8,
        length: isize,
        encoding: u32,
        external: bool,
    ) -> CFStringRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreateKeyboardEvent(
        source: CGEventSourceRef,
        virtual_key: CGKeyCode,
        key_down: bool,
    ) -> CGEventRef;
    fn CGEventKeyboardSetUnicodeString(
        event: CGEventRef,
        string_length: usize,
        unicode_string: *const UniChar,
    );
    fn CGEventPost(tap: CGEventTapLocation, event: CGEventRef);
    fn CGEventTapCreate(
        tap: CGEventTapLocation,
        place: u32,
        options: u32,
        events_of_interest: CGEventMask,
        callback: CGEventTapCallBack,
        user_info: *mut c_void,
    ) -> CFMachPortRef;
    fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    fn CGEventGetIntegerValueField(event: CGEventRef, field: CGEventField) -> i64;
    fn CGEventSetIntegerValueField(event: CGEventRef, field: CGEventField, value: i64);
    fn CGEventGetFlags(event: CGEventRef) -> CGEventFlags;
    fn CGEventSetFlags(event: CGEventRef, flags: CGEventFlags);
    fn CGEventSourceFlagsState(state_id: u32) -> CGEventFlags;
    fn CGEventSourceKeyState(state_id: u32, keycode: CGKeyCode) -> bool;
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
    fn CGPreflightPostEventAccess() -> bool;
    fn CGRequestPostEventAccess() -> bool;
    fn CGEventKeyboardGetUnicodeString(
        event: CGEventRef,
        max_string_length: usize,
        actual_string_length: *mut usize,
        unicode_string: *mut UniChar,
    );
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn IsSecureEventInputEnabled() -> Boolean;
    fn TISCopyCurrentKeyboardInputSource() -> TISInputSourceRef;
    fn TISGetInputSourceProperty(
        source: TISInputSourceRef,
        property_key: CFStringRef,
    ) -> *mut c_void;
    fn TISSelectInputSource(source: TISInputSourceRef) -> OSStatus;
    fn TISCreateInputSourceList(properties: CFTypeRef, include_all: Boolean) -> CFArrayRef;
    static kTISPropertyInputSourceID: CFStringRef;
}

unsafe extern "C" {
    fn proc_pidpath(pid: i32, buffer: *mut c_void, buffer_size: u32) -> i32;
}

/// macOS platform handle.
#[derive(Debug, Default)]
pub struct MacosPlatform;

impl MacosPlatform {
    pub fn new() -> Self {
        Self
    }

    /// Whether the process may use Accessibility APIs (AX, event taps).
    pub fn accessibility_trusted(&self) -> bool {
        // SAFETY: the call takes no arguments and only reads the process's
        // trust state.
        unsafe { AXIsProcessTrusted() != 0 }
    }

    /// Ask macOS to show the Accessibility permission prompt and add this app
    /// to the System Settings list. Returns the current trust state.
    pub fn request_accessibility(&self) -> bool {
        // SAFETY: the dictionary holds one static CFString key and the
        // kCFBooleanTrue value, is checked before use, and is released here.
        unsafe {
            let keys = [kAXTrustedCheckOptionPrompt];
            let values = [kCFBooleanTrue];
            let options = CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                1,
                &kCFTypeDictionaryKeyCallBacks as *const u8 as *const c_void,
                &kCFTypeDictionaryValueCallBacks as *const u8 as *const c_void,
            );
            if options.is_null() {
                return AXIsProcessTrusted() != 0;
            }
            let trusted = AXIsProcessTrustedWithOptions(options) != 0;
            CFRelease(options);
            trusted
        }
    }

    /// Whether Input Monitoring permission is granted.
    pub fn input_monitoring_granted(&self) -> bool {
        // SAFETY: the call takes no arguments and only reads the permission.
        unsafe { CGPreflightListenEventAccess() }
    }

    /// Ask the system for Input Monitoring permission. Returns the current
    /// answer; the user may still need to change it in System Settings.
    pub fn request_input_monitoring(&self) -> bool {
        // SAFETY: the call takes no arguments and only asks the system.
        unsafe { CGRequestListenEventAccess() }
    }

    /// Whether the process may post synthetic events.
    pub fn post_event_access(&self) -> bool {
        // SAFETY: the call takes no arguments and only reads the permission.
        unsafe { CGPreflightPostEventAccess() }
    }

    /// Ask the system for permission to post synthetic events.
    ///
    /// Returns the current answer; the user may still need to change it in
    /// System Settings.
    pub fn request_post_event_access(&self) -> bool {
        // SAFETY: the call takes no arguments and only asks the system.
        unsafe { CGRequestPostEventAccess() }
    }

    /// Wait until no keyboard modifier is held down, or the timeout expires.
    pub fn wait_modifiers_released(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            // SAFETY: the query has no pointer arguments and reads the HID
            // system event flags.
            let flags = unsafe { CGEventSourceFlagsState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM) };
            let held = flags
                & (K_CG_EVENT_FLAG_MASK_SHIFT
                    | K_CG_EVENT_FLAG_MASK_CONTROL
                    | K_CG_EVENT_FLAG_MASK_ALTERNATE
                    | K_CG_EVENT_FLAG_MASK_COMMAND)
                != 0;
            if !held {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Whether the focused element accepts text, when the system knows.
    ///
    /// `None` means the element is not a known text control, so the caller
    /// proceeds conservatively with the normal transaction rules.
    pub fn focused_is_editable(&self) -> Option<bool> {
        // SAFETY: the focused element reference is owned here and released on
        // every path, and attribute values are type-checked before use.
        unsafe {
            let element_value = focused_ui_element()?;
            let element = element_value as AXUIElementRef;

            let role = copy_string_attribute(element, "AXRole");
            let subrole = copy_string_attribute(element, "AXSubrole");
            if role.as_deref() == Some("AXSecureTextField")
                || subrole.as_deref() == Some("AXSecureTextField")
            {
                CFRelease(element_value);
                return Some(false);
            }

            let mut settable: Boolean = 0;
            let error = is_attribute_settable(element, "AXValue", &mut settable);
            CFRelease(element_value);
            if error != 0 {
                return None;
            }
            match role.as_deref() {
                Some("AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField") => {
                    Some(settable != 0)
                }
                _ => None,
            }
        }
    }

    /// Text selected in the focused control.
    pub fn selected_text(&self) -> Option<String> {
        // SAFETY: the focused element reference is owned here and released on
        // every path, and the attribute value is type-checked before use.
        unsafe {
            let element_value = focused_ui_element()?;
            let element = element_value as AXUIElementRef;
            let mut text_value: CFTypeRef = std::ptr::null();
            let error = copy_attribute(element, "AXSelectedText", &mut text_value);
            let text = if error == 0
                && !text_value.is_null()
                && CFGetTypeID(text_value) == CFStringGetTypeID()
            {
                cf_string_to_string(text_value as CFStringRef)
            } else {
                None
            };
            if !text_value.is_null() {
                CFRelease(text_value);
            }
            CFRelease(element_value);
            text
        }
    }

    /// Replace the focused control's selection with `text`.
    pub fn set_selected_text(&self, text: &str) -> Result<()> {
        // SAFETY: the element reference is released on every path, the bytes
        // stay alive while the string is created, and the string is released
        // after the call.
        unsafe {
            let element_value = focused_ui_element()
                .ok_or_else(|| PlatformError::new("macOS: no focused control"))?;
            let element = element_value as AXUIElementRef;
            let bytes = text.as_bytes();
            let string = CFStringCreateWithBytes(
                std::ptr::null(),
                bytes.as_ptr(),
                bytes.len() as isize,
                K_CF_STRING_ENCODING_UTF8,
                false,
            );
            if string.is_null() {
                CFRelease(element_value);
                return Err(PlatformError::new("macOS: cannot create the text"));
            }
            let error = set_attribute(element, "AXSelectedText", string as CFTypeRef);
            CFRelease(string);
            CFRelease(element_value);
            if error != 0 {
                return Err(PlatformError::new(format!(
                    "macOS: cannot replace the selection ({error})"
                )));
            }
            Ok(())
        }
    }
}

/// Create the CoreFoundation string for an accessibility attribute name.
///
/// The `kAX*Attribute` constants in the macOS headers are C macros expanding
/// to `CFSTR("...")`, so there are no exported symbols to link against. The
/// caller owns the returned string and must release it.
unsafe fn attribute_name(name: &str) -> CFStringRef {
    let bytes = name.as_bytes();
    CFStringCreateWithBytes(
        std::ptr::null(),
        bytes.as_ptr(),
        bytes.len() as isize,
        K_CF_STRING_ENCODING_UTF8,
        false,
    )
}

/// Copy a string-valued accessibility attribute, releasing the CF value.
unsafe fn copy_string_attribute(element: AXUIElementRef, attribute: &str) -> Option<String> {
    let mut value: CFTypeRef = std::ptr::null();
    let error = copy_attribute(element, attribute, &mut value);
    let text = if error == 0 && !value.is_null() && CFGetTypeID(value) == CFStringGetTypeID() {
        cf_string_to_string(value as CFStringRef)
    } else {
        None
    };
    if !value.is_null() {
        CFRelease(value);
    }
    text
}

/// Whether the focused element is a secure text field.
unsafe fn focused_is_secure_text_field() -> Option<bool> {
    let element_value = focused_ui_element()?;
    let element = element_value as AXUIElementRef;
    let role = copy_string_attribute(element, "AXRole");
    let subrole = copy_string_attribute(element, "AXSubrole");
    CFRelease(element_value);
    Some(
        role.as_deref() == Some("AXSecureTextField")
            || subrole.as_deref() == Some("AXSecureTextField"),
    )
}

/// `AXUIElementCopyAttributeValue` with a Rust string attribute name.
unsafe fn copy_attribute(
    element: AXUIElementRef,
    attribute: &str,
    value: *mut CFTypeRef,
) -> AXError {
    let name = attribute_name(attribute);
    if name.is_null() {
        return K_AX_ERROR_FAILURE;
    }
    let error = AXUIElementCopyAttributeValue(element, name, value);
    CFRelease(name);
    error
}

/// `AXUIElementIsAttributeSettable` with a Rust string attribute name.
unsafe fn is_attribute_settable(
    element: AXUIElementRef,
    attribute: &str,
    settable: *mut Boolean,
) -> AXError {
    let name = attribute_name(attribute);
    if name.is_null() {
        return K_AX_ERROR_FAILURE;
    }
    let error = AXUIElementIsAttributeSettable(element, name, settable);
    CFRelease(name);
    error
}

/// `AXUIElementSetAttributeValue` with a Rust string attribute name.
unsafe fn set_attribute(element: AXUIElementRef, attribute: &str, value: CFTypeRef) -> AXError {
    let name = attribute_name(attribute);
    if name.is_null() {
        return K_AX_ERROR_FAILURE;
    }
    let error = AXUIElementSetAttributeValue(element, name, value);
    CFRelease(name);
    error
}

/// Focused accessible element, owned by the caller.
unsafe fn focused_ui_element() -> Option<CFTypeRef> {
    let system = AXUIElementCreateSystemWide();
    if system.is_null() {
        return None;
    }
    let mut element: CFTypeRef = std::ptr::null();
    let error = copy_attribute(system, "AXFocusedUIElement", &mut element);
    CFRelease(system);
    if error != 0 || element.is_null() || CFGetTypeID(element) != AXUIElementGetTypeID() {
        if !element.is_null() {
            CFRelease(element);
        }
        return None;
    }
    Some(element)
}

impl LayoutController for MacosPlatform {
    fn layouts(&self) -> Result<Vec<LayoutInfo>> {
        // SAFETY: the helper only uses CoreFoundation objects it owns and
        // releases.
        unsafe { enumerate_layouts() }
    }

    fn active_layout(&self) -> Result<LayoutInfo> {
        // SAFETY: the input source is null-checked and released here, and the
        // id is copied before it is released.
        unsafe {
            let source = TISCopyCurrentKeyboardInputSource();
            if source.is_null() {
                return Err(PlatformError::new("macOS: no current input source"));
            }
            let id = input_source_id(source);
            CFRelease(source);
            id.map(layout_info)
                .ok_or_else(|| PlatformError::new("macOS: current input source has no id"))
        }
    }

    fn set_layout(&mut self, id: &str) -> Result<()> {
        // SAFETY: the source list is null-checked and released on every path,
        // and array elements are only read within the reported count.
        unsafe {
            let array = TISCreateInputSourceList(std::ptr::null(), 0);
            if array.is_null() {
                return Err(PlatformError::new("macOS: cannot list input sources"));
            }
            let count = CFArrayGetCount(array);
            let mut selected = false;
            for index in 0..count {
                let source = CFArrayGetValueAtIndex(array, index) as TISInputSourceRef;
                if input_source_id(source).as_deref() == Some(id) {
                    let status = TISSelectInputSource(source);
                    if status != 0 {
                        CFRelease(array);
                        return Err(PlatformError::new(format!(
                            "macOS: TISSelectInputSource failed with status {status}"
                        )));
                    }
                    selected = true;
                    break;
                }
            }
            CFRelease(array);
            if selected {
                Ok(())
            } else {
                Err(PlatformError::new(format!("macOS: unknown layout `{id}`")))
            }
        }
    }
}

impl Clipboard for MacosPlatform {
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

impl TextInjector for MacosPlatform {
    fn prepare_text(&mut self, _text: &str) -> Result<()> {
        // Let the key that completed the token reach the target application
        // before injecting Backspace/Unicode events.
        thread::sleep(Duration::from_millis(10));
        Ok(())
    }

    fn type_text(&mut self, text: &str) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        // CGEventKeyboardSetUnicodeString is bounded (20 UTF-16 code units);
        // send longer replacements in order on character boundaries and roll
        // back completed chunks on failure.
        let chars: Vec<char> = text.chars().collect();
        let mut index = 0usize;
        let mut sent_chars = 0usize;
        while index < chars.len() {
            let mut chunk: Vec<u16> = Vec::with_capacity(20);
            let mut chunk_chars = 0usize;
            while index < chars.len() {
                let mut units = [0u16; 2];
                let encoded = chars[index].encode_utf16(&mut units);
                if !chunk.is_empty() && chunk.len() + encoded.len() > 20 {
                    break;
                }
                chunk.extend_from_slice(encoded);
                chunk_chars += 1;
                index += 1;
            }
            // SAFETY: the created event is null-checked and released after
            // posting, and `chunk` outlives the call that reads it.
            let posted = unsafe {
                let event = CGEventCreateKeyboardEvent(std::ptr::null(), 0, true);
                if event.is_null() {
                    false
                } else {
                    CGEventSetFlags(event, 0);
                    CGEventSetIntegerValueField(
                        event,
                        K_CG_EVENT_SOURCE_USER_DATA,
                        INJECTED_EVENT_MAGIC,
                    );
                    CGEventKeyboardSetUnicodeString(event, chunk.len(), chunk.as_ptr());
                    CGEventPost(K_CG_HID_EVENT_TAP, event);
                    CFRelease(event);
                    true
                }
            };
            if !posted {
                let _ = self.send_backspaces(sent_chars);
                return Err(PlatformError::new("macOS: cannot inject the text"));
            }
            sent_chars += chunk_chars;
        }
        Ok(())
    }

    fn send_backspaces(&mut self, count: usize) -> Result<()> {
        for _ in 0..count {
            post_key(K_VK_DELETE, true)?;
            post_key(K_VK_DELETE, false)?;
        }
        Ok(())
    }

    fn move_caret_left(&mut self, count: usize) -> Result<()> {
        for _ in 0..count {
            post_key(K_VK_LEFT, true)?;
            post_key(K_VK_LEFT, false)?;
        }
        Ok(())
    }

    fn input_pending(&mut self) -> bool {
        input_pending()
    }
}

impl SecureInputProvider for MacosPlatform {
    fn is_secure(&self) -> Result<bool> {
        // SAFETY: the call takes no arguments and only reads system state.
        let secure = unsafe { IsSecureEventInputEnabled() };
        if secure != 0 {
            return Ok(true);
        }
        // SAFETY: the AX element reference is managed by focused_ui_element
        // and focused_is_secure_text_field releases every CF value.
        let secure_field = unsafe { focused_is_secure_text_field() };
        Ok(secure_field.unwrap_or(false))
    }
}

impl AppContextProvider for MacosPlatform {
    fn foreground(&self) -> Result<AppContext> {
        // SAFETY: every AX and CF value is null-checked and released before
        // returning, and only type-checked values are cast.
        unsafe {
            let system = AXUIElementCreateSystemWide();
            if system.is_null() {
                return Ok(AppContext::default());
            }
            let mut app_value: CFTypeRef = std::ptr::null();
            let error = copy_attribute(system, "AXFocusedApplication", &mut app_value);
            CFRelease(system);
            if error != 0 || app_value.is_null() || CFGetTypeID(app_value) != AXUIElementGetTypeID()
            {
                if !app_value.is_null() {
                    CFRelease(app_value);
                }
                return Ok(AppContext::default());
            }

            let app = app_value as AXUIElementRef;
            let mut pid = 0i32;
            let _ = AXUIElementGetPid(app, &mut pid);

            let mut window_value: CFTypeRef = std::ptr::null();
            let _ = copy_attribute(app, "AXFocusedWindow", &mut window_value);
            let window_title =
                if !window_value.is_null() && CFGetTypeID(window_value) == AXUIElementGetTypeID() {
                    let window = window_value as AXUIElementRef;
                    let mut title_value: CFTypeRef = std::ptr::null();
                    let title_error = copy_attribute(window, "AXTitle", &mut title_value);
                    let title = if title_error == 0
                        && !title_value.is_null()
                        && CFGetTypeID(title_value) == CFStringGetTypeID()
                    {
                        cf_string_to_string(title_value as CFStringRef)
                    } else {
                        None
                    };
                    if !title_value.is_null() {
                        CFRelease(title_value);
                    }
                    title
                } else {
                    None
                };
            if !window_value.is_null() {
                CFRelease(window_value);
            }
            CFRelease(app_value);

            let (executable, process_name) = process_info(pid);
            Ok(AppContext {
                executable,
                process_name,
                process_id: (pid > 0).then_some(pid as u32),
                window_id: None,
                window_title,
            })
        }
    }
}

unsafe fn enumerate_layouts() -> Result<Vec<LayoutInfo>> {
    let array = TISCreateInputSourceList(std::ptr::null(), 0);
    if array.is_null() {
        return Err(PlatformError::new("macOS: cannot list input sources"));
    }
    let count = CFArrayGetCount(array);
    let mut layouts = Vec::with_capacity(count.max(0) as usize);
    for index in 0..count {
        let source = CFArrayGetValueAtIndex(array, index) as TISInputSourceRef;
        if let Some(id) = input_source_id(source) {
            if id.contains("keylayout") {
                layouts.push(layout_info(id));
            }
        }
    }
    CFRelease(array);
    Ok(layouts)
}

unsafe fn input_source_id(source: TISInputSourceRef) -> Option<String> {
    if source.is_null() {
        return None;
    }
    let value = TISGetInputSourceProperty(source, kTISPropertyInputSourceID) as CFStringRef;
    cf_string_to_string(value)
}

unsafe fn cf_string_to_string(value: CFStringRef) -> Option<String> {
    if value.is_null() {
        return None;
    }
    let length = CFStringGetLength(value);
    let max = CFStringGetMaximumSizeForEncoding(length, K_CF_STRING_ENCODING_UTF8) + 1;
    if max <= 0 {
        return None;
    }
    let mut buffer = vec![0u8; max as usize];
    if CFStringGetCString(
        value,
        buffer.as_mut_ptr() as *mut c_char,
        max,
        K_CF_STRING_ENCODING_UTF8,
    ) == 0
    {
        return None;
    }
    let end = buffer
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(buffer.len());
    Some(String::from_utf8_lossy(&buffer[..end]).into_owned())
}

fn layout_info(id: String) -> LayoutInfo {
    let language = language_for_id(&id).map(str::to_string);
    LayoutInfo {
        id: id.clone(),
        name: id,
        language,
    }
}

fn process_info(pid: i32) -> (Option<PathBuf>, Option<String>) {
    if pid <= 0 {
        return (None, None);
    }
    let mut buffer = [0u8; 4096];
    // SAFETY: the buffer is a local array whose length is passed, for a
    // positive pid.
    let length =
        unsafe { proc_pidpath(pid, buffer.as_mut_ptr() as *mut c_void, buffer.len() as u32) };
    if length <= 0 {
        return (None, None);
    }
    let path = PathBuf::from(String::from_utf8_lossy(&buffer[..length as usize]).into_owned());
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    (Some(path), name)
}

fn post_key(key: CGKeyCode, down: bool) -> Result<()> {
    // SAFETY: the created event is null-checked and released after posting.
    unsafe {
        let event = CGEventCreateKeyboardEvent(std::ptr::null(), key, down);
        if event.is_null() {
            return Err(PlatformError::new("macOS: cannot create keyboard event"));
        }
        CGEventSetFlags(event, 0);
        CGEventSetIntegerValueField(event, K_CG_EVENT_SOURCE_USER_DATA, INJECTED_EVENT_MAGIC);
        CGEventPost(K_CG_HID_EVENT_TAP, event);
        CFRelease(event);
    }
    Ok(())
}

/// Global key capture through a CGEventTap.
pub struct MacosKeyCapture {
    receiver: Receiver<InputEvent>,
}

impl MacosKeyCapture {
    /// Install the event tap on a dedicated run-loop thread.
    ///
    /// Requires Accessibility permission. If the tap cannot be created, key
    /// events never arrive and the caller should report the permission
    /// problem.
    pub fn start() -> Result<Self> {
        let (sender, receiver) = mpsc::channel();
        *SENDER
            .lock()
            .map_err(|_| PlatformError::new("macOS: capture state is poisoned"))? = Some(sender);
        let (ready_tx, ready_rx) = mpsc::channel();
        thread::Builder::new()
            .name("retype-macos-tap".into())
            .spawn(move || {
                // SAFETY: the tap is checked before use, added to this
                // thread's run loop, and the callback only reads events and
                // consumes registered hotkeys.
                unsafe {
                    let mask = (1u64 << K_CG_EVENT_KEY_DOWN)
                        | (1u64 << K_CG_EVENT_KEY_UP)
                        | (1u64 << K_CG_EVENT_FLAGS_CHANGED)
                        | (1u64 << K_CG_EVENT_LEFT_MOUSE_DOWN)
                        | (1u64 << K_CG_EVENT_RIGHT_MOUSE_DOWN)
                        | (1u64 << K_CG_EVENT_OTHER_MOUSE_DOWN);
                    let port = CGEventTapCreate(
                        K_CG_SESSION_EVENT_TAP,
                        K_CG_HEAD_INSERT_EVENT_TAP,
                        K_CG_EVENT_TAP_OPTION_DEFAULT,
                        mask,
                        Some(tap_callback),
                        std::ptr::null_mut(),
                    );
                    if port.is_null() {
                        let _ = ready_tx.send(false);
                        return;
                    }
                    TAP_PORT.store(port as usize, Ordering::Relaxed);
                    let source = CFMachPortCreateRunLoopSource(std::ptr::null(), port, 0);
                    let run_loop = CFRunLoopGetCurrent();
                    CFRunLoopAddSource(run_loop, source, kCFRunLoopCommonModes);
                    CGEventTapEnable(port, true);
                    let _ = ready_tx.send(true);
                    CFRunLoopRun();
                }
            })
            .map_err(|error| PlatformError::new(error.to_string()))?;
        match ready_rx.recv() {
            Ok(true) => Ok(Self { receiver }),
            _ => {
                if let Ok(mut sender) = SENDER.lock() {
                    *sender = None;
                }
                Err(PlatformError::new(
                    "macOS: cannot create the event tap; check Accessibility permission",
                ))
            }
        }
    }

    /// Register a chord that the event tap will consume. `keycode` is a macOS
    /// virtual key code.
    pub fn register_hotkey(
        &self,
        id: impl Into<String>,
        keycode: CGKeyCode,
        ctrl: bool,
        alt: bool,
        shift: bool,
        meta: bool,
    ) -> Result<()> {
        HOTKEYS
            .lock()
            .map_err(|_| PlatformError::new("macOS: hotkey state is poisoned"))?
            .push(HotkeyBinding {
                id: id.into(),
                keycode,
                ctrl,
                alt,
                shift,
                meta,
            });
        Ok(())
    }

    /// Replace all registered hotkeys without recreating the event tap.
    pub fn replace_hotkeys(
        &self,
        hotkeys: Vec<(String, CGKeyCode, bool, bool, bool, bool)>,
    ) -> Result<()> {
        let mut current = HOTKEYS
            .lock()
            .map_err(|_| PlatformError::new("macOS: hotkey state is poisoned"))?;
        current.clear();
        for (id, keycode, ctrl, alt, shift, meta) in hotkeys {
            current.push(HotkeyBinding {
                id,
                keycode,
                ctrl,
                alt,
                shift,
                meta,
            });
        }
        if let Ok(mut active) = ACTIVE_HOTKEYS.lock() {
            active.clear();
        }
        Ok(())
    }

    /// Block until the next input event.
    pub fn next_event(&self) -> Result<InputEvent> {
        self.receiver
            .recv()
            .map(take_event)
            .map_err(|_| PlatformError::new("macOS: the event tap stopped"))
    }
}

impl KeyCapture for MacosKeyCapture {
    fn next_input(&mut self) -> Result<InputEvent> {
        self.next_event()
    }
}

unsafe extern "C" fn tap_callback(
    _proxy: CGEventTapProxy,
    type_: CGEventType,
    event: CGEventRef,
    _user_info: *mut c_void,
) -> CGEventRef {
    match type_ {
        K_CG_EVENT_KEY_DOWN | K_CG_EVENT_KEY_UP => {
            // Never feed Retype's own synthetic keys back into the agent.
            if CGEventGetIntegerValueField(event, K_CG_EVENT_SOURCE_USER_DATA)
                == INJECTED_EVENT_MAGIC
            {
                return event;
            }
            let flags = CGEventGetFlags(event);
            let keycode =
                CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_KEYCODE) as CGKeyCode;
            let ctrl = flags & K_CG_EVENT_FLAG_MASK_CONTROL != 0;
            let alt = flags & K_CG_EVENT_FLAG_MASK_ALTERNATE != 0;
            let shift = flags & K_CG_EVENT_FLAG_MASK_SHIFT != 0;
            let meta = flags & K_CG_EVENT_FLAG_MASK_COMMAND != 0;

            let hotkey = HOTKEYS.lock().ok().and_then(|hotkeys| {
                hotkeys
                    .iter()
                    .find(|hotkey| {
                        hotkey.keycode == keycode
                            && hotkey.ctrl == ctrl
                            && hotkey.alt == alt
                            && hotkey.shift == shift
                            && hotkey.meta == meta
                    })
                    .map(|hotkey| hotkey.id.clone())
            });
            if let Some(id) = hotkey {
                if let Ok(mut active) = ACTIVE_HOTKEYS.lock() {
                    if type_ == K_CG_EVENT_KEY_DOWN {
                        if !active.contains(&id) {
                            active.push(id.clone());
                            send_event(InputEvent::Hotkey(id));
                        }
                    } else {
                        active.retain(|active_id| active_id != &id);
                    }
                }
                return std::ptr::null();
            }

            let mut buffer = [0u16; 8];
            let mut length = 0usize;
            CGEventKeyboardGetUnicodeString(event, buffer.len(), &mut length, buffer.as_mut_ptr());
            let typed = String::from_utf16_lossy(&buffer[..length.min(buffer.len())])
                .chars()
                .next();
            let key = key_for_event(keycode, typed);
            let pressed = type_ == K_CG_EVENT_KEY_DOWN;
            if pressed {
                PENDING.fetch_add(1, Ordering::SeqCst);
            }
            let delivered = send_event(InputEvent::Key(KeyEvent {
                key,
                pressed,
                ctrl,
                alt,
                shift,
                meta,
            }));
            if pressed && !delivered {
                decrement_pending();
            }
        }
        K_CG_EVENT_FLAGS_CHANGED => {
            if CGEventGetIntegerValueField(event, K_CG_EVENT_SOURCE_USER_DATA)
                == INJECTED_EVENT_MAGIC
            {
                return event;
            }
            let keycode =
                CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_KEYCODE) as CGKeyCode;
            if let Some(key) = modifier_keycode(keycode) {
                let flags = CGEventGetFlags(event);
                // CGEventSourceKeyState reports the physical key, including
                // Caps Lock, regardless of the modifier flag combination.
                let pressed = CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM, keycode);
                if pressed {
                    PENDING.fetch_add(1, Ordering::SeqCst);
                }
                let delivered = send_event(InputEvent::Key(KeyEvent {
                    key,
                    pressed,
                    ctrl: flags & K_CG_EVENT_FLAG_MASK_CONTROL != 0,
                    alt: flags & K_CG_EVENT_FLAG_MASK_ALTERNATE != 0,
                    shift: flags & K_CG_EVENT_FLAG_MASK_SHIFT != 0,
                    meta: flags & K_CG_EVENT_FLAG_MASK_COMMAND != 0,
                }));
                if pressed && !delivered {
                    decrement_pending();
                }
            }
        }
        K_CG_EVENT_LEFT_MOUSE_DOWN | K_CG_EVENT_RIGHT_MOUSE_DOWN | K_CG_EVENT_OTHER_MOUSE_DOWN => {
            if CGEventGetIntegerValueField(event, K_CG_EVENT_SOURCE_USER_DATA)
                == INJECTED_EVENT_MAGIC
            {
                return event;
            }
            PENDING.fetch_add(1, Ordering::SeqCst);
            if !send_event(InputEvent::PointerClick) {
                decrement_pending();
            }
        }
        K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT | K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT => {
            let port = TAP_PORT.load(Ordering::Relaxed) as CFMachPortRef;
            if !port.is_null() {
                CGEventTapEnable(port, true);
            }
        }
        _ => {}
    }
    event
}

/// Send an action id to the agent. Used by the menu bar and IPC listener.
pub fn send_action(id: &str) -> bool {
    send_event(InputEvent::Hotkey(id.to_string()))
}

fn send_event(event: InputEvent) -> bool {
    if let Ok(sender) = SENDER.lock() {
        if let Some(sender) = sender.as_ref() {
            return sender.send(event).is_ok();
        }
    }
    false
}
