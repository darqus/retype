//! Seeded human-typing simulator matrix for the real Wayland evdev/uinput daemon.
//!
//! Safety model (verified BEFORE any key event is emitted):
//! - Test keyboards use the reserved names `Retype E2E*`.
//! - A temporary udev rule marks `Retype E2E*` devices with
//!   `LIBINPUT_IGNORE_DEVICE=1`, so libinput/GNOME never opens them.
//! - `assert_invisible_to_gnome` checks the udev property on the event node AND
//!   scans open fds of every `gnome-shell` process. If any check fails, the test
//!   aborts before a single key is emitted.
//! - The daemon's own capture allowlist (`RETYPE_EVDEV_DEVICES`) restricts it to
//!   our single fake physical keyboard; daemon builds also skip `Retype E2E`
//!   names, so a running user daemon never sees the test keyboards either.
//! - Clipboard paste testing uses `arboard` on the PRIVATE Xvfb display only
//!   (`DISPLAY` set to private Xvfb), never the user's `:0` clipboard.
//!
//! Human model: per-key random hold times, random inter-key intervals, key
//! rollover (next press before previous release), merged Shift holds across
//! consecutive shifted characters, and hesitations. Compositor group lag models
//! GNOME Shell's layout file update arriving `lag_ms` BEFORE Mutter/XKB's group
//! used to translate keys.

#![cfg(target_os = "linux")]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent, KeyCode};

const TEST_VKBD_NAME: &str = "Retype E2E Sim Virtual";
const KEY_BACKSPACE: u16 = 14;
const KEY_SPACE: u16 = 57;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_LEFTCTRL: u16 = 29;
const KEY_LEFTMETA: u16 = 125;
const KEY_7: u16 = 8;
const KEY_SLASH: u16 = 53;
const KEY_LEFT: u16 = 105;
const KEY_RIGHT: u16 = 106;
const KEY_V: u16 = 47;

static SEQ: AtomicUsize = AtomicUsize::new(0);

/// (evdev code, en lower, en upper, ru lower, ru upper) — verified US/RU XKB.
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
    (44, 'z', 'Z', 'я', 'Я'),
    (45, 'x', 'X', 'ч', 'Ч'),
    (46, 'c', 'C', 'с', 'С'),
    (47, 'v', 'V', 'м', 'М'),
    (48, 'b', 'B', 'и', 'И'),
    (49, 'n', 'N', 'т', 'Т'),
    (50, 'm', 'M', 'ь', 'Ь'),
    // Letter-bearing punctuation keys: Russian `э`, `ж`, `х`, `ъ`, `ё` live on
    // EN `'` `;` `[` `]` and backtick — words can start with them.
    (40, '\'', '"', 'э', 'Э'),
    (39, ';', ':', 'ж', 'Ж'),
    (26, '[', '{', 'х', 'Х'),
    (27, ']', '}', 'ъ', 'Ъ'),
    (41, '`', '~', 'ё', 'Ё'),
    (51, ',', '<', 'б', 'Б'),
    (52, '.', '>', 'ю', 'Ю'),
];

struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }

    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        if hi <= lo {
            return lo;
        }
        lo + self.next_u64() % (hi - lo + 1)
    }

    fn chance(&mut self, pct: u64) -> bool {
        self.range(0, 99) < pct
    }
}

#[derive(Clone, Copy, Debug)]
enum Tempo {
    Slow,
    Normal,
    Fast,
    Burst,
    Erratic,
}

impl Tempo {
    fn label(self) -> &'static str {
        match self {
            Self::Slow => "slow",
            Self::Normal => "normal",
            Self::Fast => "fast",
            Self::Burst => "burst",
            Self::Erratic => "erratic",
        }
    }

    /// (hold min..max ms, inter-key interval min..max ms, hesitation chance %).
    fn params(self) -> (u64, u64, u64, u64, u64) {
        match self {
            Self::Slow => (55, 90, 100, 190, 3),
            Self::Normal => (40, 80, 55, 130, 5),
            Self::Fast => (25, 55, 18, 60, 8),
            Self::Burst => (14, 35, 4, 22, 3),
            Self::Erratic => (20, 60, 8, 70, 30),
        }
    }
}

/// Builds a human-like event timeline `(t_ms, keycode, value)` with Shift
/// intervals merged across adjacent shifted characters and key rollover.
fn build_timeline(
    text: &str,
    group: usize,
    tempo: Tempo,
    rng: &mut Rng,
) -> (Vec<(u64, u16, i32)>, u64) {
    let (h_lo, h_hi, i_lo, i_hi, hes_pct) = tempo.params();
    let mut events: Vec<(u64, u16, i32)> = Vec::new();
    // Per-character Shift hold interval; merged below when adjacent characters
    // both need Shift (a human holds Shift across consecutive capitals).
    let mut per_char_shift: Vec<Option<(u64, u64)>> = Vec::new();
    let mut char_press: Vec<u64> = Vec::new();
    let mut press_t: u64 = rng.range(5, 25);
    let mut last_release: u64 = press_t;

    for ch in text.chars() {
        let (code, need_shift) = key_for_char(ch, group)
            .unwrap_or_else(|| panic!("no physical key mapping for {ch:?} in group {group}"));
        if rng.chance(hes_pct) {
            let extra = if matches!(tempo, Tempo::Erratic) {
                rng.range(120, 420)
            } else {
                rng.range(100, 260)
            };
            press_t += extra;
        }
        if press_t <= last_release {
            press_t = last_release + 1;
        }
        let hold = rng.range(h_lo, h_hi);
        let release_t = press_t + hold;
        events.push((press_t, code, 1));
        events.push((release_t, code, 0));
        char_press.push(press_t);
        last_release = release_t;

        if need_shift {
            per_char_shift.push(Some((
                press_t.saturating_sub(rng.range(8, 24)),
                release_t + rng.range(6, 25),
            )));
        } else {
            per_char_shift.push(None);
        }
        press_t += rng.range(i_lo, i_hi);
    }

    // Clamp a single capital's Shift release so it never bleeds onto the next
    // unshifted character even with rollover overlap.
    let mut cleaned_shifts: Vec<Option<(u64, u64)>> = per_char_shift.clone();
    for (i, slot) in cleaned_shifts.iter_mut().enumerate() {
        if let Some((s, e)) = slot.as_mut() {
            if i > 0 {
                *s = (*s).max(char_press[i - 1] + 1);
            }
            if i + 1 < per_char_shift.len() && per_char_shift[i + 1].is_none() {
                *e = (*e).min(char_press[i + 1].saturating_sub(2)).max(*s + 6);
            }
        }
    }
    let clean_shifts: Vec<(u64, u64)> = cleaned_shifts.into_iter().flatten().collect();
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (s, e) in clean_shifts {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 + 2 {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }
    for (s, e) in &merged {
        events.push((*s, KEY_LEFTSHIFT, 1));
        events.push((*e, KEY_LEFTSHIFT, 0));
    }
    events.sort_by_key(|(t, code, val)| {
        let prio = if *code == KEY_LEFTSHIFT && *val == 1 {
            0
        } else if *val == 1 {
            1
        } else {
            2
        };
        (*t, prio)
    });
    let end_ms = events.last().map(|(t, _, _)| *t).unwrap_or(0);
    (events, end_ms)
}

fn char_for(code: u16, group: usize, shift: bool) -> Option<char> {
    if code == KEY_SPACE {
        return Some(' ');
    }
    if code == KEY_7 {
        return Some(match (group, shift) {
            (0, false) => '7',
            (0, true) => '&',
            (_, false) => '7',
            (_, true) => '?',
        });
    }
    if code == KEY_SLASH && group == 0 {
        return Some(if shift { '?' } else { '/' });
    }
    KEYS.iter().find(|e| e.0 == code).map(|e| {
        let chars = if group == 1 { [e.3, e.4] } else { [e.1, e.2] };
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
        return Some((KEY_SLASH, true));
    }
    for e in KEYS {
        let (lo, hi) = if group == 1 { (e.3, e.4) } else { (e.1, e.2) };
        if ch == lo {
            return Some((e.0, false));
        }
        if ch == hi {
            return Some((e.0, true));
        }
    }
    None
}

struct SimState {
    raw_vkbd: Vec<(u64, u16, i32)>,
    ticks: u64,
    trace: Vec<(u64, char, u16, usize, String)>,
    t0: Instant,
    text: String,
    caret: usize,
    group: usize,
    key_group: usize,
    key_group_target: usize,
    key_group_at: Option<Instant>,
    group_lag_ms: u64,
    shift: bool,
    ctrl: bool,
    meta: bool,
    pending_pastes: Vec<Instant>,
    paste_read_lag_ms: u64,
    last_vkbd_at: Instant,
}

fn byte_pos(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(text.len())
}

fn process_key(state: &mut SimState, layout_file: &Path, source_vkbd: bool, code: u16, value: i32) {
    if source_vkbd {
        state.last_vkbd_at = Instant::now();
    }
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
            state.trace.push((
                state.t0.elapsed().as_millis() as u64,
                if source_vkbd { 'V' } else { 'P' },
                code,
                state.key_group,
                format!("META val={value}"),
            ));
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
            state.trace.push((
                state.t0.elapsed().as_millis() as u64,
                if source_vkbd { 'V' } else { 'P' },
                code,
                state.key_group,
                format!("SWITCH -> {} caret={}", 1 - state.group, state.caret),
            ));
            state.group = 1 - state.group;
            state.key_group_target = state.group;
            if state.group_lag_ms == 0 {
                state.key_group = state.group;
            } else {
                state.key_group_at =
                    Some(Instant::now() + Duration::from_millis(state.group_lag_ms));
            }
            write_atomic(layout_file, &format!("{}\n", state.group));
        }
        return;
    }

    if code == KEY_V && state.ctrl {
        if value == 1 {
            state
                .pending_pastes
                .push(Instant::now() + Duration::from_millis(state.paste_read_lag_ms));
        }
        return;
    }
    if state.meta || state.ctrl {
        if value != 0
            && (code == KEY_BACKSPACE || char_for(code, state.key_group, state.shift).is_some())
        {
            state.trace.push((
                state.t0.elapsed().as_millis() as u64,
                if source_vkbd { 'V' } else { 'P' },
                code,
                state.key_group,
                format!(
                    "IGNORED(meta={} ctrl={}) text={:?} caret={}",
                    state.meta, state.ctrl, state.text, state.caret
                ),
            ));
        }
        return;
    }
    if code == KEY_BACKSPACE {
        if value != 0 && state.caret > 0 {
            let (a, b) = (
                byte_pos(&state.text, state.caret - 1),
                byte_pos(&state.text, state.caret),
            );
            let removed = state.text[a..b].to_string();
            state.trace.push((
                state.t0.elapsed().as_millis() as u64,
                if source_vkbd { 'V' } else { 'P' },
                code,
                state.key_group,
                format!(
                    "BS {removed:?} text_before={:?} caret_before={}",
                    state.text, state.caret
                ),
            ));
            state.text.replace_range(a..b, "");
            state.caret -= 1;
        }
        return;
    }
    if code == KEY_LEFT {
        if value != 0 {
            state.caret = state.caret.saturating_sub(1);
            state.trace.push((
                state.t0.elapsed().as_millis() as u64,
                if source_vkbd { 'V' } else { 'P' },
                code,
                state.key_group,
                format!(
                    "LEFT caret={} of {}",
                    state.caret,
                    state.text.chars().count()
                ),
            ));
        }
        return;
    }
    if code == KEY_RIGHT {
        if value != 0 {
            state.caret = (state.caret + 1).min(state.text.chars().count());
            state.trace.push((
                state.t0.elapsed().as_millis() as u64,
                if source_vkbd { 'V' } else { 'P' },
                code,
                state.key_group,
                format!(
                    "RIGHT caret={} of {}",
                    state.caret,
                    state.text.chars().count()
                ),
            ));
        }
        return;
    }
    // Autorepeat (value 2) types another character in a real app, and press (1) too.
    if value != 0 {
        if let Some(c) = char_for(code, state.key_group, state.shift) {
            state.trace.push((
                state.t0.elapsed().as_millis() as u64,
                if source_vkbd { 'V' } else { 'P' },
                code,
                state.key_group,
                format!("CH {c:?} shift={} caret={}", state.caret, state.caret + 1),
            ));
            let pos = byte_pos(&state.text, state.caret);
            state.text.insert(pos, c);
            state.caret += 1;
        }
    }
}

fn sync_x11_group(conn: &x11rb::rust_connection::RustConnection, group: usize) {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xkb::{ConnectionExt as _, DeviceSpec, Group};
    use x11rb::protocol::xproto::ModMask;
    conn.xkb_latch_lock_state(
        DeviceSpec::from(0x0100u16),
        ModMask::from(0u8),
        ModMask::from(0u8),
        true,
        Group::from(group as u8),
        ModMask::from(0u8),
        false,
        0,
    )
    .expect("x11 lock group send")
    .check()
    .expect("x11 lock group check");
    conn.flush().expect("x11 flush");
}

struct ConsumerHandle {
    state: Arc<Mutex<SimState>>,
    stop: Arc<AtomicBool>,
    join: Option<thread::JoinHandle<()>>,
}

impl ConsumerHandle {
    fn stop_and_join(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for ConsumerHandle {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

fn spawn_consumer(
    phys_path: &Path,
    vkbd_path: &Path,
    layout_file: PathBuf,
    start_group: usize,
    group_lag_ms: u64,
    paste_read_lag_ms: u64,
) -> ConsumerHandle {
    let mut phys = evdev::Device::open(phys_path).expect("open phys consumer");
    let mut vkbd = evdev::Device::open(vkbd_path).expect("open vkbd consumer");
    for dev in [&mut phys, &mut vkbd] {
        let fd = dev.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        assert!(flags >= 0);
        let rc = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
        assert_eq!(rc, 0);
    }
    let now0 = Instant::now();
    let state = Arc::new(Mutex::new(SimState {
        raw_vkbd: Vec::new(),
        ticks: 0,
        trace: Vec::new(),
        t0: now0,
        text: String::new(),
        caret: 0,
        group: start_group,
        key_group: start_group,
        key_group_target: start_group,
        key_group_at: None,
        group_lag_ms,
        shift: false,
        ctrl: false,
        meta: false,
        pending_pastes: Vec::new(),
        paste_read_lag_ms,
        last_vkbd_at: Instant::now(),
    }));
    let stop = Arc::new(AtomicBool::new(false));
    let thread_state = Arc::clone(&state);
    let thread_stop = Arc::clone(&stop);
    let join = thread::spawn(move || {
        // Created inside consumer thread on the process DISPLAY (private Xvfb).
        let mut clipboard = arboard::Clipboard::new().ok();
        use x11rb::protocol::xkb::ConnectionExt as _;
        let x11_conn = x11rb::connect(None).ok().map(|(c, _)| {
            c.xkb_use_extension(1, 0)
                .expect("xkb use extension send")
                .reply()
                .expect("xkb use extension reply");
            c
        });
        if let Some(c) = &x11_conn {
            sync_x11_group(c, start_group);
        }
        let mut last_synced_group = start_group;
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
        // Optional simulated compositor stall before each read cycle to model
        // GNOME Shell frame delays rather than a tight-loop test reader.
        let consumer_stall_ms = std::env::var("HUMAN_SIM_CONSUMER_STALL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        while !thread_stop.load(Ordering::Relaxed) {
            if consumer_stall_ms > 0 {
                thread::sleep(Duration::from_millis(consumer_stall_ms));
            }
            {
                thread_state.lock().unwrap().ticks += 1;
            }
            let now = Instant::now();
            // Process due async pastes on compositor schedule (non-blocking queue).
            let due_pastes: Vec<Instant> = {
                let mut st = thread_state.lock().unwrap();
                if st.key_group_at.is_some_and(|at| now >= at) {
                    st.key_group = st.key_group_target;
                    st.key_group_at = None;
                }
                if st.key_group != last_synced_group {
                    if let Some(c) = &x11_conn {
                        sync_x11_group(c, st.key_group);
                    }
                    last_synced_group = st.key_group;
                }
                let mut keep = Vec::with_capacity(st.pending_pastes.len());
                let mut due = Vec::new();
                for at in st.pending_pastes.drain(..) {
                    if at <= now {
                        due.push(at);
                    } else {
                        keep.push(at);
                    }
                }
                st.pending_pastes = keep;
                due
            };
            for _ in due_pastes {
                if let Some(cb) = clipboard.as_mut() {
                    if let Ok(s) = cb.get_text() {
                        let mut st = thread_state.lock().unwrap();
                        let pos = byte_pos(&st.text, st.caret);
                        st.text.insert_str(pos, &s);
                        st.caret += s.chars().count();
                    }
                }
            }

            let ready_poll = unsafe { libc::poll(fds.as_mut_ptr(), 2, 10) };
            if ready_poll <= 0 {
                continue;
            }
            for (index, fd) in fds.iter().enumerate() {
                if fd.revents & libc::POLLIN == 0 {
                    continue;
                }
                loop {
                    let events: Vec<(EventType, u16, i32)> = if index == 0 {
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
                    if events.is_empty() {
                        break;
                    }
                    if let Ok(mut st) = thread_state.lock() {
                        for (t, code, value) in events {
                            if t == EventType::KEY {
                                if index == 1 {
                                    let t_ms = st.t0.elapsed().as_millis() as u64;
                                    st.raw_vkbd.push((t_ms, code, value));
                                }
                                process_key(&mut st, &layout_file, index == 1, code, value);
                            }
                        }
                    }
                }
            }
        }
        drop(clipboard);
    });
    ConsumerHandle {
        state,
        stop,
        join: Some(join),
    }
}

struct Scenario {
    label: String,
    start_group: usize,
    typed: String,
    expected: String,
    tempo: Tempo,
    lag_ms: u64,
    paste_read_lag_ms: u64,
    injection: &'static str,
    user_profile: bool,
    seed: u64,
}

struct XvfbGuard(Option<Child>);

impl Drop for XvfbGuard {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

struct SimRig {
    work: PathBuf,
    xvfb: Option<Child>,
    wrapper: Option<Child>,
    log: Arc<Mutex<String>>,
    physical: Option<VirtualDevice>,
    consumer: Option<ConsumerHandle>,
}

impl SimRig {
    fn start(sc: &Scenario, daemon_path: &Path) -> Self {
        assert!(
            std::env::var_os("CI").is_some()
                || std::env::var_os("RETYPE_WAYLAND_E2E_ISOLATED").is_some(),
            "human sim uinput tests require CI or RETYPE_WAYLAND_E2E_ISOLATED=1 (udev isolation)"
        );
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let work = std::env::temp_dir().join(format!(
            "retype-hsim-{}-{}-{}",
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
        for sub in ["config", "data", "home"] {
            fs::create_dir_all(work.join(sub)).unwrap();
        }
        let cfg = work.join("config.conf");
        write_config(&cfg, sc);
        let layout_file = runtime.join("retype-layout");
        write_atomic(&layout_file, &format!("{}\n", sc.start_group));
        write_atomic(
            &runtime.join("retype-focus"),
            &format!(
                "app=retype-hsim\npid={}\nid={}\ntitle=sim field\n",
                std::process::id(),
                7000 + seq
            ),
        );

        let (display, xvfb) = start_xvfb();
        let mut xvfb_guard = XvfbGuard(Some(xvfb));
        // Both daemon and consumer must use THIS private Xvfb (keymap + clipboard).
        std::env::set_var("DISPLAY", &display);

        let mut keys = AttributeSet::<KeyCode>::new();
        for e in KEYS.iter().map(|k| k.0) {
            keys.insert(KeyCode(e));
        }
        for code in [
            KEY_BACKSPACE,
            KEY_LEFTSHIFT,
            KEY_LEFTCTRL,
            KEY_LEFTMETA,
            KEY_SPACE,
            KEY_7,
            KEY_SLASH,
            KEY_LEFT,
            KEY_RIGHT,
            KEY_V,
            KeyCode::KEY_ENTER.code(),
        ] {
            keys.insert(KeyCode(code));
        }
        let phys_name = format!("Retype E2E Human Sim {}-{}", std::process::id(), seq);
        let mut physical = VirtualDevice::builder()
            .expect("uinput access")
            .name(&phys_name)
            .with_keys(&keys)
            .expect("keys")
            .build()
            .expect("build physical sim keyboard");
        let phys_path = event_node_of(&mut physical);
        assert_invisible_to_gnome(&phys_path);
        let _probe = evdev::Device::open(&phys_path).expect("probe open phys");

        let pre_vkbd: std::collections::HashSet<PathBuf> = evdev::enumerate()
            .filter(|(_, d)| d.name() == Some(TEST_VKBD_NAME))
            .map(|(p, _)| p)
            .collect();

        let mut command = Command::new("dbus-run-session");
        command
            .arg("--")
            .arg(daemon_path)
            .arg("wayland")
            .arg("--config")
            .arg(&cfg)
            .env("HOME", work.join("home"))
            .env("XDG_CONFIG_HOME", work.join("config"))
            .env("XDG_DATA_HOME", work.join("data"))
            .env("XDG_RUNTIME_DIR", &runtime)
            .env("DISPLAY", &display)
            .env("XDG_SESSION_TYPE", "wayland")
            .env("RETYPE_EVDEV_DEVICES", phys_path.to_string_lossy().as_ref())
            .env("RETYPE_UINPUT_NAME", TEST_VKBD_NAME)
            .env_remove("XDG_SESSION_ID")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET");
        if std::env::var_os("HUMAN_SIM_DEBUG").is_some() {
            command
                .env("RETYPE_DEBUG", "1")
                .env("RETYPE_DEBUG_TEXT", "1");
        } else {
            command
                .env_remove("RETYPE_DEBUG")
                .env_remove("RETYPE_DEBUG_TEXT");
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        let mut child = command.spawn().expect("spawn test daemon");

        let log = Arc::new(Mutex::new(String::new()));
        let out = child.stdout.take().unwrap();
        let err = child.stderr.take().unwrap();
        for stream in [
            Box::new(out) as Box<dyn std::io::Read + Send>,
            Box::new(err) as Box<dyn std::io::Read + Send>,
        ] {
            let l = Arc::clone(&log);
            thread::spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    if let Ok(mut s) = l.lock() {
                        s.push_str(&line);
                        s.push('\n');
                    }
                }
            });
        }

        let mut wrapper = Some(child);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let ready = log
                .lock()
                .map(|s| s.contains("privileged Wayland input (evdev/uinput)"))
                .unwrap_or(false);
            if ready {
                break;
            }
            if let Some(w) = wrapper.as_mut() {
                if let Ok(Some(st)) = w.try_wait() {
                    panic!(
                        "test daemon exited early ({st}): {}",
                        log.lock().map(|s| s.clone()).unwrap_or_default()
                    );
                }
            }
            assert!(Instant::now() < deadline, "daemon ready timeout");
            thread::sleep(Duration::from_millis(30));
        }
        thread::sleep(Duration::from_millis(150));

        let deadline = Instant::now() + Duration::from_secs(5);
        let vkbd_path = loop {
            if let Some(p) = evdev::enumerate()
                .filter(|(_, d)| d.name() == Some(TEST_VKBD_NAME))
                .map(|(p, _)| p)
                .find(|p| !pre_vkbd.contains(p))
            {
                break p;
            }
            assert!(Instant::now() < deadline, "test virtual keyboard missing");
            thread::sleep(Duration::from_millis(30));
        };
        assert_invisible_to_gnome(&vkbd_path);

        let consumer = spawn_consumer(
            &phys_path,
            &vkbd_path,
            layout_file.clone(),
            sc.start_group,
            sc.lag_ms,
            sc.paste_read_lag_ms,
        );
        thread::sleep(Duration::from_millis(150));

        Self {
            work,
            xvfb: xvfb_guard.0.take(),
            wrapper,
            log,
            physical: Some(physical),
            consumer: Some(consumer),
        }
    }

    fn run_timeline(&mut self, text: &str, group: usize, tempo: Tempo, seed: u64) -> Duration {
        let mut rng = Rng(seed ^ 0x9E3779B97F4A7C15);
        let (events, end_ms) = build_timeline(text, group, tempo, &mut rng);
        let start = Instant::now();
        let dev = self.physical.as_mut().unwrap();
        for (t_ms, code, value) in events {
            let at = start + Duration::from_millis(t_ms);
            loop {
                let now = Instant::now();
                if now >= at {
                    break;
                }
                let rem = at.duration_since(now);
                thread::sleep(rem.min(Duration::from_millis(4)));
            }
            dev.emit(&[InputEvent::new(EventType::KEY.0, code, value)])
                .expect("uinput emit");
        }
        Duration::from_millis(end_ms)
    }

    fn wait_settled(&self, max_wait: Duration) {
        let deadline = Instant::now() + max_wait;
        let mut quiet_since: Option<Instant> = None;
        loop {
            let now = Instant::now();
            let (busy, last_vkbd) = {
                let c = self.consumer.as_ref().unwrap();
                let st = c.state.lock().unwrap();
                (
                    st.key_group_at.is_some() || !st.pending_pastes.is_empty(),
                    st.last_vkbd_at,
                )
            };
            if !busy && now.duration_since(last_vkbd) >= Duration::from_millis(400) {
                let q = quiet_since.get_or_insert(now);
                if now.duration_since(*q) >= Duration::from_millis(250) {
                    return;
                }
            } else {
                quiet_since = None;
            }
            assert!(now < deadline, "sim did not settle within {max_wait:?}");
            thread::sleep(Duration::from_millis(25));
        }
    }

    fn text(&self) -> String {
        self.consumer
            .as_ref()
            .unwrap()
            .state
            .lock()
            .unwrap()
            .text
            .clone()
    }

    fn group(&self) -> usize {
        self.consumer.as_ref().unwrap().state.lock().unwrap().group
    }

    fn trace_string(&self) -> String {
        let c = self.consumer.as_ref().unwrap();
        let st = c.state.lock().unwrap();
        let mut out: Vec<String> = st
            .trace
            .iter()
            .map(|(t, src, code, kg, what)| {
                format!("{t:>6} ms {src} code={code:<3} kg={kg} {what}")
            })
            .collect();
        if out.len() > 90 {
            out = out.split_off(out.len() - 90);
        }
        let mut raw = st.raw_vkbd.clone();
        if raw.len() > 90 {
            raw = raw.split_off(raw.len() - 90);
        }
        let raw_str = raw
            .into_iter()
            .map(|(t, c, v)| format!("{t}ms vk {c}:{v}"))
            .collect::<Vec<_>>()
            .join(" ");
        out.join("\n") + &format!("\nTICKS={} last_raw_vkbd:\n{}", st.ticks, raw_str)
    }

    fn log_string(&self) -> String {
        self.log.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

impl Drop for SimRig {
    fn drop(&mut self) {
        self.consumer.take(); // Drop stops and joins consumer thread first.
        if let Some(mut w) = self.wrapper.take() {
            unsafe { libc::kill(-(w.id() as i32), libc::SIGKILL) };
            let _ = w.kill();
            let _ = w.wait();
        }
        if let Some(mut x) = self.xvfb.take() {
            let _ = x.kill();
            let _ = x.wait();
        }
        self.physical.take();
        let _ = fs::remove_dir_all(&self.work);
    }
}

fn write_config(path: &Path, sc: &Scenario) {
    let (ac, caps, shift_sw) = if sc.user_profile {
        ("true", "true", "true")
    } else {
        ("false", "false", "false")
    };
    let text = format!(
        "version = 1\n\
         auto-switch = true\n\
         autocorrect = {ac}\n\
         autocorrect-caps = {caps}\n\
         autocorrect-abbreviations = false\n\
         sound = false\n\
         indicator = false\n\
         floating-indicator = false\n\
         shift-switch = {shift_sw}\n\
         alt-tap-undo = {ac}\n\
         arrow-undo = false\n\
         early-switch = false\n\
         unreachable-paste = false\n\
         injection = {}\n\
         paste-shortcut = ctrl-v\n\
         layout-switch = super-space\n\
         layout-a = en\n\
         layout-b = ru\n\
         learn-suggestions = false\n",
        sc.injection
    );
    write_atomic(path, &text);
}

fn write_atomic(path: &Path, contents: &str) {
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&tmp, contents).unwrap();
    fs::rename(&tmp, path).unwrap();
}

fn start_xvfb() -> (String, Child) {
    for n in 200..420u16 {
        let display = format!(":{n}");
        let sock = PathBuf::from(format!("/tmp/.X11-unix/X{n}"));
        let lock = PathBuf::from(format!("/tmp/.X{n}-lock"));
        if sock.exists() || lock.exists() {
            // A crashed test Xvfb leaves a stale socket/lock: remove only if
            // nothing answers on the socket (never touch a live X server).
            let refused = std::os::unix::net::UnixStream::connect(&sock)
                .err()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused);
            if refused {
                let _ = fs::remove_file(&sock);
                let _ = fs::remove_file(&lock);
            } else {
                continue;
            }
        }
        let mut child = Command::new("Xvfb")
            .args([&display, "-noreset", "-screen", "0", "1024x768x24"])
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
            thread::sleep(Duration::from_millis(50));
        }
        assert!(ok, "Xvfb {display} not ready");
        return (display, child);
    }
    panic!("no free Xvfb display");
}

fn event_node_of(device: &mut VirtualDevice) -> PathBuf {
    let syspath = device.get_syspath().expect("syspath");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(entries) = fs::read_dir(&syspath) {
            for e in entries.flatten() {
                let n = e.file_name();
                if n.to_string_lossy().starts_with("event") {
                    return PathBuf::from("/dev/input").join(n);
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "event node missing in {}",
            syspath.display()
        );
        thread::sleep(Duration::from_millis(30));
    }
}

fn assert_invisible_to_gnome(node: &Path) {
    let sys = fs::canonicalize(Path::new("/sys/class/input").join(node.file_name().unwrap()))
        .expect("sysfs input node");
    let _ = Command::new("udevadm").arg("settle").status();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let out = Command::new("udevadm")
            .args(["info", "-q", "property", "-p"])
            .arg(&sys)
            .output()
            .expect("udevadm info");
        let props = String::from_utf8_lossy(&out.stdout);
        if props.contains("LIBINPUT_IGNORE_DEVICE=1\n")
            || props.trim_end().ends_with("LIBINPUT_IGNORE_DEVICE=1")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "udev isolation missing on {} (install scripts/wayland-e2e-udev.sh): {props}",
            node.display()
        );
        thread::sleep(Duration::from_millis(50));
    }
    for entry in fs::read_dir("/proc").unwrap().flatten() {
        let p = entry.path();
        let Ok(comm) = fs::read_to_string(p.join("comm")) else {
            continue;
        };
        if comm.trim() != "gnome-shell" {
            continue;
        }
        if let Ok(fds) = fs::read_dir(p.join("fd")) {
            for fd in fds.flatten() {
                if let Ok(target) = fs::read_link(fd.path()) {
                    assert_ne!(target, node, "gnome-shell opened test keyboard {node:?}!");
                }
            }
        }
    }
}

/// Candidate phrase catalog: (start group, physical char string on that group,
/// expected result when the human pauses after this phrase, end group).
fn catalog() -> Vec<(usize, &'static str, &'static str, usize)> {
    vec![
        (0, "ghbdtn ", "привет ", 1),
        (0, "ghbdtn rfr ltkf& ", "привет как дела? ", 1),
        (0, "Ghbdtn ", "Привет ", 1),
        (0, "GHBDTN ", "ПРИВЕТ ", 1),
        (0, "hello world ", "hello world ", 0),
        (0, "Intl ", "Intl ", 0),
        (1, "руддщ ", "hello ", 0),
        (1, "Цштвщцы ", "Windows ", 0),
        (1, "привет ", "привет ", 1),
    ]
}

fn daemon_binary() -> PathBuf {
    std::env::var_os("HUMAN_SIM_DAEMON")
        .or_else(|| std::env::var_os("RETYPE_E2E_DAEMON"))
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_BIN_EXE_retype-testbed")).with_file_name("retype"))
}

fn run_scenarios(scenarios: Vec<Scenario>) {
    let daemon = daemon_binary();
    assert!(daemon.exists(), "daemon missing at {}", daemon.display());
    let mut failures: Vec<String> = Vec::new();
    let mut passed = 0usize;

    let filter = std::env::var("HUMAN_SIM_FILTER").ok();
    let scenarios: Vec<Scenario> = scenarios
        .into_iter()
        .filter(|sc| {
            filter.as_deref().is_none_or(|f| {
                f.split(',')
                    .any(|part| !part.is_empty() && sc.label.contains(part))
            })
        })
        .collect();
    let total = scenarios.len();
    for sc in scenarios {
        let seed = sc.seed;
        let tempo_label = sc.tempo.label();
        let label = sc.label.clone();
        let typed = sc.typed.clone();
        let expected = sc.expected.clone();
        let lag = sc.lag_ms;
        let mut rig = SimRig::start(&sc, &daemon);
        let typ_dur = rig.run_timeline(&sc.typed, sc.start_group, sc.tempo, seed);
        let max_wait = Duration::from_millis(typ_dur.as_millis() as u64 + 12_000);
        let settled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            rig.wait_settled(max_wait);
        }))
        .is_ok();
        let got = rig.text();
        let got_group = rig.group();

        if settled && got == expected && got_group == sc_expected_group(&sc, &expected) {
            passed += 1;
            eprintln!("PASS {} [{}] lag={lag}ms -> {got:?}", label, tempo_label);
        } else {
            let g_expected = sc_expected_group(&sc, &expected);
            let log = sc_log_excerpt(&rig.log_string());
            eprintln!(
                "FAIL {label} [{tempo_label}] lag={lag}ms seed={seed}\n  typed={typed:?}\n  want={expected:?} (group {g_expected})\n  got ={got:?} (group {got_group}, settled={settled})"
            );
            if std::env::var_os("HUMAN_SIM_DEBUG").is_some() {
                eprintln!("  consumer trace:\n{}", rig.trace_string());
                eprintln!("  log excerpt:\n{log}");
            }
            failures.push(format!("{label} [{tempo_label}] lag={lag}ms seed={seed}: got {got:?} (group {got_group}, settled={settled}) want {expected:?}"));
        }
    }

    eprintln!(
        "=== HUMAN SIM SUMMARY: total={total} passed={passed} failed={} ===",
        failures.len()
    );
    for f in failures.iter().take(25) {
        eprintln!("  FAILED: {f}");
    }
    assert!(
        failures.is_empty(),
        "{} of {total} human sim scenarios failed",
        failures.len()
    );
}

fn sc_expected_group(sc: &Scenario, expected: &str) -> usize {
    for (g, text, want, end_g) in catalog() {
        if text == sc.typed && want == expected && g == sc.start_group {
            return end_g;
        }
    }
    for (g, text, want) in multi_catalog() {
        if text == sc.typed && want == expected && g == sc.start_group {
            // All multi_catalog phrases convert and leave group in the target layout.
            return 1 - g;
        }
    }
    sc.start_group
}

fn sc_log_excerpt(log: &str) -> String {
    let filtered: Vec<&str> = log
        .lines()
        .filter(|l| {
            !l.contains("raw key") && !l.contains("evdev lag") && !l.contains("foreground exe")
        })
        .collect();
    filtered
        .into_iter()
        .rev()
        .take(120)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
#[ignore = "run with scripts/wayland-e2e-udev.sh install and RETYPE_WAYLAND_E2E_ISOLATED=1"]
fn human_sim_matrix_layout_switch_fast_gate() {
    // Curated gate across tempos, group lags and both directions (~20 scenarios).
    let mut scenarios = Vec::new();
    for (idx, (g, text, want, _)) in catalog().iter().enumerate() {
        let seed = 1000 + idx as u64 * 7919;
        let lag = [0u64, 25, 60, 90][idx % 4];
        let tempo = [Tempo::Normal, Tempo::Fast, Tempo::Burst, Tempo::Erratic][idx % 4];
        scenarios.push(Scenario {
            label: format!("phrase-{idx}"),
            start_group: *g,
            typed: text.to_string(),
            expected: want.to_string(),
            tempo,
            lag_ms: lag,
            paste_read_lag_ms: 0,
            injection: "layout-switch",
            user_profile: idx % 2 == 1,
            seed,
        });
    }
    run_scenarios(scenarios);
}

#[test]
#[ignore = "run with scripts/wayland-e2e-udev.sh install and RETYPE_WAYLAND_E2E_ISOLATED=1"]
fn human_sim_full_matrix() {
    // Full combinatorial sweep: 9 phrases x 5 tempos x 4 group lags x 2 profiles
    // = 360 layout-switch scenarios, plus a paste-mode subset.
    let mut scenarios = Vec::new();
    let mut seed = 42_000u64;
    for (g, text, want, _) in catalog() {
        for tempo in [
            Tempo::Slow,
            Tempo::Normal,
            Tempo::Fast,
            Tempo::Burst,
            Tempo::Erratic,
        ] {
            for lag_ms in [0u64, 20, 50, 85] {
                for user_profile in [false, true] {
                    seed += 17;
                    scenarios.push(Scenario {
                        label: format!("g{g}-{:?}", text),
                        start_group: g,
                        typed: text.to_string(),
                        expected: want.to_string(),
                        tempo,
                        lag_ms,
                        paste_read_lag_ms: 0,
                        injection: "layout-switch",
                        user_profile,
                        seed,
                    });
                }
            }
        }
    }
    // Paste subset: a few phrases across fast/burst and bridge lags.
    for (g, text, want, _) in catalog().into_iter().take(5) {
        for lag_ms in [0u64, 30, 70] {
            seed += 31;
            scenarios.push(Scenario {
                label: format!("paste-g{g}-{:?}", text),
                start_group: g,
                typed: text.to_string(),
                expected: want.to_string(),
                tempo: Tempo::Fast,
                lag_ms,
                paste_read_lag_ms: lag_ms,
                injection: "paste",
                user_profile: false,
                seed,
            });
        }
    }
    run_scenarios(scenarios);
}

fn multi_catalog() -> Vec<(usize, &'static str, &'static str)> {
    vec![
        (0, "ghbdtn rfr ltkf ", "привет как дела "),
        (0, "ghbdtn rfr ltkf& ", "привет как дела? "),
        (0, "Ghbdtn rfr ltkf ", "Привет как дела "),
        (1, "руддщ цщкдв ", "hello world "),
        (1, "руддщ цщкдв цщкдв ", "hello world world "),
        (0, "'nj yf ghjlt ", "это на проде "),
        (0, ";lfnm yf [jkjl ", "ждать на холод "),
        (0, ".u b ctdth ", "юг и север "),
    ]
}

#[test]
#[ignore = "run with scripts/wayland-e2e-udev.sh install and RETYPE_WAYLAND_E2E_ISOLATED=1"]
fn human_sim_multi_word_matrix() {
    let phrases = multi_catalog();
    let mut scenarios = Vec::new();
    for (pi, (g, text, want)) in phrases.into_iter().enumerate() {
        for (ti, tempo) in [
            Tempo::Slow,
            Tempo::Normal,
            Tempo::Fast,
            Tempo::Burst,
            Tempo::Erratic,
        ]
        .into_iter()
        .enumerate()
        {
            for (li, lag_ms) in [0u64, 20, 50, 85].into_iter().enumerate() {
                let idx = pi * 20 + ti * 4 + li;
                scenarios.push(Scenario {
                    label: format!("multi-{pi}-{ti}-{li}"),
                    start_group: g,
                    typed: text.to_string(),
                    expected: want.to_string(),
                    tempo,
                    lag_ms,
                    paste_read_lag_ms: 0,
                    injection: "layout-switch",
                    user_profile: idx % 2 == 0,
                    seed: 77_000 + (idx as u64).wrapping_mul(4_099),
                });
            }
        }
    }
    // 5 phrases x 5 tempos x 4 lags = 100 scenarios.
    run_scenarios(scenarios);
}

#[test]
#[ignore = "run with scripts/wayland-e2e-udev.sh install and RETYPE_WAYLAND_E2E_ISOLATED=1"]
fn human_sim_known_word_tail_keeps_layout() {
    // Typing a valid Russian word after an English conversion used to
    // transliterate it as wrong-layout input (`еще` -> `tot`) and leave the
    // English layout active. It must stay as typed and restore Russian.
    let mut scenarios = Vec::new();
    // A long pause after the first word commits its switch to English before
    // the second word starts, so erratic pacing is not part of this keep-tail
    // scenario.
    for (ti, tempo) in [Tempo::Normal, Tempo::Fast, Tempo::Burst]
        .into_iter()
        .enumerate()
    {
        for (li, lag_ms) in [0u64, 25, 85].into_iter().enumerate() {
            let idx = ti * 3 + li;
            scenarios.push(Scenario {
                label: format!("known-tail-{ti}-{li}"),
                start_group: 1,
                typed: "руддщ еще ".to_string(),
                expected: "hello еще ".to_string(),
                tempo,
                lag_ms,
                paste_read_lag_ms: 0,
                injection: "layout-switch",
                user_profile: idx % 2 == 0,
                seed: 91_000 + (idx as u64).wrapping_mul(4_099),
            });
        }
    }
    run_scenarios(scenarios);
}
