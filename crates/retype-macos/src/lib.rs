//! macOS backend for Retype.
//!
//! The shared agent is platform-independent. This crate provides the macOS
//! primitives: TIS layout control, CGEvent text injection, AX foreground
//! context, and secure-input detection. Global event-tap capture is the next
//! step.

#![warn(clippy::undocumented_unsafe_blocks)]

pub mod hotkeys;
pub mod keys;

#[cfg(target_os = "macos")]
mod backend;
#[cfg(target_os = "macos")]
pub mod menu_bar;

#[cfg(target_os = "macos")]
pub use backend::{send_action, MacosKeyCapture, MacosPlatform};
