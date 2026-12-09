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
        ReplacementRequest,
    };
    use retype_macos::{MacosKeyCapture, MacosPlatform};
    use retype_platform::{
        AppContextProvider, InputEvent, Key, KeyCapture, LayoutController, SecureInputProvider,
    };

    pub fn run() -> Result<(), Box<dyn Error>> {
        let config = retype_config::Config::load(None).unwrap_or_default();
        let exclusions = ExclusionSet::new(config.exclusions.clone(), config.hard_exclusions);
        let mut platform = MacosPlatform::new();
        if !platform.accessibility_trusted() {
            eprintln!("macOS: Accessibility permission is required to capture keys.");
        }
        if !platform.input_monitoring_granted() {
            eprintln!("macOS: Input Monitoring permission is required to capture keys.");
            let _ = platform.request_input_monitoring();
        }
        if !platform.accessibility_trusted() || !platform.input_monitoring_granted() {
            eprintln!(
                "Open System Settings → Privacy & Security, add `retype-mac` to \
                 Accessibility and Input Monitoring, then restart."
            );
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "missing macOS input permissions",
            )
            .into());
        }
        let mut capture = MacosKeyCapture::start()?;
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
                InputEvent::Hotkey(_) | InputEvent::IndicatorClicked => continue,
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
        platform: &mut MacosPlatform,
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

#[cfg(target_os = "macos")]
fn main() {
    if let Err(error) = app::run() {
        eprintln!("retype: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("retype-mac is only available on macOS");
}
