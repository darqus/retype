//! Developer tools for exercising Retype's input path on Linux.
//!
//! Subcommands:
//! - `type <text> [delay-ms]` - type on a virtual keyboard
//! - `click <x> <y>` - click with a virtual absolute pointer (0..32767)
//! - `vkbd <seconds>` - dump events from the Retype virtual keyboard
//! - `pty <bytes>` - feed escaped bytes to an interactive bash in a pty and
//!   print what it renders
//! - `x11 [--paste] [--daemon PATH] [--display :N] <text>` - run the daemon
//!   against an isolated Xvfb window, or with `--paste` stage the text in the
//!   clipboard and paste it, and print what the window received
//! - `sandbox x11 [options] <text>` - run the X11 testbed in a Bubblewrap
//!   namespace with private `/tmp` and `/dev`
//! - `ui [--daemon PATH] [--delay MS] [--manual-only]` - open two visible X11
//!   test windows: an automated case runner and a manual typing window
//!
//! Escaped bytes understand `\n`, `\r`, `\t`, `\0`, `\\`, and `\xNN`.

#![warn(clippy::undocumented_unsafe_blocks)]

use std::process::ExitCode;

#[cfg(target_os = "linux")]
mod linux;

fn main() -> ExitCode {
    #[cfg(target_os = "linux")]
    {
        linux::main()
    }
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("retype-testbed is Linux only");
        ExitCode::FAILURE
    }
}

/// Parse an escaped byte string.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn parse_bytes(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.extend(c.to_string().as_bytes());
            continue;
        }
        match chars.next() {
            Some('n') => out.push(b'\n'),
            Some('r') => out.push(b'\r'),
            Some('t') => out.push(b'\t'),
            Some('0') => out.push(0),
            Some('\\') => out.push(b'\\'),
            Some('x') => {
                let high = chars.next().and_then(|c| c.to_digit(16));
                let low = chars.next().and_then(|c| c.to_digit(16));
                match (high, low) {
                    (Some(high), Some(low)) => out.push((high * 16 + low) as u8),
                    _ => out.extend(b"\\x"),
                }
            }
            Some(other) => {
                out.push(b'\\');
                out.extend(other.to_string().as_bytes());
            }
            None => out.push(b'\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_escapes() {
        assert_eq!(parse_bytes("ab\\x7f\\n"), b"ab\x7f\n");
        assert_eq!(parse_bytes("\\x1b[C"), b"\x1b[C");
        assert_eq!(parse_bytes("\\t\\\\\\0"), b"\t\\\0");
        assert_eq!(parse_bytes("привет"), "привет".as_bytes());
    }

    #[test]
    fn keeps_unknown_escapes() {
        assert_eq!(parse_bytes("\\q"), b"\\q");
        assert_eq!(parse_bytes("\\x"), b"\\x");
    }
}
