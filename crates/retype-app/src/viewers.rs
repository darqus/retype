//! Built-in egui windows for clipboard history, diary, search and simple dialogs.
//!
//! Nothing here spawns an external dialog tool: every window, modal, file
//! picker and password prompt is rendered by Retype itself.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use eframe::egui;

use retype_agent::clipboard::{transform, ClipboardTool};
use retype_config::{Config, UiLanguage};
use retype_core::diary::{Diary, DiaryRecord};
use retype_core::history::ClipboardHistory;
use retype_linux::clipboard::SystemClipboard;
use retype_platform::Clipboard as _;

use crate::dialogs::{
    action_button, apply_style, card, has_display, primary_button, right_buttons,
};
use crate::t;
use crate::text_history::{
    date_filter_matches, diary_export, history_password, preview, save_diary, save_history,
    set_diary_password, set_history_password, stamp, text_matches, valid_period, write_export,
    DIARY_UNREADABLE, HISTORY_UNREADABLE,
};

fn child_language() -> UiLanguage {
    match std::env::var("RETYPE_UI_LANG").as_deref() {
        Ok("ru") => UiLanguage::Ru,
        Ok("en") => UiLanguage::En,
        _ => Config::load(None).unwrap_or_default().ui_language,
    }
}

/// Internal child process entry: show text read from stdin in an egui window.
pub(crate) fn run_ui_text_child(args: &[String]) -> ExitCode {
    use std::io::Read as _;
    let mut text = String::new();
    if std::io::stdin().read_to_string(&mut text).is_err() {
        return ExitCode::FAILURE;
    }
    let language = child_language();
    let heading = args
        .first()
        .cloned()
        .unwrap_or_else(|| t(language, "Result", "Результат").to_string());
    run_text_result(heading, text, language)
}

/// Internal child process entry: yes/no egui dialog; exit 0 means Yes.
pub(crate) fn run_ui_confirm_child() -> bool {
    use std::io::Read as _;
    let mut prompt = String::new();
    if std::io::stdin().read_to_string(&mut prompt).is_err() {
        return false;
    }
    run_confirm_window(prompt, child_language())
}

fn run_native<A: eframe::App + 'static>(
    title: &str,
    size: [f32; 2],
    min_size: [f32; 2],
    app: A,
) -> ExitCode {
    if !has_display() {
        eprintln!("retype: no graphical display for {title}");
        return ExitCode::FAILURE;
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_app_id("retype")
            .with_inner_size(size)
            .with_min_inner_size(min_size),
        ..Default::default()
    };
    match eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            apply_style(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("retype: cannot open {title} window: {error}");
            ExitCode::FAILURE
        }
    }
}

fn close_requested(ctx: &egui::Context, modal_open: bool) -> bool {
    let esc = !modal_open && ctx.input(|i| i.key_pressed(egui::Key::Escape));
    if esc {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    esc
}

fn plain_page<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) {
    let fill = ui.visuals().panel_fill;
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(fill)
                .inner_margin(egui::Margin::symmetric(20, 16)),
        )
        .show(ui, add);
}

fn empty_card(
    ui: &mut egui::Ui,
    title: &str,
    body: &str,
    primary_label: &str,
    secondary_label: Option<&str>,
) -> (bool, bool) {
    let mut primary = false;
    let mut secondary = false;
    let panel_bg = ui.visuals().panel_fill;
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(panel_bg)
                .inner_margin(egui::Margin::symmetric(16, 12)),
        )
        .show(ui, |ui| {
            ui.add_space(64.0);
            ui.vertical_centered(|ui| {
                egui::Frame::new()
                    .fill(ui.visuals().faint_bg_color)
                    .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                    .corner_radius(10.0)
                    .inner_margin(egui::Margin::same(22))
                    .show(ui, |ui| {
                        ui.set_width(480.0);
                        ui.heading(title);
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(body).color(ui.visuals().weak_text_color()),
                            )
                            .wrap(),
                        );
                        ui.add_space(14.0);
                        right_buttons(ui, |ui| {
                            if primary_button(ui, primary_label).clicked() {
                                primary = true;
                            }
                            if let Some(label) = secondary_label {
                                if action_button(ui, label).clicked() {
                                    secondary = true;
                                }
                            }
                        });
                    });
            });
        });
    (primary, secondary)
}

fn reload_history_into(app: &mut HistoryApp) {
    match read_history_unlocked(&app.config, history_password().as_deref()) {
        Ok(history) => {
            app.history = history;
            app.load_error = None;
            app.refresh_filter();
        }
        Err(error) => app.load_error = Some(error),
    }
}

fn status_line(ui: &mut egui::Ui, status: &Option<(String, bool)>) {
    if let Some((text, is_error)) = status {
        let color = if *is_error {
            ui.visuals().error_fg_color
        } else {
            egui::Color32::from_rgb(120, 200, 140)
        };
        ui.label(egui::RichText::new(text).color(color));
    }
}

fn copy_text(entry: &str) -> Result<(), String> {
    SystemClipboard::open()
        .and_then(|mut clipboard| clipboard.set_text(entry))
        .map_err(|error| error.to_string())
}

fn read_file(path: Option<PathBuf>) -> Result<Option<String>, String> {
    let Some(path) = path else {
        return Ok(None);
    };
    match fs::read_to_string(&path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

fn read_diary_unlocked(password: Option<&str>) -> Result<Diary, String> {
    let Some(raw) = read_file(crate::text_history::diary_path())? else {
        return Ok(Diary::default());
    };
    let plain = if crate::secure_text::is_encrypted(&raw, crate::secure_text::DIARY_MAGIC) {
        let password = password.ok_or_else(|| "diary is locked".to_string())?;
        crate::secure_text::decrypt(password, crate::secure_text::DIARY_MAGIC, &raw)
            .map_err(|_| "wrong password or damaged file".to_string())?
    } else {
        raw
    };
    Diary::from_text(&plain).map_err(|error| error.to_string())
}

fn diary_needs_password() -> bool {
    read_file(crate::text_history::diary_path())
        .ok()
        .flatten()
        .is_some_and(|raw| crate::secure_text::is_encrypted(&raw, crate::secure_text::DIARY_MAGIC))
        && history_or_diary_password_missing(true)
}

fn history_or_diary_password_missing(diary: bool) -> bool {
    if diary {
        crate::text_history::diary_password().is_none()
    } else {
        history_password().is_none()
    }
}

fn read_history_unlocked(
    config: &Config,
    password: Option<&str>,
) -> Result<ClipboardHistory, String> {
    let empty = || ClipboardHistory::new(config.clipboard_capacity, config.clipboard_max_entry);
    let Some(raw) = read_file(crate::text_history::history_path())? else {
        return Ok(empty());
    };
    let plain = if crate::secure_text::is_encrypted(&raw, crate::secure_text::HISTORY_MAGIC) {
        let password = password.ok_or_else(|| "history is locked".to_string())?;
        crate::secure_text::decrypt(password, crate::secure_text::HISTORY_MAGIC, &raw)
            .map_err(|_| "wrong password or damaged file".to_string())?
    } else {
        raw
    };
    ClipboardHistory::from_text(
        &plain,
        config.clipboard_capacity,
        config.clipboard_max_entry,
    )
    .map_err(|error| error.to_string())
}

fn history_needs_password() -> bool {
    read_file(crate::text_history::history_path())
        .ok()
        .flatten()
        .is_some_and(|raw| {
            crate::secure_text::is_encrypted(&raw, crate::secure_text::HISTORY_MAGIC)
        })
        && history_password().is_none()
}

enum GateAction {
    None,
    Unlock,
    Cancel,
}

fn show_password_gate(
    ui: &mut egui::Ui,
    language: UiLanguage,
    what: &str,
    password: &mut String,
    error: &Option<String>,
) -> GateAction {
    let mut action = GateAction::None;
    plain_page(ui, |ui| {
        ui.add_space(56.0);
        ui.vertical_centered(|ui| {
            egui::Frame::new()
                .fill(ui.visuals().faint_bg_color)
                .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                .corner_radius(10.0)
                .inner_margin(egui::Margin::same(20))
                .show(ui, |ui| {
                    ui.set_width(400.0);
                    ui.vertical_centered(|ui| {
                        ui.heading(what);
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(t(
                                language,
                                "This file is encrypted. Enter the password to open it.",
                                "Файл зашифрован. Введите пароль, чтобы открыть его.",
                            ))
                            .color(ui.visuals().weak_text_color()),
                        );
                    });
                    ui.add_space(10.0);
                    let field = ui.add(
                        egui::TextEdit::singleline(password)
                            .password(true)
                            .return_key(None)
                            .desired_width(f32::INFINITY)
                            .hint_text(t(language, "Password", "Пароль")),
                    );
                    field.request_focus();
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.add_space(6.0);
                    if let Some(message) = error {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(message).color(ui.visuals().error_fg_color),
                            )
                            .wrap(),
                        );
                        ui.add_space(6.0);
                    }
                    right_buttons(ui, |ui| {
                        if primary_button(ui, t(language, "Unlock", "Открыть")).clicked() || enter
                        {
                            action = GateAction::Unlock;
                        }
                        if action_button(ui, t(language, "Cancel", "Отмена")).clicked() {
                            action = GateAction::Cancel;
                        }
                    });
                });
        });
    });
    action
}

// Clipboard history ---------------------------------------------------------

struct HistoryApp {
    config: Config,
    history: ClipboardHistory,
    load_error: Option<String>,
    locked: bool,
    password: String,
    password_error: Option<String>,
    query: String,
    selected: Option<usize>,
    filtered: Vec<usize>,
    status: Option<(String, bool)>,
    confirm_clear: bool,
}

pub(crate) fn run_history_viewer(path: Option<&Path>) -> ExitCode {
    let config = Config::load(path).unwrap_or_default();
    let language = config.ui_language;
    let app = HistoryApp::new(config);
    run_native(
        t(language, "Clipboard history", "История буфера"),
        [1040.0, 680.0],
        [760.0, 480.0],
        app,
    )
}

impl HistoryApp {
    fn new(config: Config) -> Self {
        let locked = history_needs_password();
        let loaded = if locked {
            Err(String::new())
        } else {
            read_history_unlocked(&config, history_password().as_deref())
        };
        let (history, load_error) = match loaded {
            Ok(history) => (history, None),
            Err(_) if locked => (
                ClipboardHistory::new(config.clipboard_capacity, config.clipboard_max_entry),
                None,
            ),
            Err(error) => (
                ClipboardHistory::new(config.clipboard_capacity, config.clipboard_max_entry),
                Some(error),
            ),
        };
        let mut app = Self {
            config,
            history,
            load_error,
            locked,
            password: String::new(),
            password_error: None,
            query: String::new(),
            selected: None,
            filtered: Vec::new(),
            status: None,
            confirm_clear: false,
        };
        app.refresh_filter();
        app
    }

    fn refresh_filter(&mut self) {
        self.filtered = (0..self.history.len())
            .filter(|index| {
                self.history
                    .get(*index)
                    .is_some_and(|text| text_matches(text, &self.query))
            })
            .collect();
        if self
            .selected
            .is_none_or(|sel| !self.filtered.contains(&sel))
        {
            self.selected = self.filtered.first().copied();
        }
    }

    fn selected_text(&self) -> Option<String> {
        self.selected
            .and_then(|index| self.history.get(index))
            .map(str::to_string)
    }

    fn try_unlock(&mut self) {
        match read_history_unlocked(&self.config, Some(&self.password)) {
            Ok(history) => {
                set_history_password(self.password.clone());
                self.password.clear();
                HISTORY_UNREADABLE.store(false, std::sync::atomic::Ordering::Relaxed);
                self.history = history;
                self.locked = false;
                self.password_error = None;
                self.refresh_filter();
            }
            Err(_) => {
                self.password_error = Some(
                    t(
                        self.config.ui_language,
                        "Wrong password or unreadable history file.",
                        "Неверный пароль или повреждён файл истории.",
                    )
                    .to_string(),
                );
            }
        }
    }

    fn do_copy(&mut self) {
        let Some(text) = self.selected_text() else {
            return;
        };
        self.status = Some(match copy_text(&text) {
            Ok(()) => (
                t(
                    self.config.ui_language,
                    "Copied to clipboard",
                    "Скопировано в буфер",
                )
                .to_string(),
                false,
            ),
            Err(error) => (
                format!(
                    "{}: {error}",
                    t(
                        self.config.ui_language,
                        "Cannot copy",
                        "Не удалось скопировать"
                    )
                ),
                true,
            ),
        });
    }

    fn do_transform(&mut self, tool: ClipboardTool) {
        let Some(text) = self.selected_text() else {
            return;
        };
        let language = self.config.ui_language;
        match transform(tool, &text, None) {
            Ok(converted) => {
                let mut updated = self.history.clone();
                updated.push(&converted);
                match save_history(&updated) {
                    Ok(()) => {
                        self.history = updated;
                        self.selected = Some(0);
                        self.refresh_filter();
                        self.status = Some((
                            t(
                                language,
                                "Converted and saved to history",
                                "Преобразовано и сохранено в истории",
                            )
                            .to_string(),
                            false,
                        ));
                    }
                    Err(error) => {
                        self.status = Some((
                            format!(
                                "{}: {error}",
                                t(
                                    language,
                                    "Cannot save history",
                                    "Не удалось сохранить историю"
                                )
                            ),
                            true,
                        ));
                    }
                }
            }
            Err(error) => {
                self.status = Some((
                    format!(
                        "{}: {error}",
                        t(language, "Cannot convert", "Не удалось преобразовать")
                    ),
                    true,
                ));
            }
        }
    }

    fn save_to_diary(&mut self) {
        let Some(text) = self.selected_text() else {
            return;
        };
        let language = self.config.ui_language;
        let mut diary = match read_diary_unlocked(crate::text_history::diary_password().as_deref())
        {
            Ok(diary) => diary,
            Err(_) => {
                self.status = Some((
                    t(
                        language,
                        "Open the diary viewer first to unlock the diary.",
                        "Сначала откройте окно дневника и введите его пароль.",
                    )
                    .to_string(),
                    true,
                ));
                return;
            }
        };
        diary.set_enabled(true);
        diary.set_min_words(self.config.diary_min_words);
        diary.set_skip_passwords(self.config.diary_skip_passwords);
        if !diary.record(
            crate::text_history::now_secs(),
            Some("clipboard"),
            None,
            &text,
        ) {
            self.status = Some((
                t(
                    language,
                    "Not saved: too short or looks like a password.",
                    "Не сохранено: слишком коротко или похоже на пароль.",
                )
                .to_string(),
                true,
            ));
            return;
        }
        self.status = Some(match save_diary(&diary) {
            Ok(()) => (
                t(language, "Saved to diary", "Сохранено в дневник").to_string(),
                false,
            ),
            Err(error) => (
                format!(
                    "{}: {error}",
                    t(
                        language,
                        "Cannot save diary",
                        "Не удалось сохранить дневник"
                    )
                ),
                true,
            ),
        });
    }

    fn clear_all(&mut self) {
        let mut cleared = self.history.clone();
        cleared.clear();
        match save_history(&cleared) {
            Ok(()) => {
                self.history = cleared;
                self.selected = None;
                self.status = None;
                self.refresh_filter();
            }
            Err(error) => {
                self.status = Some((
                    format!(
                        "{}: {error}",
                        t(
                            self.config.ui_language,
                            "Cannot clear history",
                            "Не удалось очистить историю"
                        )
                    ),
                    true,
                ));
            }
        }
    }

    fn show_clear_modal(&mut self, ctx: &egui::Context) {
        if !self.confirm_clear {
            return;
        }
        let language = self.config.ui_language;
        let mut close = false;
        egui::Modal::new(egui::Id::unique("history-clear")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading(t(
                language,
                "Clear clipboard history?",
                "Очистить историю буфера?",
            ));
            ui.add_space(4.0);
            ui.label(t(
                language,
                "All saved entries will be removed. This cannot be undone.",
                "Все сохранённые записи будут удалены. Это действие нельзя отменить.",
            ));
            ui.add_space(14.0);
            right_buttons(ui, |ui| {
                if primary_button(ui, t(language, "Clear all", "Очистить всё")).clicked()
                {
                    self.clear_all();
                    close = true;
                }
                if action_button(ui, t(language, "Cancel", "Отмена")).clicked() {
                    close = true;
                }
            });
        });
        if close {
            self.confirm_clear = false;
        }
    }
}

impl eframe::App for HistoryApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let language = self.config.ui_language;
        if self.locked {
            match show_password_gate(
                ui,
                language,
                t(
                    language,
                    "Unlock clipboard history",
                    "Пароль истории буфера",
                ),
                &mut self.password,
                &self.password_error,
            ) {
                GateAction::None => {}
                GateAction::Unlock => self.try_unlock(),
                GateAction::Cancel => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
            close_requested(&ctx, false);
            return;
        }

        let panel_bg = ui.visuals().panel_fill;
        let toolbar_frame = egui::Frame::new()
            .fill(panel_bg)
            .inner_margin(egui::Margin::symmetric(16, 10));
        egui::Panel::top("history-toolbar")
            .frame(toolbar_frame)
            .show(ui, |ui| {
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.heading(t(language, "Clipboard history", "История буфера"));
                    ui.label(
                        egui::RichText::new(format!("({})", self.history.len()))
                            .color(ui.visuals().weak_text_color()),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label(t(language, "Filter:", "Фильтр:"));
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .hint_text(t(language, "Filter entries...", "Фильтр записей..."))
                            .desired_width((ui.available_width() - 340.0).max(120.0)),
                    );
                    if field.changed() {
                        self.refresh_filter();
                    }
                    if action_button(ui, t(language, "Refresh", "Обновить")).clicked() {
                        reload_history_into(self);
                    }
                    ui.add_enabled_ui(!self.history.is_empty(), |ui| {
                        if action_button(ui, t(language, "Clear all", "Очистить всё")).clicked()
                        {
                            self.confirm_clear = true;
                        }
                    });
                    if action_button(ui, t(language, "Settings", "Настройки")).clicked() {
                        crate::daemon::open_settings_window(Some("Clipboard and diary"));
                    }
                });
                if let Some(error) = &self.load_error {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}: {error}",
                            t(
                                language,
                                "History could not be loaded (not overwritten)",
                                "История не загружена (файл не перезаписывается)"
                            )
                        ))
                        .color(ui.visuals().error_fg_color),
                    );
                }
                ui.add_space(4.0);
            });

        if self.filtered.is_empty() {
            let (title, body, primary_label, secondary_label) = if self.history.is_empty() {
                if !self.config.clipboard_history {
                    (
                        t(language, "Clipboard history is off", "История буфера выключена"),
                        t(
                            language,
                            "Retype is not recording clipboard entries. Enable history in Settings to start keeping copied text here.",
                            "Retype сейчас не запоминает скопированный текст. Включите историю в настройках, и скопированные строки будут появляться здесь.",
                        ),
                        t(language, "Open history settings", "Открыть настройки истории"),
                        Some(t(language, "Refresh", "Обновить")),
                    )
                } else {
                    (
                        t(language, "Clipboard history is empty", "История буфера пуста"),
                        t(
                            language,
                            "History is enabled, but nothing has been copied yet. Copy any text and click Refresh.",
                            "История включена, но скопированного текста пока не было. Скопируйте что-нибудь и нажмите «Обновить».",
                        ),
                        t(language, "Refresh", "Обновить"),
                        Some(t(language, "Open settings", "Открыть настройки")),
                    )
                }
            } else {
                (
                    t(language, "Nothing found", "Ничего не найдено"),
                    t(
                        language,
                        "No entries match the current filter. Try another word or reset the filter.",
                        "Под текущий фильтр записи не подходят. Попробуйте другое слово или сбросьте фильтр.",
                    ),
                    t(language, "Clear filter", "Сбросить фильтр"),
                    None,
                )
            };
            let (primary, secondary) = empty_card(ui, title, body, primary_label, secondary_label);
            if primary {
                if self.history.is_empty() {
                    if !self.config.clipboard_history {
                        crate::daemon::open_settings_window(Some("Clipboard and diary"));
                    } else {
                        reload_history_into(self);
                    }
                } else {
                    self.query.clear();
                    self.refresh_filter();
                }
            }
            if secondary {
                if self.history.is_empty() && !self.config.clipboard_history {
                    reload_history_into(self);
                } else {
                    crate::daemon::open_settings_window(Some("Clipboard and diary"));
                }
            }
        } else {
            egui::Panel::left("history-list")
                .resizable(false)
                .exact_size(370.0)
                .frame(
                    egui::Frame::new()
                        .fill(panel_bg)
                        .inner_margin(egui::Margin::symmetric(14, 10)),
                )
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {}",
                            t(language, "Entries:", "Записей:"),
                            self.filtered.len()
                        ))
                        .small()
                        .color(ui.visuals().weak_text_color()),
                    );
                    ui.separator();
                    let count = self.filtered.len();
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show_rows(ui, 32.0, count, |ui, rows| {
                            for row in rows {
                                let index = self.filtered[row];
                                let preview_text =
                                    self.history.get(index).map(preview).unwrap_or_default();
                                let label = format!("{}. {}", index + 1, preview_text);
                                if ui
                                    .add(
                                        egui::Button::selectable(
                                            self.selected == Some(index),
                                            label,
                                        )
                                        .truncate(),
                                    )
                                    .clicked()
                                {
                                    self.selected = Some(index);
                                }
                            }
                        });
                });
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(panel_bg)
                        .inner_margin(egui::Margin::symmetric(16, 12)),
                )
                .show(ui, |ui| {
                    let Some(text) = self.selected_text() else {
                        ui.vertical_centered(|ui| {
                            ui.add_space(100.0);
                            ui.label(
                                egui::RichText::new(t(
                                    language,
                                    "Select an entry on the left to see its full text and actions.",
                                    "Выберите запись слева, чтобы увидеть текст и действия с ней.",
                                ))
                                .color(ui.visuals().weak_text_color()),
                            );
                        });
                        return;
                    };
                    ui.label(
                        egui::RichText::new(t(language, "Selected entry", "Выбранная запись")).strong(),
                    );
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(ui.visuals().faint_bg_color)
                        .corner_radius(6.0)
                        .inner_margin(egui::Margin::same(12))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(300.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.add(egui::Label::new(&text).wrap());
                                });
                        });
                    ui.add_space(10.0);
                    right_buttons(ui, |ui| {
                        if primary_button(ui, t(language, "Copy to clipboard", "Скопировать в буфер"))
                            .clicked()
                        {
                            self.do_copy();
                        }
                        action_button(ui, t(language, "Convert layout", "Сменить раскладку"))
                            .clicked()
                            .then(|| self.do_transform(ClipboardTool::Convert));
                        action_button(ui, t(language, "Transliterate", "Транслитерировать"))
                            .clicked()
                            .then(|| self.do_transform(ClipboardTool::Transliterate));
                        action_button(ui, t(language, "Save to diary", "Сохранить в дневник"))
                            .clicked()
                            .then(|| self.save_to_diary());
                    });
                    status_line(ui, &self.status);
                    ui.label(
                        egui::RichText::new(t(
                            language,
                            "Conversions add the result to the history instead of replacing the original.",
                            "Преобразования добавляют результат в историю, не меняя исходную запись.",
                        ))
                        .small()
                        .color(ui.visuals().weak_text_color()),
                    );
                });
        }

        self.show_clear_modal(&ctx);
        close_requested(&ctx, self.confirm_clear);
    }
}

// Diary ---------------------------------------------------------------------

#[derive(Clone, Debug)]
struct ExportDialog {
    dir: PathBuf,
    name: String,
}

impl ExportDialog {
    fn new() -> Self {
        let dir = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            dir,
            name: "diary-export.txt".to_string(),
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.join(&self.name)
    }
}

struct DiaryApp {
    config: Config,
    diary: Diary,
    can_save: bool,
    load_error: Option<String>,
    locked: bool,
    password: String,
    password_error: Option<String>,
    search: String,
    date_from: String,
    date_until: String,
    filtered: Vec<usize>,
    selected: Option<usize>,
    status: Option<(String, bool)>,
    confirm_clear: bool,
    export: Option<ExportDialog>,
    export_overwrite: bool,
}

pub(crate) fn run_diary_viewer(path: Option<&Path>) -> ExitCode {
    let config = Config::load(path).unwrap_or_default();
    let language = config.ui_language;
    let app = DiaryApp::new(config);
    run_native(
        t(language, "Typing diary", "Дневник"),
        [1080.0, 720.0],
        [800.0, 500.0],
        app,
    )
}

impl DiaryApp {
    fn new(config: Config) -> Self {
        let locked = diary_needs_password();
        let loaded = if locked {
            Err(String::new())
        } else {
            read_diary_unlocked(crate::text_history::diary_password().as_deref())
        };
        let (mut diary, can_save, load_error) = match loaded {
            Ok(diary) => (diary, true, None),
            Err(_) if locked => (Diary::default(), true, None),
            Err(error) => (Diary::default(), false, Some(error)),
        };
        if !diary.enabled() {
            diary.set_enabled(config.diary);
        }
        let mut app = Self {
            config,
            diary,
            can_save,
            load_error,
            locked,
            password: String::new(),
            password_error: None,
            search: String::new(),
            date_from: String::new(),
            date_until: String::new(),
            filtered: Vec::new(),
            selected: None,
            status: None,
            confirm_clear: false,
            export: None,
            export_overwrite: false,
        };
        app.refresh_filter();
        app
    }

    fn refresh_filter(&mut self) {
        // Newest records first in the list.
        self.filtered = (0..self.diary.records().len())
            .rev()
            .filter(|index| {
                let record = &self.diary.records()[*index];
                text_matches(&record.text, &self.search)
                    && (valid_period(&self.date_from, &self.date_until)
                        && date_filter_matches(record.timestamp, &self.date_from, &self.date_until))
            })
            .collect();
        if self
            .selected
            .is_none_or(|sel| !self.filtered.contains(&sel))
        {
            self.selected = self.filtered.first().copied();
        }
    }

    fn selected_record(&self) -> Option<&DiaryRecord> {
        self.selected
            .and_then(|index| self.diary.records().get(index))
    }

    fn try_unlock(&mut self) {
        match read_diary_unlocked(Some(&self.password)) {
            Ok(mut diary) => {
                set_diary_password(self.password.clone());
                self.password.clear();
                DIARY_UNREADABLE.store(false, std::sync::atomic::Ordering::Relaxed);
                if !diary.enabled() {
                    diary.set_enabled(self.config.diary);
                }
                self.diary = diary;
                self.can_save = true;
                self.locked = false;
                self.load_error = None;
                self.password_error = None;
                self.refresh_filter();
            }
            Err(_) => {
                self.password_error = Some(
                    t(
                        self.config.ui_language,
                        "Wrong password or unreadable diary file.",
                        "Неверный пароль или повреждён файл дневника.",
                    )
                    .to_string(),
                );
            }
        }
    }

    fn clear_all(&mut self) {
        let language = self.config.ui_language;
        if !self.can_save {
            self.status = Some((
                t(
                    language,
                    "Diary cannot be saved right now",
                    "Дневник сейчас нельзя сохранить",
                )
                .to_string(),
                true,
            ));
            return;
        }
        let mut updated = self.diary.clone();
        updated.clear();
        match save_diary(&updated) {
            Ok(()) => {
                self.diary = updated;
                self.status = Some((
                    t(language, "Diary cleared", "Дневник очищен").to_string(),
                    false,
                ));
                self.refresh_filter();
            }
            Err(error) => {
                self.status = Some((
                    format!(
                        "{}: {error}",
                        t(
                            language,
                            "Cannot clear diary",
                            "Не удалось очистить дневник"
                        )
                    ),
                    true,
                ));
            }
        }
    }

    fn do_export(&mut self, path: &Path) {
        let language = self.config.ui_language;
        let path_str = path.to_string_lossy();
        let data = diary_export(&self.diary, &path_str);
        self.status = Some(match write_export(path_str.as_ref(), &data) {
            Ok(()) => (
                format!(
                    "{} {}",
                    t(language, "Exported to", "Экспортировано в"),
                    path.display()
                ),
                false,
            ),
            Err(error) => (
                format!(
                    "{} {}: {error}",
                    t(language, "Cannot write", "Не удалось записать"),
                    path.display()
                ),
                true,
            ),
        });
    }

    fn show_modals(&mut self, ctx: &egui::Context) {
        let language = self.config.ui_language;
        if self.confirm_clear {
            let mut close = false;
            egui::Modal::new(egui::Id::unique("diary-clear")).show(ctx, |ui| {
                ui.set_width(440.0);
                ui.heading(t(
                    language,
                    "Clear the whole diary?",
                    "Очистить весь дневник?",
                ));
                ui.add_space(4.0);
                ui.label(format!(
                    "{} {}",
                    self.diary.len(),
                    t(
                        language,
                        "records will be permanently deleted.",
                        "записей будут безвозвратно удалены."
                    )
                ));
                ui.add_space(14.0);
                right_buttons(ui, |ui| {
                    if primary_button(ui, t(language, "Delete all", "Удалить все")).clicked()
                    {
                        self.clear_all();
                        close = true;
                    }
                    if action_button(ui, t(language, "Cancel", "Отмена")).clicked() {
                        close = true;
                    }
                });
            });
            if close {
                self.confirm_clear = false;
            }
        }
        if let Some(mut dialog) = self.export.take() {
            let mut cancel = false;
            let mut saved = false;
            egui::Modal::new(egui::Id::unique("diary-export")).show(ctx, |ui| {
                ui.set_width(560.0);
                ui.heading(t(language, "Export diary", "Экспорт дневника"));
                ui.label(
                    egui::RichText::new(t(
                        language,
                        "Files ending in .rtf are exported as formatted text, others as plain text.",
                        "Файлы с расширением .rtf сохраняются как форматированный текст, остальные — как обычный текст.",
                    ))
                    .small()
                    .color(ui.visuals().weak_text_color()),
                );
                ui.horizontal(|ui| {
                    if ui.button("..").clicked() {
                        if let Some(parent) = dialog.dir.parent() {
                            dialog.dir = parent.to_path_buf();
                        }
                    }
                    ui.label(dialog.dir.display().to_string());
                });
                egui::ScrollArea::vertical()
                    .max_height(280.0)
                    .show(ui, |ui| {
                        let mut shown_any = false;
                        if let Ok(entries) = fs::read_dir(&dialog.dir) {
                            let mut list: Vec<(PathBuf, String, bool)> = entries
                                .flatten()
                                .map(|entry| {
                                    let name = entry.file_name().to_string_lossy().into_owned();
                                    let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
                                    (entry.path(), name, is_dir)
                                })
                                .filter(|(_, name, _)| !name.starts_with('.'))
                                .collect();
                            list.sort_by(|a, b| {
                                b.2.cmp(&a.2).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
                            });
                            for (path, name, is_dir) in list {
                                shown_any = true;
                                let label = if is_dir { format!("{name}/") } else { name };
                                if ui.selectable_label(false, label).clicked() {
                                    if is_dir {
                                        dialog.dir = path;
                                    } else {
                                        dialog.name = path
                                            .file_name()
                                            .map(|s| s.to_string_lossy().into_owned())
                                            .unwrap_or_default();
                                    }
                                }
                            }
                        }
                        if !shown_any {
                            ui.label(
                                egui::RichText::new(t(
                                    language,
                                    "Empty folder (enter a file name below)",
                                    "Папка пуста — введите имя файла ниже",
                                ))
                                .color(ui.visuals().weak_text_color()),
                            );
                            ui.add_space(30.0);
                        }
                    });
                ui.horizontal(|ui| {
                    ui.label(t(language, "File:", "Файл:"));
                    let edit = ui.add(egui::TextEdit::singleline(&mut dialog.name).desired_width(f32::INFINITY));
                    if edit.changed() {
                        self.export_overwrite = false;
                    }
                });
                if self.export_overwrite {
                    ui.label(
                        egui::RichText::new(t(
                            language,
                            "A file with this name already exists. Overwrite it?",
                            "Файл с таким именем уже существует. Перезаписать его?",
                        ))
                        .color(ui.visuals().warn_fg_color),
                    );
                }
                ui.add_space(8.0);
                right_buttons(ui, |ui| {
                    let label = if self.export_overwrite {
                        t(language, "Overwrite", "Перезаписать")
                    } else {
                        t(language, "Export", "Экспорт")
                    };
                    if primary_button(ui, label).clicked() {
                        if self.export_overwrite || !dialog.path().exists() {
                            saved = true;
                        } else {
                            self.export_overwrite = true;
                        }
                    }
                    if action_button(ui, t(language, "Cancel", "Отмена")).clicked() {
                        cancel = true;
                    }
                });
            });
            if saved {
                self.do_export(&dialog.path());
                self.export = None;
                self.export_overwrite = false;
            } else if cancel {
                self.export = None;
                self.export_overwrite = false;
            } else {
                self.export = Some(dialog);
            }
        }
    }
}

impl eframe::App for DiaryApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let language = self.config.ui_language;
        if self.locked {
            match show_password_gate(
                ui,
                language,
                t(language, "Unlock diary", "Пароль дневника"),
                &mut self.password,
                &self.password_error,
            ) {
                GateAction::None => {}
                GateAction::Unlock => self.try_unlock(),
                GateAction::Cancel => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
            close_requested(&ctx, false);
            return;
        }

        let period_ok = valid_period(&self.date_from, &self.date_until);
        let panel_bg = ui.visuals().panel_fill;
        egui::Panel::top("diary-toolbar")
            .frame(
                egui::Frame::new()
                    .fill(panel_bg)
                    .inner_margin(egui::Margin::symmetric(16, 10)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.heading(t(language, "Typing diary", "Дневник"));
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {} / {}",
                            t(language, "showing", "показано"),
                            self.filtered.len(),
                            self.diary.len()
                        ))
                        .color(ui.visuals().weak_text_color()),
                    );
                });
                ui.horizontal(|ui| {
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.search)
                            .hint_text(t(language, "Search the diary...", "Поиск по дневнику..."))
                            .desired_width((ui.available_width() - 420.0).max(140.0)),
                    );
                    if field.changed() {
                        self.refresh_filter();
                    }
                    if action_button(ui, t(language, "Export", "Экспорт")).clicked() {
                        self.export = Some(ExportDialog::new());
                    }
                    ui.add_enabled_ui(!self.diary.is_empty(), |ui| {
                        if action_button(ui, t(language, "Clear diary", "Очистить дневник"))
                            .clicked()
                        {
                            self.confirm_clear = true;
                        }
                    });
                    if action_button(ui, t(language, "Settings", "Настройки")).clicked() {
                        crate::daemon::open_settings_window(Some("Clipboard and diary"));
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(t(language, "Date:", "Дата:"));
                    let from = ui.add(
                        egui::TextEdit::singleline(&mut self.date_from)
                            .hint_text("YYYY-MM-DD")
                            .desired_width(138.0),
                    );
                    ui.label("—");
                    let until = ui.add(
                        egui::TextEdit::singleline(&mut self.date_until)
                            .hint_text("YYYY-MM-DD")
                            .desired_width(138.0),
                    );
                    if from.changed() || until.changed() {
                        self.refresh_filter();
                    }
                    ui.label(
                        egui::RichText::new(t(
                            language,
                            "One date shows that day; both set a range",
                            "Одна дата — за этот день, две — за период",
                        ))
                        .small()
                        .color(ui.visuals().weak_text_color()),
                    );
                    if !period_ok {
                        ui.label(
                            egui::RichText::new(t(
                                language,
                                "Use YYYY-MM-DD, from not later than until",
                                "Формат ГГГГ-ММ-ДД, первая дата не позже второй",
                            ))
                            .color(ui.visuals().error_fg_color),
                        );
                    }
                    if action_button(ui, t(language, "Reset filters", "Сбросить фильтры")).clicked()
                    {
                        self.query_reset();
                    }
                });
                if let Some(error) = &self.load_error {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}: {error}",
                            t(
                                language,
                                "Cannot read diary (file left untouched)",
                                "Не удалось прочитать дневник (файл не тронут)"
                            )
                        ))
                        .color(ui.visuals().error_fg_color),
                    );
                }
                ui.add_space(4.0);
            });

        if self.filtered.is_empty() {
            let (title, body, primary_label, secondary_label) = if self.diary.is_empty() {
                if !self.config.diary {
                    (
                        t(language, "Typing diary is off", "Дневник выключен"),
                        t(
                            language,
                            "Retype is not keeping a diary. Enable it in Settings -> Clipboard and diary; password-like lines are skipped by default.",
                            "Дневник сейчас не ведётся. Включите его в настройках «Буфер и дневник» — строки, похожие на пароли, пропускаются по умолчанию.",
                        ),
                        t(language, "Open diary settings", "Открыть настройки дневника"),
                        None,
                    )
                } else {
                    (
                        t(language, "Diary is empty", "Дневник пока пуст"),
                        t(
                            language,
                            "The diary is enabled, but no lines have been recorded yet. Write a line of text or save an entry from clipboard history.",
                            "Дневник включён, но записей пока нет. Наберите строку текста или сохраните запись из истории буфера.",
                        ),
                        t(language, "Open settings", "Открыть настройки"),
                        None,
                    )
                }
            } else {
                (
                    t(language, "No matching records", "Записей не найдено"),
                    t(
                        language,
                        "No diary records match the current search or date filter.",
                        "По текущему запросу или фильтру дат записи не найдены.",
                    ),
                    t(language, "Reset filters", "Сбросить фильтры"),
                    None,
                )
            };
            let (primary, _secondary) = empty_card(ui, title, body, primary_label, secondary_label);
            if primary {
                if self.diary.is_empty() {
                    crate::daemon::open_settings_window(Some("Clipboard and diary"));
                } else {
                    self.query_reset();
                }
            }
        } else {
            egui::Panel::left("diary-list")
                .resizable(false)
                .exact_size(410.0)
                .frame(
                    egui::Frame::new()
                        .fill(panel_bg)
                        .inner_margin(egui::Margin::symmetric(14, 10)),
                )
                .show(ui, |ui| {
                    let count = self.filtered.len();
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show_rows(ui, 32.0, count, |ui, rows| {
                            for row in rows {
                                let index = self.filtered[row];
                                let record = &self.diary.records()[index];
                                let label = format!(
                                    "{}  {}",
                                    stamp(record.timestamp),
                                    preview(&record.text)
                                );
                                if ui
                                    .add(
                                        egui::Button::selectable(
                                            self.selected == Some(index),
                                            label,
                                        )
                                        .truncate(),
                                    )
                                    .clicked()
                                {
                                    self.selected = Some(index);
                                }
                            }
                        });
                });
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(panel_bg)
                        .inner_margin(egui::Margin::symmetric(16, 12)),
                )
                .show(ui, |ui| {
                    let Some(record) = self.selected_record().cloned() else {
                        ui.vertical_centered(|ui| {
                            ui.add_space(100.0);
                            ui.label(
                                egui::RichText::new(t(
                                    language,
                                    "Select a record on the left to read it in full.",
                                    "Выберите запись слева, чтобы прочитать её целиком.",
                                ))
                                .color(ui.visuals().weak_text_color()),
                            );
                        });
                        return;
                    };
                    card(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(stamp(record.timestamp))
                                    .strong()
                                    .size(16.0),
                            );
                            if let Some(app) =
                                record.application.as_deref().filter(|s| !s.is_empty())
                            {
                                ui.label(
                                    egui::RichText::new(format!("· {app}"))
                                        .color(ui.visuals().weak_text_color()),
                                );
                            }
                        });
                        if let Some(window) = record.window.as_deref().filter(|s| !s.is_empty()) {
                            ui.label(
                                egui::RichText::new(window)
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                            );
                        }
                        ui.add_space(8.0);
                        egui::ScrollArea::vertical()
                            .max_height(360.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.add(egui::Label::new(&record.text).wrap());
                            });
                    });
                    ui.add_space(10.0);
                    right_buttons(ui, |ui| {
                        if primary_button(ui, t(language, "Copy text", "Скопировать текст"))
                            .clicked()
                        {
                            self.status = Some(match copy_text(&record.text) {
                                Ok(()) => (
                                    t(language, "Copied to clipboard", "Скопировано в буфер")
                                        .to_string(),
                                    false,
                                ),
                                Err(error) => (error, true),
                            });
                        }
                    });
                    status_line(ui, &self.status);
                    ui.label(
                        egui::RichText::new(t(
                            language,
                            "Filter by text or by a single date / date range above.",
                            "Используйте поиск по тексту или фильтр по дате / периоду выше.",
                        ))
                        .small()
                        .color(ui.visuals().weak_text_color()),
                    );
                });
        }

        self.show_modals(&ctx);
        close_requested(&ctx, self.confirm_clear || self.export.is_some());
    }
}

impl DiaryApp {
    fn query_reset(&mut self) {
        self.search.clear();
        self.date_from.clear();
        self.date_until.clear();
        self.refresh_filter();
    }
}

// Search prompt, text result and confirmation -------------------------------

struct SearchPromptApp {
    config: Config,
    query: String,
    searcher: fn(&str, &str),
}

pub(crate) fn run_search_prompt(path: Option<&Path>) -> ExitCode {
    let config = Config::load(path).unwrap_or_default();
    let language = config.ui_language;
    let app = SearchPromptApp {
        config,
        query: String::new(),
        searcher: |query, url| crate::daemon::search_for(Some(query.to_string()), url),
    };
    run_native(
        t(language, "Search", "Поиск"),
        [660.0, 190.0],
        [460.0, 170.0],
        app,
    )
}

impl eframe::App for SearchPromptApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let language = self.config.ui_language;
        let mut go = false;
        let mut cancel = false;
        let mut enter = false;
        plain_page(ui, |ui| {
            ui.heading(t(language, "Search the web", "Поиск в интернете"));
            ui.add_space(6.0);
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .return_key(None)
                    .hint_text(t(language, "What should we look for?", "Что ищем?"))
                    .desired_width(f32::INFINITY),
            );
            field.request_focus();
            enter = field.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(10.0);
            right_buttons(ui, |ui| {
                go = primary_button(ui, t(language, "Search", "Найти")).clicked();
                cancel = action_button(ui, t(language, "Cancel", "Отмена")).clicked();
            });
        });
        if enter {
            go = true;
        }
        if go && !self.query.trim().is_empty() {
            (self.searcher)(self.query.trim(), &self.config.search_url);
        }
        if go || cancel {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        close_requested(&ctx, false);
    }
}

struct TextResultApp {
    heading: String,
    text: String,
    language: UiLanguage,
    copied: bool,
}

pub(crate) fn run_text_result(heading: String, text: String, language: UiLanguage) -> ExitCode {
    let app = TextResultApp {
        heading,
        text,
        language,
        copied: false,
    };
    let title = app.heading.clone();
    run_native(&title, [760.0, 560.0], [440.0, 280.0], app)
}

impl eframe::App for TextResultApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let panel_bg = ui.visuals().panel_fill;
        let make_frame = || {
            egui::Frame::new()
                .fill(panel_bg)
                .inner_margin(egui::Margin::symmetric(18, 12))
        };
        egui::Panel::top("text-result-title")
            .frame(make_frame())
            .show(ui, |ui| {
                ui.heading(&self.heading);
            });
        egui::Panel::bottom("text-result-actions")
            .frame(make_frame())
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if self.copied {
                        ui.label(
                            egui::RichText::new(t(self.language, "Copied", "Скопировано"))
                                .color(egui::Color32::from_rgb(120, 200, 140)),
                        );
                    }
                    right_buttons(ui, |ui| {
                        if primary_button(ui, t(self.language, "Copy", "Копировать")).clicked()
                        {
                            ctx.copy_text(self.text.clone());
                            self.copied = true;
                        }
                        if action_button(ui, t(self.language, "Close", "Закрыть")).clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                });
            });
        egui::CentralPanel::default()
            .frame(make_frame())
            .show(ui, |ui| {
                egui::Frame::new()
                    .fill(ui.visuals().faint_bg_color)
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        let height = ui.available_height().max(80.0);
                        ui.set_min_height(height - 8.0);
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add(egui::Label::new(&self.text).wrap());
                            });
                    });
            });
        close_requested(&ctx, false);
    }
}

struct ConfirmApp {
    prompt: String,
    language: UiLanguage,
    result: Arc<AtomicBool>,
}

pub(crate) fn run_confirm_window(prompt: String, language: UiLanguage) -> bool {
    if !has_display() {
        return false;
    }
    let answer = Arc::new(AtomicBool::new(false));
    let app = ConfirmApp {
        prompt,
        language,
        result: Arc::clone(&answer),
    };
    let _ = run_native("Retype", [560.0, 230.0], [420.0, 190.0], app);
    answer.load(Ordering::Relaxed)
}

impl eframe::App for ConfirmApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let mut yes = false;
        let mut no = false;
        plain_page(ui, |ui| {
            ui.heading(t(self.language, "Retype question", "Вопрос Retype"));
            ui.add_space(6.0);
            ui.add(egui::Label::new(&self.prompt).wrap());
            ui.add_space(16.0);
            right_buttons(ui, |ui| {
                yes = primary_button(ui, t(self.language, "Yes", "Да")).clicked();
                no = action_button(ui, t(self.language, "No", "Нет")).clicked();
            });
        });
        if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            yes = true;
        }
        if yes {
            self.result.store(true, Ordering::Relaxed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if no {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        close_requested(&ctx, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Key, Modifiers};

    fn run_frame<A: eframe::App>(
        app: &mut A,
        ctx: &egui::Context,
        frame: &mut eframe::Frame,
        events: Vec<Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1080.0, 720.0),
            )),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.ui(ui, frame));
        out.textures_delta.clear();
        out
    }

    fn enter_event() -> Event {
        Event::Key {
            key: Key::Enter,
            physical_key: Some(Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn password_gate_submits_typed_password_on_enter() {
        struct Gate {
            password: String,
            submits: u32,
        }
        impl eframe::App for Gate {
            fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
                if matches!(
                    show_password_gate(ui, UiLanguage::Ru, "Дневник", &mut self.password, &None),
                    GateAction::Unlock
                ) {
                    self.submits += 1;
                }
            }
        }
        let mut gate = Gate {
            password: String::new(),
            submits: 0,
        };
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        run_frame(&mut gate, &ctx, &mut frame, vec![]);
        run_frame(
            &mut gate,
            &ctx,
            &mut frame,
            vec![Event::Text("secret123".into())],
        );
        assert_eq!(
            gate.password, "secret123",
            "typed text must reach password field"
        );
        let mut release = enter_event();
        if let Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        run_frame(&mut gate, &ctx, &mut frame, vec![enter_event(), release]);
        assert_eq!(
            gate.submits, 1,
            "Enter (press+release in one frame) must submit the password form"
        );
    }

    #[test]
    fn history_filter_matches_and_resets_missing_selection() {
        let config = Config::default();
        let mut history = ClipboardHistory::new(10, 1000);
        history.push("hello world");
        history.push("привет мир");
        let mut app = HistoryApp {
            config,
            history,
            load_error: None,
            locked: false,
            password: String::new(),
            password_error: None,
            query: String::new(),
            selected: None,
            filtered: Vec::new(),
            status: None,
            confirm_clear: false,
        };
        app.refresh_filter();
        assert_eq!(app.filtered, vec![0, 1]);
        app.query = "ПРИВЕТ".into();
        app.refresh_filter();
        assert_eq!(app.filtered, vec![0]);
        assert_eq!(app.selected, Some(0));
        app.query = "no-match".into();
        app.refresh_filter();
        assert!(app.filtered.is_empty());
        assert_eq!(app.selected, None);
    }

    #[test]
    fn diary_filter_combines_text_and_single_day_or_period() {
        let base_ts = 1_700_000_000u64;
        let text = format!(
            "# retype diary v1\n{}\tapp\tw\tпервый день заметка\n{}\tapp\tw\tвторой день запись\n{}\tapp\tw\tвторой день заметка\n",
            base_ts,
            base_ts + 86_400,
            base_ts + 86_401,
        );
        let diary = Diary::from_text(&text).unwrap();
        let config = Config::default();
        let mut app = DiaryApp {
            config,
            diary,
            can_save: true,
            load_error: None,
            locked: false,
            password: String::new(),
            password_error: None,
            search: String::new(),
            date_from: String::new(),
            date_until: String::new(),
            filtered: Vec::new(),
            selected: None,
            status: None,
            confirm_clear: false,
            export: None,
            export_overwrite: false,
        };
        app.refresh_filter();
        assert_eq!(app.filtered, vec![2, 1, 0], "newest first");
        app.search = "ЗАМЕТКА".into();
        app.refresh_filter();
        assert_eq!(app.filtered, vec![2, 0]);
        app.search.clear();
        let day = crate::text_history::record_date(base_ts + 86_400);
        app.date_from = day.clone();
        app.refresh_filter();
        assert_eq!(app.filtered, vec![2, 1], "one date means exactly that day");
        app.date_until = crate::text_history::record_date(base_ts + 2 * 86_400);
        app.refresh_filter();
        assert_eq!(app.filtered, vec![2, 1]);
    }

    #[test]
    fn search_prompt_enter_submits_query_and_closes() {
        static SEARCHED: std::sync::Mutex<Vec<(String, String)>> =
            std::sync::Mutex::new(Vec::new());
        fn record(query: &str, url: &str) {
            SEARCHED
                .lock()
                .unwrap()
                .push((query.to_string(), url.to_string()));
        }
        let mut app = SearchPromptApp {
            config: Config::default(),
            query: String::new(),
            searcher: record,
        };
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        run_frame(&mut app, &ctx, &mut frame, vec![]);
        run_frame(
            &mut app,
            &ctx,
            &mut frame,
            vec![Event::Text("hello world".into())],
        );
        assert_eq!(app.query, "hello world");
        let out = run_frame(&mut app, &ctx, &mut frame, vec![enter_event()]);
        assert_eq!(SEARCHED.lock().unwrap().len(), 1);
        assert_eq!(SEARCHED.lock().unwrap()[0].0, "hello world");
        let closed = out
            .viewport_output
            .values()
            .flat_map(|vp| vp.commands.iter())
            .any(|cmd| matches!(cmd, egui::ViewportCommand::Close));
        assert!(closed, "window must close after submitting search");
    }
}
