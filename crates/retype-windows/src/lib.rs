//! Windows backend for Retype.
//!
//! The first slice implements foreground-application identity, layout
//! enumeration and switching, Unicode text injection, and password-field
//! detection. Global keyboard capture is the next M2 step.

#[cfg(windows)]
mod backend;

#[cfg(windows)]
pub use backend::WindowsPlatform;
