//! Experimental privileged input backend for Wayland.
//!
//! Wayland does not provide global key capture. This crate reads physical
//! keyboards through `evdev` and injects through a `uinput` virtual keyboard.
//! It requires explicit user-granted access to `/dev/input` and `/dev/uinput`.

#![warn(clippy::undocumented_unsafe_blocks)]
#![cfg(target_os = "linux")]

pub mod access;
pub mod backend;
pub mod keymap;
pub mod layout_group;
pub mod modifiers;
pub mod portal;

pub use access::{AccessError, InputAccess};
pub use backend::WaylandInput;
pub use keymap::WaylandKeymap;
pub use modifiers::{ModifierState, TrackedKey};
pub use portal::GlobalShortcuts;
