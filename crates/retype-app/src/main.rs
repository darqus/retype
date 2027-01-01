//! Retype desktop agent.
//!
//! The Linux agent lives in `linux_main.rs` and is included at the crate root
//! on Linux. Other platforms get a short stub so the whole Cargo workspace
//! still builds and tests there.

#![warn(clippy::undocumented_unsafe_blocks)]

#[cfg(target_os = "linux")]
include!("linux_main.rs");

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("retype is only available on Linux");
}
