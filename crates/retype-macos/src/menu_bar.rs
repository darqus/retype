//! Minimal macOS menu bar item.
//!
//! Uses the Objective-C runtime directly so the crate stays dependency-free.
//! The menu bar must run on the main thread; the agent runs on a worker.

use std::ffi::{c_char, c_void, CString};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::Mutex;

type Id = *mut c_void;
type Sel = *mut c_void;

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
    fn objc_allocateClassPair(superclass: Id, name: *const c_char, extra: usize) -> Id;
    fn objc_registerClassPair(cls: Id);
    fn class_addMethod(cls: Id, name: Sel, imp: *const c_void, types: *const c_char) -> bool;
}

static DELEGATE: AtomicUsize = AtomicUsize::new(0);
static STATUS_BUTTON: AtomicUsize = AtomicUsize::new(0);
static MENU: AtomicUsize = AtomicUsize::new(0);
static AUTO_SWITCH: AtomicBool = AtomicBool::new(true);
/// Interface language for menu bar titles (0 = English, 1 = Russian).
static UI_LANGUAGE: AtomicU8 = AtomicU8::new(0);
/// Active layout language tag shown in the menu bar (`en`, `ru`, ...).
static LAYOUT_LABEL: Mutex<Option<String>> = Mutex::new(None);

type Msg0 = unsafe extern "C" fn(Id, Sel) -> Id;
type Msg1Obj = unsafe extern "C" fn(Id, Sel, Id) -> Id;
type Msg1Int = unsafe extern "C" fn(Id, Sel, isize) -> i32;
type Msg1IndexObj = unsafe extern "C" fn(Id, Sel, isize) -> Id;
type Msg1F64 = unsafe extern "C" fn(Id, Sel, f64) -> Id;
type Msg3Obj = unsafe extern "C" fn(Id, Sel, Id, Sel, Id) -> Id;
type MsgCStr = unsafe extern "C" fn(Id, Sel, *const c_char) -> Id;
type MsgPerformSelector = unsafe extern "C" fn(Id, Sel, Sel, Id, u8);

fn is_russian() -> bool {
    UI_LANGUAGE.load(Ordering::SeqCst) == 1
}

fn tr(en: &'static str, ru: &'static str) -> &'static str {
    if is_russian() {
        ru
    } else {
        en
    }
}

fn layout_code() -> String {
    LAYOUT_LABEL
        .lock()
        .ok()
        .and_then(|label| label.clone())
        .filter(|label| !label.is_empty())
        .map(|label| label.to_uppercase())
        .unwrap_or_else(|| "RT".to_string())
}

fn toggle_label(enabled: bool) -> &'static str {
    match (is_russian(), enabled) {
        (false, true) => "Auto-switch: on",
        (false, false) => "Auto-switch: off",
        (true, true) => "Автопереключение: вкл",
        (true, false) => "Автопереключение: выкл",
    }
}

fn tray_tip() -> String {
    format!(
        "Retype - {} - {} {}",
        layout_code(),
        tr("auto-switch", "автопереключение"),
        if AUTO_SWITCH.load(Ordering::SeqCst) {
            tr("on", "вкл")
        } else {
            tr("off", "выкл")
        }
    )
}

fn menu_titles() -> Vec<String> {
    let enabled = AUTO_SWITCH.load(Ordering::SeqCst);
    vec![
        toggle_label(enabled).to_string(),
        tr("Undo last switch", "Отменить переключение").to_string(),
        tr("Convert last word", "Преобразовать слово").to_string(),
        tr("Convert clipboard", "Преобразовать буфер").to_string(),
        tr("Switch layout", "Переключить раскладку").to_string(),
        tr("Open search", "Открыть поиск").to_string(),
        tr("Settings", "Настройки").to_string(),
        tr("Clipboard history", "История буфера").to_string(),
        tr("Diary", "Дневник").to_string(),
        tr("Reload configuration", "Перезагрузить настройки").to_string(),
        tr("Restart Retype", "Перезапустить Retype").to_string(),
        tr("Check for updates", "Проверить обновления").to_string(),
        tr("Quit Retype", "Выйти из Retype").to_string(),
    ]
}

/// Set the layout code shown in the menu bar.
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
        schedule_refresh();
    }
}

/// Update the auto-switch state shown in the menu bar menu and tooltip.
pub fn set_auto_switch_state(enabled: bool) {
    if AUTO_SWITCH.swap(enabled, Ordering::SeqCst) != enabled {
        schedule_refresh();
    }
}

/// Set the menu bar interface language (`en` or `ru`).
pub fn set_ui_language(language: &str) {
    let value = u8::from(!language.trim().eq_ignore_ascii_case("en"));
    if UI_LANGUAGE.swap(value, Ordering::SeqCst) != value {
        schedule_refresh();
    }
}

fn schedule_refresh() {
    let delegate = DELEGATE.load(Ordering::SeqCst) as Id;
    if delegate.is_null() {
        return;
    }
    // SAFETY: the delegate is a live NSObject created in `run_inner`, and
    // `performSelectorOnMainThread:` queues `refresh:` on the main thread.
    unsafe {
        let send: MsgPerformSelector = std::mem::transmute(objc_msgSend as *const ());
        send(
            delegate,
            selector("performSelectorOnMainThread:withObject:waitUntilDone:"),
            selector("refresh:"),
            std::ptr::null_mut(),
            0,
        );
    }
}

unsafe extern "C" fn on_refresh(_this: Id, _cmd: Sel, _sender: Id) {
    // SAFETY: this callback runs on the main thread, which owns all AppKit
    // objects created by `run_inner`.
    unsafe {
        refresh_ui();
    }
}

/// Update the status button title/tooltip and every menu item caption.
///
/// # Safety
/// Must be called on the main thread after `run_inner` has created the UI.
unsafe fn refresh_ui() {
    let button = STATUS_BUTTON.load(Ordering::SeqCst) as Id;
    if !button.is_null() {
        let code = layout_code();
        let tooltip = tray_tip();
        msg1_obj(button, selector("setTitle:"), string(&code));
        msg1_obj(button, selector("setToolTip:"), string(&tooltip));
    }

    let menu = MENU.load(Ordering::SeqCst) as Id;
    if menu.is_null() {
        return;
    }
    for (index, title) in menu_titles().iter().enumerate() {
        let send: Msg1IndexObj = std::mem::transmute(objc_msgSend as *const ());
        let item = send(menu, selector("itemAtIndex:"), index as isize);
        if !item.is_null() {
            msg1_obj(item, selector("setTitle:"), string(title));
        }
    }
}

/// Run the menu bar. Blocks until the application exits.
pub fn run() -> Result<(), String> {
    // SAFETY: the menu bar only uses Objective-C classes and objects it
    // creates itself on the main thread.
    unsafe { run_inner() }
}

unsafe fn run_inner() -> Result<(), String> {
    let delegate_class = objc_allocateClassPair(class("NSObject"), c"RetypeDelegate".as_ptr(), 0);
    if delegate_class.is_null() {
        return Err("cannot create the menu bar delegate".into());
    }
    let types = c"v@:@".as_ptr();
    for (method, implementation) in [
        ("refresh:", on_refresh as *const c_void),
        ("toggle:", on_toggle as *const c_void),
        ("undo:", on_undo as *const c_void),
        ("convert:", on_convert as *const c_void),
        ("convertClipboard:", on_convert_clipboard as *const c_void),
        ("switchLayout:", on_switch_layout as *const c_void),
        ("openSearch:", on_open_search as *const c_void),
        ("settings:", on_settings as *const c_void),
        ("history:", on_history as *const c_void),
        ("diary:", on_diary as *const c_void),
        ("reload:", on_reload as *const c_void),
        ("restart:", on_restart as *const c_void),
        ("checkUpdates:", on_check_updates as *const c_void),
        ("quit:", on_quit as *const c_void),
    ] {
        class_addMethod(delegate_class, selector(method), implementation, types);
    }
    objc_registerClassPair(delegate_class);
    let delegate = msg0(msg0(delegate_class, selector("alloc")), selector("init"));
    DELEGATE.store(delegate as usize, Ordering::SeqCst);

    let app = msg0(class("NSApplication"), selector("sharedApplication"));
    {
        let send: Msg1Int = std::mem::transmute(objc_msgSend as *const ());
        let _ = send(app, selector("setActivationPolicy:"), 1);
    }

    let status_bar = msg0(class("NSStatusBar"), selector("systemStatusBar"));
    let status_item = {
        let send: Msg1F64 = std::mem::transmute(objc_msgSend as *const ());
        send(status_bar, selector("statusItemWithLength:"), -1.0)
    };
    let button = msg0(status_item, selector("button"));
    STATUS_BUTTON.store(button as usize, Ordering::SeqCst);

    let menu = msg0(msg0(class("NSMenu"), selector("alloc")), selector("init"));
    MENU.store(menu as usize, Ordering::SeqCst);

    for (title, action, key) in [
        ("Auto-switch: on", "toggle:", ""),
        ("Undo last switch", "undo:", ""),
        ("Convert last word", "convert:", ""),
        ("Convert clipboard", "convertClipboard:", ""),
        ("Switch layout", "switchLayout:", ""),
        ("Open search", "openSearch:", ""),
        ("Settings", "settings:", ""),
        ("Clipboard history", "history:", ""),
        ("Diary", "diary:", ""),
        ("Reload configuration", "reload:", ""),
        ("Restart Retype", "restart:", ""),
        ("Check for updates", "checkUpdates:", ""),
        ("Quit Retype", "quit:", "q"),
    ] {
        let send: Msg3Obj = std::mem::transmute(objc_msgSend as *const ());
        let item = send(
            msg0(class("NSMenuItem"), selector("alloc")),
            selector("initWithTitle:action:keyEquivalent:"),
            string(title),
            selector(action),
            string(key),
        );
        msg1_obj(item, selector("setTarget:"), delegate);
        msg1_obj(menu, selector("addItem:"), item);
    }

    refresh_ui();

    msg1_obj(status_item, selector("setMenu:"), menu);
    let _ = msg0(app, selector("run"));
    Ok(())
}

unsafe extern "C" fn on_toggle(_this: Id, _cmd: Sel, _sender: Id) {
    crate::backend::send_action("toggle-auto-switch");
}

unsafe extern "C" fn on_undo(_this: Id, _cmd: Sel, _sender: Id) {
    crate::backend::send_action("undo-conversion");
}

unsafe extern "C" fn on_convert(_this: Id, _cmd: Sel, _sender: Id) {
    crate::backend::send_action("convert-last-word");
}

unsafe extern "C" fn on_switch_layout(_this: Id, _cmd: Sel, _sender: Id) {
    crate::backend::send_action("switch-layout");
}

unsafe extern "C" fn on_settings(_this: Id, _cmd: Sel, _sender: Id) {
    crate::backend::send_action("open-settings");
}

unsafe extern "C" fn on_history(_this: Id, _cmd: Sel, _sender: Id) {
    crate::backend::send_action("clipboard-history");
}

unsafe extern "C" fn on_diary(_this: Id, _cmd: Sel, _sender: Id) {
    crate::backend::send_action("open-diary");
}

unsafe extern "C" fn on_convert_clipboard(_this: Id, _cmd: Sel, _sender: Id) {
    crate::backend::send_action("convert-clipboard");
}

unsafe extern "C" fn on_open_search(_this: Id, _cmd: Sel, _sender: Id) {
    crate::backend::send_action("open-search");
}

unsafe extern "C" fn on_reload(_this: Id, _cmd: Sel, _sender: Id) {
    crate::backend::send_action("reload-config");
}

unsafe extern "C" fn on_restart(_this: Id, _cmd: Sel, _sender: Id) {
    crate::backend::send_action("restart-agent");
}

unsafe extern "C" fn on_check_updates(_this: Id, _cmd: Sel, _sender: Id) {
    crate::backend::send_action("update-check");
}

unsafe extern "C" fn on_quit(_this: Id, _cmd: Sel, _sender: Id) {
    if !crate::backend::send_action("quit") {
        std::process::exit(0);
    }
}

unsafe fn class(name: &str) -> Id {
    let name = CString::new(name).expect("class name");
    objc_getClass(name.as_ptr())
}

fn selector(name: &str) -> Sel {
    let name = CString::new(name).expect("selector");
    // SAFETY: the name is NUL-terminated and stays alive for the call.
    unsafe { sel_registerName(name.as_ptr()) }
}

unsafe fn string(value: &str) -> Id {
    let value = CString::new(value).expect("string");
    let send: MsgCStr = std::mem::transmute(objc_msgSend as *const ());
    send(
        class("NSString"),
        selector("stringWithUTF8String:"),
        value.as_ptr(),
    )
}

unsafe fn msg0(receiver: Id, selector: Sel) -> Id {
    let send: Msg0 = std::mem::transmute(objc_msgSend as *const ());
    send(receiver, selector)
}

unsafe fn msg1_obj(receiver: Id, selector: Sel, value: Id) -> Id {
    let send: Msg1Obj = std::mem::transmute(objc_msgSend as *const ());
    send(receiver, selector, value)
}
