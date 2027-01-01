//! Windows agent shell.
//!
//! This is intentionally thin: capture and OS primitives come from
//! `retype-windows`, and every decision comes from the shared `retype-agent`.

#[cfg(windows)]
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
    use retype_platform::{
        AppContextProvider, Clipboard as _, HotkeyChord, InputEvent, Key, LayoutController,
        PlatformError, SecureInputProvider, TextInjector,
    };
    use retype_sound as sound;
    use retype_startup::instance::{InstanceError, InstanceGuard};
    use retype_windows::{
        open_url, restart_elevated, set_auto_switch_state, set_layout_label, set_ui_language,
        WindowsKeyCapture, WindowsPlatform, HOTKEY_MOD_ALT, HOTKEY_MOD_CTRL, HOTKEY_MOD_SHIFT,
        HOTKEY_MOD_WIN,
    };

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

    /// Load the config, falling back to safe defaults on invalid content.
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

    pub fn configure_transliteration(config: &Config) {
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

    /// Actions the Windows shell can perform as global hotkeys.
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
        println!("retype-win {VERSION} (build {})", retype_desktop::BUILD);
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
        println!("current elevated: {}", platform.current_is_elevated());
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

    enum HotkeyOutcome {
        Continue,
        Quit,
        RestartElevated,
    }

    pub fn run(config_path: Option<&Path>, elevated: bool) -> Result<(), Box<dyn Error>> {
        // One agent per session: a second copy would install a second hook.
        // A freshly elevated restart may start before the old instance exits,
        // so it waits briefly for the mutex to be released.
        let instance = {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                match InstanceGuard::acquire() {
                    Ok(guard) => break guard,
                    Err(InstanceError::AlreadyRunning) if elevated && Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Err(InstanceError::AlreadyRunning) => {
                        eprintln!("retype: another instance is already running");
                        return Ok(());
                    }
                    Err(error) => return Err(error.into()),
                }
            }
        };
        let mut config = load_config(config_path);
        let exclusions = ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
        let mut pair = pair_for_config(&config);
        configure_transliteration(&config);
        configure_sounds(&config);
        let mut agent = install_agent(&config, exclusions, &pair);
        let mut platform = WindowsPlatform::new();
        let mut capture = WindowsKeyCapture::start_with_hotkeys(configured_hotkeys(&config))?;
        let mut registered_chords: Vec<HotkeyChord> = capture
            .registered_hotkeys()
            .iter()
            .filter_map(|id| hotkey_chord(&config, id))
            .collect();
        set_auto_switch_state(config.auto_switch);
        set_ui_language(config.ui_language.as_str());
        // Seed the tray icon with the configured layout, then refine it with
        // the real OS layout before the icon is created.
        set_layout_label(&config.layout_a);
        if let Ok(active) = platform.active_layout() {
            if let Some(language) = active.language {
                agent.set_active_layout(&language);
                set_layout_label(&language);
            }
        }
        if let Err(error) = retype_windows::start_tray() {
            eprintln!("retype: tray unavailable: {error}");
        }
        // Startup check only; off unless `update-check = true`, no timer.
        retype_update::spawn_auto_check(VERSION, config_path.map(Path::to_path_buf));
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
                    "retype: hotkeys not supported by the Windows shell yet: {}",
                    unavailable.join(", ")
                );
            }
        }
        let mut last_window = platform.foreground_window_id();
        let mut warned_elevated = false;
        let mut pause_held = false;
        let mut layout_memory = LayoutMemory::default();
        let mut restart_agent = false;
        let mut diary = text_history::load_diary();
        text_history::configure_diary(&mut diary, &config);
        let mut diary_capture = text_history::DiaryCapture::default();
        let mut word_offer: Option<WordOffer> = None;
        let secure_flag = SecureFlag::new();
        // Check the foreground context before starting background capture so
        // the clipboard history and diary know the real secure-input state
        // immediately instead of staying paused until the first key press.
        let (mut editable, mut elevated) = refresh_context(
            &mut platform,
            &mut agent,
            &config,
            &mut layout_memory,
            &mut diary_capture,
            &secure_flag,
            &mut warned_elevated,
        );
        let mut last_context_check = Instant::now();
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
            // Wait for input, but wake up regularly so the foreground context,
            // secure-input state, and clipboard capture stay current while
            // the user is idle or only using the mouse.
            let Some(input) = capture.next_event_timeout(Duration::from_millis(100))? else {
                if last_context_check.elapsed() >= Duration::from_millis(250) {
                    last_context_check = Instant::now();
                    (editable, elevated) = refresh_context(
                        &mut platform,
                        &mut agent,
                        &config,
                        &mut layout_memory,
                        &mut diary_capture,
                        &secure_flag,
                        &mut warned_elevated,
                    );
                }
                continue;
            };
            let event = match input {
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
                            &mut config,
                            &mut pair,
                            &mut agent,
                            &mut platform,
                            &mut capture,
                            &mut registered_chords,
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
                        HotkeyOutcome::RestartElevated => match restart_elevated(config_path) {
                            Ok(()) => break,
                            Err(error) => {
                                eprintln!("retype: {error}");
                                continue;
                            }
                        },
                    }
                }
                InputEvent::IndicatorClicked => continue,
                InputEvent::PointerClick => {
                    agent.on_pointer_click();
                    continue;
                }
            };

            let own_hotkey = registered_chords.iter().any(|chord| {
                chord.matches(&event.key, event.ctrl, event.alt, event.shift, event.meta)
            });
            if own_hotkey {
                if event.pressed {
                    agent.on_hotkey_chord();
                }
                continue;
            }

            // Update foreground context promptly on a window change and at
            // least every 250 ms for title changes and secure/editable state.
            let current_window = if event.pressed {
                platform.foreground_window_id()
            } else {
                None
            };
            let window_changed = event.pressed && current_window != last_window;
            if event.pressed {
                last_window = current_window;
            }
            if window_changed || last_context_check.elapsed() >= Duration::from_millis(250) {
                last_context_check = Instant::now();
                (editable, elevated) = refresh_context(
                    &mut platform,
                    &mut agent,
                    &config,
                    &mut layout_memory,
                    &mut diary_capture,
                    &secure_flag,
                    &mut warned_elevated,
                );
            }

            // An unbound Pause switches to the next layout, like the original
            // layout key. Configured Pause chords were handled above.
            if event.key == Key::Pause {
                if !event.pressed {
                    pause_held = false;
                } else if event.pressed
                    && !event.ctrl
                    && !event.alt
                    && !event.shift
                    && !event.meta
                    && !pause_held
                {
                    pause_held = true;
                    switch_to_next_layout(&mut platform, &mut agent);
                }
                continue;
            }

            if !editable || elevated {
                // Never inject into a read-only or higher-integrity window.
                continue;
            }

            // Keep the agent's active layout in sync with the OS on every key
            // press: the user may switch the layout manually, and early
            // switching needs the exact layout before the word ends.
            if event.pressed {
                if let Ok(active) = platform.active_layout() {
                    if let Some(language) = active.language {
                        agent.set_active_layout(&language);
                        set_layout_label(&language);
                    }
                }
            }

            let key = event.key.clone();
            let action = if event.pressed && event.key == Key::Escape && agent.can_undo() {
                agent.on_hotkey("undo-conversion")
            } else if event.pressed
                && is_editing_chord(&event.key, event.ctrl, event.alt, event.meta)
                && !own_hotkey
            {
                agent.on_editing_shortcut();
                AgentAction::None
            } else {
                agent.on_key(event)
            };
            if std::env::var_os("RETYPE_DEBUG").is_some() {
                match &action {
                    AgentAction::Switch {
                        target_language, ..
                    } => {
                        eprintln!("retype: action switch target={target_language}");
                    }
                    AgentAction::SwitchLayout { target_language } => {
                        eprintln!("retype: action switch-layout target={target_language}");
                    }
                    AgentAction::None => {}
                }
            }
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
                    } else {
                        set_layout_label(target_language);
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
                                set_layout_label(target_language);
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
        config: &mut Config,
        pair: &mut LayoutPair,
        agent: &mut Agent,
        platform: &mut WindowsPlatform,
        capture: &mut WindowsKeyCapture,
        registered_chords: &mut Vec<HotkeyChord>,
        diary: &mut retype_core::diary::Diary,
    ) {
        let previous = config.clone();
        let saved_path = retype_desktop::saved_config_path();
        let fresh = load_config(saved_path.as_deref());
        *pair = pair_for_config(&fresh);
        configure_transliteration(&fresh);
        configure_sounds(&fresh);
        let exclusions = ExclusionSet::new(fresh.exclusions.clone(), fresh.hard_exclusions);
        let mut fresh_agent = install_agent(&fresh, exclusions, pair);
        if let Some(language) = platform
            .active_layout()
            .ok()
            .and_then(|layout| layout.language)
        {
            fresh_agent.set_active_layout(&language);
            set_layout_label(&language);
        }
        *agent = fresh_agent;
        text_history::configure_diary(diary, &fresh);
        if fresh.hotkeys != previous.hotkeys {
            let requests = configured_hotkeys(&fresh);
            if let Err(error) = capture.replace_hotkeys(requests) {
                eprintln!("retype: cannot update hotkeys: {error}");
            }
            *registered_chords = capture
                .registered_hotkeys()
                .iter()
                .filter_map(|id| hotkey_chord(&fresh, id))
                .collect();
        }
        *config = fresh;
        set_auto_switch_state(config.auto_switch);
        set_ui_language(config.ui_language.as_str());
        eprintln!("retype: configuration reloaded");
    }

    /// Refresh foreground application, layout, secure-input, editable, and
    /// elevation state; returns `(editable, elevated)`.
    #[allow(clippy::too_many_arguments)]
    fn refresh_context(
        platform: &mut WindowsPlatform,
        agent: &mut Agent,
        config: &Config,
        layout_memory: &mut LayoutMemory,
        diary_capture: &mut text_history::DiaryCapture,
        secure_flag: &SecureFlag,
        warned_elevated: &mut bool,
    ) -> (bool, bool) {
        if let Ok(app) = platform.foreground() {
            agent.set_context(&app);
            diary_capture.set_context(app.process_name.as_deref(), app.window_title.as_deref());
            restore_app_layout(config, layout_memory, app.process_id, platform, agent);
        }
        if let Ok(active) = platform.active_layout() {
            if let Some(language) = active.language {
                agent.set_active_layout(&language);
                set_layout_label(&language);
            }
        }
        // Fail closed when secure-input state cannot be read.
        let secure_now = platform.is_secure().unwrap_or(true);
        agent.set_secure(secure_now);
        secure_flag.set(secure_now);
        let editable = platform.focused_is_editable().unwrap_or(true);
        if !editable {
            agent.reset();
        }
        // A higher integrity level blocks both capture and injection.
        let elevated =
            platform.foreground_is_elevated().unwrap_or(true) && !platform.current_is_elevated();
        if elevated && !*warned_elevated {
            eprintln!(
                "retype: the foreground application is elevated; \
                 run retype-win as administrator to handle it"
            );
            *warned_elevated = true;
        } else if !elevated {
            *warned_elevated = false;
        }
        (editable, elevated)
    }

    fn reset_agent_to_actual(platform: &mut WindowsPlatform, agent: &mut Agent) {
        let language = platform
            .active_layout()
            .ok()
            .and_then(|layout| layout.language);
        agent.reset();
        if let Some(language) = language {
            agent.set_active_layout(&language);
            set_layout_label(&language);
        }
    }

    fn hotkey_chord(config: &Config, id: &str) -> Option<HotkeyChord> {
        config
            .hotkeys
            .iter()
            .find(|(action, _)| action == id)
            .and_then(|(_, chord)| *chord)
    }

    fn restore_app_layout(
        config: &Config,
        memory: &mut LayoutMemory,
        process_id: Option<u32>,
        platform: &mut WindowsPlatform,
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
                        set_layout_label(&language);
                    }
                }
            }
        }
    }

    fn switch_to_next_layout(platform: &mut WindowsPlatform, agent: &mut Agent) {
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

    fn switch_to_layout_id(platform: &mut WindowsPlatform, agent: &mut Agent, id: &str) {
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
                    set_layout_label(language);
                    if let Some(event) = layout_sound(language) {
                        sound::play(event);
                    }
                }
            }
            Err(error) => eprintln!("retype: could not switch layout: {error}"),
        }
    }

    fn switch_to_layout(platform: &mut WindowsPlatform, agent: &mut Agent, target: &str) {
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
        platform: &mut WindowsPlatform,
        agent: &mut Agent,
        config: &Config,
        pair: &LayoutPair,
        config_path: Option<&Path>,
    ) -> Result<HotkeyOutcome, Box<dyn Error>> {
        match id {
            "quit" => return Ok(HotkeyOutcome::Quit),
            "restart-elevated" => return Ok(HotkeyOutcome::RestartElevated),
            "save-selection" => {
                if platform.is_secure().unwrap_or(true) {
                    eprintln!("retype: not while secure input is active");
                    return Ok(HotkeyOutcome::Continue);
                }
                if !platform.wait_modifiers_released(Duration::from_millis(1500)) {
                    return Ok(HotkeyOutcome::Continue);
                }
                text_history::pause_capture(2500);
                let selection = platform.copy_selection();
                let Some(text) = selection.filter(|text| !text.trim().is_empty()) else {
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
            "input-unavailable" => {
                // The hook supervisor gave up: stop guessing but keep the tray
                // and manual actions available.
                agent.set_auto_switch(false);
                set_auto_switch_state(false);
                eprintln!("retype: automatic switching is off");
                return Ok(HotkeyOutcome::Continue);
            }
            "update-check" => {
                // Explicit tray click: the check runs off the input thread and
                // only downloads after a user confirmation.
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
                if let Err(error) = open_url(&url) {
                    eprintln!("retype: {error}");
                }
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
            if !platform.focused_is_editable().unwrap_or(true) {
                return Ok(HotkeyOutcome::Continue);
            }
            if platform.foreground_is_elevated().unwrap_or(true) && !platform.current_is_elevated()
            {
                eprintln!("retype: the foreground application is elevated");
                return Ok(HotkeyOutcome::Continue);
            }
            if !platform.wait_modifiers_released(Duration::from_millis(1500)) {
                return Ok(HotkeyOutcome::Continue);
            }
            text_history::pause_capture(2500);
            let selection = platform.copy_selection();
            let from = platform
                .active_layout()
                .ok()
                .and_then(|layout| layout.language);
            match selection {
                Some(selection) => match tool.apply_with_pair(&selection, from.as_deref(), pair) {
                    Ok(Some(converted)) => {
                        // Typing over the selection replaces it.
                        match platform.type_text(&converted) {
                            Ok(()) => sound::play(sound::SoundEvent::Selection),
                            Err(error) => eprintln!("retype: {error}"),
                        }
                    }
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
        if id == "toggle-auto-switch" {
            set_auto_switch_state(agent.auto_switch());
        }
        Ok(HotkeyOutcome::Continue)
    }

    fn search_selection_text(platform: &mut WindowsPlatform) -> Option<String> {
        if !platform.is_secure().unwrap_or(true)
            && platform.focused_is_editable().unwrap_or(true)
            && platform.wait_modifiers_released(Duration::from_millis(1500))
        {
            text_history::pause_capture(2500);
            if let Some(selection) = platform.copy_selection() {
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

    /// Register the configured hotkeys this shell supports.
    ///
    /// A chord whose key has no Windows virtual key is reported and skipped
    /// instead of failing silently; a duplicate keeps the first action.
    fn configured_hotkeys(config: &Config) -> Vec<(String, u32, u32)> {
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
    ) -> Result<ReplacementOutcome, Box<dyn Error>> {
        let target_layout = platform
            .layouts()?
            .into_iter()
            .find(|layout| layout.language.as_deref() == Some(target_language))
            .map(|layout| layout.id);
        let Some(target_layout) = target_layout else {
            return Ok(ReplacementOutcome::LayoutSwitchFailed(PlatformError::new(
                format!("no Windows layout for `{target_language}`"),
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
        let mut platform = WindowsPlatform::new();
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
                let installed = sound::install_custom(event, Path::new(file))?;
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
        open_url(&url)?;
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
        use retype_platform::HotkeyKey;

        #[test]
        fn url_encoding_matches_the_search_template() {
            assert_eq!(
                url_encode("привет мир"),
                "%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82+%D0%BC%D0%B8%D1%80"
            );
            assert_eq!(url_encode("a-b_c.d~"), "a-b_c.d~");
        }

        #[test]
        fn hotkey_modifiers_cover_all_four_bits() {
            let chord = HotkeyChord::new(HotkeyKey::Char('k'), true, true, true, true);
            assert_eq!(
                hotkey_modifiers(&chord),
                HOTKEY_MOD_CTRL | HOTKEY_MOD_ALT | HOTKEY_MOD_SHIFT | HOTKEY_MOD_WIN
            );
            let plain = HotkeyChord::new(HotkeyKey::Pause, false, false, false, false);
            assert_eq!(hotkey_modifiers(&plain), 0);
        }

        #[test]
        fn default_pair_is_configured() {
            let pair = configured_pair(&Config::default()).expect("default pair");
            assert_eq!(pair.a.id, "en");
            assert_eq!(pair.b.id, "ru");
        }

        #[test]
        fn configured_hotkeys_reject_collisions() {
            let config = Config::parse(
                "hotkey-toggle-auto-switch = ctrl-alt-super-k\n\
                 hotkey-undo-conversion = ctrl-alt-super-k\n\
                 hotkey-open-search = ctrl-alt-super-o\n",
            )
            .unwrap();
            let hotkeys = configured_hotkeys(&config);
            assert_eq!(hotkeys.len(), 2);
            assert_eq!(hotkeys[0].0, "toggle-auto-switch");
            assert_eq!(hotkeys[1].0, "open-search");
        }
    }
}

#[cfg(windows)]
fn main() {
    app::install_panic_hook();
    retype_windows::initialize_com();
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
    let (config_path, args, elevated) = match split_global_args(&raw) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("retype-win: {error}");
            std::process::exit(2);
        }
    };
    retype_desktop::set_config_path(config_path.as_deref());
    if matches!(args.first().map(String::as_str), None | Some("run")) {
        // Started from a shortcut, Start Menu, or autostart there is no
        // terminal to keep; detach from the console Windows created for us so
        // its window (including a Windows Terminal tab) closes.
        retype_windows::hide_owned_console();
    }
    let result: Result<(), Box<dyn std::error::Error>> = match args.first().map(String::as_str) {
        None | Some("run") => app::run(config_path.as_deref(), elevated),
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
        Some("history") => finish_exit_code(retype_desktop::text_history::run_history_command(
            &args[1..],
            config_path.as_deref(),
        )),
        Some("diary") => finish_exit_code(retype_desktop::text_history::run_diary_command(
            &args[1..],
            config_path.as_deref(),
        )),
        Some("--settings") | Some("settings") => {
            finish_exit_code(retype_desktop::settings::run_settings_window(
                config_path.as_deref(),
                args.get(1).map(String::as_str),
            ))
        }
        Some("data") => app::run_data_command(&args[1..]),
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
                "retype-win {} (build {})",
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
fn finish_exit_code(code: std::process::ExitCode) -> Result<(), Box<dyn std::error::Error>> {
    if code == std::process::ExitCode::SUCCESS {
        Ok(())
    } else {
        std::process::exit(1);
    }
}

/// Separate global `--config <path>` / `--config=<path>` from the command.
#[cfg(windows)]
fn split_global_args(
    raw: &[String],
) -> Result<(Option<std::path::PathBuf>, Vec<String>, bool), String> {
    let mut config_path = None;
    let mut elevated = false;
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
        } else if token == "--elevated" {
            elevated = true;
        } else {
            args.push(raw[index].clone());
        }
        index += 1;
    }
    Ok((config_path, args, elevated))
}

#[cfg(all(test, windows))]
mod cli_tests {
    use super::split_global_args;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parses_global_options_in_any_position() {
        let (config, rest, elevated) = split_global_args(&args(&[
            "--config",
            "C:\\temp\\config.conf",
            "convert",
            "en",
            "ghbdtn",
        ]))
        .unwrap();
        assert_eq!(config.unwrap().to_str(), Some("C:\\temp\\config.conf"));
        assert_eq!(rest, ["convert", "en", "ghbdtn"]);
        assert!(!elevated);

        let (config, rest, elevated) =
            split_global_args(&args(&["--elevated", "run", "--config=C:\\x.conf"])).unwrap();
        assert_eq!(config.unwrap().to_str(), Some("C:\\x.conf"));
        assert_eq!(rest, ["run"]);
        assert!(elevated);
        assert!(split_global_args(&args(&["--config"])).is_err());
        assert!(split_global_args(&args(&["--config="])).is_err());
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
    retype-win config list|get <key>|set <key> <value>|export [file]|import <file>
    retype-win rules list|add|remove|enable|disable ...
    retype-win snippets list|add|remove|enable|disable ...
    retype-win clipboard convert|translit|case
    retype-win history list|clear|copy <n>|pick|view|convert <n>
    retype-win diary list|search <query>|export <path>|pick|save <n>|view|clear
    retype-win sound list|preview <value>|set <event> <value>|reset [event]
    retype-win --settings [section]  open the settings window
    retype-win --quit               stop the running Windows agent
    retype-win data status|delete
    retype-win search <text>
    retype-win update check|download [dir]|verify <manifest> <file>
    retype-win update keygen <key-file>|sign <manifest> <key-file>
    retype-win --autostart-enable   start at login
    retype-win --autostart-disable  remove the login entry
    retype-win --autostart-status   print the login entry state
    retype-win --version
    retype-win --help
    Global option: --config <path>

Typed text is never logged. The Windows agent is designed to run as the logged-in user;
use \"Restart as administrator\" in the tray for elevated applications.",
        env!("CARGO_PKG_VERSION")
    );
}

#[cfg(not(windows))]
fn main() {
    eprintln!("retype-win is only available on Windows");
}
