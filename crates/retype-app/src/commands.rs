//! The `retype` subcommands.
//!
//! Each one is a thin wrapper over the shared crates; the daemon itself
//! lives in the parent module.

use std::process::ExitCode;

use retype_config::suggestions::Suggestions;
use retype_config::{Config, SnippetEntry};
use retype_linux::session::{DisplayServer, SessionInfo};
use retype_linux::X11Platform;
use retype_platform::{Clipboard as _, LayoutController};

use super::{dictionaries, input_access, sound, BUILD, VERSION};

/// Layout pair configured in `config`.
fn configured_pair(config: &Config) -> Result<retype_core::layout::LayoutPair, String> {
    let (layouts, _) = retype_config::layouts::load_layouts();
    let find = |id: &str| layouts.iter().find(|layout| layout.id == id).cloned();
    let a =
        find(&config.layout_a).ok_or_else(|| format!("layout `{}` not found", config.layout_a))?;
    let b =
        find(&config.layout_b).ok_or_else(|| format!("layout `{}` not found", config.layout_b))?;
    crate::daemon::pair_layouts(a, b).ok_or_else(|| {
        format!(
            "layouts `{}` and `{}` cannot be paired",
            config.layout_a, config.layout_b
        )
    })
}

pub(crate) fn run_text_command(
    convert: bool,
    args: &[String],
    path: Option<&std::path::Path>,
) -> ExitCode {
    let config = Config::load(path).unwrap_or_default();
    let expected = format!("{} or {}", config.layout_a, config.layout_b);
    let Some(from) = args.first() else {
        eprintln!("retype: expected a layout ({expected}) and text");
        return ExitCode::FAILURE;
    };
    let text = args[1..].join(" ");
    if text.is_empty() {
        eprintln!("retype: expected text");
        return ExitCode::FAILURE;
    }
    let pair = match configured_pair(&config) {
        Ok(pair) => pair,
        Err(error) => {
            eprintln!("retype: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = if convert {
        retype_agent::text::convert_with_pair(&pair, from, &text)
    } else {
        // Only `detect` needs the language models.
        let detector = dictionaries::detector_for_config(&config);
        retype_agent::text::detect_with(&pair, &detector, from, &text)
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

pub(crate) fn run_tool_command(
    kind: &str,
    args: &[String],
    path: Option<&std::path::Path>,
) -> ExitCode {
    if kind == "translit" {
        apply_transliteration(path);
    }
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

pub(crate) fn run_clipboard_command(args: &[String], path: Option<&std::path::Path>) -> ExitCode {
    use retype_agent::clipboard::ClipboardTool;

    let tool = match args.first().map(String::as_str) {
        Some("convert") => ClipboardTool::Convert,
        Some("translit") => {
            apply_transliteration(path);
            ClipboardTool::Transliterate
        }
        Some("case") => ClipboardTool::Case,
        _ => {
            eprintln!("retype: clipboard needs convert, translit, or case");
            return ExitCode::FAILURE;
        }
    };
    let config = Config::load(path).unwrap_or_default();
    match convert_clipboard(tool, &config) {
        Ok(converted) => {
            println!("{converted}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("retype: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Convert the clipboard text in place with one tool and return the result.
pub(crate) fn convert_clipboard(
    tool: retype_agent::clipboard::ClipboardTool,
    config: &Config,
) -> Result<String, String> {
    use retype_agent::clipboard::transform_with_pair;

    let mut platform = X11Platform::connect().map_err(|error| error.to_string())?;
    let text = match platform.get_text() {
        Ok(Some(text)) => text,
        Ok(None) => return Err("clipboard has no text".into()),
        Err(error) => return Err(error.to_string()),
    };
    let from = platform
        .active_layout()
        .ok()
        .and_then(|layout| layout.language);
    let pair = configured_pair(config)?;
    let converted = transform_with_pair(tool, &text, from.as_deref(), &pair)?;
    platform
        .set_text(&converted)
        .map_err(|error| error.to_string())?;
    Ok(converted)
}

pub(crate) fn run_search_command(args: &[String], path: Option<&std::path::Path>) -> ExitCode {
    let config = Config::load(path).unwrap_or_default();
    let text = args.join(" ");
    if text.trim().is_empty() {
        if crate::dialogs::has_display() {
            return crate::viewers::run_search_prompt(path);
        }
        eprintln!("retype: no search text given and no graphical display");
        return ExitCode::FAILURE;
    }
    crate::daemon::search_for(Some(text.trim().to_string()), &config.search_url);
    ExitCode::SUCCESS
}

pub(crate) fn run_config_command(args: &[String], path: Option<&std::path::Path>) -> ExitCode {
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
            let (Some(key), Some(_)) = (args.get(1), args.get(2)) else {
                eprintln!("retype: `config set` needs a key and a value");
                return ExitCode::FAILURE;
            };
            // Join like the other commands so an unquoted value with spaces
            // is not silently cut; an explicit empty argument still clears.
            let value = args[2..].join(" ");
            if let Err(error) = config.set(key, &value) {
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
                Some(path) => match write_private(path, &text) {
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

pub(crate) fn run_rules_command(args: &[String], path: Option<&std::path::Path>) -> ExitCode {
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
            // Same folding as rule matching, so a Cyrillic pattern is found
            // by any spelling of its case.
            let wanted = pattern.to_lowercase();
            let Some(index) = config
                .rules
                .iter()
                .position(|rule| rule.pattern.to_lowercase() == wanted)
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

pub(crate) fn run_snippets_command(args: &[String], path: Option<&std::path::Path>) -> ExitCode {
    let mut config = match Config::load(path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("retype: {error}");
            return ExitCode::FAILURE;
        }
    };
    let find = |config: &Config, trigger: &str| {
        // Same folding as the expansion matching (which is Unicode-aware):
        // an ASCII-only comparison would let a dead duplicate through for
        // Cyrillic triggers.
        let wanted = trigger.to_lowercase();
        config
            .snippets
            .iter()
            .position(|snippet| snippet.trigger.to_lowercase() == wanted)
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

/// Write a text file with user-only permissions, like the settings file.
fn write_private(path: &str, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(text.as_bytes())
}

/// Install the configured transliteration tables for this process.
fn apply_transliteration(path: Option<&std::path::Path>) {
    let config = Config::load(path).unwrap_or_default();
    crate::daemon::configure_transliteration(&config);
}

pub(crate) fn run_sound_command(args: &[String], path: Option<&std::path::Path>) -> ExitCode {
    use retype_config::SoundSettings;

    let mut config = match Config::load(path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("retype: {error}");
            return ExitCode::FAILURE;
        }
    };
    let event_known = |event: &str| SoundSettings::EVENTS.contains(&event);
    match args.first().map(String::as_str) {
        Some("list") | None => match args.get(1) {
            Some(event) if event_known(event) => {
                println!("{}", config.sounds.get(event));
            }
            Some(event) => {
                eprintln!("retype: unknown sound event `{event}`");
                return ExitCode::FAILURE;
            }
            None => {
                println!("available:");
                println!("  off");
                println!("  beep");
                for builtin in sound::Builtin::ALL {
                    println!("  {}", builtin.name());
                }
                for system in sound::system_sounds() {
                    println!("  system:{system}");
                }
                println!("current:");
                for event in SoundSettings::EVENTS {
                    println!("  {event} = {}", config.sounds.get(event));
                }
            }
        },
        Some("preview") => {
            let value = args[1..].join(" ");
            if value.is_empty() {
                eprintln!("retype: `sound preview` needs a value");
                return ExitCode::FAILURE;
            }
            sound::preview(&value);
        }
        Some("set") => {
            let (Some(event), Some(_)) = (args.get(1), args.get(2)) else {
                eprintln!("retype: `sound set` needs an event and a value");
                return ExitCode::FAILURE;
            };
            if !event_known(event) {
                eprintln!("retype: unknown sound event `{event}`");
                return ExitCode::FAILURE;
            }
            let value = args[2..].join(" ");
            if let Err(error) = checked_sound_value(&value) {
                eprintln!("retype: {error}");
                return ExitCode::FAILURE;
            }
            match config.set(&format!("sound-{event}"), &value) {
                Ok(()) => return save_config(&config, path),
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("import") => {
            let (Some(event), Some(file)) = (args.get(1), args.get(2)) else {
                eprintln!("retype: `sound import` needs an event and a file");
                return ExitCode::FAILURE;
            };
            if !event_known(event) {
                eprintln!("retype: unknown sound event `{event}`");
                return ExitCode::FAILURE;
            }
            match sound::install_custom(event, std::path::Path::new(file)) {
                Ok(installed) => {
                    match config.set(&format!("sound-{event}"), &installed.to_string_lossy()) {
                        Ok(()) => return save_config(&config, path),
                        Err(error) => {
                            eprintln!("retype: {error}");
                            return ExitCode::FAILURE;
                        }
                    }
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("reset") => {
            let events: Vec<&str> = match args.get(1) {
                Some(event) if event_known(event) => vec![event.as_str()],
                Some(event) => {
                    eprintln!("retype: unknown sound event `{event}`");
                    return ExitCode::FAILURE;
                }
                None => SoundSettings::EVENTS.to_vec(),
            };
            let defaults = SoundSettings::default();
            for event in events {
                if let Err(error) = config.set(&format!("sound-{event}"), &defaults.get(event)) {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            }
            return save_config(&config, path);
        }
        Some(other) => {
            eprintln!("retype: unknown sound action `{other}`");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

/// Check a configured sound value before saving it.
fn checked_sound_value(value: &str) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("empty sound value".into());
    }
    if value.eq_ignore_ascii_case("off")
        || value.eq_ignore_ascii_case("beep")
        || sound::Builtin::from_name(value).is_some()
    {
        return Ok(());
    }
    if let Some(rest) = value.strip_prefix("system:") {
        let Some((theme, name)) = rest.split_once('/') else {
            return Err("expected `system:<theme>/<name>`".into());
        };
        return sound::resolve_system(theme, name)
            .map(|_| ())
            .ok_or_else(|| {
                format!("no installed sound `{theme}/{name}`; see `retype sound list`")
            });
    }
    if std::path::Path::new(value).is_file() {
        Ok(())
    } else {
        Err(format!(
            "`{value}` is not a sound name or an existing file; see `retype sound list`"
        ))
    }
}

pub(crate) fn save_config(config: &Config, path: Option<&std::path::Path>) -> ExitCode {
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

pub(crate) fn run_suggestions_command(args: &[String], path: Option<&std::path::Path>) -> ExitCode {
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

pub(crate) fn run_input_access_command(args: &[String]) -> ExitCode {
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
pub(crate) fn ensure_input_access() -> bool {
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

pub(crate) fn confirm(args: &[String], prompt: &str) -> bool {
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

pub(crate) fn diagnose(config_path: Option<&std::path::Path>) -> ExitCode {
    let session = SessionInfo::detect();
    println!("retype {VERSION} (build {BUILD})");
    println!("session: {}", session.summary());
    println!("display server: {:?}", session.display_server);
    println!("x11 display: {:?}", session.x11_display);
    let input_access = input_access::InputAccessStatus::detect();
    let global_input = if session.supports_global_input() {
        "available".to_string()
    } else if session.display_server == DisplayServer::Wayland && input_access.is_ready() {
        "available (Wayland evdev/uinput)".to_string()
    } else {
        "limited".to_string()
    };
    println!("global input: {global_input}");
    print!("{}", input_access.summary());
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
                // The focused window comes from the GNOME layout extension;
                // it is what exclusions and per-app memory match against.
                if let Some(focus) = retype_wayland::layout_group::current_focus() {
                    println!(
                        "focused app: {} (pid {}){}",
                        focus.app,
                        focus.pid,
                        if focus.title.is_empty() {
                            String::new()
                        } else {
                            format!(" [{}]", focus.title)
                        }
                    );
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

/// Verify the detector against the bundled and optional system dictionaries.
pub(crate) fn run_words_command(args: &[String], path: Option<&std::path::Path>) -> ExitCode {
    let config = Config::load(path).unwrap_or_default();
    let (layouts, _) = retype_config::layouts::load_layouts();
    let language_of = |id: &str| {
        layouts
            .iter()
            .find(|layout| layout.id == id)
            .map(|layout| layout.language.clone())
            .unwrap_or_else(|| id.to_string())
    };
    let default_language = |word: &str| {
        if !word.is_ascii() {
            language_of(&config.layout_b)
        } else {
            language_of(&config.layout_a)
        }
    };
    match args.first().map(String::as_str) {
        Some("list") | None => {
            let all = retype_config::words::list_all();
            if all.is_empty() {
                println!("no learned words");
            }
            for (language, words) in all {
                for word in words {
                    println!("{language}\t{word}");
                }
            }
            ExitCode::SUCCESS
        }
        Some("add") => {
            let Some(word) = args.get(1) else {
                eprintln!("retype: `words add` needs a word");
                return ExitCode::FAILURE;
            };
            let language = args
                .get(2)
                .cloned()
                .unwrap_or_else(|| default_language(word));
            match retype_config::words::add(&language, word) {
                Ok(true) => {
                    println!("learned: {language} {word}");
                    ExitCode::SUCCESS
                }
                Ok(false) => {
                    println!("already learned: {language} {word}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: cannot save the word: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("remove" | "rm") => {
            let Some(word) = args.get(1) else {
                eprintln!("retype: `words remove` needs a word");
                return ExitCode::FAILURE;
            };
            let language = args
                .get(2)
                .cloned()
                .unwrap_or_else(|| default_language(word));
            match retype_config::words::remove(&language, word) {
                Ok(true) => {
                    println!("forgot: {language} {word}");
                    ExitCode::SUCCESS
                }
                Ok(false) => {
                    println!("not learned: {language} {word}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: cannot save the word: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some(other) => {
            eprintln!("retype: unknown words command `{other}`; expected list, add, or remove");
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn run_verify_command(path: Option<&std::path::Path>) -> ExitCode {
    let config = Config::load(path).unwrap_or_default();
    let detector = dictionaries::detector_for_config(&config);
    let (layouts, _) = retype_config::layouts::load_layouts();
    let find = |id: &str| layouts.iter().find(|layout| layout.id == id).cloned();
    let (Some(a), Some(b)) = (find(&config.layout_a), find(&config.layout_b)) else {
        eprintln!(
            "retype: layout pair `{}`/`{}` not found",
            config.layout_a, config.layout_b
        );
        return ExitCode::FAILURE;
    };
    let pair = match crate::daemon::pair_layouts(a.clone(), b.clone()) {
        Some(pair) => pair,
        None => {
            eprintln!(
                "retype: layouts `{}` and `{}` cannot be paired",
                config.layout_a, config.layout_b
            );
            return ExitCode::FAILURE;
        }
    };

    let Some(a_lang_idx) = detector.lang_index(&a.language) else {
        eprintln!("retype: detector has no model for `{}`", a.language);
        return ExitCode::FAILURE;
    };
    let Some(b_lang_idx) = detector.lang_index(&b.language) else {
        eprintln!("retype: detector has no model for `{}`", b.language);
        return ExitCode::FAILURE;
    };

    let mut failures = 0usize;
    let mut checked = 0usize;
    println!(
        "pair: {} ({}) <-> {} ({})",
        a.name, a.language, b.name, b.language
    );

    // For each language, words typed on the other layout must switch to this
    // language, and words typed correctly must not switch away.
    for (word_lang_idx, typed_layout, typed_lang_idx, word_layout) in [
        (b_lang_idx, &a, a_lang_idx, &b),
        (a_lang_idx, &b, b_lang_idx, &a),
    ] {
        for word in detector.models()[word_lang_idx].words() {
            if word.chars().count() < 1 || !word.chars().all(char::is_alphabetic) {
                continue;
            }
            let typed = match pair.convert_from(
                word,
                &word_layout.id,
                retype_core::layout::ConversionMode::Strict,
            ) {
                Some(t) => t,
                None => continue,
            };
            // Skip words that map to punctuation/symbols on the other layout
            // (e.g. `ё` -> backtick). The detector intentionally refuses such
            // tokens, and they are not the kind of mistyped text we verify.
            if typed == *word || !typed.chars().all(char::is_alphabetic) {
                continue;
            }
            if typed.chars().count() <= 2 && !detector.models()[word_lang_idx].has_core_word(word) {
                continue;
            }
            checked += 1;
            if detector.models()[typed_lang_idx].has_word(&typed) {
                continue;
            }
            if detector.decide(&typed, word, typed_lang_idx, word_lang_idx, true)
                != (retype_core::detect::Decision::Switch {
                    target: word_lang_idx,
                })
            {
                failures += 1;
                eprintln!("not switched: {typed} (want {word})");
            }
        }

        // Correctly typed words must not switch to the other language.
        for word in detector.models()[typed_lang_idx].words() {
            if word.chars().count() < 1 || !word.chars().all(char::is_alphabetic) {
                continue;
            }
            let converted = match pair.convert_from(
                word,
                &typed_layout.id,
                retype_core::layout::ConversionMode::Text,
            ) {
                Some(c) => c,
                None => continue,
            };
            checked += 1;
            if detector.models()[word_lang_idx].has_word(&converted) {
                continue;
            }
            if detector.decide(word, &converted, typed_lang_idx, word_lang_idx, true)
                == (retype_core::detect::Decision::Switch {
                    target: word_lang_idx,
                })
            {
                failures += 1;
                eprintln!("wrongly switched: {word} -> {converted}");
            }
        }
    }

    println!("verified {checked} words, {failures} failures");
    if failures == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
