// Retype desktop agent.
//
// Headless first: capture keys, decide with `retype-core`, replace text with
// `retype-agent`, and suppress the agent's own injected events.
// Included at the crate root by `main.rs` on Linux.

mod commands;
mod daemon;
mod field_text;
mod ibus;
mod input_access;
mod secure_input;
mod sound;
mod tray;

pub use retype_desktop::{dialogs, i18n, secure_text, settings, text_history, viewers};

use retype_config::dictionaries;

use commands::*;
use daemon::*;
use settings::*;

use std::path::PathBuf;
use std::process::ExitCode;

use retype_linux::session::{DisplayServer, SessionInfo};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const BUILD: &str = env!("RETYPE_BUILD");

enum Command {
    Run,
    RunX11,
    RunWayland,
    IbusEngine,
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

fn finish_agent_run(result: Result<(), Box<dyn std::error::Error>>) -> ExitCode {
    match result {
        Ok(()) => {
            if take_restart_requested() {
                match exec_restart() {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(error) => {
                        eprintln!("retype: {error}");
                        ExitCode::FAILURE
                    }
                }
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(error) => {
            eprintln!("retype: {error}");
            ExitCode::FAILURE
        }
    }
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
    // Restore default SIGPIPE so piping `retype --diagnose` into `head`
    // exits quietly instead of panicking on a BrokenPipe in println!.
    // SAFETY: `SIG_DFL` is a valid signal disposition for SIGPIPE.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    match raw_args.first().map(String::as_str) {
        Some("--ui-text") => return viewers::run_ui_text_child(&raw_args[1..]),
        Some("--ui-confirm") => {
            return if viewers::run_ui_confirm_child() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            };
        }
        _ => {}
    }
    let cli = match parse_args(raw_args) {
        Ok(cli) => cli,
        Err(error) => {
            eprintln!("retype: {error}\n");
            print_help();
            return ExitCode::FAILURE;
        }
    };
    retype_desktop::set_config_path(cli.config_path.as_deref());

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
            finish_agent_run(result)
        }
        Command::RunX11 => finish_agent_run(run(cli.config_path.as_deref())),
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
            finish_agent_run(result)
        }
        Command::IbusEngine => match ibus::run(&cli.positionals) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("retype: {error}");
                ExitCode::FAILURE
            }
        },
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
        Command::Update => {
            retype_update::run_update_command(&cli.positionals, cli.config_path.as_deref(), VERSION)
        }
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
        Command::Settings => run_settings(
            cli.config_path.as_deref(),
            cli.positionals.first().map(String::as_str),
        ),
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
    let mut command_chosen = false;
    while index < args.len() {
        let token = args[index].as_str();
        if token == "--config" {
            index += 1;
            let path = args
                .get(index)
                .ok_or_else(|| "`--config` needs a path".to_string())?;
            cli.config_path = Some(PathBuf::from(path));
            index += 1;
            continue;
        }
        if let Some(path) = token.strip_prefix("--config=") {
            if path.is_empty() {
                return Err("`--config` needs a path".to_string());
            }
            cli.config_path = Some(PathBuf::from(path));
            index += 1;
            continue;
        }
        if !command_chosen {
            let selected = match token {
                "run" => Command::Run,
                "x11" | "--x11" => Command::RunX11,
                "wayland" | "--wayland-input" => Command::RunWayland,
                "ibus-engine" => {
                    cli.command = Command::IbusEngine;
                    cli.positionals.extend(args[index + 1..].iter().cloned());
                    break;
                }
                "convert" => Command::Convert,
                "detect" => Command::Detect,
                "translit" => Command::Translit,
                "case" => Command::InvertCase,
                "number" => Command::Number,
                "clipboard" => Command::Clipboard,
                "history" => Command::History,
                "diary" => Command::Diary,
                "config" => Command::Config,
                "rules" => Command::Rules,
                "snippets" => Command::Snippets,
                "suggestions" => Command::Suggestions,
                "input-access" => Command::InputAccess,
                "layout" => Command::Layout,
                "layouts" => Command::Layouts,
                "update" => Command::Update,
                "reload" => Command::Reload,
                "data" => Command::Data,
                "sound" => Command::Sound,
                "search" => Command::Search,
                "verify" => Command::Verify,
                "words" => Command::Words,
                "--settings" | "settings" => Command::Settings,
                "--diagnose" | "diagnose" => Command::Diagnose,
                "--autostart-enable" | "autostart-enable" => Command::AutostartEnable,
                "--autostart-disable" | "autostart-disable" => Command::AutostartDisable,
                "--autostart-status" | "autostart-status" => Command::AutostartStatus,
                "--version" | "version" => Command::Version,
                "--help" | "help" | "-h" => Command::Help,
                other => return Err(format!("unknown argument `{other}`")),
            };
            cli.command = selected;
            command_chosen = true;
            index += 1;
            continue;
        }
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
                | Command::Settings
        ) {
            cli.positionals.push(token.to_string());
            index += 1;
        } else {
            return Err(format!("unknown argument `{token}`"));
        }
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
    retype --settings [section] [--config PATH]
                                  open the desktop settings window, at a
                                  section (General, Hotkeys, About, ...)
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
    retype update check           check the signed update manifest (needs
                                  update-check = true; no network when disabled)
    retype update download [dir]  download the newer package and verify SHA-256
    retype update verify <manifest> <file>
                                  verify a manifest signature and package hash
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
    use super::*;
    use retype_agent::{Agent, AgentAction};
    use retype_config::Config;
    use retype_platform::Key;

    #[test]
    fn subcommand_words_inside_positionals_do_not_switch_command() {
        for (args, expected_pos) in [
            (vec!["config", "get", "diary"], vec!["get", "diary"]),
            (
                vec!["config", "set", "diary", "true"],
                vec!["set", "diary", "true"],
            ),
            (vec!["convert", "en", "diary"], vec!["en", "diary"]),
            (
                vec!["search", "history", "of", "config"],
                vec!["history", "of", "config"],
            ),
            (vec!["diary", "search", "config"], vec!["search", "config"]),
        ] {
            let argv: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
            let cli = parse_args(argv).unwrap();
            assert_eq!(
                cli.positionals, expected_pos,
                "positionals must not be reparsed as subcommands"
            );
        }
        let cli = parse_args(vec![
            "--config".into(),
            "/tmp/retype-test.conf".into(),
            "config".into(),
            "get".into(),
            "search".into(),
        ])
        .unwrap();
        assert!(matches!(cli.command, Command::Config));
        assert_eq!(
            cli.config_path,
            Some(PathBuf::from("/tmp/retype-test.conf"))
        );
        assert_eq!(cli.positionals, vec!["get", "search"]);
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
    fn corrupt_runtime_config_fails_closed_and_keeps_the_file() {
        let path = std::env::temp_dir().join(format!(
            "retype-corrupt-runtime-{}.conf",
            std::process::id()
        ));
        std::fs::write(&path, "auto-switch = definitely\n").unwrap();
        let config = load_runtime_config(Some(&path));
        let expected = Config {
            auto_switch: false,
            ..Config::default()
        };
        assert_eq!(config, expected);
        assert!(!config.auto_switch);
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
    fn pause_and_function_keys_parse_as_chords() {
        // Nothing is bound by default: a global chord steals the key from
        // every application, so the user opts in.
        let config = Config::default();
        assert!(config.hotkeys.iter().all(|(_, chord)| chord.is_none()));
        let pause: retype_platform::HotkeyChord = "pause".parse().expect("valid chord");
        assert!(pause.matches(&Key::Pause, false, false, false, false));
        let shift_pause: retype_platform::HotkeyChord = "shift+pause".parse().expect("valid chord");
        assert!(shift_pause.matches(&Key::Pause, false, false, true, false));
        assert!(!shift_pause.matches(&Key::Pause, false, false, false, false));
        let function: retype_platform::HotkeyChord = "ctrl-shift-f9".parse().expect("valid chord");
        assert!(function.matches(&Key::Function(9), true, false, true, false));
    }

    #[test]
    fn update_key_is_embedded_or_configured() {
        let mut config = Config::default();
        assert_eq!(retype_update::update_key(&config).unwrap().len(), 32);
        config.update_key = "00".repeat(32);
        assert_eq!(retype_update::update_key(&config).unwrap().len(), 32);
        config.update_key = "not hex".into();
        assert!(retype_update::update_key(&config).is_err());
        config.update_key = "00".repeat(31);
        assert!(retype_update::update_key(&config).is_err());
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
        assert_eq!(
            parse_ipc_command("settings"),
            Some(IpcCommand::Settings(None))
        );
        assert_eq!(
            parse_ipc_command("settings about"),
            Some(IpcCommand::Settings(Some("about".into())))
        );
        assert_eq!(parse_ipc_command("reload"), Some(IpcCommand::Reload));
        assert_eq!(parse_ipc_command("quit now"), None);
    }

    #[test]
    fn deferred_coalesces_conversions() {
        let mut deferred = Deferred::new("ru".into(), "ghbdtn ", "привет ", None, false);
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
        let mut deferred = Deferred::new("ru".into(), "ghbdtn ", "привет ", None, false);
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
        let mut deferred = Deferred::new("ru".into(), "abc ", "абв ", None, false);
        deferred.apply("ru", "xyz ", "?", None);
        assert!(!deferred.valid);
    }

    #[test]
    fn deferred_resumes_from_the_pasted_tail() {
        // The first run converts "ghbdtn " and the user starts the next word.
        let mut first = Deferred::new("ru".into(), "ghbdtn ", "привет ", None, false);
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
    fn a_lagging_field_is_retried_but_a_moved_caret_is_not() {
        // The accessibility client may still be behind the keys.
        assert!(field_lags("ghbdtn ", "ghbdt"));
        assert!(field_lags("ghbdtn ", "ghbdtn"));
        assert!(field_lags("ghbdtn ", "xx ghbdt"));
        // Anything else means the caret is somewhere else.
        assert!(!field_lags("ghbdtn ", "ghbdtn x"));
        assert!(!field_lags("ghbdtn ", "команда"));
        assert!(!field_lags("ghbdtn ", "hello "));
        assert!(!field_lags("ghbdtn ", ""));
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
