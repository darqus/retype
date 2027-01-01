//! macOS agent shell.
//!
//! Thin by design: capture and OS primitives come from `retype-macos`, and
//! every decision comes from the shared `retype-agent`.

#[cfg(target_os = "macos")]
mod app {
    use std::error::Error;
    use std::time::{Duration, Instant};

    use retype_agent::{
        Agent, AgentAction, ExclusionSet, ReplacementConfig, ReplacementExecutor,
        ReplacementRequest, SelectionTool,
    };
    use retype_core::prelude::{Rule, RuleSet, Snippet, SnippetSet};
    use retype_macos::{MacosKeyCapture, MacosPlatform};
    use retype_platform::{
        AppContextProvider, HotkeyChord, HotkeyKey, InputEvent, Key, KeyCapture, LayoutController,
        SecureInputProvider,
    };

    pub fn diagnose() -> Result<(), Box<dyn Error>> {
        println!("retype-mac {}", env!("CARGO_PKG_VERSION"));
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
            .map(|(id, ..)| id)
            .collect();
        for (id, chord) in &config.hotkeys {
            if let Some(chord) = chord {
                if !active.contains(id) {
                    println!("hotkey {id} ({chord}): not available on this platform");
                }
            }
        }
        let platform = MacosPlatform::new();
        println!("accessibility: {}", platform.accessibility_trusted());
        println!("input monitoring: {}", platform.input_monitoring_granted());
        println!("post events: {}", platform.post_event_access());
        println!(
            "secure input: {}",
            match platform.is_secure() {
                Ok(true) => "active",
                Ok(false) => "inactive",
                Err(_) => "unknown",
            }
        );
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
        Ok(())
    }

    /// Open a System Settings privacy pane, where possible.
    fn open_privacy_pane(anchor: &str) {
        let _ = std::process::Command::new("open")
            .arg(format!(
                "x-apple.systempreferences:com.apple.preference.security?{anchor}"
            ))
            .spawn();
    }

    pub fn run() -> Result<(), Box<dyn Error>> {
        // One agent per session: a second copy would install a second tap.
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
        let mut platform = MacosPlatform::new();
        if !platform.accessibility_trusted() {
            eprintln!(
                "macOS: Accessibility permission lets Retype capture keys and \
                 read the focused control; opening the System Settings pane."
            );
            open_privacy_pane("Privacy_Accessibility");
        }
        if !platform.input_monitoring_granted() {
            eprintln!("macOS: Input Monitoring permission is required to capture keys.");
            let _ = platform.request_input_monitoring();
        }
        if !platform.post_event_access() {
            let _ = platform.request_post_event_access();
        }
        if !platform.accessibility_trusted() || !platform.input_monitoring_granted() {
            eprintln!(
                "Grant both permissions to `retype-mac`, then restart it: \
                 nothing is switched until they are verified."
            );
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "missing macOS input permissions",
            )
            .into());
        }
        // Startup check only; off unless `update-check = true`, no timer.
        retype_update::spawn_auto_check(env!("CARGO_PKG_VERSION"), None);
        let mut capture = MacosKeyCapture::start()?;
        for (id, keycode, ctrl, alt, shift, meta) in configured_hotkeys(&config) {
            if let Err(error) = capture.register_hotkey(&id, keycode, ctrl, alt, shift, meta) {
                eprintln!("retype: hotkey `{id}` is unavailable: {error}");
            }
        }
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
        loop {
            let event = match capture.next_input()? {
                InputEvent::Key(event) => event,
                InputEvent::Hotkey(id) => {
                    if id == "update-check" {
                        // Explicit menu bar click: the check runs off the input
                        // thread and only downloads after a user confirmation.
                        retype_update::spawn_manual_check(env!("CARGO_PKG_VERSION"), None);
                        continue;
                    }
                    if let Some(tool) = SelectionTool::from_hotkey(&id) {
                        let selection = platform.selected_text();
                        let from = platform
                            .active_layout()
                            .ok()
                            .and_then(|layout| layout.language);
                        match selection {
                            Some(selection) => match tool.apply(&selection, from.as_deref()) {
                                Ok(Some(converted)) => {
                                    if let Err(error) = platform.set_selected_text(&converted) {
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
                        if editable(&platform) {
                            apply(
                                &mut platform,
                                &target_language,
                                &typed,
                                &converted,
                                cursor_from_end,
                            )?;
                        }
                    }
                    continue;
                }
                InputEvent::IndicatorClicked => continue,
                InputEvent::PointerClick => {
                    agent.on_pointer_click();
                    continue;
                }
            };

            if last_context.elapsed() >= Duration::from_millis(250) {
                last_context = Instant::now();
                if let Ok(app) = platform.foreground() {
                    agent.set_context(&app);
                }
                agent.set_secure(platform.is_secure().unwrap_or(true));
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
                } => {
                    if editable(&platform) {
                        apply(
                            &mut platform,
                            &target_language,
                            &typed,
                            &converted,
                            cursor_from_end,
                        )?;
                    }
                }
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

    /// Whether the focused element accepts text; unknown elements pass.
    fn editable(platform: &MacosPlatform) -> bool {
        let editable = platform.focused_is_editable();
        if editable == Some(false) {
            eprintln!("retype: the focused element is not editable; skipping replacement");
        }
        editable.unwrap_or(true)
    }

    /// Actions the macOS shell can actually perform.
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

    /// Chord used when the configured key does not exist on a Mac keyboard.
    fn fallback_chord(id: &str) -> Option<HotkeyChord> {
        Some(match id {
            "toggle-auto-switch" => HotkeyChord::new(HotkeyKey::Char('k'), true, true, false, true),
            "undo-conversion" => HotkeyChord::new(HotkeyKey::Char('z'), true, true, false, true),
            "convert-last-word" => HotkeyChord::new(HotkeyKey::Char('p'), true, true, false, true),
            "convert-selection" => HotkeyChord::new(HotkeyKey::Char('x'), false, false, true, true),
            "case-selection" => HotkeyChord::new(HotkeyKey::Char('x'), false, true, false, true),
            "transliterate-selection" => {
                HotkeyChord::new(HotkeyKey::Char('t'), false, true, false, true)
            }
            "number-selection" => HotkeyChord::new(HotkeyKey::Char('n'), true, true, false, true),
            _ => return None,
        })
    }

    /// Register the configured hotkeys this shell supports.
    ///
    /// A key a Mac keyboard lacks (Pause, Scroll Lock) falls back to the
    /// documented platform chord, and anything still unrepresentable is
    /// reported instead of failing silently.
    fn configured_hotkeys(
        config: &retype_config::Config,
    ) -> Vec<(String, u16, bool, bool, bool, bool)> {
        let mut hotkeys = Vec::new();
        for (id, chord) in &config.hotkeys {
            if !SHELL_HOTKEYS.contains(&id.as_str()) {
                continue;
            }
            let Some(mut chord) = *chord else {
                continue;
            };
            let mut keycode = retype_macos::hotkeys::macos_keycode(chord.key);
            if keycode.is_none() {
                if let Some(fallback) = fallback_chord(id) {
                    if let Some(code) = retype_macos::hotkeys::macos_keycode(fallback.key) {
                        eprintln!(
                            "retype: hotkey `{id}` uses a key a Mac keyboard lacks; \
                             using {fallback}"
                        );
                        chord = fallback;
                        keycode = Some(code);
                    }
                }
            }
            let Some(keycode) = keycode else {
                eprintln!("retype: hotkey `{id}` uses a key a Mac keyboard lacks; skipping it");
                continue;
            };
            let modifiers = (chord.ctrl, chord.alt, chord.shift, chord.meta);
            if hotkeys.iter().any(|(_, known, ctrl, alt, shift, meta)| {
                *known == keycode && (*ctrl, *alt, *shift, *meta) == modifiers
            }) {
                eprintln!("retype: hotkey `{id}` collides with another action; keeping the first");
                continue;
            }
            hotkeys.push((
                id.clone(),
                keycode,
                chord.ctrl,
                chord.alt,
                chord.shift,
                chord.meta,
            ));
        }
        hotkeys
    }

    fn apply(
        platform: &mut MacosPlatform,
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

#[cfg(target_os = "macos")]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result: Result<(), Box<dyn std::error::Error>> = match args.first().map(String::as_str) {
        None | Some("run") => {
            std::thread::Builder::new()
                .name("retype-macos-agent".into())
                .spawn(|| {
                    if let Err(error) = app::run() {
                        eprintln!("retype: {error}");
                        std::process::exit(1);
                    }
                })
                .expect("spawn the agent thread");
            match retype_macos::menu_bar::run() {
                Ok(()) => Ok(()),
                Err(error) => Err(std::io::Error::other(error).into()),
            }
        }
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
            println!("retype-mac {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("--help") | Some("help") | Some("-h") => {
            print_help();
            Ok(())
        }
        Some(other) => {
            eprintln!("retype-mac: unknown argument `{other}`");
            std::process::exit(2);
        }
    };
    if let Err(error) = result {
        eprintln!("retype: {error}");
        std::process::exit(1);
    }
}

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
fn print_help() {
    println!(
        "retype-mac {}

USAGE:
    retype-mac [run]                start the macOS agent
    retype-mac --diagnose           print layouts, permissions, and config
    retype-mac convert <en|ru> <text>
    retype-mac detect <en|ru> <text>
    retype-mac translit <ru|en> <text>
    retype-mac case <text>
    retype-mac number <number|N-M>
    retype-mac config list|get <key>|set <key> <value>
    retype-mac update check|download [dir]|verify <manifest> <file>
    retype-mac update keygen <key-file>|sign <manifest> <key-file>
    retype-mac --autostart-enable   start at login
    retype-mac --autostart-disable  remove the login entry
    retype-mac --autostart-status   print the login entry state
    retype-mac --version
    retype-mac --help",
        env!("CARGO_PKG_VERSION")
    );
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("retype-mac is only available on macOS");
}
