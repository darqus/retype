//! Linux backends for Retype.
//!
//! X11 is the first fully supported backend. Wayland is detected and reported
//! honestly; see [`session`].

#![cfg(target_os = "linux")]

pub mod atspi_indicator;
pub mod clipboard;
pub mod clipboard_owner;
mod keysyms;
pub mod session;
pub mod x11;

pub use clipboard::SystemClipboard;
pub use session::{DisplayServer, SessionInfo};
pub use x11::{PlannedKey, RawKey, X11Event, X11Platform};
