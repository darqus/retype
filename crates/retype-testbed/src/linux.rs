//! Linux implementations of the testbed commands.

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::BorrowedFd;
use std::process::{ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, EventType, InputEvent, KeyCode, UinputAbsSetup,
};

pub fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let rest: Vec<String> = args.collect();
    let result = match command.as_str() {
        "type" => type_text(&rest),
        "click" => click(&rest),
        "vkbd" => dump_vkbd(&rest),
        "pty" => run_pty(&rest),
        other => {
            eprintln!("retype-testbed: unknown command `{other}`");
            eprintln!("commands: type, click, vkbd, pty");
            return ExitCode::FAILURE;
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("retype-testbed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn key_code(c: char) -> Option<KeyCode> {
    Some(match c {
        'a' => KeyCode::KEY_A,
        'b' => KeyCode::KEY_B,
        'c' => KeyCode::KEY_C,
        'd' => KeyCode::KEY_D,
        'e' => KeyCode::KEY_E,
        'f' => KeyCode::KEY_F,
        'g' => KeyCode::KEY_G,
        'h' => KeyCode::KEY_H,
        'i' => KeyCode::KEY_I,
        'j' => KeyCode::KEY_J,
        'k' => KeyCode::KEY_K,
        'l' => KeyCode::KEY_L,
        'm' => KeyCode::KEY_M,
        'n' => KeyCode::KEY_N,
        'o' => KeyCode::KEY_O,
        'p' => KeyCode::KEY_P,
        'q' => KeyCode::KEY_Q,
        'r' => KeyCode::KEY_R,
        's' => KeyCode::KEY_S,
        't' => KeyCode::KEY_T,
        'u' => KeyCode::KEY_U,
        'v' => KeyCode::KEY_V,
        'w' => KeyCode::KEY_W,
        'x' => KeyCode::KEY_X,
        'y' => KeyCode::KEY_Y,
        'z' => KeyCode::KEY_Z,
        ' ' => KeyCode::KEY_SPACE,
        '\n' => KeyCode::KEY_ENTER,
        _ => return None,
    })
}

fn type_text(args: &[String]) -> Result<(), String> {
    let text = args.first().ok_or("type needs text")?;
    let delay: u64 = args
        .get(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(60);
    let wait = args.get(2).map(std::path::Path::new);

    let mut keys = AttributeSet::<KeyCode>::new();
    for c in "abcdefghijklmnopqrstuvwxyz \n".chars() {
        if let Some(code) = key_code(c) {
            keys.insert(code);
        }
    }
    let mut keyboard = VirtualDevice::builder()
        .map_err(|error| error.to_string())?
        .name("Retype test keyboard")
        .with_keys(&keys)
        .map_err(|error| error.to_string())?
        .build()
        .map_err(|error| error.to_string())?;

    if let Some(wait) = wait {
        let deadline = Instant::now() + Duration::from_secs(600);
        while !wait.exists() {
            if Instant::now() > deadline {
                return Err("timed out waiting for the daemon".into());
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
    for c in text.replace("\\n", "\n").chars() {
        let Some(code) = key_code(c) else {
            continue;
        };
        keyboard
            .emit(&[InputEvent::new(EventType::KEY.0, code.code(), 1)])
            .map_err(|error| error.to_string())?;
        keyboard
            .emit(&[InputEvent::new(EventType::KEY.0, code.code(), 0)])
            .map_err(|error| error.to_string())?;
        thread::sleep(Duration::from_millis(delay));
    }
    Ok(())
}

fn click(args: &[String]) -> Result<(), String> {
    let x: i32 = args
        .first()
        .and_then(|v| v.parse().ok())
        .ok_or("click needs x")?;
    let y: i32 = args
        .get(1)
        .and_then(|v| v.parse().ok())
        .ok_or("click needs y")?;

    let mut keys = AttributeSet::<KeyCode>::new();
    keys.insert(KeyCode::BTN_LEFT);
    let range = AbsInfo::new(0, 0, 32767, 0, 0, 0);
    let mut pointer = VirtualDevice::builder()
        .map_err(|error| error.to_string())?
        .name("Retype test pointer")
        .with_keys(&keys)
        .map_err(|error| error.to_string())?
        .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode::ABS_X, range))
        .map_err(|error| error.to_string())?
        .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode::ABS_Y, range))
        .map_err(|error| error.to_string())?
        .build()
        .map_err(|error| error.to_string())?;

    pointer
        .emit(&[
            InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_X.0, x),
            InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_Y.0, y),
        ])
        .map_err(|error| error.to_string())?;
    thread::sleep(Duration::from_millis(300));
    for value in [1, 0] {
        pointer
            .emit(&[InputEvent::new(
                EventType::KEY.0,
                KeyCode::BTN_LEFT.code(),
                value,
            )])
            .map_err(|error| error.to_string())?;
    }
    thread::sleep(Duration::from_millis(300));
    Ok(())
}

fn dump_vkbd(args: &[String]) -> Result<(), String> {
    let seconds: u64 = args.first().and_then(|v| v.parse().ok()).unwrap_or(20);
    let mut device = evdev::enumerate()
        .map(|(_, device)| device)
        .find(|device| device.name() == Some("Retype virtual keyboard"))
        .ok_or("Retype virtual keyboard not found; is the daemon running?")?;

    let start = Instant::now();
    let deadline = start + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        let Ok(events) = device.fetch_events() else {
            continue;
        };
        for event in events {
            if event.event_type() == EventType::KEY {
                println!(
                    "{:>6}ms key {} value {}",
                    start.elapsed().as_millis(),
                    event.code(),
                    event.value()
                );
            }
        }
    }
    Ok(())
}

fn run_pty(args: &[String]) -> Result<(), String> {
    let escaped = args.first().ok_or("pty needs escaped bytes")?;
    let bytes = crate::parse_bytes(escaped);

    let mut master = 0;
    let mut slave = 0;
    let size = libc::winsize {
        ws_row: 40,
        ws_col: 120,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    if unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            &size,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }

    let stdin = unsafe { BorrowedFd::borrow_raw(slave) }
        .try_clone_to_owned()
        .map_err(|error| error.to_string())?;
    let stdout = stdin.try_clone().map_err(|error| error.to_string())?;
    let mut child = std::process::Command::new("bash")
        .args(["--norc", "--noprofile", "-i"])
        .env("TERM", "xterm")
        .stdin(Stdio::from(stdin))
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(
            unsafe { BorrowedFd::borrow_raw(slave) }
                .try_clone_to_owned()
                .map_err(|error| error.to_string())?,
        ))
        .spawn()
        .map_err(|error| error.to_string())?;
    unsafe { libc::close(slave) };

    let reader_fd = unsafe { BorrowedFd::borrow_raw(master) }
        .try_clone_to_owned()
        .map_err(|error| error.to_string())?;
    let reader = thread::spawn(move || {
        let mut file = File::from(reader_fd);
        let mut output = Vec::new();
        let _ = file.read_to_end(&mut output);
        output
    });
    let mut writer = File::from(reader_fd_dup(master)?);

    writer
        .write_all(&bytes)
        .map_err(|error| error.to_string())?;
    writer.flush().map_err(|error| error.to_string())?;
    thread::sleep(Duration::from_millis(800));
    writer
        .write_all(b"exit\n")
        .map_err(|error| error.to_string())?;
    writer.flush().map_err(|error| error.to_string())?;

    let _ = child.wait();
    drop(writer);
    let output = reader.join().unwrap_or_default();
    print!("{}", escaped_output(&output));
    Ok(())
}

fn reader_fd_dup(fd: i32) -> Result<std::os::fd::OwnedFd, String> {
    unsafe { BorrowedFd::borrow_raw(fd) }
        .try_clone_to_owned()
        .map_err(|error| error.to_string())
}

/// Render control characters readably, like `cat -v`.
fn escaped_output(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\n' => out.push('\n'),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x1b' => out.push_str("\\e"),
            c if c.is_control() => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}
