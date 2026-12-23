//! Linux implementations of the testbed commands.

use std::fs::File;
use std::io::{BufRead, Read, Write};
use std::os::fd::BorrowedFd;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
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
        "key" => send_keys(&rest),
        "xtype" => type_x11(&rest),
        "click" => click(&rest),
        "vkbd" => dump_vkbd(&rest),
        "pty" => run_pty(&rest),
        "x11" => run_x11(&rest),
        "sandbox" => run_sandbox(&rest),
        "ui" => run_ui(&rest),
        other => {
            eprintln!("retype-testbed: unknown command `{other}`");
            eprintln!("commands: type, xtype, click, vkbd, pty, x11, sandbox, ui");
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

/// Send raw evdev key codes through a virtual keyboard.
///
/// Unlike `type`, this takes numeric codes, so every key the kernel knows
/// (Pause, arrows, modifiers) can be exercised.
fn send_keys(args: &[String]) -> Result<(), String> {
    let codes: Vec<KeyCode> = args
        .iter()
        .map(|arg| {
            arg.parse::<u16>()
                .map(KeyCode::new)
                .map_err(|_| format!("not a key code: {arg}"))
        })
        .collect::<Result<_, _>>()?;
    if codes.is_empty() {
        return Err("key needs at least one evdev code".into());
    }
    let mut keys = AttributeSet::<KeyCode>::new();
    // Look like a real keyboard so input daemons treat it as one.
    for code in [
        KeyCode::KEY_A,
        KeyCode::KEY_Z,
        KeyCode::KEY_SPACE,
        KeyCode::KEY_ENTER,
    ] {
        keys.insert(code);
    }
    for code in &codes {
        keys.insert(*code);
    }
    let mut keyboard = VirtualDevice::builder()
        .map_err(|error| error.to_string())?
        .name("Retype test keyboard")
        .with_keys(&keys)
        .map_err(|error| error.to_string())?
        .build()
        .map_err(|error| error.to_string())?;
    // Let the compositor and the daemon hotplug the device (the daemon
    // rescans every two seconds) before the first event.
    thread::sleep(Duration::from_millis(2500));
    for code in &codes {
        keyboard
            .emit(&[InputEvent::new(EventType::KEY.0, code.code(), 1)])
            .map_err(|error| error.to_string())?;
        thread::sleep(Duration::from_millis(15));
    }
    for code in codes.iter().rev() {
        keyboard
            .emit(&[InputEvent::new(EventType::KEY.0, code.code(), 0)])
            .map_err(|error| error.to_string())?;
        thread::sleep(Duration::from_millis(15));
    }
    Ok(())
}

fn type_text(args: &[String]) -> Result<(), String> {
    let text = args.first().ok_or("type needs text")?;
    let delay: u64 = args
        .get(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(60);
    let wait = args.get(2).map(std::path::Path::new);

    let mut keys = AttributeSet::<KeyCode>::new();
    keys.insert(KeyCode::KEY_LEFTSHIFT);
    keys.insert(KeyCode::KEY_7);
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
        if c == '&' {
            keyboard
                .emit(&[InputEvent::new(
                    EventType::KEY.0,
                    KeyCode::KEY_LEFTSHIFT.code(),
                    1,
                )])
                .map_err(|error| error.to_string())?;
            keyboard
                .emit(&[InputEvent::new(EventType::KEY.0, KeyCode::KEY_7.code(), 1)])
                .map_err(|error| error.to_string())?;
            keyboard
                .emit(&[InputEvent::new(EventType::KEY.0, KeyCode::KEY_7.code(), 0)])
                .map_err(|error| error.to_string())?;
            keyboard
                .emit(&[InputEvent::new(
                    EventType::KEY.0,
                    KeyCode::KEY_LEFTSHIFT.code(),
                    0,
                )])
                .map_err(|error| error.to_string())?;
            thread::sleep(Duration::from_millis(delay));
            continue;
        }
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

/// Type text through XTEST with physical keycodes on the running display.
///
/// Unlike `type` (a uinput device, which Xvfb does not hotplug) this works in
/// the synthetic soak session and, unlike `xdotool type`, never remaps a
/// keycode: the active layout decides what each key produces.
fn type_x11(args: &[String]) -> Result<(), String> {
    let text = args.first().ok_or("xtype needs text")?;
    let delay: u64 = args
        .get(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(50);
    let display = std::env::var("DISPLAY").map_err(|_| "xtype needs DISPLAY")?;
    let typer = PhysicalTyper::connect(&display)?;
    for c in text.replace("\\n", "\n").chars() {
        typer.type_char(c)?;
        thread::sleep(Duration::from_millis(delay));
    }
    // The process exits right after this: make sure the server processed
    // every press and release, or a pending key can stay down and repeat.
    typer.sync()?;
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
    // SAFETY: all pointers are valid locals and `size` is an initialized
    // winsize; the call reports failure through its return value.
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

    // SAFETY: `slave` is an open descriptor from openpty and is cloned
    // immediately, before it is closed below.
    let stdin = unsafe { BorrowedFd::borrow_raw(slave) }
        .try_clone_to_owned()
        .map_err(|error| error.to_string())?;
    let stdout = stdin.try_clone().map_err(|error| error.to_string())?;
    let mut child = std::process::Command::new("bash")
        .args(["--norc", "--noprofile", "-i"])
        .env("TERM", "xterm")
        // The caller's prompt hook must not leak into the test shell.
        .env_remove("PROMPT_COMMAND")
        .env_remove("BASH_ENV")
        .env_remove("ENV")
        .stdin(Stdio::from(stdin))
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(
            // SAFETY: as above; `slave` is still open here.
            unsafe { BorrowedFd::borrow_raw(slave) }
                .try_clone_to_owned()
                .map_err(|error| error.to_string())?,
        ))
        .spawn()
        .map_err(|error| error.to_string())?;
    // SAFETY: the child owns the clones, so the original slave descriptor is
    // closed exactly once here.
    unsafe { libc::close(slave) };

    // SAFETY: `master` is open from openpty and the clone owns its own
    // descriptor.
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
    // SAFETY: the caller passes an open descriptor; the result is an owned
    // duplicate and the original stays valid.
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

/// Options for the isolated X11 run.
#[derive(Debug, PartialEq, Eq)]
struct X11Options {
    text: String,
    daemon: Option<PathBuf>,
    display: Option<String>,
    /// Paste the text through the clipboard instead of typing it.
    paste: bool,
    /// Delay between typed keys, in milliseconds.
    delay: u64,
    /// Let the daemon switch the layout (enables early decisions).
    early: bool,
}

fn parse_x11_args(args: &[String]) -> Result<X11Options, String> {
    let mut text = None;
    let mut daemon = None;
    let mut display = None;
    let mut paste = false;
    let mut delay = 120;
    let mut early = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--daemon" => {
                index += 1;
                daemon = Some(PathBuf::from(
                    args.get(index).ok_or("`--daemon` needs a path")?,
                ));
            }
            "--display" => {
                index += 1;
                display = Some(args.get(index).ok_or("`--display` needs a value")?.clone());
            }
            "--delay" => {
                index += 1;
                delay = args
                    .get(index)
                    .ok_or("`--delay` needs milliseconds")?
                    .parse()
                    .map_err(|_| "`--delay` needs a number")?;
            }
            "--paste" => paste = true,
            "--early" => early = true,
            other if text.is_none() => text = Some(other.to_string()),
            other => return Err(format!("unexpected argument `{other}`")),
        }
        index += 1;
    }
    Ok(X11Options {
        text: text.ok_or("x11 needs text")?,
        daemon,
        display,
        paste,
        delay,
        early,
    })
}

/// Child processes and server files cleaned up when the run ends.
#[derive(Default)]
struct Children {
    processes: Vec<Child>,
    files: Vec<PathBuf>,
}

impl Children {
    fn spawn(&mut self, child: Child) {
        self.processes.push(child);
    }
}

#[derive(Debug)]
struct UiOptions {
    daemon: Option<PathBuf>,
    delay: u64,
    interval: u64,
    manual_only: bool,
}

fn parse_ui_args(args: &[String]) -> Result<UiOptions, String> {
    let mut daemon = None;
    let mut delay = 180;
    let mut interval = 1200;
    let mut manual_only = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--daemon" => {
                index += 1;
                daemon = Some(PathBuf::from(
                    args.get(index).ok_or("`--daemon` needs a path")?,
                ));
            }
            "--delay" => {
                index += 1;
                delay = args
                    .get(index)
                    .ok_or("`--delay` needs milliseconds")?
                    .parse()
                    .map_err(|_| "`--delay` needs a number")?;
            }
            "--interval" => {
                index += 1;
                interval = args
                    .get(index)
                    .ok_or("`--interval` needs milliseconds")?
                    .parse()
                    .map_err(|_| "`--interval` needs a number")?;
            }
            "--manual-only" => manual_only = true,
            other => return Err(format!("unexpected ui argument `{other}`")),
        }
        index += 1;
    }
    Ok(UiOptions {
        daemon,
        delay,
        interval,
        manual_only,
    })
}

fn run_ui(args: &[String]) -> Result<(), String> {
    let options = parse_ui_args(args)?;
    let display = std::env::var("DISPLAY").map_err(|_| {
        "X11/XWayland DISPLAY is required; run this UI test on an X11 or XWayland session"
    })?;
    if std::env::var_os("WAYLAND_DISPLAY").is_some()
        && std::process::Command::new("xdotool")
            .env("DISPLAY", &display)
            .arg("getdisplaygeometry")
            .output()
            .is_err()
    {
        return Err("no usable X11/XWayland display for the visible test UI".into());
    }
    if xdotool(&display, &["getdisplaygeometry"]).is_err() {
        return Err(format!("cannot access X11 display `{display}`"));
    }

    run_tool(None, "setxkbmap", &["-layout", "us,ru"], Some(&display))?;

    let dir = work_dir();
    let config_home = dir.join("config");
    let config_file = config_home.join("retype").join("config.conf");
    std::fs::create_dir_all(config_file.parent().unwrap())
        .map_err(|error| format!("cannot create {}: {error}", config_file.display()))?;
    std::fs::write(
        &config_file,
        "auto-switch = true\nsound = true\ninjection = paste\nlayout-switch = super-space\npaste-shortcut = ctrl-shift-v\n",
    )
    .map_err(|error| error.to_string())?;

    let mut children = Children::default();
    let daemon = options
        .daemon
        .or_else(default_daemon)
        .ok_or("no retype binary: pass `--daemon PATH` or set RETYPE_BIN")?;
    children.spawn(
        Command::new(&daemon)
            .env("DISPLAY", &display)
            .env("XDG_SESSION_TYPE", "x11")
            .env("XDG_CONFIG_HOME", &config_home)
            // Keep the daemon away from the user's runtime directory: the
            // GNOME layout bridge file there describes the real session, not
            // this Xvfb.
            .env("XDG_RUNTIME_DIR", dir.join("run"))
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .spawn()
            .map_err(|error| format!("cannot start {}: {error}", daemon.display()))?,
    );
    thread::sleep(Duration::from_millis(1500));

    children.spawn(
        Command::new("xterm")
            .args([
                "-title",
                "Retype test: automated cases",
                "-name",
                "retype-testbed-auto",
                "-geometry",
                "72x22+20+20",
                "-e",
                "cat",
            ])
            .env("DISPLAY", &display)
            .spawn()
            .map_err(|error| format!("cannot start automated xterm: {error}"))?,
    );
    children.spawn(
        Command::new("xterm")
            .args([
                "-title",
                "Retype test: manual",
                "-name",
                "retype-testbed-manual",
                "-geometry",
                "72x22+760+20",
                "-e",
                "cat",
            ])
            .env("DISPLAY", &display)
            .spawn()
            .map_err(|error| format!("cannot start manual xterm: {error}"))?,
    );

    let auto_window = wait_for("the automated test window", Duration::from_secs(5), || {
        xdotool(
            &display,
            &["search", "--name", "Retype test: automated cases"],
        )
        .ok()
        .and_then(|out| out.lines().next().map(str::to_string))
    })?;
    let manual_window = wait_for("the manual test window", Duration::from_secs(5), || {
        xdotool(&display, &["search", "--name", "Retype test: manual"])
            .ok()
            .and_then(|out| out.lines().next().map(str::to_string))
    })?;

    println!(
        "Visible test UI ready on DISPLAY={display}\n\
         Automated:  {auto_window}\n\
         Manual:     {manual_window}\n\
         Stop: Ctrl+C or close both windows."
    );

    if !options.manual_only {
        let cases = [
            ("wrong layout", "ghbdtn "),
            ("reverse layout", "руддщ "),
            ("correct text", "привет "),
            ("punctuation", "ltkf& "),
            ("full phrase", "ghbdtn rfr ltkf& "),
        ];
        for (name, text) in cases {
            println!("typing case: {name}");
            xdotool(&display, &["windowfocus", "--sync", &auto_window])?;
            for c in text.chars() {
                match c {
                    '&' => {
                        let _ = xdotool(&display, &["key", "--clearmodifiers", "shift+7"])?;
                    }
                    ' ' => {
                        let _ = xdotool(&display, &["key", "--clearmodifiers", "space"])?;
                    }
                    c => {
                        let _ = xdotool(
                            &display,
                            &[
                                "type",
                                "--delay",
                                &options.delay.to_string(),
                                "--",
                                &c.to_string(),
                            ],
                        )?;
                    }
                }
            }
            let _ = xdotool(&display, &["key", "--clearmodifiers", "Return"])?;
            thread::sleep(Duration::from_millis(options.interval));
        }
    }

    xdotool(&display, &["windowfocus", &manual_window])?;
    println!("Manual test window is focused. Type Russian/English text directly.");
    println!("Press Enter here to stop Retype and close the test UI.");
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    Ok(())
}

impl Drop for Children {
    fn drop(&mut self) {
        // In reverse spawn order: the daemon (and the window) must stop
        // before the X server, otherwise a daemon that sees its connection
        // die restarts itself and attaches to the next test's server, which
        // reuses the display number.
        for child in &mut self.processes.iter_mut().rev() {
            let _ = child.kill();
            let _ = child.wait();
        }
        // A killed X server leaves its socket and lock behind.
        for path in &self.files {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn run_sandbox(args: &[String]) -> Result<(), String> {
    let subcommand = args.first().map(String::as_str).unwrap_or_default();
    if subcommand != "x11" {
        return Err("sandbox currently supports only `sandbox x11 [options] <text>`".into());
    }

    let bwrap = std::env::var_os("BWRAP")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("bwrap"));
    if bwrap.as_os_str() == std::ffi::OsStr::new("bwrap")
        && std::process::Command::new("bwrap")
            .arg("--version")
            .output()
            .is_err()
    {
        return Err(
            "Bubblewrap (`bwrap`) is required; install it and retry `retype-testbed sandbox x11 ...`"
                .into(),
        );
    }

    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let exe_dir = exe
        .parent()
        .ok_or("cannot locate testbed executable directory")?;

    let mut command = Command::new(&bwrap);
    command
        .arg("--unshare-all")
        .arg("--die-with-parent")
        .arg("--clearenv")
        .args(["--proc", "/proc"])
        .args(["--dev", "/dev"])
        .args(["--tmpfs", "/tmp"]);

    for path in ["/usr", "/bin", "/lib", "/lib64", "/etc/fonts", "/etc/X11"] {
        if Path::new(path).exists() {
            command.args(["--ro-bind", path, path]);
        }
    }

    command.args([
        "--ro-bind",
        exe_dir.to_str().ok_or("invalid executable path")?,
        exe_dir.to_str().ok_or("invalid executable path")?,
    ]);
    command
        .args(["--setenv", "PATH", "/usr/bin:/bin"])
        .args(["--setenv", "TERM", "xterm"])
        .args(["--setenv", "LANG", "C.UTF-8"])
        .arg(exe);

    for arg in args {
        command.arg(arg);
    }

    let status = command
        .status()
        .map_err(|error| format!("cannot start Bubblewrap sandbox: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "sandbox exited with status {}",
            status.code().unwrap_or(-1)
        ))
    }
}

/// Types text by pressing physical keys through XTEST.
///
/// Unlike `xdotool type`, this never remaps a keycode to fit a character into
/// the active group: the X server's current keyboard layout decides what the
/// pressed keys produce, exactly like a user typing on the keyboard.
struct PhysicalTyper {
    conn: x11rb::rust_connection::RustConnection,
    root: x11rb::protocol::xproto::Window,
    keys: std::collections::HashMap<u32, (u8, bool)>,
    shift: u8,
}

impl PhysicalTyper {
    fn connect(display: &str) -> Result<Self, String> {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::ConnectionExt as _;

        let (conn, screen) = x11rb::connect(Some(display)).map_err(|error| error.to_string())?;
        let root = conn.setup().roots[screen].root;
        let min = conn.setup().min_keycode;
        let max = conn.setup().max_keycode;
        let reply = conn
            .get_keyboard_mapping(min, max - min + 1)
            .map_err(|error| error.to_string())?
            .reply()
            .map_err(|error| error.to_string())?;
        let per = reply.keysyms_per_keycode as usize;
        let mut keys = std::collections::HashMap::new();
        // Group 1 only: level 0 is the plain key, level 1 with Shift.
        for keycode in min..=max {
            for (level, shift) in [(0usize, false), (1, true)] {
                let offset = (keycode - min) as usize * per + level;
                if let Some(keysym) = reply.keysyms.get(offset).copied() {
                    keys.entry(keysym).or_insert((keycode, shift));
                }
            }
        }
        let shift = keys.get(&0xffe1).map(|(code, _)| *code).unwrap_or(50);
        Ok(Self {
            conn,
            root,
            keys,
            shift,
        })
    }

    fn sync(&self) -> Result<(), String> {
        use x11rb::wrapper::ConnectionExt as _;

        self.conn.sync().map_err(|error| error.to_string())
    }

    fn press(&self, keycode: u8, press: bool) -> Result<(), String> {
        use x11rb::protocol::xproto::{KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
        use x11rb::protocol::xtest::ConnectionExt as _;

        let event_type = if press {
            KEY_PRESS_EVENT
        } else {
            KEY_RELEASE_EVENT
        };
        self.conn
            .xtest_fake_input(event_type, keycode, 0, self.root, 0, 0, 0)
            .map_err(|error| error.to_string())?
            .check()
            .map_err(|error| error.to_string())
    }

    fn type_char(&self, c: char) -> Result<(), String> {
        use x11rb::connection::Connection;

        let keysym = match c {
            '\n' => 0xff0d,   // Return
            '\x08' => 0xff08, // Backspace
            c if (c as u32) <= 0xff => c as u32,
            _ => return Err(format!("no group-1 keysym for {c:?}")),
        };
        let (keycode, shift) = self
            .keys
            .get(&keysym)
            .copied()
            .ok_or_else(|| format!("no key for {c:?}"))?;
        if shift {
            self.press(self.shift, true)?;
        }
        self.press(keycode, true)?;
        self.press(keycode, false)?;
        if shift {
            self.press(self.shift, false)?;
        }
        self.conn.flush().map_err(|error| error.to_string())
    }
}

fn run_x11(args: &[String]) -> Result<(), String> {
    let options = parse_x11_args(args)?;
    let display = match options.display.clone() {
        Some(display) => display,
        None => free_display()?,
    };
    if xdotool(&display, &["getdisplaygeometry"]).is_ok() {
        return Err(format!("display {display} is already in use"));
    }

    let dir = work_dir();
    let config_home = dir.join("config");
    let config_file = config_home.join("retype").join("config.conf");
    std::fs::create_dir_all(config_file.parent().unwrap())
        .map_err(|error| format!("cannot create {}: {error}", config_file.display()))?;
    std::fs::write(
        &config_file,
        format!(
            "auto-switch = true\nsound = false\ninjection = {}\nlayout-switch = super-space\npaste-shortcut = ctrl-shift-v\n",
            if options.early {
                "layout-switch"
            } else {
                "paste"
            }
        ),
    )
    .map_err(|error| error.to_string())?;
    let received = dir.join("received.txt");
    let _ = std::fs::remove_file(&received);

    let mut children = Children::default();

    // -noreset keeps the keyboard layout when the last client disconnects.
    children.spawn(
        Command::new("Xvfb")
            .args([&display, "-noreset", "-screen", "0", "1024x768x24"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("cannot start Xvfb: {error}"))?,
    );
    children.files.push(x_socket(&display));
    children.files.push(x_lock(&display));
    wait_for(
        &format!("X server on {display}"),
        Duration::from_secs(5),
        || xdotool(&display, &["getdisplaygeometry"]).ok().map(|_| ()),
    )?;

    // The daemon caches the layout list at connect time.
    run_tool(None, "setxkbmap", &["-layout", "us,ru"], Some(&display))?;

    // Modern terminals paste CLIPBOARD with Ctrl+Shift+V; xterm needs the
    // binding spelled out.
    let command = format!("cat > {}", received.display());
    children.spawn(
        Command::new("xterm")
            .args([
                "-title",
                "retype-testbed",
                "-xrm",
                "XTerm*VT100*translations: #override Ctrl Shift <Key>V: insert-selection(CLIPBOARD)",
                "-e",
                "bash",
                "--norc",
                "-c",
                &command,
            ])
            .env("DISPLAY", &display)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("cannot start xterm: {error}"))?,
    );
    let window = wait_for("the test window", Duration::from_secs(5), || {
        xdotool(&display, &["search", "--name", "retype-testbed"])
            .ok()
            .and_then(|out| out.lines().next().map(str::to_string))
    })?;
    // The window can be found before it is viewable; focusing it then fails
    // with BadMatch, so map it and retry for a moment.
    xdotool(&display, &["windowmap", &window])?;
    wait_for("focus on the test window", Duration::from_secs(5), || {
        xdotool(&display, &["windowfocus", &window]).ok()
    })?;

    // In paste mode the text is staged in the clipboard and pasted into the
    // window, the way the Wayland backend inserts replacements. The owner must
    // stay alive until the target has read the selection.
    let mut clipboard = None;
    if options.paste {
        // arboard reads DISPLAY from the process environment, not from a
        // child command, so point it at the test server explicitly.
        std::env::set_var("DISPLAY", &display);
        let mut owner =
            arboard::Clipboard::new().map_err(|error| format!("no clipboard: {error}"))?;
        owner
            .set_text(options.text.clone())
            .map_err(|error| format!("cannot set the clipboard: {error}"))?;
        clipboard = Some(owner);
        thread::sleep(Duration::from_millis(200));
        xdotool(&display, &["key", "--clearmodifiers", "ctrl+shift+v"])?;
    } else {
        let daemon = options
            .daemon
            .or_else(default_daemon)
            .ok_or("no retype binary: pass `--daemon PATH` or set RETYPE_BIN")?;
        let debug = std::env::var_os("RETYPE_DEBUG").is_some();
        let mut child = Command::new(&daemon)
            .env("DISPLAY", &display)
            .env("XDG_SESSION_TYPE", "x11")
            .env("XDG_CONFIG_HOME", &config_home)
            // Keep the daemon away from the user's runtime directory: the
            // GNOME layout bridge file there describes the real session, not
            // this Xvfb.
            .env("XDG_RUNTIME_DIR", dir.join("run"))
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("cannot start {}: {error}", daemon.display()))?;
        // Wait for the daemon's own readiness line instead of guessing: keys
        // typed before it selects raw key events are never delivered to it.
        let ready = Arc::new(AtomicBool::new(false));
        if let Some(stderr) = child.stderr.take() {
            let flag = Arc::clone(&ready);
            thread::spawn(move || {
                for line in std::io::BufReader::new(stderr)
                    .lines()
                    .map_while(Result::ok)
                {
                    if debug {
                        eprintln!("{line}");
                    }
                    if line.starts_with("ready") {
                        flag.store(true, Ordering::Relaxed);
                    }
                }
            });
        }
        children.spawn(child);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready.load(Ordering::Relaxed) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        let typer = PhysicalTyper::connect(&display)?;
        for c in options.text.chars() {
            // Physical keys: the active layout decides the produced
            // character, so a layout switch mid-text behaves like a user.
            if typer.type_char(c).is_err() {
                let _ = xdotool(
                    &display,
                    &[
                        "type",
                        "--delay",
                        &options.delay.to_string(),
                        "--",
                        &c.to_string(),
                    ],
                )?;
            }
            if c == ' ' {
                thread::sleep(Duration::from_millis(
                    options.delay.saturating_mul(2).max(300),
                ));
            } else {
                thread::sleep(Duration::from_millis(options.delay));
            }
        }
        thread::sleep(Duration::from_millis(1500));
    }
    xdotool(&display, &["key", "Return"])?;

    let text = wait_for("the text in the window", Duration::from_secs(3), || {
        std::fs::read_to_string(&received)
            .ok()
            .filter(|text| !text.is_empty())
    })?;
    drop(clipboard);
    println!("received: {}", text.trim_end_matches('\n'));
    Ok(())
}

fn work_dir() -> PathBuf {
    let base = if Path::new("/tmp/opencode").is_dir() {
        PathBuf::from("/tmp/opencode")
    } else {
        std::env::temp_dir()
    };
    base.join(format!("retype-testbed-x11-{}", std::process::id()))
}

fn x_socket(display: &str) -> PathBuf {
    let number = display
        .split_once(':')
        .map(|(_, rest)| rest)
        .unwrap_or(display)
        .split('.')
        .next()
        .unwrap_or("0");
    PathBuf::from(format!("/tmp/.X11-unix/X{number}"))
}

fn x_lock(display: &str) -> PathBuf {
    let number = display
        .split_once(':')
        .map(|(_, rest)| rest)
        .unwrap_or(display)
        .split('.')
        .next()
        .unwrap_or("0");
    PathBuf::from(format!("/tmp/.X{number}-lock"))
}

/// First display number without a socket or lock file.
fn free_display() -> Result<String, String> {
    (90..=120)
        .map(|number| format!(":{number}"))
        .find(|display| !x_socket(display).exists() && !x_lock(display).exists())
        .ok_or_else(|| "no free X display".to_string())
}

fn default_daemon() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RETYPE_BIN") {
        return Some(PathBuf::from(path));
    }
    let local = PathBuf::from("target/debug/retype");
    Some(if local.exists() {
        local
    } else {
        PathBuf::from("retype")
    })
}

fn xdotool(display: &str, args: &[&str]) -> Result<String, String> {
    let output = run_tool(None, "xdotool", args, Some(display))?;
    Ok(output.trim().to_string())
}

fn run_tool(
    input: Option<&str>,
    program: &str,
    args: &[&str],
    display: Option<&str>,
) -> Result<String, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(display) = display {
        command.env("DISPLAY", display);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot start {program}: {error}"))?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin
            .write_all(input.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("{program}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{program} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn wait_for<T>(
    what: &str,
    timeout: Duration,
    mut check: impl FnMut() -> Option<T>,
) -> Result<T, String> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = check() {
            return Ok(value);
        }
        if Instant::now() >= deadline {
            return Err(format!("timed out waiting for {what}"));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_x11_arguments() {
        let args = |text: &[&str]| -> Vec<String> { text.iter().map(|a| a.to_string()).collect() };
        let options = parse_x11_args(&args(&[
            "ghbdtn ",
            "--daemon",
            "/bin/retype",
            "--display",
            ":42",
        ]))
        .unwrap();
        assert_eq!(
            options,
            X11Options {
                text: "ghbdtn ".into(),
                daemon: Some(PathBuf::from("/bin/retype")),
                display: Some(":42".into()),
                paste: false,
                delay: 120,
                early: false,
            }
        );
        let pasted = parse_x11_args(&args(&["привет ", "--paste", "--delay", "300"])).unwrap();
        assert!(pasted.paste);
        assert_eq!(pasted.delay, 300);
        assert!(!pasted.early);
        assert!(
            parse_x11_args(&args(&["ghbdtn ", "--early"]))
                .unwrap()
                .early
        );
        assert!(parse_x11_args(&args(&[])).is_err());
        assert!(parse_x11_args(&args(&["a", "b"])).is_err());
        assert!(parse_x11_args(&args(&["a", "--daemon"])).is_err());
    }

    #[test]
    fn display_socket_number() {
        assert_eq!(x_socket(":99"), PathBuf::from("/tmp/.X11-unix/X99"));
        assert_eq!(x_socket(":0.1"), PathBuf::from("/tmp/.X11-unix/X0"));
    }

    #[test]
    fn parses_ui_arguments() {
        let args = |text: &[&str]| -> Vec<String> { text.iter().map(|a| a.to_string()).collect() };
        let options = parse_ui_args(&args(&[
            "--daemon",
            "/bin/retype",
            "--delay",
            "250",
            "--interval",
            "900",
            "--manual-only",
        ]))
        .unwrap();
        assert_eq!(options.daemon, Some(PathBuf::from("/bin/retype")));
        assert_eq!(options.delay, 250);
        assert_eq!(options.interval, 900);
        assert!(options.manual_only);
    }
}
