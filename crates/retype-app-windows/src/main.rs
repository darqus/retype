//! Windows agent shell.
//!
//! This is intentionally thin: capture and OS primitives come from
//! `retype-windows`, and every decision comes from the shared `retype-agent`.

#[cfg(windows)]
mod app {
    use std::error::Error;
    use std::time::{Duration, Instant};

    use retype_agent::{
        Agent, AgentAction, ExclusionSet, ReplacementConfig, ReplacementExecutor,
        ReplacementRequest, SelectionTool,
    };
    use retype_core::prelude::{Rule, RuleSet, Snippet, SnippetSet};
    use retype_platform::{
        AppContextProvider, HotkeyChord, InputEvent, Key, KeyCapture, LayoutController,
        SecureInputProvider, TextInjector,
    };
    use retype_windows::{
        WindowsKeyCapture, WindowsPlatform, HOTKEY_MOD_ALT, HOTKEY_MOD_CTRL, HOTKEY_MOD_SHIFT,
        HOTKEY_MOD_WIN,
    };

    pub fn diagnose() -> Result<(), Box<dyn Error>> {
        println!("retype-win {}", env!("CARGO_PKG_VERSION"));
        println!(
            "autostart: {}",
            if retype_startup::is_enabled() {
                "enabled"
            } else {
                "disabled"
            }
        );
        let config = retype_config::Config::load(None)?;
        println!(
            "config: auto-switch={} exclusions={}",
            config.auto_switch,
            config.exclusions.len()
        );
        let active: Vec<String> = configured_hotkeys(&config)
            .into_iter()
            .map(|(id, _, _)| id)
            .collect();
        for (id, chord) in &config.hotkeys {
            if let Some(chord) = chord {
                if !active.contains(id) {
                    println!("hotkey {id} ({chord}): not available on this platform");
                }
            }
        }
        let platform = WindowsPlatform::new();
        for layout in platform.layouts()? {
            println!(
                "layout {}: {} [{}]",
                layout.id,
                layout.name,
                layout.language.as_deref().unwrap_or("?")
            );
        }
        match platform.active_layout() {
            Ok(layout) => println!("active layout: {} ({})", layout.name, layout.id),
            Err(error) => println!("active layout: error: {error}"),
        }
        println!(
            "foreground elevated: {}",
            platform.foreground_is_elevated().unwrap_or(false)
        );
        println!(
            "focused editable: {}",
            platform.focused_is_editable().unwrap_or(true)
        );
        println!(
            "secure input: {}",
            match platform.is_secure() {
                Ok(true) => "active",
                Ok(false) => "inactive",
                Err(_) => "unknown",
            }
        );
        Ok(())
    }

    pub fn run() -> Result<(), Box<dyn Error>> {
        // One agent per session: a second copy would install a second hook.
        let _instance = match retype_startup::instance::InstanceGuard::acquire() {
            Ok(guard) => guard,
            Err(retype_startup::instance::InstanceError::AlreadyRunning) => {
                eprintln!("retype: another instance is already running");
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        let config = match retype_config::Config::load(None) {
            Ok(config) => config,
            Err(error) => {
                eprintln!("Retype: invalid configuration; using defaults: {error}");
                retype_config::Config::default()
            }
        };
        let exclusions = ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
        let mut platform = WindowsPlatform::new();
        let mut capture = WindowsKeyCapture::start_with_hotkeys(configured_hotkeys(&config))?;
        if let Err(error) = retype_windows::start_tray() {
            eprintln!("retype: tray unavailable: {error}");
        }
        // Startup check only; off unless `update-check = true`, no timer.
        retype_update::spawn_auto_check(env!("CARGO_PKG_VERSION"), None);
        let mut agent = Agent::new(exclusions).with_auto_switch(config.auto_switch);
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
            std::time::Duration::from_millis(config.short_press_ms),
        );
        agent.set_autocorrect(config.autocorrect);
        agent.set_autocorrect_caps(config.autocorrect_caps);
        agent.set_autocorrect_abbreviations(config.autocorrect_abbreviations);
        agent.set_autocorrect_nearest(config.autocorrect_nearest);
        agent.set_snippets(SnippetSet::new(
            config
                .snippets
                .iter()
                .map(|snippet| {
                    let mut entry =
                        Snippet::new(snippet.trigger.clone(), snippet.replacement.clone());
                    entry.enabled = snippet.enabled;
                    entry
                })
                .collect(),
        ));
        agent.set_snippet_trigger(config.snippet_trigger);
        agent.set_snippet_terminators(std::collections::HashSet::from([' ']));
        agent.set_shift_switch(config.shift_switch);
        agent.set_alt_tap_undo(config.alt_tap_undo);
        agent.set_arrow_undo(config.arrow_undo);
        agent.set_ignore_hotkeys_when_paused(config.ignore_hotkeys_paused);
        agent.set_learn_words(config.learn_words);
        if config.hotkeys != retype_config::default_hotkeys() {
            eprintln!(
                "retype: custom hotkeys are not applied on this platform yet; \
                 using the built-in set"
            );
        }
        if let Ok(active) = platform.active_layout() {
            if let Some(language) = active.language {
                agent.set_active_layout(&language);
            }
        }

        let mut last_context = Instant::now() - Duration::from_secs(1);
        let mut warned_elevated = false;
        let mut elevated = false;
        let mut editable = true;
        loop {
            let event = match capture.next_input()? {
                InputEvent::Key(event) => event,
                InputEvent::Hotkey(id) => {
                    if id == "quit" {
                        return Ok(());
                    }
                    if id == "input-unavailable" {
                        // The hook supervisor gave up: stop guessing but keep
                        // the tray and manual actions available.
                        agent.set_auto_switch(false);
                        eprintln!("retype: automatic switching is off");
                        continue;
                    }
                    if id == "update-check" {
                        // Explicit tray click: the check runs off the input
                        // thread and only downloads after a user confirmation.
                        retype_update::spawn_manual_check(env!("CARGO_PKG_VERSION"), None);
                        continue;
                    }
                    if let Some(tool) = SelectionTool::from_hotkey(&id) {
                        let selection = platform.copy_selection();
                        let from = platform
                            .active_layout()
                            .ok()
                            .and_then(|layout| layout.language);
                        match selection {
                            Some(selection) => match tool.apply(&selection, from.as_deref()) {
                                Ok(Some(converted)) => {
                                    // Typing over the selection replaces it.
                                    if let Err(error) = platform.type_text(&converted) {
                                        eprintln!("retype: {error}");
                                    }
                                }
                                Ok(None) => {}
                                Err(error) => eprintln!("retype: {error}"),
                            },
                            None => eprintln!("retype: no selected text"),
                        }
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
                        apply(
                            &mut platform,
                            &target_language,
                            &typed,
                            &converted,
                            cursor_from_end,
                        )?;
                    }
                    continue;
                }
                InputEvent::IndicatorClicked => continue,
            };

            if last_context.elapsed() >= Duration::from_millis(250) {
                last_context = Instant::now();
                if let Ok(app) = platform.foreground() {
                    agent.set_context(&app);
                }
                // Fail closed when secure-input state cannot be read.
                agent.set_secure(platform.is_secure().unwrap_or(true));
                editable = platform.focused_is_editable().unwrap_or(true);
                if !editable {
                    agent.reset();
                }
                // A higher integrity level blocks both capture and injection.
                elevated = platform.foreground_is_elevated().unwrap_or(false)
                    && !platform.current_is_elevated();
                if elevated && !warned_elevated {
                    eprintln!(
                        "retype: the foreground application is elevated; \
                         run retype-win as administrator to handle it"
                    );
                    warned_elevated = true;
                } else if !elevated {
                    warned_elevated = false;
                }
            }

            if !editable || elevated {
                // Never inject into a read-only or higher-integrity window.
                continue;
            }

            if matches!(event.key, Key::Space | Key::Enter | Key::Tab) {
                if let Ok(active) = platform.active_layout() {
                    if let Some(language) = active.language {
                        agent.set_active_layout(&language);
                    }
                }
            }

            match agent.on_key(event) {
                AgentAction::Switch {
                    target_language,
                    typed,
                    converted,
                    cursor_from_end,
                    ..
                } => apply(
                    &mut platform,
                    &target_language,
                    &typed,
                    &converted,
                    cursor_from_end,
                )?,
                AgentAction::SwitchLayout { target_language } => {
                    if let Some(layout) = platform
                        .layouts()?
                        .into_iter()
                        .find(|layout| layout.language.as_deref() == Some(target_language.as_str()))
                    {
                        let _ = platform.set_layout(&layout.id);
                    }
                }
                _ => {}
            }
        }
    }

    /// Actions the Windows shell can actually perform.
    const SHELL_HOTKEYS: &[&str] = &[
        "toggle-auto-switch",
        "undo-conversion",
        "convert-last-word",
        "convert-selection",
        "case-selection",
        "transliterate-selection",
        "number-selection",
        "expand-snippet",
    ];

    /// Register the configured hotkeys this shell supports.
    ///
    /// A chord whose key has no Windows virtual key is reported and skipped
    /// instead of failing silently; a duplicate keeps the first action.
    fn configured_hotkeys(config: &retype_config::Config) -> Vec<(String, u32, u32)> {
        let mut hotkeys: Vec<(String, u32, u32)> = Vec::new();
        for (id, chord) in &config.hotkeys {
            if !SHELL_HOTKEYS.contains(&id.as_str()) {
                continue;
            }
            let Some(chord) = chord else {
                continue;
            };
            let Some(key) = retype_windows::hotkeys::windows_virtual_key(chord.key) else {
                eprintln!("retype: hotkey `{id}` uses a key Windows cannot register; skipping it");
                continue;
            };
            let modifiers = hotkey_modifiers(chord);
            if hotkeys
                .iter()
                .any(|(_, known_mods, known_key)| *known_mods == modifiers && *known_key == key)
            {
                eprintln!("retype: hotkey `{id}` collides with another action; keeping the first");
                continue;
            }
            hotkeys.push((id.clone(), modifiers, key));
        }
        hotkeys
    }

    fn hotkey_modifiers(chord: &HotkeyChord) -> u32 {
        (if chord.ctrl { HOTKEY_MOD_CTRL } else { 0 })
            | (if chord.alt { HOTKEY_MOD_ALT } else { 0 })
            | (if chord.shift { HOTKEY_MOD_SHIFT } else { 0 })
            | (if chord.meta { HOTKEY_MOD_WIN } else { 0 })
    }

    fn apply(
        platform: &mut WindowsPlatform,
        target_language: &str,
        typed: &str,
        converted: &str,
        cursor_from_end: Option<usize>,
    ) -> Result<(), Box<dyn Error>> {
        let target_layout = platform
            .layouts()?
            .into_iter()
            .find(|layout| layout.language.as_deref() == Some(target_language))
            .map(|layout| layout.id);
        let Some(target_layout) = target_layout else {
            return Ok(());
        };
        let request = ReplacementRequest {
            target_layout,
            typed: typed.to_string(),
            converted: converted.to_string(),
            cursor_from_end,
        };
        let mut executor = ReplacementExecutor::new(platform, ReplacementConfig::default());
        let _ = executor.execute(&request);
        Ok(())
    }
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result: Result<(), Box<dyn std::error::Error>> = match args.first().map(String::as_str) {
        None | Some("run") => app::run(),
        Some("--diagnose") | Some("diagnose") => app::diagnose(),
        Some("convert") | Some("detect") => {
            let convert = args.first().map(String::as_str) == Some("convert");
            match retype_agent::text::run(convert, &args[1..]) {
                Ok(output) => {
                    println!("{output}");
                    Ok(())
                }
                Err(error) => {
                    Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, error).into())
                }
            }
        }
        Some("translit") | Some("case") | Some("number") => {
            let command = args.first().map(String::as_str).unwrap_or_default();
            match retype_agent::text::run_tool(command, &args[1..]) {
                Ok(output) => {
                    println!("{output}");
                    Ok(())
                }
                Err(error) => {
                    Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, error).into())
                }
            }
        }
        Some("update") => {
            let code =
                retype_update::run_update_command(&args[1..], None, env!("CARGO_PKG_VERSION"));
            if code == std::process::ExitCode::SUCCESS {
                Ok(())
            } else {
                std::process::exit(1);
            }
        }
        Some("config") => run_config(&args[1..]),
        Some("--autostart-enable") | Some("autostart-enable") => match retype_startup::enable() {
            Ok(location) => {
                println!("autostart enabled: {location}");
                Ok(())
            }
            Err(error) => Err(error.into()),
        },
        Some("--autostart-disable") | Some("autostart-disable") => {
            match retype_startup::disable() {
                Ok(removed) => {
                    println!(
                        "autostart {}",
                        if removed {
                            "disabled"
                        } else {
                            "was not enabled"
                        }
                    );
                    Ok(())
                }
                Err(error) => Err(error.into()),
            }
        }
        Some("--autostart-status") | Some("autostart-status") => {
            println!(
                "autostart: {}",
                if retype_startup::is_enabled() {
                    "enabled"
                } else {
                    "disabled"
                }
            );
            Ok(())
        }
        Some("--version") | Some("version") => {
            println!("retype-win {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("--help") | Some("help") | Some("-h") => {
            print_help();
            Ok(())
        }
        Some(other) => {
            eprintln!("retype-win: unknown argument `{other}`");
            std::process::exit(2);
        }
    };
    if let Err(error) = result {
        eprintln!("retype: {error}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn run_config(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut config = retype_config::Config::load(None)?;
    match args.first().map(String::as_str) {
        Some("list") | None => {
            print!("{}", config.to_text());
            Ok(())
        }
        Some("get") => {
            let key = args.get(1).ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "config get needs a key")
            })?;
            match config.get(key) {
                Some(value) => {
                    println!("{value}");
                    Ok(())
                }
                None => Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("`{key}` is not a scalar setting; use `config list`"),
                )
                .into()),
            }
        }
        Some("set") => {
            let (Some(key), Some(value)) = (args.get(1), args.get(2)) else {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "config set needs a key and a value",
                )
                .into());
            };
            config.set(key, value)?;
            let saved = config.save(None)?;
            println!("saved: {}", saved.display());
            Ok(())
        }
        Some(other) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("unknown config command `{other}`"),
        )
        .into()),
    }
}

#[cfg(windows)]
fn print_help() {
    println!(
        "retype-win {}

USAGE:
    retype-win [run]                start the Windows agent
    retype-win --diagnose           print layouts, config, and permissions
    retype-win convert <en|ru> <text>
    retype-win detect <en|ru> <text>
    retype-win translit <ru|en> <text>
    retype-win case <text>
    retype-win number <number|N-M>
    retype-win config list|get <key>|set <key> <value>
    retype-win update check|download [dir]|verify <manifest> <file>
    retype-win update keygen <key-file>|sign <manifest> <key-file>
    retype-win --autostart-enable   start at login
    retype-win --autostart-disable  remove the login entry
    retype-win --autostart-status   print the login entry state
    retype-win --version
    retype-win --help",
        env!("CARGO_PKG_VERSION")
    );
}

#[cfg(not(windows))]
fn main() {
    eprintln!("retype-win is only available on Windows");
}
