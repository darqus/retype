//! The desktop settings window.
//!
//! Zenity provides the widgets: each section is a sequence of small
//! dialogs, and the whole window is a menu that dispatches to them.

use std::process::ExitCode;

use retype_agent::ExclusionKind;
use retype_config::suggestions::Suggestions;
use retype_config::{Config, SnippetEntry, UiLanguage};
use retype_core::prelude::{MatchMode, RuleAction};
use retype_platform::{InjectionMode, LayoutSwitchShortcut, PasteShortcut};

use super::{remove_user_data, sound, user_data_paths, ProcessCommand, Stdio, BUILD, VERSION};

pub(crate) fn zenity_output(args: &[&str]) -> Option<String> {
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
        let mut menu: Vec<&str> = SETTINGS_SECTIONS.to_vec();
        let close = menu.iter().position(|label| *label == "Close").unwrap_or(0);
        menu.insert(close, "Search");
        let sections: Vec<(String, bool)> = menu
            .iter()
            .map(|section| ((*section).to_string(), *section == "General"))
            .collect();
        let Some(choice) = dialogs.radio(
            "Retype settings\nChanges are applied when you close the window.",
            &sections,
        ) else {
            // Closing the dialog cancels everything.
            return ExitCode::SUCCESS;
        };
        let section = if choice == "Search" {
            let Some(query) = dialogs.entry("Search settings", "") else {
                continue;
            };
            let matches = matching_settings(&query);
            if matches.is_empty() {
                dialogs.info(&format!("No settings match {query:?}"));
                continue;
            }
            let items: Vec<(String, bool)> = matches
                .iter()
                .map(|(section, key)| (format!("{section}: {key}"), false))
                .collect();
            let Some(picked) = dialogs.radio(&format!("Matches for {query:?}"), &items) else {
                continue;
            };
            picked
                .split_once(": ")
                .map(|(section, _)| section.to_string())
                .unwrap_or(picked)
        } else {
            choice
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
            _ => break,
        }
    }
    if config == original {
        return ExitCode::SUCCESS;
    }
    if dialogs.confirm("Save the changes?") {
        match config.save(path) {
            Ok(saved) => {
                println!("saved: {}", saved.display());
                if retype_startup::instance::send_command("reload") {
                    if dialogs.confirm("Applied to the running Retype. Restart it for the rest?") {
                        retype_startup::instance::send_command("restart");
                    }
                } else if dialogs.confirm("Restart Retype to apply it now?") {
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
        "--separator=|".to_string(),
        "--print-column=2".to_string(),
        "--column=Enabled".to_string(),
        "--column=Item".to_string(),
    ];
    for (item, enabled) in items {
        args.push(if *enabled { "TRUE" } else { "FALSE" }.to_string());
        args.push(item.clone());
    }
    zenity_args(&args).map(|output| {
        output
            .split('|')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect()
    })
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
    let _ = ProcessCommand::new("zenity")
        .args([
            "--info",
            "--title=Retype Settings",
            &format!("--text={text}"),
        ])
        .status();
}

pub(crate) fn zenity_confirm(text: &str) -> bool {
    ProcessCommand::new("zenity")
        .args([
            "--question",
            "--title=Retype Settings",
            &format!("--text={text}"),
        ])
        .status()
        .is_ok_and(|status| status.success())
}

pub(crate) fn zenity_file(save: bool, text: &str) -> Option<String> {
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
    if let Some(items) = dialogs.checklist(
        "Core behavior",
        &[
            ("auto-switch".to_string(), config.auto_switch),
            ("autocorrect".to_string(), config.autocorrect),
            ("sound".to_string(), config.sound),
            ("learn-suggestions".to_string(), config.learn_suggestions),
            ("shift-switch".to_string(), config.shift_switch),
            (
                "ignore-hotkeys-paused".to_string(),
                config.ignore_hotkeys_paused,
            ),
        ],
    ) {
        for key in [
            "auto-switch",
            "autocorrect",
            "sound",
            "learn-suggestions",
            "shift-switch",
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
        "Interface language",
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
    if let Some(choice) = dialogs.radio(
        "How a switched word is rewritten",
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
        "Layout switch shortcut",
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
        "Paste shortcut (used by paste injection)",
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
        ("layout-a", "First layout of the conversion pair"),
        ("layout-b", "Second layout of the conversion pair"),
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
            "English dictionary (.dic or plain text)",
            "/usr/share/hunspell/en_US.dic",
        ),
        (
            "dictionary-ru",
            "Russian dictionary (.dic or plain text)",
            "/usr/share/hunspell/ru_RU.dic",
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
    if !config.rules.is_empty() {
        let items: Vec<(String, bool)> = config
            .rules
            .iter()
            .map(|rule| (rule_line(rule), false))
            .collect();
        if let Some(remove) = dialogs.checklist("Select rules to remove", &items) {
            for line in remove {
                if let Some(index) = config.rules.iter().position(|rule| rule_line(rule) == line) {
                    config.rules.remove(index);
                    changed = true;
                }
            }
        }
    }
    if let Some(line) = dialogs.entry(
        "Add a rule: pattern => convert|deny, exact|prefix|contains[, sensitive|insensitive][, priority=N]",
        "",
    ) {
        if !line.trim().is_empty() {
            match config.set("rule", line.trim()) {
                Ok(()) => changed = true,
                Err(error) => dialogs.info(&format!("Invalid rule: {error}")),
            }
        }
    }
    changed
}

pub(crate) fn edit_exclusions(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let mut changed = false;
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
        if let Some(remove) = dialogs.checklist("Select exclusions to remove", &items) {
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
        "Add an exclusion as exe:PATTERN, title:TEXT, or folder:PATH",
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
                Err(error) => dialogs.info(&format!("Invalid exclusion: {error}")),
            }
        }
    }
    changed
}

pub(crate) fn edit_hotkeys(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let items: Vec<(String, bool)> = config
        .hotkeys
        .iter()
        .map(|(action, chord)| {
            let chord = chord.map_or_else(|| "none".to_string(), |chord| chord.to_string());
            (format!("{action} = {chord}"), false)
        })
        .collect();
    let Some(choice) = dialogs.radio("Pick an action to rebind", &items) else {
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
        &format!("New chord for `{action}` (for example ctrl-alt-super-k, f9, or none)"),
        &current,
    ) else {
        return false;
    };
    match config.set(&format!("hotkey-{action}"), value.trim()) {
        Ok(()) => true,
        Err(error) => {
            dialogs.info(&format!("Invalid chord: {error}"));
            false
        }
    }
}

pub(crate) fn snippet_line(snippet: &SnippetEntry) -> String {
    format!("{} => {}", snippet.trigger, snippet.replacement)
}

pub(crate) fn edit_snippets(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let mut changed = false;
    if !config.snippets.is_empty() {
        let items: Vec<(String, bool)> = config
            .snippets
            .iter()
            .map(|snippet| (snippet_line(snippet), snippet.enabled))
            .collect();
        if let Some(enabled) = dialogs.checklist("Enabled snippets", &items) {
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
        if let Some(remove) = dialogs.checklist("Select snippets to delete", &items) {
            let before = config.snippets.len();
            config
                .snippets
                .retain(|snippet| !remove.contains(&snippet_line(snippet)));
            changed |= config.snippets.len() != before;
        }
    }
    if let Some(line) = dialogs.entry(
        "Add a snippet as trigger => replacement (empty to skip)",
        "",
    ) {
        if !line.trim().is_empty() {
            match config.set("snippet", line.trim()) {
                Ok(()) => changed = true,
                Err(error) => dialogs.info(&format!("Invalid snippet: {error}")),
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
    if list.is_empty() {
        dialogs.info("No rule suggestions yet. Undo a switch a few times to create one.");
        return false;
    }
    let items: Vec<(String, bool)> = list
        .items()
        .iter()
        .map(|item| (item.clone(), false))
        .collect();
    let Some(chosen) = dialogs.radio("Suggested tokens", &items) else {
        return false;
    };
    let Some(action) = dialogs.radio(
        &format!("Suggestion for `{chosen}`"),
        &[
            ("Accept and never switch it".to_string(), true),
            ("Dismiss".to_string(), false),
        ],
    ) else {
        return false;
    };
    let _ = list.remove(&chosen);
    let saved = list.save();
    if let Err(error) = saved {
        eprintln!("retype: {error}");
    }
    if action.starts_with("Accept") {
        match config.set("no-switch", &chosen) {
            Ok(()) => true,
            Err(error) => {
                dialogs.info(&format!("Cannot add the rule: {error}"));
                false
            }
        }
    } else {
        false
    }
}

pub(crate) fn edit_history(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let mut changed = false;
    if let Some(items) = dialogs.checklist(
        "Text history",
        &[
            ("clipboard-history".to_string(), config.clipboard_history),
            ("clipboard-persist".to_string(), config.clipboard_persist),
            ("diary".to_string(), config.diary),
            ("diary-clipboard".to_string(), config.diary_clipboard),
        ],
    ) {
        for key in [
            "clipboard-history",
            "clipboard-persist",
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
            "Clipboard history size",
            config.clipboard_capacity.to_string(),
        ),
        (
            "clipboard-max-entry",
            "Largest clipboard entry in bytes",
            config.clipboard_max_entry.to_string(),
        ),
        (
            "diary-min-words",
            "Diary: words per line",
            config.diary_min_words.to_string(),
        ),
        (
            "diary-retention-days",
            "Diary: retention days (0 keeps everything)",
            config.diary_retention_days.to_string(),
        ),
        (
            "learn-threshold",
            "Undos before a rule suggestion",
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
    let Some(items) = dialogs.checklist(
        "Feedback and indicator",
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

/// Whether `path` looks like a readable WAV file.
pub(crate) fn sound_file_is_valid(path: &str) -> bool {
    std::fs::read(path)
        .map(|bytes| bytes.len() > 44 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE")
        .unwrap_or(false)
}

pub(crate) fn edit_sound_events(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let events: Vec<(String, bool)> = retype_config::SoundSettings::EVENTS
        .iter()
        .map(|event| {
            let value = config.sounds.get(event);
            (format!("{event} = {value}"), value != "off")
        })
        .collect();
    let Some(selected) = dialogs.checklist("Sounds per event (checked = enabled)", &events) else {
        return false;
    };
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
        let Some(value) = dialogs.entry(
            &format!("Sound for `{event}`: click, beep, off, or a WAV path"),
            &current,
        ) else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        let named = ["click", "beep", "off"]
            .iter()
            .any(|name| value.eq_ignore_ascii_case(name));
        if !named && !sound_file_is_valid(value) {
            dialogs.info(&format!(
                "{value} is not a readable WAV file; keeping {current}"
            ));
            continue;
        }
        if dialogs.confirm("Preview it now?") {
            sound::preview(value);
        }
        changed |= config.set(&key, value).is_ok();
    }
    changed
}

pub(crate) fn edit_updates(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
    let mut changed = false;
    let items = [("update-check".to_string(), config.update_check)];
    if let Some(selected_items) = dialogs.checklist("Update checks (off = no network)", &items) {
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
            "Manifest URL or path",
            config.update_url.clone(),
        ),
        (
            "update-key",
            "Ed25519 public key (hex)",
            config.update_key.clone(),
        ),
    ] {
        if let Some(edited) = dialogs.entry(label, &value) {
            changed |= config.set(key, edited.trim()).is_ok();
        }
    }
    dialogs.info(&format!(
        "Retype {VERSION} (build {BUILD})\n\n\
         Updates are checked and installed manually:\n  retype update check\n\
         retype update verify <manifest> <file>\n\
         then install the package with your package manager."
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
    let choice = dialogs.radio(
        &format!("Retype {VERSION} (build {BUILD})\nSettings file: {location}"),
        &[
            ("Export settings".to_string(), false),
            ("Import settings".to_string(), false),
            ("Reset to defaults".to_string(), false),
            ("Delete all local data".to_string(), false),
        ],
    );
    match choice.as_deref() {
        Some("Export settings") => {
            if let Some(file) = dialogs.file(true, "Export settings to") {
                match std::fs::write(&file, config.to_text()) {
                    Ok(()) => dialogs.info(&format!("Exported to {file}")),
                    Err(error) => dialogs.info(&format!("Cannot write {file}: {error}")),
                }
            }
            false
        }
        Some("Import settings") => {
            let Some(file) = dialogs.file(false, "Import settings from") else {
                return false;
            };
            let result = std::fs::read_to_string(&file)
                .map_err(|error| error.to_string())
                .and_then(|text| Config::parse(&text).map_err(|error| error.to_string()));
            match result {
                Ok(imported) => {
                    *config = imported;
                    dialogs.info("Imported. Review the sections or close to keep it.");
                    true
                }
                Err(error) => {
                    dialogs.info(&format!("Invalid settings file: {error}"));
                    false
                }
            }
        }
        Some("Reset to defaults") => {
            let confirmed = dialogs.confirm("Reset every setting to its default?");
            if confirmed {
                *config = Config::default();
            }
            confirmed
        }
        Some("Delete all local data") => {
            let confirmed = dialogs.confirm("Delete settings, clipboard history, and diary?");
            if confirmed && remove_user_data(&user_data_paths()) {
                *config = Config::default();
                dialogs.info("Deleted. Settings return to defaults.");
            }
            false
        }
        _ => false,
    }
}
