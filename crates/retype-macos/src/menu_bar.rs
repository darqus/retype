//! Minimal macOS menu bar item.
//!
//! Uses the Objective-C runtime directly so the crate stays dependency-free.
//! The menu bar must run on the main thread; the agent runs on a worker.

use std::ffi::{c_char, c_void, CString};
use std::sync::atomic::{AtomicUsize, Ordering};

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

type Msg0 = unsafe extern "C" fn(Id, Sel) -> Id;
type Msg1Obj = unsafe extern "C" fn(Id, Sel, Id) -> Id;
type Msg1Int = unsafe extern "C" fn(Id, Sel, isize) -> i32;
type Msg1F64 = unsafe extern "C" fn(Id, Sel, f64) -> Id;
type Msg3Obj = unsafe extern "C" fn(Id, Sel, Id, Sel, Id) -> Id;
type MsgCStr = unsafe extern "C" fn(Id, Sel, *const c_char) -> Id;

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
    class_addMethod(
        delegate_class,
        selector("toggle:"),
        on_toggle as *const c_void,
        types,
    );
    class_addMethod(
        delegate_class,
        selector("undo:"),
        on_undo as *const c_void,
        types,
    );
    class_addMethod(
        delegate_class,
        selector("convert:"),
        on_convert as *const c_void,
        types,
    );
    class_addMethod(
        delegate_class,
        selector("switchLayout:"),
        on_switch_layout as *const c_void,
        types,
    );
    class_addMethod(
        delegate_class,
        selector("settings:"),
        on_settings as *const c_void,
        types,
    );
    class_addMethod(
        delegate_class,
        selector("history:"),
        on_history as *const c_void,
        types,
    );
    class_addMethod(
        delegate_class,
        selector("diary:"),
        on_diary as *const c_void,
        types,
    );
    class_addMethod(
        delegate_class,
        selector("convertClipboard:"),
        on_convert_clipboard as *const c_void,
        types,
    );
    class_addMethod(
        delegate_class,
        selector("openSearch:"),
        on_open_search as *const c_void,
        types,
    );
    class_addMethod(
        delegate_class,
        selector("reload:"),
        on_reload as *const c_void,
        types,
    );
    class_addMethod(
        delegate_class,
        selector("restart:"),
        on_restart as *const c_void,
        types,
    );
    class_addMethod(
        delegate_class,
        selector("checkUpdates:"),
        on_check_updates as *const c_void,
        types,
    );
    class_addMethod(
        delegate_class,
        selector("quit:"),
        on_quit as *const c_void,
        types,
    );
    objc_registerClassPair(delegate_class);
    let delegate = msg0(msg0(delegate_class, selector("alloc")), selector("init"));
    DELEGATE.store(delegate as usize, Ordering::Relaxed);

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
    let title = string("RT");
    msg1_obj(button, selector("setTitle:"), title);

    let menu = msg0(msg0(class("NSMenu"), selector("alloc")), selector("init"));

    let toggle = {
        let send: Msg3Obj = std::mem::transmute(objc_msgSend as *const ());
        send(
            msg0(class("NSMenuItem"), selector("alloc")),
            selector("initWithTitle:action:keyEquivalent:"),
            string("Toggle auto-switch"),
            selector("toggle:"),
            string(""),
        )
    };
    msg1_obj(toggle, selector("setTarget:"), delegate);
    msg1_obj(menu, selector("addItem:"), toggle);

    let undo = {
        let send: Msg3Obj = std::mem::transmute(objc_msgSend as *const ());
        send(
            msg0(class("NSMenuItem"), selector("alloc")),
            selector("initWithTitle:action:keyEquivalent:"),
            string("Undo last switch"),
            selector("undo:"),
            string(""),
        )
    };
    msg1_obj(undo, selector("setTarget:"), delegate);
    msg1_obj(menu, selector("addItem:"), undo);

    let convert = {
        let send: Msg3Obj = std::mem::transmute(objc_msgSend as *const ());
        send(
            msg0(class("NSMenuItem"), selector("alloc")),
            selector("initWithTitle:action:keyEquivalent:"),
            string("Convert last word"),
            selector("convert:"),
            string(""),
        )
    };
    msg1_obj(convert, selector("setTarget:"), delegate);
    msg1_obj(menu, selector("addItem:"), convert);

    let switch_layout = {
        let send: Msg3Obj = std::mem::transmute(objc_msgSend as *const ());
        send(
            msg0(class("NSMenuItem"), selector("alloc")),
            selector("initWithTitle:action:keyEquivalent:"),
            string("Switch layout"),
            selector("switchLayout:"),
            string(""),
        )
    };
    msg1_obj(switch_layout, selector("setTarget:"), delegate);
    msg1_obj(menu, selector("addItem:"), switch_layout);

    let settings = {
        let send: Msg3Obj = std::mem::transmute(objc_msgSend as *const ());
        send(
            msg0(class("NSMenuItem"), selector("alloc")),
            selector("initWithTitle:action:keyEquivalent:"),
            string("Settings"),
            selector("settings:"),
            string(""),
        )
    };
    msg1_obj(settings, selector("setTarget:"), delegate);
    msg1_obj(menu, selector("addItem:"), settings);

    let history = {
        let send: Msg3Obj = std::mem::transmute(objc_msgSend as *const ());
        send(
            msg0(class("NSMenuItem"), selector("alloc")),
            selector("initWithTitle:action:keyEquivalent:"),
            string("Clipboard history"),
            selector("history:"),
            string(""),
        )
    };
    msg1_obj(history, selector("setTarget:"), delegate);
    msg1_obj(menu, selector("addItem:"), history);

    let diary = {
        let send: Msg3Obj = std::mem::transmute(objc_msgSend as *const ());
        send(
            msg0(class("NSMenuItem"), selector("alloc")),
            selector("initWithTitle:action:keyEquivalent:"),
            string("Diary"),
            selector("diary:"),
            string(""),
        )
    };
    msg1_obj(diary, selector("setTarget:"), delegate);
    msg1_obj(menu, selector("addItem:"), diary);

    let convert_clipboard = {
        let send: Msg3Obj = std::mem::transmute(objc_msgSend as *const ());
        send(
            msg0(class("NSMenuItem"), selector("alloc")),
            selector("initWithTitle:action:keyEquivalent:"),
            string("Convert clipboard"),
            selector("convertClipboard:"),
            string(""),
        )
    };
    msg1_obj(convert_clipboard, selector("setTarget:"), delegate);
    msg1_obj(menu, selector("addItem:"), convert_clipboard);

    let open_search = {
        let send: Msg3Obj = std::mem::transmute(objc_msgSend as *const ());
        send(
            msg0(class("NSMenuItem"), selector("alloc")),
            selector("initWithTitle:action:keyEquivalent:"),
            string("Open search"),
            selector("openSearch:"),
            string(""),
        )
    };
    msg1_obj(open_search, selector("setTarget:"), delegate);
    msg1_obj(menu, selector("addItem:"), open_search);

    let reload = {
        let send: Msg3Obj = std::mem::transmute(objc_msgSend as *const ());
        send(
            msg0(class("NSMenuItem"), selector("alloc")),
            selector("initWithTitle:action:keyEquivalent:"),
            string("Reload configuration"),
            selector("reload:"),
            string(""),
        )
    };
    msg1_obj(reload, selector("setTarget:"), delegate);
    msg1_obj(menu, selector("addItem:"), reload);

    let restart = {
        let send: Msg3Obj = std::mem::transmute(objc_msgSend as *const ());
        send(
            msg0(class("NSMenuItem"), selector("alloc")),
            selector("initWithTitle:action:keyEquivalent:"),
            string("Restart Retype"),
            selector("restart:"),
            string(""),
        )
    };
    msg1_obj(restart, selector("setTarget:"), delegate);
    msg1_obj(menu, selector("addItem:"), restart);

    let updates = {
        let send: Msg3Obj = std::mem::transmute(objc_msgSend as *const ());
        send(
            msg0(class("NSMenuItem"), selector("alloc")),
            selector("initWithTitle:action:keyEquivalent:"),
            string("Check for updates"),
            selector("checkUpdates:"),
            string(""),
        )
    };
    msg1_obj(updates, selector("setTarget:"), delegate);
    msg1_obj(menu, selector("addItem:"), updates);

    let quit = {
        let send: Msg3Obj = std::mem::transmute(objc_msgSend as *const ());
        send(
            msg0(class("NSMenuItem"), selector("alloc")),
            selector("initWithTitle:action:keyEquivalent:"),
            string("Quit Retype"),
            selector("quit:"),
            string("q"),
        )
    };
    msg1_obj(quit, selector("setTarget:"), delegate);
    msg1_obj(menu, selector("addItem:"), quit);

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
    crate::backend::send_action("quit");
    std::process::exit(0);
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
