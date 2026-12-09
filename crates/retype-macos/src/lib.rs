//! macOS backend for Retype.
//!
//! The shared agent is platform-independent. This crate provides the macOS
//! primitives: TIS layout control, CGEvent text injection, AX foreground
//! context, and secure-input detection. Global event-tap capture is the next
//! step.

#[cfg(target_os = "macos")]
mod backend;
#[cfg(target_os = "macos")]
pub mod menu_bar;

#[cfg(target_os = "macos")]
pub use backend::{MacosKeyCapture, MacosPlatform};
