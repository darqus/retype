//! Retype desktop agent.
//!
//! Headless first: capture keys, decide with `retype-core`, replace text with
//! `retype-agent`, and suppress the agent's own injected events.

use std::error::Error;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use retype_agent::{
    KeySignature, ReplacementConfig, ReplacementExecutor, ReplacementOutcome, ReplacementRequest,
    SyntheticGuard,
};
use retype_core::prelude::*;
use retype_linux::session::SessionInfo;
use retype_linux::X11Platform;
use retype_platform::{Key, LayoutController};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("run") => match run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("retype: {error}");
                ExitCode::FAILURE
            }
        },
        Some("--diagnose") | Some("diagnose") => diagnose(),
        Some("--version") | Some("version") => {
            println!("retype {VERSION}");
            ExitCode::SUCCESS
        }
        Some("--help") | Some("help") | Some("-h") => {
            print_help();
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("retype: unknown argument `{other}`\n");
            print_help();
            ExitCode::FAILURE
        }
    }
}

fn print_help() {
    println!(
        "retype {VERSION}

USAGE:
    retype [run]       start the desktop agent
    retype --diagnose  print the session, layouts, and backend capabilities
    retype --version   print the version
    retype --help      print this help"
    );
}

fn diagnose() -> ExitCode {
    let session = SessionInfo::detect();
    println!("retype {VERSION}");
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
                match platform.active_layout() {
                    Ok(layout) => println!("active layout: {} ({})", layout.name, layout.id),
                    Err(error) => println!("active layout: error: {error}"),
                }
            }
            Err(error) => println!("x11 backend: unavailable: {error}"),
        }
    } else {
        println!("x11 backend: no display");
    }
    ExitCode::SUCCESS
}

fn run() -> Result<(), Box<dyn Error>> {
    let session = SessionInfo::detect();
    eprintln!("retype {VERSION}: {}", session.summary());
    if !session.has_x11() {
        return Err("no X11 display available".into());
    }
    if !session.supports_global_input() {
        eprintln!("warning: Wayland session; only X11 clients can be handled through XWayland");
    }

    let mut platform = X11Platform::connect()?;
    platform.select_raw_keys()?;

    let mut engine = Engine::default_ru_en();
    if let Some(language) = language_for_group(&platform, platform.active_group()?) {
        engine.set_active_layout(language);
    }
    let mut guard = SyntheticGuard::new(Duration::from_millis(500));
    eprintln!("ready; press Ctrl+C to stop");

    loop {
        let raw = platform.wait_raw_key()?;
        if guard.should_drop(
            KeySignature::new(raw.keycode as u32, raw.pressed),
            Instant::now(),
        ) {
            continue;
        }

        let event = platform.translate(raw);
        if !event.pressed {
            continue;
        }
        if event.ctrl || event.alt || event.meta {
            engine.reset();
            continue;
        }

        let action = match event.key {
            Key::Char(c) => engine.on_char(c),
            Key::Backspace => {
                engine.on_backspace();
                EngineAction::None
            }
            Key::Space => {
                sync_layout(&mut platform, &mut engine);
                engine.on_char(' ')
            }
            Key::Enter => {
                sync_layout(&mut platform, &mut engine);
                engine.on_char('\n')
            }
            Key::Tab => {
                sync_layout(&mut platform, &mut engine);
                engine.on_char('\t')
            }
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Escape => {
                engine.reset();
                EngineAction::None
            }
            _ => EngineAction::None,
        };

        if let EngineAction::Switch {
            target_layout,
            typed,
            converted,
        } = action
        {
            apply_switch(&mut platform, &mut guard, target_layout, typed, converted);
        }
    }
}

fn sync_layout(platform: &mut X11Platform, engine: &mut Engine) {
    if let Ok(group) = platform.refresh_group() {
        if let Some(language) = language_for_group(platform, group) {
            engine.update_active_layout(language);
        }
    }
}

fn language_for_group(platform: &X11Platform, group: usize) -> Option<String> {
    platform.layouts().ok()?.get(group)?.language.clone()
}

fn group_for_language(platform: &X11Platform, language: &str) -> Option<String> {
    platform
        .layouts()
        .ok()?
        .into_iter()
        .find(|layout| layout.language.as_deref() == Some(language))
        .map(|layout| layout.id)
}

fn apply_switch(
    platform: &mut X11Platform,
    guard: &mut SyntheticGuard,
    target_language: String,
    typed: String,
    converted: String,
) {
    let Some(target_layout) = group_for_language(platform, &target_language) else {
        eprintln!("retype: no X11 layout for language `{target_language}`");
        return;
    };
    let request = ReplacementRequest {
        target_layout,
        typed,
        converted,
    };
    let outcome = {
        let mut executor = ReplacementExecutor::new(platform, ReplacementConfig::default());
        executor.execute(&request)
    };
    if outcome != ReplacementOutcome::Replaced {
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
