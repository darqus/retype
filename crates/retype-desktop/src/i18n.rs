//! UI strings in English and Russian.

use retype_config::UiLanguage;

/// One translatable string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    Layout,
    AutoSwitch,
    AutoSwitchOn,
    AutoSwitchPaused,
    PauseAutoSwitch,
    ResumeAutoSwitch,
    Settings,
    Sound,
    Autocorrect,
    Quit,
    ConvertClipboard,
    ClipboardHistory,
    Diary,
    About,
    AboutDescription,
    License,
    CheckUpdates,
    DownloadUpdate,
    ConfigPath,
    DataPath,
    Search,
    Snippets,
}

pub fn tr(language: UiLanguage, message: Msg) -> &'static str {
    use UiLanguage::{En, Ru};
    match (language, message) {
        (En, Msg::Layout) => "Layout",
        (Ru, Msg::Layout) => "Раскладка",
        (En, Msg::AutoSwitch) => "Auto-switch",
        (Ru, Msg::AutoSwitch) => "Автопереключение",
        (En, Msg::AutoSwitchOn) => "on",
        (Ru, Msg::AutoSwitchOn) => "вкл",
        (En, Msg::AutoSwitchPaused) => "paused",
        (Ru, Msg::AutoSwitchPaused) => "пауза",
        (En, Msg::PauseAutoSwitch) => "Pause auto-switch",
        (Ru, Msg::PauseAutoSwitch) => "Приостановить автопереключение",
        (En, Msg::ResumeAutoSwitch) => "Resume auto-switch",
        (Ru, Msg::ResumeAutoSwitch) => "Возобновить автопереключение",
        (En, Msg::Settings) => "Settings",
        (Ru, Msg::Settings) => "Настройки",
        (En, Msg::Sound) => "Sound",
        (Ru, Msg::Sound) => "Звук",
        (En, Msg::Autocorrect) => "Autocorrection",
        (Ru, Msg::Autocorrect) => "Автозамена",
        (En, Msg::Quit) => "Quit Retype",
        (Ru, Msg::Quit) => "Выйти из Retype",
        (En, Msg::ConvertClipboard) => "Convert clipboard",
        (Ru, Msg::ConvertClipboard) => "Преобразовать буфер",
        (En, Msg::ClipboardHistory) => "Clipboard history",
        (Ru, Msg::ClipboardHistory) => "История буфера",
        (En, Msg::Diary) => "Diary",
        (Ru, Msg::Diary) => "Дневник",
        (En, Msg::About) => "About Retype",
        (Ru, Msg::About) => "О программе",
        (En, Msg::AboutDescription) => "Keyboard layout switcher",
        (Ru, Msg::AboutDescription) => "Переключатель раскладки клавиатуры",
        (En, Msg::License) => "MIT licensed",
        (Ru, Msg::License) => "Лицензия MIT",
        (En, Msg::CheckUpdates) => "Check for updates",
        (Ru, Msg::CheckUpdates) => "Проверить обновления",
        (En, Msg::DownloadUpdate) => "Download update",
        (Ru, Msg::DownloadUpdate) => "Скачать обновление",
        (En, Msg::ConfigPath) => "Settings",
        (Ru, Msg::ConfigPath) => "Настройки",
        (En, Msg::DataPath) => "Data",
        (Ru, Msg::DataPath) => "Данные",
        (En, Msg::Search) => "Search...",
        (Ru, Msg::Search) => "Поиск...",
        (En, Msg::Snippets) => "Snippets",
        (Ru, Msg::Snippets) => "Сниппеты",
    }
}

/// Full "about" text: version, build, license, and where files live.
///
/// Shared by the tray menu and the settings window so they never disagree.
pub fn about_text(language: UiLanguage) -> String {
    let config = retype_config::default_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "?".into());
    let data = retype_config::data_dir()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "?".into());
    format!(
        "Retype {}\nbuild {}\n\n{}.\n{}.\n\n{}: {config}\n{}: {data}",
        crate::VERSION,
        crate::BUILD,
        tr(language, Msg::AboutDescription),
        tr(language, Msg::License),
        tr(language, Msg::ConfigPath),
        tr(language, Msg::DataPath),
    )
}

/// `on` or `paused` for the current auto-switch state.
pub fn auto_switch_state(language: UiLanguage, active: bool) -> &'static str {
    if active {
        tr(language, Msg::AutoSwitchOn)
    } else {
        tr(language, Msg::AutoSwitchPaused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Msg; 22] = [
        Msg::Layout,
        Msg::AutoSwitch,
        Msg::AutoSwitchOn,
        Msg::AutoSwitchPaused,
        Msg::PauseAutoSwitch,
        Msg::ResumeAutoSwitch,
        Msg::Settings,
        Msg::Sound,
        Msg::Autocorrect,
        Msg::Quit,
        Msg::ConvertClipboard,
        Msg::ClipboardHistory,
        Msg::Diary,
        Msg::About,
        Msg::AboutDescription,
        Msg::License,
        Msg::CheckUpdates,
        Msg::DownloadUpdate,
        Msg::ConfigPath,
        Msg::DataPath,
        Msg::Search,
        Msg::Snippets,
    ];

    #[test]
    fn every_message_is_translated() {
        for message in ALL {
            let en = tr(UiLanguage::En, message);
            let ru = tr(UiLanguage::Ru, message);
            assert!(!en.is_empty(), "{message:?}");
            assert!(!ru.is_empty(), "{message:?}");
            assert_ne!(en, ru, "{message:?}");
        }
    }

    #[test]
    fn about_text_has_the_version_and_license() {
        let text = about_text(UiLanguage::En);
        assert!(text.contains(crate::VERSION), "{text}");
        assert!(text.contains("MIT"), "{text}");
    }

    #[test]
    fn auto_switch_state_follows_the_flag() {
        assert_eq!(auto_switch_state(UiLanguage::En, true), "on");
        assert_eq!(auto_switch_state(UiLanguage::En, false), "paused");
        assert_eq!(auto_switch_state(UiLanguage::Ru, true), "вкл");
        assert_eq!(auto_switch_state(UiLanguage::Ru, false), "пауза");
    }
}
