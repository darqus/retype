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
    }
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

    const ALL: [Msg; 17] = [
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
    fn auto_switch_state_follows_the_flag() {
        assert_eq!(auto_switch_state(UiLanguage::En, true), "on");
        assert_eq!(auto_switch_state(UiLanguage::En, false), "paused");
        assert_eq!(auto_switch_state(UiLanguage::Ru, true), "вкл");
        assert_eq!(auto_switch_state(UiLanguage::Ru, false), "пауза");
    }
}
