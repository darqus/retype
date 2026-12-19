//! Small graphical dialogs drawn with zenity.
//!
//! The settings window has its own egui UI; these helpers remain for the
//! history, diary, and search viewers that run as short-lived dialogs.

use std::process::{Command, Stdio};

/// Whether a graphical display is available for the dialogs.
///
/// Without one, GTK can hang instead of failing, so every dialog checks
/// first and behaves as cancelled.
pub(crate) fn has_display() -> bool {
    std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some()
}

pub(crate) fn zenity_output(args: &[&str]) -> Option<String> {
    if !has_display() {
        return None;
    }
    let output = Command::new("zenity")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub(crate) fn zenity_args(args: &[String]) -> Option<String> {
    let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
    zenity_output(&borrowed)
}

pub(crate) fn zenity_radio(text: &str, items: &[(String, bool)]) -> Option<String> {
    let mut args = vec![
        "--list".to_string(),
        "--radiolist".to_string(),
        "--title=Retype Settings".to_string(),
        format!("--text={text}"),
        "--print-column=2".to_string(),
        "--column=Selected".to_string(),
        "--column=Item".to_string(),
    ];
    for (item, selected) in items {
        args.push(if *selected { "TRUE" } else { "FALSE" }.to_string());
        args.push(item.clone());
    }
    zenity_args(&args)
}

pub(crate) fn zenity_entry(text: &str, value: &str) -> Option<String> {
    zenity_args(&[
        "--entry".to_string(),
        "--title=Retype Settings".to_string(),
        format!("--text={text}"),
        format!("--entry-text={value}"),
    ])
}

pub(crate) fn zenity_info(text: &str) {
    if !has_display() {
        eprintln!("retype: {text}");
        return;
    }
    let _ = Command::new("zenity")
        .args([
            "--info",
            "--title=Retype Settings",
            &format!("--text={text}"),
        ])
        .status();
}

pub(crate) fn zenity_confirm(text: &str) -> bool {
    if !has_display() {
        return false;
    }
    Command::new("zenity")
        .args([
            "--question",
            "--title=Retype Settings",
            &format!("--text={text}"),
        ])
        .status()
        .is_ok_and(|status| status.success())
}

pub(crate) fn zenity_password(text: &str) -> Option<String> {
    if !has_display() {
        return None;
    }
    let output = Command::new("zenity")
        .args([
            "--password",
            "--title=Retype Settings",
            &format!("--text={text}"),
        ])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut password = String::from_utf8_lossy(&output.stdout).into_owned();
    // Zenity ends the entry with a newline; other whitespace is part of it.
    if password.ends_with('\n') {
        password.pop();
    }
    if password.ends_with('\r') {
        password.pop();
    }
    Some(password)
}

pub(crate) fn zenity_file(save: bool, text: &str) -> Option<String> {
    if !has_display() {
        return None;
    }
    let mut args = vec!["--file-selection".to_string(), format!("--title={text}")];
    if save {
        args.push("--save".to_string());
        args.push("--confirm-overwrite".to_string());
    }
    zenity_args(&args)
}
