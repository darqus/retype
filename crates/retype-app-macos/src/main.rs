//! macOS agent shell.
//!
//! Thin by design: capture and OS primitives come from `retype-macos`, and
//! every decision comes from the shared `retype-agent`.

#[cfg(target_os = "macos")]
mod app {
    use std::collections::HashSet;
    use std::error::Error;
    use std::path::Path;
    use std::sync::atomic::AtomicU64;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use retype_agent::clipboard::ClipboardTool;
    use retype_agent::{
        is_editing_chord, Agent, AgentAction, ExclusionSet, LayoutMemory, ReplacementConfig,
        ReplacementExecutor, ReplacementOutcome, ReplacementRequest, SelectionTool,
    };
    use retype_config::Config;
    use retype_core::layout::LayoutPair;
    use retype_core::prelude::{Rule, RuleSet, Snippet, SnippetSet};
    use retype_desktop::learn::{handle_learning, WordOffer};
    use retype_desktop::text_history;
    use retype_desktop::SecureFlag;
    use retype_macos::{MacosKeyCapture, MacosPlatform};
    use retype_platform::{
        AppContextProvider, Clipboard as _, HotkeyChord, HotkeyKey, InputEvent, Key, KeyCapture,
        LayoutController, PlatformError, SecureInputProvider, TextInjector,
    };
    use retype_sound as sound;
    use retype_startup::instance::{InstanceError, InstanceGuard};

    const VERSION: &str = env!("CARGO_PKG_VERSION");

    pub fn install_panic_hook() {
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
    }

    fn load_config(path: Option<&Path>) -> Config {
        let (config, error, backup) = Config::load_recovering(path);
        if let Some(error) = error {
            eprintln!("Retype: invalid configuration; using safe defaults: {error}");
            if let Some(backup) = backup {
                eprintln!("retype: the invalid file was moved to {}", backup.display());
            }
        }
        config
    }

    fn save_config(config: &Config, path: Option<&Path>) -> Result<(), Box<dyn Error>> {
        let saved = config.save(path)?;
        println!("saved: {}", saved.display());
        Ok(())
    }

    fn configured_pair(config: &Config) -> Result<LayoutPair, String> {
        let (layouts, _) = retype_config::layouts::load_layouts();
        let find = |id: &str| layouts.iter().find(|layout| layout.id == id).cloned();
        let a = find(&config.layout_a)
            .ok_or_else(|| format!("layout `{}` not found", config.layout_a))?;
        let b = find(&config.layout_b)
            .ok_or_else(|| format!("layout `{}` not found", config.layout_b))?;
        if a.id == b.id {
            return Err(format!(
                "layout-a and layout-b are the same layout (`{}`)",
                a.id
            ));
        }
        if a.key_count() != b.key_count() {
            return Err(format!(
                "layouts `{}` and `{}` have different key counts ({} and {})",
                a.id,
                b.id,
                a.key_count(),
                b.key_count()
            ));
        }
        Ok(LayoutPair::new(a, b))
    }

    fn pair_for_config(config: &Config) -> LayoutPair {
        match configured_pair(config) {
            Ok(pair) => pair,
            Err(error) => {
                eprintln!("retype: {error}; using the built-in en/ru pair");
                retype_core::layout::default_pair()
            }
        }
    }

    fn configure_transliteration(config: &Config) {
        fn load(path: Option<&str>) -> Vec<(String, String)> {
            let Some(path) = path else {
                return Vec::new();
            };
            let text = match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("retype: {path}: {error}");
                    return Vec::new();
                }
            };
            match retype_core::text_tools::parse_translit_table(&text) {
                Ok(table) => table,
                Err(error) => {
                    eprintln!("retype: {path}: {error}");
                    Vec::new()
                }
            }
        }
        retype_core::text_tools::set_user_transliteration(
            load(config.translit_ru.as_deref()),
            load(config.translit_en.as_deref()),
        );
    }

    fn configure_sounds(config: &Config) {
        sound::set_enabled(config.sound);
        for id in retype_config::SoundSettings::EVENTS {
            if let Some(event) = sound::SoundEvent::from_id(id) {
                sound::set_event(event, &config.sounds.get(id));
            }
        }
    }

    fn layout_sound(target_language: &str) -> Option<sound::SoundEvent> {
        match target_language {
            "ru" | "uk" | "be" | "bg" | "sr" | "mk" | "kk" | "ky" | "mn" => {
                Some(sound::SoundEvent::ToRu)
            }
            "en" | "de" | "fr" | "es" | "it" | "pt" | "pl" | "nl" | "tr" | "sv" | "cs" | "ro"
            | "hu" | "fi" | "da" => Some(sound::SoundEvent::ToEn),
            _ => None,
        }
    }

    fn play_feedback(target_language: &str, layout_changed: bool) {
        if !layout_changed {
            sound::play(sound::SoundEvent::Typo);
            return;
        }
        sound::play(sound::SoundEvent::Switch);
        if let Some(event) = layout_sound(target_language) {
            sound::play(event);
        }
    }

    fn sync_menu_state(config: &Config) {
        retype_macos::menu_bar::set_ui_language(config.ui_language.as_str());
        retype_macos::menu_bar::set_auto_switch_state(config.auto_switch);
        retype_macos::menu_bar::set_layout_label(&config.layout_a);
    }

    fn configure_agent(agent: &mut Agent, config: &Config, pair: &LayoutPair) {
        agent.set_pair(pair.clone());
        agent.set_exclusions(ExclusionSet::new(
            config.exclusions.clone(),
            config.hard_exclusions,
        ));
        agent.set_auto_switch(config.auto_switch);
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
        agent.set_snippet_terminators(HashSet::from([' ']));
        agent.set_shift_switch(config.shift_switch);
        agent.set_alt_tap_undo(config.alt_tap_undo);
        agent.set_arrow_undo(config.arrow_undo);
        agent.set_ignore_hotkeys_when_paused(config.ignore_hotkeys_paused);
        agent.set_learn_words(config.learn_words);
        agent.set_early_switch(config.early_switch);
    }

    fn install_agent(config: &Config, exclusions: ExclusionSet, pair: &LayoutPair) -> Agent {
        let detector = retype_config::dictionaries::detector_for_config(config);
        let mut agent =
            Agent::new_with_detector(exclusions, detector).with_auto_switch(config.auto_switch);
        configure_agent(&mut agent, config, pair);
        agent
    }

    /// Actions the macOS shell can perform as global hotkeys.
    const SHELL_HOTKEYS: &[&str] = &[
        "toggle-auto-switch",
        "undo-conversion",
        "convert-last-word",
        "convert-selection",
        "case-selection",
        "transliterate-selection",
        "number-selection",
        "expand-snippet",
        "paste-plain",
        "convert-clipboard",
        "search-selection",
        "open-settings",
        "open-search",
        "clipboard-history",
        "open-diary",
        "save-selection",
    ];

    pub fn diagnose(config_path: Option<&Path>) -> Result<(), Box<dyn Error>> {
        println!("retype-mac {VERSION} (build {})", retype_desktop::BUILD);
        if let Some(path) = config_path
            .map(Path::to_path_buf)
            .or_else(retype_config::default_path)
        {
            println!("config path: {}", path.display());
        }
        println!(
            "autostart: {}",
            if retype_startup::is_enabled() {
                "enabled"
            } else {
                "disabled"
            }
        );
        let config = load_config(config_path);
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
        println!(
            "focused editable: {}",
            match platform.focused_is_editable() {
                Some(true) => "true",
                Some(false) => "false",
                None => "unknown",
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

    enum HotkeyOutcome {
        Continue,
        Quit,
    }

    /// Open a System Settings privacy pane, where possible.
    fn open_privacy_pane(anchor: &str) {
        let _ = std::process::Command::new("open")
            .arg(format!(
                "x-apple.systempreferences:com.apple.preference.security?{anchor}"
            ))
            .spawn();
    }

    fn open_url(url: &str) {
        if let Err(error) = std::process::Command::new("open").arg(url).spawn() {
            eprintln!("retype: cannot open {url}: {error}");
        }
    }

    /// Show a native alert, so permission errors are visible when the app is
    /// started from Finder rather than a terminal.
    fn show_alert(message: &str) {
        let script = "on run argv\ndisplay alert (item 1 of argv) as critical\nend run";
        if let Err(error) = std::process::Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(script)
            .arg("--")
            .arg(message)
            .status()
        {
            eprintln!("retype: {message} ({error})");
        }
    }

    pub fn run(config_path: Option<&Path>) -> Result<(), Box<dyn Error>> {
        // One agent per session: a second copy would install a second tap.
        let instance = match InstanceGuard::acquire() {
            Ok(guard) => guard,
            Err(InstanceError::AlreadyRunning) => {
                eprintln!("retype: another instance is already running");
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        let mut config = load_config(config_path);
        sync_menu_state(&config);
        let exclusions = ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
        let mut pair = pair_for_config(&config);
        configure_transliteration(&config);
        configure_sounds(&config);
        let mut agent = install_agent(&config, exclusions, &pair);
        let mut platform = MacosPlatform::new();
        if !platform.accessibility_trusted() {
            eprintln!(
                "macOS: Accessibility permission lets Retype capture keys and \
                 read the focused control; requesting it and opening System Settings."
            );
            let _ = platform.request_accessibility();
            open_privacy_pane("Privacy_Accessibility");
        }
        if !platform.input_monitoring_granted() {
            eprintln!("macOS: Input Monitoring permission is required to capture keys.");
            let _ = platform.request_input_monitoring();
            open_privacy_pane("Privacy_ListenEvent");
        }
        if !platform.post_event_access() {
            eprintln!("macOS: permission to post keyboard events is required.");
            let _ = platform.request_post_event_access();
        }
        if !platform.accessibility_trusted()
            || !platform.input_monitoring_granted()
            || !platform.post_event_access()
        {
            let message = if config.ui_language.as_str() == "ru" {
                "Retype нужно разрешение в System Settings → Privacy & Security: \
                 Accessibility, Input Monitoring и отправка событий клавиатуры. \
                 Выдайте разрешения и перезапустите Retype."
            } else {
                "Retype needs permission in System Settings → Privacy & Security: \
                 Accessibility, Input Monitoring, and Post Event access. \
                 Grant them and restart Retype."
            };
            eprintln!(
                "Grant Accessibility, Input Monitoring, and event-posting access to \
                 `retype-mac` in System Settings → Privacy & Security, then restart it: \
                 nothing is switched until they are verified."
            );
            show_alert(message);
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "missing macOS input permissions",
            )
            .into());
        }
        // Startup check only; off unless `update-check = true`, no timer.
        retype_update::spawn_auto_check(VERSION, config_path.map(Path::to_path_buf));
        let mut capture = match MacosKeyCapture::start() {
            Ok(capture) => capture,
            Err(error) => {
                show_alert(if config.ui_language.as_str() == "ru" {
                    "Не удалось создать перехват клавиатуры macOS. \
                     Проверьте Accessibility и Input Monitoring и перезапустите Retype."
                } else {
                    "Could not start the macOS keyboard event tap. \
                     Check Accessibility and Input Monitoring, then restart Retype."
                });
                return Err(error.into());
            }
        };
        #[cfg(unix)]
        if let Some(listener) = instance.command_listener() {
            let _ = std::thread::Builder::new()
                .name("retype-mac-ipc".into())
                .spawn(move || {
                    use std::io::{BufRead, BufReader};
                    let _ = listener.set_nonblocking(false);
                    for stream in listener.incoming() {
                        let Ok(mut stream) = stream else {
                            continue;
                        };
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(1)));
                        let mut line = String::new();
                        if BufReader::new(&mut stream).read_line(&mut line).is_ok() {
                            let command = line.trim();
                            if !command.is_empty() {
                                retype_macos::send_action(command);
                            }
                        }
                    }
                });
        }
        for (id, keycode, ctrl, alt, shift, meta) in configured_hotkeys(&config) {
            if let Err(error) = capture.register_hotkey(&id, keycode, ctrl, alt, shift, meta) {
                eprintln!("retype: hotkey `{id}` is unavailable: {error}");
            }
        }
        if config.hotkeys != retype_config::default_hotkeys() {
            let unavailable: Vec<String> = config
                .hotkeys
                .iter()
                .filter_map(|(id, chord)| {
                    let chord = (*chord)?;
                    (!SHELL_HOTKEYS.contains(&id.as_str())).then(|| format!("{id} ({chord})"))
                })
                .collect();
            if !unavailable.is_empty() {
                eprintln!(
                    "retype: hotkeys not supported by the macOS shell yet: {}",
                    unavailable.join(", ")
                );
            }
        }
        if let Ok(active) = platform.active_layout() {
            if let Some(language) = active.language {
                agent.set_active_layout(&language);
                retype_macos::menu_bar::set_layout_label(&language);
            }
        }

        let mut last_context_check = Instant::now() - Duration::from_secs(1);
        let mut editable = true;
        let mut layout_memory = LayoutMemory::default();
        let mut restart_agent = false;
        let mut diary = text_history::load_diary();
        text_history::configure_diary(&mut diary, &config);
        let mut diary_capture = text_history::DiaryCapture::default();
        let mut word_offer: Option<WordOffer> = None;
        let secure_flag = SecureFlag::new();
        // Fail closed until the first foreground check completes.
        secure_flag.set(true);
        let capture_pause = Arc::new(AtomicU64::new(0));
        let history_state = if config.clipboard_history {
            let history = Arc::new(Mutex::new(text_history::load_history(&config)));
            if !config.clipboard_persist {
                text_history::remove_history_file(text_history::history_path());
            }
            text_history::spawn_clipboard_capture(
                Arc::clone(&history),
                secure_flag.clone(),
                Arc::clone(&capture_pause),
                config.clipboard_persist,
            );
            Some(history)
        } else {
            None
        };
        if config.diary && config.diary_clipboard {
            text_history::spawn_clipboard_diary(
                config.clone(),
                secure_flag.clone(),
                Arc::clone(&capture_pause),
            );
        }

        loop {
            let event = match capture.next_input()? {
                InputEvent::Key(event) => event,
                InputEvent::Hotkey(id) => {
                    if id == "clipboard-history" || id == "history-view" {
                        match &history_state {
                            Some(history) => {
                                text_history::open_history_viewer(history, config.clipboard_persist)
                            }
                            None => retype_desktop::open_history_viewer(),
                        }
                        continue;
                    }
                    if id == "reload" || id == "reload-config" {
                        reload_runtime_config(
                            config_path,
                            &mut config,
                            &mut pair,
                            &mut agent,
                            &mut platform,
                            &capture,
                            &mut diary,
                        );
                        continue;
                    }
                    if id == "restart" || id == "restart-agent" {
                        restart_agent = true;
                        break;
                    }
                    let outcome =
                        handle_hotkey(&id, &mut platform, &mut agent, &config, &pair, config_path)?;
                    handle_learning(&mut agent, &config, &mut word_offer);
                    match outcome {
                        HotkeyOutcome::Continue => continue,
                        HotkeyOutcome::Quit => break,
                    }
                }
                InputEvent::IndicatorClicked => continue,
                InputEvent::PointerClick => {
                    agent.on_pointer_click();
                    continue;
                }
            };

            if last_context_check.elapsed() >= Duration::from_millis(250) {
                last_context_check = Instant::now();
                if let Ok(app) = platform.foreground() {
                    agent.set_context(&app);
                    diary_capture
                        .set_context(app.process_name.as_deref(), app.window_title.as_deref());
                    restore_app_layout(
                        &config,
                        &mut layout_memory,
                        app.process_id,
                        &mut platform,
                        &mut agent,
                    );
                }
                let secure_now = platform.is_secure().unwrap_or(true);
                agent.set_secure(secure_now);
                secure_flag.set(secure_now);
                editable = platform.focused_is_editable() != Some(false);
                if !editable {
                    agent.reset();
                }
            }
            if !editable {
                continue;
            }

            if event.pressed && matches!(event.key, Key::Space | Key::Enter | Key::Tab) {
                if let Ok(active) = platform.active_layout() {
                    if let Some(language) = active.language {
                        agent.set_active_layout(&language);
                        retype_macos::menu_bar::set_layout_label(&language);
                    }
                }
            }

            let key = event.key.clone();
            let action = if event.pressed && event.key == Key::Escape && agent.can_undo() {
                agent.on_hotkey("undo-conversion")
            } else if event.pressed
                && is_editing_chord(&event.key, event.ctrl, event.alt, event.meta)
            {
                agent.on_editing_shortcut();
                AgentAction::None
            } else {
                agent.on_key(event)
            };
            match &action {
                AgentAction::Switch {
                    target_language,
                    typed,
                    converted,
                    cursor_from_end,
                    ..
                } => {
                    let outcome = apply(
                        &mut platform,
                        target_language,
                        typed,
                        converted,
                        *cursor_from_end,
                    )?;
                    if outcome != ReplacementOutcome::Replaced {
                        reset_agent_to_actual(&mut platform, &mut agent);
                    }
                }
                AgentAction::SwitchLayout { target_language } => {
                    if let Some(layout) = platform
                        .layouts()?
                        .into_iter()
                        .find(|layout| layout.language.as_deref() == Some(target_language.as_str()))
                    {
                        match platform.set_layout(&layout.id) {
                            Ok(()) => {
                                agent.set_active_layout(target_language);
                                retype_macos::menu_bar::set_layout_label(target_language);
                                if let Some(event) = layout_sound(target_language) {
                                    sound::play(event);
                                }
                            }
                            Err(error) => eprintln!("retype: {error}"),
                        }
                    }
                }
                _ => {}
            }
            secure_flag.set(agent.is_secure());
            if agent.is_secure() {
                diary_capture.reset();
            } else if diary.enabled()
                && (!agent.is_excluded() || config.diary_in_excluded)
                && text_history::feed_diary(&key, &action, &mut diary_capture, &mut diary)
            {
                let _ = text_history::save_diary(&diary);
            }
            handle_learning(&mut agent, &config, &mut word_offer);
        }

        drop(capture);
        drop(instance);
        if restart_agent {
            retype_desktop::spawn_self(&["run"]);
        }
        Ok(())
    }

    fn reload_runtime_config(
        config_path: Option<&Path>,
        config: &mut Config,
        pair: &mut LayoutPair,
        agent: &mut Agent,
        platform: &mut MacosPlatform,
        capture: &MacosKeyCapture,
        diary: &mut retype_core::diary::Diary,
    ) {
        let previous = config.clone();
        let fresh = load_config(config_path);
        *pair = pair_for_config(&fresh);
        configure_transliteration(&fresh);
        configure_sounds(&fresh);
        sync_menu_state(&fresh);
        let exclusions = ExclusionSet::new(fresh.exclusions.clone(), fresh.hard_exclusions);
        let mut fresh_agent = install_agent(&fresh, exclusions, pair);
        if let Some(language) = platform
            .active_layout()
            .ok()
            .and_then(|layout| layout.language)
        {
            fresh_agent.set_active_layout(&language);
            retype_macos::menu_bar::set_layout_label(&language);
        }
        *agent = fresh_agent;
        text_history::configure_diary(diary, &fresh);
        if fresh.hotkeys != previous.hotkeys {
            if let Err(error) = capture.replace_hotkeys(configured_hotkeys(&fresh)) {
                eprintln!("retype: cannot update hotkeys: {error}");
            }
        }
        *config = fresh;
        eprintln!("retype: configuration reloaded");
    }

    fn reset_agent_to_actual(platform: &mut MacosPlatform, agent: &mut Agent) {
        let language = platform
            .active_layout()
            .ok()
            .and_then(|layout| layout.language);
        agent.reset();
        if let Some(language) = language {
            agent.set_active_layout(&language);
            retype_macos::menu_bar::set_layout_label(&language);
        }
    }

    fn restore_app_layout(
        config: &Config,
        memory: &mut LayoutMemory,
        process_id: Option<u32>,
        platform: &mut MacosPlatform,
        agent: &mut Agent,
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
                if let Some(layout) = platform
                    .layouts()
                    .ok()
                    .and_then(|layouts| layouts.into_iter().find(|layout| layout.id == remembered))
                {
                    if let Some(language) = layout.language {
                        agent.set_active_layout(&language);
                        retype_macos::menu_bar::set_layout_label(&language);
                    }
                }
            }
        }
    }

    fn switch_to_next_layout(platform: &mut MacosPlatform, agent: &mut Agent) {
        let Ok(layouts) = platform.layouts() else {
            return;
        };
        if layouts.is_empty() {
            return;
        }
        let active = platform.active_layout().ok();
        let next = active
            .as_ref()
            .and_then(|active| layouts.iter().position(|layout| layout.id == active.id))
            .map(|index| (index + 1) % layouts.len())
            .unwrap_or(0);
        switch_to_layout_id(platform, agent, &layouts[next].id);
    }

    fn switch_to_layout_id(platform: &mut MacosPlatform, agent: &mut Agent, id: &str) {
        let Ok(layouts) = platform.layouts() else {
            return;
        };
        let Some(layout) = layouts.into_iter().find(|layout| layout.id == id) else {
            eprintln!("retype: no layout with id `{id}`");
            return;
        };
        match platform.set_layout(&layout.id) {
            Ok(()) => {
                if let Some(language) = &layout.language {
                    agent.set_active_layout(language);
                    retype_macos::menu_bar::set_layout_label(language);
                    if let Some(event) = layout_sound(language) {
                        sound::play(event);
                    }
                }
            }
            Err(error) => eprintln!("retype: could not switch layout: {error}"),
        }
    }

    fn switch_to_layout(platform: &mut MacosPlatform, agent: &mut Agent, target: &str) {
        if target == "next" {
            switch_to_next_layout(platform, agent);
            return;
        }
        let layouts = platform.layouts().unwrap_or_default();
        let id = layouts
            .iter()
            .find(|layout| layout.id == target)
            .or_else(|| {
                layouts
                    .iter()
                    .find(|layout| layout.language.as_deref() == Some(target))
            })
            .map(|layout| layout.id.clone());
        match id {
            Some(id) => switch_to_layout_id(platform, agent, &id),
            None => eprintln!("retype: unknown layout `{target}`"),
        }
    }

    fn handle_hotkey(
        id: &str,
        platform: &mut MacosPlatform,
        agent: &mut Agent,
        config: &Config,
        pair: &LayoutPair,
        config_path: Option<&Path>,
    ) -> Result<HotkeyOutcome, Box<dyn Error>> {
        // A hotkey modifier must not be mistaken for a bare modifier tap.
        agent.on_hotkey_chord();
        match id {
            "quit" => return Ok(HotkeyOutcome::Quit),
            "open-settings" => {
                retype_desktop::open_settings_window(None);
                return Ok(HotkeyOutcome::Continue);
            }
            "open-search" => {
                retype_desktop::spawn_self(&["search"]);
                return Ok(HotkeyOutcome::Continue);
            }
            "clipboard-history" => {
                retype_desktop::open_history_viewer();
                return Ok(HotkeyOutcome::Continue);
            }
            "open-diary" => {
                retype_desktop::spawn_self(&["diary", "view"]);
                return Ok(HotkeyOutcome::Continue);
            }
            "save-selection" => {
                if platform.is_secure().unwrap_or(true) {
                    eprintln!("retype: not while secure input is active");
                    return Ok(HotkeyOutcome::Continue);
                }
                if platform.focused_is_editable() == Some(false) {
                    eprintln!("retype: the focused element is not editable");
                    return Ok(HotkeyOutcome::Continue);
                }
                if !platform.wait_modifiers_released(Duration::from_millis(1500)) {
                    return Ok(HotkeyOutcome::Continue);
                }
                text_history::pause_capture(2500);
                let Some(text) = platform
                    .selected_text()
                    .filter(|text| !text.trim().is_empty())
                else {
                    eprintln!("retype: no selected text");
                    return Ok(HotkeyOutcome::Continue);
                };
                let mut diary = text_history::load_diary();
                text_history::configure_diary(&mut diary, config);
                let app = platform.foreground().ok();
                let recorded = diary.record(
                    text_history::now_secs(),
                    app.as_ref().and_then(|app| app.process_name.as_deref()),
                    app.as_ref().and_then(|app| app.window_title.as_deref()),
                    &text,
                );
                if recorded {
                    if let Err(error) = text_history::save_diary(&diary) {
                        eprintln!("retype: {error}");
                    }
                } else {
                    eprintln!("retype: not saved to diary");
                }
                return Ok(HotkeyOutcome::Continue);
            }
            "update-check" => {
                retype_update::spawn_manual_check(VERSION, config_path.map(Path::to_path_buf));
                return Ok(HotkeyOutcome::Continue);
            }
            "switch-layout" => {
                switch_to_next_layout(platform, agent);
                return Ok(HotkeyOutcome::Continue);
            }
            other if other.starts_with("switch-layout ") => {
                switch_to_layout(platform, agent, other.trim_start_matches("switch-layout "));
                return Ok(HotkeyOutcome::Continue);
            }
            "search-selection" => {
                let text = search_selection_text(platform);
                let Some(text) = text else {
                    eprintln!("retype: nothing selected or copied to search");
                    return Ok(HotkeyOutcome::Continue);
                };
                let url = config
                    .search_url
                    .replace("{query}", &url_encode(text.trim()));
                open_url(&url);
                return Ok(HotkeyOutcome::Continue);
            }
            "paste-plain" => {
                if platform.is_secure().unwrap_or(true) {
                    eprintln!("retype: not while secure input is active");
                    return Ok(HotkeyOutcome::Continue);
                }
                let text = platform.get_text()?;
                match text {
                    Some(text) if !text.is_empty() => {
                        if platform.wait_modifiers_released(Duration::from_millis(1500)) {
                            if let Err(error) = platform.type_text(&text) {
                                eprintln!("retype: {error}");
                            }
                        }
                    }
                    _ => eprintln!("retype: the clipboard has no text"),
                }
                return Ok(HotkeyOutcome::Continue);
            }
            "convert-clipboard" => {
                let Some(text) = platform.get_text()? else {
                    eprintln!("retype: the clipboard has no text");
                    return Ok(HotkeyOutcome::Continue);
                };
                let from = platform
                    .active_layout()
                    .ok()
                    .and_then(|layout| layout.language);
                match retype_agent::clipboard::transform_with_pair(
                    ClipboardTool::Convert,
                    &text,
                    from.as_deref(),
                    pair,
                ) {
                    Ok(converted) => {
                        platform.set_text(&converted)?;
                        if config.clipboard_result {
                            retype_desktop::show_result_window(&converted);
                        }
                    }
                    Err(error) => eprintln!("retype: {error}"),
                }
                return Ok(HotkeyOutcome::Continue);
            }
            _ => {}
        }

        if let Some(tool) = SelectionTool::from_hotkey(id) {
            if platform.is_secure().unwrap_or(true) {
                eprintln!("retype: selection tools are disabled while secure input is active");
                return Ok(HotkeyOutcome::Continue);
            }
            if platform.focused_is_editable() == Some(false) {
                eprintln!("retype: the focused element is not editable");
                return Ok(HotkeyOutcome::Continue);
            }
            if !platform.wait_modifiers_released(Duration::from_millis(1500)) {
                return Ok(HotkeyOutcome::Continue);
            }
            text_history::pause_capture(2500);
            let selection = platform.selected_text();
            let from = platform
                .active_layout()
                .ok()
                .and_then(|layout| layout.language);
            match selection {
                Some(selection) => match tool.apply_with_pair(&selection, from.as_deref(), pair) {
                    Ok(Some(converted)) => match platform.set_selected_text(&converted) {
                        Ok(()) => sound::play(sound::SoundEvent::Selection),
                        Err(error) => eprintln!("retype: {error}"),
                    },
                    Ok(None) => {}
                    Err(error) => eprintln!("retype: {error}"),
                },
                None => eprintln!("retype: no selected text"),
            }
            return Ok(HotkeyOutcome::Continue);
        }

        if matches!(
            id,
            "undo-conversion" | "convert-last-word" | "expand-snippet"
        ) {
            if platform.is_secure().unwrap_or(true) {
                return Ok(HotkeyOutcome::Continue);
            }
            if !platform.wait_modifiers_released(Duration::from_millis(1500)) {
                return Ok(HotkeyOutcome::Continue);
            }
        }
        if let AgentAction::Switch {
            target_language,
            typed,
            converted,
            cursor_from_end,
            ..
        } = agent.on_hotkey(id)
        {
            let outcome = apply(
                platform,
                &target_language,
                &typed,
                &converted,
                cursor_from_end,
            )?;
            if outcome != ReplacementOutcome::Replaced {
                reset_agent_to_actual(platform, agent);
            }
        } else if id == "toggle-auto-switch" {
            eprintln!(
                "retype: automatic switching {}",
                if agent.auto_switch() { "on" } else { "off" }
            );
        }
        retype_macos::menu_bar::set_auto_switch_state(agent.auto_switch());
        Ok(HotkeyOutcome::Continue)
    }

    fn search_selection_text(platform: &mut MacosPlatform) -> Option<String> {
        if !platform.is_secure().unwrap_or(true)
            && platform.focused_is_editable() != Some(false)
            && platform.wait_modifiers_released(Duration::from_millis(1500))
        {
            text_history::pause_capture(2500);
            if let Some(selection) = platform.selected_text() {
                return Some(selection);
            }
        }
        platform.get_text().ok().flatten()
    }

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
    fn configured_hotkeys(config: &Config) -> Vec<(String, u16, bool, bool, bool, bool)> {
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
    ) -> Result<ReplacementOutcome, Box<dyn Error>> {
        let target_layout = platform
            .layouts()?
            .into_iter()
            .find(|layout| layout.language.as_deref() == Some(target_language))
            .map(|layout| layout.id);
        let Some(target_layout) = target_layout else {
            return Ok(ReplacementOutcome::LayoutSwitchFailed(PlatformError::new(
                format!("no macOS layout for `{target_language}`"),
            )));
        };
        let previous_language = platform
            .active_layout()
            .ok()
            .and_then(|layout| layout.language);
        text_history::pause_capture(2500);
        let request = ReplacementRequest {
            target_layout,
            typed: typed.to_string(),
            converted: converted.to_string(),
            cursor_from_end,
        };
        let mut executor = ReplacementExecutor::new(platform, ReplacementConfig::default());
        let outcome = executor.execute(&request);
        match &outcome {
            ReplacementOutcome::Replaced => {
                let layout_changed = previous_language.as_deref() != Some(target_language);
                play_feedback(target_language, layout_changed);
            }
            ReplacementOutcome::Skipped(reason) => {
                eprintln!("retype: replacement not applied: {reason:?}");
            }
            ReplacementOutcome::PrepareFailed(error)
            | ReplacementOutcome::LayoutReadFailed(error)
            | ReplacementOutcome::LayoutSwitchFailed(error)
            | ReplacementOutcome::DeleteFailed { error, .. }
            | ReplacementOutcome::TypeFailed { error, .. } => {
                eprintln!("retype: replacement failed: {error}");
            }
        }
        Ok(outcome)
    }

    pub fn run_text_command(
        convert: bool,
        args: &[String],
        config_path: Option<&Path>,
    ) -> Result<(), Box<dyn Error>> {
        let config = Config::load(config_path).unwrap_or_default();
        let pair = pair_for_config(&config);
        let expected = format!("{} or {}", config.layout_a, config.layout_b);
        let Some(from) = args.first() else {
            return Err(format!("expected a layout ({expected}) and text").into());
        };
        let text = args[1..].join(" ");
        if text.is_empty() {
            return Err("expected text".into());
        }
        let output = if convert {
            retype_agent::text::convert_with_pair(&pair, from, &text)
        } else {
            let detector = retype_config::dictionaries::detector_for_config(&config);
            retype_agent::text::detect_with(&pair, &detector, from, &text)
        };
        match output {
            Ok(output) => {
                println!("{output}");
                Ok(())
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn run_tool_command(
        kind: &str,
        args: &[String],
        config_path: Option<&Path>,
    ) -> Result<(), Box<dyn Error>> {
        if kind == "translit" {
            configure_transliteration(&Config::load(config_path).unwrap_or_default());
        }
        match retype_agent::text::run_tool(kind, args) {
            Ok(output) => {
                println!("{output}");
                Ok(())
            }
            Err(error) => Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, error).into()),
        }
    }

    pub fn run_config_command(
        args: &[String],
        config_path: Option<&Path>,
    ) -> Result<(), Box<dyn Error>> {
        let mut config = Config::load(config_path)?;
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
                let (Some(key), Some(_)) = (args.get(1), args.get(2)) else {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "config set needs a key and a value",
                    )
                    .into());
                };
                let value = args[2..].join(" ");
                config.set(key, &value)?;
                save_config(&config, config_path)
            }
            Some("export") => {
                let text = config.to_text();
                match args.get(1) {
                    Some(path) => {
                        retype_desktop::cli::write_private(path, &text)?;
                        println!("exported: {path}");
                    }
                    None => print!("{text}"),
                }
                Ok(())
            }
            Some("import") => {
                let Some(file) = args.get(1) else {
                    return Err("config import needs a file".into());
                };
                if !retype_desktop::cli::confirm(args, "Importing replaces the current settings.") {
                    println!("cancelled");
                    return Ok(());
                }
                let imported = Config::parse(&std::fs::read_to_string(file)?)?;
                imported.save(config_path)?;
                println!(
                    "imported into: {}",
                    config_path
                        .map(Path::to_path_buf)
                        .or_else(retype_config::default_path)
                        .map(|path| path.display().to_string())
                        .unwrap_or_else(|| "<default>".into())
                );
                Ok(())
            }
            Some("reset") => {
                if !retype_desktop::cli::confirm(args, "Reset every setting to its default?") {
                    println!("cancelled");
                    return Ok(());
                }
                let saved = Config::default().save(config_path)?;
                println!("reset: {}", saved.display());
                Ok(())
            }
            Some(other) => Err(format!("unknown config command `{other}`").into()),
        }
    }

    pub fn run_rules_command(
        args: &[String],
        config_path: Option<&Path>,
    ) -> Result<(), Box<dyn Error>> {
        let mut config = Config::load(config_path)?;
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
                Ok(())
            }
            Some("add") => {
                let text = args[1..].join(" ");
                if text.is_empty() || !text.contains("=>") {
                    return Err(
                        "expected `rules add <pattern> => deny|convert, exact|prefix|contains, ...`"
                            .into(),
                    );
                }
                config.set("rule", &text)?;
                save_config(&config, config_path)
            }
            Some(command) if matches!(command, "remove" | "enable" | "disable") => {
                let Some(pattern) = args.get(1) else {
                    return Err(format!("`rules {command}` needs a pattern").into());
                };
                let wanted = pattern.to_lowercase();
                let Some(index) = config
                    .rules
                    .iter()
                    .position(|rule| rule.pattern.to_lowercase() == wanted)
                else {
                    return Err(format!("no rule `{pattern}`").into());
                };
                match command {
                    "remove" => {
                        config.rules.remove(index);
                    }
                    "enable" => config.rules[index].enabled = true,
                    "disable" => config.rules[index].enabled = false,
                    _ => unreachable!(),
                }
                save_config(&config, config_path)
            }
            Some(other) => Err(format!("unknown rules command `{other}`").into()),
        }
    }

    pub fn run_snippets_command(
        args: &[String],
        config_path: Option<&Path>,
    ) -> Result<(), Box<dyn Error>> {
        let mut config = Config::load(config_path)?;
        let find = |config: &Config, trigger: &str| {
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
                Ok(())
            }
            Some("add") => {
                let text = args[1..].join(" ");
                let Some((trigger, replacement)) = text.split_once("=>") else {
                    return Err("expected `snippets add <trigger> => <replacement>`".into());
                };
                let (trigger, replacement) = (trigger.trim(), replacement.trim());
                if trigger.is_empty() || replacement.is_empty() {
                    return Err("the snippet trigger and replacement cannot be empty".into());
                }
                if find(&config, trigger).is_some() {
                    return Err(format!("snippet `{trigger}` already exists").into());
                }
                config.snippets.push(retype_config::SnippetEntry {
                    trigger: trigger.to_string(),
                    replacement: replacement.to_string(),
                    enabled: true,
                });
                save_config(&config, config_path)
            }
            Some(command) if matches!(command, "remove" | "enable" | "disable") => {
                let Some(trigger) = args.get(1) else {
                    return Err(format!("`snippets {command}` needs a trigger").into());
                };
                let Some(index) = find(&config, trigger) else {
                    return Err(format!("no snippet `{trigger}`").into());
                };
                match command {
                    "remove" => {
                        config.snippets.remove(index);
                    }
                    "enable" => config.snippets[index].enabled = true,
                    "disable" => config.snippets[index].enabled = false,
                    _ => unreachable!(),
                }
                save_config(&config, config_path)
            }
            Some(other) => Err(format!("unknown snippets command `{other}`").into()),
        }
    }

    pub fn run_clipboard_command(
        args: &[String],
        config_path: Option<&Path>,
    ) -> Result<(), Box<dyn Error>> {
        let tool = match args.first().map(String::as_str) {
            Some("convert") => ClipboardTool::Convert,
            Some("translit") => {
                configure_transliteration(&Config::load(config_path).unwrap_or_default());
                ClipboardTool::Transliterate
            }
            Some("case") => ClipboardTool::Case,
            _ => return Err("clipboard needs convert, translit, or case".into()),
        };
        let config = Config::load(config_path).unwrap_or_default();
        let pair = pair_for_config(&config);
        let mut platform = MacosPlatform::new();
        let Some(text) = platform.get_text()? else {
            return Err("clipboard has no text".into());
        };
        let from = platform
            .active_layout()
            .ok()
            .and_then(|layout| layout.language);
        let converted =
            retype_agent::clipboard::transform_with_pair(tool, &text, from.as_deref(), &pair)?;
        platform.set_text(&converted)?;
        println!("{converted}");
        Ok(())
    }

    pub fn run_sound_command(
        args: &[String],
        config_path: Option<&Path>,
    ) -> Result<(), Box<dyn Error>> {
        use retype_config::SoundSettings;

        let mut config = Config::load(config_path)?;
        let event_known = |event: &str| SoundSettings::EVENTS.contains(&event);
        match args.first().map(String::as_str) {
            Some("list") | None => match args.get(1) {
                Some(event) if event_known(event) => {
                    println!("{}", config.sounds.get(event));
                    Ok(())
                }
                Some(event) => Err(format!("unknown sound event `{event}`").into()),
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
                    Ok(())
                }
            },
            Some("preview") => {
                let value = args[1..].join(" ");
                if value.is_empty() {
                    return Err("`sound preview` needs a value".into());
                }
                sound::preview(&value);
                Ok(())
            }
            Some("set") => {
                let (Some(event), Some(_)) = (args.get(1), args.get(2)) else {
                    return Err("`sound set` needs an event and a value".into());
                };
                if !event_known(event) {
                    return Err(format!("unknown sound event `{event}`").into());
                }
                let value = args[2..].join(" ");
                config.set(&format!("sound-{event}"), &value)?;
                save_config(&config, config_path)
            }
            Some("import") => {
                let (Some(event), Some(file)) = (args.get(1), args.get(2)) else {
                    return Err("`sound import` needs an event and a file".into());
                };
                if !event_known(event) {
                    return Err(format!("unknown sound event `{event}`").into());
                }
                let installed = sound::install_custom(event, std::path::Path::new(file))?;
                config.set(&format!("sound-{event}"), &installed.to_string_lossy())?;
                save_config(&config, config_path)
            }
            Some("reset") => {
                let events: Vec<&str> = match args.get(1) {
                    Some(event) if event_known(event) => vec![event.as_str()],
                    Some(event) => return Err(format!("unknown sound event `{event}`").into()),
                    None => SoundSettings::EVENTS.to_vec(),
                };
                let defaults = SoundSettings::default();
                for event in events {
                    config.set(&format!("sound-{event}"), &defaults.get(event))?;
                }
                save_config(&config, config_path)
            }
            Some(other) => Err(format!("unknown sound action `{other}`").into()),
        }
    }

    pub fn run_search_command(
        args: &[String],
        config_path: Option<&Path>,
    ) -> Result<(), Box<dyn Error>> {
        let config = Config::load(config_path).unwrap_or_default();
        let text = args.join(" ");
        if text.trim().is_empty() {
            if retype_desktop::dialogs::has_display() {
                let code = retype_desktop::viewers::run_search_prompt(config_path);
                return if code == std::process::ExitCode::SUCCESS {
                    Ok(())
                } else {
                    Err("search window failed".into())
                };
            }
            return Err("search needs text".into());
        }
        let url = config
            .search_url
            .replace("{query}", &url_encode(text.trim()));
        open_url(&url);
        Ok(())
    }

    pub fn run_data_command(args: &[String]) -> Result<(), Box<dyn Error>> {
        let paths = retype_desktop::user_data_paths();
        match args.first().map(String::as_str) {
            Some("status") => {
                for path in &paths {
                    println!(
                        "{}: {}",
                        if path.exists() { "present" } else { "absent" },
                        path.display()
                    );
                }
                Ok(())
            }
            Some("delete") | None => {
                use std::io::Write as _;
                print!("Delete all Retype data (settings, history, diary)? [y/N]: ");
                let _ = std::io::stdout().flush();
                let mut line = String::new();
                std::io::stdin().read_line(&mut line)?;
                if matches!(line.trim().to_lowercase().as_str(), "y" | "yes") {
                    if retype_desktop::remove_user_data(&paths) {
                        println!("settings return to defaults on the next start");
                        Ok(())
                    } else {
                        Err("could not remove all user data".into())
                    }
                } else {
                    println!("cancelled");
                    Ok(())
                }
            }
            Some(other) => Err(format!("unknown data action `{other}`").into()),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn url_encoding_matches_the_search_template() {
            assert_eq!(
                url_encode("привет мир"),
                "%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82+%D0%BC%D0%B8%D1%80"
            );
            assert_eq!(url_encode("a-b_c.d~"), "a-b_c.d~");
        }

        #[test]
        fn default_pair_is_configured() {
            let pair = configured_pair(&Config::default()).expect("default pair");
            assert_eq!(pair.a.id, "en");
            assert_eq!(pair.b.id, "ru");
        }

        #[test]
        fn hotkey_mapping_uses_mac_codes_and_fallbacks() {
            let config = Config::parse(
                "hotkey-toggle-auto-switch = ctrl-alt-super-k\n\
                 hotkey-convert-last-word = ctrl-alt-super-pause\n",
            )
            .unwrap();
            let hotkeys = configured_hotkeys(&config);
            assert_eq!(hotkeys.len(), 2);
            let pause = hotkeys
                .iter()
                .find(|(id, ..)| id == "convert-last-word")
                .unwrap();
            assert_eq!(
                pause.1,
                retype_macos::hotkeys::macos_keycode(HotkeyKey::Char('p')).unwrap()
            );
        }
    }
}

#[cfg(target_os = "macos")]
fn main() {
    app::install_panic_hook();
    let raw: Vec<String> = std::env::args().skip(1).collect();
    match raw.first().map(String::as_str) {
        Some("--ui-text") => {
            let code = retype_desktop::viewers::run_ui_text_child(&raw[1..]);
            if code == std::process::ExitCode::SUCCESS {
                return;
            }
            std::process::exit(1);
        }
        Some("--ui-confirm") => {
            if retype_desktop::viewers::run_ui_confirm_child() {
                return;
            }
            std::process::exit(1);
        }
        _ => {}
    }
    let (config_path, args) = match split_global_args(&raw) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("retype-mac: {error}");
            std::process::exit(2);
        }
    };
    retype_desktop::set_config_path(config_path.as_deref());
    let result: Result<(), Box<dyn std::error::Error>> = match args.first().map(String::as_str) {
        None | Some("run") => {
            let config_path = config_path.clone();
            std::thread::Builder::new()
                .name("retype-macos-agent".into())
                .spawn(move || match app::run(config_path.as_deref()) {
                    Ok(()) => std::process::exit(0),
                    Err(error) => {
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
        Some("--diagnose") | Some("diagnose") => app::diagnose(config_path.as_deref()),
        Some("convert") | Some("detect") => {
            let convert = args.first().map(String::as_str) == Some("convert");
            app::run_text_command(convert, &args[1..], config_path.as_deref())
        }
        Some("translit") => app::run_tool_command("translit", &args[1..], config_path.as_deref()),
        Some("case") | Some("number") => {
            let command = args.first().map(String::as_str).unwrap_or_default();
            app::run_tool_command(command, &args[1..], config_path.as_deref())
        }
        Some("config") => app::run_config_command(&args[1..], config_path.as_deref()),
        Some("rules") => app::run_rules_command(&args[1..], config_path.as_deref()),
        Some("snippets") => app::run_snippets_command(&args[1..], config_path.as_deref()),
        Some("clipboard") => app::run_clipboard_command(&args[1..], config_path.as_deref()),
        Some("sound") => app::run_sound_command(&args[1..], config_path.as_deref()),
        Some("search") => app::run_search_command(&args[1..], config_path.as_deref()),
        Some("verify") => finish_exit_code(retype_desktop::cli::run_verify_command(
            config_path.as_deref(),
        )),
        Some("layouts") => finish_exit_code(retype_desktop::cli::run_layouts_command(&args[1..])),
        Some("suggestions") => finish_exit_code(retype_desktop::cli::run_suggestions_command(
            &args[1..],
            config_path.as_deref(),
        )),
        Some("words") => finish_exit_code(retype_desktop::cli::run_words_command(
            &args[1..],
            config_path.as_deref(),
        )),
        Some("reload") => {
            if retype_desktop::send_daemon_command("reload") {
                Ok(())
            } else {
                Err("no running instance to reload".into())
            }
        }
        Some("--quit") | Some("quit") => {
            if retype_desktop::send_daemon_command("quit") {
                Ok(())
            } else {
                Err("no running instance to quit".into())
            }
        }
        Some("restart") => {
            if retype_desktop::send_daemon_command("restart") {
                Ok(())
            } else {
                Err("no running instance to restart".into())
            }
        }
        Some("layout") => {
            let target = args[1..].join(" ");
            if target.is_empty() {
                Err("layout needs `next` or a layout id".into())
            } else if retype_desktop::send_daemon_command(&format!("switch-layout {target}")) {
                Ok(())
            } else {
                Err("no running instance accepted the layout switch".into())
            }
        }
        Some("history") => {
            let code = retype_desktop::text_history::run_history_command(
                &args[1..],
                config_path.as_deref(),
            );
            if code == std::process::ExitCode::SUCCESS {
                Ok(())
            } else {
                std::process::exit(1);
            }
        }
        Some("diary") => {
            let code =
                retype_desktop::text_history::run_diary_command(&args[1..], config_path.as_deref());
            if code == std::process::ExitCode::SUCCESS {
                Ok(())
            } else {
                std::process::exit(1);
            }
        }
        Some("--settings") | Some("settings") => {
            let code = retype_desktop::settings::run_settings_window(
                config_path.as_deref(),
                args.get(1).map(String::as_str),
            );
            if code == std::process::ExitCode::SUCCESS {
                Ok(())
            } else {
                std::process::exit(1);
            }
        }
        Some("data") => app::run_data_command(&args[1..]),
        Some("update") => {
            let code = retype_update::run_update_command(
                &args[1..],
                config_path.as_deref(),
                env!("CARGO_PKG_VERSION"),
            );
            if code == std::process::ExitCode::SUCCESS {
                Ok(())
            } else {
                std::process::exit(1);
            }
        }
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
            println!(
                "retype-mac {} (build {})",
                env!("CARGO_PKG_VERSION"),
                retype_desktop::BUILD
            );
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
fn finish_exit_code(code: std::process::ExitCode) -> Result<(), Box<dyn std::error::Error>> {
    if code == std::process::ExitCode::SUCCESS {
        Ok(())
    } else {
        std::process::exit(1);
    }
}

/// Separate global `--config <path>` / `--config=<path>` from the command.
#[cfg(target_os = "macos")]
fn split_global_args(raw: &[String]) -> Result<(Option<std::path::PathBuf>, Vec<String>), String> {
    let mut config_path = None;
    let mut args = Vec::new();
    let mut index = 0;
    while index < raw.len() {
        let token = raw[index].as_str();
        if token == "--config" {
            index += 1;
            let Some(path) = raw.get(index) else {
                return Err("`--config` needs a path".to_string());
            };
            config_path = Some(std::path::PathBuf::from(path));
        } else if let Some(path) = token.strip_prefix("--config=") {
            if path.is_empty() {
                return Err("`--config` needs a path".to_string());
            }
            config_path = Some(std::path::PathBuf::from(path));
        } else {
            args.push(raw[index].clone());
        }
        index += 1;
    }
    Ok((config_path, args))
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
    retype-mac config list|get <key>|set <key> <value>|export [file]|import <file>
    retype-mac rules list|add|remove|enable|disable ...
    retype-mac snippets list|add|remove|enable|disable ...
    retype-mac clipboard convert|translit|case
    retype-mac history list|clear|copy <n>|pick|view|convert <n>
    retype-mac diary list|search <query>|export <path>|pick|save <n>|view|clear
    retype-mac sound list|preview <value>|set <event> <value>|reset [event]
    retype-mac --settings [section]  open the settings window
    retype-mac --quit               stop the running macOS agent
    retype-mac data status|delete
    retype-mac search <text>
    retype-mac update check|download [dir]|verify <manifest> <file>
    retype-mac update keygen <key-file>|sign <manifest> <key-file>
    retype-mac --autostart-enable   start at login
    retype-mac --autostart-disable  remove the login entry
    retype-mac --autostart-status   print the login entry state
    retype-mac --version
    retype-mac --help
    Global option: --config <path>",
        env!("CARGO_PKG_VERSION")
    )
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("retype-mac is only available on macOS");
}
