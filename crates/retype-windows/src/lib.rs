//! Windows backend for Retype.
//!
//! Implements foreground-application identity, layout enumeration and switching,
//! Unicode text injection, keyboard capture, and password/editability detection.

#![warn(clippy::undocumented_unsafe_blocks)]

pub mod hotkeys;
pub mod keys;

#[cfg(windows)]
mod backend;
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod tray;

#[cfg(windows)]
pub use backend::{
    hide_owned_console, initialize_com, open_url, restart_elevated, WindowsPlatform,
};
#[cfg(windows)]
pub use capture::{
    WindowsKeyCapture, HOTKEY_MOD_ALT, HOTKEY_MOD_CTRL, HOTKEY_MOD_SHIFT, HOTKEY_MOD_WIN,
    TEST_INJECTED_MAGIC,
};
#[cfg(windows)]
pub use tray::{
    auto_switch_enabled, send_command, set_auto_switch_state, set_layout_label, set_ui_language,
    start as start_tray,
};
