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
        ReplacementRequest,
    };
    use retype_platform::{
        AppContextProvider, InputEvent, Key, KeyCapture, LayoutController, SecureInputProvider,
    };
    use retype_windows::{
        WindowsKeyCapture, WindowsPlatform, HOTKEY_MOD_ALT, HOTKEY_MOD_CTRL, HOTKEY_MOD_WIN,
    };

    pub fn run() -> Result<(), Box<dyn Error>> {
        let config = retype_config::Config::load(None).unwrap_or_default();
        let exclusions = ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
        let mut platform = WindowsPlatform::new();
        let hotkeys = vec![
            (
                "toggle-auto-switch".to_string(),
                HOTKEY_MOD_CTRL | HOTKEY_MOD_ALT | HOTKEY_MOD_WIN,
                'K' as u32,
            ),
            (
                "undo-conversion".to_string(),
                HOTKEY_MOD_CTRL | HOTKEY_MOD_ALT | HOTKEY_MOD_WIN,
                'Z' as u32,
            ),
        ];
        let mut capture = WindowsKeyCapture::start_with_hotkeys(hotkeys)?;
        let mut agent = Agent::new(exclusions).with_auto_switch(config.auto_switch);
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
                    if let AgentAction::Switch {
                        target_language,
                        typed,
                        converted,
                    } = agent.on_hotkey(&id)
                    {
                        apply(&mut platform, &target_language, &typed, &converted)?;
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
            }

            if matches!(event.key, Key::Space | Key::Enter | Key::Tab) {
                if let Ok(active) = platform.active_layout() {
                    if let Some(language) = active.language {
                        agent.set_active_layout(&language);
                    }
                }
            }

            if let AgentAction::Switch {
                target_language,
                typed,
                converted,
            } = agent.on_key(event)
            {
                apply(&mut platform, &target_language, &typed, &converted)?;
            }
        }
    }

    fn apply(
        platform: &mut WindowsPlatform,
        target_language: &str,
        typed: &str,
        converted: &str,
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
        };
        let mut executor = ReplacementExecutor::new(platform, ReplacementConfig::default());
        let _ = executor.execute(&request);
        Ok(())
    }
}

#[cfg(windows)]
fn main() {
    if let Err(error) = app::run() {
        eprintln!("retype: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("retype-win is only available on Windows");
}
