//! Live X11 regression test for slow typing.
//!
//! A replacement runs on the key that ended the token. If it injects while
//! that key is still held, the X server swallows the press and the last
//! character of the replacement is lost (`ghbdtn ` became `привет`).
//!
//! Needs `Xvfb`, `xterm` and `xdotool`, and a built daemon:
//! `cargo build -p retype-app && cargo test -p retype-testbed -- --ignored`.

use std::path::Path;
use std::process::Command;

fn daemon_beside_the_testbed() -> std::path::PathBuf {
    Path::new(env!("CARGO_BIN_EXE_retype-testbed")).with_file_name("retype")
}

#[test]
#[ignore = "needs Xvfb, xterm, xdotool and a built daemon; run with --ignored"]
fn slow_typing_does_not_mangle_the_text() {
    let daemon = daemon_beside_the_testbed();
    assert!(
        daemon.exists(),
        "no daemon at {}: build it with `cargo build -p retype-app`",
        daemon.display()
    );

    // The key that ends a token is held for a while; typing at different
    // speeds changes whether the next key arrives before or after the
    // replacement.
    for delay in ["120", "300", "600"] {
        let output = Command::new(env!("CARGO_BIN_EXE_retype-testbed"))
            .args(["x11", "--delay", delay, "ghbdtn rfr ltkf ", "--daemon"])
            .arg(&daemon)
            .output()
            .expect("run the testbed");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "delay {delay}: the testbed failed\n{stdout}{stderr}"
        );
        assert!(
            stdout.contains("received: привет как дела "),
            "delay {delay}: typing was mangled: {stdout:?}"
        );
    }
}
