//! Retype desktop agent.
//!
//! Headless first: capture keys, decide with `retype-core`, replace text with
//! `retype-agent`, and suppress the agent's own injected events.

mod dictionaries;
mod field_text;
mod i18n;
mod input_access;
mod secure_input;
mod secure_text;
mod sound;
mod text_history;
mod tray;
mod update;

use std::collections::VecDeque;
use std::error::Error;
use std::path::PathBuf;
use std::process::{Command as ProcessCommand, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use retype_agent::SelectionTool;
use retype_agent::{
    Agent, AgentAction, ExclusionKind, ExclusionSet, KeySignature, LayoutMemory, ReplacementConfig,
    ReplacementExecutor, ReplacementOutcome, ReplacementRequest, SyntheticGuard,
};
use retype_config::suggestions::Suggestions;
use retype_config::{Config, SnippetEntry, UiLanguage};
use retype_core::layout::LayoutPair;
use retype_core::learning::Suggestion;
use retype_core::prelude::{MatchMode, Rule, RuleAction, RuleSet, Snippet, SnippetSet};
use retype_linux::session::{DisplayServer, SessionInfo};
use retype_linux::{X11Event, X11Platform};
use retype_platform::{
    AppContextProvider, Clipboard as _, InjectionMode, Key, LayoutController, LayoutInfo,
    LayoutSwitchShortcut, PasteShortcut, Result as PlatformResult, SecureInputProvider,
    TextInjector,
};
use retype_wayland::WaylandInput;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const BUILD: &str = env!("RETYPE_BUILD");

enum Command {
    Run,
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
    Settings,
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
        Command::Convert => run_text_command(true, &cli.positionals),
        Command::Detect => run_text_command(false, &cli.positionals),
        Command::Translit => run_tool_command("translit", &cli.positionals),
        Command::InvertCase => run_tool_command("case", &cli.positionals),
        Command::Number => run_tool_command("number", &cli.positionals),
        Command::Clipboard => run_clipboard_command(&cli.positionals),
        Command::History => {
            text_history::run_history_command(&cli.positionals, cli.config_path.as_deref())
        }
        Command::Diary => text_history::run_diary_command(&cli.positionals),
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
            "run" | "x11" | "--x11" => cli.command = Command::Run,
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
                        | Command::Data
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
    retype convert <en|ru> <text>
                                  convert text between layouts
    retype detect <en|ru> <text>
                                  decide whether text should switch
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

fn run_text_command(convert: bool, args: &[String]) -> ExitCode {
    let Some(from) = args.first() else {
        eprintln!("retype: expected a layout (en or ru) and text");
        return ExitCode::FAILURE;
    };
    let text = args[1..].join(" ");
    if text.is_empty() {
        eprintln!("retype: expected text");
        return ExitCode::FAILURE;
    }
    let result = if convert {
        retype_agent::text::convert(from, &text)
    } else {
        retype_agent::text::detect_with(&dictionaries::detector(), from, &text)
    };
    match result {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("retype: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run_tool_command(kind: &str, args: &[String]) -> ExitCode {
    match retype_agent::text::run_tool(kind, args) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("retype: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run_clipboard_command(args: &[String]) -> ExitCode {
    use retype_agent::clipboard::{transform, ClipboardTool};

    let tool = match args.first().map(String::as_str) {
        Some("convert") => ClipboardTool::Convert,
        Some("translit") => ClipboardTool::Transliterate,
        Some("case") => ClipboardTool::Case,
        _ => {
            eprintln!("retype: clipboard needs convert, translit, or case");
            return ExitCode::FAILURE;
        }
    };
    let mut platform = match X11Platform::connect() {
        Ok(platform) => platform,
        Err(error) => {
            eprintln!("retype: {error}");
            return ExitCode::FAILURE;
        }
    };
    let text = match platform.get_text() {
        Ok(Some(text)) => text,
        Ok(None) => {
            eprintln!("retype: clipboard has no text");
            return ExitCode::FAILURE;
        }
        Err(error) => {
            eprintln!("retype: {error}");
            return ExitCode::FAILURE;
        }
    };
    let from = platform
        .active_layout()
        .ok()
        .and_then(|layout| layout.language);
    match transform(tool, &text, from.as_deref()) {
        Ok(converted) => match platform.set_text(&converted) {
            Ok(()) => {
                println!("{converted}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("retype: {error}");
                ExitCode::FAILURE
            }
        },
        Err(error) => {
            eprintln!("retype: {error}");
            ExitCode::FAILURE
        }
    }
}

fn zenity_output(args: &[&str]) -> Option<String> {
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
const SETTINGS_SECTIONS: &[&str] = &[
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
fn run_settings(path: Option<&std::path::Path>) -> ExitCode {
    if std::env::var_os("RETYPE_SETTINGS_DIRECT").is_none()
        && retype_startup::instance::send_command("settings")
    {
        return ExitCode::SUCCESS;
    }
    run_settings_window(path)
}

/// Section that edits a configuration key.
fn section_for_key(key: &str) -> &'static str {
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
fn matching_settings(query: &str) -> Vec<(String, String)> {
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

fn run_settings_window(path: Option<&std::path::Path>) -> ExitCode {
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

fn zenity_args(args: &[String]) -> Option<String> {
    let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
    zenity_output(&borrowed)
}

fn zenity_checklist(text: &str, items: &[(String, bool)]) -> Option<Vec<String>> {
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

fn zenity_radio(text: &str, items: &[(String, bool)]) -> Option<String> {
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

fn zenity_entry(text: &str, value: &str) -> Option<String> {
    zenity_args(&[
        "--entry".to_string(),
        "--title=Retype Settings".to_string(),
        format!("--text={text}"),
        format!("--entry-text={value}"),
    ])
}

fn zenity_info(text: &str) {
    let _ = ProcessCommand::new("zenity")
        .args([
            "--info",
            "--title=Retype Settings",
            &format!("--text={text}"),
        ])
        .status();
}

fn zenity_confirm(text: &str) -> bool {
    ProcessCommand::new("zenity")
        .args([
            "--question",
            "--title=Retype Settings",
            &format!("--text={text}"),
        ])
        .status()
        .is_ok_and(|status| status.success())
}

fn zenity_file(save: bool, text: &str) -> Option<String> {
    let mut args = vec!["--file-selection".to_string(), format!("--title={text}")];
    if save {
        args.push("--save".to_string());
        args.push("--confirm-overwrite".to_string());
    }
    zenity_args(&args)
}

/// Dialogs the settings window needs, so the flows are testable without a GUI.
trait SettingsDialogs {
    fn radio(&mut self, text: &str, items: &[(String, bool)]) -> Option<String>;
    fn checklist(&mut self, text: &str, items: &[(String, bool)]) -> Option<Vec<String>>;
    fn entry(&mut self, text: &str, value: &str) -> Option<String>;
    fn info(&mut self, text: &str);
    fn confirm(&mut self, text: &str) -> bool;
    fn file(&mut self, save: bool, text: &str) -> Option<String>;
}

/// The real dialogs, drawn with zenity.
struct Zenity;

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

fn selected(items: &[String], key: &str) -> bool {
    items.iter().any(|item| item == key)
}

fn edit_general(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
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

fn edit_layouts(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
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

fn rule_line(rule: &retype_config::RuleEntry) -> String {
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

fn edit_rules(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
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

fn edit_exclusions(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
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

fn edit_hotkeys(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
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

fn snippet_line(snippet: &SnippetEntry) -> String {
    format!("{} => {}", snippet.trigger, snippet.replacement)
}

fn edit_snippets(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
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

fn edit_suggestions(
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

fn edit_history(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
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

fn edit_feedback(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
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
fn sound_file_is_valid(path: &str) -> bool {
    std::fs::read(path)
        .map(|bytes| bytes.len() > 44 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE")
        .unwrap_or(false)
}

fn edit_sound_events(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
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

fn edit_updates(dialogs: &mut dyn SettingsDialogs, config: &mut Config) -> bool {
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

fn edit_troubleshooting(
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

fn run_config_command(args: &[String], path: Option<&std::path::Path>) -> ExitCode {
    let mut config = match Config::load(path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("retype: {error}");
            return ExitCode::FAILURE;
        }
    };
    match args.first().map(String::as_str) {
        Some("list") | None => {
            print!("{}", config.to_text());
            ExitCode::SUCCESS
        }
        Some("get") => {
            let Some(key) = args.get(1) else {
                eprintln!("retype: `config get` needs a key");
                return ExitCode::FAILURE;
            };
            match config.get(key) {
                Some(value) => {
                    println!("{value}");
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("retype: `{key}` is not a scalar setting; use `config list`");
                    ExitCode::FAILURE
                }
            }
        }
        Some("set") => {
            let (Some(key), Some(value)) = (args.get(1), args.get(2)) else {
                eprintln!("retype: `config set` needs a key and a value");
                return ExitCode::FAILURE;
            };
            if let Err(error) = config.set(key, value) {
                eprintln!("retype: {error}");
                return ExitCode::FAILURE;
            }
            match config.save(path) {
                Ok(saved) => {
                    println!("saved: {}", saved.display());
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("export") => {
            let text = config.to_text();
            match args.get(1) {
                Some(path) => match std::fs::write(path, text) {
                    Ok(()) => {
                        println!("exported: {path}");
                        ExitCode::SUCCESS
                    }
                    Err(error) => {
                        eprintln!("retype: {path}: {error}");
                        ExitCode::FAILURE
                    }
                },
                None => {
                    print!("{text}");
                    ExitCode::SUCCESS
                }
            }
        }
        Some("import") => {
            let Some(file) = args.get(1) else {
                eprintln!("retype: `config import` needs a file");
                return ExitCode::FAILURE;
            };
            let text = match std::fs::read_to_string(file) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("retype: {file}: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let imported = match Config::parse(&text) {
                Ok(imported) => imported,
                Err(error) => {
                    eprintln!("retype: {file}: {error}");
                    return ExitCode::FAILURE;
                }
            };
            if !confirm(args, "Importing replaces the current settings.") {
                println!("cancelled");
                return ExitCode::SUCCESS;
            }
            match imported.save(path) {
                Ok(saved) => {
                    println!("imported into: {}", saved.display());
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("reset") => {
            if !confirm(args, "Reset every setting to its default?") {
                println!("cancelled");
                return ExitCode::SUCCESS;
            }
            match Config::default().save(path) {
                Ok(saved) => {
                    println!("reset: {}", saved.display());
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some(other) => {
            eprintln!("retype: unknown config command `{other}`");
            ExitCode::FAILURE
        }
    }
}

fn run_rules_command(args: &[String], path: Option<&std::path::Path>) -> ExitCode {
    let mut config = match Config::load(path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("retype: {error}");
            return ExitCode::FAILURE;
        }
    };
    match args.first().map(String::as_str) {
        Some("list") | None => {
            if config.rules.is_empty() {
                println!("no rules");
            }
            for rule in &config.rules {
                let mode = match rule.mode {
                    retype_core::MatchMode::Exact => "exact",
                    retype_core::MatchMode::Prefix => "prefix",
                    retype_core::MatchMode::Contains => "contains",
                };
                let action = match rule.action {
                    retype_core::RuleAction::Convert => "convert",
                    retype_core::RuleAction::DoNotConvert => "deny",
                };
                let case = if rule.case_sensitive {
                    "sensitive"
                } else {
                    "insensitive"
                };
                println!(
                    "{} {} => {}, {}, {}, priority={}",
                    if rule.enabled { "on " } else { "off" },
                    rule.pattern,
                    action,
                    mode,
                    case,
                    rule.priority
                );
            }
            ExitCode::SUCCESS
        }
        Some("add") => {
            let text = args[1..].join(" ");
            if text.is_empty() || !text.contains("=>") {
                eprintln!(
                    "retype: expected `retype rules add <pattern> => deny|convert, exact|prefix|contains, ...`"
                );
                return ExitCode::FAILURE;
            }
            if let Err(error) = config.set("rule", &text) {
                eprintln!("retype: {error}");
                return ExitCode::FAILURE;
            }
            save_config(&config, path)
        }
        Some("remove") | Some("enable") | Some("disable") => {
            let command = args[0].as_str();
            let Some(pattern) = args.get(1) else {
                eprintln!("retype: `rules {command}` needs a pattern");
                return ExitCode::FAILURE;
            };
            let Some(index) = config
                .rules
                .iter()
                .position(|rule| rule.pattern.eq_ignore_ascii_case(pattern))
            else {
                eprintln!("retype: no rule `{pattern}`");
                return ExitCode::FAILURE;
            };
            match command {
                "remove" => {
                    config.rules.remove(index);
                }
                "enable" => config.rules[index].enabled = true,
                "disable" => config.rules[index].enabled = false,
                _ => unreachable!(),
            }
            save_config(&config, path)
        }
        Some(other) => {
            eprintln!("retype: unknown rules command `{other}`");
            ExitCode::FAILURE
        }
    }
}

fn run_snippets_command(args: &[String], path: Option<&std::path::Path>) -> ExitCode {
    let mut config = match Config::load(path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("retype: {error}");
            return ExitCode::FAILURE;
        }
    };
    let find = |config: &Config, trigger: &str| {
        config
            .snippets
            .iter()
            .position(|snippet| snippet.trigger.eq_ignore_ascii_case(trigger))
    };
    match args.first().map(String::as_str) {
        Some("list") | None => {
            if config.snippets.is_empty() {
                println!("no snippets");
            }
            for snippet in &config.snippets {
                println!(
                    "{} {} => {}",
                    if snippet.enabled { "on " } else { "off" },
                    snippet.trigger,
                    snippet.replacement
                );
            }
            ExitCode::SUCCESS
        }
        Some("add") => {
            let text = args[1..].join(" ");
            let Some((trigger, replacement)) = text.split_once("=>") else {
                eprintln!("retype: expected `retype snippets add <trigger> => <replacement>`");
                return ExitCode::FAILURE;
            };
            let (trigger, replacement) = (trigger.trim(), replacement.trim());
            if trigger.is_empty() || replacement.is_empty() {
                eprintln!("retype: the snippet trigger and replacement cannot be empty");
                return ExitCode::FAILURE;
            }
            if find(&config, trigger).is_some() {
                eprintln!("retype: snippet `{trigger}` already exists");
                return ExitCode::FAILURE;
            }
            config.snippets.push(SnippetEntry {
                trigger: trigger.to_string(),
                replacement: replacement.to_string(),
                enabled: true,
            });
            save_config(&config, path)
        }
        Some("remove") | Some("enable") | Some("disable") => {
            let command = args[0].as_str();
            let Some(trigger) = args.get(1) else {
                eprintln!("retype: `snippets {command}` needs a trigger");
                return ExitCode::FAILURE;
            };
            let Some(index) = find(&config, trigger) else {
                eprintln!("retype: no snippet `{trigger}`");
                return ExitCode::FAILURE;
            };
            match command {
                "remove" => {
                    config.snippets.remove(index);
                }
                // enable and disable
                _ => config.snippets[index].enabled = command == "enable",
            }
            save_config(&config, path)
        }
        Some(other) => {
            eprintln!("retype: unknown snippets command `{other}`");
            ExitCode::FAILURE
        }
    }
}

fn save_config(config: &Config, path: Option<&std::path::Path>) -> ExitCode {
    match config.save(path) {
        Ok(saved) => {
            println!("saved: {}", saved.display());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("retype: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run_suggestions_command(args: &[String], path: Option<&std::path::Path>) -> ExitCode {
    let mut list = Suggestions::load();
    match args.first().map(String::as_str) {
        Some("list") | None => {
            if list.is_empty() {
                println!("no suggestions");
            }
            for item in list.items() {
                println!("{item}");
            }
            ExitCode::SUCCESS
        }
        Some("accept") => {
            let Some(word) = args.get(1) else {
                eprintln!("retype: `suggestions accept` needs a word");
                return ExitCode::FAILURE;
            };
            if !list.remove(word) {
                eprintln!("retype: `{word}` is not a pending suggestion");
                return ExitCode::FAILURE;
            }
            let mut config = match Config::load(path) {
                Ok(config) => config,
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            };
            if let Err(error) = config.set("no-switch", word) {
                eprintln!("retype: {error}");
                return ExitCode::FAILURE;
            }
            if let Err(error) = config.save(path) {
                eprintln!("retype: {error}");
                return ExitCode::FAILURE;
            }
            if let Err(error) = list.save() {
                eprintln!("retype: {error}");
                return ExitCode::FAILURE;
            }
            println!("accepted: {word}");
            ExitCode::SUCCESS
        }
        Some("dismiss") => {
            let Some(word) = args.get(1) else {
                eprintln!("retype: `suggestions dismiss` needs a word");
                return ExitCode::FAILURE;
            };
            if !list.remove(word) {
                eprintln!("retype: `{word}` is not a pending suggestion");
                return ExitCode::FAILURE;
            }
            if let Err(error) = list.save() {
                eprintln!("retype: {error}");
                return ExitCode::FAILURE;
            }
            println!("dismissed: {word}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("retype: unknown suggestions command `{other}`");
            ExitCode::FAILURE
        }
    }
}

fn run_input_access_command(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("status") | None => {
            print!("{}", input_access::InputAccessStatus::detect().summary());
            ExitCode::SUCCESS
        }
        Some("rules") => {
            print!("{}", input_access::RULE);
            ExitCode::SUCCESS
        }
        Some("request") => {
            let prompt = format!(
                "This will install {} and grant your user access to keyboard \
                 input and /dev/uinput.\nThis is equivalent to keylogger-level access. \
                 Use `retype input-access revoke` to remove it.",
                input_access::RULE_PATH
            );
            if !confirm(args, &prompt) {
                println!("cancelled");
                return ExitCode::SUCCESS;
            }
            match input_access::request() {
                Ok(()) => {
                    println!("installed: {}", input_access::RULE_PATH);
                    println!(
                        "Access applies to the active session; re-login if it is still denied."
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("revoke") => {
            if !confirm(
                args,
                "This will remove the Retype udev rule and revoke input access.",
            ) {
                println!("cancelled");
                return ExitCode::SUCCESS;
            }
            match input_access::revoke() {
                Ok(()) => {
                    println!("removed: {}", input_access::RULE_PATH);
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some(other) => {
            eprintln!("retype: unknown input-access command `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// Ask for input access right away when an explicit feature needs it.
fn ensure_input_access() -> bool {
    if input_access::InputAccessStatus::detect().is_ready() {
        return true;
    }
    let prompt = format!(
        "Retype needs access to keyboard input and /dev/uinput for this feature.\n\
         This will install {} (keylogger-level access; revoke with \
         `retype input-access revoke`).",
        input_access::RULE_PATH
    );
    if !confirm(&[], &prompt) {
        return false;
    }
    match input_access::request() {
        Ok(()) => {
            println!("installed: {}", input_access::RULE_PATH);
            println!("Access applies to the active session; re-login if it is still denied.");
            input_access::InputAccessStatus::detect().is_ready()
        }
        Err(error) => {
            eprintln!("retype: {error}");
            false
        }
    }
}

fn confirm(args: &[String], prompt: &str) -> bool {
    if args.iter().any(|arg| arg == "--yes" || arg == "yes") {
        return true;
    }
    println!("{prompt}\nContinue? [y/N]");
    let mut answer = String::new();
    if std::io::stdin().read_line(&mut answer).is_err() {
        return false;
    }
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

fn diagnose(config_path: Option<&std::path::Path>) -> ExitCode {
    let session = SessionInfo::detect();
    println!("retype {VERSION} (build {BUILD})");
    println!("session: {}", session.summary());
    println!("display server: {:?}", session.display_server);
    println!("x11 display: {:?}", session.x11_display);
    println!(
        "global input: {}",
        if session.supports_global_input() {
            "available"
        } else {
            "limited"
        }
    );
    print!("{}", input_access::InputAccessStatus::detect().summary());
    println!(
        "global shortcuts portal: {}",
        if retype_wayland::portal::available() {
            "available"
        } else {
            "unavailable"
        }
    );

    println!(
        "autostart: {}",
        if retype_startup::is_enabled() {
            "enabled"
        } else {
            "disabled"
        }
    );

    let config = Config::load(config_path);
    match &config {
        Ok(config) => {
            println!("config: loaded (auto-switch: {})", config.auto_switch);
            println!("exclusions: {}", config.exclusions.len());
        }
        Err(error) => println!("config: error: {error}"),
    }

    if session.has_x11() {
        match X11Platform::connect() {
            Ok(platform) => {
                println!("x11 backend: connected");
                match platform.layouts() {
                    Ok(layouts) => {
                        for (index, layout) in layouts.iter().enumerate() {
                            println!(
                                "layout {index}: {} [{}]",
                                layout.name,
                                layout.language.as_deref().unwrap_or("?")
                            );
                        }
                    }
                    Err(error) => println!("layouts: error: {error}"),
                }
                // On Wayland the XWayland group lags behind the compositor,
                // so report the compositor's own choice when it is known.
                let compositor_group = if session.display_server == DisplayServer::Wayland {
                    retype_wayland::layout_group::current_group()
                } else {
                    None
                };
                match compositor_group {
                    Some(group) => {
                        match platform.layouts().ok().and_then(|l| l.get(group).cloned()) {
                            Some(layout) => {
                                println!(
                                    "active layout: {} ({}) [compositor]",
                                    layout.name, layout.id
                                )
                            }
                            None => println!("active layout: unknown group {group}"),
                        }
                    }
                    None => match platform.active_layout() {
                        Ok(layout) => println!("active layout: {} ({})", layout.name, layout.id),
                        Err(error) => println!("active layout: error: {error}"),
                    },
                }
                match platform.active_layout() {
                    Ok(layout) => println!("x11 group layout: {} ({})", layout.name, layout.id),
                    Err(error) => println!("x11 group layout: error: {error}"),
                }
            }
            Err(error) => println!("x11 backend: unavailable: {error}"),
        }
    } else {
        println!("x11 backend: no display");
    }
    ExitCode::SUCCESS
}

/// Take the single-instance lock, or stop quietly when another agent runs.
fn claim_instance() -> Result<Option<retype_startup::instance::InstanceGuard>, Box<dyn Error>> {
    match retype_startup::instance::InstanceGuard::acquire() {
        Ok(guard) => Ok(Some(guard)),
        Err(retype_startup::instance::InstanceError::AlreadyRunning) => {
            eprintln!("retype: another instance is already running");
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

/// A command sent to the running daemon over its instance socket.
#[derive(Clone, Debug, PartialEq, Eq)]
enum IpcCommand {
    /// Switch to the layout with this id.
    SwitchLayout(String),
    /// Stop cleanly, releasing the grab and any held key.
    Quit,
    /// Quit and start a fresh daemon with the same arguments.
    Restart,
    /// Re-read the configuration and apply the hot-reloadable settings.
    Reload,
    /// Check for a newer version in the background.
    UpdateCheck,
    /// Open the settings window as a child of the running daemon.
    Settings,
}

/// How long the daemon waits for a key before checking commands again.
const COMMAND_POLL: Duration = Duration::from_millis(200);

/// Slower wake-ups while the machine runs on battery.
const COMMAND_POLL_BATTERY: Duration = Duration::from_millis(1000);

/// How often the battery state is re-read.
const POWER_CHECK: Duration = Duration::from_secs(60);

/// Whether a power-supply status means the machine runs on battery.
fn battery_status_is_discharging(status: &str) -> bool {
    status.trim().eq_ignore_ascii_case("Discharging")
}

/// Whether any battery is discharging right now.
fn on_battery() -> bool {
    let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else {
        return false;
    };
    entries.flatten().any(|entry| {
        std::fs::read_to_string(entry.path().join("status"))
            .is_ok_and(|status| battery_status_is_discharging(&status))
    })
}

/// Cached battery state, so the sysfs tree is not read on every wake-up.
struct PowerState {
    on_battery: bool,
    checked: Instant,
}

impl PowerState {
    fn new() -> Self {
        Self {
            on_battery: on_battery(),
            checked: Instant::now(),
        }
    }

    /// How long to wait before the next command check.
    fn poll_interval(&mut self) -> Duration {
        if self.checked.elapsed() >= POWER_CHECK {
            self.on_battery = on_battery();
            self.checked = Instant::now();
        }
        if self.on_battery {
            COMMAND_POLL_BATTERY
        } else {
            COMMAND_POLL
        }
    }
}

/// Directories holding this user's Retype data.
fn user_data_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(config) = retype_config::default_path() {
        if let Some(dir) = config.parent() {
            paths.push(dir.to_path_buf());
        }
    }
    if let Some(dir) = retype_config::data_dir() {
        paths.push(dir);
    }
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")));
    if let Some(cache) = cache {
        paths.push(cache.join("retype"));
    }
    paths
}

/// Remove the given data directories. Returns false on a real error.
fn remove_user_data(paths: &[PathBuf]) -> bool {
    let mut ok = true;
    for path in paths {
        match std::fs::remove_dir_all(path) {
            Ok(()) => println!("removed: {}", path.display()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                eprintln!("retype: {}: {error}", path.display());
                ok = false;
            }
        }
    }
    ok
}

/// `retype data status|delete`
fn run_data_command(args: &[String]) -> ExitCode {
    let paths = user_data_paths();
    match args.first().map(String::as_str) {
        Some("status") => {
            for path in &paths {
                let state = if path.exists() { "present" } else { "absent" };
                println!("{state}: {}", path.display());
            }
            ExitCode::SUCCESS
        }
        Some("delete") | None => {
            if !confirm(args, "Delete all Retype data (settings, history, diary)?") {
                return ExitCode::SUCCESS;
            }
            if remove_user_data(&paths) {
                println!("settings return to defaults on the next start");
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some(other) => {
            eprintln!("retype: unknown data action `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// Whether a hotkey is a text-conversion action that can have nothing to do.
fn is_convert_hotkey(id: &str) -> bool {
    id.starts_with("convert") || id.contains("selection")
}

/// Briefly say that a hotkey had nothing to convert, without blocking input.
fn report_unavailable(action: &str) {
    notify_user(&format!("Nothing to convert for {action}"));
}

/// Percent-encode text for a URL query.
fn url_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Open the configured search URL for some selected text.
fn search_for(text: Option<String>, search_url: &str) {
    let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
        notify_user("Nothing selected to search");
        return;
    };
    let url = search_url.replace("{query}", &url_encode(text.trim()));
    if let Err(error) = ProcessCommand::new("xdg-open")
        .arg(&url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        eprintln!("retype: cannot open {url}: {error}");
    }
}

/// Brief, non-blocking message to the user.
fn notify_user(message: &str) {
    let notified = ProcessCommand::new("notify-send")
        .args(["--app-name=Retype", "--expire-time=1500", "Retype", message])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok();
    if !notified {
        sound::play(sound::SoundEvent::Cancelled);
    }
}

/// Record selected text in the diary.
///
/// Returns false when there is nothing to save or the diary is disabled.
fn record_selection(
    diary: &mut retype_core::diary::Diary,
    selection: Option<String>,
    application: Option<&str>,
    window: Option<&str>,
) -> bool {
    let Some(text) = selection.filter(|text| !text.trim().is_empty()) else {
        return false;
    };
    if !diary.enabled() {
        return false;
    }
    diary.record(text_history::now_secs(), application, window, &text);
    true
}

/// Read an update manifest from a local path or an http(s) URL.
fn fetch_update_text(url: &str) -> Result<String, String> {
    if url.starts_with("http://") || url.starts_with("https://") {
        let output = ProcessCommand::new("curl")
            .args(["-fsSL", url])
            .output()
            .map_err(|error| format!("cannot run curl: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "cannot fetch {url}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        std::fs::read_to_string(url).map_err(|error| format!("{url}: {error}"))
    }
}

/// The 32-byte update public key.
///
/// The embedded project key is used unless the `update-key` setting overrides
/// it (for testing a fork's own key, for example).
fn update_key(config: &Config) -> Result<Vec<u8>, String> {
    let configured = config.update_key.trim();
    let text = if configured.is_empty() {
        update::PUBLIC_KEY
    } else {
        configured
    };
    let key = update::decode_hex(text)?;
    if key.len() != 32 {
        return Err("the update key must be 32 bytes of hex (Ed25519 public key)".into());
    }
    Ok(key)
}

/// What an update check found.
enum UpdateStatus {
    /// Update checks are disabled in the configuration.
    Disabled,
    UpToDate,
    /// A newer signed version is available.
    Available {
        version: String,
        url: String,
    },
}

/// Check the signed update manifest for a newer version.
fn check_for_update(config: &Config) -> Result<UpdateStatus, String> {
    if !config.update_check {
        return Ok(UpdateStatus::Disabled);
    }
    if config.update_url.trim().is_empty() {
        return Err("`update-url` is empty".into());
    }
    let text = fetch_update_text(config.update_url.trim())?;
    let manifest = update::Manifest::parse(&text)
        .map_err(|error| format!("invalid update manifest: {error}"))?;
    manifest.verify(&update_key(config)?)?;
    if update::is_newer(&manifest.version, VERSION) {
        Ok(UpdateStatus::Available {
            version: manifest.version,
            url: manifest.url,
        })
    } else {
        Ok(UpdateStatus::UpToDate)
    }
}

/// Check for an update in the background and notify the user.
fn spawn_update_check(config: &Config) {
    if !config.update_check {
        return;
    }
    let config = config.clone();
    let _ = std::thread::Builder::new()
        .name("retype-update".into())
        .spawn(move || match check_for_update(&config) {
            Ok(UpdateStatus::Available { version, url }) => {
                notify_user(&format!("Retype {version} is available: {url}"));
            }
            Ok(UpdateStatus::Disabled | UpdateStatus::UpToDate) => {}
            Err(error) => eprintln!("retype: update check failed: {error}"),
        });
}

/// `retype update check|verify`
fn run_update_command(args: &[String], path: Option<&std::path::Path>) -> ExitCode {
    let config = Config::load(path).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("check") | None => {
            match check_for_update(&config) {
                Ok(UpdateStatus::Disabled) => {
                    println!("update checks are disabled (set `update-check = true`)")
                }
                Ok(UpdateStatus::UpToDate) => println!("up to date ({VERSION})"),
                Ok(UpdateStatus::Available { version, url }) => {
                    println!("update available: {VERSION} -> {version} ({url})");
                    println!(
                        "after downloading, verify it with `retype update verify <manifest> <file>`"
                    );
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            }
            ExitCode::SUCCESS
        }
        Some("verify") => {
            let (Some(manifest_path), Some(file)) = (args.get(1), args.get(2)) else {
                eprintln!("retype: `update verify` needs a manifest path and a downloaded file");
                return ExitCode::FAILURE;
            };
            let text = match std::fs::read_to_string(manifest_path) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("retype: {manifest_path}: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let manifest = match update::Manifest::parse(&text) {
                Ok(manifest) => manifest,
                Err(error) => {
                    eprintln!("retype: invalid update manifest: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let key = match update_key(&config) {
                Ok(key) => key,
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            };
            if let Err(error) = manifest.verify(&key) {
                eprintln!("retype: {error}");
                return ExitCode::FAILURE;
            }
            let digest = match update::file_sha256(std::path::Path::new(file)) {
                Ok(digest) => digest,
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            };
            if digest != manifest.sha256 {
                eprintln!("retype: checksum mismatch: the file is not the signed package");
                return ExitCode::FAILURE;
            }
            println!(
                "verified: {file} matches {} {}",
                manifest.version, manifest.sha256
            );
            ExitCode::SUCCESS
        }
        Some("keygen") => {
            let Some(key_path) = args.get(1) else {
                eprintln!("retype: `update keygen` needs a path for the private key");
                return ExitCode::FAILURE;
            };
            let (public, private) = match update::generate_keypair() {
                Ok(pair) => pair,
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let written = std::fs::write(key_path, format!("{private}\n")).and_then(|()| {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(key_path, std::fs::Permissions::from_mode(0o600))?;
                }
                Ok(())
            });
            if let Err(error) = written {
                eprintln!("retype: {key_path}: {error}");
                return ExitCode::FAILURE;
            }
            println!("private key: {key_path} (keep it off this machine's backups)");
            println!("public key:  {public}");
            println!("embed it with RETYPE_UPDATE_KEY at build time or set `update-key`");
            ExitCode::SUCCESS
        }
        Some("sign") => {
            let (Some(manifest_path), Some(key_path)) = (args.get(1), args.get(2)) else {
                eprintln!("retype: `update sign` needs a manifest path and a key file");
                return ExitCode::FAILURE;
            };
            let text = match std::fs::read_to_string(manifest_path) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("retype: {manifest_path}: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let key = match std::fs::read_to_string(key_path) {
                Ok(key) => key,
                Err(error) => {
                    eprintln!("retype: {key_path}: {error}");
                    return ExitCode::FAILURE;
                }
            };
            match update::sign_manifest(&text, &key) {
                Ok(signed) => {
                    print!("{signed}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some(other) => {
            eprintln!("retype: unknown update action `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// List the built-in and user layout definitions.
fn run_layouts_command(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("list") | None => {
            let (layouts, errors) = retype_config::layouts::load_layouts();
            for layout in layouts {
                println!(
                    "{}: {} [{}] ({} keys)",
                    layout.id,
                    layout.name,
                    layout.language,
                    layout.key_count()
                );
            }
            for error in errors {
                eprintln!("retype: {error}");
            }
            if let Some(dir) = retype_config::layouts::layouts_dir() {
                println!("layout files: {}", dir.display());
            }
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("retype: unknown layouts action `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// Switch the layout of the running daemon through its instance socket.
fn run_layout_command(args: &[String]) -> ExitCode {
    let Some(target) = args.first() else {
        eprintln!("retype: layout needs `next` or a layout id");
        return ExitCode::FAILURE;
    };
    if retype_startup::instance::send_command(&format!("switch-layout {target}")) {
        ExitCode::SUCCESS
    } else {
        eprintln!("retype: no running instance accepted the layout switch");
        ExitCode::FAILURE
    }
}

/// Start a fresh daemon with the same arguments once the old one exits.
/// Open the settings window in a child process, so the daemon keeps running.
fn open_settings_window() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let _ = ProcessCommand::new(exe)
        .arg("--settings")
        .env("RETYPE_SETTINGS_DIRECT", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Start another copy of this binary with the given arguments.
fn spawn_self(args: &[&str]) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let _ = ProcessCommand::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Handle hotkeys that act on the application rather than on the text.
///
/// Returns whether the id was handled.
fn handle_app_hotkey(id: &str) -> bool {
    match id {
        "open-settings" => open_settings_window(),
        "convert-clipboard" => {
            let _ = run_clipboard_command(&["convert".to_string()]);
        }
        "clipboard-history" => spawn_self(&["history", "view"]),
        "open-diary" => spawn_self(&["diary", "view"]),
        _ => return false,
    }
    true
}

fn restart_self() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    // The new daemon needs the instance socket, which the old one releases
    // only when it returns: wait briefly, then exec.
    let _ = ProcessCommand::new("sh")
        .arg("-c")
        .arg("sleep 0.5; exec \"$@\"")
        .arg("sh")
        .arg(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Resolve `next` against the installed layouts; any other request is an id.
fn resolve_layout_request(platform: &impl LayoutController, requested: &str) -> Option<String> {
    if requested != "next" {
        return Some(requested.to_string());
    }
    let active = platform.active_layout().ok()?;
    platform
        .layouts()
        .ok()?
        .into_iter()
        .find(|layout| layout.id != active.id)
        .map(|layout| layout.id)
}

fn parse_ipc_command(line: &str) -> Option<IpcCommand> {
    let line = line.trim();
    match line {
        "quit" => return Some(IpcCommand::Quit),
        "restart" => return Some(IpcCommand::Restart),
        "reload" => return Some(IpcCommand::Reload),
        "update-check" => return Some(IpcCommand::UpdateCheck),
        "settings" => return Some(IpcCommand::Settings),
        _ => {}
    }
    let id = line.strip_prefix("switch-layout ")?.trim();
    (!id.is_empty()).then(|| IpcCommand::SwitchLayout(id.to_string()))
}

/// Accept command connections on the instance socket.
#[cfg(unix)]
fn start_ipc_commands(
    listener: std::os::unix::net::UnixListener,
) -> std::sync::mpsc::Receiver<IpcCommand> {
    use std::io::{BufRead, BufReader};

    let (sender, receiver) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("retype-ipc".into())
        .spawn(move || {
            // The instance socket is non-blocking for the acquire check.
            let _ = listener.set_nonblocking(false);
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    continue;
                };
                // A client that connects and never writes must not wedge the
                // thread that also serves the settings and quit commands.
                let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                let mut line = String::new();
                if BufReader::new(&mut stream).read_line(&mut line).is_ok() {
                    if let Some(command) = parse_ipc_command(&line) {
                        if sender.send(command).is_err() {
                            return;
                        }
                    }
                }
            }
        });
    receiver
}

/// Runtime startup must keep working when one local setting is corrupt.
fn load_runtime_config(path: Option<&std::path::Path>) -> Config {
    let (config, error, backup) = Config::load_recovering(path);
    if let Some(error) = error {
        match backup {
            Some(backup) => eprintln!(
                "retype: invalid configuration ({error}); using defaults, \
                 original kept at {}",
                backup.display()
            ),
            None => eprintln!("retype: {error}; using defaults and leaving the file untouched"),
        }
    }
    config
}

/// Apply the settings that shape the shared agent.
/// Grab every configured hotkey, replacing the previous grabs.
fn grab_hotkeys(platform: &mut retype_linux::X11Platform, config: &Config) {
    if let Err(error) = platform.unregister_all_hotkeys() {
        eprintln!("retype: cannot release the old hotkeys: {error}");
    }
    for (id, chord) in &config.hotkeys {
        let Some(chord) = chord else {
            continue;
        };
        if let Err(error) = platform.register_hotkey_chord(
            id.clone(),
            chord.key,
            chord.ctrl,
            chord.alt,
            chord.shift,
            chord.meta,
        ) {
            eprintln!("retype: hotkey `{id}` is unavailable: {error}");
        }
    }
}

/// Apply a freshly loaded configuration to the running agent.
///
/// Backend-owned settings (dictionaries, tray visibility) still need a
/// restart.
fn apply_reloaded_config(
    agent: &mut Agent,
    config: &Config,
    auto_switch: &AtomicBool,
    autocorrect: &AtomicBool,
    sound: &AtomicBool,
) {
    configure_agent(agent, config);
    auto_switch.store(config.auto_switch, Ordering::Relaxed);
    autocorrect.store(config.autocorrect, Ordering::Relaxed);
    sound.store(config.sound, Ordering::Relaxed);
    configure_sounds(config);
}

/// Push the configured per-event sound choices into the sound module.
fn configure_sounds(config: &Config) {
    sound::set_enabled(config.sound);
    for id in retype_config::SoundSettings::EVENTS {
        if let Some(event) = sound::SoundEvent::from_id(id) {
            sound::set_event(event, &config.sounds.get(id));
        }
    }
}

/// Play the feedback sounds for a completed replacement.
fn play_feedback(target_language: &str, layout_changed: bool) {
    if !layout_changed {
        sound::play(sound::SoundEvent::Typo);
        return;
    }
    sound::play(sound::SoundEvent::Switch);
    match target_language {
        "ru" => sound::play(sound::SoundEvent::ToRu),
        "en" => sound::play(sound::SoundEvent::ToEn),
        _ => {}
    }
}

/// Use the configured layout pair when both layouts are available.
fn apply_layout_pair(agent: &mut Agent, config: &Config) {
    let (layouts, errors) = retype_config::layouts::load_layouts();
    for error in errors {
        eprintln!("retype: {error}");
    }
    let find = |id: &str| layouts.iter().find(|layout| layout.id == id).cloned();
    let (Some(a), Some(b)) = (find(&config.layout_a), find(&config.layout_b)) else {
        eprintln!(
            "retype: layout pair `{}`/`{}` not found; using the built-in pair",
            config.layout_a, config.layout_b
        );
        return;
    };
    if a.id != b.id {
        agent.set_pair(LayoutPair::new(a, b));
    }
}

fn configure_agent(agent: &mut Agent, config: &Config) {
    agent.set_exclusions(ExclusionSet::new(
        config.exclusions.clone(),
        config.hard_exclusions,
    ));
    agent.set_rules(RuleSet::new(
        config
            .rules
            .iter()
            .map(|rule| {
                let mut entry = Rule::new(rule.pattern.clone(), rule.mode, rule.action)
                    .with_priority(rule.priority);
                if rule.case_sensitive {
                    entry = entry.case_sensitive();
                }
                if !rule.enabled {
                    entry = entry.disabled();
                }
                entry
            })
            .collect(),
    ));
    agent.set_no_switch(&config.no_switch);
    agent.set_learning(config.learn_suggestions, config.learn_threshold);
    agent.set_short_press(
        config.short_press_switch,
        Duration::from_millis(config.short_press_ms),
    );
    agent.set_shift_switch(config.shift_switch);
    agent.set_ignore_hotkeys_when_paused(config.ignore_hotkeys_paused);
}

/// Remember a rule suggestion and tell the user how to accept it.
fn offer_suggestion(suggestion: &Suggestion) {
    let mut list = Suggestions::load();
    if list.add(&suggestion.token) {
        let _ = list.save();
    }
    eprintln!(
        "retype: suggestion: `{}` keeps switching; run `retype suggestions accept {}` \
         to stop switching it",
        suggestion.token, suggestion.token
    );
}

/// Set by the signal handler; the daemon loops return so `Drop` runs.
static SHUTDOWN: AtomicBool = AtomicBool::new(false);

extern "C" fn on_shutdown_signal(_: libc::c_int) {
    SHUTDOWN.store(true, Ordering::Relaxed);
}

/// Turn Ctrl+C and SIGTERM into a normal loop exit.
///
/// The default handler kills the process without running destructors, which
/// can leave keys pressed and the instance socket behind.
fn install_shutdown_handlers() {
    unsafe {
        let handler = on_shutdown_signal as *const () as libc::sighandler_t;
        libc::signal(libc::SIGINT, handler);
        libc::signal(libc::SIGTERM, handler);
    }
}

fn run(config_path: Option<&std::path::Path>) -> Result<(), Box<dyn Error>> {
    let Some(instance) = claim_instance()? else {
        return Ok(());
    };
    let commands = instance.command_listener().map(start_ipc_commands);
    install_shutdown_handlers();
    let mut config = load_runtime_config(config_path);
    configure_sounds(&config);
    spawn_update_check(&config);
    let exclusions = ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
    let mut hotkey_exclusions = exclusions.clone();
    let mut agent = Agent::new_with_detector(
        exclusions,
        dictionaries::detector_for(
            config.dictionary_en.as_deref(),
            config.dictionary_ru.as_deref(),
        ),
    )
    .with_auto_switch(config.auto_switch);
    agent.set_autocorrect(config.autocorrect);
    agent.set_snippets(SnippetSet::new(
        config
            .snippets
            .iter()
            .map(|snippet| {
                let mut entry = Snippet::new(snippet.trigger.clone(), snippet.replacement.clone());
                entry.enabled = snippet.enabled;
                entry
            })
            .collect(),
    ));
    configure_agent(&mut agent, &config);
    apply_layout_pair(&mut agent, &config);
    let mut layout_memory = LayoutMemory::default();
    let auto_switch_state = Arc::new(AtomicBool::new(agent.auto_switch()));
    let sound_state = Arc::new(AtomicBool::new(config.sound));
    let autocorrect_state = Arc::new(AtomicBool::new(config.autocorrect));
    let layout_state = Arc::new(Mutex::new(String::from("?")));

    let session = SessionInfo::detect();
    eprintln!("retype {VERSION} (build {BUILD}): {}", session.summary());
    if !session.has_x11() {
        return Err("no X11 display available".into());
    }
    if !session.supports_global_input() {
        eprintln!("warning: Wayland session; only X11 clients can be handled through XWayland");
        let access = input_access::InputAccessStatus::detect();
        if access.is_ready() {
            eprintln!(
                "note: input access is granted, but the experimental evdev backend is not implemented yet"
            );
        } else {
            eprintln!(
                "retype: Wayland input access is not granted; auto-switch for native Wayland apps is unavailable"
            );
            eprintln!(
                "       run `retype input-access request` to grant access explicitly (polkit prompt)"
            );
        }
    }

    let mut platform = X11Platform::connect()?;
    platform.set_indicator_enabled(config.indicator);
    platform.set_indicator_bright(config.indicator_bright);
    platform.set_indicator_flags(config.indicator_flags);
    platform.set_indicator_position(config.indicator_x, config.indicator_y);
    platform.set_indicator_pinned(config.indicator_pinned);
    platform.set_indicator_language(config.ui_language == retype_config::UiLanguage::Ru);
    platform.select_raw_keys()?;
    refresh_tray_layout(&layout_state, &platform);
    if config.indicator {
        let layouts: Vec<(String, String)> = platform
            .layouts()
            .unwrap_or_default()
            .into_iter()
            .map(|layout| {
                let label = layout.language.unwrap_or(layout.name).to_uppercase();
                (layout.id, label)
            })
            .collect();
        if let Err(error) = tray::spawn(
            Arc::clone(&auto_switch_state),
            Arc::clone(&sound_state),
            Arc::clone(&autocorrect_state),
            Arc::clone(&layout_state),
            layouts,
            config.ui_language,
        ) {
            eprintln!("retype: tray unavailable: {error}");
        }
    }
    grab_hotkeys(&mut platform, &config);
    if config.floating_indicator {
        if let Err(error) = platform.show_indicator(agent.auto_switch()) {
            eprintln!("retype: indicator unavailable: {error}");
        }
    }

    if let Some(language) = language_for_group(&platform, platform.active_group()?) {
        agent.set_active_layout(&language);
    }
    let secure = secure_input::start_monitor();
    let field_text = field_text::FieldText::start(secure.focused_slot());

    let mut diary = text_history::load_diary();
    diary.set_enabled(config.diary);
    diary.set_min_words(config.diary_min_words);
    diary.set_retention_days(
        (config.diary_retention_days > 0).then_some(config.diary_retention_days),
    );
    diary.retain(text_history::now_secs());
    let mut diary_capture = text_history::DiaryCapture::default();
    let capture_pause = Arc::new(AtomicU64::new(0));
    let clipboard_events = (config.diary && config.diary_clipboard).then(|| {
        let (sender, receiver) = std::sync::mpsc::channel();
        text_history::spawn_clipboard_events(sender, secure.clone(), Arc::clone(&capture_pause));
        receiver
    });
    let history = Arc::new(Mutex::new(text_history::load_history(&config)));
    if !config.clipboard_persist {
        text_history::remove_history_file(text_history::history_path());
    }
    if config.clipboard_history {
        text_history::spawn_clipboard_capture(
            Arc::clone(&history),
            secure.clone(),
            Arc::clone(&capture_pause),
            config.clipboard_persist,
        );
    }
    let mut guard = SyntheticGuard::new(Duration::from_millis(500));
    let mut pending_selection: Option<SelectionTool> = None;
    let mut last_context_check = Instant::now() - Duration::from_secs(1);
    eprintln!(
        "ready; auto-switch: {}; exclusions: {}; press Ctrl+C to stop",
        if agent.auto_switch() { "on" } else { "off" },
        config.exclusions.len()
    );

    let mut queued: VecDeque<X11Event> = VecDeque::new();
    // A run of typed text whose conversion waits for the input to pause, so a
    // replacement never races the next keystroke.
    let mut deferred: Option<Deferred> = None;
    let mut power = PowerState::new();
    loop {
        if SHUTDOWN.load(Ordering::Relaxed) {
            return Ok(());
        }
        if let Some(commands) = &commands {
            while let Ok(command) = commands.try_recv() {
                match command {
                    IpcCommand::SwitchLayout(requested) => {
                        if let Some(id) = resolve_layout_request(&platform, &requested) {
                            match platform.set_layout(&id) {
                                Ok(()) => {}
                                Err(error) => {
                                    eprintln!("retype: could not switch layout: {error}")
                                }
                            }
                        }
                        refresh_tray_layout(&layout_state, &platform);
                        tray::refresh();
                    }
                    IpcCommand::Quit => return Ok(()),
                    IpcCommand::Restart => {
                        restart_self();
                        return Ok(());
                    }
                    IpcCommand::Settings => open_settings_window(),
                    IpcCommand::UpdateCheck => spawn_update_check(&config),
                    IpcCommand::Reload => {
                        config = load_runtime_config(config_path);
                        apply_reloaded_config(
                            &mut agent,
                            &config,
                            &auto_switch_state,
                            &autocorrect_state,
                            &sound_state,
                        );
                        hotkey_exclusions =
                            ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
                        grab_hotkeys(&mut platform, &config);
                        let show_indicator = config.indicator && config.floating_indicator;
                        platform.set_indicator_enabled(show_indicator);
                        platform.set_indicator_bright(config.indicator_bright);
                        platform.set_indicator_flags(config.indicator_flags);
                        platform.set_indicator_position(config.indicator_x, config.indicator_y);
                        platform.set_indicator_pinned(config.indicator_pinned);
                        platform.set_indicator_language(
                            config.ui_language == retype_config::UiLanguage::Ru,
                        );
                        if show_indicator {
                            if let Err(error) =
                                platform.show_indicator(auto_switch_state.load(Ordering::Relaxed))
                            {
                                eprintln!("retype: indicator unavailable: {error}");
                            }
                        }
                        if debug_enabled() {
                            eprintln!(
                                "retype: settings reloaded (auto-switch {}, autocorrect {}, sound {})",
                                config.auto_switch, config.autocorrect, config.sound
                            );
                        }
                        tray::refresh();
                    }
                }
            }
        }
        if let Some(events) = &clipboard_events {
            while let Ok(text) = events.try_recv() {
                if diary.record(text_history::now_secs(), None, None, &text) {
                    let _ = text_history::save_diary(&diary);
                }
            }
        }
        let shared = auto_switch_state.load(Ordering::Relaxed);
        if shared != agent.auto_switch() {
            agent.set_auto_switch(shared);
            let _ = platform.update_indicator(shared);
        }
        let shared_autocorrect = autocorrect_state.load(Ordering::Relaxed);
        if shared_autocorrect != agent.autocorrect() {
            agent.set_autocorrect(shared_autocorrect);
        }

        let event = if deferred.is_some() {
            match next_x11_event_timeout(&mut platform, &mut queued, REPLACEMENT_IDLE)? {
                Some(event) => event,
                None => {
                    flush_x11_deferred(
                        &mut platform,
                        &mut guard,
                        &secure,
                        &capture_pause,
                        field_text.as_ref(),
                        &mut deferred,
                    );
                    continue;
                }
            }
        } else {
            match next_x11_event_timeout(&mut platform, &mut queued, power.poll_interval())? {
                Some(event) => event,
                None => continue,
            }
        };
        if sound::enabled_for(sound::SoundEvent::KeyPress) {
            sound::play(sound::SoundEvent::KeyPress);
        }
        let raw = match event {
            X11Event::Key(raw) => raw,
            X11Event::Hotkey(id) => {
                if debug_enabled() {
                    eprintln!("retype: hotkey {id}");
                }
                if id == "save-selection" {
                    let app = platform.foreground().ok();
                    let selection = platform.read_primary_selection().unwrap_or(None);
                    let saved = record_selection(
                        &mut diary,
                        selection,
                        app.as_ref().and_then(|app| app.process_name.as_deref()),
                        app.as_ref().and_then(|app| app.window_title.as_deref()),
                    );
                    if saved {
                        if let Err(error) = text_history::save_diary(&diary) {
                            eprintln!("retype: {error}");
                        }
                    } else {
                        notify_user("Nothing to save: select text and enable the diary");
                    }
                    continue;
                }
                if let Some(tool) = SelectionTool::from_hotkey(&id) {
                    pending_selection = Some(tool);
                    continue;
                }
                if id == "search-selection" {
                    search_for(
                        platform.read_primary_selection().unwrap_or(None),
                        &config.search_url,
                    );
                    continue;
                }
                if id == "paste-plain" {
                    let text = retype_linux::clipboard::SystemClipboard::open()
                        .ok()
                        .and_then(|mut clipboard| clipboard.get_text().ok().flatten());
                    match text {
                        Some(text) if !text.is_empty() => {
                            if let Err(error) = platform
                                .prepare_text(&text)
                                .and_then(|()| platform.send_paste(secure.is_terminal()))
                            {
                                eprintln!("retype: cannot paste: {error}");
                            }
                        }
                        _ => notify_user("The clipboard has no text"),
                    }
                    continue;
                }
                if handle_app_hotkey(&id) {
                    continue;
                }
                let hotkey_action = agent.on_hotkey(&id);
                if hotkey_action.is_none() && is_convert_hotkey(&id) {
                    report_unavailable(&id);
                }
                if let AgentAction::Switch {
                    target_language,
                    typed,
                    converted,
                    cursor_from_end,
                    ..
                } = hotkey_action
                {
                    // The manual action covers the same text.
                    deferred = None;
                    apply_switch(
                        &mut platform,
                        &mut guard,
                        &secure,
                        &capture_pause,
                        field_text.as_ref(),
                        PendingSwitch {
                            target_language,
                            typed,
                            converted,
                            cursor_from_end,
                        },
                    );
                }
                if let Some(suggestion) = agent.take_suggestion() {
                    offer_suggestion(&suggestion);
                }
                auto_switch_state.store(agent.auto_switch(), Ordering::Relaxed);
                let _ = platform.update_indicator(agent.auto_switch());
                refresh_tray_layout(&layout_state, &platform);
                tray::refresh();
                continue;
            }
            X11Event::IndicatorClicked => {
                let auto = agent.auto_switch();
                handle_indicator_click(&mut platform, &mut agent, auto);
                refresh_tray_layout(&layout_state, &platform);
                continue;
            }
            X11Event::IndicatorMoved(x, y) => {
                config.indicator_x = x;
                config.indicator_y = y;
                if let Err(error) = config.save(config_path) {
                    eprintln!("retype: cannot save the indicator position: {error}");
                }
                continue;
            }
            X11Event::IndicatorPinned(pinned) => {
                config.indicator_pinned = pinned;
                if let Err(error) = config.save(config_path) {
                    eprintln!("retype: cannot save the indicator pin state: {error}");
                }
                continue;
            }
            X11Event::LayoutChanged(group) => {
                if let Some(language) = language_for_group(&platform, group) {
                    if debug_enabled() {
                        eprintln!("retype: layout changed to {language:?}");
                    }
                    agent.set_active_layout(&language);
                }
                let _ = platform.update_indicator(agent.auto_switch());
                refresh_tray_layout(&layout_state, &platform);
                continue;
            }
        };

        if last_context_check.elapsed() >= Duration::from_millis(250) {
            last_context_check = Instant::now();
            if let Ok(app) = platform.foreground() {
                if debug_enabled() {
                    eprintln!(
                        "retype: foreground exe={:?} title_present={}",
                        app.executable,
                        app.window_title.is_some()
                    );
                }
                diary_capture.set_context(
                    app.executable.as_deref().and_then(|path| path.to_str()),
                    app.window_title.as_deref(),
                );
                agent.set_context(&app);
                restore_app_layout(&config, &mut layout_memory, app.process_id, &mut platform);
            }
        }

        if let Some(tool) = pending_selection {
            let event = platform.translate(raw);
            if event.key == Key::Escape {
                pending_selection = None;
            } else if !event.ctrl && !event.alt && !event.shift && !event.meta {
                pending_selection = None;
                convert_selected_text(&mut platform, &secure, &hotkey_exclusions, tool);
            }
            continue;
        }

        if guard.should_drop(
            KeySignature::new(raw.keycode as u32, raw.pressed),
            Instant::now(),
        ) {
            if debug_enabled() {
                eprintln!(
                    "retype: guard dropped key {} {} (still armed: {})",
                    raw.keycode,
                    if raw.pressed { "down" } else { "up" },
                    guard.is_armed()
                );
            }
            continue;
        }
        platform.track_key(raw);

        let event = platform.translate(raw);
        let shared = auto_switch_state.load(Ordering::Relaxed);
        if shared != agent.auto_switch() {
            agent.set_auto_switch(shared);
            let _ = platform.update_indicator(shared);
        }
        agent.set_secure(secure.get());

        // Only presses change the text: X11 delivers releases too.
        if event.pressed {
            if event.ctrl || event.alt || event.meta {
                // A modified key can edit more than the mirror shows
                // (Ctrl+Backspace deletes a word), so the mirror is unusable.
                deferred = None;
            } else if let Some(pending) = deferred.as_mut() {
                match &event.key {
                    Key::Char(c) => pending.push(*c),
                    Key::Space => pending.push(' '),
                    Key::Backspace => pending.backspace(),
                    Key::Enter
                    | Key::Tab
                    | Key::ArrowLeft
                    | Key::ArrowRight
                    | Key::ArrowUp
                    | Key::ArrowDown
                    | Key::Escape => deferred = None,
                    _ => {}
                }
            }
        }

        if needs_layout_sync(&event.key) {
            let auto = agent.auto_switch();
            sync_layout(&mut platform, &mut agent, auto, &layout_state);
        }

        let key = event.key.clone();
        if debug_enabled() {
            eprintln!(
                "retype: key={} shift={} char={:?}",
                key_label(&key),
                event.shift,
                match &key {
                    Key::Char(c) => Some(*c),
                    _ => None,
                }
            );
        }
        // Escape right after a switch cancels it, until more text arrives.
        let action = if key == Key::Escape && agent.can_undo() {
            agent.on_hotkey("undo-conversion")
        } else {
            agent.on_key(event)
        };
        if diary.enabled()
            && (!agent.is_excluded() || config.diary_in_excluded)
            && feed_diary(&key, &action, &mut diary_capture, &mut diary)
        {
            let _ = text_history::save_diary(&diary);
        }

        if let AgentAction::SwitchLayout { target_language } = &action {
            if debug_enabled() {
                eprintln!("retype: short press -> {target_language}");
            }
            if let Some(layout) = group_for_language(&platform, target_language) {
                if let Err(error) = platform.set_layout(&layout) {
                    eprintln!("retype: could not switch layout: {error}");
                }
                let _ = platform.update_indicator(agent.auto_switch());
                refresh_tray_layout(&layout_state, &platform);
            }
        }
        if let AgentAction::Switch {
            target_language,
            typed,
            converted,
            cursor_from_end,
            ..
        } = action
        {
            let at_boundary = match deferred.as_mut() {
                Some(pending) => {
                    pending.apply(&target_language, &typed, &converted, cursor_from_end);
                    pending.tail.is_empty()
                }
                None => {
                    deferred = Some(Deferred::new(
                        target_language,
                        &typed,
                        &converted,
                        cursor_from_end,
                    ));
                    true
                }
            };
            // At a boundary there is nothing unconverted after the word, so
            // the replacement is exact. Run it as soon as the key that ended
            // the word comes up, instead of waiting for the next pause.
            if at_boundary && x11_wait_for_release(&mut platform, &mut queued, raw.keycode) {
                flush_x11_deferred(
                    &mut platform,
                    &mut guard,
                    &secure,
                    &capture_pause,
                    field_text.as_ref(),
                    &mut deferred,
                );
                let _ = platform.update_indicator(agent.auto_switch());
                refresh_tray_layout(&layout_state, &platform);
            }
        }
    }
}

/// Run without input access: hotkeys come from the GlobalShortcuts portal.
///
/// Automatic switching needs key capture and is reported as unavailable. The
/// tray, settings, layout switching through XWayland, and clipboard actions
/// keep working.
fn run_portal(config_path: Option<&std::path::Path>) -> Result<(), Box<dyn Error>> {
    let Some(instance) = claim_instance()? else {
        return Ok(());
    };
    let commands = instance.command_listener().map(start_ipc_commands);
    install_shutdown_handlers();
    let mut config = load_runtime_config(config_path);
    configure_sounds(&config);
    spawn_update_check(&config);

    let exclusions = ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
    let mut agent = Agent::new(exclusions).with_auto_switch(config.auto_switch);
    configure_agent(&mut agent, &config);
    apply_layout_pair(&mut agent, &config);
    let auto_switch_state = Arc::new(AtomicBool::new(agent.auto_switch()));
    let sound_state = Arc::new(AtomicBool::new(config.sound));
    let autocorrect_state = Arc::new(AtomicBool::new(config.autocorrect));
    let layout_state = Arc::new(Mutex::new(String::from("?")));

    // Layouts and switching still work through XWayland when it is present.
    let mut x11 = retype_linux::X11Platform::connect().ok();
    if let Some(platform) = &x11 {
        if let Ok(active) = platform.active_layout() {
            if let Some(language) = active.language {
                agent.set_active_layout(&language);
            }
        }
        refresh_tray_layout(&layout_state, platform);
    }
    let layouts: Vec<(String, String)> = x11
        .as_ref()
        .and_then(|platform| platform.layouts().ok())
        .unwrap_or_default()
        .into_iter()
        .map(|layout| {
            let label = layout.language.unwrap_or(layout.name).to_uppercase();
            (layout.id, label)
        })
        .collect();
    if config.indicator {
        if let Err(error) = tray::spawn(
            Arc::clone(&auto_switch_state),
            Arc::clone(&sound_state),
            Arc::clone(&autocorrect_state),
            Arc::clone(&layout_state),
            layouts,
            config.ui_language,
        ) {
            eprintln!("retype: tray unavailable: {error}");
        }
    }

    let shortcuts: Vec<(String, String)> = config
        .hotkeys
        .iter()
        .filter_map(|(id, chord)| {
            chord.map(|chord| (id.clone(), format!("Retype: {id} ({chord})")))
        })
        .collect();
    let portal = retype_wayland::portal::GlobalShortcuts::connect(&shortcuts)
        .map_err(|error| -> Box<dyn Error> { Box::new(error) })?;

    eprintln!(
        "retype {VERSION}: no input access; hotkeys use the GlobalShortcuts portal \
         and automatic switching is unavailable"
    );

    let mut power = PowerState::new();
    loop {
        if SHUTDOWN.load(Ordering::Relaxed) {
            return Ok(());
        }
        if let Some(commands) = &commands {
            while let Ok(command) = commands.try_recv() {
                match command {
                    IpcCommand::SwitchLayout(requested) => {
                        if let Some(platform) = &mut x11 {
                            if let Some(id) = resolve_layout_request(platform, &requested) {
                                if let Err(error) = platform.set_layout(&id) {
                                    eprintln!("retype: could not switch layout: {error}");
                                }
                            }
                            refresh_tray_layout(&layout_state, platform);
                        }
                        tray::refresh();
                    }
                    IpcCommand::Quit => return Ok(()),
                    IpcCommand::Restart => {
                        restart_self();
                        return Ok(());
                    }
                    IpcCommand::Settings => open_settings_window(),
                    IpcCommand::UpdateCheck => spawn_update_check(&config),
                    IpcCommand::Reload => {
                        config = load_runtime_config(config_path);
                        apply_reloaded_config(
                            &mut agent,
                            &config,
                            &auto_switch_state,
                            &autocorrect_state,
                            &sound_state,
                        );
                        tray::refresh();
                    }
                }
            }
        }
        let Some(id) = portal.next_activation_timeout(power.poll_interval()) else {
            continue;
        };
        if SelectionTool::from_hotkey(&id).is_some() {
            notify_user("Selection conversion needs input access");
            continue;
        }
        if handle_app_hotkey(&id) {
            continue;
        }
        match agent.on_hotkey(&id) {
            AgentAction::None => {}
            _ => notify_user("This action needs input access"),
        }
        auto_switch_state.store(agent.auto_switch(), Ordering::Relaxed);
        tray::refresh();
    }
}

/// Next X11 event, or `None` when `timeout` passes with no event.
///
/// The connection has no timeout of its own here, so poll in small steps:
/// 5 ms is far below a typing pause and costs nothing while idle.
fn next_x11_event_timeout(
    platform: &mut X11Platform,
    queued: &mut VecDeque<X11Event>,
    timeout: Duration,
) -> PlatformResult<Option<X11Event>> {
    if let Some(event) = queued.pop_front() {
        return Ok(Some(event));
    }
    if let Some(event) = platform.poll_event()? {
        return Ok(Some(event));
    }
    let deadline = Instant::now() + timeout;
    // Back off while nothing happens: the poll is a syscall, and an idle
    // daemon does not need 200 of them per second. The first checks stay
    // fast so typing is not delayed.
    let mut pause = Duration::from_millis(2);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        thread::sleep(remaining.min(pause));
        pause = (pause * 2).min(Duration::from_millis(20));
        if let Some(event) = platform.poll_event()? {
            return Ok(Some(event));
        }
    }
}

/// Wait for the key that ended the token to come up.
///
/// A press injected for a key that is still held is swallowed by the X
/// server, so the last character of the replacement would never arrive.
/// Returns false as soon as newer input arrives: that run is mirrored first
/// and the idle wait takes over.
fn x11_wait_for_release(
    platform: &mut X11Platform,
    queued: &mut VecDeque<X11Event>,
    trigger: u8,
) -> bool {
    let deadline = Instant::now() + Duration::from_millis(1000);
    loop {
        while let Ok(Some(event)) = platform.poll_event() {
            if !push_deferred_event(queued, event) {
                eprintln!("retype: deferred X11 event queue overflow; replacement abandoned");
                return false;
            }
        }
        let mut released = false;
        for event in queued.iter() {
            match event {
                X11Event::Key(raw) => {
                    // The main loop tracks these again when it reads them;
                    // tracking is idempotent and keeps the held set current.
                    platform.track_key(*raw);
                    if raw.keycode == trigger {
                        released |= !raw.pressed;
                    } else if raw.pressed {
                        return false;
                    }
                }
                X11Event::Hotkey(_) => return false,
                _ => {}
            }
        }
        if released && !platform.key_held() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

/// Apply a deferred X11 replacement once the input is idle and no key is held.
///
/// A press injected for a key that is still held is swallowed by the X
/// server, so the last character of the replacement would never arrive.
fn flush_x11_deferred(
    platform: &mut X11Platform,
    guard: &mut SyntheticGuard,
    secure: &secure_input::SharedSecureInput,
    capture_pause: &AtomicU64,
    field_text: Option<&field_text::FieldText>,
    deferred: &mut Option<Deferred>,
) {
    let Some(pending) = deferred.take() else {
        return;
    };
    if !pending.valid {
        return;
    }
    // The unconverted tail was typed as it is and is already in the field.
    // The next run has to start from it, otherwise its backspace count no
    // longer matches what is before the caret.
    let resume = (!pending.tail.is_empty())
        .then(|| Deferred::resume(pending.target_language.clone(), pending.tail.clone()));
    if pending.raw.is_empty() || pending.raw == pending.converted {
        *deferred = resume;
        return;
    }
    // Direct typing cannot reproduce the tail: it was typed in the previous
    // layout, and typing it again in the target one would change it. Wait for
    // the next conversion to cover it.
    if !pending.tail.is_empty() {
        *deferred = Some(pending);
        return;
    }
    if platform.key_held() {
        // Wait for the release: the next event re-arms the idle wait.
        *deferred = Some(pending);
        return;
    }
    if debug_enabled() {
        eprintln!(
            "retype: deferred replacement {} -> {} chars",
            pending.raw.chars().count(),
            pending.converted.chars().count()
        );
    }
    apply_switch(
        platform,
        guard,
        secure,
        capture_pause,
        field_text,
        PendingSwitch {
            target_language: pending.target_language,
            typed: pending.raw,
            converted: pending.converted,
            cursor_from_end: pending.cursor_from_end,
        },
    );
}

/// Apply a tool to the selection, or return `None` to do nothing.
fn converted_selection(
    tool: SelectionTool,
    selection: Option<String>,
    from: Option<String>,
) -> Option<String> {
    let selection = selection?;
    match tool.apply(&selection, from.as_deref()) {
        Ok(converted) => converted,
        Err(error) => {
            eprintln!("retype: {error}");
            None
        }
    }
}

/// Forcibly convert the selected text to the other layout and paste it back.
fn convert_selected_text(
    platform: &mut X11Platform,
    secure: &secure_input::SharedSecureInput,
    exclusions: &ExclusionSet,
    tool: SelectionTool,
) {
    if secure.get() {
        return;
    }
    if exclusions.hard() {
        if let Ok(app) = platform.foreground() {
            if exclusions.is_excluded(&app) {
                return;
            }
        }
    }
    let selection = match platform.read_primary_selection() {
        Ok(selection) => selection,
        Err(error) => {
            eprintln!("retype: {error}");
            return;
        }
    };
    let from = platform
        .active_layout()
        .ok()
        .and_then(|layout| layout.language);
    if let Some(converted) = converted_selection(tool, selection, from) {
        match platform.replace_selection(&converted, secure.is_terminal()) {
            Ok(()) => sound::play(sound::SoundEvent::Selection),
            Err(error) => eprintln!("retype: cannot replace selection: {error}"),
        }
    }
}

/// Wayland variant of [`convert_selected_text`].
fn convert_selected_text_wayland(
    input: &mut WaylandInput,
    secure: &secure_input::SharedSecureInput,
    exclusions: &ExclusionSet,
    config: &Config,
    tool: SelectionTool,
) {
    if secure.get() {
        return;
    }
    if exclusions.hard() {
        if let Ok(app) = input.foreground() {
            if exclusions.is_excluded(&app) {
                return;
            }
        }
    }
    let selection = match input.read_primary_selection() {
        Ok(selection) => selection,
        Err(error) => {
            eprintln!("retype: {error}");
            return;
        }
    };
    let from = input
        .active_layout()
        .ok()
        .and_then(|layout| layout.language);
    if let Some(converted) = converted_selection(tool, selection, from) {
        input.set_paste_shortcut(if secure.is_terminal() {
            PasteShortcut::CtrlShiftV
        } else {
            config.paste_shortcut
        });
        match input.replace_selection(&converted) {
            Ok(()) => sound::play(sound::SoundEvent::Selection),
            Err(error) => eprintln!("retype: cannot replace selection: {error}"),
        }
    }
}

fn handle_indicator_click(platform: &mut X11Platform, agent: &mut Agent, auto_switch: bool) {
    let Ok(group) = platform.active_group() else {
        return;
    };
    let count = platform.layouts().map(|layouts| layouts.len()).unwrap_or(0);
    if count == 0 {
        return;
    }
    let next = (group + 1) % count;
    if platform.set_group(next).is_ok() {
        if let Some(language) = language_for_group(platform, next) {
            agent.set_active_layout(&language);
        }
        let _ = platform.update_indicator(auto_switch);
    }
}

fn sync_layout(
    platform: &mut X11Platform,
    agent: &mut Agent,
    auto_switch: bool,
    layout_state: &Arc<Mutex<String>>,
) {
    if let Ok(group) = platform.refresh_group() {
        if let Some(language) = language_for_group(platform, group) {
            if debug_enabled() {
                eprintln!("retype: layout synced to {language:?}");
            }
            agent.set_active_layout(&language);
        }
        let _ = platform.update_indicator(auto_switch);
        refresh_tray_layout(layout_state, platform);
    }
}

fn refresh_tray_layout(state: &Arc<Mutex<String>>, platform: &impl LayoutController) {
    if let Ok(layout) = platform.active_layout() {
        let label = layout.language.unwrap_or(layout.name).to_uppercase();
        let changed = if let Ok(mut current) = state.lock() {
            let changed = *current != label;
            *current = label;
            changed
        } else {
            false
        };
        if changed {
            tray::refresh();
        }
    }
}

/// Whether this key ends a token or changes context, so the active layout
/// must be refreshed before the agent evaluates it.
fn needs_layout_sync(key: &Key) -> bool {
    match key {
        Key::Space | Key::Enter | Key::Tab => true,
        Key::Char(c) => retype_core::buffer::is_token_terminator(*c),
        _ => false,
    }
}

fn language_for_group(platform: &impl LayoutController, group: usize) -> Option<String> {
    platform.layouts().ok()?.get(group)?.language.clone()
}

fn group_for_language(platform: &impl LayoutController, language: &str) -> Option<String> {
    platform
        .layouts()
        .ok()?
        .into_iter()
        .find(|layout| layout.language.as_deref() == Some(language))
        .map(|layout| layout.id)
}

/// Restore the layout remembered for the newly focused application.
fn restore_app_layout<L: LayoutController>(
    config: &Config,
    memory: &mut LayoutMemory,
    process_id: Option<u32>,
    platform: &mut L,
) {
    if !config.per_app_layout {
        return;
    }
    let Some(process_id) = process_id else {
        return;
    };
    if memory.is_current(process_id) {
        return;
    }
    let Ok(active) = platform.active_layout() else {
        return;
    };
    if let Some(remembered) = memory.focus(process_id, &active.id) {
        if remembered != active.id {
            let _ = platform.set_layout(&remembered);
        }
    }
}

fn debug_enabled() -> bool {
    std::env::var_os("RETYPE_DEBUG").is_some()
}

fn run_wayland(config_path: Option<&std::path::Path>) -> Result<(), Box<dyn Error>> {
    let Some(instance) = claim_instance()? else {
        return Ok(());
    };
    let commands = instance.command_listener().map(start_ipc_commands);
    install_shutdown_handlers();
    let mut config = load_runtime_config(config_path);
    configure_sounds(&config);
    spawn_update_check(&config);
    let exclusions = ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
    let mut context_exclusions = exclusions.clone();
    let mut agent = Agent::new_with_detector(
        exclusions,
        dictionaries::detector_for(
            config.dictionary_en.as_deref(),
            config.dictionary_ru.as_deref(),
        ),
    )
    .with_auto_switch(config.auto_switch);
    agent.set_autocorrect(config.autocorrect);
    agent.set_snippets(SnippetSet::new(
        config
            .snippets
            .iter()
            .map(|snippet| {
                let mut entry = Snippet::new(snippet.trigger.clone(), snippet.replacement.clone());
                entry.enabled = snippet.enabled;
                entry
            })
            .collect(),
    ));
    configure_agent(&mut agent, &config);
    apply_layout_pair(&mut agent, &config);
    let mut layout_memory = LayoutMemory::default();
    let auto_switch_state = Arc::new(AtomicBool::new(agent.auto_switch()));
    let sound_state = Arc::new(AtomicBool::new(config.sound));
    let autocorrect_state = Arc::new(AtomicBool::new(config.autocorrect));
    let layout_state = Arc::new(Mutex::new(String::from("?")));
    let mut input = WaylandInput::open()?;
    input.set_paste_shortcut(config.paste_shortcut);
    input.set_injection_mode(config.injection);
    input.set_layout_switch(config.layout_switch);
    input.set_unreachable_paste(config.unreachable_paste);
    let layouts: Vec<(String, String)> = input
        .layouts()
        .unwrap_or_default()
        .into_iter()
        .map(|layout| {
            let label = layout.language.unwrap_or(layout.name).to_uppercase();
            (layout.id, label)
        })
        .collect();
    if config.indicator {
        if let Err(error) = tray::spawn(
            Arc::clone(&auto_switch_state),
            Arc::clone(&sound_state),
            Arc::clone(&autocorrect_state),
            Arc::clone(&layout_state),
            layouts,
            config.ui_language,
        ) {
            eprintln!("retype: tray unavailable: {error}");
        }
    }
    let secure = secure_input::start_monitor();
    let field_text = field_text::FieldText::start(secure.focused_slot());

    let mut diary = text_history::load_diary();
    diary.set_enabled(config.diary);
    diary.set_min_words(config.diary_min_words);
    diary.set_retention_days(
        (config.diary_retention_days > 0).then_some(config.diary_retention_days),
    );
    diary.retain(text_history::now_secs());
    let mut diary_capture = text_history::DiaryCapture::default();
    let capture_pause = Arc::new(AtomicU64::new(0));
    let clipboard_events = (config.diary && config.diary_clipboard).then(|| {
        let (sender, receiver) = std::sync::mpsc::channel();
        text_history::spawn_clipboard_events(sender, secure.clone(), Arc::clone(&capture_pause));
        receiver
    });
    let history = Arc::new(Mutex::new(text_history::load_history(&config)));
    if !config.clipboard_persist {
        text_history::remove_history_file(text_history::history_path());
    }
    if config.clipboard_history {
        text_history::spawn_clipboard_capture(
            Arc::clone(&history),
            secure.clone(),
            Arc::clone(&capture_pause),
            config.clipboard_persist,
        );
    }

    if let Ok(active) = input.active_layout() {
        if let Some(language) = active.language {
            agent.set_active_layout(&language);
        }
    }
    refresh_tray_layout(&layout_state, &input);
    eprintln!("retype {VERSION} (build {BUILD}): privileged Wayland input (evdev/uinput)");
    eprintln!(
        "warning: this mode can observe every keystroke; \
         revoke access with `retype input-access revoke`"
    );
    if debug_enabled() {
        eprintln!(
            "retype: debug on; injection: {}, paste: {}, layout-switch: {}",
            config.injection.as_str(),
            config.paste_shortcut.as_str(),
            config.layout_switch.as_str()
        );
    }

    // Early decisions need the layout to change before the next key, and the
    // switch is only confirmed with the exact layout from the Shell extension.
    agent.set_early_switch(
        config.injection == InjectionMode::LayoutSwitch
            && retype_wayland::layout_group::exact_source_available(),
    );
    let mut last_context_check = Instant::now() - Duration::from_secs(1);
    let mut excluded = false;
    let mut deferred: Option<Deferred> = None;
    let mut power = PowerState::new();
    loop {
        if SHUTDOWN.load(Ordering::Relaxed) {
            return Ok(());
        }
        if input.readers_exhausted() && agent.auto_switch() {
            // Keep the UI and manual hotkeys, but stop guessing.
            agent.set_auto_switch(false);
            auto_switch_state.store(false, Ordering::Relaxed);
            eprintln!("retype: keyboard input keeps failing; automatic switching is off");
            notify_user("Keyboard input keeps failing; automatic switching is off");
            tray::refresh();
        }
        if let Some(commands) = &commands {
            while let Ok(command) = commands.try_recv() {
                match command {
                    IpcCommand::SwitchLayout(requested) => {
                        if let Some(id) = resolve_layout_request(&input, &requested) {
                            if let Err(error) = input.switch_layout(&id) {
                                eprintln!("retype: could not switch layout: {error}");
                            }
                        }
                        refresh_tray_layout(&layout_state, &input);
                        tray::refresh();
                    }
                    IpcCommand::Quit => return Ok(()),
                    IpcCommand::Restart => {
                        restart_self();
                        return Ok(());
                    }
                    IpcCommand::Settings => open_settings_window(),
                    IpcCommand::UpdateCheck => spawn_update_check(&config),
                    IpcCommand::Reload => {
                        config = load_runtime_config(config_path);
                        apply_reloaded_config(
                            &mut agent,
                            &config,
                            &auto_switch_state,
                            &autocorrect_state,
                            &sound_state,
                        );
                        context_exclusions =
                            ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
                        if debug_enabled() {
                            eprintln!(
                                "retype: settings reloaded (auto-switch {}, autocorrect {}, sound {})",
                                config.auto_switch, config.autocorrect, config.sound
                            );
                        }
                        tray::refresh();
                    }
                }
            }
        }
        if let Some(events) = &clipboard_events {
            while let Ok(text) = events.try_recv() {
                if diary.record(text_history::now_secs(), None, None, &text) {
                    let _ = text_history::save_diary(&diary);
                }
            }
        }
        let shared = auto_switch_state.load(Ordering::Relaxed);
        if shared != agent.auto_switch() {
            agent.set_auto_switch(shared);
        }
        let shared_autocorrect = autocorrect_state.load(Ordering::Relaxed);
        if shared_autocorrect != agent.autocorrect() {
            agent.set_autocorrect(shared_autocorrect);
        }
        let event = if deferred.is_some() {
            match input.next_key_timeout(REPLACEMENT_IDLE)? {
                Some(event) => event,
                None => {
                    flush_deferred(
                        &mut input,
                        &secure,
                        &config,
                        &capture_pause,
                        field_text.as_ref(),
                        &mut deferred,
                    );
                    continue;
                }
            }
        } else {
            match input.next_key_timeout(power.poll_interval())? {
                Some(event) => event,
                None => continue,
            }
        };
        if sound::enabled_for(sound::SoundEvent::KeyPress) {
            sound::play(sound::SoundEvent::KeyPress);
        }

        if last_context_check.elapsed() >= Duration::from_millis(250) {
            last_context_check = Instant::now();
            match input.foreground() {
                Ok(app) => {
                    excluded = context_exclusions.is_excluded(&app);
                    if excluded {
                        agent.reset();
                        diary_capture.reset();
                        layout_memory.clear();
                    } else {
                        diary_capture.set_context(
                            app.executable.as_deref().and_then(|path| path.to_str()),
                            app.window_title.as_deref(),
                        );
                        restore_app_layout(&config, &mut layout_memory, app.process_id, &mut input);
                    }
                }
                Err(_) => excluded = false,
            }
        }
        if excluded {
            if config.diary_in_excluded
                && diary.enabled()
                && feed_diary(
                    &event.key,
                    &AgentAction::None,
                    &mut diary_capture,
                    &mut diary,
                )
            {
                let _ = text_history::save_diary(&diary);
            }
            deferred = None;
            continue;
        }

        agent.set_secure(secure.get());
        if secure.get() {
            diary_capture.reset();
            deferred = None;
            continue;
        }

        if event.ctrl || event.alt || event.meta {
            // A modified key can edit more than the mirror shows
            // (Ctrl+Backspace deletes a word), so the mirror is unusable.
            deferred = None;
        } else if let Some(pending) = deferred.as_mut() {
            match &event.key {
                Key::Char(c) => pending.push(*c),
                Key::Space => pending.push(' '),
                Key::Backspace => pending.backspace(),
                Key::Enter
                | Key::Tab
                | Key::ArrowLeft
                | Key::ArrowRight
                | Key::ArrowUp
                | Key::ArrowDown
                | Key::Escape => deferred = None,
                _ => {}
            }
        }

        let key = event.key.clone();
        let action;
        let chord = config.hotkeys.iter().find_map(|(id, chord)| {
            let chord = (*chord)?;
            chord
                .matches(&event.key, event.ctrl, event.alt, event.shift, event.meta)
                .then(|| id.clone())
        });
        if let Some(id) = chord {
            if id == "save-selection" {
                let app = input.foreground().ok();
                let selection = input.read_primary_selection().unwrap_or(None);
                let saved = record_selection(
                    &mut diary,
                    selection,
                    app.as_ref().and_then(|app| app.process_name.as_deref()),
                    app.as_ref().and_then(|app| app.window_title.as_deref()),
                );
                if saved {
                    if let Err(error) = text_history::save_diary(&diary) {
                        eprintln!("retype: {error}");
                    }
                } else {
                    notify_user("Nothing to save: select text and enable the diary");
                }
                continue;
            }
            if let Some(tool) = SelectionTool::from_hotkey(&id) {
                // Wait for the chord's modifiers so the paste is clean.
                input.wait_modifiers_released()?;
                convert_selected_text_wayland(
                    &mut input,
                    &secure,
                    &context_exclusions,
                    &config,
                    tool,
                );
                refresh_tray_layout(&layout_state, &input);
                continue;
            }
            if id == "search-selection" {
                let text = input.read_primary_selection().unwrap_or(None).or_else(|| {
                    retype_linux::clipboard::SystemClipboard::open()
                        .ok()
                        .and_then(|mut clipboard| clipboard.get_text().ok().flatten())
                });
                search_for(text, &config.search_url);
                continue;
            }
            if id == "paste-plain" {
                let text = retype_linux::clipboard::SystemClipboard::open()
                    .ok()
                    .and_then(|mut clipboard| clipboard.get_text().ok().flatten());
                match text {
                    Some(text) if !text.is_empty() => {
                        input.wait_modifiers_released()?;
                        input.set_paste_shortcut(if secure.is_terminal() {
                            PasteShortcut::CtrlShiftV
                        } else {
                            config.paste_shortcut
                        });
                        if let Err(error) = input.paste_text(&text) {
                            eprintln!("retype: cannot paste: {error}");
                        }
                    }
                    _ => notify_user("The clipboard has no text"),
                }
                continue;
            }
            if handle_app_hotkey(&id) {
                continue;
            }
            action = agent.on_hotkey(&id);
            if action.is_none() && is_convert_hotkey(&id) {
                report_unavailable(&id);
            }
            if let Some(suggestion) = agent.take_suggestion() {
                offer_suggestion(&suggestion);
            }
            auto_switch_state.store(agent.auto_switch(), Ordering::Relaxed);
            refresh_tray_layout(&layout_state, &input);
        } else {
            let shared = auto_switch_state.load(Ordering::Relaxed);
            if shared != agent.auto_switch() {
                agent.set_auto_switch(shared);
            }

            if needs_layout_sync(&event.key) {
                if let Ok(active) = input.active_layout() {
                    if let Some(language) = active.language {
                        if debug_enabled() {
                            eprintln!("retype: layout synced to {language:?}");
                        }
                        agent.set_active_layout(&language);
                    }
                }
                refresh_tray_layout(&layout_state, &input);
            }

            if debug_enabled() {
                eprintln!("retype: key {}", key_label(&event.key));
            }
            action = if event.key == Key::Escape && agent.can_undo() {
                // Escape right after a switch cancels it.
                agent.on_hotkey("undo-conversion")
            } else {
                agent.on_key(event)
            };
        }

        if diary.enabled()
            && (!agent.is_excluded() || config.diary_in_excluded)
            && feed_diary(&key, &action, &mut diary_capture, &mut diary)
        {
            let _ = text_history::save_diary(&diary);
        }

        if let AgentAction::SwitchLayout { target_language } = &action {
            if let Some(layout) = group_for_language(&input, target_language) {
                if let Err(error) = input.switch_layout(&layout) {
                    eprintln!("retype: could not switch layout: {error}");
                }
                refresh_tray_layout(&layout_state, &input);
            }
        }
        if let AgentAction::Switch {
            target_language,
            typed,
            converted,
            early,
            cursor_from_end,
        } = action
        {
            // An early decision must switch the layout before the next key:
            // the rest of the word arrives in the target layout. Direct typing
            // is synchronous and held during the transaction, so apply it now
            // instead of waiting for idle.
            if early && config.injection == InjectionMode::LayoutSwitch && deferred.is_none() {
                let applied = apply_switch_wayland(
                    &mut input,
                    &secure,
                    &config,
                    &capture_pause,
                    field_text.as_ref(),
                    PendingSwitch {
                        target_language,
                        typed,
                        converted,
                        cursor_from_end,
                    },
                );
                if !applied {
                    // The layout did not switch, so the engine's view of it is
                    // wrong; drop the pending conversion state.
                    agent.cancel_last_action();
                }
            } else {
                // Do not inject at every boundary: keep the raw span and its
                // final text, and replace them in one go once typing pauses.
                // One paste with a stable caret cannot race the next one.
                match deferred.as_mut() {
                    Some(pending) => {
                        pending.apply(&target_language, &typed, &converted, cursor_from_end)
                    }
                    None => {
                        deferred = Some(Deferred::new(
                            target_language,
                            &typed,
                            &converted,
                            cursor_from_end,
                        ));
                    }
                }
            }
        }
    }
}

/// Key category for logs: never the typed character.
fn key_label(key: &Key) -> &'static str {
    match key {
        Key::Char(_) => "Char",
        Key::Backspace => "Backspace",
        Key::Enter => "Enter",
        Key::Tab => "Tab",
        Key::Escape => "Escape",
        Key::Space => "Space",
        Key::Pause => "Pause",
        Key::Function(_) => "Function",
        Key::ArrowLeft => "ArrowLeft",
        Key::ArrowRight => "ArrowRight",
        Key::ArrowUp => "ArrowUp",
        Key::ArrowDown => "ArrowDown",
        Key::Modifier(_) => "Modifier",
        Key::ShiftLeft => "ShiftLeft",
        Key::ShiftRight => "ShiftRight",
        Key::Other => "Other",
    }
}

/// True when no key press arrives in a short window.
///
/// A replacement deletes text at the caret, so it must not run while the user
/// is still typing: the backspaces would delete the newer characters.
fn input_is_quiet(input: &mut WaylandInput) -> bool {
    if input.pending_text_input() || input.key_held() {
        return false;
    }
    thread::sleep(Duration::from_millis(12));
    !input.pending_text_input() && !input.key_held()
}

/// How long typing must pause before deferred replacements are applied.
const REPLACEMENT_IDLE: Duration = Duration::from_millis(120);

/// Maximum X11 events mirrored while a deferred replacement is pending.
const DEFERRED_EVENT_QUEUE_LIMIT: usize = 256;

fn push_deferred_event(queued: &mut VecDeque<X11Event>, event: X11Event) -> bool {
    if queued.len() >= DEFERRED_EVENT_QUEUE_LIMIT {
        false
    } else {
        queued.push_back(event);
        true
    }
}

/// How long a paste needs to reach the field before the next replacement.
const PASTE_SETTLE: Duration = Duration::from_millis(200);

/// A run of text whose conversions have not been injected yet.
#[derive(Debug)]
struct Deferred {
    target_language: String,
    /// Exactly what the user typed, as it should be in the field.
    raw: String,
    /// What it should become after the recorded conversions.
    converted: String,
    /// Unconverted characters at the end, already in the field.
    ///
    /// A replacement pastes them as they are, so the next run has to start
    /// from them or its backspace count no longer matches the field.
    tail: String,
    /// False when the mirror no longer matches the conversion stream.
    valid: bool,
    /// Where the caret goes inside `converted`, counted from its end.
    cursor_from_end: Option<usize>,
}

impl Deferred {
    fn new(
        target_language: String,
        typed: &str,
        converted: &str,
        cursor_from_end: Option<usize>,
    ) -> Self {
        Self {
            target_language,
            raw: typed.to_string(),
            converted: converted.to_string(),
            tail: String::new(),
            valid: true,
            cursor_from_end,
        }
    }

    /// Continue after a replacement that left `tail` unconverted in the field.
    fn resume(target_language: String, tail: String) -> Self {
        Self {
            target_language,
            raw: tail.clone(),
            converted: tail.clone(),
            tail,
            valid: true,
            cursor_from_end: None,
        }
    }

    fn push(&mut self, c: char) {
        self.raw.push(c);
        self.converted.push(c);
        self.tail.push(c);
    }

    fn backspace(&mut self) {
        self.raw.pop();
        self.converted.pop();
        self.tail.pop();
    }

    /// Fold a conversion into the pending text.
    fn apply(
        &mut self,
        target_language: &str,
        typed: &str,
        converted: &str,
        cursor_from_end: Option<usize>,
    ) {
        match self.converted.strip_suffix(typed) {
            Some(rest) => {
                self.converted = format!("{rest}{converted}");
                self.target_language = target_language.to_string();
                self.cursor_from_end = cursor_from_end;
                // Everything up to the end of `typed` is now converted.
                self.tail.clear();
            }
            None => self.valid = false,
        }
    }
}

/// Apply a deferred replacement once the input is idle.
fn flush_deferred(
    input: &mut WaylandInput,
    secure: &secure_input::SharedSecureInput,
    config: &Config,
    capture_pause: &AtomicU64,
    field_text: Option<&field_text::FieldText>,
    deferred: &mut Option<Deferred>,
) {
    let Some(pending) = deferred.take() else {
        return;
    };
    if !pending.valid {
        return;
    }
    // The unconverted tail was pasted as it is and is already in the field.
    // The next run has to start from it, otherwise its backspace count no
    // longer matches what is before the caret.
    let resume = (!pending.tail.is_empty())
        .then(|| Deferred::resume(pending.target_language.clone(), pending.tail.clone()));
    if pending.raw.is_empty() || pending.raw == pending.converted {
        *deferred = resume;
        return;
    }
    // Direct typing cannot reproduce the tail: it was typed in the previous
    // layout, and typing it again in the target one would change it. Wait for
    // the next conversion to cover it. A paste carries it unchanged.
    if config.injection == InjectionMode::LayoutSwitch && !pending.tail.is_empty() {
        *deferred = Some(pending);
        return;
    }
    // The previous paste may still be on its way into the field. Its
    // backspaces would land in front of the inserted text.
    if !input.paste_settled(PASTE_SETTLE) {
        *deferred = Some(pending);
        return;
    }
    if !input_is_quiet(input) {
        // New keys are waiting; keep the run and mirror them first.
        *deferred = Some(pending);
        return;
    }
    if debug_enabled() {
        eprintln!(
            "retype: deferred replacement {} -> {} chars",
            pending.raw.chars().count(),
            pending.converted.chars().count()
        );
    }
    let _ = apply_switch_wayland(
        input,
        secure,
        config,
        capture_pause,
        field_text,
        PendingSwitch {
            target_language: pending.target_language,
            typed: pending.raw,
            converted: pending.converted,
            cursor_from_end: pending.cursor_from_end,
        },
    );
    *deferred = resume;
}

/// Characters to read before the caret to verify `typed`: the token itself
/// plus slack for its terminator and a snapshot taken slightly late.
fn verify_window(typed: &str) -> usize {
    typed.chars().count() + 8
}

/// Whether the text before the caret is exactly what Retype is about to
/// delete. The caller only asks when AT-SPI returned a snapshot; without one
/// the replacement stays blind, as before.
fn field_allows(typed: &str, before_caret: &str) -> bool {
    field_text::effective_typed(typed, before_caret) == Some(typed)
}

/// Mirror one key and the resulting action into the diary. Returns whether a
/// record was written.
fn feed_diary(
    key: &Key,
    action: &AgentAction,
    capture: &mut text_history::DiaryCapture,
    diary: &mut retype_core::diary::Diary,
) -> bool {
    match key {
        Key::Char(c) => capture.push(*c),
        Key::Space => capture.push(' '),
        Key::Tab => capture.push('\t'),
        Key::Backspace => capture.backspace(),
        Key::Enter => {
            let recorded = capture.commit(diary, text_history::now_secs());
            return recorded;
        }
        Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Escape => {
            capture.reset()
        }
        _ => {}
    }
    if let AgentAction::Switch {
        typed, converted, ..
    } = action
    {
        capture.replace_last(typed, converted);
    }
    false
}

/// One replacement to inject.
struct PendingSwitch {
    target_language: String,
    typed: String,
    converted: String,
    cursor_from_end: Option<usize>,
}

fn apply_switch_wayland(
    input: &mut WaylandInput,
    secure: &secure_input::SharedSecureInput,
    config: &Config,
    capture_pause: &AtomicU64,
    field_text: Option<&field_text::FieldText>,
    switch: PendingSwitch,
) -> bool {
    let PendingSwitch {
        target_language,
        typed,
        converted,
        cursor_from_end,
    } = switch;
    if let Some(field) = field_text {
        if let Some(snapshot) =
            field.around_caret(verify_window(&typed), Duration::from_millis(200))
        {
            if snapshot.read_only {
                eprintln!("retype: the field is read-only; skipping replacement");
                return false;
            }
            if !field_allows(&typed, &snapshot.before_caret) {
                eprintln!("retype: field does not end with the typed text; skipping replacement");
                return false;
            }
        }
    }
    let Some(target_layout) = group_for_language(input, &target_language) else {
        return false;
    };

    // The replacement deletes text at the caret, so check what is really
    // there when the field exposes it. A stale snapshot can only cause a
    // skipped replacement, never a wrong deletion.
    if let Some(field) = field_text {
        if let Some(snapshot) =
            field.around_caret(verify_window(&typed), Duration::from_millis(200))
        {
            if !field_allows(&typed, &snapshot.before_caret) {
                eprintln!("retype: the field does not end with the typed text; skipping");
                return false;
            }
        }
    }
    // Terminals do not paste with Ctrl+V.
    let paste_shortcut = if secure.is_terminal() {
        PasteShortcut::CtrlShiftV
    } else {
        config.paste_shortcut
    };
    input.set_paste_shortcut(paste_shortcut);
    input.set_layout_switch(config.layout_switch);
    input.set_injection_mode(config.injection);
    if debug_enabled() {
        eprintln!(
            "retype: switch decision: {} -> {} chars, layout {target_layout:?} \
             (injection: {}, paste: {})",
            typed.chars().count(),
            converted.chars().count(),
            config.injection.as_str(),
            paste_shortcut.as_str()
        );
    }
    if std::env::var_os("RETYPE_DEBUG_TEXT").is_some() {
        eprintln!("retype: typed={typed:?} converted={converted:?}");
    }
    let request = ReplacementRequest {
        target_layout,
        typed,
        converted,
        cursor_from_end,
    };
    capture_pause.store(text_history::now_ms() + 2500, Ordering::Relaxed);
    let layout_before = input.active_layout().map(|layout| layout.id).ok();
    // Direct typing is synchronous, so the input can be held for the whole
    // transaction and replayed afterwards. A paste is not held: its target
    // reads the clipboard asynchronously.
    let hold = match config.injection {
        InjectionMode::LayoutSwitch => input.hold_input(),
        InjectionMode::Paste => None,
    };
    let started = Instant::now();
    let outcome = {
        let mut target = SecuredTarget {
            inner: &mut *input,
            secure,
        };
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        executor.execute(&request)
    };
    let elapsed = started.elapsed();
    if let Some(before) = hold {
        input.release_input(before);
    }
    if debug_enabled() {
        eprintln!("retype: outcome: {outcome:?} in {} us", elapsed.as_micros());
    }
    if outcome == ReplacementOutcome::Replaced && config.injection == InjectionMode::Paste {
        // Paste mode does not switch the layout in the executor, but the next
        // word should be typed in the layout the text was converted to.
        if let Some(layout) = group_for_language(input, &target_language) {
            if let Err(error) = input.switch_layout(&layout) {
                if debug_enabled() {
                    eprintln!("retype: could not switch layout after paste: {error}");
                }
            }
        }
    }
    let layout_after = input.active_layout().map(|layout| layout.id).ok();
    let layout_changed = matches!((&layout_before, &layout_after), (Some(a), Some(b)) if a != b);
    if outcome == ReplacementOutcome::Replaced {
        play_feedback(&target_language, layout_changed);
    } else if !debug_enabled() {
        eprintln!("retype: replacement not applied: {outcome:?}");
    }
    outcome == ReplacementOutcome::Replaced
}

fn apply_switch(
    platform: &mut X11Platform,
    guard: &mut SyntheticGuard,
    secure: &secure_input::SharedSecureInput,
    capture_pause: &AtomicU64,
    field_text: Option<&field_text::FieldText>,
    switch: PendingSwitch,
) {
    let PendingSwitch {
        target_language,
        typed,
        converted,
        cursor_from_end,
    } = switch;
    if let Some(field) = field_text {
        if let Some(snapshot) =
            field.around_caret(verify_window(&typed), Duration::from_millis(200))
        {
            if snapshot.read_only {
                eprintln!("retype: the field is read-only; skipping replacement");
                return;
            }
            if !field_allows(&typed, &snapshot.before_caret) {
                eprintln!("retype: field does not end with the typed text; skipping replacement");
                return;
            }
        }
    }
    if std::env::var_os("RETYPE_DEBUG_TEXT").is_some() {
        eprintln!("retype: typed={typed:?} converted={converted:?}");
    }
    let Some(target_layout) = group_for_language(platform, &target_language) else {
        eprintln!("retype: no X11 layout for language `{target_language}`");
        return;
    };
    let request = ReplacementRequest {
        target_layout,
        typed,
        converted,
        cursor_from_end,
    };
    capture_pause.store(text_history::now_ms() + 2500, Ordering::Relaxed);
    let layout_before = platform.active_layout().map(|layout| layout.id).ok();
    let started = Instant::now();
    let outcome = {
        let mut target = SecuredTarget {
            inner: &mut *platform,
            secure,
        };
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        executor.execute(&request)
    };
    let elapsed = started.elapsed();
    if debug_enabled() {
        eprintln!("retype: outcome: {outcome:?} in {} us", elapsed.as_micros());
    }
    let layout_after = platform.active_layout().map(|layout| layout.id).ok();
    let layout_changed = matches!((&layout_before, &layout_after), (Some(a), Some(b)) if a != b);
    if outcome == ReplacementOutcome::Replaced {
        play_feedback(&target_language, layout_changed);
    } else if !debug_enabled() {
        eprintln!("retype: replacement not applied: {outcome:?}");
    }
    let injected = platform.take_injected();
    guard.arm(
        injected
            .into_iter()
            .map(|key| KeySignature::new(key.keycode as u32, key.pressed)),
        Instant::now(),
    );
}

/// One object that satisfies `ReplacementTarget`: a backend plus the
/// secure-input state from the AT-SPI monitor.
struct SecuredTarget<'a, T: ?Sized> {
    inner: &'a mut T,
    secure: &'a secure_input::SharedSecureInput,
}

impl<T: LayoutController + ?Sized> LayoutController for SecuredTarget<'_, T> {
    fn layouts(&self) -> PlatformResult<Vec<LayoutInfo>> {
        self.inner.layouts()
    }

    fn active_layout(&self) -> PlatformResult<LayoutInfo> {
        self.inner.active_layout()
    }

    fn set_layout(&mut self, id: &str) -> PlatformResult<()> {
        self.inner.set_layout(id)
    }
}

impl<T: TextInjector + ?Sized> TextInjector for SecuredTarget<'_, T> {
    fn prepare_text(&mut self, text: &str) -> PlatformResult<()> {
        self.inner.prepare_text(text)
    }

    fn type_text(&mut self, text: &str) -> PlatformResult<()> {
        self.inner.type_text(text)
    }

    fn send_backspaces(&mut self, count: usize) -> PlatformResult<()> {
        self.inner.send_backspaces(count)
    }

    fn move_caret_left(&mut self, count: usize) -> PlatformResult<()> {
        self.inner.move_caret_left(count)
    }
}

impl<T: ?Sized> SecureInputProvider for SecuredTarget<'_, T> {
    fn is_secure(&self) -> PlatformResult<bool> {
        self.secure.is_secure()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            Answer::Entry("beep".into()),
            Answer::Confirm(false),
        ]);
        assert!(edit_sound_events(&mut dialogs, &mut config));
        assert_eq!(config.get("sound-typo").as_deref(), Some("beep"));
        assert_eq!(config.get("sound-switch").as_deref(), Some("off"));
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
        let detector = dictionaries::detector_for(None, None);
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
        let detector = dictionaries::detector_for(None, None);
        let mut agent =
            Agent::new_with_detector(retype_agent::exclusion::ExclusionSet::default(), detector);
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
    fn validates_sound_files() {
        let dir = std::env::temp_dir();
        let good = dir.join(format!("retype-sound-{}.wav", std::process::id()));
        let bad = dir.join(format!("retype-sound-bad-{}.wav", std::process::id()));
        let mut wav = b"RIFF\x24\x00\x00\x00WAVE".to_vec();
        wav.extend(std::iter::repeat_n(0u8, 64));
        std::fs::write(&good, wav).unwrap();
        std::fs::write(&bad, b"not a wav").unwrap();
        assert!(sound_file_is_valid(good.to_str().unwrap()));
        assert!(!sound_file_is_valid(bad.to_str().unwrap()));
        assert!(!sound_file_is_valid("/does/not/exist.wav"));
        let _ = std::fs::remove_file(good);
        let _ = std::fs::remove_file(bad);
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
