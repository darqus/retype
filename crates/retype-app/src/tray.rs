//! StatusNotifierItem tray for Linux desktops.
//!
//! The tray shares only a small atomic state with the daemon. Menu actions that
//! would need the X11 connection (layout switching) are intentionally left to
//! the floating indicator.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ksni::blocking::TrayMethods;

#[derive(Debug)]
struct RetypeTray {
    auto_switch: Arc<AtomicBool>,
    layout: Arc<Mutex<String>>,
}

impl RetypeTray {
    fn toggle(&self) {
        let next = !self.auto_switch.load(Ordering::Relaxed);
        self.auto_switch.store(next, Ordering::Relaxed);
    }
}

impl ksni::Tray for RetypeTray {
    fn id(&self) -> String {
        "retype".into()
    }

    fn title(&self) -> String {
        "Retype".into()
    }

    fn icon_name(&self) -> String {
        "input-keyboard".into()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.toggle();
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};
        let layout = self
            .layout
            .lock()
            .map(|layout| layout.clone())
            .unwrap_or_else(|_| "?".into());
        vec![
            StandardItem {
                label: format!("Layout: {layout}"),
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: "Auto-switch".into(),
                checked: self.auto_switch.load(Ordering::Relaxed),
                activate: Box::new(|tray: &mut Self| tray.toggle()),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit Retype".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|_| std::process::exit(0)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Spawn the tray service. The handle is kept for the process lifetime.
///
/// `layout` is read whenever the menu is opened, so callers can update it
/// without talking to the tray thread.
pub fn spawn(auto_switch: Arc<AtomicBool>, layout: Arc<Mutex<String>>) -> Result<(), String> {
    let tray = RetypeTray {
        auto_switch,
        layout,
    };
    let handle = tray.spawn().map_err(|error| error.to_string())?;
    std::mem::forget(handle);
    Ok(())
}
