//! Retype desktop agent.
//!
//! Headless first: capture keys, decide with `retype-core`, replace text with
//! `retype-agent`, and suppress the agent's own injected events.

#![warn(clippy::undocumented_unsafe_blocks)]

mod commands;
mod daemon;
mod dictionaries;
mod field_text;
mod i18n;
mod input_access;
mod secure_input;
mod secure_text;
mod settings;
mod sound;
mod text_history;
mod tray;
mod update;
mod words;

use commands::*;
use daemon::*;
use settings::*;

use std::path::PathBuf;
use std::process::{Command as ProcessCommand, ExitCode, Stdio};

use retype_linux::session::{DisplayServer, SessionInfo};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const BUILD: &str = env!("RETYPE_BUILD");

enum Command {
    Run,
    RunX11,
    RunWayland,
    Diagnose,
    Convert,
    Detect,
    Translit,
    InvertCase,
    Number,
    Clipboard,
    History,
    Diary,
    Config,
    Rules,
    Snippets,
    Suggestions,
    InputAccess,
    Layout,
    Layouts,
    Update,
    Reload,
    Data,
    Sound,
    Search,
    Verify,
    Settings,
    Words,
    AutostartEnable,
    AutostartDisable,
    AutostartStatus,
    Version,
    Help,
}

struct Cli {
    command: Command,
    config_path: Option<PathBuf>,
    positionals: Vec<String>,
}

fn main() -> ExitCode {
    // A panic must never print typed text. Keep the location, drop the
    // payload unless text logging was explicitly requested.
    std::panic::set_hook(Box::new(|info| {
        let location = info
            .location()
            .map(|location| location.to_string())
            .unwrap_or_else(|| "unknown".to_string());
        eprintln!("retype: internal error at {location}");
        if std::env::var_os("RETYPE_DEBUG_TEXT").is_some() {
            if let Some(payload) = info.payload().downcast_ref::<&str>() {
                eprintln!("retype: {payload}");
            } else if let Some(payload) = info.payload().downcast_ref::<String>() {
                eprintln!("retype: {payload}");
            }
        }
    }));
    let cli = match parse_args(std::env::args().skip(1).collect()) {
        Ok(cli) => cli,
        Err(error) => {
            eprintln!("retype: {error}\n");
            print_help();
            return ExitCode::FAILURE;
        }
    };

    match cli.command {
        Command::Run => {
            let session = SessionInfo::detect();
            let wayland_ready = session.display_server == DisplayServer::Wayland
                && input_access::InputAccessStatus::detect().is_ready();
            let result = if wayland_ready {
                run_wayland(cli.config_path.as_deref())
            } else {
                run(cli.config_path.as_deref())
            };
            match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::RunX11 => match run(cli.config_path.as_deref()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("retype: {error}");
                ExitCode::FAILURE
            }
        },
        Command::RunWayland => {
            let result = if ensure_input_access() {
                run_wayland(cli.config_path.as_deref())
            } else if retype_wayland::portal::available() {
                run_portal(cli.config_path.as_deref())
            } else {
                Err(
                    "input access is required, and the GlobalShortcuts portal is \
                     not available either"
                        .into(),
                )
            };
            match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Diagnose => diagnose(cli.config_path.as_deref()),
        Command::Convert => run_text_command(true, &cli.positionals, cli.config_path.as_deref()),
        Command::Detect => run_text_command(false, &cli.positionals, cli.config_path.as_deref()),
        Command::Translit => {
            run_tool_command("translit", &cli.positionals, cli.config_path.as_deref())
        }
        Command::InvertCase => run_tool_command("case", &cli.positionals, None),
        Command::Number => run_tool_command("number", &cli.positionals, None),
        Command::Clipboard => run_clipboard_command(&cli.positionals, cli.config_path.as_deref()),
        Command::History => {
            text_history::run_history_command(&cli.positionals, cli.config_path.as_deref())
        }
        Command::Diary => {
            text_history::run_diary_command(&cli.positionals, cli.config_path.as_deref())
        }
        Command::Config => run_config_command(&cli.positionals, cli.config_path.as_deref()),
        Command::Rules => run_rules_command(&cli.positionals, cli.config_path.as_deref()),
        Command::Snippets => run_snippets_command(&cli.positionals, cli.config_path.as_deref()),
        Command::Suggestions => {
            run_suggestions_command(&cli.positionals, cli.config_path.as_deref())
        }
        Command::InputAccess => run_input_access_command(&cli.positionals),
        Command::Layout => run_layout_command(&cli.positionals),
        Command::Layouts => run_layouts_command(&cli.positionals),
        Command::Update => run_update_command(&cli.positionals, cli.config_path.as_deref()),
        Command::Reload => {
            if retype_startup::instance::send_command("reload") {
                ExitCode::SUCCESS
            } else {
                eprintln!("retype: no running instance to reload");
                ExitCode::FAILURE
            }
        }
        Command::Data => run_data_command(&cli.positionals),
        Command::Sound => run_sound_command(&cli.positionals, cli.config_path.as_deref()),
        Command::Search => run_search_command(&cli.positionals, cli.config_path.as_deref()),
        Command::Verify => run_verify_command(cli.config_path.as_deref()),
        Command::Words => run_words_command(&cli.positionals, cli.config_path.as_deref()),
        Command::Settings => run_settings(cli.config_path.as_deref()),
        Command::AutostartEnable => match retype_startup::enable() {
            Ok(location) => {
                println!("autostart enabled: {location}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("retype: cannot enable autostart: {error}");
                ExitCode::FAILURE
            }
        },
        Command::AutostartDisable => match retype_startup::disable() {
            Ok(removed) => {
                println!(
                    "autostart {}",
                    if removed {
                        "disabled"
                    } else {
                        "was not enabled"
                    }
                );
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("retype: cannot disable autostart: {error}");
                ExitCode::FAILURE
            }
        },
        Command::AutostartStatus => {
            println!(
                "autostart: {}",
                if retype_startup::is_enabled() {
                    "enabled"
                } else {
                    "disabled"
                }
            );
            ExitCode::SUCCESS
        }
        Command::Version => {
            println!("retype {VERSION} (build {BUILD})");
            ExitCode::SUCCESS
        }
        Command::Help => {
            print_help();
            ExitCode::SUCCESS
        }
    }
}

fn parse_args(args: Vec<String>) -> Result<Cli, String> {
    let mut cli = Cli {
        command: Command::Run,
        config_path: None,
        positionals: Vec::new(),
    };
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "run" => cli.command = Command::Run,
            "x11" | "--x11" => cli.command = Command::RunX11,
            "wayland" | "--wayland-input" => cli.command = Command::RunWayland,
            "convert" => cli.command = Command::Convert,
            "detect" => cli.command = Command::Detect,
            "translit" => cli.command = Command::Translit,
            "case" => cli.command = Command::InvertCase,
            "number" => cli.command = Command::Number,
            "clipboard" => cli.command = Command::Clipboard,
            "history" => cli.command = Command::History,
            "diary" => cli.command = Command::Diary,
            "config" => cli.command = Command::Config,
            "rules" => cli.command = Command::Rules,
            "snippets" => cli.command = Command::Snippets,
            "suggestions" => cli.command = Command::Suggestions,
            "input-access" => cli.command = Command::InputAccess,
            "layout" => cli.command = Command::Layout,
            "layouts" => cli.command = Command::Layouts,
            "update" => cli.command = Command::Update,
            "reload" => cli.command = Command::Reload,
            "data" => cli.command = Command::Data,
            "sound" => cli.command = Command::Sound,
            "search" => cli.command = Command::Search,
            "verify" => cli.command = Command::Verify,
            "words" => cli.command = Command::Words,
            "--settings" | "settings" => cli.command = Command::Settings,
            "--diagnose" | "diagnose" => cli.command = Command::Diagnose,
            "--autostart-enable" | "autostart-enable" => cli.command = Command::AutostartEnable,
            "--autostart-disable" | "autostart-disable" => cli.command = Command::AutostartDisable,
            "--autostart-status" | "autostart-status" => cli.command = Command::AutostartStatus,
            "--version" | "version" => cli.command = Command::Version,
            "--help" | "help" | "-h" => cli.command = Command::Help,
            "--config" => {
                index += 1;
                let path = args
                    .get(index)
                    .ok_or_else(|| "`--config` needs a path".to_string())?;
                cli.config_path = Some(PathBuf::from(path));
            }
            other if other.starts_with("--config=") => {
                let path = &other["--config=".len()..];
                if path.is_empty() {
                    return Err("`--config` needs a path".to_string());
                }
                cli.config_path = Some(PathBuf::from(path));
            }
            other
                if matches!(
                    cli.command,
                    Command::Convert
                        | Command::Detect
                        | Command::Translit
                        | Command::InvertCase
                        | Command::Number
                        | Command::Clipboard
                        | Command::History
                        | Command::Diary
                        | Command::Config
                        | Command::Rules
                        | Command::Snippets
                        | Command::Suggestions
                        | Command::InputAccess
                        | Command::Layout
                        | Command::Layouts
                        | Command::Update
                        | Command::Sound
                        | Command::Search
                        | Command::Data
                        | Command::Words
                ) =>
            {
                cli.positionals.push(other.to_string());
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
        index += 1;
    }
    Ok(cli)
}

fn print_help() {
    println!(
        "retype {VERSION}

USAGE:
    retype [run] [--config PATH]   start the desktop agent; on Wayland it uses
                                  the privileged backend when access is
                                  granted, otherwise X11/XWayland
    retype x11 [--config PATH]     force the X11 backend
    retype wayland [--config PATH]
                                  force the privileged evdev/uinput backend
                                  (requires `input-access request`); without
                                  access it falls back to the GlobalShortcuts
                                  portal with automatic switching unavailable
    retype --diagnose [--config PATH]
                                  print the session, layouts, config, and
                                  backend capabilities
    retype --autostart-enable     start Retype at login (XDG autostart)
    retype --autostart-disable    remove the autostart entry
    retype --autostart-status     print the autostart state
    retype --settings [--config PATH]
                                  open the desktop settings window
    retype convert <layout> <text> [--config PATH]
                                  convert text using the configured layout pair
    retype detect <layout> <text> [--config PATH]
                                  decide whether text should switch (configured pair)
    retype translit <ru|en> <text>
                                  transliterate
    retype case <text>            invert case
    retype number <number|N-M>     number to Russian words
    retype clipboard convert|translit|case
                                  transform the clipboard in place
    retype history list|view|clear|copy <n>|pick|convert <n>
                                  inspect or act on the clipboard history
    retype diary list|view|search <query>|pick|save <n>|export <path>|clear
                                  inspect or export the typing diary
    retype config list
    retype config get <key>
    retype config set <key> <value>
                                  read or change settings
    retype config export [path]   write a portable settings file (stdout if
                                  no path)
    retype config import <path> [--yes]
                                  validate and apply a settings file
    retype config reset [--yes]   restore every setting's default
    retype rules [list]           configured conversion rules
    retype rules add <pattern> => <deny|convert>, <exact|prefix|contains>, [sensitive|insensitive], [priority=N]
    retype rules remove|enable|disable <pattern>
    retype snippets [list]        configured text expansions
    retype snippets add <trigger> => <replacement>
    retype snippets remove <trigger>
    retype snippets enable|disable <trigger>
    retype suggestions [list]     pending rules learned from repeated undo
    retype suggestions accept <word>
    retype sound list|preview <value>|set <event> <value>|import <event> <file>|reset
                                  choose, preview, or install feedback sounds
    retype search [text]          search text (or a typed query) in search-url
    retype verify                 check the detector against bundled/system dictionaries
    retype words list             learned words per language
    retype words add <word> [lang]
                                  teach a word (default: language of the pair)
    retype words remove <word> [lang]
                                  forget a learned word
    retype suggestions dismiss <word>
                                  keep or drop a suggestion
    retype input-access status
    retype input-access rules
    retype input-access request [--yes]
    retype input-access revoke [--yes]
                                  inspect, request, or revoke Wayland input
                                  access
    retype layout next|<id>       switch the running daemon's layout
    retype reload                 re-read the configuration in the running daemon
    retype layouts list           list built-in and user layout definitions
    retype update check|verify <manifest> <file>
                                  check the signed update manifest or verify a
                                  downloaded package
    retype update keygen <key-file>
                                  generate an Ed25519 signing key
    retype update sign <manifest> <key-file>
                                  print the signed manifest
    retype data status|delete [--yes]
                                  inspect or delete all local Retype data
    retype --version              print the version
    retype --help                 print this help

EXAMPLES:
    retype convert en \"ghbdtn\"   -> привет
    retype detect en \"ghbdtn\"    -> switch to ru (привет)

CONFIG:
    Default: $XDG_CONFIG_HOME/retype/config.conf
             (or ~/.config/retype/config.conf)

    auto-switch = true
    hard-exclusions = false
    rule = внж => deny, exact, sensitive, priority=10
    rule = ы => convert, prefix, insensitive
    exclude-exe = keeper
    exclude-title = Банк
    exclude-folder = /opt/games"
    );
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use retype_agent::{Agent, AgentAction, ExclusionKind};
    use retype_config::suggestions::Suggestions;
    use retype_config::{Config, UiLanguage};
    use retype_linux::X11Event;
    use retype_platform::Key;

    /// One canned answer for the settings dialogs.
    enum Answer {
        Radio(String),
        Checklist(Vec<String>),
        Entry(String),
        Confirm(bool),
        File(String),
    }

    /// Settings dialogs driven by a script instead of a GUI.
    struct Scripted {
        answers: std::collections::VecDeque<Answer>,
        prompts: Vec<String>,
    }

    impl Scripted {
        fn new(answers: Vec<Answer>) -> Self {
            Self {
                answers: answers.into(),
                prompts: Vec::new(),
            }
        }

        fn next(&mut self, text: &str) -> Option<Answer> {
            self.prompts.push(text.to_string());
            self.answers.pop_front()
        }
    }

    impl SettingsDialogs for Scripted {
        fn radio(&mut self, text: &str, _items: &[(String, bool)]) -> Option<String> {
            match self.next(text) {
                Some(Answer::Radio(value)) => Some(value),
                _ => None,
            }
        }

        fn checklist(&mut self, text: &str, _items: &[(String, bool)]) -> Option<Vec<String>> {
            match self.next(text) {
                Some(Answer::Checklist(value)) => Some(value),
                _ => None,
            }
        }

        fn entry(&mut self, text: &str, _value: &str) -> Option<String> {
            match self.next(text) {
                Some(Answer::Entry(value)) => Some(value),
                _ => None,
            }
        }

        fn info(&mut self, text: &str) {
            self.prompts.push(format!("info: {text}"));
        }

        fn confirm(&mut self, text: &str) -> bool {
            matches!(self.next(text), Some(Answer::Confirm(true)))
        }

        fn file(&mut self, _save: bool, text: &str) -> Option<String> {
            match self.next(text) {
                Some(Answer::File(value)) => Some(value),
                _ => None,
            }
        }
    }

    #[test]
    fn snippets_section_adds_and_enables() {
        let mut config = Config::parse("snippet-off = btw => by the way\n").unwrap();
        let mut dialogs = Scripted::new(vec![
            Answer::Radio("space".into()),
            Answer::Checklist(vec!["btw => by the way".into()]),
            Answer::Checklist(vec![]),
            Answer::Entry("omw => on my way".into()),
        ]);
        assert!(edit_snippets(&mut dialogs, &mut config));
        assert_eq!(config.snippets.len(), 2);
        assert!(config.snippets[0].enabled);
        assert_eq!(config.snippets[1].trigger, "omw");
    }

    #[test]
    fn suggestions_section_accepts_a_no_switch_rule() {
        let path = std::env::temp_dir().join(format!(
            "retype-suggestions-test-{}.txt",
            std::process::id()
        ));
        std::fs::write(&path, "внж\n").unwrap();
        let mut list = Suggestions::load_at(path.clone());
        let mut config = Config::default();
        let mut dialogs = Scripted::new(vec![
            Answer::Radio("внж".into()),
            Answer::Radio("Accept and never switch it".into()),
        ]);
        assert!(edit_suggestions(&mut dialogs, &mut config, &mut list));
        assert_eq!(config.no_switch, vec!["внж".to_string()]);
        assert!(list.is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn troubleshooting_section_imports_settings() {
        let path = std::env::temp_dir().join(format!("retype-import-{}.conf", std::process::id()));
        std::fs::write(&path, "auto-switch = false\n").unwrap();
        let mut config = Config::default();
        let mut dialogs = Scripted::new(vec![
            Answer::Radio("Import settings".into()),
            Answer::File(path.to_string_lossy().into_owned()),
        ]);
        assert!(edit_troubleshooting(&mut dialogs, &mut config, None));
        assert!(!config.auto_switch);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rules_section_removes_and_adds() {
        let mut config = Config::parse("rule = ltkf => convert, exact\n").unwrap();
        let existing = rule_line(&config.rules[0]);
        let mut dialogs = Scripted::new(vec![
            Answer::Checklist(vec![existing]),
            Answer::Entry("внж => deny, contains".into()),
        ]);
        assert!(edit_rules(&mut dialogs, &mut config));
        assert_eq!(config.rules.len(), 1);
        assert_eq!(config.rules[0].pattern, "внж");
    }

    #[test]
    fn exclusions_section_adds_a_title_pattern() {
        let mut config = Config::default();
        let mut dialogs = Scripted::new(vec![Answer::Entry("title:Bank".into())]);
        assert!(edit_exclusions(&mut dialogs, &mut config));
        assert_eq!(config.exclusions.len(), 1);
        assert_eq!(config.exclusions[0].kind, ExclusionKind::Title);
        assert_eq!(config.exclusions[0].pattern, "Bank");
    }

    #[test]
    fn hotkeys_section_rebinds_an_action() {
        let mut config = Config::default();
        let current = config
            .hotkeys
            .iter()
            .find(|(id, _)| id == "undo-conversion")
            .map(|(id, chord)| {
                format!(
                    "{id} = {}",
                    chord.map_or_else(|| "none".to_string(), |chord| chord.to_string())
                )
            });
        let Some(current) = current else {
            panic!("undo-conversion has no default chord");
        };
        let mut dialogs = Scripted::new(vec![
            Answer::Radio(current),
            Answer::Entry("ctrl-alt-p".into()),
        ]);
        assert!(edit_hotkeys(&mut dialogs, &mut config));
        assert_eq!(
            config.get("hotkey-undo-conversion").as_deref(),
            Some("ctrl-alt-p")
        );
    }

    #[test]
    fn sound_events_section_sets_one_event() {
        let mut config = Config::default();
        let mut dialogs = Scripted::new(vec![
            Answer::Checklist(vec!["typo = off".into()]),
            Answer::Radio("beep".into()),
            Answer::Confirm(false),
        ]);
        assert!(edit_sound_events(&mut dialogs, &mut config));
        assert_eq!(config.get("sound-typo").as_deref(), Some("beep"));
        assert_eq!(config.get("sound-switch").as_deref(), Some("off"));
    }

    #[test]
    fn sound_events_section_picks_a_system_sound() {
        let Some(system) = sound::system_sounds().first().cloned() else {
            // No sound theme is installed on this machine.
            return;
        };
        let mut config = Config::default();
        let mut dialogs = Scripted::new(vec![
            Answer::Checklist(vec!["switch = click".into()]),
            Answer::Radio("system sound".into()),
            Answer::Radio(system.clone()),
            Answer::Confirm(false),
        ]);
        assert!(edit_sound_events(&mut dialogs, &mut config));
        assert_eq!(
            config.get("sound-switch").as_deref(),
            Some(format!("system:{system}").as_str())
        );
    }

    #[test]
    fn general_section_updates_features_and_language() {
        let mut config = Config::default();
        let mut dialogs = Scripted::new(vec![
            Answer::Checklist(vec!["auto-switch".into()]),
            Answer::Radio("Русский".into()),
        ]);
        assert!(edit_general(&mut dialogs, &mut config));
        assert!(config.auto_switch);
        assert!(!config.sound);
        assert_eq!(config.ui_language, UiLanguage::Ru);
    }

    #[test]
    fn rules_command_parses_positionals() {
        let cli = parse_args(vec![
            "rules".into(),
            "add".into(),
            "внж".into(),
            "=>".into(),
            "deny".into(),
            "exact".into(),
        ])
        .unwrap();
        assert!(matches!(cli.command, Command::Rules));
        assert_eq!(cli.positionals, vec!["add", "внж", "=>", "deny", "exact"]);
    }

    #[test]
    fn deferred_event_queue_is_bounded() {
        let mut queued = VecDeque::new();
        for index in 0..DEFERRED_EVENT_QUEUE_LIMIT {
            assert!(push_deferred_event(
                &mut queued,
                X11Event::Hotkey(format!("test-{index}"))
            ));
        }
        assert_eq!(queued.len(), DEFERRED_EVENT_QUEUE_LIMIT);
        assert!(!push_deferred_event(
            &mut queued,
            X11Event::Hotkey("overflow".into())
        ));
        assert_eq!(queued.len(), DEFERRED_EVENT_QUEUE_LIMIT);
    }

    #[test]
    fn corrupt_runtime_config_falls_back_to_defaults_and_keeps_the_file() {
        let path = std::env::temp_dir().join(format!(
            "retype-corrupt-runtime-{}.conf",
            std::process::id()
        ));
        std::fs::write(&path, "auto-switch = definitely\n").unwrap();
        let config = load_runtime_config(Some(&path));
        assert_eq!(config, Config::default());
        assert!(!path.exists());
        let backup = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|candidate| {
                candidate
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.starts_with("retype-corrupt-runtime-") && name.contains(".corrupt-")
                    })
            })
            .expect("corrupt file was kept");
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            "auto-switch = definitely\n"
        );
        let _ = std::fs::remove_file(&backup);
    }

    #[test]
    fn a_wrong_layout_word_is_switched_not_corrected() {
        let detector = dictionaries::detector_for_config(&Config::default());
        let mut agent =
            Agent::new_with_detector(retype_agent::exclusion::ExclusionSet::default(), detector);
        agent.set_active_layout("en");
        let mut action = AgentAction::None;
        for c in "ghbdtn ".chars() {
            action = agent.on_key(retype_platform::KeyEvent {
                key: match c {
                    ' ' => retype_platform::Key::Space,
                    _ => retype_platform::Key::Char(c),
                },
                pressed: true,
                ctrl: false,
                alt: false,
                shift: false,
                meta: false,
            });
        }
        assert!(
            matches!(action, AgentAction::Switch { ref target_language, .. } if target_language == "ru"),
            "unexpected action: {action:?}"
        );
    }

    #[test]
    fn the_daemon_detector_autocorrects_a_typo() {
        let detector = dictionaries::detector_for_config(&Config::default());
        let mut agent =
            Agent::new_with_detector(retype_agent::exclusion::ExclusionSet::default(), detector);
        agent.set_autocorrect_nearest(true);
        agent.set_active_layout("en");
        let mut action = AgentAction::None;
        for c in "teh ".chars() {
            action = agent.on_key(retype_platform::KeyEvent {
                key: retype_platform::Key::Char(c),
                pressed: true,
                ctrl: false,
                alt: false,
                shift: false,
                meta: false,
            });
        }
        assert!(
            matches!(action, AgentAction::Switch { ref converted, .. } if converted == "the "),
            "unexpected action: {action:?}"
        );
    }

    #[test]
    fn removes_data_directories_and_ignores_missing_ones() {
        let root = std::env::temp_dir().join(format!("retype-data-{}", std::process::id()));
        let present = root.join("present");
        std::fs::create_dir_all(&present).unwrap();
        std::fs::write(present.join("config.conf"), "sound = true\n").unwrap();
        let missing = root.join("missing");
        assert!(remove_user_data(&[present.clone(), missing.clone()]));
        assert!(!present.exists());
        assert!(!missing.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn settings_search_finds_keys_and_their_sections() {
        let find = |query: &str| matching_settings(query);
        assert!(find("clipboard-capacity")
            .iter()
            .any(|(section, key)| section == "Clipboard and diary" && key == "clipboard-capacity"));
        assert!(find("hotkey-toggle")
            .iter()
            .all(|(section, key)| section == "Hotkeys" && key.starts_with("hotkey-")));
        assert!(find("sound").iter().any(|(_, key)| key == "sound-switch"));
        assert!(find("mystery").is_empty());
        assert!(find("").is_empty());
    }

    #[test]
    fn updates_section_explains_manual_updates() {
        let mut config = Config::default();
        let mut dialogs = Scripted::new(vec![]);
        assert!(!edit_updates(&mut dialogs, &mut config));
        assert!(dialogs
            .prompts
            .iter()
            .any(|prompt| prompt.contains("installed manually")));
    }

    #[test]
    fn selection_is_saved_only_with_an_enabled_diary() {
        let mut diary = retype_core::diary::Diary::default();
        assert!(!record_selection(
            &mut diary,
            Some("hello world".into()),
            None,
            None
        ));
        diary.set_enabled(true);
        assert!(!record_selection(
            &mut diary,
            Some("   ".into()),
            None,
            None
        ));
        assert!(!record_selection(&mut diary, None, None, None));
        assert!(record_selection(
            &mut diary,
            Some("hello world".into()),
            Some("app"),
            Some("win")
        ));
        assert_eq!(diary.records().len(), 1);
        assert_eq!(diary.records()[0].application.as_deref(), Some("app"));
    }

    #[test]
    fn x11_forces_the_x11_backend() {
        assert!(matches!(
            parse_args(vec!["x11".into()]),
            Ok(Cli {
                command: Command::RunX11,
                ..
            })
        ));
        assert!(matches!(
            parse_args(vec!["run".into()]),
            Ok(Cli {
                command: Command::Run,
                ..
            })
        ));
    }

    #[test]
    fn convert_hotkeys_are_recognized() {
        assert!(is_convert_hotkey("convert-last-word"));
        assert!(is_convert_hotkey("convert-selection"));
        assert!(is_convert_hotkey("transliterate-selection"));
        assert!(!is_convert_hotkey("toggle-auto-switch"));
        assert!(!is_convert_hotkey("undo-conversion"));
    }

    #[test]
    fn url_encoding_escapes_reserved_characters() {
        assert_eq!(url_encode("hello world"), "hello+world");
        assert_eq!(
            url_encode("привет?"),
            "%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82%3F"
        );
        assert_eq!(url_encode("a-b_c.d~"), "a-b_c.d~");
    }

    #[test]
    fn pause_and_function_keys_are_default_chords() {
        let config = Config::default();
        let chord = |action: &str| {
            config
                .hotkeys
                .iter()
                .find(|(id, _)| id == action)
                .and_then(|(_, chord)| *chord)
                .unwrap_or_else(|| panic!("{action} has no default chord"))
        };
        assert!(chord("convert-last-word").matches(&Key::Pause, false, false, false, false));
        assert!(chord("convert-selection").matches(&Key::Pause, false, false, true, false));
        assert!(!chord("convert-selection").matches(&Key::Pause, false, false, false, false));
        let function: retype_platform::HotkeyChord = "ctrl-shift-f9".parse().expect("valid chord");
        assert!(function.matches(&Key::Function(9), true, false, true, false));
    }

    #[test]
    fn update_key_is_embedded_or_configured() {
        let mut config = Config::default();
        assert_eq!(update_key(&config).unwrap().len(), 32);
        config.update_key = "00".repeat(32);
        assert_eq!(update_key(&config).unwrap().len(), 32);
        config.update_key = "not hex".into();
        assert!(update_key(&config).is_err());
        config.update_key = "00".repeat(31);
        assert!(update_key(&config).is_err());
    }

    #[test]
    fn key_labels_hide_typed_characters() {
        assert_eq!(key_label(&Key::Char('п')), "Char");
        assert_eq!(key_label(&Key::Char('a')), "Char");
        assert_eq!(key_label(&Key::Space), "Space");
        assert_eq!(key_label(&Key::Function(9)), "Function");
        assert_eq!(key_label(&Key::Pause), "Pause");
    }

    #[test]
    fn battery_status_is_recognized() {
        assert!(battery_status_is_discharging("Discharging\n"));
        assert!(battery_status_is_discharging("discharging"));
        assert!(!battery_status_is_discharging("Charging"));
        assert!(!battery_status_is_discharging("Full"));
        assert!(!battery_status_is_discharging(""));
    }

    #[test]
    fn parses_ipc_commands() {
        assert_eq!(
            parse_ipc_command("switch-layout 1\n"),
            Some(IpcCommand::SwitchLayout("1".into()))
        );
        assert_eq!(
            parse_ipc_command("  switch-layout us  "),
            Some(IpcCommand::SwitchLayout("us".into()))
        );
        assert_eq!(parse_ipc_command("switch-layout "), None);
        assert_eq!(parse_ipc_command("quit"), Some(IpcCommand::Quit));
        assert_eq!(parse_ipc_command("restart\n"), Some(IpcCommand::Restart));
        assert_eq!(parse_ipc_command("settings"), Some(IpcCommand::Settings));
        assert_eq!(parse_ipc_command("reload"), Some(IpcCommand::Reload));
        assert_eq!(parse_ipc_command("quit now"), None);
    }

    #[test]
    fn deferred_coalesces_conversions() {
        let mut deferred = Deferred::new("ru".into(), "ghbdtn ", "привет ", None);
        for c in "rfr ".chars() {
            deferred.push(c);
        }
        deferred.apply("ru", "rfr ", "как ", None);
        assert!(deferred.valid);
        assert_eq!(deferred.raw, "ghbdtn rfr ");
        assert_eq!(deferred.converted, "привет как ");
    }

    #[test]
    fn deferred_mirrors_plain_text_and_backspace() {
        let mut deferred = Deferred::new("ru".into(), "ghbdtn ", "привет ", None);
        for c in "тут".chars() {
            deferred.push(c);
        }
        deferred.push('x');
        deferred.backspace();
        assert_eq!(deferred.raw, "ghbdtn тут");
        assert_eq!(deferred.converted, "привет тут");
    }

    #[test]
    fn deferred_invalidates_on_mismatch() {
        let mut deferred = Deferred::new("ru".into(), "abc ", "абв ", None);
        deferred.apply("ru", "xyz ", "?", None);
        assert!(!deferred.valid);
    }

    #[test]
    fn deferred_resumes_from_the_pasted_tail() {
        // The first run converts "ghbdtn " and the user starts the next word.
        let mut first = Deferred::new("ru".into(), "ghbdtn ", "привет ", None);
        first.push('r');
        assert_eq!(first.tail, "r");
        // The r was pasted unconverted, so the next run starts from it.
        let mut resumed = Deferred::resume("ru".into(), first.tail.clone());
        for c in "fr ".chars() {
            resumed.push(c);
        }
        resumed.apply("ru", "rfr ", "как ", None);
        assert!(resumed.valid);
        assert_eq!(resumed.raw, "rfr ");
        assert_eq!(resumed.converted, "как ");
    }

    #[test]
    fn deferred_tail_follows_backspace() {
        let mut resumed = Deferred::resume("ru".into(), "r".into());
        resumed.backspace();
        assert_eq!(resumed.raw, "");
        assert_eq!(resumed.tail, "");
    }

    #[test]
    fn diary_mirrors_switches_and_commits_on_enter() {
        let mut diary = retype_core::diary::Diary::default();
        diary.set_enabled(true);
        let mut capture = text_history::DiaryCapture::default();
        for c in "ghbdtn".chars() {
            feed_diary(&Key::Char(c), &AgentAction::None, &mut capture, &mut diary);
        }
        let switch = AgentAction::Switch {
            target_language: "ru".into(),
            typed: "ghbdtn ".into(),
            converted: "привет ".into(),
            early: false,
            cursor_from_end: None,
        };
        feed_diary(&Key::Space, &switch, &mut capture, &mut diary);
        for c in "rfr".chars() {
            feed_diary(&Key::Char(c), &AgentAction::None, &mut capture, &mut diary);
        }
        assert_eq!(capture.text(), "привет rfr");
        assert!(feed_diary(
            &Key::Enter,
            &AgentAction::None,
            &mut capture,
            &mut diary
        ));
        assert_eq!(diary.records().len(), 1);
        assert_eq!(diary.records()[0].text, "привет rfr");
        assert_eq!(capture.text(), "");
    }

    #[test]
    fn field_must_end_with_the_typed_text() {
        assert!(field_allows("ghbdtn ", "xx ghbdtn "));
        assert!(!field_allows("ghbdtn ", "xx hbdtn "));
        assert!(!field_allows("ghbdtn ", "xx ghbdtn"));
        assert!(!field_allows("ghbdtn ", "команда"));
    }

    #[test]
    fn syncs_layout_on_token_terminators() {
        assert!(needs_layout_sync(&Key::Space));
        assert!(needs_layout_sync(&Key::Enter));
        assert!(needs_layout_sync(&Key::Tab));
        assert!(needs_layout_sync(&Key::Char('&')));
        assert!(needs_layout_sync(&Key::Char(',')));
        assert!(!needs_layout_sync(&Key::Char('a')));
        assert!(!needs_layout_sync(&Key::Char(':')));
        assert!(!needs_layout_sync(&Key::Backspace));
    }
}
