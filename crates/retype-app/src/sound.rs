//! Short feedback sounds for layout switches.

use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// Play the switch sound. Falls back to the terminal bell.
pub fn play_switch() {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    if spawn("canberra-gtk-play", &["-i", "complete"]) {
        return;
    }
    const SOUND: &str = "/usr/share/sounds/freedesktop/stereo/complete.oga";
    if std::path::Path::new(SOUND).exists() && spawn("pw-play", &[SOUND]) {
        return;
    }
    print!("\x07");
    let _ = std::io::Write::flush(&mut std::io::stdout());
}

fn spawn(command: &str, args: &[&str]) -> bool {
    Command::new(command)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}
