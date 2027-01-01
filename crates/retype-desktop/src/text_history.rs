//! Clipboard history and diary storage plus their CLI viewer actions.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::clipboard::SystemClipboard;
use crate::SecureState;

use retype_agent::clipboard::{transform, ClipboardTool};
use retype_agent::AgentAction;
use retype_config::Config;
use retype_core::detect::looks_like_password;
use retype_core::diary::{Diary, DiaryRecord, SearchOptions};
use retype_core::history::ClipboardHistory;
use retype_platform::{Clipboard as _, Key};

/// Pause clipboard capture until the given moment (epoch milliseconds).
static CAPTURE_PAUSE_UNTIL: AtomicU64 = AtomicU64::new(0);

/// Pause clipboard capture for `milliseconds`.
pub fn pause_capture(milliseconds: u64) {
    CAPTURE_PAUSE_UNTIL.store(now_ms() + milliseconds, Ordering::Relaxed);
}

fn capture_paused() -> bool {
    now_ms() < CAPTURE_PAUSE_UNTIL.load(Ordering::Relaxed)
}

/// Path of the persisted clipboard history.
pub fn history_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RETYPE_HISTORY_FILE").filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(path));
    }
    retype_config::data_dir().map(|dir| dir.join("history.txt"))
}

/// Path of the persisted diary.
pub fn diary_path() -> Option<PathBuf> {
    retype_config::data_dir().map(|dir| dir.join("diary.txt"))
}

/// Password configured for the clipboard history, if any.
pub fn history_password() -> Option<String> {
    let prompted = HISTORY_PASSWORD.lock().ok().and_then(|slot| slot.clone());
    prompted.or_else(|| {
        std::env::var("RETYPE_HISTORY_PASSWORD")
            .ok()
            .filter(|password| !password.is_empty())
    })
}

static HISTORY_PASSWORD: Mutex<Option<String>> = Mutex::new(None);

/// Use a history password for this viewer process, e.g. one just entered.
pub fn set_history_password(password: String) {
    if let Ok(mut slot) = HISTORY_PASSWORD.lock() {
        *slot = Some(password);
    }
}

/// Set when a stored file could not be read: saving would destroy it.
pub static HISTORY_UNREADABLE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
pub static DIARY_UNREADABLE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Remember that a file must not be overwritten, and say why once.
fn mark_unreadable(flag: &std::sync::atomic::AtomicBool, what: &str, error: &str) {
    flag.store(true, std::sync::atomic::Ordering::Relaxed);
    eprintln!(
        "retype: cannot read the {what} ({error}); it will not be overwritten. \
         Restart after fixing it."
    );
}

/// Refuse to save over a file that could not be read.
fn ensure_readable(flag: &std::sync::atomic::AtomicBool, what: &str) -> Result<(), String> {
    if flag.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(format!(
            "the stored {what} could not be read; not overwriting it"
        ));
    }
    Ok(())
}

pub fn load_history(config: &Config) -> ClipboardHistory {
    let empty = || ClipboardHistory::new(config.clipboard_capacity, config.clipboard_max_entry);
    let Some(path) = history_path() else {
        return empty();
    };
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return empty(),
        Err(error) => {
            mark_unreadable(&HISTORY_UNREADABLE, "clipboard history", &error.to_string());
            return empty();
        }
    };
    let text = if crate::secure_text::is_encrypted(&text, crate::secure_text::HISTORY_MAGIC) {
        let Some(password) = history_password() else {
            mark_unreadable(
                &HISTORY_UNREADABLE,
                "clipboard history",
                "it is encrypted and RETYPE_HISTORY_PASSWORD is not set",
            );
            return empty();
        };
        match crate::secure_text::decrypt(&password, crate::secure_text::HISTORY_MAGIC, &text) {
            Ok(text) => text,
            Err(error) => {
                mark_unreadable(&HISTORY_UNREADABLE, "clipboard history", &error);
                return empty();
            }
        }
    } else {
        text
    };
    match ClipboardHistory::from_text(&text, config.clipboard_capacity, config.clipboard_max_entry)
    {
        Ok(history) => history,
        Err(error) => {
            mark_unreadable(&HISTORY_UNREADABLE, "clipboard history", &error);
            empty()
        }
    }
}

pub fn save_history(history: &ClipboardHistory) -> Result<(), String> {
    ensure_readable(&HISTORY_UNREADABLE, "clipboard history")?;
    let text = history.to_text();
    let text = match history_password() {
        Some(password) => {
            crate::secure_text::encrypt(&password, crate::secure_text::HISTORY_MAGIC, &text)?
        }
        None => text,
    };
    write_private(history_path(), &text)
}

/// Password configured for the diary, if any.
pub fn diary_password() -> Option<String> {
    let prompted = DIARY_PASSWORD.lock().ok().and_then(|slot| slot.clone());
    effective_password(prompted, std::env::var("RETYPE_DIARY_PASSWORD").ok())
}

/// Use a diary password for this process, e.g. one just entered by the user.
pub fn set_diary_password(password: String) {
    if let Ok(mut slot) = DIARY_PASSWORD.lock() {
        *slot = Some(password);
    }
}

/// A password entered by the user wins over the environment; an empty
/// environment value means "not set".
fn effective_password(prompted: Option<String>, env: Option<String>) -> Option<String> {
    prompted.or_else(|| env.filter(|password| !password.is_empty()))
}

pub fn load_diary() -> Diary {
    let Some(path) = diary_path() else {
        return Diary::default();
    };
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Diary::default(),
        Err(error) => {
            mark_unreadable(&DIARY_UNREADABLE, "diary", &error.to_string());
            return Diary::default();
        }
    };
    let text = if crate::secure_text::is_encrypted(&text, crate::secure_text::DIARY_MAGIC) {
        let Some(password) = diary_password() else {
            mark_unreadable(
                &DIARY_UNREADABLE,
                "diary",
                "it is encrypted and RETYPE_DIARY_PASSWORD is not set",
            );
            return Diary::default();
        };
        match crate::secure_text::decrypt(&password, crate::secure_text::DIARY_MAGIC, &text) {
            Ok(text) => text,
            Err(error) => {
                mark_unreadable(&DIARY_UNREADABLE, "diary", &error);
                return Diary::default();
            }
        }
    } else {
        text
    };
    match Diary::from_text(&text) {
        Ok(diary) => diary,
        Err(error) => {
            mark_unreadable(&DIARY_UNREADABLE, "diary", &error);
            Diary::default()
        }
    }
}

pub fn save_diary(diary: &Diary) -> Result<(), String> {
    ensure_readable(&DIARY_UNREADABLE, "diary")?;
    let text = diary.to_text();
    let text = match diary_password() {
        Some(password) => {
            crate::secure_text::encrypt(&password, crate::secure_text::DIARY_MAGIC, &text)?
        }
        None => text,
    };
    write_private(diary_path(), &text)
}

/// Password entered in this process by the viewer prompt.
static DIARY_PASSWORD: Mutex<Option<String>> = Mutex::new(None);

/// Mirror of the focused line, used to feed the diary.
#[derive(Debug, Default)]
pub struct DiaryCapture {
    text: String,
    application: Option<String>,
    window: Option<String>,
}

impl DiaryCapture {
    /// Current mirrored line, for tests and diagnostics.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Update the source context. A different window starts a new line.
    pub fn set_context(&mut self, application: Option<&str>, window: Option<&str>) {
        let application = application.map(str::to_string);
        let window = window.map(str::to_string);
        if application != self.application || window != self.window {
            self.text.clear();
            self.application = application;
            self.window = window;
        }
    }

    pub fn push(&mut self, c: char) {
        self.text.push(c);
    }

    pub fn backspace(&mut self) {
        self.text.pop();
    }

    pub fn reset(&mut self) {
        self.text.clear();
    }

    /// Apply a completed layout switch to the mirrored line.
    pub fn replace_last(&mut self, typed: &str, converted: &str) {
        if let Some(rest) = self.text.strip_suffix(typed) {
            self.text = format!("{rest}{converted}");
        }
    }

    /// Record the current line and start a new one.
    pub fn commit(&mut self, diary: &mut Diary, timestamp: u64) -> bool {
        let text = std::mem::take(&mut self.text);
        diary.record(
            timestamp,
            self.application.as_deref(),
            self.window.as_deref(),
            &text,
        )
    }
}

/// De-duplicates clipboard reads and respects the capture pause.
#[derive(Debug, Default)]
pub struct ClipboardCapture {
    last: Option<String>,
}

impl ClipboardCapture {
    /// Observe the clipboard. Returns the text to store, if any.
    ///
    /// While paused the last value is still tracked, so unpausing does not
    /// capture stale content.
    pub fn observe(&mut self, text: Option<&str>, paused: bool) -> Option<String> {
        let text = text?;
        if self.last.as_deref() == Some(text) {
            return None;
        }
        self.last = Some(text.to_string());
        // A copied password must not land in the clipboard history (or the
        // diary): there is no secure-input signal on Wayland, so the shape of
        // the text is the only filter left.
        if looks_like_password(text) {
            return None;
        }
        if paused {
            None
        } else {
            Some(text.to_string())
        }
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// Apply the diary-related settings to an in-memory diary.
pub fn configure_diary(diary: &mut Diary, config: &Config) {
    diary.set_enabled(config.diary);
    diary.set_min_words(config.diary_min_words);
    diary.set_retention_days(
        (config.diary_retention_days > 0).then_some(config.diary_retention_days),
    );
    diary.set_skip_passwords(config.diary_skip_passwords);
    diary.retain(now_secs());
}

/// Mirror one key and the resulting action into the diary. Returns whether a
/// record was written.
pub fn feed_diary(
    key: &Key,
    action: &AgentAction,
    capture: &mut DiaryCapture,
    diary: &mut Diary,
) -> bool {
    match key {
        Key::Char(c) => capture.push(*c),
        Key::Space => capture.push(' '),
        Key::Tab => capture.push('\t'),
        Key::Backspace => capture.backspace(),
        Key::Enter => {
            let recorded = capture.commit(diary, now_secs());
            return recorded;
        }
        Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Escape => {
            capture.reset()
        }
        _ => {}
    }
    if let AgentAction::Switch {
        typed, converted, ..
    } = action
    {
        capture.replace_last(typed, converted);
    }
    false
}

/// Poll the clipboard and record changes into the diary in the background.
pub fn spawn_clipboard_diary<S: SecureState + 'static>(
    config: Config,
    secure: S,
    pause_until: Arc<AtomicU64>,
) {
    let _ = std::thread::Builder::new()
        .name("retype-diary-clipboard".into())
        .spawn(move || {
            let mut capture = ClipboardCapture::default();
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let paused = secure.get()
                    || capture_paused()
                    || now_ms() < pause_until.load(Ordering::Relaxed);
                let text = SystemClipboard::open()
                    .ok()
                    .and_then(|mut clipboard| clipboard.get_text().ok().flatten());
                if let Some(entry) = capture.observe(text.as_deref(), paused) {
                    let mut diary = load_diary();
                    configure_diary(&mut diary, &config);
                    if diary.record(now_secs(), None, None, &entry) {
                        let _ = save_diary(&diary);
                    }
                }
            }
        });
}

/// Poll the clipboard and record changes into the shared history.
///
/// Skips capture while secure input is active or while a replacement is
/// using the clipboard (`pause_until`, in epoch milliseconds).
pub fn spawn_clipboard_capture<S: SecureState + 'static>(
    history: Arc<Mutex<ClipboardHistory>>,
    secure: S,
    pause_until: Arc<AtomicU64>,
    persist: bool,
) {
    let _ = std::thread::Builder::new()
        .name("retype-clipboard".into())
        .spawn(move || {
            let mut capture = ClipboardCapture::default();
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let paused = secure.get()
                    || capture_paused()
                    || now_ms() < pause_until.load(Ordering::Relaxed);
                let text = SystemClipboard::open()
                    .ok()
                    .and_then(|mut clipboard| clipboard.get_text().ok().flatten());
                if let Some(entry) = capture.observe(text.as_deref(), paused) {
                    let mut history = history.lock().unwrap_or_else(|poison| poison.into_inner());
                    if history.push(&entry) && persist {
                        let _ = save_history(&history);
                    }
                }
            }
        });
}

/// Poll the clipboard and send every new text to the caller.
///
/// Used for the diary's optional auto-save. Skips capture while secure input
/// is active or while a replacement owns the clipboard.
pub fn spawn_clipboard_events<S: SecureState + 'static>(
    sender: std::sync::mpsc::Sender<String>,
    secure: S,
    pause_until: Arc<AtomicU64>,
) {
    let _ = std::thread::Builder::new()
        .name("retype-clipboard-events".into())
        .spawn(move || {
            let mut capture = ClipboardCapture::default();
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let paused = secure.get()
                    || capture_paused()
                    || now_ms() < pause_until.load(Ordering::Relaxed);
                let text = SystemClipboard::open()
                    .ok()
                    .and_then(|mut clipboard| clipboard.get_text().ok().flatten());
                if let Some(entry) = capture.observe(text.as_deref(), paused) {
                    if sender.send(entry).is_err() {
                        return;
                    }
                }
            }
        });
}

/// Open the history viewer with a live snapshot of an in-memory history.
///
/// When history persistence is enabled the viewer reads the persisted file
/// directly. Otherwise a private temporary file is written just for the viewer
/// process and removed when that process exits, so memory-only history never
/// gets left on disk.
pub fn open_history_viewer(history: &Arc<Mutex<ClipboardHistory>>, persist: bool) {
    if persist {
        crate::spawn_self(&["history", "view"]);
        return;
    }
    let text = history
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .to_text();
    let path = std::env::temp_dir().join(format!(
        "retype-history-view-{}-{}.txt",
        std::process::id(),
        now_ms()
    ));
    if write_private(Some(path.clone()), &text).is_err() {
        crate::spawn_self(&["history", "view"]);
        return;
    }
    let env = [("RETYPE_HISTORY_FILE", path.to_string_lossy().into_owned())];
    match crate::spawn_self_with_env(&["history", "view"], &env) {
        Some(mut child) => {
            let _ = std::thread::Builder::new()
                .name("retype-history-reap".into())
                .spawn(move || {
                    let _ = child.wait();
                    let _ = fs::remove_file(&path);
                });
        }
        None => {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Delete the persisted history file. Returns whether a file was removed.
///
/// Used when clipboard persistence is disabled: the spec says persisted
/// clipboard data must go away, not just stop growing.
pub fn remove_history_file(path: Option<PathBuf>) -> bool {
    let Some(path) = path else {
        return false;
    };
    match fs::remove_file(&path) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            eprintln!("retype: {}: {error}", path.display());
            false
        }
    }
}

/// Export text for the diary: readable records as RTF for an `.rtf` path,
/// the plain storage format otherwise.
pub fn diary_export(diary: &Diary, path: &str) -> String {
    if !path.to_lowercase().ends_with(".rtf") {
        return diary.export_text();
    }
    let mut body = String::new();
    for record in diary.records() {
        body.push_str(&format!(
            "[{}] {}: {}\n",
            stamp(record.timestamp),
            record.application.as_deref().unwrap_or("?"),
            record.text
        ));
    }
    format!(
        "{{\\rtf1\\ansi\\deff0{{\\fonttbl{{\\f0\\fswiss Helvetica;}}}}\\f0\\fs20 {}}}",
        rtf_escape(&body)
    )
}

/// Escape text for an RTF document.
fn rtf_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\n' => out.push_str("\\par\n"),
            '\r' => {}
            ' '..='~' => out.push(c),
            c => {
                // RTF writes non-ASCII as UTF-16 code units.
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{}?", *unit as i16));
                }
            }
        }
    }
    out
}

/// Write an exported file with user-only permissions.
///
/// The diary holds typed text, so an export must not be world-readable just
/// because of the umask. An existing file keeps its own mode.
pub fn write_export(path: &str, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;

    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(text.as_bytes())
}

/// Write atomically with user-only permissions.
fn write_private(path: Option<PathBuf>, text: &str) -> Result<(), String> {
    let Some(path) = path else {
        return Err("no data directory".into());
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    // A unique name: the daemon and a CLI command may write at once, and a
    // shared temporary would let one clobber the other.
    static TEMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let temporary = path.with_extension(format!(
        "tmp.{}.{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    fs::write(&temporary, text).map_err(|error| format!("{}: {error}", temporary.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&temporary, &path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(())
}

/// `retype history list|clear|copy <n>|convert <n>`
pub fn run_history_command(args: &[String], config_path: Option<&Path>) -> ExitCode {
    let config = Config::load(config_path).unwrap_or_default();
    let history = load_history(&config);
    match args.first().map(String::as_str) {
        Some("list") | None => {
            if history.is_empty() {
                println!("history is empty");
            }
            for (index, entry) in history.entries().enumerate() {
                println!("{index}: {entry}");
            }
            ExitCode::SUCCESS
        }
        Some("clear") => {
            let mut cleared = history.clone();
            cleared.clear();
            match save_history(&cleared) {
                Ok(()) => {
                    println!("history cleared");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("copy") => {
            let Some(text) = entry_at(&history, args.get(1)) else {
                return ExitCode::FAILURE;
            };
            copy_to_clipboard(&text)
        }
        Some("pick") => {
            let entries: Vec<&str> = history.entries().collect();
            if entries.is_empty() {
                println!("history is empty");
                return ExitCode::SUCCESS;
            }
            for (index, entry) in entries.iter().enumerate() {
                println!("{index}: {entry}");
            }
            match read_choice(entries.len()) {
                Some(index) => copy_to_clipboard(entries[index]),
                None => ExitCode::SUCCESS,
            }
        }
        Some("view") => {
            if crate::dialogs::has_display() {
                crate::viewers::run_history_viewer(config_path)
            } else {
                for (index, entry) in history.entries().enumerate() {
                    println!("{index}: {entry}");
                }
                ExitCode::SUCCESS
            }
        }
        Some("convert") => {
            let Some(text) = entry_at(&history, args.get(1)) else {
                return ExitCode::FAILURE;
            };
            let converted = match transform(ClipboardTool::Convert, &text, None) {
                Ok(converted) => converted,
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let mut updated = history.clone();
            updated.push(&converted);
            match save_history(&updated) {
                Ok(()) => {
                    println!("{converted}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some(other) => {
            eprintln!("retype: unknown history action `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// `retype diary list|search <query>|export <path>|clear`
pub fn run_diary_command(args: &[String], config_path: Option<&Path>) -> ExitCode {
    let mut diary = load_diary();
    match args.first().map(String::as_str) {
        Some("list") | None => {
            if diary.is_empty() {
                println!("diary is empty");
            }
            for record in diary.records() {
                print_record(record);
            }
            ExitCode::SUCCESS
        }
        Some("search") => {
            let query = args[1..].join(" ");
            if query.is_empty() {
                eprintln!("retype: diary search needs a query");
                return ExitCode::FAILURE;
            }
            let matches = diary.search(&query, SearchOptions::default());
            if matches.is_empty() {
                println!("no matches");
            }
            for record in matches {
                print_record(record);
            }
            ExitCode::SUCCESS
        }
        Some("export") => {
            let Some(path) = args.get(1) else {
                eprintln!("retype: diary export needs a path");
                return ExitCode::FAILURE;
            };
            match write_export(path, &diary_export(&diary, path)) {
                Ok(()) => {
                    println!("exported to {path}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {path}: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("pick") => {
            if diary.is_empty() {
                println!("diary is empty");
                return ExitCode::SUCCESS;
            }
            for (index, record) in diary.records().iter().enumerate() {
                println!("{index}: [{}] {}", record.timestamp, record.text);
            }
            match read_choice(diary.records().len()) {
                Some(index) => {
                    let text = diary.records()[index].text.clone();
                    copy_to_clipboard(&text)
                }
                None => ExitCode::SUCCESS,
            }
        }
        Some("save") => {
            let config = Config::load(config_path).unwrap_or_default();
            let history = load_history(&config);
            let Some(text) = entry_at(&history, args.get(1)) else {
                return ExitCode::FAILURE;
            };
            diary.set_enabled(true);
            diary.set_min_words(config.diary_min_words);
            diary.set_skip_passwords(config.diary_skip_passwords);
            if !diary.record(now_secs(), Some("clipboard"), None, &text) {
                println!("not saved: too short or password-like (see diary-min-words and diary-skip-passwords)");
                return ExitCode::SUCCESS;
            }
            match save_diary(&diary) {
                Ok(()) => {
                    println!("saved to diary");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("view") => {
            if crate::dialogs::has_display() {
                crate::viewers::run_diary_viewer(config_path)
            } else {
                if diary.is_empty() {
                    println!("diary is empty");
                }
                for record in diary.records() {
                    print_record(record);
                }
                ExitCode::SUCCESS
            }
        }
        Some("clear") => {
            diary.clear();
            match save_diary(&diary) {
                Ok(()) => {
                    println!("diary cleared");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some(other) => {
            eprintln!("retype: unknown diary action `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// Put text on the clipboard and print it.
fn copy_to_clipboard(text: &str) -> ExitCode {
    match SystemClipboard::open().and_then(|mut clipboard| clipboard.set_text(text)) {
        Ok(()) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("retype: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Prompt for a number and return a valid index.
fn read_choice(len: usize) -> Option<usize> {
    use std::io::{BufRead, Write};
    print!("number to copy (empty to cancel): ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).ok()?;
    parse_choice(&line, len)
}

fn parse_choice(input: &str, len: usize) -> Option<usize> {
    let index: usize = input.trim().parse().ok()?;
    (index < len).then_some(index)
}

fn entry_at(history: &ClipboardHistory, index: Option<&String>) -> Option<String> {
    let Some(index) = index.and_then(|value| value.parse::<usize>().ok()) else {
        eprintln!("retype: expected an entry number");
        return None;
    };
    match history.get(index) {
        Some(entry) => Some(entry.to_string()),
        None => {
            eprintln!("retype: no entry {index}");
            None
        }
    }
}

fn print_record(record: &DiaryRecord) {
    println!(
        "[{}] {}: {}",
        record.timestamp,
        record.application.as_deref().unwrap_or("?"),
        record.text
    );
}

/// One line of an entry, short enough for a dialog.
pub fn preview(text: &str) -> String {
    const MAX: usize = 80;
    let mut line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > MAX {
        line = line.chars().take(MAX).collect::<String>() + "…";
    }
    if line.is_empty() {
        "(empty)".to_string()
    } else {
        line
    }
}

/// Local time zone offset in seconds, read once.
pub fn local_offset() -> i64 {
    static OFFSET: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OFFSET.get_or_init(|| {
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
            let mut info: TIME_ZONE_INFORMATION = unsafe {
                // SAFETY: the struct is a valid zeroed out parameter.
                std::mem::zeroed()
            };
            // SAFETY: `info` is a valid writable local of the expected type.
            let state = unsafe { GetTimeZoneInformation(&mut info) };
            // Windows reports UTC = local + bias (in minutes).
            let bias_minutes = if state == 2 {
                info.Bias + info.DaylightBias
            } else {
                info.Bias
            };
            -i64::from(bias_minutes) * 60
        }
        #[cfg(not(target_os = "windows"))]
        {
            let Ok(output) = std::process::Command::new("date").arg("+%z").output() else {
                return 0;
            };
            let Ok(text) = String::from_utf8(output.stdout) else {
                return 0;
            };
            let text = text.trim();
            let sign = if text.starts_with('-') { -1 } else { 1 };
            let digits = text.trim_start_matches(['+', '-']);
            let hours: i64 = digits
                .get(0..2)
                .and_then(|part| part.parse().ok())
                .unwrap_or(0);
            let minutes: i64 = digits
                .get(2..4)
                .and_then(|part| part.parse().ok())
                .unwrap_or(0);
            sign * (hours * 3600 + minutes * 60)
        }
    })
}

/// `YYYY-MM-DD HH:MM` in local time.
pub fn stamp(timestamp: u64) -> String {
    let local = (timestamp as i64 + local_offset()).max(0) as u64;
    let seconds = local % 86_400;
    format!(
        "{} {:02}:{:02}",
        date_string(local),
        seconds / 3600,
        seconds % 3600 / 60
    )
}

/// Whether `value` is shaped like `YYYY-MM-DD`.
pub fn is_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
}

/// `YYYY-MM-DD` for a Unix timestamp.
fn date_string(timestamp: u64) -> String {
    // Howard Hinnant's civil_from_days.
    let days = (timestamp / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}")
}

/// Local date `YYYY-MM-DD` of a Unix timestamp.
pub fn record_date(timestamp: u64) -> String {
    date_string((timestamp as i64 + local_offset()).max(0) as u64)
}

/// Case-insensitive substring filter shared by both viewers.
pub fn text_matches(text: &str, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    text.to_lowercase().contains(&query.to_lowercase())
}

/// Whether a period filter (`from` / `until` as `YYYY-MM-DD`) is valid.
///
/// A single non-empty date means exactly that day; two dates bound an
/// inclusive range, and either side may be omitted.
pub fn valid_period(from: &str, until: &str) -> bool {
    let (from, until) = (from.trim(), until.trim());
    let from_ok = from.is_empty() || is_date(from);
    let until_ok = until.is_empty() || is_date(until);
    if !from_ok || !until_ok {
        return false;
    }
    if from.is_empty() || until.is_empty() {
        return true;
    }
    from <= until
}

/// Whether a timestamp falls into the period filter.
pub fn date_filter_matches(timestamp: u64, from: &str, until: &str) -> bool {
    let (from, until) = (from.trim(), until.trim());
    if from.is_empty() && until.is_empty() {
        return true;
    }
    if !valid_period(from, until) {
        return false;
    }
    let date = record_date(timestamp);
    if from.is_empty() {
        return date.as_str() <= until;
    }
    if until.is_empty() {
        return date == from;
    }
    date.as_str() >= from && date.as_str() <= until
}

#[cfg(test)]
mod tests {
    use super::*;
    use retype_core::history::ClipboardHistory;

    #[test]
    fn removing_a_missing_history_file_is_not_an_error() {
        let path = std::env::temp_dir().join(format!("retype-history-{}.txt", std::process::id()));
        let _ = fs::remove_file(&path);
        assert!(!remove_history_file(Some(path.clone())));
        fs::write(&path, "one\n").unwrap();
        assert!(remove_history_file(Some(path.clone())));
        assert!(!path.exists());
    }

    #[test]
    fn clipboard_capture_skips_password_shaped_text() {
        let mut capture = ClipboardCapture::default();
        assert_eq!(
            capture.observe(Some("hello world"), false),
            Some("hello world".into())
        );
        // The same text is not stored twice.
        assert_eq!(capture.observe(Some("hello world"), false), None);
        // A password-shaped text is tracked but never stored.
        assert_eq!(capture.observe(Some("Passw0rd!"), false), None);
        assert_eq!(capture.observe(Some("Passw0rd!"), false), None);
        // Ordinary text after it is captured again.
        assert_eq!(capture.observe(Some("text"), false), Some("text".into()));
    }

    #[test]
    fn private_files_are_user_only() {
        let dir =
            std::env::temp_dir().join(format!("retype-private-history-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("data.txt");
        write_private(Some(path.clone()), "secret").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "secret");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            let file_mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rtf_export_escapes_and_encodes() {
        assert_eq!(rtf_escape("a{b}\\c"), "a\\{b\\}\\\\c");
        assert!(rtf_escape("привет").starts_with("\\u"));
        assert!(rtf_escape("🦀").contains("\\u-"));
        let mut diary = Diary::new();
        diary.set_enabled(true);
        diary.set_min_words(1);
        diary.record(0, Some("app"), None, "text");
        let rtf = diary_export(&diary, "diary.rtf");
        assert!(rtf.starts_with("{\\rtf1"), "{rtf}");
        assert!(rtf.ends_with('}'), "{rtf}");
        assert!(rtf.contains("app"));
        // A non-RTF path keeps the storage format.
        assert_eq!(diary_export(&diary, "diary.txt"), diary.export_text());
    }

    #[test]
    fn unreadable_files_are_not_overwritten() {
        let flag = std::sync::atomic::AtomicBool::new(false);
        assert!(ensure_readable(&flag, "diary").is_ok());
        flag.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(ensure_readable(&flag, "diary").is_err());
    }

    #[test]
    fn an_entered_password_wins_over_the_environment() {
        assert_eq!(
            effective_password(Some("typed".into()), Some("env".into())),
            Some("typed".into())
        );
        assert_eq!(
            effective_password(None, Some("env".into())),
            Some("env".into())
        );
        assert_eq!(effective_password(None, Some(String::new())), None);
        assert_eq!(effective_password(None, None), None);
    }

    #[test]
    fn date_shapes_and_periods_are_validated() {
        assert!(date_filter_matches(0, "", ""));
        let day = record_date(1_700_000_000);
        assert!(valid_period(&day, ""));
        assert!(date_filter_matches(1_700_000_000, &day, ""));
        assert!(!date_filter_matches(1_700_000_000, "2020-01-01", ""));
        assert!(valid_period("2020-01-01", "2020-01-03"));
        assert!(!valid_period("2020-01-04", "2020-01-03"));
        assert!(!valid_period("bad", ""));
    }

    #[test]
    fn text_filter_ignores_case_and_outer_space() {
        assert!(text_matches("Привет как дела", "  КАК "));
        assert!(text_matches("anything", "   "));
        assert!(!text_matches("hello", "world"));
    }

    #[test]
    fn date_shapes_are_validated() {
        assert!(is_date("2026-12-17"));
        assert!(!is_date("2026-13"));
        assert!(!is_date("2026/12/17"));
        assert!(!is_date("2026-12-1x"));
        assert!(!is_date(""));
    }

    #[test]
    fn dates_are_computed_from_timestamps() {
        assert_eq!(date_string(0), "1970-01-01");
        assert_eq!(date_string(86_400), "1970-01-02");
        assert_eq!(date_string(1_700_000_000), "2023-11-14");
        // Leap day.
        assert_eq!(date_string(951_868_800), "2000-03-01");
    }

    #[test]
    fn previews_stay_on_one_short_line() {
        assert_eq!(preview("one\ntwo"), "one two");
        assert_eq!(preview("   "), "(empty)");
        let long = "a".repeat(200);
        let short = preview(&long);
        assert!(short.chars().count() <= 81);
        assert!(short.ends_with('…'));
    }

    #[test]
    fn history_roundtrip_through_the_file_format() {
        let mut history = ClipboardHistory::new(5, 100);
        history.push("one");
        history.push("two");
        let parsed = ClipboardHistory::from_text(&history.to_text(), 5, 100).unwrap();
        assert_eq!(parsed.entries().collect::<Vec<_>>(), ["two", "one"]);
    }

    #[test]
    fn clipboard_capture_deduplicates_and_respects_pause() {
        let mut capture = ClipboardCapture::default();
        assert_eq!(capture.observe(Some("one"), false), Some("one".into()));
        assert_eq!(capture.observe(Some("one"), false), None);
        assert_eq!(capture.observe(Some("two"), true), None);
        assert_eq!(capture.observe(Some("two"), false), None);
        assert_eq!(capture.observe(Some("three"), false), Some("three".into()));
        assert_eq!(capture.observe(None, false), None);
    }

    #[test]
    fn diary_capture_mirrors_the_line() {
        let mut capture = DiaryCapture::default();
        for c in "ghbdtn ".chars() {
            capture.push(c);
        }
        capture.replace_last("ghbdtn ", "привет ");
        for c in "rfr".chars() {
            capture.push(c);
        }
        capture.backspace();
        assert_eq!(capture.text(), "привет rf");
    }

    #[test]
    fn diary_capture_commits_a_record() {
        let mut diary = Diary::default();
        diary.set_enabled(true);
        let mut capture = DiaryCapture::default();
        capture.set_context(Some("editor"), Some("notes"));
        for c in "hello world".chars() {
            capture.push(c);
        }
        assert!(capture.commit(&mut diary, 42));
        assert_eq!(capture.text(), "");
        let record = &diary.records()[0];
        assert_eq!(record.timestamp, 42);
        assert_eq!(record.application.as_deref(), Some("editor"));
        assert_eq!(record.text, "hello world");
    }

    #[test]
    fn diary_capture_starts_a_new_line_on_context_change() {
        let mut capture = DiaryCapture::default();
        capture.set_context(Some("a"), Some("w1"));
        capture.push('x');
        capture.set_context(Some("a"), Some("w2"));
        assert_eq!(capture.text(), "");
    }

    #[test]
    fn choice_parsing_accepts_only_valid_indices() {
        assert_eq!(parse_choice("0", 3), Some(0));
        assert_eq!(parse_choice(" 2 \n", 3), Some(2));
        assert_eq!(parse_choice("3", 3), None);
        assert_eq!(parse_choice("", 3), None);
        assert_eq!(parse_choice("x", 3), None);
    }

    #[test]
    fn entry_lookup_reports_missing_entries() {
        let mut history = ClipboardHistory::new(5, 100);
        history.push("only");
        assert_eq!(
            entry_at(&history, Some(&"0".to_string())),
            Some("only".into())
        );
        assert_eq!(entry_at(&history, Some(&"9".to_string())), None);
        assert_eq!(entry_at(&history, None), None);
    }
}
