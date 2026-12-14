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

use std::collections::VecDeque;
use std::error::Error;
use std::path::PathBuf;
use std::process::{Command as ProcessCommand, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use retype_agent::{
    Agent, AgentAction, ExclusionSet, KeySignature, LayoutMemory, ReplacementConfig,
    ReplacementExecutor, ReplacementOutcome, ReplacementRequest, SyntheticGuard,
};
use retype_config::suggestions::Suggestions;
use retype_config::{Config, SnippetEntry, UiLanguage};
use retype_core::learning::Suggestion;
use retype_core::prelude::{Rule, RuleSet, Snippet, SnippetSet};
use retype_linux::session::{DisplayServer, SessionInfo};
use retype_linux::{X11Event, X11Platform};
use retype_platform::{
    AppContextProvider, Clipboard as _, InjectionMode, Key, LayoutController, LayoutInfo,
    PasteShortcut, Result as PlatformResult, SecureInputProvider, TextInjector,
};
use retype_wayland::WaylandInput;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const BUILD: &str = env!("RETYPE_BUILD");
/// Upper bound for manual selection conversion.
const MAX_SELECTION_CHARS: usize = 4096;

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
        Command::RunWayland => match run_wayland(cli.config_path.as_deref()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("retype: {error}");
                ExitCode::FAILURE
            }
        },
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
        Command::Settings => run_settings_window(cli.config_path.as_deref()),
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
                                  (requires `input-access request`)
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
    retype history list|clear|copy <n>|pick|convert <n>
                                  inspect or act on the clipboard history
    retype diary list|search <query>|pick|save <n>|export <path>|clear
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
    let Some(features) = zenity_output(&[
        "--list",
        "--checklist",
        "--title=Retype Settings",
        "--text=Enable Retype features",
        "--separator=|",
        "--print-column=2",
        "--column=Enabled",
        "--column=Feature",
        if config.auto_switch { "TRUE" } else { "FALSE" },
        "auto-switch",
        if config.sound { "TRUE" } else { "FALSE" },
        "sound",
        if config.indicator { "TRUE" } else { "FALSE" },
        "indicator",
        if config.floating_indicator {
            "TRUE"
        } else {
            "FALSE"
        },
        "floating-indicator",
        if config.autocorrect { "TRUE" } else { "FALSE" },
        "autocorrect",
        if config.per_app_layout {
            "TRUE"
        } else {
            "FALSE"
        },
        "per-app-layout",
        if config.clipboard_history {
            "TRUE"
        } else {
            "FALSE"
        },
        "clipboard-history",
        if config.diary { "TRUE" } else { "FALSE" },
        "diary",
    ]) else {
        return ExitCode::SUCCESS;
    };
    if features.trim().is_empty() {
        return ExitCode::SUCCESS;
    }
    config.auto_switch = features.split('|').any(|v| v == "auto-switch");
    config.sound = features.split('|').any(|v| v == "sound");
    config.indicator = features.split('|').any(|v| v == "indicator");
    config.floating_indicator = features.split('|').any(|v| v == "floating-indicator");
    config.autocorrect = features.split('|').any(|v| v == "autocorrect");
    config.per_app_layout = features.split('|').any(|v| v == "per-app-layout");
    config.clipboard_history = features.split('|').any(|v| v == "clipboard-history");
    config.diary = features.split('|').any(|v| v == "diary");

    let english = config.ui_language == UiLanguage::En;
    if let Some(language) = zenity_output(&[
        "--list",
        "--radiolist",
        "--title=Retype Settings",
        "--text=Interface language",
        "--print-column=2",
        "--column=Selected",
        "--column=Language",
        if english { "TRUE" } else { "FALSE" },
        "English",
        if english { "FALSE" } else { "TRUE" },
        "Русский",
    ]) {
        config.ui_language = if language == "Русский" {
            UiLanguage::Ru
        } else {
            UiLanguage::En
        };
    }

    let english_path = zenity_output(&[
        "--entry",
        "--title=Retype Settings",
        "--text=English dictionary (.dic or plain text)",
        "--entry-text",
        config
            .dictionary_en
            .as_deref()
            .unwrap_or("/usr/share/hunspell/en_US.dic"),
    ]);
    if let Some(path) = english_path {
        config.dictionary_en = (!path.trim().is_empty() && !path.eq_ignore_ascii_case("none"))
            .then(|| path.trim().to_string());
    }
    let russian_path = zenity_output(&[
        "--entry",
        "--title=Retype Settings",
        "--text=Russian dictionary (.dic or plain text)",
        "--entry-text",
        config
            .dictionary_ru
            .as_deref()
            .unwrap_or("/usr/share/hunspell/ru_RU.dic"),
    ]);
    if let Some(path) = russian_path {
        config.dictionary_ru = (!path.trim().is_empty() && !path.eq_ignore_ascii_case("none"))
            .then(|| path.trim().to_string());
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
}

/// How long the daemon waits for a key before checking commands again.
const COMMAND_POLL: Duration = Duration::from_millis(200);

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
    let id = line.trim().strip_prefix("switch-layout ")?.trim();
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
    match Config::load(path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("retype: invalid configuration; using defaults: {error}");
            Config::default()
        }
    }
}

/// Apply the settings that shape the shared agent.
fn configure_agent(agent: &mut Agent, config: &Config) {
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

fn run(config_path: Option<&std::path::Path>) -> Result<(), Box<dyn Error>> {
    let Some(instance) = claim_instance()? else {
        return Ok(());
    };
    let commands = instance.command_listener().map(start_ipc_commands);
    let config = load_runtime_config(config_path);
    sound::set_enabled(config.sound);
    let exclusions = ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
    let hotkey_exclusions = exclusions.clone();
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
    let mut layout_memory = LayoutMemory::default();
    let auto_switch_state = Arc::new(AtomicBool::new(agent.auto_switch()));
    let sound_state = Arc::new(AtomicBool::new(config.sound));
    let autocorrect_state = Arc::new(AtomicBool::new(config.autocorrect));
    crate::sound::set_enabled(config.sound);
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
    if let Err(error) = platform.register_pause_hotkey("convert-selection", true) {
        eprintln!("retype: hotkey `convert-selection` is unavailable: {error}");
    }
    if let Err(error) = platform.register_pause_hotkey("convert-last-word", false) {
        eprintln!("retype: hotkey `convert-last-word` is unavailable: {error}");
    }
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
    let history = Arc::new(Mutex::new(text_history::load_history(&config)));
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
    loop {
        if let Some(commands) = &commands {
            while let Ok(IpcCommand::SwitchLayout(requested)) = commands.try_recv() {
                if let Some(id) = resolve_layout_request(&platform, &requested) {
                    match platform.set_layout(&id) {
                        Ok(()) => {}
                        Err(error) => eprintln!("retype: could not switch layout: {error}"),
                    }
                }
                refresh_tray_layout(&layout_state, &platform);
                tray::refresh();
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
            match next_x11_event_timeout(&mut platform, &mut queued, COMMAND_POLL)? {
                Some(event) => event,
                None => continue,
            }
        };
        let raw = match event {
            X11Event::Key(raw) => raw,
            X11Event::Hotkey(id) => {
                if debug_enabled() {
                    eprintln!("retype: hotkey {id}");
                }
                if let Some(tool) = selection_tool(&id) {
                    pending_selection = Some(tool);
                    continue;
                }
                if let AgentAction::Switch {
                    target_language,
                    typed,
                    converted,
                    cursor_from_end,
                    ..
                } = agent.on_hotkey(&id)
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
        let action = agent.on_key(event);
        if diary.enabled() && feed_diary(&key, &action, &mut diary_capture, &mut diary) {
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
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        thread::sleep(remaining.min(Duration::from_millis(5)));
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

/// Tool applied to the selected text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectionTool {
    Convert,
    Transliterate,
    Case,
    Number,
}

fn selection_tool(id: &str) -> Option<SelectionTool> {
    match id {
        "convert-selection" => Some(SelectionTool::Convert),
        "transliterate-selection" => Some(SelectionTool::Transliterate),
        "case-selection" => Some(SelectionTool::Case),
        "number-selection" => Some(SelectionTool::Number),
        _ => None,
    }
}

/// Apply a tool to the selection, or return `None` to do nothing.
fn converted_selection(
    tool: SelectionTool,
    selection: Option<String>,
    from: Option<String>,
) -> Option<String> {
    let selection = selection?;
    if selection.chars().count() > MAX_SELECTION_CHARS {
        eprintln!("retype: selection is too long (limit {MAX_SELECTION_CHARS} characters)");
        return None;
    }
    let from = from.as_deref().unwrap_or_default();
    let converted = match tool {
        SelectionTool::Convert => retype_agent::text::force_convert(from, &selection),
        SelectionTool::Transliterate => {
            let direction = if selection
                .chars()
                .any(|c| ('\u{0400}'..='\u{04ff}').contains(&c))
            {
                "ru"
            } else {
                "en"
            };
            retype_agent::text::transliterate(direction, &selection)
        }
        SelectionTool::Case => Ok(retype_agent::text::invert_case(&selection)),
        SelectionTool::Number => retype_agent::text::number_to_words(selection.trim()),
    };
    match converted {
        Ok(converted) => (converted != selection).then_some(converted),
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
        if let Err(error) = platform.replace_selection(&converted, secure.is_terminal()) {
            eprintln!("retype: cannot replace selection: {error}");
        }
    }
}

/// Wayland variant of [`convert_selected_text`].
fn convert_selected_text_wayland(
    input: &mut WaylandInput,
    secure: &secure_input::SharedSecureInput,
    exclusions: &ExclusionSet,
    config: &Config,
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
    if let Some(converted) = converted_selection(SelectionTool::Convert, selection, from) {
        input.set_paste_shortcut(if secure.is_terminal() {
            PasteShortcut::CtrlShiftV
        } else {
            config.paste_shortcut
        });
        if let Err(error) = input.replace_selection(&converted) {
            eprintln!("retype: cannot replace selection: {error}");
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
    let config = load_runtime_config(config_path);
    sound::set_enabled(config.sound);
    let exclusions = ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
    let context_exclusions = exclusions.clone();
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
    let mut layout_memory = LayoutMemory::default();
    let auto_switch_state = Arc::new(AtomicBool::new(agent.auto_switch()));
    let sound_state = Arc::new(AtomicBool::new(config.sound));
    let autocorrect_state = Arc::new(AtomicBool::new(config.autocorrect));
    crate::sound::set_enabled(config.sound);
    let layout_state = Arc::new(Mutex::new(String::from("?")));
    let mut input = WaylandInput::open()?;
    input.set_paste_shortcut(config.paste_shortcut);
    input.set_injection_mode(config.injection);
    input.set_layout_switch(config.layout_switch);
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
    let history = Arc::new(Mutex::new(text_history::load_history(&config)));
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
    loop {
        if let Some(commands) = &commands {
            while let Ok(IpcCommand::SwitchLayout(requested)) = commands.try_recv() {
                if let Some(id) = resolve_layout_request(&input, &requested) {
                    if let Err(error) = input.switch_layout(&id) {
                        eprintln!("retype: could not switch layout: {error}");
                    }
                }
                refresh_tray_layout(&layout_state, &input);
                tray::refresh();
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
            match input.next_key_timeout(COMMAND_POLL)? {
                Some(event) => event,
                None => continue,
            }
        };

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
        let mut action = AgentAction::None;
        let chord = config.hotkeys.iter().find_map(|(id, chord)| {
            let chord = (*chord)?;
            chord
                .matches(&event.key, event.ctrl, event.alt, event.shift, event.meta)
                .then(|| id.clone())
        });
        if let Some(id) = chord {
            action = agent.on_hotkey(&id);
            if let Some(suggestion) = agent.take_suggestion() {
                offer_suggestion(&suggestion);
            }
            auto_switch_state.store(agent.auto_switch(), Ordering::Relaxed);
            refresh_tray_layout(&layout_state, &input);
        } else if event.key == Key::Pause {
            if event.shift {
                // Wait for Shift to be released so the paste chord is clean.
                input.wait_modifiers_released()?;
                convert_selected_text_wayland(&mut input, &secure, &context_exclusions, &config);
                refresh_tray_layout(&layout_state, &input);
            } else {
                action = agent.on_hotkey("convert-last-word");
            }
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
            action = agent.on_key(event);
        }

        if diary.enabled() && feed_diary(&key, &action, &mut diary_capture, &mut diary) {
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
        if let Some(snapshot) = field.around_caret(320, Duration::from_millis(200)) {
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
        if let Some(snapshot) = field.around_caret(320, Duration::from_millis(200)) {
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
    let outcome = {
        let mut target = SecuredTarget {
            inner: &mut *input,
            secure,
        };
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        executor.execute(&request)
    };
    if let Some(before) = hold {
        input.release_input(before);
    }
    if debug_enabled() {
        eprintln!("retype: outcome: {outcome:?}");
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
    if outcome == ReplacementOutcome::Replaced && layout_changed {
        sound::play_switch();
    } else if outcome != ReplacementOutcome::Replaced && !debug_enabled() {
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
        if let Some(snapshot) = field.around_caret(320, Duration::from_millis(200)) {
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
    let outcome = {
        let mut target = SecuredTarget {
            inner: &mut *platform,
            secure,
        };
        let mut executor = ReplacementExecutor::new(&mut target, ReplacementConfig::default());
        executor.execute(&request)
    };
    if debug_enabled() {
        eprintln!("retype: outcome: {outcome:?}");
    }
    let layout_after = platform.active_layout().map(|layout| layout.id).ok();
    let layout_changed = matches!((&layout_before, &layout_after), (Some(a), Some(b)) if a != b);
    if outcome == ReplacementOutcome::Replaced && layout_changed {
        sound::play_switch();
    } else if outcome != ReplacementOutcome::Replaced && !debug_enabled() {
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
    fn corrupt_runtime_config_falls_back_to_defaults() {
        let path = std::env::temp_dir().join(format!(
            "retype-corrupt-runtime-{}.conf",
            std::process::id()
        ));
        std::fs::write(&path, "auto-switch = definitely\n").unwrap();
        let config = load_runtime_config(Some(&path));
        let _ = std::fs::remove_file(&path);
        assert_eq!(config, Config::default());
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
        assert_eq!(parse_ipc_command("quit"), None);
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
