//! The desktop settings window.
//!
//! Zenity provides the widgets: each section is a sequence of small
//! dialogs, and the whole window is a menu that dispatches to them.

use std::process::ExitCode;

use retype_agent::ExclusionKind;
use retype_config::suggestions::Suggestions;
use retype_config::{Config, SnippetEntry, SnippetTrigger, UiLanguage};
use retype_core::prelude::{MatchMode, RuleAction};
use retype_platform::{InjectionMode, LayoutSwitchShortcut, PasteShortcut};

use super::{remove_user_data, sound, user_data_paths, ProcessCommand, Stdio, BUILD, VERSION};

/// Whether a graphical display is available for the dialogs.
///
/// Without one, GTK can hang instead of failing, so every dialog checks
/// first and behaves as cancelled.
fn has_display() -> bool {
    std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some()
}

pub(crate) fn zenity_output(args: &[&str]) -> Option<String> {
    if !has_display() {
        return None;
    }
    let output = ProcessCommand::new("zenity")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Settings sections offered by the settings window.
pub(crate) const SETTINGS_SECTIONS: &[&str] = &[
    "General",
    "Layouts and input",
    "Rules",
    "Exclusions",
    "Hotkeys",
    "Snippets",
    "Suggestions",
    "Clipboard and diary",
    "Sounds and indicator",
    "Updates",
    "Troubleshooting",
    "About",
    "Close",
];

/// Open the settings window, handing it to a running daemon when there is one.
pub(crate) fn run_settings(path: Option<&std::path::Path>) -> ExitCode {
    if std::env::var_os("RETYPE_SETTINGS_DIRECT").is_none()
        && retype_startup::instance::send_command("settings")
    {
        return ExitCode::SUCCESS;
    }
    run_settings_window(path)
}

/// Section that edits a configuration key.
/// English or Russian text.
pub(crate) fn t(language: UiLanguage, en: &'static str, ru: &'static str) -> &'static str {
    match language {
        UiLanguage::En => en,
        UiLanguage::Ru => ru,
    }
}

/// Display label for a settings section id.
pub(crate) fn section_label(language: UiLanguage, section: &str) -> String {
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

pub(crate) fn section_for_key(key: &str) -> &'static str {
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
pub(crate) fn matching_settings(query: &str) -> Vec<(String, String)> {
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
        .filter(|key| key.contains(&query))
        .map(|key| (section_for_key(&key).to_string(), key))
        .collect()
}

pub(crate) fn run_settings_window(path: Option<&std::path::Path>) -> ExitCode {
    if ProcessCommand::new("zenity")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_err()
    {
        eprintln!("retype: zenity is unavailable; use `retype config set`");
        return ExitCode::FAILURE;
    }

    let mut config = match Config::load(path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("retype: {error}");
            return ExitCode::FAILURE;
        }
    };
    let original = config.clone();
    let mut dialogs = Zenity;
    loop {
        let language = config.ui_language;
        let mut menu: Vec<&str> = SETTINGS_SECTIONS.to_vec();
        let close = menu.iter().position(|label| *label == "Close").unwrap_or(0);
        menu.insert(close, "Search");
        let sections: Vec<(String, bool)> = menu
            .iter()
            .map(|section| {
                (
                    section_label(language, section).to_string(),
                    *section == "General",
                )
            })
            .collect();
        let Some(choice) = dialogs.radio(
            t(
                language,
                "Retype settings\nChanges are applied when you close the window.",
                "Настройки Retype\nИзменения применяются при закрытии окна.",
            ),
            &sections,
        ) else {
            // Closing the dialog cancels everything.
            return ExitCode::SUCCESS;
        };
        let section = if choice == section_label(language, "Search") {
            let Some(query) = dialogs.entry(t(language, "Search settings", "Поиск настроек"), "")
            else {
                continue;
            };
            let matches = matching_settings(&query);
            if matches.is_empty() {
                dialogs.info(&format!(
                    "{}{query:?}",
                    t(language, "No settings match ", "Нет настроек по запросу ")
                ));
                continue;
            }
            let items: Vec<(String, bool)> = matches
                .iter()
                .map(|(section, key)| {
                    (
                        format!("{}: {key}", section_label(language, section)),
                        false,
                    )
                })
                .collect();
            let Some(picked) = dialogs.radio(
                &format!(
                    "{}{query:?}",
                    t(language, "Matches for ", "Совпадения для ")
                ),
                &items,
            ) else {
                continue;
            };
            let label = picked
                .split_once(": ")
                .map(|(section, _)| section)
                .unwrap_or(&picked);
            menu.iter()
                .find(|section| section_label(language, section) == label)
                .copied()
                .unwrap_or("Close")
                .to_string()
        } else {
            menu.iter()
                .find(|section| section_label(language, section) == choice)
                .copied()
                .unwrap_or("Close")
                .to_string()
        };
        match section.as_str() {
            "General" => {
                edit_general(&mut dialogs, &mut config);
            }
            "Layouts and input" => {
                edit_layouts(&mut dialogs, &mut config);
            }
            "Rules" => {
                edit_rules(&mut dialogs, &mut config);
            }
            "Exclusions" => {
                edit_exclusions(&mut dialogs, &mut config);
            }
            "Hotkeys" => {
                edit_hotkeys(&mut dialogs, &mut config);
            }
            "Snippets" => {
                edit_snippets(&mut dialogs, &mut config);
            }
            "Suggestions" => {
                let mut list = Suggestions::load();
                edit_suggestions(&mut dialogs, &mut config, &mut list);
            }
            "Clipboard and diary" => {
                edit_history(&mut dialogs, &mut config);
            }
            "Sounds and indicator" => {
                edit_feedback(&mut dialogs, &mut config);
            }
            "Updates" => {
                edit_updates(&mut dialogs, &mut config);
            }
            "Troubleshooting" => {
                edit_troubleshooting(&mut dialogs, &mut config, path);
            }
            "About" => {
                dialogs.info(&crate::i18n::about_text(config.ui_language));
            }
            _ => break,
        }
    }
    if config == original {
        return ExitCode::SUCCESS;
    }
    let language = config.ui_language;
    if dialogs.confirm(t(language, "Save the changes?", "Сохранить изменения?")) {
        match config.save(path) {
            Ok(saved) => {
                println!("saved: {}", saved.display());
                if retype_startup::instance::send_command("reload") {
                    if dialogs.confirm(t(
                        language,
                        "Applied to the running Retype. Restart it for the rest?",
                        "Применено к запущенному Retype. Перезапустить для остального?",
                    )) {
                        retype_startup::instance::send_command("restart");
                    }
                } else if dialogs.confirm(t(
                    language,
                    "Restart Retype to apply it now?",
                    "Перезапустить Retype, чтобы применить сейчас?",
                )) {
                    retype_startup::instance::send_command("restart");
                }
            }
            Err(error) => eprintln!("retype: {error}"),
        }
    }
    ExitCode::SUCCESS
}

pub(crate) fn zenity_args(args: &[String]) -> Option<String> {
    let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
    zenity_output(&borrowed)
}

pub(crate) fn zenity_checklist(text: &str, items: &[(String, bool)]) -> Option<Vec<String>> {
    let mut args = vec![
        "--list".to_string(),
        "--checklist".to_string(),
        "--title=Retype Settings".to_string(),
        format!("--text={text}"),
        // A setting value can contain `|` (a snippet's cursor marker), so the
        // separator is a newline, which the line-based formats never allow.
        "--separator=\n".to_string(),
        "--print-column=2".to_string(),
        "--column=Enabled".to_string(),
        "--column=Item".to_string(),
    ];
    for (item, enabled) in items {
        args.push(if *enabled { "TRUE" } else { "FALSE" }.to_string());
        // A leading space keeps an item that starts with `-` from being
        // parsed as a zenity option (which aborts the whole dialog);
        // split_checklist trims it back.
        args.push(format!(" {item}"));
    }
    zenity_args(&args).map(|output| split_checklist(&output))
}

/// Split a checklist reply: one item per line.
fn split_checklist(output: &str) -> Vec<String> {
    output
        .split('\n')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

pub(crate) fn zenity_radio(text: &str, items: &[(String, bool)]) -> Option<String> {
    let mut args = vec![
        "--list".to_string(),
        "--radiolist".to_string(),
        "--title=Retype Settings".to_string(),
        format!("--text={text}"),
        "--print-column=2".to_string(),
        "--column=Selected".to_string(),
        "--column=Item".to_string(),
    ];
    for (item, selected) in items {
        args.push(if *selected { "TRUE" } else { "FALSE" }.to_string());
        args.push(item.clone());
    }
    zenity_args(&args)
}

pub(crate) fn zenity_entry(text: &str, value: &str) -> Option<String> {
    zenity_args(&[
        "--entry".to_string(),
        "--title=Retype Settings".to_string(),
        format!("--text={text}"),
        format!("--entry-text={value}"),
    ])
}

pub(crate) fn zenity_info(text: &str) {
    if !has_display() {
        eprintln!("retype: {text}");
        return;
    }
    let _ = ProcessCommand::new("zenity")
        .args([
            "--info",
            "--title=Retype Settings",
            &format!("--text={text}"),
        ])
        .status();
}

pub(crate) fn zenity_confirm(text: &str) -> bool {
    if !has_display() {
        return false;
    }
    ProcessCommand::new("zenity")
        .args([
            "--question",
            "--title=Retype Settings",
            &format!("--text={text}"),
        ])
        .status()
        .is_ok_and(|status| status.success())
}

pub(crate) fn zenity_password(text: &str) -> Option<String> {
    if !has_display() {
        return None;
    }
    let output = ProcessCommand::new("zenity")
        .args([
            "--password",
            "--title=Retype Settings",
            &format!("--text={text}"),
        ])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut password = String::from_utf8_lossy(&output.stdout).into_owned();
    // Zenity ends the entry with a newline; other whitespace is part of it.
    if password.ends_with('\n') {
        password.pop();
    }
    if password.ends_with('\r') {
        password.pop();
    }
    Some(password)
}

pub(crate) fn zenity_file(save: bool, text: &str) -> Option<String> {
    if !has_display() {
        return None;
    }
    let mut args = vec!["--file-selection".to_string(), format!("--title={text}")];
    if save {
        args.push("--save".to_string());
        args.push("--confirm-overwrite".to_string());
    }
    zenity_args(&args)
}

/// Dialogs the settings window needs, so the flows are testable without a GUI.
pub(crate) trait SettingsDialogs {
    fn radio(&mut self, text: &str, items: &[(String, bool)]) -> Option<String>;
    fn checklist(&mut self, text: &str, items: &[(String, bool)]) -> Option<Vec<String>>;
    fn entry(&mut self, text: &str, value: &str) -> Option<String>;
    fn info(&mut self, text: &str);
    fn confirm(&mut self, text: &str) -> bool;
    fn file(&mut self, save: bool, text: &str) -> Option<String>;
}

/// The real dialogs, drawn with zenity.
pub(crate) struct Zenity;

impl SettingsDialogs for Zenity {
    fn radio(&mut self, text: &str, items: &[(String, bool)]) -> Option<String> {
        zenity_radio(text, items)
    }

    fn checklist(&mut self, text: &str, items: &[(String, bool)]) -> Option<Vec<String>> {
        zenity_checklist(text, items)
    }

    fn entry(&mut self, text: &str, value: &str) -> Option<String> {
        zenity_entry(text, value)
    }

    fn info(&mut self, text: &str) {
        zenity_info(text);
    }

    fn confirm(&mut self, text: &str) -> bool {
        zenity_confirm(text)
    }

    fn file(&mut self, save: bool, text: &str) -> Option<String> {
        zenity_file(save, text)
    }
}

pub(crate) fn selected(items: &[String], key: &str) -> bool {
    items.iter().any(|item| item == key)
}

pub(crate) fn edit_general(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let mut changed = false;
    let language = config.ui_language;
    if let Some(items) = dialogs.checklist(
        t(language, "Core behavior", "Основное поведение"),
        &[
            ("auto-switch".to_string(), config.auto_switch),
            ("autocorrect".to_string(), config.autocorrect),
            ("autocorrect-caps".to_string(), config.autocorrect_caps),
            (
                "autocorrect-abbreviations".to_string(),
                config.autocorrect_abbreviations,
            ),
            (
                "autocorrect-nearest".to_string(),
                config.autocorrect_nearest,
            ),
            ("sound".to_string(), config.sound),
            ("learn-suggestions".to_string(), config.learn_suggestions),
            ("shift-switch".to_string(), config.shift_switch),
            ("alt-tap-undo".to_string(), config.alt_tap_undo),
            ("selection-layout".to_string(), config.selection_layout),
            (
                "ignore-hotkeys-paused".to_string(),
                config.ignore_hotkeys_paused,
            ),
        ],
    ) {
        for key in [
            "auto-switch",
            "autocorrect",
            "autocorrect-caps",
            "autocorrect-abbreviations",
            "autocorrect-nearest",
            "sound",
            "learn-suggestions",
            "shift-switch",
            "alt-tap-undo",
            "selection-layout",
            "ignore-hotkeys-paused",
        ] {
            let value = if selected(&items, key) {
                "true"
            } else {
                "false"
            };
            let _ = config.set(key, value);
        }
        changed = true;
    }
    let english = config.ui_language == UiLanguage::En;
    if let Some(language) = dialogs.radio(
        t(language, "Interface language", "Язык интерфейса"),
        &[
            ("English".to_string(), english),
            ("Русский".to_string(), !english),
        ],
    ) {
        config.ui_language = if language == "Русский" {
            UiLanguage::Ru
        } else {
            UiLanguage::En
        };
        changed = true;
    }
    changed
}

pub(crate) fn edit_layouts(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let mut changed = false;
    let language = config.ui_language;
    if let Some(choice) = dialogs.radio(
        t(
            language,
            "How a switched word is rewritten",
            "Как переписывается слово после переключения",
        ),
        &[
            (
                "layout-switch".to_string(),
                config.injection == InjectionMode::LayoutSwitch,
            ),
            (
                "paste".to_string(),
                config.injection == InjectionMode::Paste,
            ),
        ],
    ) {
        changed |= config.set("injection", &choice).is_ok();
    }
    if let Some(choice) = dialogs.radio(
        t(
            language,
            "Layout switch shortcut",
            "Сочетание переключения раскладки",
        ),
        &[
            (
                "super-space".to_string(),
                config.layout_switch == LayoutSwitchShortcut::SuperSpace,
            ),
            (
                "alt-shift".to_string(),
                config.layout_switch == LayoutSwitchShortcut::AltShift,
            ),
            (
                "ctrl-alt-k".to_string(),
                config.layout_switch == LayoutSwitchShortcut::CtrlAltK,
            ),
        ],
    ) {
        changed |= config.set("layout-switch", &choice).is_ok();
    }
    if let Some(choice) = dialogs.radio(
        t(
            language,
            "Paste shortcut (used by paste injection)",
            "Сочетание вставки (для режима вставки)",
        ),
        &[
            (
                "ctrl-v".to_string(),
                config.paste_shortcut == PasteShortcut::CtrlV,
            ),
            (
                "ctrl-shift-v".to_string(),
                config.paste_shortcut == PasteShortcut::CtrlShiftV,
            ),
            (
                "shift-insert".to_string(),
                config.paste_shortcut == PasteShortcut::ShiftInsert,
            ),
        ],
    ) {
        changed |= config.set("paste-shortcut", &choice).is_ok();
    }
    let (available_layouts, _) = retype_config::layouts::load_layouts();
    for (key, label) in [
        (
            "layout-a",
            t(
                language,
                "First layout of the conversion pair",
                "Первая раскладка пары",
            ),
        ),
        (
            "layout-b",
            t(
                language,
                "Second layout of the conversion pair",
                "Вторая раскладка пары",
            ),
        ),
    ] {
        let current = config.get(key).unwrap_or_default();
        let items: Vec<(String, bool)> = available_layouts
            .iter()
            .map(|layout| {
                (
                    format!("{}: {}", layout.id, layout.name),
                    layout.id == current,
                )
            })
            .collect();
        if let Some(choice) = dialogs.radio(label, &items) {
            if let Some(id) = choice.split(':').next() {
                changed |= config.set(key, id.trim()).is_ok();
            }
        }
    }
    for (key, label, fallback) in [
        (
            "dictionary-en",
            t(
                language,
                "English dictionary (.dic or plain text)",
                "Английский словарь (.dic или текстовый список)",
            ),
            "/usr/share/hunspell/en_US.dic",
        ),
        (
            "dictionary-ru",
            t(
                language,
                "Russian dictionary (.dic or plain text)",
                "Русский словарь (.dic или текстовый список)",
            ),
            "/usr/share/hunspell/ru_RU.dic",
        ),
        (
            "translit-en",
            t(
                language,
                "Extra transliteration table, English to Russian",
                "Доп. таблица транслитерации, английский → русский",
            ),
            "",
        ),
        (
            "translit-ru",
            t(
                language,
                "Extra transliteration table, Russian to English",
                "Доп. таблица транслитерации, русский → английский",
            ),
            "",
        ),
    ] {
        let current = config.get(key).unwrap_or_else(|| fallback.to_string());
        if let Some(value) = dialogs.entry(label, &current) {
            let value = value.trim();
            let value = if value.is_empty() || value.eq_ignore_ascii_case("none") {
                "none"
            } else {
                value
            };
            changed |= config.set(key, value).is_ok();
        }
    }
    changed
}

pub(crate) fn rule_line(rule: &retype_config::RuleEntry) -> String {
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

pub(crate) fn edit_rules(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let mut changed = false;
    let language = config.ui_language;
    if !config.rules.is_empty() {
        let items: Vec<(String, bool)> = config
            .rules
            .iter()
            .map(|rule| (rule_line(rule), false))
            .collect();
        if let Some(remove) = dialogs.checklist(
            t(
                language,
                "Select rules to remove",
                "Отметь правила для удаления",
            ),
            &items,
        ) {
            for line in remove {
                if let Some(index) = config.rules.iter().position(|rule| rule_line(rule) == line) {
                    config.rules.remove(index);
                    changed = true;
                }
            }
        }
    }
    if let Some(line) = dialogs.entry(
        t(
            language,
            "Add a rule: pattern => convert|deny, exact|prefix|contains[, sensitive|insensitive][, priority=N]",
            "Добавить правило: шаблон => convert|deny, exact|prefix|contains[, sensitive|insensitive][, priority=N]",
        ),
        "",
    ) {
        if !line.trim().is_empty() {
            match config.set("rule", line.trim()) {
                Ok(()) => changed = true,
                Err(error) => dialogs.info(&format!(
                    "{}: {error}",
                    t(language, "Invalid rule", "Неверное правило")
                )),
            }
        }
    }
    changed
}

pub(crate) fn edit_exclusions(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let mut changed = false;
    let language = config.ui_language;
    if !config.exclusions.is_empty() {
        let items: Vec<(String, bool)> = config
            .exclusions
            .iter()
            .map(|exclusion| {
                let kind = match exclusion.kind {
                    ExclusionKind::Executable => "exe",
                    ExclusionKind::Title => "title",
                    ExclusionKind::Folder => "folder",
                };
                (format!("{kind}:{}", exclusion.pattern), false)
            })
            .collect();
        if let Some(remove) = dialogs.checklist(
            t(
                language,
                "Select exclusions to remove",
                "Отметь исключения для удаления",
            ),
            &items,
        ) {
            for line in remove {
                let (kind, pattern) = line.split_once(':').unwrap_or(("exe", &line));
                let kind = match kind {
                    "title" => ExclusionKind::Title,
                    "folder" => ExclusionKind::Folder,
                    _ => ExclusionKind::Executable,
                };
                config
                    .exclusions
                    .retain(|entry| !(entry.kind == kind && entry.pattern == pattern));
                changed = true;
            }
        }
    }
    if let Some(line) = dialogs.entry(
        t(
            language,
            "Add an exclusion as exe:PATTERN, title:TEXT, or folder:PATH",
            "Добавить исключение: exe:ШАБЛОН, title:ТЕКСТ или folder:ПУТЬ",
        ),
        "",
    ) {
        let line = line.trim();
        if !line.is_empty() {
            let (key, value) = if let Some(value) = line.strip_prefix("title:") {
                ("exclude-title", value)
            } else if let Some(value) = line.strip_prefix("folder:") {
                ("exclude-folder", value)
            } else {
                ("exclude-exe", line.strip_prefix("exe:").unwrap_or(line))
            };
            match config.set(key, value.trim()) {
                Ok(()) => changed = true,
                Err(error) => dialogs.info(&format!(
                    "{}: {error}",
                    t(language, "Invalid exclusion", "Неверное исключение")
                )),
            }
        }
    }
    changed
}

pub(crate) fn edit_hotkeys(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let language = config.ui_language;
    let items: Vec<(String, bool)> = config
        .hotkeys
        .iter()
        .map(|(action, chord)| {
            let chord = chord.map_or_else(|| "none".to_string(), |chord| chord.to_string());
            (format!("{action} = {chord}"), false)
        })
        .collect();
    let Some(choice) = dialogs.radio(
        t(
            language,
            "Pick an action to rebind",
            "Выбери действие для переназначения",
        ),
        &items,
    ) else {
        return false;
    };
    let action = choice.split(" = ").next().unwrap_or_default().to_string();
    let current = config
        .hotkeys
        .iter()
        .find(|(id, _)| *id == action)
        .map(|(_, chord)| chord.map_or_else(|| "none".to_string(), |chord| chord.to_string()))
        .unwrap_or_else(|| "none".to_string());
    let Some(value) = dialogs.entry(
        &format!(
            "{} `{action}` {}",
            t(language, "New chord for", "Новое сочетание для"),
            t(
                language,
                "(for example ctrl-alt-super-k, f9, or none)",
                "(например ctrl-alt-super-k, f9 или none)"
            )
        ),
        &current,
    ) else {
        return false;
    };
    let previous = current.clone();
    match config.set(&format!("hotkey-{action}"), value.trim()) {
        Ok(()) => {
            // A chord shared with another action means one of them never
            // fires, so keep the old one and say why.
            let clash = config
                .hotkey_collisions()
                .into_iter()
                .find(|(_, first, second)| first == &action || second == &action);
            match clash {
                Some((chord, first, second)) => {
                    let _ = config.set(&format!("hotkey-{action}"), &previous);
                    dialogs.info(&format!(
                        "{} `{chord}`: {first}, {second}",
                        t(language, "Already used by", "Уже используется действиями")
                    ));
                    false
                }
                None => true,
            }
        }
        Err(error) => {
            dialogs.info(&format!(
                "{}: {error}",
                t(language, "Invalid chord", "Неверное сочетание")
            ));
            false
        }
    }
}

pub(crate) fn snippet_line(snippet: &SnippetEntry) -> String {
    format!("{} => {}", snippet.trigger, snippet.replacement)
}

pub(crate) fn edit_snippets(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let mut changed = false;
    let language = config.ui_language;
    let trigger_items = [
        (
            SnippetTrigger::Space.as_str().to_string(),
            config.snippet_trigger == SnippetTrigger::Space,
        ),
        (
            SnippetTrigger::Enter.as_str().to_string(),
            config.snippet_trigger == SnippetTrigger::Enter,
        ),
        (
            SnippetTrigger::Tab.as_str().to_string(),
            config.snippet_trigger == SnippetTrigger::Tab,
        ),
        (
            SnippetTrigger::Hotkey.as_str().to_string(),
            config.snippet_trigger == SnippetTrigger::Hotkey,
        ),
    ];
    if let Some(chosen) = dialogs.radio(
        t(language, "Expand snippets with", "Расширять сниппеты по"),
        &trigger_items,
    ) {
        if let Ok(trigger) = chosen.parse::<SnippetTrigger>() {
            config.snippet_trigger = trigger;
            changed = true;
        }
    }

    if !config.snippets.is_empty() {
        let items: Vec<(String, bool)> = config
            .snippets
            .iter()
            .map(|snippet| (snippet_line(snippet), snippet.enabled))
            .collect();
        if let Some(enabled) = dialogs.checklist(
            t(language, "Enabled snippets", "Включённые сниппеты"),
            &items,
        ) {
            for snippet in &mut config.snippets {
                snippet.enabled = enabled.contains(&snippet_line(snippet));
            }
            changed = true;
        }
        let items: Vec<(String, bool)> = config
            .snippets
            .iter()
            .map(|snippet| (snippet_line(snippet), false))
            .collect();
        if let Some(remove) = dialogs.checklist(
            t(
                language,
                "Select snippets to delete",
                "Отметь сниппеты для удаления",
            ),
            &items,
        ) {
            let before = config.snippets.len();
            config
                .snippets
                .retain(|snippet| !remove.contains(&snippet_line(snippet)));
            changed |= config.snippets.len() != before;
        }
    }
    if let Some(line) = dialogs.entry(
        t(
            language,
            "Add a snippet as trigger => replacement (empty to skip)",
            "Добавить сниппет: триггер => замена (пусто, чтобы пропустить)",
        ),
        "",
    ) {
        if !line.trim().is_empty() {
            match config.set("snippet", line.trim()) {
                Ok(()) => changed = true,
                Err(error) => dialogs.info(&format!(
                    "{}: {error}",
                    t(language, "Invalid snippet", "Неверный сниппет")
                )),
            }
        }
    }
    changed
}

pub(crate) fn edit_suggestions(
    dialogs: &mut dyn SettingsDialogs,
    config: &mut Config,
    list: &mut Suggestions,
) -> bool {
    let language = config.ui_language;
    if list.is_empty() {
        dialogs.info(t(
            language,
            "No rule suggestions yet. Undo a switch a few times to create one.",
            "Пока нет предложений правил. Отмени переключение несколько раз, чтобы создать.",
        ));
        return false;
    }
    let items: Vec<(String, bool)> = list
        .items()
        .iter()
        .map(|item| (item.clone(), false))
        .collect();
    let Some(chosen) = dialogs.radio(
        t(language, "Suggested tokens", "Предлагаемые слова"),
        &items,
    ) else {
        return false;
    };
    let accept = t(
        language,
        "Accept and never switch it",
        "Принять и больше не переключать",
    );
    let dismiss = t(language, "Dismiss", "Отклонить");
    let Some(action) = dialogs.radio(
        &format!(
            "{} `{chosen}`",
            t(language, "Suggestion for", "Предложение для")
        ),
        &[(accept.to_string(), true), (dismiss.to_string(), false)],
    ) else {
        return false;
    };
    let _ = list.remove(&chosen);
    let saved = list.save();
    if let Err(error) = saved {
        eprintln!("retype: {error}");
    }
    if action == accept {
        match config.set("no-switch", &chosen) {
            Ok(()) => true,
            Err(error) => {
                dialogs.info(&format!(
                    "{}: {error}",
                    t(
                        language,
                        "Cannot add the rule",
                        "Не удалось добавить правило"
                    )
                ));
                false
            }
        }
    } else {
        false
    }
}

pub(crate) fn edit_history(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let mut changed = false;
    let language = config.ui_language;
    if let Some(items) = dialogs.checklist(
        t(language, "Text history", "История текста"),
        &[
            ("clipboard-history".to_string(), config.clipboard_history),
            ("clipboard-persist".to_string(), config.clipboard_persist),
            ("clipboard-result".to_string(), config.clipboard_result),
            ("diary".to_string(), config.diary),
            ("diary-clipboard".to_string(), config.diary_clipboard),
        ],
    ) {
        for key in [
            "clipboard-history",
            "clipboard-persist",
            "clipboard-result",
            "diary",
            "diary-clipboard",
        ] {
            let value = if selected(&items, key) {
                "true"
            } else {
                "false"
            };
            let _ = config.set(key, value);
        }
        changed = true;
    }
    for (key, label, value) in [
        (
            "clipboard-capacity",
            t(language, "Clipboard history size", "Размер истории буфера"),
            config.clipboard_capacity.to_string(),
        ),
        (
            "clipboard-max-entry",
            t(
                language,
                "Largest clipboard entry in bytes",
                "Максимальная запись буфера в байтах",
            ),
            config.clipboard_max_entry.to_string(),
        ),
        (
            "diary-min-words",
            t(language, "Diary: words per line", "Дневник: слов в строке"),
            config.diary_min_words.to_string(),
        ),
        (
            "diary-retention-days",
            t(
                language,
                "Diary: retention days (0 keeps everything)",
                "Дневник: срок хранения, дней (0 — хранить всё)",
            ),
            config.diary_retention_days.to_string(),
        ),
        (
            "diary-skip-passwords",
            t(
                language,
                "Diary: skip password-like lines (true/false, best effort)",
                "Дневник: пропускать строки, похожие на пароль (true/false, эвристика)",
            ),
            config.diary_skip_passwords.to_string(),
        ),
        (
            "learn-threshold",
            t(
                language,
                "Undos before a rule suggestion",
                "Отмен до предложения правила",
            ),
            config.learn_threshold.to_string(),
        ),
    ] {
        if let Some(edited) = dialogs.entry(label, &value) {
            match config.set(key, edited.trim()) {
                Ok(()) => changed = true,
                Err(error) => dialogs.info(&format!("{key}: {error}")),
            }
        }
    }
    changed
}

pub(crate) fn edit_feedback(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let language = config.ui_language;
    let Some(items) = dialogs.checklist(
        t(
            language,
            "Feedback and indicator",
            "Обратная связь и индикатор",
        ),
        &[
            ("indicator".to_string(), config.indicator),
            ("indicator-bright".to_string(), config.indicator_bright),
            ("indicator-flags".to_string(), config.indicator_flags),
            ("floating-indicator".to_string(), config.floating_indicator),
            ("per-app-layout".to_string(), config.per_app_layout),
            ("hard-exclusions".to_string(), config.hard_exclusions),
            ("unreachable-paste".to_string(), config.unreachable_paste),
        ],
    ) else {
        return false;
    };
    for key in [
        "indicator",
        "indicator-bright",
        "indicator-flags",
        "floating-indicator",
        "per-app-layout",
        "hard-exclusions",
        "unreachable-paste",
    ] {
        let value = if selected(&items, key) {
            "true"
        } else {
            "false"
        };
        let _ = config.set(key, value);
    }
    edit_sound_events(dialogs, config);
    true
}

pub(crate) fn edit_sound_events(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let language = config.ui_language;
    let events: Vec<(String, bool)> = retype_config::SoundSettings::EVENTS
        .iter()
        .map(|event| {
            let value = config.sounds.get(event);
            (format!("{event} = {value}"), value != "off")
        })
        .collect();
    let Some(selected) = dialogs.checklist(
        t(
            language,
            "Sounds per event (checked = enabled)",
            "Звуки по событиям (отмечено = включено)",
        ),
        &events,
    ) else {
        return false;
    };
    let system_label = t(language, "system sound", "системный звук").to_string();
    let file_label = t(language, "sound file", "звуковой файл").to_string();
    let builtins = ["off", "click", "tick", "chime", "pop", "beep"];
    let mut changed = false;
    for event in retype_config::SoundSettings::EVENTS {
        let key = format!("sound-{event}");
        if !selected
            .iter()
            .any(|item| item.starts_with(&format!("{event} = ")))
        {
            changed |= config.set(&key, "off").is_ok();
            continue;
        }
        let current = config.sounds.get(event);
        let mut options: Vec<(String, bool)> = builtins
            .iter()
            .map(|name| (name.to_string(), current.eq_ignore_ascii_case(name)))
            .collect();
        options.push((system_label.clone(), current.starts_with("system:")));
        let named = current.starts_with("system:")
            || builtins
                .iter()
                .any(|name| current.eq_ignore_ascii_case(name));
        options.push((file_label.clone(), !named));
        let Some(choice) = dialogs.radio(
            &format!("{} `{event}`", t(language, "Sound for", "Звук для")),
            &options,
        ) else {
            continue;
        };
        let value = if choice == system_label {
            let sounds = sound::system_sounds();
            if sounds.is_empty() {
                dialogs.info(t(
                    language,
                    "No system sounds are installed.",
                    "Системные звуки не установлены.",
                ));
                continue;
            }
            let items: Vec<(String, bool)> = sounds
                .iter()
                .map(|name| (name.clone(), current == format!("system:{name}")))
                .collect();
            let Some(picked) = dialogs.radio(t(language, "System sound", "Системный звук"), &items)
            else {
                continue;
            };
            format!("system:{picked}")
        } else if choice == file_label {
            let Some(path) = dialogs.file(
                false,
                t(language, "Choose a sound file", "Выберите звуковой файл"),
            ) else {
                continue;
            };
            if !std::path::Path::new(&path).is_file() {
                dialogs.info(&format!(
                    "{path}: {}",
                    t(language, "not a readable file", "не читаемый файл")
                ));
                continue;
            }
            path
        } else {
            choice
        };
        if dialogs.confirm(t(language, "Preview it now?", "Прослушать сейчас?")) {
            sound::preview(&value);
        }
        changed |= config.set(&key, &value).is_ok();
    }
    changed
}

pub(crate) fn edit_updates(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let mut changed = false;
    let language = config.ui_language;
    let items = [("update-check".to_string(), config.update_check)];
    if let Some(selected_items) = dialogs.checklist(
        t(
            language,
            "Update checks (off = no network)",
            "Проверка обновлений (выкл = без сети)",
        ),
        &items,
    ) {
        let value = if selected(&selected_items, "update-check") {
            "true"
        } else {
            "false"
        };
        changed |= config.set("update-check", value).is_ok();
    }
    for (key, label, value) in [
        (
            "update-url",
            t(language, "Manifest URL or path", "URL или путь к манифесту"),
            config.update_url.clone(),
        ),
        (
            "update-key",
            t(
                language,
                "Ed25519 public key (hex)",
                "Публичный ключ Ed25519 (hex)",
            ),
            config.update_key.clone(),
        ),
    ] {
        if let Some(edited) = dialogs.entry(label, &value) {
            changed |= config.set(key, edited.trim()).is_ok();
        }
    }
    dialogs.info(&format!(
        "Retype {VERSION} (build {BUILD})\n\n{}",
        t(
            language,
            "Updates are checked and installed manually:\n  retype update check\n  retype update verify <manifest> <file>\n  then install the package with your package manager.",
            "Обновления проверяются и ставятся вручную:\n  retype update check\n  retype update verify <manifest> <file>\n  затем установи пакет менеджером пакетов.",
        )
    ));
    changed
}

pub(crate) fn edit_troubleshooting(
    dialogs: &mut dyn SettingsDialogs,
    config: &mut Config,
    path: Option<&std::path::Path>,
) -> bool {
    let location = path
        .map(|path| path.display().to_string())
        .or_else(|| retype_config::default_path().map(|path| path.display().to_string()))
        .unwrap_or_else(|| "unknown".into());
    let language = config.ui_language;
    let export = t(language, "Export settings", "Экспорт настроек");
    let import = t(language, "Import settings", "Импорт настроек");
    let reset = t(language, "Reset to defaults", "Сбросить к умолчаниям");
    let delete = t(
        language,
        "Delete all local data",
        "Удалить все локальные данные",
    );
    let choice = dialogs.radio(
        &format!(
            "Retype {VERSION} (build {BUILD})\n{}: {location}",
            t(language, "Settings file", "Файл настроек")
        ),
        &[
            (export.to_string(), false),
            (import.to_string(), false),
            (reset.to_string(), false),
            (delete.to_string(), false),
        ],
    );
    match choice.as_deref() {
        Some(choice) if choice == export => {
            if let Some(file) = dialogs.file(
                true,
                t(
                    language,
                    "Export settings to",
                    "Куда экспортировать настройки",
                ),
            ) {
                match std::fs::write(&file, config.to_text()) {
                    Ok(()) => dialogs.info(&format!(
                        "{} {file}",
                        t(language, "Exported to", "Экспортировано в")
                    )),
                    Err(error) => dialogs.info(&format!(
                        "{} {file}: {error}",
                        t(language, "Cannot write", "Не удалось записать")
                    )),
                }
            }
            false
        }
        Some(choice) if choice == import => {
            let Some(file) = dialogs.file(
                false,
                t(
                    language,
                    "Import settings from",
                    "Откуда импортировать настройки",
                ),
            ) else {
                return false;
            };
            let result = std::fs::read_to_string(&file)
                .map_err(|error| error.to_string())
                .and_then(|text| Config::parse(&text).map_err(|error| error.to_string()));
            match result {
                Ok(imported) => {
                    *config = imported;
                    dialogs.info(t(
                        language,
                        "Imported. Review the sections or close to keep it.",
                        "Импортировано. Проверь секции или закрой окно, чтобы сохранить.",
                    ));
                    true
                }
                Err(error) => {
                    dialogs.info(&format!(
                        "{}: {error}",
                        t(language, "Invalid settings file", "Неверный файл настроек")
                    ));
                    false
                }
            }
        }
        Some(choice) if choice == reset => {
            let confirmed = dialogs.confirm(t(
                language,
                "Reset every setting to its default?",
                "Сбросить все настройки к значениям по умолчанию?",
            ));
            if confirmed {
                *config = Config::default();
            }
            confirmed
        }
        Some(choice) if choice == delete => {
            let confirmed = dialogs.confirm(t(
                language,
                "Delete settings, clipboard history, and diary?",
                "Удалить настройки, историю буфера и дневник?",
            ));
            if confirmed && remove_user_data(&user_data_paths()) {
                *config = Config::default();
                dialogs.info(t(
                    language,
                    "Deleted. Settings return to defaults.",
                    "Удалено. Настройки вернулись к умолчаниям.",
                ));
            }
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checklist_items_with_pipes_survive() {
        // A snippet's cursor marker is `|`, so the old separator split it.
        assert_eq!(
            split_checklist("подп => С уважением, |Отдел продаж\nplain\n"),
            ["подп => С уважением, |Отдел продаж", "plain"]
        );
    }
}
