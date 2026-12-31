//! Isolated end-to-end test of the Wayland evdev/uinput backend.
//!
//! A fake physical uinput keyboard feeds both Retype (observing evdev, filtered
//! by `RETYPE_EVDEV_DEVICES` so real keyboards are never opened) and a consumer
//! thread that emulates a non-owned compositor. The consumer polls BOTH the
//! fake physical keyboard and Retype's own virtual keyboard, maintaining the
//! focused text field and the active layout group (writing the group file that
//! the GNOME Shell extension normally publishes).
//!
//! Only for headless CI or a udev-isolated desktop (`LIBINPUT_IGNORE_DEVICE`): uinput
//! devices are read by the host compositor unless libinput ignores them!
//! Needs `/dev/uinput` access and `Xvfb` + `setxkbmap` + `dbus-run-session`.
//! Run with: scripts/wayland-e2e.sh

#![cfg(target_os = "linux")]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent, KeyCode};

const TEST_VKBD_NAME: &str = "Retype E2E Virtual Keyboard";
static RIG_SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
const KEY_BACKSPACE: u16 = 14;
const KEY_SPACE: u16 = 57;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_LEFTCTRL: u16 = 29;
const KEY_LEFTMETA: u16 = 125;
const KEY_7: u16 = 8;

/// (evdev code, en lower, en upper, ru lower, ru upper).
const KEYS: &[(u16, char, char, char, char)] = &[
    (16, 'q', 'Q', 'й', 'Й'),
    (17, 'w', 'W', 'ц', 'Ц'),
    (18, 'e', 'E', 'у', 'У'),
    (19, 'r', 'R', 'к', 'К'),
    (20, 't', 'T', 'е', 'Е'),
    (21, 'y', 'Y', 'н', 'Н'),
    (22, 'u', 'U', 'г', 'Г'),
    (23, 'i', 'I', 'ш', 'Ш'),
    (24, 'o', 'O', 'щ', 'Щ'),
    (25, 'p', 'P', 'з', 'З'),
    (30, 'a', 'A', 'ф', 'Ф'),
    (31, 's', 'S', 'ы', 'Ы'),
    (32, 'd', 'D', 'в', 'В'),
    (33, 'f', 'F', 'а', 'А'),
    (34, 'g', 'G', 'п', 'П'),
    (35, 'h', 'H', 'р', 'Р'),
    (36, 'j', 'J', 'о', 'О'),
    (37, 'k', 'K', 'л', 'Л'),
    (38, 'l', 'L', 'д', 'Д'),
    (39, ';', ':', 'ж', 'Ж'),
    (44, 'z', 'Z', 'я', 'Я'),
    (45, 'x', 'X', 'ч', 'Ч'),
    (46, 'c', 'C', 'с', 'С'),
    (47, 'v', 'V', 'м', 'М'),
    (48, 'b', 'B', 'и', 'И'),
    (49, 'n', 'N', 'т', 'Т'),
    (50, 'm', 'M', 'ь', 'Ь'),
];

struct SimState {
    text: String,
    caret: usize,
    group: usize,
    shift: bool,
    ctrl: bool,
    meta: bool,
    /// (source index, keycode) for each press, used only on failure dumps.
    presses: Vec<(usize, u16)>,
}

struct Rig {
    work: PathBuf,
    runtime: PathBuf,
    cfg: PathBuf,
    xvfb: Option<Child>,
    daemon: Option<Child>,
    log: Arc<Mutex<String>>,
    consumer_state: Option<Arc<Mutex<SimState>>>,
    consumer_stop: Option<Arc<AtomicBool>>,
    consumer_join: Option<thread::JoinHandle<()>>,
    physical: Option<VirtualDevice>,
    phys_path: PathBuf,
    pre_vkbd: std::collections::HashSet<PathBuf>,
    display: String,
    daemon_path: PathBuf,
}

impl Rig {
    fn new(injection: &str, auto_switch: bool) -> Self {
        Self::with_options(injection, auto_switch, false, false, None)
    }

    fn with_profile(injection: &str, auto_switch: bool, user_profile: bool) -> Self {
        Self::with_options(injection, auto_switch, user_profile, false, None)
    }

    fn with_early_word(injection: &str, auto_switch: bool, russian_word: &str) -> Self {
        Self::with_options(injection, auto_switch, false, true, Some(russian_word))
    }

    fn with_options(
        injection: &str,
        auto_switch: bool,
        user_profile: bool,
        early_switch: bool,
        russian_word: Option<&str>,
    ) -> Self {
        assert!(
            std::env::var_os("CI").is_some()
                || std::env::var_os("RETYPE_WAYLAND_E2E_ISOLATED").is_some(),
            "uinput keyboards are global kernel input devices: run only on headless CI \
             or with LIBINPUT_IGNORE_DEVICE udev isolation (RETYPE_WAYLAND_E2E_ISOLATED=1)"
        );
        assert!(
            Path::new("/dev/uinput").exists(),
            "/dev/uinput is required for the Wayland E2E test"
        );
        let seq = RIG_SEQ.fetch_add(1, Ordering::Relaxed);
        let work = std::env::temp_dir().join(format!(
            "retype-wayland-e2e-{}-{}-{}",
            std::process::id(),
            seq,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&work);
        let runtime = work.join("run");
        fs::create_dir_all(&runtime).unwrap();
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
        fs::create_dir_all(work.join("config")).unwrap();
        fs::create_dir_all(work.join("data")).unwrap();
        fs::create_dir_all(work.join("home")).unwrap();

        let cfg = work.join("config.conf");
        let russian_dictionary = russian_word.map(|word| {
            let path = work.join("russian-early.dic");
            fs::write(&path, format!("1\n{word}\n")).expect("write temporary Russian dictionary");
            path
        });
        write_config(
            &cfg,
            injection,
            auto_switch,
            user_profile,
            early_switch,
            russian_dictionary.as_deref(),
        );

        let (display, xvfb) = start_xvfb();

        let mut keys = AttributeSet::<KeyCode>::new();
        for code in KEYS.iter().map(|k| k.0) {
            keys.insert(KeyCode(code));
        }
        for code in [
            KEY_BACKSPACE,
            KEY_LEFTSHIFT,
            KEY_LEFTCTRL,
            KEY_LEFTMETA,
            KEY_SPACE,
            KEY_7,
            53,
            KeyCode::KEY_ENTER.code(),
        ] {
            keys.insert(KeyCode(code));
        }
        let phys_name = format!(
            "Retype E2E Keyboard {}",
            std::process::id() * 100 + seq as u32
        );
        let mut physical = VirtualDevice::builder()
            .expect("open /dev/uinput")
            .name(&phys_name)
            .with_keys(&keys)
            .expect("set keys")
            .build()
            .expect("build physical virtual keyboard");

        let phys_path = event_node_of(&mut physical);
        assert!(
            phys_path.exists(),
            "physical node missing at {}",
            phys_path.display()
        );
        // Hard gate before a single key is ever sent: prove libinput/GNOME
        // cannot see or open this test keyboard.
        assert_invisible_to_gnome(&phys_path);
        let _probe = open_input_device(&phys_path, "created physical device");

        let pre_vkbd = evdev::enumerate()
            .filter(|(_, d)| d.name() == Some(TEST_VKBD_NAME))
            .map(|(p, _)| p)
            .collect();

        write_atomic(&runtime.join("retype-layout"), "0\n");
        write_atomic(
            &runtime.join("retype-focus"),
            &format!(
                "app=retype-e2e\npid={}\nid={}\ntitle=e2e target\n",
                std::process::id(),
                1000 + seq
            ),
        );

        let daemon_path = std::env::var_os("RETYPE_E2E_DAEMON")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(env!("CARGO_BIN_EXE_retype-testbed")).with_file_name("retype")
            });
        let mut rig = Self {
            work,
            runtime,
            cfg,
            xvfb: Some(xvfb),
            daemon: None,
            log: Arc::new(Mutex::new(String::new())),
            consumer_state: None,
            consumer_stop: None,
            consumer_join: None,
            physical: Some(physical),
            phys_path,
            pre_vkbd,
            display,
            daemon_path,
        };
        rig.start_daemon();
        rig
    }

    fn start_daemon(&mut self) {
        let daemon = std::env::var_os("RETYPE_E2E_DAEMON")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(env!("CARGO_BIN_EXE_retype-testbed")).with_file_name("retype")
            });
        assert!(
            daemon.exists(),
            "daemon binary missing at {}",
            daemon.display()
        );

        // Own process group so no helper escapes test cleanup.
        use std::os::unix::process::CommandExt;
        let mut command = Command::new("dbus-run-session");
        command
            .arg("--")
            .arg(&daemon)
            .arg("wayland")
            .arg("--config")
            .arg(&self.cfg)
            .env("HOME", self.work.join("home"))
            .env("XDG_CONFIG_HOME", self.work.join("config"))
            .env("XDG_DATA_HOME", self.work.join("data"))
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("DISPLAY", &self.display)
            .env("XDG_SESSION_TYPE", "wayland")
            .env(
                "RETYPE_EVDEV_DEVICES",
                self.phys_path.to_string_lossy().as_ref(),
            )
            .env("RETYPE_UINPUT_NAME", TEST_VKBD_NAME)
            .env_remove("XDG_SESSION_ID")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("RETYPE_DEBUG")
            .env_remove("RETYPE_DEBUG_TEXT")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if std::env::var_os("RETYPE_TEST_DEBUG").is_some() {
            command
                .env("RETYPE_DEBUG", "1")
                .env("RETYPE_DEBUG_TEXT", "1");
        }
        command.process_group(0);
        let mut child = command
            .spawn()
            .expect("spawn daemon under dbus-run-session");

        let out = child.stdout.take().unwrap();
        let err = child.stderr.take().unwrap();
        for stream in [
            Box::new(out) as Box<dyn std::io::Read + Send>,
            Box::new(err) as Box<dyn std::io::Read + Send>,
        ] {
            let log = Arc::clone(&self.log);
            thread::spawn(move || {
                let reader = BufReader::new(stream);
                for line in reader.lines() {
                    let Ok(line) = line else { break };
                    if let Ok(mut buf) = log.lock() {
                        buf.push_str(&line);
                        buf.push('\n');
                    }
                }
            });
        }
        self.daemon = Some(child);

        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if let Some(status) = self.daemon.as_mut().unwrap().try_wait().unwrap() {
                panic!("daemon exited early ({status}):\n{}", self.log_string());
            }
            if self
                .log_string()
                .contains("privileged Wayland input (evdev/uinput)")
            {
                thread::sleep(Duration::from_millis(300));
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("daemon did not become ready:\n{}", self.log_string());
    }

    fn start_consumer(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(5);
        let vkbd_path = loop {
            if let Some(path) = evdev::enumerate()
                .filter(|(_, d)| d.name() == Some(TEST_VKBD_NAME))
                .map(|(p, _)| p)
                .find(|p| !self.pre_vkbd.contains(p))
            {
                break path;
            }
            if Instant::now() >= deadline {
                let names: Vec<String> = evdev::enumerate()
                    .filter_map(|(p, d)| d.name().map(|n| format!("{n} ({})", p.display())))
                    .collect();
                panic!(
                    "test Retype virtual keyboard did not appear\ndaemon log:\n{}\nevdev names: {names:#?}",
                    self.log_string()
                );
            }
            thread::sleep(Duration::from_millis(50));
        };
        assert_invisible_to_gnome(&vkbd_path);
        let phys_dev = open_input_device(&self.phys_path, "physical device for consumer");
        let vkbd_dev = open_input_device(&vkbd_path, "Retype virtual keyboard for consumer");

        let state = Arc::new(Mutex::new(SimState {
            text: String::new(),
            caret: 0,
            group: 0,
            shift: false,
            ctrl: false,
            meta: false,
            presses: Vec::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_state = Arc::clone(&state);
        let thread_stop = Arc::clone(&stop);
        let layout_file = self.runtime.join("retype-layout");
        let (ready_tx, ready_rx) = mpsc::channel();
        let join = thread::spawn(move || {
            consumer_loop(
                phys_dev,
                vkbd_dev,
                thread_state,
                layout_file,
                thread_stop,
                ready_tx,
            );
        });
        self.consumer_stop = Some(stop);
        self.consumer_join = Some(join);
        ready_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("consumer ready");
        self.consumer_state = Some(state);
    }

    fn stop_consumer(&mut self) {
        if let Some(stop) = self.consumer_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        if let Some(join) = self.consumer_join.take() {
            let _ = join.join();
        }
        self.consumer_state = None;
    }

    /// Graceful SIGTERM to the inner Retype process: asserts clean exit and
    /// instance socket cleanup (Drop ran). Never leaves a blocking `wait()`.
    fn stop_daemon_gracefully(&mut self) {
        let Some(mut wrapper) = self.daemon.take() else {
            return;
        };
        let wrapper_pid = wrapper.id();
        let inner_pid = find_retype_pid(wrapper_pid, &self.daemon_path);
        if let Some(inner_pid) = inner_pid {
            // SAFETY: sending SIGTERM to a live child pid of this test is safe.
            unsafe { libc::kill(inner_pid as i32, libc::SIGTERM) };
            let deadline = Instant::now() + Duration::from_secs(8);
            while process_running(inner_pid) && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(50));
            }
        }
        // Always reap the wrapper without an unbounded blocking wait.
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut exited = false;
        while Instant::now() < deadline {
            if let Ok(Some(_)) = wrapper.try_wait() {
                exited = true;
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        if !exited {
            let _ = wrapper.kill();
            let _ = wrapper.wait();
            panic!(
                "wrapper did not exit cleanly after inner daemon SIGTERM; inner_pid={inner_pid:?}
log:
{}",
                self.log_string()
            );
        }
        // Kill any leftover session bus in the wrapper's process group.
        unsafe { libc::kill(-(wrapper_pid as i32), libc::SIGKILL) };
        assert!(
            !self.runtime.join("retype.sock").exists(),
            "instance socket was not removed on clean shutdown: inner_pid={inner_pid:?}, files={:?}",
            fs::read_dir(&self.runtime)
                .ok()
                .map(|it| it.filter_map(|e| e.ok().map(|e| e.file_name())).collect::<Vec<_>>())
        );
    }

    /// Non-panicking cleanup used from Drop during unwinds too.
    fn force_cleanup(&mut self) {
        self.stop_consumer();
        if let Some(mut wrapper) = self.daemon.take() {
            let pgid = wrapper.id() as i32;
            unsafe { libc::kill(-pgid, libc::SIGKILL) };
            let _ = wrapper.kill();
            let _ = wrapper.wait();
        }
        if let Some(mut xvfb) = self.xvfb.take() {
            let _ = xvfb.kill();
            let _ = xvfb.wait();
        }
        self.physical.take();
        let _ = fs::remove_dir_all(&self.work);
    }

    fn log_string(&self) -> String {
        self.log.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, SimState> {
        self.consumer_state.as_ref().unwrap().lock().unwrap()
    }

    fn wait_for_text(&self, expected: &str, timeout: Duration) -> String {
        let deadline = Instant::now() + timeout;
        loop {
            let got = self.state().text.clone();
            if got == expected {
                return got;
            }
            if Instant::now() >= deadline {
                panic!(
                    "timed out waiting for text {expected:?}; got {got:?}\n--- daemon log ---\n{}",
                    self.log_string()
                );
            }
            thread::sleep(Duration::from_millis(25));
        }
    }

    fn group(&self) -> usize {
        self.state().group
    }

    fn type_text(&mut self, text: &str, delay_ms: u64) {
        let group = self.group();
        let dev = self.physical.as_mut().unwrap();
        for ch in text.chars() {
            let (code, shift) = key_for_char(ch, group)
                .unwrap_or_else(|| panic!("no physical key mapping for {ch:?} in group {group}"));
            if shift {
                emit_key(dev, KEY_LEFTSHIFT, 1);
                thread::sleep(Duration::from_millis(2));
            }
            emit_key(dev, code, 1);
            thread::sleep(Duration::from_millis(2));
            emit_key(dev, code, 0);
            if shift {
                emit_key(dev, KEY_LEFTSHIFT, 0);
            }
            thread::sleep(Duration::from_millis(delay_ms));
        }
    }

    fn type_raw_shift_repeat(&mut self) {
        let dev = self.physical.as_mut().unwrap();
        emit_key(dev, KEY_LEFTSHIFT, 1);
        for _ in 0..5 {
            thread::sleep(Duration::from_millis(10));
            emit_key(dev, KEY_LEFTSHIFT, 2);
        }
        thread::sleep(Duration::from_millis(10));
        emit_key(dev, KEY_LEFTSHIFT, 0);
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.force_cleanup();
    }
}

#[test]
#[ignore = "needs /dev/uinput, Xvfb and dbus-run-session; run scripts/wayland-e2e.sh"]
fn wayland_backend_converts_and_preserves_input() {
    // Phase 1: layout-switch conversion EN->RU, RU->EN, modifier autorepeat and
    // focus-change guard before a deferred replacement.
    let mut rig = Rig::new("layout-switch", true);
    rig.start_consumer();
    thread::sleep(Duration::from_millis(300));

    rig.type_text("ghbdtn ", 30);
    rig.wait_for_text("привет ", Duration::from_secs(8));
    assert_eq!(rig.group(), 1, "layout should have switched to Russian");

    // Modifier autorepeat on Shift must not be seen as a release or stuck state.
    rig.type_raw_shift_repeat();

    rig.type_text("руддщ ", 30);
    rig.wait_for_text("привет hello ", Duration::from_secs(8));
    assert_eq!(
        rig.group(),
        0,
        "layout should have switched back to English"
    );

    // Start a new word that forms a deferred run, then change the window focus
    // inside the 120 ms idle window (before Retype flushes).
    rig.type_text("ghbdtn ", 15);
    write_atomic(
        &rig.runtime.join("retype-focus"),
        &format!(
            "app=retype-e2e\npid={}\nid=2002\ntitle=other window\n",
            std::process::id()
        ),
    );
    thread::sleep(Duration::from_millis(1200));
    assert_eq!(
        rig.state().text,
        "привет hello ghbdtn ",
        "deferred replacement must not delete or paste into another window; log:\n{}",
        rig.log_string()
    );
    let log = rig.log_string();
    assert!(
        log.contains("focus changed before Wayland replacement")
            || log.contains("focus changed during deferred wait")
            || log.contains("focus changed; the agent was reset"),
        "focus guard did not run; log:\n{log}"
    );

    // Recovery after dropping the run: focus back to the original window.
    write_atomic(
        &rig.runtime.join("retype-focus"),
        &format!(
            "app=retype-e2e\npid={}\nid=1001\ntitle=e2e target\n",
            std::process::id()
        ),
    );
    thread::sleep(Duration::from_millis(350));
    rig.type_text("hello ", 30);
    rig.wait_for_text("привет hello ghbdtn hello ", Duration::from_secs(5));
    assert_eq!(rig.group(), 0, "English text must not switch layout");

    rig.stop_consumer();
    rig.stop_daemon_gracefully();
    drop(rig);

    // Phase 2: auto-switch off, harsh burst at ~1 ms delay -> exact input
    // fidelity (no lost, duplicated, or self-injected characters).
    let mut rig = Rig::new("layout-switch", false);
    rig.start_consumer();
    thread::sleep(Duration::from_millis(300));
    let phrase = "ghbdtn rfr ltkf& hello test ";
    let expected = phrase.repeat(30);
    rig.type_text(&expected, 1);
    rig.wait_for_text(&expected, Duration::from_secs(8));
    assert_eq!(rig.group(), 0, "auto-switch off must never switch layout");
    rig.stop_consumer();
    rig.stop_daemon_gracefully();
}

#[test]
#[ignore = "needs /dev/uinput, Xvfb and dbus-run-session; run scripts/wayland-e2e.sh"]
fn wayland_early_switch_replaces_word_before_terminator() {
    let mut rig = Rig::with_early_word("layout-switch", true, "продолжай");
    rig.start_consumer();
    thread::sleep(Duration::from_millis(300));

    rig.type_text("ghjljk;fq", 30);
    rig.wait_for_text("продолжай", Duration::from_secs(8));
    assert_eq!(
        rig.group(),
        1,
        "early replacement should leave the Russian layout active"
    );

    rig.stop_consumer();
    rig.stop_daemon_gracefully();
}

fn write_config(
    path: &Path,
    injection: &str,
    auto_switch: bool,
    user_profile: bool,
    early_switch: bool,
    dictionary_ru: Option<&Path>,
) {
    let (autocorrect, shift_switch, alt_tap_undo) = if user_profile {
        ("true", "true", "true")
    } else {
        ("false", "false", "false")
    };
    let dictionary_line = dictionary_ru
        .map(|path| format!("dictionary-ru = {}\n", path.display()))
        .unwrap_or_default();
    let text = format!(
        "version = 1\n\
         auto-switch = {auto_switch}\n\
         autocorrect = {autocorrect}\n\
         autocorrect-caps = {autocorrect}\n\
         autocorrect-abbreviations = false\n\
         sound = false\n\
         indicator = false\n\
         floating-indicator = false\n\
         shift-switch = {shift_switch}\n\
         alt-tap-undo = {alt_tap_undo}\n\
         arrow-undo = false\n\
         early-switch = {early_switch}\n\
         {dictionary_line}\
         unreachable-paste = false\n\
         injection = {injection}\n\
         layout-switch = super-space\n\
         layout-a = en\n\
         layout-b = ru\n\
         learn-suggestions = false\n"
    );
    write_atomic(path, &text);
}

fn event_node_of(device: &mut VirtualDevice) -> PathBuf {
    let syspath = device.get_syspath().expect("uinput syspath");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(entries) = fs::read_dir(&syspath) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name.to_string_lossy().starts_with("event") {
                    return PathBuf::from("/dev/input").join(name);
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "event node dir not populated in {}",
            syspath.display()
        );
        thread::sleep(Duration::from_millis(50));
    }
}

/// Open an evdev node after the CI chmod loop has had a moment to relax its
/// permissions. Local isolated runs are usually already accessible; GitHub
/// runners create uinput nodes root-only for a short window.
fn open_input_device(path: &Path, what: &str) -> evdev::Device {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match evdev::Device::open(path) {
            Ok(device) => return device,
            Err(error)
                if error.kind() == std::io::ErrorKind::PermissionDenied
                    && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(100));
            }
            Err(error) => panic!("open {what} at {}: {error}", path.display()),
        }
    }
}

/// Prove that GNOME's compositor process neither opens nor is assigned this
/// device through libinput. Called BEFORE any key event is ever emitted.
fn assert_invisible_to_gnome(node: &Path) {
    let sys_class = Path::new("/sys/class/input").join(node.file_name().unwrap());
    let resolved = fs::canonicalize(&sys_class).expect("sysfs input path");
    // Properties for our KERNEL=="event*" rule live on the event node itself.
    let input_sys = resolved;
    let _ = Command::new("udevadm").arg("settle").status();
    let gnome_running = has_gnome_shell();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ignored_by_udev = false;
    let mut last_props;
    loop {
        let out = Command::new("udevadm")
            .args(["info", "-q", "property", "-p"])
            .arg(&input_sys)
            .output()
            .expect("run udevadm info");
        last_props = String::from_utf8_lossy(&out.stdout).into_owned();
        if last_props.contains("LIBINPUT_IGNORE_DEVICE=1\n")
            || last_props.trim_end().ends_with("LIBINPUT_IGNORE_DEVICE=1")
        {
            ignored_by_udev = true;
            break;
        }
        // Headless CI runners have no GNOME compositor to protect. Do not wait
        // 5 seconds per device for a rule that is intentionally not installed.
        if !gnome_running || Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    // The ignore rule is defense-in-depth on GNOME desktops. On headless
    // runners without gnome-shell there is no compositor to leak keys into.
    if !ignored_by_udev && !gnome_running {
        eprintln!(
            "retype-testbed: udev isolation rule not visible for {}; \
             continuing because gnome-shell is not running",
            node.display()
        );
        return;
    }
    assert!(
        ignored_by_udev,
        "udev ignore rule never applied to {}: {}",
        node.display(),
        last_props
    );

    // Also scan open file descriptors of every gnome-shell process.
    for entry in fs::read_dir("/proc").unwrap().flatten() {
        let pid_dir = entry.path();
        let Ok(comm) = fs::read_to_string(pid_dir.join("comm")) else {
            continue;
        };
        if comm.trim() != "gnome-shell" {
            continue;
        }
        if let Ok(fds) = fs::read_dir(pid_dir.join("fd")) {
            for fd in fds.flatten() {
                if let Ok(target) = fs::read_link(fd.path()) {
                    if target == node {
                        panic!(
                            "gnome-shell has test keyboard {} OPEN! aborting",
                            node.display()
                        );
                    }
                }
            }
        }
    }
}

fn has_gnome_shell() -> bool {
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let comm = entry.path().join("comm");
        if fs::read_to_string(comm)
            .map(|name| name.trim() == "gnome-shell")
            .unwrap_or(false)
        {
            return true;
        }
    }
    false
}

fn write_atomic(path: &Path, contents: &str) {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, contents).unwrap();
    fs::rename(&tmp, path).unwrap();
}

fn start_xvfb() -> (String, Child) {
    for n in 200..400u16 {
        let display = format!(":{n}");
        if Path::new(&format!("/tmp/.X11-unix/X{n}")).exists()
            || Path::new(&format!("/tmp/.X{n}-lock")).exists()
        {
            continue;
        }
        let mut child = Command::new("Xvfb")
            .args([&display, "-noreset", "-screen", "0", "1280x800x24"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn Xvfb");
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut ok = false;
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                break;
            }
            let status = Command::new("setxkbmap")
                .args(["-display", &display, "-layout", "us,ru"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if matches!(status, Ok(s) if s.success()) {
                ok = true;
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        assert!(ok, "Xvfb did not become ready on {display}");
        return (display, child);
    }
    panic!("no free Xvfb display in :200..:400");
}

fn emit_key(device: &mut VirtualDevice, code: u16, value: i32) {
    device
        .emit(&[InputEvent::new(EventType::KEY.0, code, value)])
        .expect("uinput emit");
}

fn char_for(code: u16, group: usize, shift: bool) -> Option<char> {
    if code == KEY_SPACE {
        return Some(' ');
    }
    if code == 53 && group == 0 {
        return Some(if shift { '?' } else { '/' });
    }
    if code == KEY_7 {
        return Some(match (group, shift) {
            (0, false) => '7',
            (0, true) => '&',
            (_, false) => '7',
            (_, true) => '?',
        });
    }
    KEYS.iter().find(|entry| entry.0 == code).map(|entry| {
        let chars = if group == 1 {
            [entry.3, entry.4]
        } else {
            [entry.1, entry.2]
        };
        if shift {
            chars[1]
        } else {
            chars[0]
        }
    })
}

fn key_for_char(ch: char, group: usize) -> Option<(u16, bool)> {
    if ch == ' ' {
        return Some((KEY_SPACE, false));
    }
    if ch == '&' && group == 0 {
        return Some((KEY_7, true));
    }
    if ch == '?' && group == 0 {
        return Some((53, true));
    }
    for entry in KEYS {
        let (low, high) = if group == 1 {
            (entry.3, entry.4)
        } else {
            (entry.1, entry.2)
        };
        if ch == low {
            return Some((entry.0, false));
        }
        if ch == high {
            return Some((entry.0, true));
        }
    }
    None
}

fn byte_pos(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(text.len())
}

fn process_key(state: &mut SimState, layout_file: &Path, code: u16, value: i32) {
    match code {
        KEY_LEFTSHIFT | 54 => {
            if let Some(down) = match value {
                1 => Some(true),
                0 => Some(false),
                _ => None,
            } {
                state.shift = down;
            }
            return;
        }
        KEY_LEFTCTRL | 97 => {
            if let Some(down) = match value {
                1 => Some(true),
                0 => Some(false),
                _ => None,
            } {
                state.ctrl = down;
            }
            return;
        }
        KEY_LEFTMETA | 126 => {
            if let Some(down) = match value {
                1 => Some(true),
                0 => Some(false),
                _ => None,
            } {
                state.meta = down;
            }
            return;
        }
        _ => {}
    }
    if code == KEY_SPACE && state.meta {
        if value == 1 {
            state.group = 1 - state.group;
            write_atomic(layout_file, &format!("{}\n", state.group));
        }
        return;
    }
    if state.meta || state.ctrl {
        return;
    }
    if code == KEY_BACKSPACE {
        if value != 0 && state.caret > 0 {
            let (a, b) = (
                byte_pos(&state.text, state.caret - 1),
                byte_pos(&state.text, state.caret),
            );
            state.text.replace_range(a..b, "");
            state.caret -= 1;
        }
        return;
    }
    if code == 105 {
        if value != 0 {
            state.caret = state.caret.saturating_sub(1);
        }
        return;
    }
    if code == 106 {
        if value != 0 {
            state.caret = (state.caret + 1).min(state.text.chars().count());
        }
        return;
    }
    if value == 0 {
        return;
    }
    if let Some(c) = char_for(code, state.group, state.shift) {
        let pos = byte_pos(&state.text, state.caret);
        state.text.insert(pos, c);
        state.caret += 1;
    }
}

fn consumer_loop(
    mut phys: evdev::Device,
    mut vkbd: evdev::Device,
    state: Arc<Mutex<SimState>>,
    layout_file: PathBuf,
    stop: Arc<AtomicBool>,
    ready: mpsc::Sender<()>,
) {
    let _ = ready.send(());
    for dev in [&mut phys, &mut vkbd] {
        let fd = dev.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags >= 0 {
            unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
        }
    }
    use x11rb::protocol::xkb::ConnectionExt as _;
    let x11_conn = x11rb::connect(None).ok().map(|(c, _)| {
        if let Ok(ck) = c.xkb_use_extension(1, 0) {
            let _ = ck.reply();
        }
        c
    });
    let mut last_synced_group = state.lock().map(|st| st.group).unwrap_or(0);
    if let Some(c) = &x11_conn {
        sync_xvfb_group(c, last_synced_group);
    }
    let mut fds = [
        libc::pollfd {
            fd: phys.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: vkbd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    while !stop.load(Ordering::Relaxed) {
        let ready_poll = unsafe { libc::poll(fds.as_mut_ptr(), 2, 20) };
        if ready_poll <= 0 {
            continue;
        }
        for (index, fd) in fds.iter().enumerate() {
            if fd.revents & libc::POLLIN == 0 {
                continue;
            }
            loop {
                let fetched: Vec<(EventType, u16, i32)> = if index == 0 {
                    match phys.fetch_events() {
                        Ok(iter) => iter
                            .map(|ev| (ev.event_type(), ev.code(), ev.value()))
                            .collect(),
                        Err(_) => break,
                    }
                } else {
                    match vkbd.fetch_events() {
                        Ok(iter) => iter
                            .map(|ev| (ev.event_type(), ev.code(), ev.value()))
                            .collect(),
                        Err(_) => break,
                    }
                };
                if fetched.is_empty() {
                    break;
                }
                if let Ok(mut st) = state.lock() {
                    for (t, code, value) in fetched {
                        if t != EventType::KEY {
                            continue;
                        }
                        if value == 1 {
                            st.presses.push((index, code));
                        }
                        process_key(&mut st, &layout_file, code, value);
                    }
                    if st.group != last_synced_group {
                        if let Some(c) = &x11_conn {
                            sync_xvfb_group(c, st.group);
                        }
                        last_synced_group = st.group;
                    }
                }
            }
        }
    }
}

fn sync_xvfb_group(conn: &x11rb::rust_connection::RustConnection, group: usize) {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xkb::{ConnectionExt as _, DeviceSpec, Group};
    use x11rb::protocol::xproto::ModMask;
    if let Ok(ck) = conn.xkb_latch_lock_state(
        DeviceSpec::from(0x0100u16),
        ModMask::from(0u8),
        ModMask::from(0u8),
        true,
        Group::from(group as u8),
        ModMask::from(0u8),
        false,
        0,
    ) {
        let _ = ck.check();
    }
    let _ = conn.flush();
}

fn process_pid_stat(pid: u32) -> Option<String> {
    fs::read_to_string(format!("/proc/{pid}/stat")).ok()
}

fn process_running(pid: u32) -> bool {
    match process_pid_stat(pid) {
        Some(stat) => {
            let after = stat
                .rsplit_once(')')
                .map(|(_, rest)| rest.trim())
                .unwrap_or("");
            !after.starts_with('Z')
        }
        None => false,
    }
}

fn find_retype_pid(group_leader: u32, daemon_path: &Path) -> Option<u32> {
    let target = fs::canonicalize(daemon_path).unwrap_or_else(|_| daemon_path.to_path_buf());
    for entry in fs::read_dir("/proc").ok()?.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if unsafe { libc::getpgid(pid as i32) } != group_leader as i32 || !process_running(pid) {
            continue;
        }
        let exe = fs::read_link(format!("/proc/{pid}/exe"))
            .ok()
            .map(|p| fs::canonicalize(&p).unwrap_or(p));
        if exe.as_ref() == Some(&target) {
            return Some(pid);
        }
    }
    None
}

fn filtered_debug_log(log: &str) -> String {
    log.lines()
        .filter(|l| {
            l.contains("switch")
                || l.contains("deferred")
                || l.contains("outcome")
                || l.contains("typed=")
                || l.contains("not applied")
                || l.contains("failed")
                || l.contains("dropping")
                || l.contains("focus")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn dump_presses(presses: &[(usize, u16)], start_press: usize) -> String {
    presses[start_press.min(presses.len())..]
        .iter()
        .map(|(src, code)| format!("{src}:{code}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
#[ignore = "isolated udev keyboard tests only"]
fn wayland_user_profile_multistep_repro() {
    for (delay, text, expected) in [
        (40u64, "ghbdtn rfr ltkf& ", "привет как дела? "),
        (20u64, "ghbdtn rfr ltkf& ", "привет как дела? "),
        (8u64, "ghbdtn rfr ltkf& ", "привет как дела? "),
        (4u64, "ghbdtn rfr ltkf& ", "привет как дела? "),
        (2u64, "ghbdtn rfr ltkf& ", "привет как дела? "),
        (15u64, "ghbdtn rfr ltkf ", "привет как дела "),
        (4u64, "ghbdtn rfr ltkf ", "привет как дела "),
        (10u64, "ghbdtn ghbdtn ghbdtn ", "привет привет привет "),
    ] {
        for user_profile in [false, true] {
            let mut rig = Rig::with_profile("layout-switch", true, user_profile);
            rig.start_consumer();
            thread::sleep(Duration::from_millis(300));
            let p0 = rig.state().presses.len();
            rig.type_text(text, delay);
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let got = rig.state().text.clone();
                if got == expected {
                    break;
                }
                if Instant::now() >= deadline {
                    let p_list = dump_presses(&rig.state().presses, p0);
                    let log = filtered_debug_log(&rig.log_string());
                    panic!(
                        "MISMATCH user_profile={user_profile} delay={delay}:\n  typed={text:?}\n  want={expected:?}\n  got ={got:?}\n  vkbd/phys presses since case start: {p_list}\n--- filtered log ---\n{log}"
                    );
                }
                thread::sleep(Duration::from_millis(25));
            }
            rig.stop_consumer();
            rig.stop_daemon_gracefully();
        }
    }
}

/// Fast serial test on ONE daemon across 60 back-to-back multi-word phrases
/// to catch timing-dependent replacement races without cold-start overhead.
#[test]
#[ignore = "isolated udev keyboard tests only"]
fn wayland_serial_multiword_stress() {
    // Use English phrases typed from group 0 (we reset group before each via keyboard chord when needed).
    let seq: Vec<(&str, &str, u64)> = vec![
        ("ghbdtn ", "привет ", 12),
        ("ghbdtn rfr ", "привет как ", 8),
        ("rfr ltkf& ", "как дела? ", 6),
        ("ltkf ", "дела ", 4),
        ("ghbdtn rfr ltkf& ", "привет как дела? ", 3),
        ("ghbdtn ", "привет ", 20),
        ("ltkf? ", "дела? ", 5),
    ];
    for round in 0..8 {
        let mut rig = Rig::with_profile("layout-switch", true, round % 2 == 1);
        rig.start_consumer();
        thread::sleep(Duration::from_millis(300));
        for (idx, (text, expected, delay)) in seq.iter().enumerate() {
            // If layout is currently RU (group 1), type the Russian equivalent via physical keys for Russian text,
            // or switch back to group 0 via IPC layout request. Simplest: switch group with daemon IPC `switch-layout 0`? Use physical group chord on consumer+daemon layout file? Use daemon IPC switch:
            if rig.group() != 0 {
                // Find inner daemon pid and send SIGUSR? Simpler: physical Super+Space toggles group through real backend chord:
                let dev = rig.physical.as_mut().unwrap();
                emit_key(dev, KEY_LEFTMETA, 1);
                thread::sleep(Duration::from_millis(12));
                emit_key(dev, KEY_SPACE, 1);
                thread::sleep(Duration::from_millis(12));
                emit_key(dev, KEY_SPACE, 0);
                emit_key(dev, KEY_LEFTMETA, 0);
                thread::sleep(Duration::from_millis(250));
            }
            assert_eq!(rig.group(), 0, "expected group 0 before phrase {idx}");
            let (before, p0) = {
                let st = rig.state();
                (st.text.clone(), st.presses.len())
            };
            rig.type_text(text, *delay);
            let want = format!("{before}{expected}");
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                let got = rig.state().text.clone();
                if got == want {
                    break;
                }
                if Instant::now() >= deadline {
                    let presses = dump_presses(&rig.state().presses, p0);
                    let log = filtered_debug_log(&rig.log_string());
                    panic!(
                        "SERIAL MISMATCH round={round} idx={idx} delay={delay} user_profile={}:\n  typed={text:?}\n  want={want:?}\n  got ={got:?}\n  presses since phrase: {presses}\n--- log ---\n{log}",
                        round % 2 == 1
                    );
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
        rig.stop_consumer();
        rig.stop_daemon_gracefully();
    }
}
