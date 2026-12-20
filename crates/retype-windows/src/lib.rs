//! Windows backend for Retype.
//!
//! Implements foreground-application identity, layout enumeration and switching,
//! Unicode text injection, keyboard capture, and password/editability detection.

#![warn(clippy::undocumented_unsafe_blocks)]

pub mod hotkeys;

#[cfg(windows)]
mod backend;
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod tray;

#[cfg(windows)]
pub use backend::WindowsPlatform;
#[cfg(windows)]
pub use capture::{
    WindowsKeyCapture, HOTKEY_MOD_ALT, HOTKEY_MOD_CTRL, HOTKEY_MOD_SHIFT, HOTKEY_MOD_WIN,
};
#[cfg(windows)]
pub use tray::start as start_tray;
