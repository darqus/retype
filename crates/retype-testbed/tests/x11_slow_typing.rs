//! Live X11 regression test for slow typing.
//!
//! A replacement runs on the key that ended the token. If it injects while
//! that key is still held, or sleeps first, the next character can land in
//! the middle of the replacement and the text is mangled.
//!
//! Known flake: under heavy CPU load a single injected event can be swallowed
//! by the X server (a key is still held); the injected-event guard then
//! desynchronizes and the rest of the burst is treated as user input, which
//! duplicates fragments. A rerun on an idle machine is the quick check.
//!
//! Needs `Xvfb`, `xterm` and `xdotool`, and a built daemon:
//! `cargo build -p retype-app && cargo test -p retype-testbed -- --ignored`.

#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::Command;

fn daemon_beside_the_testbed() -> std::path::PathBuf {
    Path::new(env!("CARGO_BIN_EXE_retype-testbed")).with_file_name("retype")
}

#[test]
#[ignore = "needs Xvfb, xterm, xdotool and a built daemon; run with --ignored"]
fn typed_text_is_not_mangled() {
    let daemon = daemon_beside_the_testbed();
    assert!(
        daemon.exists(),
        "no daemon at {}: build it with `cargo build -p retype-app`",
        daemon.display()
    );

    // The key that ends a token is held for a while; typing at different
    // speeds changes whether the next key arrives before or after the
    // replacement.
    let cases = [
        ("120", "ghbdtn rfr ltkf ", "привет как дела "),
        ("300", "ghbdtn rfr ltkf ", "привет как дела "),
        ("600", "ghbdtn rfr ltkf ", "привет как дела "),
        ("300", "ghbdtn ", "привет "),
        ("600", "ghbdtn ", "привет "),
        ("300", "Ghbdtn ", "Привет "),
        // The layout follows the conversion, so the trailing `x` is typed on
        // the Russian layout and reaches the window as `ч`.
        ("300", "ghbdtn x", "привет ч"),
        // Digits are layout-independent, so they check the trailing text
        // without depending on the switched layout.
        ("300", "ghbdtn 1", "привет 1"),
        ("300", "kj;f ", "ложа "),
        ("300", "ghbdtn rfr ltkf& ", "привет как дела? "),
        // Nearest-word correction is opt-in now; caps repair is not.
        ("300", "пРИВЕТ ", "Привет "),
        ("60", "ghbdtn ghbdtn ghbdtn ", "привет привет привет "),
        ("600", "Ghbdtn Rfr Ltkf ", "Привет Как Дела "),
        ("600", "GHBDTN ", "ПРИВЕТ "),
    ];

    for (delay, text, expected) in cases {
        let output = Command::new(env!("CARGO_BIN_EXE_retype-testbed"))
            .args(["x11", "--delay", delay, text, "--daemon"])
            .arg(&daemon)
            .output()
            .expect("run the testbed");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "delay {delay} {text:?}: the testbed failed\n{stdout}{stderr}"
        );
        assert!(
            stdout.contains(&format!("received: {expected}")),
            "delay {delay} {text:?}: expected {expected:?}, got {stdout:?}"
        );
    }
}
