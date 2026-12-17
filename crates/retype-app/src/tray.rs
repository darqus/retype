//! StatusNotifierItem tray for Linux desktops.
//!
//! The tray shares only a small atomic state with the daemon. Menu actions that
//! would need the X11 connection (layout switching) are intentionally left to
//! the floating indicator.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use ksni::blocking::{Handle, TrayMethods};
use retype_config::UiLanguage;

use crate::i18n::{self, Msg};

const ICON_SIZE: i32 = 32;
const GLYPH_WIDTH: i32 = 5;
const GLYPH_HEIGHT: i32 = 7;
const GLYPH_SCALE: i32 = 2;
const GLYPH_GAP: i32 = 2;
const CORNER_RADIUS: i32 = 7;

const BADGE_BACKGROUND: (u8, u8, u8) = (0x31, 0x36, 0x3b);
const BADGE_FOREGROUND: (u8, u8, u8) = (0xf2, 0xf4, 0xf8);
const BADGE_BACKGROUND_INACTIVE: (u8, u8, u8) = (0x4a, 0x4f, 0x56);
const BADGE_FOREGROUND_INACTIVE: (u8, u8, u8) = (0x9a, 0xa0, 0xa8);
const INACTIVE_ALPHA: f32 = 0.45;

static TRAY: OnceLock<Handle<RetypeTray>> = OnceLock::new();

#[derive(Debug)]
struct RetypeTray {
    auto_switch: Arc<AtomicBool>,
    sound: Arc<AtomicBool>,
    autocorrect: Arc<AtomicBool>,
    layout: Arc<Mutex<String>>,
    /// Installed layouts as `(id, label)`, used by the layout menu.
    layouts: Vec<(String, String)>,
    language: UiLanguage,
    /// Settings file, read when the menu is rebuilt.
    config_path: Option<PathBuf>,
}

impl RetypeTray {
    fn toggle(&self) {
        let next = !self.auto_switch.load(Ordering::Relaxed);
        self.auto_switch.store(next, Ordering::Relaxed);
    }

    fn auto_switch(&self) -> bool {
        self.auto_switch.load(Ordering::Relaxed)
    }

    fn toggle_sound(&self) {
        let next = !self.sound.load(Ordering::Relaxed);
        self.sound.store(next, Ordering::Relaxed);
        crate::sound::set_enabled(next);
    }

    fn toggle_autocorrect(&self) {
        let next = !self.autocorrect.load(Ordering::Relaxed);
        self.autocorrect.store(next, Ordering::Relaxed);
    }

    /// Enabled snippets, read from the settings so a reload refreshes them.
    fn snippets(&self) -> Vec<(String, String)> {
        retype_config::Config::load(self.config_path.as_deref())
            .map(|config| {
                config
                    .snippets
                    .into_iter()
                    .filter(|snippet| snippet.enabled)
                    .map(|snippet| (snippet.trigger, snippet.replacement))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The active layout id, as reported by the daemon.
    fn layout_id(&self) -> String {
        self.layout
            .lock()
            .map(|layout| layout.clone())
            .unwrap_or_else(|_| "?".into())
    }

    fn layout_label(&self) -> String {
        layout_label(&self.layouts, &self.layout_id())
    }

    /// The layout to switch to when the indicator is clicked.
    fn other_layout(&self) -> Option<String> {
        other_layout(&self.layouts, &self.layout_id())
    }

    /// Ask the running daemon to switch layouts through its instance socket.
    fn request_layout(&self, id: &str) {
        command(&format!("switch-layout {id}"));
    }
}

impl ksni::Tray for RetypeTray {
    fn id(&self) -> String {
        "retype".into()
    }

    fn title(&self) -> String {
        "Retype".into()
    }

    fn icon_name(&self) -> String {
        // The letter badge is drawn by `icon_pixmap`; leave the themed icon
        // empty so hosts do not fall back to a generic keyboard glyph.
        String::new()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        // Show the active layout, which is what the badge is for; until the
        // first layout read, fall back to the product initials.
        let layout = self.layout_label();
        let label = if layout == "?" { "RT" } else { &layout };
        vec![render_badge(label, self.auto_switch())]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let layout = self.layout_label();
        let auto_switch = i18n::auto_switch_state(self.language, self.auto_switch());
        ksni::ToolTip {
            title: "Retype".into(),
            description: format!(
                "{}: {layout} · {}: {auto_switch}",
                i18n::tr(self.language, Msg::Layout),
                i18n::tr(self.language, Msg::AutoSwitch),
            ),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        if let Some(id) = self.other_layout() {
            self.request_layout(&id);
        }
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{CheckmarkItem, MenuItem, StandardItem, SubMenu};
        let (auto_switch_label, auto_switch_icon) =
            auto_switch_action(self.auto_switch(), self.language);
        vec![
            StandardItem {
                label: "Retype".into(),
                enabled: false,
                icon_name: "preferences-desktop-keyboard".into(),
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: i18n::tr(self.language, Msg::Layout).into(),
                icon_name: "input-keyboard".into(),
                submenu: self
                    .layouts
                    .iter()
                    .map(|(id, label)| {
                        let id = id.clone();
                        CheckmarkItem {
                            label: label.clone(),
                            checked: id == self.layout_id(),
                            activate: Box::new(move |tray: &mut Self| tray.request_layout(&id)),
                            ..Default::default()
                        }
                        .into()
                    })
                    .collect(),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: auto_switch_label.into(),
                icon_name: auto_switch_icon.into(),
                activate: Box::new(|tray: &mut Self| tray.toggle()),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: i18n::tr(self.language, Msg::Sound).into(),
                checked: self.sound.load(Ordering::Relaxed),
                icon_name: "audio-volume-high".into(),
                activate: Box::new(|tray: &mut Self| tray.toggle_sound()),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            SubMenu {
                label: i18n::tr(self.language, Msg::Settings).into(),
                icon_name: "preferences-system".into(),
                submenu: vec![
                    CheckmarkItem {
                        label: i18n::tr(self.language, Msg::AutoSwitch).into(),
                        checked: self.auto_switch.load(Ordering::Relaxed),
                        activate: Box::new(|tray: &mut Self| tray.toggle()),
                        ..Default::default()
                    }
                    .into(),
                    CheckmarkItem {
                        label: i18n::tr(self.language, Msg::Sound).into(),
                        checked: self.sound.load(Ordering::Relaxed),
                        activate: Box::new(|tray: &mut Self| tray.toggle_sound()),
                        ..Default::default()
                    }
                    .into(),
                    CheckmarkItem {
                        label: i18n::tr(self.language, Msg::Autocorrect).into(),
                        checked: self.autocorrect.load(Ordering::Relaxed),
                        activate: Box::new(|tray: &mut Self| tray.toggle_autocorrect()),
                        ..Default::default()
                    }
                    .into(),
                    MenuItem::Separator,
                ],
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: i18n::tr(self.language, Msg::Search).into(),
                icon_name: "edit-find".into(),
                activate: Box::new(|_| spawn_self(&["search"])),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: i18n::tr(self.language, Msg::ConvertClipboard).into(),
                icon_name: "edit-paste".into(),
                activate: Box::new(|_| {
                    let _ = crate::run_clipboard_command(&["convert".to_string()], None);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: i18n::tr(self.language, Msg::ClipboardHistory).into(),
                icon_name: "document-open-recent".into(),
                activate: Box::new(|_| spawn_self(&["history", "view"])),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: i18n::tr(self.language, Msg::Diary).into(),
                icon_name: "accessories-dictionary".into(),
                activate: Box::new(|_| spawn_self(&["diary", "view"])),
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: i18n::tr(self.language, Msg::Autocorrect).into(),
                icon_name: "accessories-character-map".into(),
                submenu: {
                    let snippets = self.snippets();
                    if snippets.is_empty() {
                        vec![StandardItem {
                            label: "\u{2014}".into(),
                            enabled: false,
                            ..Default::default()
                        }
                        .into()]
                    } else {
                        snippets
                            .into_iter()
                            .map(|(trigger, replacement)| {
                                StandardItem {
                                    label: format!("{trigger} => {replacement}"),
                                    activate: Box::new(move |_| {
                                        command(&format!("expand-snippet {trigger}"));
                                    }),
                                    ..Default::default()
                                }
                                .into()
                            })
                            .collect()
                    }
                },
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: i18n::tr(self.language, Msg::Settings).into(),
                icon_name: "preferences-system".into(),
                activate: Box::new(|_| {
                    // The daemon opens the window, so the tray is not blocked.
                    if !retype_startup::instance::send_command("settings") {
                        spawn_self(&["--settings"]);
                    }
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: i18n::tr(self.language, Msg::About).into(),
                icon_name: "help-about".into(),
                activate: Box::new(|tray: &mut Self| show_about(tray.language)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: i18n::tr(self.language, Msg::CheckUpdates).into(),
                icon_name: "system-software-update".into(),
                activate: Box::new(|_| {
                    // The daemon runs the check off the tray thread and
                    // notifies when a newer signed version is available.
                    command("update-check");
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: i18n::tr(self.language, Msg::Quit).into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|_| {
                    // Let the daemon exit cleanly so it releases the grab and
                    // any held key; fall back to a hard exit.
                    if !retype_startup::instance::send_command("quit") {
                        std::process::exit(0);
                    }
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Display label for a layout id.
fn layout_label(layouts: &[(String, String)], id: &str) -> String {
    layouts
        .iter()
        .find(|(known, _)| known == id)
        .map(|(_, label)| label.clone())
        .unwrap_or_else(|| id.to_uppercase())
}

/// The first layout id with another label, else any other id.
fn other_layout(layouts: &[(String, String)], current: &str) -> Option<String> {
    let current_label = layout_label(layouts, current);
    layouts
        .iter()
        .find(|(_, label)| *label != current_label)
        .or_else(|| layouts.iter().find(|(id, _)| id != current))
        .map(|(id, _)| id.clone())
}

/// Spawn the tray service. The handle is kept for the process lifetime so the
/// icon and menu can be refreshed when the active layout changes.
///
/// `layout` is read whenever the tray is updated, so callers can update it
/// without talking to the tray thread directly.
pub fn spawn(
    auto_switch: Arc<AtomicBool>,
    sound: Arc<AtomicBool>,
    autocorrect: Arc<AtomicBool>,
    layout: Arc<Mutex<String>>,
    layouts: Vec<(String, String)>,
    language: UiLanguage,
    config_path: Option<PathBuf>,
) -> Result<(), String> {
    let tray = RetypeTray {
        auto_switch,
        sound,
        autocorrect,
        layout,
        layouts,
        language,
        config_path,
    };
    let handle = tray.spawn().map_err(|error| error.to_string())?;
    let _ = TRAY.set(handle);
    Ok(())
}

/// Ask the tray to re-read its state (layout label, icon and menu).
pub fn refresh() {
    if let Some(handle) = TRAY.get() {
        handle.update(|_| {});
    }
}

/// Start another copy of this binary with the given arguments.
/// Ask the daemon to run a command, reporting when it cannot.
fn command(id: &str) -> bool {
    if retype_startup::instance::send_command(id) {
        return true;
    }
    eprintln!("retype: the daemon did not accept `{id}`");
    false
}

fn spawn_self(args: &[&str]) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let _ = std::process::Command::new(exe)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Show version and build information in a dialog.
fn show_about(language: UiLanguage) {
    let text = i18n::about_text(language);
    let _ = std::process::Command::new("zenity")
        .args(["--info", "--title=Retype", &format!("--text={text}")])
        .spawn();
}

/// Menu action and icon for the current auto-switch state.
fn auto_switch_action(active: bool, language: UiLanguage) -> (&'static str, &'static str) {
    if active {
        (
            i18n::tr(language, Msg::PauseAutoSwitch),
            "media-playback-pause",
        )
    } else {
        (
            i18n::tr(language, Msg::ResumeAutoSwitch),
            "media-playback-start",
        )
    }
}

/// Draw a rounded dark badge with the two-letter layout code in a bitmap font.
///
/// When auto-switch is paused the badge is faded and desaturated so the tray
/// icon reads as inactive while still showing the active layout.
fn render_badge(label: &str, active: bool) -> ksni::Icon {
    let mut pixels = vec![0u8; (ICON_SIZE * ICON_SIZE * 4) as usize];
    let (background, foreground) = if active {
        (BADGE_BACKGROUND, BADGE_FOREGROUND)
    } else {
        (BADGE_BACKGROUND_INACTIVE, BADGE_FOREGROUND_INACTIVE)
    };

    for y in 0..ICON_SIZE {
        for x in 0..ICON_SIZE {
            let alpha = fade_alpha(badge_alpha(x, y), active);
            if alpha > 0 {
                let (red, green, blue) = background;
                put_pixel(&mut pixels, x, y, alpha, red, green, blue);
            }
        }
    }

    let characters: Vec<char> = label.chars().take(2).collect();
    let count = characters.len() as i32;
    let text_width = count * GLYPH_WIDTH * GLYPH_SCALE + (count - 1).max(0) * GLYPH_GAP;
    let text_height = GLYPH_HEIGHT * GLYPH_SCALE;
    let mut origin_x = (ICON_SIZE - text_width) / 2;
    let origin_y = (ICON_SIZE - text_height) / 2;

    for character in characters {
        draw_glyph(
            &mut pixels,
            origin_x,
            origin_y,
            character,
            foreground,
            active,
        );
        origin_x += GLYPH_WIDTH * GLYPH_SCALE + GLYPH_GAP;
    }

    ksni::Icon {
        width: ICON_SIZE,
        height: ICON_SIZE,
        data: pixels,
    }
}

/// Anti-aliased coverage of the rounded-square background at `(x, y)`.
fn badge_alpha(x: i32, y: i32) -> u8 {
    let radius = CORNER_RADIUS as f32;
    let dx = if x < CORNER_RADIUS {
        (CORNER_RADIUS - x) as f32
    } else if x >= ICON_SIZE - CORNER_RADIUS {
        (x - (ICON_SIZE - CORNER_RADIUS - 1)) as f32
    } else {
        0.0
    };
    let dy = if y < CORNER_RADIUS {
        (CORNER_RADIUS - y) as f32
    } else if y >= ICON_SIZE - CORNER_RADIUS {
        (y - (ICON_SIZE - CORNER_RADIUS - 1)) as f32
    } else {
        0.0
    };
    let distance = (dx * dx + dy * dy).sqrt();
    ((radius - distance + 0.5).clamp(0.0, 1.0) * 255.0) as u8
}

fn draw_glyph(
    pixels: &mut [u8],
    origin_x: i32,
    origin_y: i32,
    character: char,
    foreground: (u8, u8, u8),
    active: bool,
) {
    let rows = glyph(character);
    let alpha = fade_alpha(255, active);
    for (row, bits) in rows.iter().enumerate() {
        for column in 0..GLYPH_WIDTH {
            if bits & (1 << (GLYPH_WIDTH - 1 - column)) == 0 {
                continue;
            }
            for scale_y in 0..GLYPH_SCALE {
                for scale_x in 0..GLYPH_SCALE {
                    let x = origin_x + column * GLYPH_SCALE + scale_x;
                    let y = origin_y + row as i32 * GLYPH_SCALE + scale_y;
                    let (red, green, blue) = foreground;
                    put_pixel(pixels, x, y, alpha, red, green, blue);
                }
            }
        }
    }
}

fn fade_alpha(alpha: u8, active: bool) -> u8 {
    if active {
        alpha
    } else {
        (f32::from(alpha) * INACTIVE_ALPHA) as u8
    }
}

fn put_pixel(pixels: &mut [u8], x: i32, y: i32, alpha: u8, red: u8, green: u8, blue: u8) {
    if !(0..ICON_SIZE).contains(&x) || !(0..ICON_SIZE).contains(&y) {
        return;
    }
    let index = ((y * ICON_SIZE + x) * 4) as usize;
    // StatusNotifierItem expects ARGB32 in network byte order.
    pixels[index] = alpha;
    pixels[index + 1] = red;
    pixels[index + 2] = green;
    pixels[index + 3] = blue;
}

/// A minimal 5x7 bitmap font for the characters layout codes can contain.
#[rustfmt::skip]
fn glyph(character: char) -> [u8; 7] {
    match character.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
        '3' => [0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        _ => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b00000, 0b00100],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_layout_that_is_not_active() {
        let tray = RetypeTray {
            auto_switch: Arc::new(AtomicBool::new(true)),
            sound: Arc::new(AtomicBool::new(true)),
            autocorrect: Arc::new(AtomicBool::new(true)),
            layout: Arc::new(Mutex::new("0".into())),
            layouts: vec![("0".into(), "EN".into()), ("1".into(), "RU".into())],
            language: UiLanguage::En,
            config_path: None,
        };
        assert_eq!(tray.other_layout(), Some("1".into()));
        assert_eq!(tray.layout_label(), "EN");
    }

    fn layouts() -> Vec<(String, String)> {
        vec![
            ("0".into(), "EN".into()),
            ("1".into(), "RU".into()),
            ("2".into(), "RU".into()),
        ]
    }

    #[test]
    fn labels_come_from_ids() {
        assert_eq!(layout_label(&layouts(), "1"), "RU");
        // An unknown id still has a label.
        assert_eq!(layout_label(&layouts(), "?"), "?");
    }

    #[test]
    fn the_other_layout_prefers_another_label() {
        // Two Russian layouts share a label but not an id.
        assert_eq!(other_layout(&layouts(), "1").as_deref(), Some("0"));
        assert_eq!(other_layout(&layouts(), "2").as_deref(), Some("0"));
        assert_eq!(other_layout(&layouts(), "0").as_deref(), Some("1"));
        // With one language left, any other id is fine.
        let same = vec![
            ("0".to_string(), "RU".to_string()),
            ("1".to_string(), "RU".to_string()),
        ];
        assert_eq!(other_layout(&same, "0").as_deref(), Some("1"));
        assert_eq!(other_layout(&[], "1"), None);
    }

    #[test]
    fn the_russian_menu_has_no_english_items() {
        use ksni::menu::MenuItem;
        use ksni::Tray;

        fn labels(item: &MenuItem<RetypeTray>, out: &mut Vec<String>) {
            match item {
                MenuItem::Standard(item) => out.push(item.label.clone()),
                MenuItem::Checkmark(item) => out.push(item.label.clone()),
                MenuItem::SubMenu(item) => {
                    out.push(item.label.clone());
                    for child in &item.submenu {
                        labels(child, out);
                    }
                }
                _ => {}
            }
        }

        let tray = RetypeTray {
            auto_switch: Arc::new(AtomicBool::new(true)),
            sound: Arc::new(AtomicBool::new(true)),
            autocorrect: Arc::new(AtomicBool::new(true)),
            layout: Arc::new(Mutex::new("0".into())),
            layouts: vec![("0".into(), "EN".into()), ("1".into(), "RU".into())],
            language: UiLanguage::Ru,
            config_path: None,
        };
        let mut found = Vec::new();
        for item in tray.menu() {
            labels(&item, &mut found);
        }
        let english: Vec<&String> = found
            .iter()
            .filter(|label| {
                [
                    "Convert clipboard",
                    "Clipboard history",
                    "Diary",
                    "Settings",
                    "About Retype",
                    "Quit Retype",
                    "Layout",
                    "Sound",
                    "Auto-switch",
                    "Autocorrection",
                ]
                .contains(&label.as_str())
            })
            .collect();
        assert!(
            english.is_empty(),
            "English items in the Russian menu: {english:?}"
        );
    }

    #[test]
    fn badge_is_argb32() {
        let icon = render_badge("EN", true);
        assert_eq!(icon.width, ICON_SIZE);
        assert_eq!(icon.height, ICON_SIZE);
        assert_eq!(icon.data.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        // Center pixels are the opaque badge, not transparent padding.
        let center = ((ICON_SIZE / 2 * ICON_SIZE + ICON_SIZE / 2) * 4) as usize;
        assert_eq!(icon.data[center], 255);
        // Corners are transparent outside the rounded rectangle.
        assert_eq!(icon.data[0], 0);
    }

    #[test]
    fn paused_badge_is_faded() {
        let active = render_badge("EN", true);
        let paused = render_badge("EN", false);
        let center = ((ICON_SIZE / 2 * ICON_SIZE + ICON_SIZE / 2) * 4) as usize;
        assert_eq!(active.data[center], 255);
        assert!(paused.data[center] > 0);
        assert!(paused.data[center] < active.data[center]);
    }

    #[test]
    fn auto_switch_action_reflects_state() {
        assert_eq!(
            auto_switch_action(true, UiLanguage::En),
            ("Pause auto-switch", "media-playback-pause")
        );
        assert_eq!(
            auto_switch_action(false, UiLanguage::En),
            ("Resume auto-switch", "media-playback-start")
        );
        assert_eq!(
            auto_switch_action(true, UiLanguage::Ru),
            ("Приостановить автопереключение", "media-playback-pause")
        );
    }
}
