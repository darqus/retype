//! Short feedback sounds for layout switches and other events.

use std::path::{Path, PathBuf};
#[cfg(not(windows))]
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

static ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// Sample rate of every generated sound.
const RATE: u32 = 44_100;

/// Feedback events that can have their own sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundEvent {
    Switch,
    Cancelled,
    ToRu,
    ToEn,
    Typo,
    Selection,
    KeyPress,
}

impl SoundEvent {
    pub fn from_id(id: &str) -> Option<Self> {
        Some(match id {
            "switch" => Self::Switch,
            "cancelled" => Self::Cancelled,
            "to-ru" => Self::ToRu,
            "to-en" => Self::ToEn,
            "typo" => Self::Typo,
            "selection" => Self::Selection,
            "keypress" => Self::KeyPress,
            _ => return None,
        })
    }
}

/// One of the sounds synthesized by Retype.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Click,
    Tick,
    Chime,
    Pop,
}

impl Builtin {
    /// Every built-in sound, in menu order.
    pub const ALL: &'static [Self] = &[Self::Click, Self::Tick, Self::Chime, Self::Pop];

    /// Name used in the configuration.
    pub fn name(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::Tick => "tick",
            Self::Chime => "chime",
            Self::Pop => "pop",
        }
    }

    /// Built-in with the given configured name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|builtin| builtin.name().eq_ignore_ascii_case(name))
    }

    /// Cache version, bumped whenever the waveform changes.
    fn version(self) -> u32 {
        match self {
            Self::Click => 5,
            Self::Tick => 1,
            Self::Chime => 1,
            Self::Pop => 1,
        }
    }

    /// 16-bit mono PCM samples.
    fn samples(self) -> Vec<i16> {
        match self {
            Self::Click => click_samples(),
            Self::Tick => tick_samples(),
            Self::Chime => chime_samples(),
            Self::Pop => pop_samples(),
        }
    }
}

/// What to play for one event.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Choice {
    Off,
    Beep,
    Builtin(Builtin),
    System { theme: String, name: String },
    File(PathBuf),
}

impl Choice {
    /// Parse a configured value: `off`, `beep`, a built-in name,
    /// `system:<theme>/<name>`, or a file path.
    fn parse(value: &str) -> Self {
        let value = value.trim();
        if value.is_empty() || value.eq_ignore_ascii_case("off") {
            Self::Off
        } else if value.eq_ignore_ascii_case("beep") {
            Self::Beep
        } else if let Some(builtin) = Builtin::from_name(value) {
            Self::Builtin(builtin)
        } else if let Some(rest) = value.strip_prefix("system:") {
            match rest.split_once('/') {
                Some((theme, name)) => Self::System {
                    theme: theme.to_string(),
                    name: name.to_string(),
                },
                None => Self::File(PathBuf::from(value)),
            }
        } else {
            Self::File(PathBuf::from(value))
        }
    }
}

static CHOICES: Mutex<Vec<(SoundEvent, Choice)>> = Mutex::new(Vec::new());

/// Apply a configured value: `off`, `beep`, a built-in, `system:...`, or a
/// sound file path.
pub fn set_event(event: SoundEvent, value: &str) {
    let choice = Choice::parse(value);
    if let Ok(mut choices) = CHOICES.lock() {
        choices.retain(|(known, _)| *known != event);
        choices.push((event, choice));
    }
}

fn choice(event: SoundEvent) -> Choice {
    if let Ok(choices) = CHOICES.lock() {
        if let Some((_, choice)) = choices.iter().find(|(known, _)| *known == event) {
            return choice.clone();
        }
    }
    match event {
        SoundEvent::Switch => Choice::Builtin(Builtin::Click),
        _ => Choice::Off,
    }
}

/// Whether the event would make a sound right now.
pub fn enabled_for(event: SoundEvent) -> bool {
    ENABLED.load(Ordering::Relaxed) && choice(event) != Choice::Off
}

/// Play the configured sound for an event. Never blocks on the audio device.
pub fn play(event: SoundEvent) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    play_choice(&choice(event));
}

/// Play a value without saving it, for the settings preview.
pub fn preview(value: &str) {
    play_choice(&Choice::parse(value));
}

fn play_choice(choice: &Choice) {
    match choice {
        Choice::Off => {}
        Choice::Beep => beep(),
        Choice::Builtin(builtin) => match builtin_path(*builtin) {
            Some(path) => play_file(&path),
            None => beep(),
        },
        Choice::System { theme, name } => match resolve_system(theme, name) {
            Some(path) => play_file(&path),
            None => beep(),
        },
        Choice::File(path) => play_file(path),
    }
}

/// Play a sound file asynchronously; falls back to a system beep.
fn play_file(path: &Path) {
    if !path.exists() {
        beep();
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Media::Audio::{
            PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT,
        };
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: `wide` is a NUL-terminated UTF-16 path that lives for the
        // call; SND_ASYNC makes the system copy the data before returning.
        let played = unsafe {
            PlaySoundW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                SND_ASYNC | SND_FILENAME | SND_NODEFAULT,
            )
        } != 0;
        if !played {
            beep();
        }
    }
    #[cfg(target_os = "macos")]
    {
        // macOS ships afplay with the base system; it plays WAV and other
        // Core Audio formats asynchronously.
        if spawn("afplay", &[path.to_string_lossy().as_ref()]) {
            return;
        }
        beep();
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let path = path.to_string_lossy();
        let is_wav = path.to_lowercase().ends_with(".wav");
        // PipeWire and PulseAudio play every format; aplay only takes WAV, and
        // canberra covers the compressed theme sounds.
        let players: &[&str] = if is_wav {
            &["pw-play", "paplay", "aplay"]
        } else {
            &["pw-play", "paplay", "canberra-gtk-play"]
        };
        for player in players {
            let started = if *player == "canberra-gtk-play" {
                spawn(player, &[&format!("--file={path}")])
            } else {
                spawn(player, &[path.as_ref()])
            };
            if started {
                return;
            }
        }
        beep();
    }
}

fn beep() {
    #[cfg(windows)]
    {
        // SAFETY: MessageBeep has no pointer arguments and only plays the
        // default system sound.
        unsafe {
            windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(0);
        }
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        print!("\x07");
        let _ = std::io::Write::flush(&mut std::io::stdout());
    }
    #[cfg(target_os = "macos")]
    {
        // Audible fallback when afplay is unavailable.
        print!("\x07");
        let _ = std::io::Write::flush(&mut std::io::stdout());
    }
}

/// Directory of Retype's sound cache.
fn cache_dir() -> PathBuf {
    #[cfg(windows)]
    {
        retype_config::data_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("cache")
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(|home| {
                PathBuf::from(home)
                    .join("Library")
                    .join("Caches")
                    .join("retype")
            })
            .unwrap_or_else(std::env::temp_dir)
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        std::env::var_os("XDG_CACHE_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
            .unwrap_or_else(std::env::temp_dir)
            .join("retype")
    }
}

/// Path of a generated sound, created on first use.
fn builtin_path(builtin: Builtin) -> Option<PathBuf> {
    builtin_path_in(cache_dir(), builtin)
}

/// Create the sound in `dir` if needed. The directory and file are private to
/// the user.
fn builtin_path_in(dir: PathBuf, builtin: Builtin) -> Option<PathBuf> {
    let name = format!("{}-{}.wav", builtin.name(), builtin.version());
    let path = dir.join(&name);
    if !path.exists() {
        std::fs::create_dir_all(&dir).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        let wav = wav(&builtin.samples(), RATE);
        // Write next to the target and rename, so a concurrent reader never
        // sees a half-written file.
        let temp = dir.join(format!("{}-{}.wav", builtin.name(), std::process::id()));
        std::fs::write(&temp, wav).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&temp, &path).ok()?;
    }
    Some(path)
}

/// File extensions the sound players understand, best first.
const SOUND_EXTENSIONS: &[&str] = &["oga", "ogg", "wav", "mp3", "flac"];

/// Data directories that may hold sound themes, in priority order.
fn sound_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    match std::env::var_os("XDG_DATA_HOME").filter(|dir| !dir.is_empty()) {
        Some(dir) => roots.push(PathBuf::from(dir)),
        None => {
            if let Some(home) = std::env::var_os("HOME") {
                roots.push(PathBuf::from(home).join(".local").join("share"));
            }
        }
    }
    let dirs = std::env::var_os("XDG_DATA_DIRS")
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    roots.extend(std::env::split_paths(&dirs));
    roots
}

/// Native OS sound directories exposed as extra `theme/name` entries.
fn platform_sound_dirs() -> Vec<(String, PathBuf)> {
    #[cfg(target_os = "macos")]
    {
        vec![("macos".to_string(), PathBuf::from("/System/Library/Sounds"))]
    }
    #[cfg(target_os = "windows")]
    {
        let windows = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
        vec![("windows".to_string(), windows.join("Media"))]
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Vec::new()
    }
}

fn platform_sounds() -> Vec<(String, String, PathBuf)> {
    let mut found = Vec::new();
    for (theme, dir) in platform_sound_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let known_extension = path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| {
                    ["aiff", "aif", "wav", "mp3", "m4a"]
                        .iter()
                        .any(|known| known.eq_ignore_ascii_case(extension))
                });
            if !known_extension {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|name| name.to_str()) else {
                continue;
            };
            found.push((theme.clone(), name.to_string(), path));
        }
    }
    found.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    found
}

/// Installed system sounds as `theme/name`, sorted and unique.
pub fn system_sounds() -> Vec<String> {
    let mut found = system_sounds_in(&sound_roots());
    found.extend(
        platform_sounds()
            .into_iter()
            .map(|(theme, name, _)| format!("{theme}/{name}")),
    );
    found.sort();
    found.dedup();
    found
}

fn system_sounds_in(roots: &[PathBuf]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for root in roots {
        let Ok(themes) = std::fs::read_dir(root.join("sounds")) else {
            continue;
        };
        for theme in themes.flatten() {
            let theme = theme.file_name().to_string_lossy().into_owned();
            let Ok(files) =
                std::fs::read_dir(Path::new(root).join("sounds").join(&theme).join("stereo"))
            else {
                continue;
            };
            for file in files.flatten() {
                let path = file.path();
                let known_extension = path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| {
                        SOUND_EXTENSIONS
                            .iter()
                            .any(|known| known.eq_ignore_ascii_case(extension))
                    });
                let Some(name) = path.file_stem().and_then(|name| name.to_str()) else {
                    continue;
                };
                if !known_extension {
                    continue;
                }
                let entry = format!("{theme}/{name}");
                if !found.contains(&entry) {
                    found.push(entry);
                }
            }
        }
    }
    found.sort();
    found
}

/// Resolve `system:<theme>/<name>` to a file path.
pub fn resolve_system(theme: &str, name: &str) -> Option<PathBuf> {
    if let Some(path) = resolve_system_in(&sound_roots(), theme, name) {
        return Some(path);
    }
    platform_sounds()
        .into_iter()
        .find(|(known_theme, known_name, _)| known_theme == theme && known_name == name)
        .map(|(_, _, path)| path)
}

fn resolve_system_in(roots: &[PathBuf], theme: &str, name: &str) -> Option<PathBuf> {
    // Theme and name come from a config file: never let them escape the
    // sounds directory.
    if !is_plain_component(theme) || !is_plain_component(name) {
        return None;
    }
    for root in roots {
        let dir = root.join("sounds").join(theme).join("stereo");
        for extension in SOUND_EXTENSIONS {
            let path = dir.join(format!("{name}.{extension}"));
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// Copy a sound file into Retype's data directory and return its path.
///
/// The copy is private to the user whatever the source permissions are.
pub fn install_custom(event: &str, file: &Path) -> Result<PathBuf, String> {
    if !file.is_file() {
        return Err(format!("{}: not a file", file.display()));
    }
    let data = retype_config::data_dir().ok_or("no data directory")?;
    let dir = data.join("sounds");
    std::fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let extension = file
        .extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| {
            !extension.is_empty() && extension.chars().all(|c| c.is_ascii_alphanumeric())
        })
        .unwrap_or("wav");
    let stem = file
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("sound");
    let stem: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let target = dir.join(format!("{event}-{stem}.{extension}"));
    std::fs::copy(file, &target).map_err(|error| format!("{}: {error}", target.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600));
    }
    Ok(target)
}

fn is_plain_component(value: &str) -> bool {
    !value.is_empty() && value != "." && value != ".." && !value.contains(['/', '\\'])
}

/// A 16-bit mono PCM WAV file.
fn wav(samples: &[i16], rate: u32) -> Vec<u8> {
    let data_len = samples.len() as u32 * 2;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

/// Samples from a duration in milliseconds.
fn sample_count(ms: u32) -> usize {
    (RATE as usize * ms as usize) / 1000
}

/// The switch tick: dry, high-frequency noise with a faint pitched body.
fn click_samples() -> Vec<i16> {
    let mut samples = Vec::with_capacity(sample_count(16));
    let mut seed: u32 = 0x1234_5678;
    let mut low = 0.0f32;
    let mut phase = 0.0f32;
    for index in 0..sample_count(16) {
        let t = index as f32 / RATE as f32;
        // xorshift noise, cheap and deterministic.
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let noise = (seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
        // Keep the high frequencies: a low-passed noise sounds like a drum,
        // the remainder is the dry "tk" of a key.
        low += (noise - low) * 0.06;
        let high = noise - low;
        let attack = (t / 0.0005).min(1.0);
        let envelope = attack * (-t * 260.0).exp();
        // A faint pitched body makes the tick sound intentional, not hissy.
        phase += std::f32::consts::TAU * 1_900.0 / RATE as f32;
        let tone = phase.sin() * envelope * 0.10;
        let sample = (high * envelope * 0.34 + tone).clamp(-1.0, 1.0);
        samples.push((sample * i16::MAX as f32) as i16);
    }
    samples
}

/// A clean, very short sine pluck.
fn tick_samples() -> Vec<i16> {
    let mut samples = Vec::with_capacity(sample_count(8));
    let mut phase = 0.0f32;
    for index in 0..sample_count(8) {
        let t = index as f32 / RATE as f32;
        let attack = (t / 0.0003).min(1.0);
        let envelope = attack * (-t * 520.0).exp();
        phase += std::f32::consts::TAU * 1_320.0 / RATE as f32;
        let sample = (phase.sin() * envelope * 0.45).clamp(-1.0, 1.0);
        samples.push((sample * i16::MAX as f32) as i16);
    }
    samples
}

/// Two soft bell notes, the second a fifth above the first.
fn chime_samples() -> Vec<i16> {
    fn note(t: f32, start: f32, frequency: f32) -> f32 {
        if t < start {
            return 0.0;
        }
        let u = t - start;
        let attack = (u / 0.004).min(1.0);
        attack * (-u * 22.0).exp() * (std::f32::consts::TAU * frequency * u).sin()
    }
    let mut samples = Vec::with_capacity(sample_count(180));
    for index in 0..sample_count(180) {
        let t = index as f32 / RATE as f32;
        let sample = (note(t, 0.0, 880.0) * 0.28 + note(t, 0.055, 1_320.0) * 0.22).clamp(-1.0, 1.0);
        samples.push((sample * i16::MAX as f32) as i16);
    }
    samples
}

/// A soft low thump with a fast pitch drop.
fn pop_samples() -> Vec<i16> {
    let mut samples = Vec::with_capacity(sample_count(35));
    let mut phase = 0.0f32;
    for index in 0..sample_count(35) {
        let t = index as f32 / RATE as f32;
        let frequency = 90.0 + 260.0 * (-t * 70.0).exp();
        phase += std::f32::consts::TAU * frequency / RATE as f32;
        let attack = (t / 0.0008).min(1.0);
        let envelope = attack * (-t * 120.0).exp();
        let sample = (phase.sin() * envelope * 0.5).clamp(-1.0, 1.0);
        samples.push((sample * i16::MAX as f32) as i16);
    }
    samples
}

#[cfg(not(windows))]
fn spawn(command: &str, args: &[&str]) -> bool {
    match Command::new(command)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            let _ = std::thread::Builder::new()
                .name("retype-sound-reap".into())
                .spawn(move || {
                    let _ = child.wait();
                });
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_len(wav: &[u8]) -> usize {
        u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize
    }

    fn peak(wav: &[u8]) -> u16 {
        wav[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i16::from_le_bytes(*pair).unsigned_abs())
            .max()
            .unwrap()
    }

    #[test]
    fn every_builtin_is_a_valid_short_pcm_file() {
        for builtin in Builtin::ALL {
            let wav = wav(&builtin.samples(), RATE);
            let name = builtin.name();
            assert_eq!(&wav[0..4], b"RIFF", "{name}");
            assert_eq!(&wav[8..12], b"WAVE", "{name}");
            assert_eq!(&wav[36..40], b"data", "{name}");
            assert_eq!(wav.len(), 44 + data_len(&wav), "{name}");
            assert!(data_len(&wav) > 0, "{name}");
            assert!(data_len(&wav) <= RATE as usize, "{name} is too long");
            // It must be audible, not silence.
            assert!(peak(&wav) > 1000, "{name} is silent");
        }
    }

    #[test]
    fn every_builtin_is_audible_without_clipping() {
        for builtin in Builtin::ALL {
            let samples = builtin.samples();
            let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
            // At least -20 dBFS so it is heard at a normal volume.
            assert!(
                peak > i16::MAX as u16 / 10,
                "{} is too quiet",
                builtin.name()
            );
            assert!((peak as i32) < i16::MAX as i32, "{} clips", builtin.name());
        }
    }

    #[test]
    fn the_switch_tick_is_the_default() {
        assert_eq!(Choice::parse(""), Choice::Off);
        assert_eq!(Choice::parse("BEEP"), Choice::Beep);
        assert_eq!(Choice::parse("Chime"), Choice::Builtin(Builtin::Chime));
        assert_eq!(
            Choice::parse("system:freedesktop/bell"),
            Choice::System {
                theme: "freedesktop".into(),
                name: "bell".into()
            }
        );
        assert_eq!(
            Choice::parse("/tmp/x.wav"),
            Choice::File(PathBuf::from("/tmp/x.wav"))
        );
    }

    #[test]
    fn system_sounds_are_listed_and_resolved() {
        let root = std::env::temp_dir().join(format!("retype-sounds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let stereo = root.join("sounds").join("fake").join("stereo");
        std::fs::create_dir_all(&stereo).unwrap();
        std::fs::write(stereo.join("bell.oga"), b"x").unwrap();
        std::fs::write(stereo.join("notes.txt"), b"x").unwrap();
        let roots = vec![root.clone()];
        assert_eq!(system_sounds_in(&roots), ["fake/bell"]);
        assert_eq!(
            resolve_system_in(&roots, "fake", "bell"),
            Some(stereo.join("bell.oga"))
        );
        // A missing sound or theme resolves to nothing.
        assert_eq!(resolve_system_in(&roots, "fake", "nope"), None);
        assert_eq!(resolve_system_in(&roots, "other", "bell"), None);
        // A value from the config must not escape the sounds directory.
        assert_eq!(resolve_system_in(&roots, "..", "bell"), None);
        assert_eq!(resolve_system_in(&roots, "fake", "../bell"), None);
        assert_eq!(resolve_system_in(&roots, "fake", ".."), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_sound_cache_is_private() {
        let dir = std::env::temp_dir().join(format!("retype-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _path = builtin_path_in(dir.join("retype"), Builtin::Click).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::metadata(_path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            let file_mode = std::fs::metadata(&_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_configured_event_has_a_sound() {
        for id in retype_config::SoundSettings::EVENTS {
            assert!(
                SoundEvent::from_id(id).is_some(),
                "no sound event for `{id}`"
            );
        }
    }

    #[test]
    fn event_choices_follow_the_configuration() {
        set_event(SoundEvent::Selection, "beep");
        assert_eq!(choice(SoundEvent::Selection), Choice::Beep);
        set_event(SoundEvent::Selection, "off");
        assert_eq!(choice(SoundEvent::Selection), Choice::Off);
        // The switch tick is the default until configured otherwise.
        assert_eq!(choice(SoundEvent::Switch), Choice::Builtin(Builtin::Click));
        assert!(SoundEvent::from_id("typo").is_some());
        assert!(SoundEvent::from_id("mystery").is_none());
    }
}
