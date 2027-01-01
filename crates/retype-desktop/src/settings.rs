//! The desktop settings window.
//!
//! One egui window: a section sidebar on the left, the section's page on the
//! right, and a search field over the setting keys. Changes are kept in memory
//! until the window saves them, so closing without saving keeps the file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use eframe::egui;

use retype_agent::ExclusionKind;
use retype_config::suggestions::Suggestions;
use retype_config::{Config, SnippetEntry, SnippetTrigger, UiLanguage};
use retype_core::prelude::{MatchMode, RuleAction};

use crate::{dialogs, remove_user_data, user_data_paths, BUILD, VERSION};
use retype_sound as sound;

/// Open the settings window, handing it to a running daemon when there is one.
pub fn run_settings(path: Option<&Path>, section: Option<&str>) -> ExitCode {
    #[cfg(unix)]
    if std::env::var_os("RETYPE_SETTINGS_DIRECT").is_none() {
        let command = match section {
            Some(section) => format!("settings {section}"),
            None => "settings".to_string(),
        };
        if retype_startup::instance::send_command(&command) {
            return ExitCode::SUCCESS;
        }
    }
    let section = section
        .map(str::to_string)
        .or_else(|| std::env::var("RETYPE_SETTINGS_SECTION").ok());
    run_settings_window(path, section.as_deref())
}

/// English or Russian text.
pub fn t(language: UiLanguage, en: &'static str, ru: &'static str) -> &'static str {
    match language {
        UiLanguage::En => en,
        UiLanguage::Ru => ru,
    }
}

/// The settings sections, in sidebar order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    General,
    Layouts,
    Rules,
    Exclusions,
    Hotkeys,
    Snippets,
    Suggestions,
    History,
    Sounds,
    Updates,
    Troubleshooting,
    About,
}

impl Section {
    const ALL: [Section; 12] = [
        Section::General,
        Section::Layouts,
        Section::Rules,
        Section::Exclusions,
        Section::Hotkeys,
        Section::Snippets,
        Section::Suggestions,
        Section::History,
        Section::Sounds,
        Section::Updates,
        Section::Troubleshooting,
        Section::About,
    ];

    fn id(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Layouts => "Layouts and input",
            Section::Rules => "Rules",
            Section::Exclusions => "Exclusions",
            Section::Hotkeys => "Hotkeys",
            Section::Snippets => "Snippets",
            Section::Suggestions => "Suggestions",
            Section::History => "Clipboard and diary",
            Section::Sounds => "Sounds and indicator",
            Section::Updates => "Updates",
            Section::Troubleshooting => "Troubleshooting",
            Section::About => "About",
        }
    }

    fn from_id(id: &str) -> Self {
        let id = id.trim();
        Self::ALL
            .into_iter()
            .find(|section| section.id().eq_ignore_ascii_case(id))
            .unwrap_or(Section::General)
    }
}

/// Display label for a settings section id.
pub fn section_label(language: UiLanguage, section: &str) -> String {
    let label = match section {
        "General" => t(language, "General", "Общие"),
        "Layouts and input" => t(language, "Layouts and input", "Раскладки и ввод"),
        "Rules" => t(language, "Rules", "Правила"),
        "Exclusions" => t(language, "Exclusions", "Исключения"),
        "Hotkeys" => t(language, "Hotkeys", "Горячие клавиши"),
        "Snippets" => t(language, "Snippets", "Сниппеты"),
        "Suggestions" => t(language, "Suggestions", "Подсказки"),
        "Clipboard and diary" => t(language, "Clipboard and diary", "Буфер и дневник"),
        "Sounds and indicator" => t(language, "Sounds and indicator", "Звуки и индикатор"),
        "Updates" => t(language, "Updates", "Обновления"),
        "Troubleshooting" => t(language, "Troubleshooting", "Диагностика"),
        "About" => t(language, "About", "О программе"),
        "Search" => t(language, "Search", "Поиск"),
        "Close" => t(language, "Close", "Закрыть"),
        other => return other.to_string(),
    };
    label.to_string()
}

/// Settings that are only meaningful on Linux/X11 or the Wayland daemon.
///
/// The shared window hides these on Windows and macOS instead of showing
/// controls that do nothing there.
pub fn platform_supports_on(key: &str, os: &str) -> bool {
    match os {
        "windows" | "macos" => !matches!(
            key,
            "indicator"
                | "indicator-bright"
                | "indicator-flags"
                | "indicator-x"
                | "indicator-y"
                | "indicator-pinned"
                | "floating-indicator"
                | "unreachable-paste"
                | "injection"
                | "paste-shortcut"
                | "layout-switch"
                | "selection-layout"
        ),
        _ => true,
    }
}

/// Whether a setting is supported on the current platform.
pub fn platform_supports(key: &str) -> bool {
    platform_supports_on(key, std::env::consts::OS)
}

pub fn section_for_key(key: &str) -> &'static str {
    match key {
        k if k.starts_with("layout")
            || k.starts_with("dictionary")
            || k == "injection"
            || k == "paste-shortcut" =>
        {
            "Layouts and input"
        }
        k if k.starts_with("rule") || k == "no-switch" => "Rules",
        k if k.starts_with("exclude") || k == "hard-exclusions" => "Exclusions",
        k if k.starts_with("hotkey") => "Hotkeys",
        k if k.starts_with("snippet") => "Snippets",
        k if k.starts_with("clipboard") || k.starts_with("diary") => "Clipboard and diary",
        k if k.starts_with("sound") || k.starts_with("indicator") => "Sounds and indicator",
        k if k.starts_with("update") => "Updates",
        k if k.starts_with("learn") || k == "suggestions" => "Suggestions",
        _ => "General",
    }
}

/// Settings whose key contains the query, as `(section, key)`.
pub fn matching_settings(query: &str) -> Vec<(String, String)> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut keys: Vec<String> = Config::default()
        .to_text()
        .lines()
        .filter_map(|line| line.split_once('=').map(|(key, _)| key.trim().to_string()))
        .collect();
    keys.extend(
        [
            "rule",
            "no-switch",
            "exclude-exe",
            "exclude-title",
            "exclude-folder",
            "snippet",
        ]
        .map(str::to_string),
    );
    keys.extend(
        retype_config::SoundSettings::EVENTS
            .iter()
            .map(|event| format!("sound-{event}")),
    );
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter(|key| key.contains(&query) && platform_supports(key))
        .map(|key| (section_for_key(&key).to_string(), key))
        .collect()
}

pub fn rule_line(rule: &retype_config::RuleEntry) -> String {
    let mode = match rule.mode {
        MatchMode::Exact => "exact",
        MatchMode::Prefix => "prefix",
        MatchMode::Contains => "contains",
    };
    let action = match rule.action {
        RuleAction::Convert => "convert",
        RuleAction::DoNotConvert => "deny",
    };
    let case = if rule.case_sensitive {
        "sensitive"
    } else {
        "insensitive"
    };
    let state = if rule.enabled { "" } else { " (disabled)" };
    format!(
        "{} => {action}, {mode}, {case}, priority={}{state}",
        rule.pattern, rule.priority
    )
}

pub fn snippet_line(snippet: &SnippetEntry) -> String {
    format!("{} => {}", snippet.trigger, snippet.replacement)
}

fn has_display() -> bool {
    dialogs::has_display()
}

pub fn run_settings_window(path: Option<&Path>, section: Option<&str>) -> ExitCode {
    if !has_display() {
        eprintln!("retype: no graphical display; use `retype config set`");
        return ExitCode::FAILURE;
    }
    let config = match Config::load(path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("retype: {error}");
            return ExitCode::FAILURE;
        }
    };
    let title = t(config.ui_language, "Retype Settings", "Настройки Retype");
    let app = SettingsApp::new(config, path.map(Path::to_path_buf), section);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_app_id("retype")
            .with_inner_size([1040.0, 740.0])
            .with_min_inner_size([820.0, 500.0]),
        centered: true,
        ..Default::default()
    };
    match eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            dialogs::apply_style(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("retype: cannot open the settings window: {error}");
            ExitCode::FAILURE
        }
    }
}

/// One dialog shown on top of the settings window.
#[derive(Clone, Debug)]
enum Modal {
    Info(String),
    Confirm {
        text: String,
        action: Action,
    },
    /// Asked when the window is closed with unsaved changes.
    CloseRequest,
    File(FileDialog),
}

/// What a confirmation does when accepted.
#[derive(Clone, Debug)]
enum Action {
    Cancel,
    Save,
    DiscardAndClose,
    Restart,
    ResetDefaults,
    DeleteData,
}

/// Which update job is running in the background on the Updates page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdateJob {
    Check,
    Download,
}

/// Result of an update job, sent from its worker thread to the UI thread.
#[derive(Clone, Debug)]
enum UpdateUiEvent {
    Check(Result<retype_update::UpdateStatus, String>),
    Download(Result<retype_update::DownloadOutcome, String>),
}

/// What a chosen file is for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum FileTarget {
    Export,
    Import,
    Sound(String),
    /// Write the chosen path into this configuration key.
    Setting(String),
}

#[derive(Clone, Debug)]
struct FileDialog {
    save: bool,
    title: String,
    dir: PathBuf,
    name: String,
    target: FileTarget,
}

impl FileDialog {
    fn new(save: bool, title: String, target: FileTarget, name: &str) -> Self {
        let dir = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            save,
            title,
            dir,
            name: name.to_string(),
            target,
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.join(&self.name)
    }
}

/// Entries of a directory: `(path, name, is_dir)`, directories first.
fn directory_entries(dir: &Path) -> Vec<(PathBuf, String, bool)> {
    let mut entries = Vec::new();
    if let Ok(read) = std::fs::read_dir(dir) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            entries.push((entry.path(), name, is_dir));
        }
    }
    entries.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });
    entries
}

struct SettingsApp {
    config: Config,
    original: Config,
    path: Option<PathBuf>,
    section: Section,
    search: String,
    /// Text being edited, keyed by setting key. Committed on Enter or focus loss.
    edits: BTreeMap<String, String>,
    errors: BTreeMap<String, String>,
    modal: Option<Modal>,
    suggestions: Suggestions,
    system_sounds: Vec<String>,
    layouts: Vec<(String, String)>,
    rule_input: String,
    rule_error: Option<String>,
    exclusion_kind: ExclusionKind,
    exclusion_input: String,
    exclusion_error: Option<String>,
    snippet_input: String,
    snippet_error: Option<String>,
    /// The hotkey action whose chord is being edited.
    editing_hotkey: Option<String>,
    /// Focus the chord editor on the next frame.
    focus_hotkey: bool,
    /// Set once the window may really close.
    allow_close: bool,
    /// Background update check/download worker channel.
    update_tx: std::sync::mpsc::Sender<UpdateUiEvent>,
    update_rx: std::sync::mpsc::Receiver<UpdateUiEvent>,
    update_job: Option<UpdateJob>,
    /// Last completed update job, rendered inline on the Updates page.
    update_event: Option<UpdateUiEvent>,
}

impl SettingsApp {
    fn new(config: Config, path: Option<PathBuf>, section: Option<&str>) -> Self {
        let layouts = retype_config::layouts::load_layouts()
            .0
            .into_iter()
            .map(|layout| (layout.id, layout.name))
            .collect();
        let (update_tx, update_rx) = std::sync::mpsc::channel();
        Self {
            original: config.clone(),
            config,
            path,
            section: section.map(Section::from_id).unwrap_or(Section::General),
            search: String::new(),
            edits: BTreeMap::new(),
            errors: BTreeMap::new(),
            modal: None,
            suggestions: Suggestions::load(),
            system_sounds: sound::system_sounds(),
            layouts,
            rule_input: String::new(),
            rule_error: None,
            exclusion_kind: ExclusionKind::Executable,
            exclusion_input: String::new(),
            exclusion_error: None,
            snippet_input: String::new(),
            snippet_error: None,
            editing_hotkey: None,
            focus_hotkey: false,
            allow_close: false,
            update_tx,
            update_rx,
            update_job: None,
            update_event: None,
        }
    }

    fn dirty(&self) -> bool {
        self.config != self.original
            || self
                .edits
                .iter()
                .any(|(key, value)| self.config.get(key).unwrap_or_default() != *value)
    }

    /// Commit every pending text edit. False when a value is invalid.
    fn commit_all_edits(&mut self) -> bool {
        let mut ok = true;
        let keys: Vec<String> = self.edits.keys().cloned().collect();
        for key in keys {
            let value = self.edits.get(&key).cloned().unwrap_or_default();
            match self.config.set(&key, value.trim()) {
                Ok(()) => {
                    self.errors.remove(&key);
                    self.edits.remove(&key);
                }
                Err(error) => {
                    self.errors.insert(key, error.to_string());
                    ok = false;
                }
            }
        }
        ok
    }

    /// Save the configuration and offer a restart. Returns whether it saved.
    fn save(&mut self, offer_restart: bool) -> bool {
        let language = self.config.ui_language;
        if !self.commit_all_edits() {
            let errors: Vec<String> = self.errors.values().cloned().collect();
            self.modal = Some(Modal::Info(errors.join("\n")));
            return false;
        }
        match self.config.save(self.path.as_deref()) {
            Ok(saved) => {
                println!("saved: {}", saved.display());
                self.original = self.config.clone();
                if offer_restart {
                    if crate::send_daemon_command("reload") {
                        self.modal = Some(Modal::Confirm {
                            text: t(
                                language,
                                "Applied to the running Retype. Restart it for the rest?",
                                "Применено к запущенному Retype. Перезапустить для остального?",
                            )
                            .to_string(),
                            action: Action::Restart,
                        });
                    } else {
                        self.modal = Some(Modal::Confirm {
                            text: t(
                                language,
                                "Restart Retype to apply it now?",
                                "Перезапустить Retype, чтобы применить сейчас?",
                            )
                            .to_string(),
                            action: Action::Restart,
                        });
                    }
                }
                true
            }
            Err(error) => {
                self.modal = Some(Modal::Info(format!(
                    "{}: {error}",
                    t(language, "Cannot save", "Не удалось сохранить")
                )));
                false
            }
        }
    }

    fn request_close(&mut self, ctx: &egui::Context) {
        let _ = self.commit_all_edits();
        if !self.errors.is_empty() {
            let errors: Vec<String> = self.errors.values().cloned().collect();
            self.modal = Some(Modal::Info(errors.join("\n")));
            return;
        }
        if self.config == self.original {
            self.close(ctx);
        } else {
            self.modal = Some(Modal::CloseRequest);
        }
    }

    fn close(&mut self, ctx: &egui::Context) {
        self.allow_close = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn run_action(&mut self, action: Action, ctx: &egui::Context) {
        let language = self.config.ui_language;
        match action {
            Action::Cancel => {}
            Action::Save => {
                self.save(true);
            }
            Action::DiscardAndClose => self.close(ctx),
            Action::Restart => {
                if !crate::send_daemon_command("restart") {
                    eprintln!("retype: restart Retype to apply the settings");
                }
                self.close(ctx);
            }
            Action::ResetDefaults => {
                self.config = Config::default();
            }
            Action::DeleteData => {
                if remove_user_data(&user_data_paths()) {
                    self.config = Config::default();
                    self.modal = Some(Modal::Info(
                        t(
                            language,
                            "Deleted. Settings return to defaults.",
                            "Удалено. Настройки вернулись к умолчаниям.",
                        )
                        .to_string(),
                    ));
                }
            }
        }
    }

    /// Accept a file chosen in the file dialog.
    fn accept_file(&mut self, path: PathBuf, target: FileTarget) {
        let language = self.config.ui_language;
        match target {
            FileTarget::Export => {
                self.modal = Some(match std::fs::write(&path, self.config.to_text()) {
                    Ok(()) => Modal::Info(format!(
                        "{} {}",
                        t(language, "Exported to", "Экспортировано в"),
                        path.display()
                    )),
                    Err(error) => Modal::Info(format!(
                        "{} {}: {error}",
                        t(language, "Cannot write", "Не удалось записать"),
                        path.display()
                    )),
                });
            }
            FileTarget::Import => {
                let result = std::fs::read_to_string(&path)
                    .map_err(|error| error.to_string())
                    .and_then(|text| Config::parse(&text).map_err(|error| error.to_string()));
                self.modal = Some(match result {
                    Ok(imported) => {
                        self.config = imported;
                        Modal::Info(
                            t(
                                language,
                                "Imported. Review the sections, then save.",
                                "Импортировано. Проверь разделы и сохрани.",
                            )
                            .to_string(),
                        )
                    }
                    Err(error) => Modal::Info(format!(
                        "{}: {error}",
                        t(language, "Invalid settings file", "Неверный файл настроек")
                    )),
                });
            }
            FileTarget::Sound(event) => {
                self.modal = Some(if path.is_file() {
                    match self
                        .config
                        .set(&format!("sound-{event}"), &path.display().to_string())
                    {
                        Ok(()) => Modal::Info(format!("{event}: {}", path.display())),
                        Err(error) => Modal::Info(error.to_string()),
                    }
                } else {
                    Modal::Info(format!(
                        "{}: {}",
                        path.display(),
                        t(language, "not a readable file", "не читаемый файл")
                    ))
                });
            }
            FileTarget::Setting(key) => {
                let value = path.display().to_string();
                match self.config.set(&key, &value) {
                    Ok(()) => {
                        self.edits.remove(&key);
                        self.errors.remove(&key);
                    }
                    Err(error) => {
                        self.errors.insert(key, error.to_string());
                    }
                }
            }
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        ui.add_space(6.0);
        ui.heading("Retype");
        ui.add_space(4.0);
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text(t(language, "Search settings", "Поиск настроек"))
                .desired_width(f32::INFINITY),
        );
        ui.separator();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.search.trim().is_empty() {
                    for section in Section::ALL {
                        let label = section_label(language, section.id());
                        if ui
                            .selectable_label(self.section == section, label)
                            .clicked()
                        {
                            self.section = section;
                        }
                    }
                } else {
                    let matches = matching_settings(&self.search);
                    if matches.is_empty() {
                        ui.label(t(language, "No matches", "Нет совпадений"));
                    }
                    for (section, key) in matches {
                        let label = format!("{}: {key}", section_label(language, &section));
                        if ui.selectable_label(false, label).clicked() {
                            self.section = Section::from_id(&section);
                        }
                    }
                }
            });
    }

    fn bottom_bar(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        ui.horizontal(|ui| {
            ui.set_min_height(32.0);
            if self.dirty() {
                ui.label(
                    egui::RichText::new(t(language, "Unsaved changes", "Не сохранено"))
                        .color(ui.visuals().warn_fg_color)
                        .small(),
                );
            }
            dialogs::right_buttons(ui, |ui| {
                if dialogs::primary_button(ui, t(language, "Save", "Сохранить"))
                    .on_hover_text("Ctrl+S")
                    .clicked()
                {
                    self.save(true);
                }
                if dialogs::action_button(ui, t(language, "Close", "Закрыть"))
                    .on_hover_text("Esc")
                    .clicked()
                {
                    self.request_close(ui.ctx());
                }
            });
        });
    }

    fn page_area(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        ui.horizontal(|ui| {
            ui.heading(section_label(language, self.section.id()));
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(4.0);
                match self.section {
                    Section::General => self.page_general(ui),
                    Section::Layouts => self.page_layouts(ui),
                    Section::Rules => self.page_rules(ui),
                    Section::Exclusions => self.page_exclusions(ui),
                    Section::Hotkeys => self.page_hotkeys(ui),
                    Section::Snippets => self.page_snippets(ui),
                    Section::Suggestions => self.page_suggestions(ui),
                    Section::History => self.page_history(ui),
                    Section::Sounds => self.page_sounds(ui),
                    Section::Updates => self.page_updates(ui),
                    Section::Troubleshooting => self.page_troubleshooting(ui),
                    Section::About => self.page_about(ui),
                }
            });
    }

    // Pages -------------------------------------------------------------

    fn page_general(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        ui.label(egui::RichText::new(t(language, "Core behavior", "Основное поведение")).strong());
        for (key, en, ru) in [
            ("auto-switch", "Auto-switch", "Автопереключение"),
            ("autocorrect", "Autocorrection", "Автозамена"),
            (
                "autocorrect-caps",
                "Fix capital letters and Caps Lock",
                "Исправлять заглавные и Caps Lock",
            ),
            (
                "autocorrect-abbreviations",
                "Switch all-caps abbreviations",
                "Переключать аббревиатуры",
            ),
            (
                "autocorrect-nearest",
                "Correct to the nearest known word",
                "Исправлять на ближайшее известное слово",
            ),
            ("sound", "Sound feedback", "Звуковая обратная связь"),
            (
                "learn-suggestions",
                "Learn from repeated undo",
                "Учиться на повторных отменах",
            ),
            ("shift-switch", "Switch with Shift", "Переключать по Shift"),
            (
                "early-switch",
                "Switch before the word ends (experimental)",
                "Переключать до конца слова (экспериментально)",
            ),
            (
                "alt-tap-undo",
                "Alt tap undoes the last switch",
                "Одиночный Alt отменяет переключение",
            ),
            (
                "selection-layout",
                "Follow the selection's language",
                "Следовать языку выделения",
            ),
            (
                "ignore-hotkeys-paused",
                "Ignore hotkeys while paused",
                "Игнорировать горячие клавиши на паузе",
            ),
        ] {
            if !platform_supports(key) {
                continue;
            }
            checkbox(ui, &mut self.config, key, t(language, en, ru));
        }
        ui.separator();
        ui.label(
            egui::RichText::new(t(language, "Interface language", "Язык интерфейса")).strong(),
        );
        let mut selected = self.config.ui_language;
        ui.radio_value(&mut selected, UiLanguage::En, "English");
        ui.radio_value(&mut selected, UiLanguage::Ru, "Русский");
        self.config.ui_language = selected;
    }

    fn page_layouts(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        if platform_supports("injection") {
            radio_group(
                ui,
                &mut self.config,
                "injection",
                t(
                    language,
                    "How a switched word is rewritten",
                    "Как переписывается слово после переключения",
                ),
                &[
                    (
                        "layout-switch",
                        t(
                            language,
                            "Switch the layout and retype",
                            "Переключить раскладку и перепечатать",
                        ),
                    ),
                    (
                        "paste",
                        t(
                            language,
                            "Paste through the clipboard",
                            "Вставить через буфер",
                        ),
                    ),
                ],
            );
            ui.add_space(4.0);
            radio_group(
                ui,
                &mut self.config,
                "layout-switch",
                t(
                    language,
                    "Layout switch shortcut",
                    "Сочетание переключения раскладки",
                ),
                &[
                    ("super-space", "Super+Space"),
                    ("alt-shift", "Alt+Shift"),
                    ("ctrl-alt-k", "Ctrl+Alt+K"),
                ],
            );
            ui.add_space(4.0);
            radio_group(
                ui,
                &mut self.config,
                "paste-shortcut",
                t(
                    language,
                    "Paste shortcut (used by paste injection)",
                    "Сочетание вставки (для режима вставки)",
                ),
                &[
                    ("ctrl-v", "Ctrl+V"),
                    ("ctrl-shift-v", "Ctrl+Shift+V"),
                    ("shift-insert", "Shift+Insert"),
                ],
            );
            ui.separator();
        }
        let layouts = self.layouts.clone();
        combo_row(
            ui,
            &mut self.config,
            "layout-a",
            t(
                language,
                "First layout of the pair",
                "Первая раскладка пары",
            ),
            &layouts,
        );
        combo_row(
            ui,
            &mut self.config,
            "layout-b",
            t(
                language,
                "Second layout of the pair",
                "Вторая раскладка пары",
            ),
            &layouts,
        );
        ui.separator();
        for (key, en, ru, hint) in [
            (
                "dictionary-en",
                "English dictionary (.dic or plain text)",
                "Английский словарь (.dic или текстовый список)",
                "/usr/share/hunspell/en_US.dic",
            ),
            (
                "dictionary-ru",
                "Russian dictionary (.dic or plain text)",
                "Русский словарь (.dic или текстовый список)",
                "/usr/share/hunspell/ru_RU.dic",
            ),
            (
                "translit-en",
                "Extra transliteration table, English to Russian",
                "Доп. таблица транслитерации, английский → русский",
                "",
            ),
            (
                "translit-ru",
                "Extra transliteration table, Russian to English",
                "Доп. таблица транслитерации, русский → английский",
                "",
            ),
        ] {
            self.path_row(ui, key, t(language, en, ru), hint);
        }
    }

    fn page_rules(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        ui.label(
            egui::RichText::new(t(
                language,
                "Rules are checked before detection",
                "Правила проверяются до определения раскладки",
            ))
            .strong(),
        );
        let mut remove = None;
        for (index, rule) in self.config.rules.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(rule_line(rule));
                dialogs::right_buttons(ui, |ui| {
                    if ui.small_button("×").clicked() {
                        remove = Some(index);
                    }
                });
            });
        }
        if let Some(index) = remove {
            self.config.rules.remove(index);
        }
        ui.separator();
        ui.label(t(
            language,
            "Add a rule: pattern => convert|deny, exact|prefix|contains[, sensitive|insensitive][, priority=N]",
            "Добавить правило: шаблон => convert|deny, exact|prefix|contains[, sensitive|insensitive][, priority=N]",
        ));
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 100.0).max(120.0);
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.rule_input)
                    .hint_text("pattern => convert|deny, exact|prefix|contains")
                    .desired_width(width),
            );
            let enter = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let add = ui.button(t(language, "Add", "Добавить")).clicked();
            if (enter || add) && !self.rule_input.trim().is_empty() {
                match self.config.set("rule", self.rule_input.trim()) {
                    Ok(()) => {
                        self.rule_input.clear();
                        self.rule_error = None;
                    }
                    Err(error) => self.rule_error = Some(error.to_string()),
                }
            }
        });
        if let Some(error) = &self.rule_error {
            ui.colored_label(egui::Color32::RED, error);
        }
    }

    fn page_exclusions(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        ui.label(
            egui::RichText::new(t(
                language,
                "Excluded applications and windows",
                "Исключённые приложения и окна",
            ))
            .strong(),
        );
        let mut remove = None;
        for (index, entry) in self.config.exclusions.iter().enumerate() {
            let kind = match entry.kind {
                ExclusionKind::Executable => t(language, "Application", "Приложение"),
                ExclusionKind::Title => t(language, "Window title", "Заголовок окна"),
                ExclusionKind::Folder => t(language, "Folder", "Папка"),
            };
            ui.horizontal(|ui| {
                ui.label(format!("{kind}: {}", entry.pattern));
                dialogs::right_buttons(ui, |ui| {
                    if ui.small_button("×").clicked() {
                        remove = Some(index);
                    }
                });
            });
        }
        if let Some(index) = remove {
            self.config.exclusions.remove(index);
        }
        ui.separator();
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("exclusion-kind")
                .width(150.0)
                .selected_text(match self.exclusion_kind {
                    ExclusionKind::Executable => t(language, "Application", "Приложение"),
                    ExclusionKind::Title => t(language, "Window title", "Заголовок окна"),
                    ExclusionKind::Folder => t(language, "Folder", "Папка"),
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.exclusion_kind,
                        ExclusionKind::Executable,
                        t(language, "Application", "Приложение"),
                    );
                    ui.selectable_value(
                        &mut self.exclusion_kind,
                        ExclusionKind::Title,
                        t(language, "Window title", "Заголовок окна"),
                    );
                    ui.selectable_value(
                        &mut self.exclusion_kind,
                        ExclusionKind::Folder,
                        t(language, "Folder", "Папка"),
                    );
                });
            let width = (ui.available_width() - 100.0).max(120.0);
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.exclusion_input)
                    .hint_text(t(language, "Pattern", "Шаблон"))
                    .desired_width(width),
            );
            let enter = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if enter || ui.button(t(language, "Add", "Добавить")).clicked() {
                let key = match self.exclusion_kind {
                    ExclusionKind::Executable => "exclude-exe",
                    ExclusionKind::Title => "exclude-title",
                    ExclusionKind::Folder => "exclude-folder",
                };
                match self.config.set(key, self.exclusion_input.trim()) {
                    Ok(()) => {
                        self.exclusion_input.clear();
                        self.exclusion_error = None;
                    }
                    Err(error) => self.exclusion_error = Some(error.to_string()),
                }
            }
        });
        if let Some(error) = &self.exclusion_error {
            ui.colored_label(egui::Color32::RED, error);
        }
    }

    fn page_hotkeys(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        ui.label(
            egui::RichText::new(t(
                language,
                "Click a combination to edit it, then press Enter",
                "Нажми на сочетание, чтобы изменить его, затем Enter",
            ))
            .strong(),
        );
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(t(
                    language,
                    "Format: ctrl-alt-k, shift+f9, pause, scrolllock. `none` disables the action.",
                    "Формат: ctrl-alt-k, shift+f9, pause, scrolllock. `none` отключает действие.",
                ))
                .weak(),
            );
            dialogs::right_buttons(ui, |ui| {
                if ui
                    .button(t(language, "Reset hotkeys", "Сбросить сочетания"))
                    .clicked()
                {
                    self.config.hotkeys = retype_config::default_hotkeys();
                    self.edits.retain(|key, _| !key.starts_with("hotkey-"));
                    self.errors.retain(|key, _| !key.starts_with("hotkey-"));
                    self.editing_hotkey = None;
                }
            });
        });
        ui.add_space(4.0);
        let mut start_edit = None;
        egui::Grid::new("hotkeys")
            .num_columns(2)
            .spacing([28.0, 6.0])
            .striped(true)
            .min_col_width(220.0)
            .show(ui, |ui| {
                for group in HOTKEY_GROUPS {
                    let actions: Vec<String> = self
                        .config
                        .hotkeys
                        .iter()
                        .map(|(action, _)| action.clone())
                        .filter(|action| hotkey_group(action) == group)
                        .collect();
                    if actions.is_empty() {
                        continue;
                    }
                    ui.label(
                        egui::RichText::new(group.label(language))
                            .strong()
                            .size(14.0),
                    );
                    ui.end_row();
                    for action in &actions {
                        let label = hotkey_label(action, language)
                            .map_or_else(|| action.clone(), str::to_string);
                        ui.label(label).on_hover_text(action);
                        self.hotkey_row(ui, action, &mut start_edit);
                        ui.end_row();
                    }
                }
            });
        if let Some(action) = start_edit {
            let key = format!("hotkey-{action}");
            if !self.edits.contains_key(&key) {
                let current = self.config.get(&key).unwrap_or_default();
                self.edits.insert(key, current);
            }
            self.editing_hotkey = Some(action);
            self.focus_hotkey = true;
        }
    }

    /// One hotkey row: keycaps (or the editor while the chord is edited).
    fn hotkey_row(&mut self, ui: &mut egui::Ui, action: &str, start_edit: &mut Option<String>) {
        let language = self.config.ui_language;
        let key = format!("hotkey-{action}");
        let current = self.config.get(&key).unwrap_or_else(|| "none".into());

        if self.editing_hotkey.as_deref() == Some(action) {
            let Self {
                config,
                edits,
                errors,
                editing_hotkey,
                focus_hotkey,
                ..
            } = self;
            ui.vertical(|ui| {
                ui.set_max_width(340.0);
                let buffer = edits.entry(key.clone()).or_insert_with(|| current.clone());
                if let Some(chord) = capture_hotkey(ui, buffer) {
                    *buffer = chord;
                }
                let editor_id = egui::Id::unique(("hotkey-editor", action));
                let mut toggle_super = false;
                let response = ui
                    .horizontal(|ui| {
                        let response = ui.add(
                            egui::TextEdit::singleline(buffer)
                                .id(editor_id)
                                .font(egui::TextStyle::Monospace)
                                .hint_text("ctrl-alt-k")
                                .desired_width(220.0),
                        );
                        toggle_super = ui
                            .selectable_label(chord_has_super(buffer), "Super")
                            .on_hover_text(t(
                                language,
                                "Super is not captured on Linux; toggle it here",
                                "Super не ловится автоматически; переключи здесь",
                            ))
                            .clicked();
                        response
                    })
                    .inner;
                if toggle_super {
                    toggle_chord_super(buffer);
                }
                if *focus_hotkey {
                    response.request_focus();
                    // Select the whole chord so typing replaces it.
                    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), editor_id) {
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::select_all_str(buffer)));
                        state.store(ui.ctx(), editor_id);
                    }
                    *focus_hotkey = false;
                }
                let enter = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
                if escape {
                    edits.remove(&key);
                    errors.remove(&key);
                    *editing_hotkey = None;
                } else if (enter || response.lost_focus()) && !toggle_super {
                    let value = buffer.trim().to_string();
                    match config.set(&key, &value) {
                        Ok(()) => {
                            let collision = config
                                .hotkey_collisions()
                                .into_iter()
                                .find(|(_, first, second)| first == action || second == action);
                            if let Some((chord, first, second)) = collision {
                                let _ = config.set(&key, &current);
                                let other = if first == action { second } else { first };
                                let owner = hotkey_label(&other, language)
                                    .map_or_else(|| other.clone(), str::to_string);
                                let chord = chord_parts(&chord).join("+");
                                errors.insert(
                                    key.clone(),
                                    format!(
                                        "{} `{chord}`: {owner}",
                                        t(
                                            language,
                                            "Already used by",
                                            "Уже используется действием"
                                        )
                                    ),
                                );
                            } else {
                                errors.remove(&key);
                                edits.remove(&key);
                                *editing_hotkey = None;
                            }
                        }
                        Err(error) => {
                            errors.insert(key.clone(), error.to_string());
                        }
                    }
                }
                if let Some(error) = errors.get(&key) {
                    ui.add(
                        egui::Label::new(egui::RichText::new(error).color(egui::Color32::RED))
                            .wrap(),
                    );
                }
            });
            return;
        }

        let parts = chord_parts(&current);
        let mut clear = false;
        let response = ui
            .horizontal(|ui| {
                if parts.is_empty() {
                    ui.label(
                        egui::RichText::new(t(language, "Not set", "Не задано"))
                            .weak()
                            .italics(),
                    );
                } else {
                    let last = parts.len() - 1;
                    for (index, part) in parts.iter().enumerate() {
                        keycap(ui, part, index == last);
                    }
                }
                clear = ui
                    .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.small_button("×")
                            .on_hover_text(t(language, "Disable this action", "Отключить действие"))
                            .clicked()
                    })
                    .inner;
            })
            .response
            .interact(egui::Sense::click())
            .on_hover_text(t(language, "Click to change", "Нажми, чтобы изменить"));
        if clear {
            let _ = self.config.set(&key, "none");
            self.errors.remove(&key);
        } else if response.clicked() {
            *start_edit = Some(action.to_string());
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if let Some(error) = self.errors.get(&key) {
            ui.colored_label(egui::Color32::RED, error);
        }
    }

    fn page_snippets(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        ui.label(
            egui::RichText::new(t(language, "Expand snippets with", "Расширять сниппеты по"))
                .strong(),
        );
        let mut trigger = self.config.snippet_trigger;
        ui.horizontal(|ui| {
            ui.radio_value(&mut trigger, SnippetTrigger::Space, "Space");
            ui.radio_value(&mut trigger, SnippetTrigger::Enter, "Enter");
            ui.radio_value(&mut trigger, SnippetTrigger::Tab, "Tab");
            ui.radio_value(
                &mut trigger,
                SnippetTrigger::Hotkey,
                t(language, "Hotkey", "Горячая клавиша"),
            );
        });
        self.config.snippet_trigger = trigger;
        ui.separator();
        let mut remove = None;
        for index in 0..self.config.snippets.len() {
            let line = snippet_line(&self.config.snippets[index]);
            let mut enabled = self.config.snippets[index].enabled;
            ui.horizontal(|ui| {
                if ui.checkbox(&mut enabled, "").changed() {
                    self.config.snippets[index].enabled = enabled;
                }
                ui.label(&line);
                dialogs::right_buttons(ui, |ui| {
                    if ui.small_button("×").clicked() {
                        remove = Some(index);
                    }
                });
            });
        }
        if let Some(index) = remove {
            self.config.snippets.remove(index);
        }
        ui.separator();
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 100.0).max(120.0);
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.snippet_input)
                    .hint_text("trigger => replacement")
                    .desired_width(width),
            );
            let enter = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if enter || ui.button(t(language, "Add", "Добавить")).clicked() {
                match self.config.set("snippet", self.snippet_input.trim()) {
                    Ok(()) => {
                        self.snippet_input.clear();
                        self.snippet_error = None;
                    }
                    Err(error) => self.snippet_error = Some(error.to_string()),
                }
            }
        });
        if let Some(error) = &self.snippet_error {
            ui.colored_label(egui::Color32::RED, error);
        }
    }

    fn page_suggestions(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        ui.label(
            egui::RichText::new(t(
                language,
                "Tokens to keep after repeated undo",
                "Слова после повторных отмен",
            ))
            .strong(),
        );
        if self.suggestions.is_empty() {
            ui.label(t(
                language,
                "No rule suggestions yet. Undo a switch a few times to create one.",
                "Пока нет предложений правил. Отмени переключение несколько раз, чтобы создать.",
            ));
            return;
        }
        let items: Vec<String> = self.suggestions.items().to_vec();
        for item in items {
            ui.horizontal(|ui| {
                ui.label(&item);
                dialogs::right_buttons(ui, |ui| {
                    if ui.button(t(language, "Dismiss", "Отклонить")).clicked() {
                        self.suggestions.remove(&item);
                        let _ = self.suggestions.save();
                    }
                    if ui.button(t(language, "Accept", "Принять")).clicked() {
                        match self.config.set("no-switch", &item) {
                            Ok(()) => {
                                self.suggestions.remove(&item);
                                let _ = self.suggestions.save();
                            }
                            Err(error) => {
                                self.errors.insert("no-switch".into(), error.to_string());
                            }
                        }
                    }
                });
            });
        }
    }

    fn page_history(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        dialogs::right_buttons(ui, |ui| {
            if dialogs::action_button(
                ui,
                t(language, "Open clipboard history", "Открыть историю буфера"),
            )
            .clicked()
            {
                crate::open_history_viewer();
            }
            if dialogs::action_button(ui, t(language, "Open diary viewer", "Открыть дневник"))
                .clicked()
            {
                crate::spawn_self(&["diary", "view"]);
            }
        });
        ui.label(
            egui::RichText::new(t(
                language,
                "Viewers open in their own Retype window. Their settings are below.",
                "Окна просмотра открываются отдельно внутри Retype. Их настройки — ниже.",
            ))
            .small()
            .color(ui.visuals().weak_text_color()),
        );
        ui.separator();
        ui.label(egui::RichText::new(t(language, "Text history", "История текста")).strong());
        for (key, en, ru) in [
            ("clipboard-history", "Clipboard history", "История буфера"),
            (
                "clipboard-persist",
                "Keep the clipboard history on disk",
                "Хранить историю буфера на диске",
            ),
            (
                "clipboard-result",
                "Show the converted clipboard",
                "Показывать результат преобразования",
            ),
            ("diary", "Typing diary", "Дневник набора"),
            (
                "diary-clipboard",
                "Diary also records copied text",
                "Дневник записывает и скопированный текст",
            ),
            (
                "diary-skip-passwords",
                "Skip password-like diary lines",
                "Пропускать строки, похожие на пароль",
            ),
        ] {
            checkbox(ui, &mut self.config, key, t(language, en, ru));
        }
        ui.separator();
        for (key, en, ru, range) in [
            (
                "clipboard-capacity",
                "Clipboard history size",
                "Размер истории буфера",
                1..=1000,
            ),
            (
                "clipboard-max-entry",
                "Largest clipboard entry in bytes",
                "Максимальная запись буфера в байтах",
                1024..=100_000_000,
            ),
            (
                "diary-min-words",
                "Diary: words per line",
                "Дневник: слов в строке",
                1..=100,
            ),
            (
                "diary-retention-days",
                "Diary: retention days (0 keeps everything)",
                "Дневник: срок хранения, дней (0 — хранить всё)",
                0..=3650,
            ),
            (
                "learn-threshold",
                "Undos before a rule suggestion",
                "Отмен до предложения правила",
                1..=100,
            ),
        ] {
            self.number_row(ui, key, t(language, en, ru), range);
        }
    }

    fn page_sounds(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        ui.label(
            egui::RichText::new(t(
                language,
                "Indicator and feedback",
                "Индикатор и обратная связь",
            ))
            .strong(),
        );
        for (key, en, ru) in [
            ("indicator", "Floating indicator", "Плавающий индикатор"),
            (
                "indicator-bright",
                "Bright indicator colors",
                "Яркие цвета индикатора",
            ),
            (
                "indicator-flags",
                "Flag style (RU/EN)",
                "Стиль флагов (RU/EN)",
            ),
            (
                "floating-indicator",
                "Show the floating indicator",
                "Показывать плавающий индикатор",
            ),
            (
                "per-app-layout",
                "Remember the layout per application",
                "Помнить раскладку по приложениям",
            ),
            ("hard-exclusions", "Hard exclusions", "Жёсткие исключения"),
            (
                "unreachable-paste",
                "Paste when the target cannot be reached",
                "Вставлять, когда цель недоступна",
            ),
        ] {
            if !platform_supports(key) {
                continue;
            }
            checkbox(ui, &mut self.config, key, t(language, en, ru));
        }
        ui.separator();
        ui.label(
            egui::RichText::new(t(language, "Sounds per event", "Звуки по событиям")).strong(),
        );
        egui::Grid::new("sound-events")
            .num_columns(3)
            .spacing([16.0, 6.0])
            .show(ui, |ui| {
                for event in retype_config::SoundSettings::EVENTS {
                    let current = self.config.sounds.get(event);
                    ui.label(sound_event_label(event, language));
                    let combo = egui::ComboBox::from_id_salt(format!("sound-{event}"))
                        .width(160.0)
                        .selected_text(sound_choice_label(&current, language))
                        .show_ui(ui, |ui| {
                            for name in ["off", "click", "tick", "chime", "pop", "beep"] {
                                if ui.selectable_label(current == name, name).clicked() {
                                    let _ = self.config.set(&format!("sound-{event}"), name);
                                }
                            }
                            for name in &self.system_sounds {
                                let value = format!("system:{name}");
                                let label = format!("{} {name}", t(language, "system", "система"));
                                if ui.selectable_label(current == value, label).clicked() {
                                    let _ = self.config.set(&format!("sound-{event}"), &value);
                                }
                            }
                            if ui
                                .selectable_label(
                                    current.starts_with('/'),
                                    t(language, "Sound file…", "Звуковой файл…"),
                                )
                                .clicked()
                            {
                                self.modal = Some(Modal::File(FileDialog::new(
                                    false,
                                    t(language, "Choose a sound file", "Выберите звуковой файл")
                                        .to_string(),
                                    FileTarget::Sound(event.to_string()),
                                    "",
                                )));
                            }
                        });
                    combo.response.on_hover_text(&current);
                    if ui.small_button(t(language, "Play", "Играть")).clicked() {
                        sound::preview(&current);
                    }
                    ui.end_row();
                }
            });
    }

    /// Collect finished update jobs from the worker thread.
    fn poll_update_job(&mut self) {
        let mut latest = None;
        while let Ok(event) = self.update_rx.try_recv() {
            latest = Some(event);
        }
        if let Some(event) = latest {
            self.update_job = None;
            self.update_event = Some(event);
        }
    }

    /// Check the manifest in a background thread, using the current (possibly
    /// unsaved) form values so the toggle and URL/key edits apply immediately.
    fn start_update_check(&mut self) {
        if self.update_job.is_some() {
            return;
        }
        let config = self.config.clone();
        let tx = self.update_tx.clone();
        self.update_event = None;
        self.update_job = Some(UpdateJob::Check);
        let spawned = std::thread::Builder::new()
            .name("retype-settings-update-check".into())
            .spawn(move || {
                let result = retype_update::check_for_update(&config, VERSION);
                let _ = tx.send(UpdateUiEvent::Check(result));
            });
        if spawned.is_err() {
            self.update_job = None;
            self.update_event = Some(UpdateUiEvent::Check(Err(
                "cannot start the update check thread".to_string(),
            )));
        }
    }

    /// Download and verify the package in a background thread. Never installs.
    fn start_update_download(&mut self) {
        if self.update_job.is_some() {
            return;
        }
        let config = self.config.clone();
        let tx = self.update_tx.clone();
        self.update_event = None;
        self.update_job = Some(UpdateJob::Download);
        let spawned = std::thread::Builder::new()
            .name("retype-settings-update-download".into())
            .spawn(move || {
                let result = retype_update::check_and_download(&config, VERSION, None);
                let _ = tx.send(UpdateUiEvent::Download(result));
            });
        if spawned.is_err() {
            self.update_job = None;
            self.update_event = Some(UpdateUiEvent::Download(Err(
                "cannot start the download thread".to_string(),
            )));
        }
    }

    /// Render the result of the latest check/download job.
    fn show_update_event(&mut self, ui: &mut egui::Ui, language: UiLanguage) {
        let Some(event) = self.update_event.clone() else {
            return;
        };
        ui.add_space(6.0);
        match event {
            UpdateUiEvent::Check(Ok(retype_update::UpdateStatus::Disabled))
            | UpdateUiEvent::Download(Ok(retype_update::DownloadOutcome::Disabled)) => {
                ui.label(
                    egui::RichText::new(t(
                        language,
                        "Update checks are off, so no network request was made. Turn on \
                         “Check for updates” above (and save for the tray/daemon), then try again.",
                        "Проверка обновлений выключена, поэтому запросов к сети не было. Включи \
                         «Проверять обновления» выше (и сохрани для трея/демона), затем повтори.",
                    ))
                    .color(ui.visuals().warn_fg_color),
                );
            }
            UpdateUiEvent::Check(Ok(retype_update::UpdateStatus::UpToDate))
            | UpdateUiEvent::Download(Ok(retype_update::DownloadOutcome::UpToDate)) => {
                ui.label(
                    egui::RichText::new(t(
                        language,
                        "Retype is up to date.",
                        "Установлена последняя версия Retype.",
                    ))
                    .strong(),
                );
            }
            UpdateUiEvent::Check(Ok(retype_update::UpdateStatus::Available(manifest))) => {
                ui.label(
                    egui::RichText::new(format!(
                        "{} {}",
                        t(language, "Update available:", "Доступно обновление:"),
                        manifest.version
                    ))
                    .strong(),
                );
                ui.label(manifest.url);
                ui.label(t(
                    language,
                    "Press “Download and verify” to fetch the package and check its \
                     SHA-256 against the signed manifest. Nothing is installed automatically.",
                    "Нажми «Скачать и проверить», чтобы загрузить пакет и сверить SHA-256 с \
                     подписанным манифестом. Автоматической установки нет.",
                ));
            }
            UpdateUiEvent::Download(Ok(retype_update::DownloadOutcome::Downloaded {
                version,
                path,
            })) => {
                ui.label(
                    egui::RichText::new(format!(
                        "{} {version}",
                        t(
                            language,
                            "Downloaded and verified (SHA-256 OK):",
                            "Скачано и проверено (SHA-256 совпал):"
                        )
                    ))
                    .strong(),
                );
                ui.label(path.display().to_string());
                ui.horizontal(|ui| {
                    if ui
                        .button(t(language, "Open folder", "Открыть папку"))
                        .clicked()
                    {
                        retype_update::reveal_in_file_manager(&path);
                    }
                });
                ui.label(t(
                    language,
                    "Install the package manually with your package manager or OS installer.",
                    "Установи пакет вручную менеджером пакетов или штатным установщиком.",
                ));
            }
            UpdateUiEvent::Check(Err(error)) => {
                ui.label(
                    egui::RichText::new(format!(
                        "{} {error}",
                        t(
                            language,
                            "Update check failed:",
                            "Ошибка проверки обновлений:"
                        )
                    ))
                    .color(ui.visuals().error_fg_color),
                );
            }
            UpdateUiEvent::Download(Err(error)) => {
                ui.label(
                    egui::RichText::new(format!(
                        "{} {error}",
                        t(
                            language,
                            "Download or verification failed:",
                            "Ошибка скачивания или проверки:"
                        )
                    ))
                    .color(ui.visuals().error_fg_color),
                );
            }
        }
    }

    fn page_updates(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        checkbox(
            ui,
            &mut self.config,
            "update-check",
            t(
                language,
                "Check for updates (off = no network)",
                "Проверять обновления (выкл = без сети)",
            ),
        );
        self.path_row(
            ui,
            "update-url",
            t(language, "Manifest URL or path", "URL или путь к манифесту"),
            "",
        );
        self.entry_row(
            ui,
            "update-key",
            t(
                language,
                "Ed25519 public key (hex)",
                "Публичный ключ Ed25519 (hex)",
            ),
            "",
        );
        ui.separator();
        ui.label(format!("Retype {VERSION} (build {BUILD})"));
        ui.add_space(6.0);

        let busy = self.update_job;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    busy.is_none(),
                    egui::Button::new(t(language, "Check now", "Проверить сейчас")),
                )
                .clicked()
            {
                self.start_update_check();
            }
            if ui
                .add_enabled(
                    busy.is_none(),
                    egui::Button::new(t(language, "Download and verify", "Скачать и проверить")),
                )
                .clicked()
            {
                self.start_update_download();
            }
            if let Some(job) = busy {
                ui.spinner();
                ui.label(match job {
                    UpdateJob::Check => t(language, "Checking…", "Проверка…"),
                    UpdateJob::Download => t(
                        language,
                        "Downloading and verifying SHA-256…",
                        "Скачивание и проверка SHA-256…",
                    ),
                });
            }
        });
        self.show_update_event(ui, language);

        ui.add_space(8.0);
        ui.label(t(
            language,
            "Updates are never installed automatically. The CLI offers the same steps:\n  \
             retype update check\n  retype update download [directory]\n  \
             retype update verify <manifest> <file>\n\
             Then install the downloaded package manually.",
            "Обновления никогда не устанавливаются автоматически. В CLI есть те же шаги:\n  \
             retype update check\n  retype update download [каталог]\n  \
             retype update verify <манифест> <файл>\n\
             Затем установи скачанный пакет вручную.",
        ));
    }

    fn page_troubleshooting(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        let location = self
            .path
            .as_deref()
            .map(|path| path.display().to_string())
            .or_else(|| retype_config::default_path().map(|path| path.display().to_string()))
            .unwrap_or_else(|| "unknown".into());
        ui.label(format!("Retype {VERSION} (build {BUILD})"));
        ui.label(format!(
            "{}: {location}",
            t(language, "Settings file", "Файл настроек")
        ));
        ui.separator();
        dialogs::right_buttons(ui, |ui| {
            if ui
                .button(t(language, "Export settings…", "Экспорт настроек…"))
                .clicked()
            {
                self.modal = Some(Modal::File(FileDialog::new(
                    true,
                    t(
                        language,
                        "Export settings to",
                        "Куда экспортировать настройки",
                    )
                    .to_string(),
                    FileTarget::Export,
                    "retype-settings.conf",
                )));
            }
            if ui
                .button(t(language, "Import settings…", "Импорт настроек…"))
                .clicked()
            {
                self.modal = Some(Modal::File(FileDialog::new(
                    false,
                    t(
                        language,
                        "Import settings from",
                        "Откуда импортировать настройки",
                    )
                    .to_string(),
                    FileTarget::Import,
                    "",
                )));
            }
            if ui
                .button(t(language, "Reset to defaults", "Сбросить к умолчаниям"))
                .clicked()
            {
                self.modal = Some(Modal::Confirm {
                    text: t(
                        language,
                        "Reset every setting to its default?",
                        "Сбросить все настройки к значениям по умолчанию?",
                    )
                    .to_string(),
                    action: Action::ResetDefaults,
                });
            }
            if ui
                .button(t(
                    language,
                    "Delete all local data",
                    "Удалить все локальные данные",
                ))
                .clicked()
            {
                self.modal = Some(Modal::Confirm {
                    text: t(
                        language,
                        "Delete settings, clipboard history, and diary?",
                        "Удалить настройки, историю буфера и дневник?",
                    )
                    .to_string(),
                    action: Action::DeleteData,
                });
            }
        });
        #[cfg(target_os = "macos")]
        self.page_macos_permissions(ui, language);
    }

    #[cfg(target_os = "macos")]
    fn page_macos_permissions(&self, ui: &mut egui::Ui, language: UiLanguage) {
        use retype_macos::MacosPlatform;

        let platform = MacosPlatform::new();
        let accessibility = platform.accessibility_trusted();
        let input_monitoring = platform.input_monitoring_granted();
        let post_events = platform.post_event_access();
        let status = |granted: bool| {
            if granted {
                t(language, "Granted", "Разрешено")
            } else {
                t(language, "Not granted", "Не разрешено")
            }
        };

        ui.separator();
        ui.label(
            egui::RichText::new(t(language, "macOS permissions", "Разрешения macOS")).strong(),
        );
        ui.label(format!(
            "{}: {}",
            t(language, "Accessibility", "Универсальный доступ"),
            status(accessibility)
        ));
        ui.label(format!(
            "{}: {}",
            t(language, "Input Monitoring", "Мониторинг ввода"),
            status(input_monitoring)
        ));
        ui.label(format!(
            "{}: {}",
            t(
                language,
                "Post keyboard events",
                "Отправка событий клавиатуры"
            ),
            status(post_events)
        ));
        if accessibility && input_monitoring && post_events {
            ui.label(t(
                language,
                "macOS permissions are granted.",
                "Разрешения macOS выданы.",
            ));
            return;
        }
        ui.colored_label(
            ui.visuals().warn_fg_color,
            t(
                language,
                "Grant the missing permissions in System Settings → Privacy & Security, then restart Retype.",
                "Выдайте недостающие разрешения в System Settings → Privacy & Security и перезапустите Retype.",
            ),
        );
        ui.horizontal(|ui| {
            if ui
                .button(t(
                    language,
                    "Open Accessibility settings",
                    "Открыть Универсальный доступ",
                ))
                .clicked()
            {
                let _ = std::process::Command::new("open")
                    .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
                    .spawn();
            }
            if ui
                .button(t(
                    language,
                    "Open Input Monitoring settings",
                    "Открыть Мониторинг ввода",
                ))
                .clicked()
            {
                let _ = std::process::Command::new("open")
                    .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent")
                    .spawn();
            }
        });
    }

    fn page_about(&mut self, ui: &mut egui::Ui) {
        let language = self.config.ui_language;
        ui.label(crate::i18n::about_text(language));
        ui.separator();
        ui.label(t(
            language,
            "Retype is a keyboard layout switcher inspired by Punto Switcher.",
            "Retype — переключатель раскладки клавиатуры, вдохновлённый Punto Switcher.",
        ));
    }

    // Shared rows -------------------------------------------------------

    /// A text setting. Returns whether a value was committed this frame.
    fn entry_row(&mut self, ui: &mut egui::Ui, key: &str, label: &str, hint: &str) -> bool {
        self.entry_row_with(ui, key, label, hint, false)
    }

    /// A text setting holding a path, with a button to pick a file.
    fn path_row(&mut self, ui: &mut egui::Ui, key: &str, label: &str, hint: &str) -> bool {
        self.entry_row_with(ui, key, label, hint, true)
    }

    fn entry_row_with(
        &mut self,
        ui: &mut egui::Ui,
        key: &str,
        label: &str,
        hint: &str,
        browse: bool,
    ) -> bool {
        let language = self.config.ui_language;
        let mut commit_value = None;
        let mut browse_requested = false;
        {
            let Self {
                config,
                edits,
                errors,
                ..
            } = self;
            let buffer = edits
                .entry(key.to_string())
                .or_insert_with(|| config.get(key).unwrap_or_default());
            ui.horizontal(|ui| {
                let spacing = ui.spacing().item_spacing.x;
                let avail = ui.available_width();
                let column_width = FIELD_WIDTH.min((avail - 160.0).max(120.0));
                let label_width = (avail - column_width - spacing).max(80.0);
                let row_h = ui.spacing().interact_size.y;
                if !label.is_empty() {
                    row_label(ui, label, label_width);
                }
                let button_width = 40.0;
                let field_width = if browse {
                    (column_width - button_width - spacing).max(80.0)
                } else {
                    column_width
                };
                let response = ui.add_sized(
                    egui::vec2(field_width, row_h),
                    egui::TextEdit::singleline(buffer).hint_text(hint),
                );
                if browse
                    && ui
                        .add_sized(egui::vec2(button_width, row_h), egui::Button::new("…"))
                        .on_hover_text(t(language, "Choose a file", "Выбрать файл"))
                        .clicked()
                {
                    browse_requested = true;
                }
                if (response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    || response.lost_focus()
                {
                    commit_value = Some(buffer.clone());
                }
            });
            if let Some(error) = errors.get(key) {
                ui.colored_label(egui::Color32::RED, error);
            }
        }
        if browse_requested {
            let current = self.config.get(key).unwrap_or_default();
            self.modal = Some(Modal::File(FileDialog::new(
                false,
                t(language, "Choose a file", "Выбрать файл").to_string(),
                FileTarget::Setting(key.to_string()),
                current.rsplit('/').next().unwrap_or(&current),
            )));
        }
        let Some(value) = commit_value else {
            return false;
        };
        match self.config.set(key, value.trim()) {
            Ok(()) => {
                self.errors.remove(key);
                self.edits.remove(key);
                true
            }
            Err(error) => {
                self.errors.insert(key.to_string(), error.to_string());
                false
            }
        }
    }

    /// A numeric setting edited with a drag value instead of free text.
    fn number_row(
        &mut self,
        ui: &mut egui::Ui,
        key: &str,
        label: &str,
        range: std::ops::RangeInclusive<u64>,
    ) {
        let value = self
            .config
            .get(key)
            .and_then(|text| text.parse::<u64>().ok())
            .unwrap_or(*range.start());
        let mut edited = value;
        ui.horizontal(|ui| {
            let spacing = ui.spacing().item_spacing.x;
            let avail = ui.available_width();
            let column_width = FIELD_WIDTH.min((avail - 160.0).max(120.0));
            let label_width = (avail - column_width - spacing).max(80.0);
            row_label(ui, label, label_width);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(column_width);
                ui.add_sized(
                    egui::vec2(96.0, ui.spacing().interact_size.y),
                    egui::DragValue::new(&mut edited).range(range).speed(1.0),
                );
            });
        });
        if edited != value {
            let _ = self.config.set(key, &edited.to_string());
        }
    }

    // Dialogs -----------------------------------------------------------

    fn show_modal(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.modal.clone() else {
            return;
        };
        match modal {
            Modal::Info(text) => {
                let mut close = false;
                egui::Modal::new(egui::Id::unique("info")).show(ctx, |ui| {
                    ui.set_width(420.0);
                    ui.add(egui::Label::new(&text).wrap());
                    ui.add_space(12.0);
                    dialogs::right_buttons(ui, |ui| {
                        if dialogs::primary_button(ui, "OK").clicked() {
                            close = true;
                        }
                    });
                });
                if close {
                    self.modal = None;
                }
            }
            Modal::Confirm { text, action } => {
                let language = self.config.ui_language;
                let mut chosen = None;
                egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
                    ui.set_width(460.0);
                    ui.add(egui::Label::new(&text).wrap());
                    ui.add_space(12.0);
                    dialogs::right_buttons(ui, |ui| {
                        if dialogs::primary_button(ui, t(language, "Yes", "Да")).clicked() {
                            chosen = Some(action.clone());
                        }
                        if dialogs::action_button(ui, t(language, "No", "Нет")).clicked() {
                            chosen = Some(Action::Cancel);
                        }
                    });
                });
                if let Some(action) = chosen {
                    self.modal = None;
                    self.run_action(action, ctx);
                }
            }
            Modal::CloseRequest => {
                let language = self.config.ui_language;
                let mut chosen = None;
                egui::Modal::new(egui::Id::unique("close")).show(ctx, |ui| {
                    ui.set_width(460.0);
                    ui.add(
                        egui::Label::new(t(
                            language,
                            "Save the changes before closing?",
                            "Сохранить изменения перед закрытием?",
                        ))
                        .wrap(),
                    );
                    ui.add_space(12.0);
                    dialogs::right_buttons(ui, |ui| {
                        if dialogs::primary_button(ui, t(language, "Save", "Сохранить")).clicked()
                        {
                            chosen = Some(Action::Save);
                        }
                        if dialogs::action_button(ui, t(language, "Discard", "Не сохранять"))
                            .clicked()
                        {
                            chosen = Some(Action::DiscardAndClose);
                        }
                        if dialogs::action_button(ui, t(language, "Cancel", "Отмена")).clicked()
                        {
                            chosen = Some(Action::Cancel);
                        }
                    });
                });
                if let Some(action) = chosen {
                    self.modal = None;
                    match action {
                        Action::Save => {
                            if self.save(false) {
                                self.close(ctx);
                            }
                        }
                        other => self.run_action(other, ctx),
                    }
                }
            }
            Modal::File(dialog) => self.show_file_dialog(ctx, dialog),
        }
    }

    fn show_file_dialog(&mut self, ctx: &egui::Context, mut dialog: FileDialog) {
        let language = self.config.ui_language;
        let mut accept = None;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("file")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.heading(&dialog.title);
            ui.horizontal(|ui| {
                if ui.button("..").clicked() {
                    if let Some(parent) = dialog.dir.parent() {
                        dialog.dir = parent.to_path_buf();
                    }
                }
                ui.label(dialog.dir.display().to_string());
            });
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    for (path, name, is_dir) in directory_entries(&dialog.dir) {
                        let label = if is_dir { format!("{name}/") } else { name };
                        if ui.selectable_label(false, label).clicked() {
                            if is_dir {
                                dialog.dir = path;
                            } else {
                                dialog.name = path
                                    .file_name()
                                    .map(|name| name.to_string_lossy().into_owned())
                                    .unwrap_or_default();
                            }
                        }
                    }
                });
            ui.horizontal(|ui| {
                ui.label(t(language, "File", "Файл"));
                ui.add(egui::TextEdit::singleline(&mut dialog.name).desired_width(f32::INFINITY));
            });
            ui.add_space(8.0);
            dialogs::right_buttons(ui, |ui| {
                let primary_label = if dialog.save {
                    t(language, "Save", "Сохранить")
                } else {
                    t(language, "Choose", "Выбрать")
                };
                if dialogs::primary_button(ui, primary_label).clicked() {
                    accept = Some(dialog.path());
                }
                if dialogs::action_button(ui, t(language, "Cancel", "Отмена")).clicked() {
                    cancel = true;
                }
            });
        });
        if let Some(path) = accept {
            self.modal = None;
            self.accept_file(path, dialog.target);
        } else if cancel {
            self.modal = None;
        }
    }
}

impl eframe::App for SettingsApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_update_job();
        if self.update_job.is_some() {
            // Background threads cannot wake egui themselves; poll periodically.
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        if ctx.input(|input| input.viewport().close_requested()) && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.request_close(&ctx);
        }
        if self.modal.is_none() {
            let save = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S));
            if save {
                self.save(true);
            }
            // Esc closes the window, unless a field or the hotkey editor owns it.
            let escape = self.editing_hotkey.is_none()
                && ctx.memory(|memory| memory.focused().is_none())
                && ctx.input(|i| i.key_pressed(egui::Key::Escape));
            if escape {
                self.request_close(&ctx);
            }
        }
        let panel_bg = ui.visuals().panel_fill;
        egui::Panel::left("sections")
            .resizable(false)
            .exact_size(224.0)
            .frame(
                egui::Frame::new()
                    .fill(panel_bg)
                    .inner_margin(egui::Margin::symmetric(12, 12)),
            )
            .show(ui, |ui| self.sidebar(ui));
        egui::Panel::bottom("actions")
            .frame(
                egui::Frame::new()
                    .fill(panel_bg)
                    .inner_margin(egui::Margin::symmetric(20, 10)),
            )
            .show(ui, |ui| self.bottom_bar(ui));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(panel_bg)
                    .inner_margin(egui::Margin::symmetric(20, 14)),
            )
            .show(ui, |ui| self.page_area(ui));
        self.show_modal(&ctx);
    }
}

// Widget helpers --------------------------------------------------------

/// The hotkey groups on the Hotkeys page, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HotkeyGroup {
    General,
    Conversion,
    Selection,
    Clipboard,
    Diary,
    Search,
    Other,
}

const HOTKEY_GROUPS: [HotkeyGroup; 7] = [
    HotkeyGroup::General,
    HotkeyGroup::Conversion,
    HotkeyGroup::Selection,
    HotkeyGroup::Clipboard,
    HotkeyGroup::Diary,
    HotkeyGroup::Search,
    HotkeyGroup::Other,
];

impl HotkeyGroup {
    fn label(self, language: UiLanguage) -> &'static str {
        match self {
            Self::General => t(language, "General", "Общие"),
            Self::Conversion => t(language, "Text conversion", "Преобразование текста"),
            Self::Selection => t(language, "Selected text", "Выделенный текст"),
            Self::Clipboard => t(language, "Clipboard", "Буфер обмена"),
            Self::Diary => t(language, "Diary", "Дневник"),
            Self::Search => t(language, "Search", "Поиск"),
            Self::Other => t(language, "Other", "Прочее"),
        }
    }
}

fn hotkey_group(action: &str) -> HotkeyGroup {
    match action {
        "toggle-auto-switch" | "undo-conversion" | "open-settings" => HotkeyGroup::General,
        "convert-last-word" | "expand-snippet" => HotkeyGroup::Conversion,
        "convert-selection" | "transliterate-selection" | "case-selection" | "number-selection" => {
            HotkeyGroup::Selection
        }
        "paste-plain" | "convert-clipboard" | "clipboard-history" => HotkeyGroup::Clipboard,
        "open-diary" | "save-selection" => HotkeyGroup::Diary,
        "search-selection" | "open-search" => HotkeyGroup::Search,
        _ => HotkeyGroup::Other,
    }
}

/// Human-readable name of a hotkey action, if it is a known one.
fn hotkey_label(action: &str, language: UiLanguage) -> Option<&'static str> {
    Some(match action {
        "toggle-auto-switch" => t(
            language,
            "Turn auto-switch on or off",
            "Включить или выключить автопереключение",
        ),
        "undo-conversion" => t(
            language,
            "Undo the last switch",
            "Отменить последнее переключение",
        ),
        "open-settings" => t(language, "Open settings", "Открыть настройки"),
        "convert-last-word" => t(
            language,
            "Reconvert the last word",
            "Переконвертировать последнее слово",
        ),
        "expand-snippet" => t(language, "Expand a snippet", "Развернуть сниппет"),
        "convert-selection" => t(
            language,
            "Switch the layout of the selection",
            "Сменить раскладку выделенного текста",
        ),
        "transliterate-selection" => t(
            language,
            "Transliterate the selection",
            "Транслитерировать выделенный текст",
        ),
        "case-selection" => t(
            language,
            "Change the case of the selection",
            "Сменить регистр выделенного текста",
        ),
        "number-selection" => t(
            language,
            "Convert a number to text",
            "Преобразовать число в текст",
        ),
        "paste-plain" => t(
            language,
            "Paste as plain text",
            "Вставить текст без форматирования",
        ),
        "convert-clipboard" => t(
            language,
            "Switch the clipboard layout",
            "Сменить раскладку в буфере обмена",
        ),
        "clipboard-history" => t(
            language,
            "Show clipboard history",
            "Показать историю буфера обмена",
        ),
        "open-diary" => t(language, "Open the diary", "Открыть дневник"),
        "save-selection" => t(
            language,
            "Save the selection to the diary",
            "Сохранить выделенное в дневник",
        ),
        "search-selection" => t(
            language,
            "Search for the selection",
            "Найти выделенный текст",
        ),
        "open-search" => t(language, "Open the search window", "Открыть окно поиска"),
        _ => return None,
    })
}

/// `ctrl-alt-super-k` as `["Ctrl", "Alt", "Super", "K"]`; empty when unset.
fn chord_parts(chord: &str) -> Vec<String> {
    if chord.trim().is_empty() || chord.trim().eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    chord
        .split(['+', '-'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => "Ctrl".to_string(),
            "alt" | "option" => "Alt".to_string(),
            "shift" => "Shift".to_string(),
            "super" | "meta" | "win" | "cmd" | "command" => "Super".to_string(),
            "pause" | "break" => "Pause".to_string(),
            "scrolllock" | "scroll" => "Scroll Lock".to_string(),
            other => other.to_uppercase(),
        })
        .collect()
}

/// Whether a chord part names the Super/Windows/Command modifier.
fn is_super_part(part: &str) -> bool {
    matches!(
        part.to_ascii_lowercase().as_str(),
        "super" | "meta" | "win" | "cmd" | "command"
    )
}

fn chord_has_super(chord: &str) -> bool {
    chord.split(['+', '-']).any(is_super_part)
}

/// Add or remove Super from a chord, keeping the other parts in order.
fn toggle_chord_super(chord: &mut String) {
    let unset = chord.trim().is_empty() || chord.trim().eq_ignore_ascii_case("none");
    let mut parts: Vec<String> = if unset {
        Vec::new()
    } else {
        chord
            .split(['+', '-'])
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect()
    };
    let had = parts.iter().any(|part| is_super_part(part));
    parts.retain(|part| !is_super_part(part));
    if !had {
        let at = parts.len().saturating_sub(1);
        parts.insert(at, "super".to_string());
    }
    *chord = if parts.is_empty() {
        "none".to_string()
    } else {
        parts.join("-")
    };
}

/// The key part of an egui key, spelled the way the config expects it.
fn hotkey_key_name(key: egui::Key) -> Option<String> {
    let name = key.name();
    if name.len() == 1 && name.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Some(name.to_ascii_lowercase());
    }
    if let Some(number) = name.strip_prefix('F') {
        if number
            .parse::<u8>()
            .is_ok_and(|number| (1..=24).contains(&number))
        {
            return Some(format!("f{number}"));
        }
    }
    match name {
        "Pause" => Some("pause".to_string()),
        "ScrollLock" => Some("scrolllock".to_string()),
        _ => None,
    }
}

/// Turn the next pressed key combination into a chord, if it is one.
///
/// Bare letters are left to the text editor; Super is not reported by egui on
/// Linux, so an existing Super is kept and can be toggled separately.
fn capture_hotkey(ui: &mut egui::Ui, chord: &str) -> Option<String> {
    let keep_super = chord_has_super(chord);
    ui.input_mut(|input| {
        let mut captured = None;
        input.events.retain(|event| {
            let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if matches!(
                key,
                egui::Key::Enter
                    | egui::Key::Escape
                    | egui::Key::Tab
                    | egui::Key::Backspace
                    | egui::Key::Delete
            ) {
                return true;
            }
            let Some(name) = hotkey_key_name(*key) else {
                return true;
            };
            if modifiers.is_none() && name != "pause" && !name.starts_with('f') {
                return true;
            }
            let mut parts = Vec::new();
            if modifiers.ctrl {
                parts.push("ctrl".to_string());
            }
            if modifiers.alt {
                parts.push("alt".to_string());
            }
            if modifiers.shift {
                parts.push("shift".to_string());
            }
            if keep_super {
                parts.push("super".to_string());
            }
            parts.push(name);
            captured = Some(parts.join("-"));
            false
        });
        captured
    })
}

/// A keycap-style badge for one part of a chord.
fn keycap(ui: &mut egui::Ui, text: &str, primary: bool) {
    let (fill, stroke) = {
        let visuals = ui.visuals();
        if primary {
            (visuals.selection.bg_fill, visuals.selection.stroke)
        } else {
            (
                visuals.widgets.inactive.bg_fill,
                visuals.widgets.inactive.bg_stroke,
            )
        }
    };
    egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).monospace().strong().size(11.0));
        });
}

/// Human-readable name of a sound event id.
fn sound_event_label(event: &str, language: UiLanguage) -> String {
    let label = match event {
        "switch" => t(language, "Layout switch", "Переключение раскладки"),
        "cancelled" => t(language, "Cancelled switch", "Отменённое переключение"),
        "to-ru" => t(language, "Switched to Russian", "Переключение на русский"),
        "to-en" => t(
            language,
            "Switched to English",
            "Переключение на английский",
        ),
        "typo" => t(language, "Corrected typo", "Исправленная опечатка"),
        "selection" => t(language, "Selection converted", "Преобразование выделения"),
        "keypress" => t(language, "Key press", "Нажатие клавиши"),
        other => return other.to_string(),
    };
    label.to_string()
}

/// Short form of a chosen sound, for the combo box button.
fn sound_choice_label(value: &str, language: UiLanguage) -> String {
    if let Some(name) = value.strip_prefix("system:") {
        return format!("{} {name}", t(language, "system", "система"));
    }
    if value.contains('/') {
        return std::path::Path::new(value)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| value.to_string());
    }
    value.to_string()
}

fn checkbox(ui: &mut egui::Ui, config: &mut Config, key: &str, label: &str) {
    let mut value = config.get(key).as_deref() == Some("true");
    if ui.checkbox(&mut value, label).changed() {
        let _ = config.set(key, if value { "true" } else { "false" });
    }
}

fn radio_group(
    ui: &mut egui::Ui,
    config: &mut Config,
    key: &str,
    label: &str,
    items: &[(&str, &str)],
) {
    ui.label(egui::RichText::new(label).strong());
    let current = config.get(key).unwrap_or_default();
    for (value, text) in items {
        if ui.radio(current == *value, *text).clicked() {
            let _ = config.set(key, value);
        }
    }
}

/// Preferred width of an input field, so rows on one page line up.
const FIELD_WIDTH: f32 = 280.0;

/// Reserve a fixed-width column for a row label, so fields line up and long
/// labels wrap instead of widening the column.
fn row_label(ui: &mut egui::Ui, label: &str, width: f32) {
    let row_h = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(
        egui::vec2(width, row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(width);
            ui.add(egui::Label::new(label).wrap().halign(egui::Align::Min));
        },
    );
}

fn combo_row(
    ui: &mut egui::Ui,
    config: &mut Config,
    key: &str,
    label: &str,
    items: &[(String, String)],
) {
    let current = config.get(key).unwrap_or_default();
    let selected = items
        .iter()
        .find(|(id, _)| *id == current)
        .map(|(id, name)| shorten(&format!("{id}: {name}"), 30))
        .unwrap_or_else(|| shorten(&current, 30));
    ui.horizontal(|ui| {
        let spacing = ui.spacing().item_spacing.x;
        let avail = ui.available_width();
        let combo_width = FIELD_WIDTH.min((avail - 160.0).max(120.0));
        let label_width = (avail - combo_width - spacing).max(80.0);
        row_label(ui, label, label_width);
        egui::ComboBox::from_id_salt(format!("combo-{key}"))
            .width(combo_width)
            .selected_text(selected)
            .show_ui(ui, |ui| {
                for (id, name) in items {
                    if ui
                        .selectable_label(current == *id, format!("{id}: {name}"))
                        .clicked()
                    {
                        let _ = config.set(key, id);
                    }
                }
            });
    });
}

/// Shorten a display string to `max` characters.
fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut short: String = text.chars().take(max.saturating_sub(1)).collect();
    short.push('…');
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_only_settings_are_hidden_on_windows_and_macos() {
        for key in [
            "indicator",
            "floating-indicator",
            "injection",
            "paste-shortcut",
            "layout-switch",
            "unreachable-paste",
            "selection-layout",
        ] {
            assert!(!platform_supports_on(key, "windows"), "{key}");
            assert!(!platform_supports_on(key, "macos"), "{key}");
            assert!(platform_supports_on(key, "linux"), "{key}");
        }
        assert!(platform_supports_on("auto-switch", "windows"));
        assert!(platform_supports_on("hotkey-toggle-auto-switch", "macos"));
        assert!(platform_supports_on("clipboard-history", "windows"));
    }

    #[test]
    fn section_ids_round_trip() {
        for section in Section::ALL {
            assert_eq!(Section::from_id(section.id()), section);
        }
        // The CLI and the tray pass lower-case ids.
        assert_eq!(Section::from_id("about"), Section::About);
        assert_eq!(Section::from_id("unknown"), Section::General);
    }

    #[test]
    fn settings_pages_start_without_unsaved_changes() {
        for section in Section::ALL {
            let mut app = SettingsApp::new(Config::default(), None, Some(section.id()));
            let ctx = egui::Context::default();
            let _frame = eframe::Frame::_new_kittest();
            for _ in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1040.0, 740.0),
                    )),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    egui::Panel::left("sections")
                        .exact_size(224.0)
                        .show(ui, |ui| app.sidebar(ui));
                    egui::Panel::bottom("actions").show(ui, |ui| app.bottom_bar(ui));
                    egui::CentralPanel::default().show(ui, |ui| app.page_area(ui));
                });
                out.textures_delta.clear();
            }
            assert!(
                !app.dirty(),
                "section {} must not start dirty (edits={:?}, config changed={})",
                section.id(),
                app.edits.len(),
                app.config != app.original
            );
        }
    }

    #[test]
    fn pending_edits_commit_before_saving() {
        let mut app = SettingsApp::new(Config::default(), None, None);
        app.edits.insert("auto-switch".into(), "false".into());
        assert!(app.commit_all_edits());
        assert!(!app.config.auto_switch);
        assert!(app.edits.is_empty());
        // An invalid value stays in the editor with its error.
        app.edits.insert("clipboard-capacity".into(), "many".into());
        assert!(!app.commit_all_edits());
        assert!(app.errors.contains_key("clipboard-capacity"));
        assert!(app.edits.contains_key("clipboard-capacity"));
    }

    #[test]
    fn chords_render_as_keycaps() {
        assert_eq!(
            chord_parts("ctrl-alt-super-k"),
            ["Ctrl", "Alt", "Super", "K"]
        );
        assert_eq!(chord_parts("shift+pause"), ["Shift", "Pause"]);
        assert_eq!(chord_parts("f9"), ["F9"]);
        assert!(chord_parts("none").is_empty());
        assert!(chord_parts("").is_empty());
    }

    #[test]
    fn every_default_hotkey_has_a_label_and_a_group() {
        for (action, _) in retype_config::default_hotkeys() {
            assert!(hotkey_label(&action, UiLanguage::En).is_some(), "{action}");
            assert!(hotkey_label(&action, UiLanguage::Ru).is_some(), "{action}");
            assert_ne!(hotkey_group(&action), HotkeyGroup::Other, "{action}");
        }
    }

    #[test]
    fn every_sound_event_has_a_label() {
        for event in retype_config::SoundSettings::EVENTS {
            assert_ne!(sound_event_label(event, UiLanguage::En), *event, "{event}");
            assert_ne!(sound_event_label(event, UiLanguage::Ru), *event, "{event}");
        }
    }

    #[test]
    fn long_values_are_shortened() {
        assert_eq!(shorten("abc", 5), "abc");
        assert_eq!(shorten("abcdef", 5), "abcd…");
    }

    #[test]
    fn super_toggles_in_a_chord() {
        let mut chord = "ctrl-alt-k".to_string();
        toggle_chord_super(&mut chord);
        assert_eq!(chord, "ctrl-alt-super-k");
        assert!(chord_has_super(&chord));
        toggle_chord_super(&mut chord);
        assert_eq!(chord, "ctrl-alt-k");
        let mut unset = "none".to_string();
        toggle_chord_super(&mut unset);
        assert_eq!(unset, "super");
    }

    #[test]
    fn egui_keys_map_to_config_names() {
        assert_eq!(hotkey_key_name(egui::Key::K).as_deref(), Some("k"));
        assert_eq!(hotkey_key_name(egui::Key::F9).as_deref(), Some("f9"));
        assert_eq!(hotkey_key_name(egui::Key::Pause).as_deref(), Some("pause"));
        assert_eq!(hotkey_key_name(egui::Key::Enter), None);
        assert_eq!(hotkey_key_name(egui::Key::ArrowLeft), None);
    }

    #[test]
    fn sound_choices_are_shown_short() {
        assert_eq!(sound_choice_label("off", UiLanguage::En), "off");
        assert_eq!(
            sound_choice_label("system:bell", UiLanguage::En),
            "system bell"
        );
        assert_eq!(
            sound_choice_label("/usr/share/sounds/a.wav", UiLanguage::En),
            "a.wav"
        );
    }
}
