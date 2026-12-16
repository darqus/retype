//! Short feedback sounds for layout switches and other events.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

static ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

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

/// What to play for one event.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Choice {
    Off,
    Click,
    Beep,
    File(PathBuf),
}

static CHOICES: Mutex<Vec<(SoundEvent, Choice)>> = Mutex::new(Vec::new());

/// Apply a configured value: `off`, `click`, `beep`, or a WAV path.
pub fn set_event(event: SoundEvent, value: &str) {
    let choice = if value.is_empty() || value.eq_ignore_ascii_case("off") {
        Choice::Off
    } else if value.eq_ignore_ascii_case("click") {
        Choice::Click
    } else if value.eq_ignore_ascii_case("beep") {
        Choice::Beep
    } else {
        Choice::File(PathBuf::from(value))
    };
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
        SoundEvent::Switch => Choice::Click,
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
    match choice(event) {
        Choice::Off => {}
        Choice::Beep => beep(),
        Choice::Click => {
            if let Some(path) = click_path() {
                play_file(&path);
            } else {
                beep();
            }
        }
        Choice::File(path) => play_file(&path),
    }
}

/// Play a value without saving it, for the settings preview.
pub fn preview(value: &str) {
    if value.eq_ignore_ascii_case("beep") {
        beep();
    } else if value.eq_ignore_ascii_case("click") {
        match click_path() {
            Some(path) => play_file(&path),
            None => beep(),
        }
    } else {
        play_file(&PathBuf::from(value));
    }
}

/// Play a WAV file asynchronously; falls back to the terminal bell.
fn play_file(path: &std::path::Path) {
    if !path.exists() {
        beep();
        return;
    }
    let path = path.to_string_lossy();
    // PipeWire, PulseAudio, then plain ALSA; whichever exists first wins.
    for player in ["pw-play", "paplay", "aplay"] {
        if spawn(player, &[path.as_ref()]) {
            return;
        }
    }
    beep();
}

fn beep() {
    print!("\x07");
    let _ = std::io::Write::flush(&mut std::io::stdout());
}

/// Bumped whenever the waveform changes, so an old cached file is not reused.
const CLICK_VERSION: u32 = 3;

/// Path of the generated key-click sound, created on first use.
fn click_path() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_CACHE_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("retype");
    click_path_in(dir)
}

/// Create the click sound in `dir` if needed. The directory and file are
/// private to the user.
fn click_path_in(dir: PathBuf) -> Option<PathBuf> {
    let path = dir.join(format!("switch-{CLICK_VERSION}.wav"));
    if !path.exists() {
        std::fs::create_dir_all(&dir).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        let wav = click_wav();
        // Write next to the target and rename, so a concurrent reader never
        // sees a half-written file.
        let temp = dir.join(format!("switch-{}.wav", std::process::id()));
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

/// A short, soft key click as 16-bit mono PCM: high-passed noise shaped by a
/// fast attack and a very short decay, like a light key press or paper rustle.
fn click_wav() -> Vec<u8> {
    const RATE: u32 = 44_100;
    const MS: u32 = 22;
    let count = RATE as usize * MS as usize / 1000;
    let mut samples = Vec::with_capacity(count);
    let mut seed: u32 = 0x1234_5678;
    let mut low = 0.0f32;
    for index in 0..count {
        let t = index as f32 / RATE as f32;
        // xorshift noise, cheap and deterministic.
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let noise = (seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
        // Keep the high frequencies: a low-passed noise sounds like a drum,
        // the remainder is the dry "tk" of a key.
        low += (noise - low) * 0.08;
        let high = noise - low;
        let attack = (t / 0.0006).min(1.0);
        let envelope = attack * (-t * 320.0).exp();
        // A second, quieter grain gives the rustle some texture.
        let grain = if t > 0.006 {
            let u = t - 0.006;
            (u / 0.0006).min(1.0) * (-u * 500.0).exp() * 0.35
        } else {
            0.0
        };
        let sample = (high * (envelope + grain) * 0.22).clamp(-1.0, 1.0);
        samples.push((sample * i16::MAX as f32) as i16);
    }

    let data_len = samples.len() as u32 * 2;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

fn spawn(command: &str, args: &[&str]) -> bool {
    Command::new(command)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_wav_is_a_valid_short_pcm_file() {
        let wav = click_wav();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        let data_len = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
        assert_eq!(wav.len(), 44 + data_len);
        assert!(data_len > 0 && data_len < 44_100 * 2 / 10);
        // It must be audible, not silence.
        let peak = wav[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i16::from_le_bytes(*pair).unsigned_abs())
            .max()
            .unwrap();
        assert!(peak > 1000);
    }

    #[test]
    fn the_sound_cache_is_private() {
        let dir = std::env::temp_dir().join(format!("retype-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = click_path_in(dir.join("retype")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::metadata(path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            let file_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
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
        assert_eq!(choice(SoundEvent::Switch), Choice::Click);
        assert!(SoundEvent::from_id("typo").is_some());
        assert!(SoundEvent::from_id("mystery").is_none());
    }
}
