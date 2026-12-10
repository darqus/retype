//! Clipboard history and diary storage plus their CLI viewer actions.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use retype_agent::clipboard::{transform, ClipboardTool};
use retype_config::Config;
use retype_core::diary::{Diary, DiaryRecord, SearchOptions};
use retype_core::history::ClipboardHistory;
use retype_linux::clipboard::SystemClipboard;
use retype_platform::Clipboard as _;

/// Path of the persisted clipboard history.
pub fn history_path() -> Option<PathBuf> {
    retype_config::data_dir().map(|dir| dir.join("history.txt"))
}

/// Path of the persisted diary.
pub fn diary_path() -> Option<PathBuf> {
    retype_config::data_dir().map(|dir| dir.join("diary.txt"))
}

pub fn load_history(config: &Config) -> ClipboardHistory {
    let Some(path) = history_path() else {
        return ClipboardHistory::new(config.clipboard_capacity, config.clipboard_max_entry);
    };
    let Ok(text) = fs::read_to_string(path) else {
        return ClipboardHistory::new(config.clipboard_capacity, config.clipboard_max_entry);
    };
    ClipboardHistory::from_text(&text, config.clipboard_capacity, config.clipboard_max_entry)
        .unwrap_or_else(|_| {
            ClipboardHistory::new(config.clipboard_capacity, config.clipboard_max_entry)
        })
}

pub fn save_history(history: &ClipboardHistory) -> Result<(), String> {
    write_private(history_path(), &history.to_text())
}

pub fn load_diary() -> Diary {
    diary_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|text| Diary::from_text(&text).ok())
        .unwrap_or_default()
}

pub fn save_diary(diary: &Diary) -> Result<(), String> {
    write_private(diary_path(), &diary.to_text())
}

/// Write atomically with user-only permissions.
fn write_private(path: Option<PathBuf>, text: &str) -> Result<(), String> {
    let Some(path) = path else {
        return Err("no data directory".into());
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, text).map_err(|error| format!("{}: {error}", temporary.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&temporary, &path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(())
}

/// `retype history list|clear|copy <n>|convert <n>`
pub fn run_history_command(args: &[String], config_path: Option<&Path>) -> ExitCode {
    let config = Config::load(config_path).unwrap_or_default();
    let history = load_history(&config);
    match args.first().map(String::as_str) {
        Some("list") | None => {
            if history.is_empty() {
                println!("history is empty");
            }
            for (index, entry) in history.entries().enumerate() {
                println!("{index}: {entry}");
            }
            ExitCode::SUCCESS
        }
        Some("clear") => {
            let mut cleared = history.clone();
            cleared.clear();
            match save_history(&cleared) {
                Ok(()) => {
                    println!("history cleared");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("copy") => {
            let Some(text) = entry_at(&history, args.get(1)) else {
                return ExitCode::FAILURE;
            };
            let copied =
                SystemClipboard::open().and_then(|mut clipboard| clipboard.set_text(&text));
            match copied {
                Ok(()) => {
                    println!("{text}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("convert") => {
            let Some(text) = entry_at(&history, args.get(1)) else {
                return ExitCode::FAILURE;
            };
            let converted = match transform(ClipboardTool::Convert, &text, None) {
                Ok(converted) => converted,
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let mut updated = history.clone();
            updated.push(&converted);
            match save_history(&updated) {
                Ok(()) => {
                    println!("{converted}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some(other) => {
            eprintln!("retype: unknown history action `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// `retype diary list|search <query>|export <path>|clear`
pub fn run_diary_command(args: &[String]) -> ExitCode {
    let mut diary = load_diary();
    match args.first().map(String::as_str) {
        Some("list") | None => {
            if diary.is_empty() {
                println!("diary is empty");
            }
            for record in diary.records() {
                print_record(record);
            }
            ExitCode::SUCCESS
        }
        Some("search") => {
            let query = args[1..].join(" ");
            if query.is_empty() {
                eprintln!("retype: diary search needs a query");
                return ExitCode::FAILURE;
            }
            let matches = diary.search(&query, SearchOptions::default());
            if matches.is_empty() {
                println!("no matches");
            }
            for record in matches {
                print_record(record);
            }
            ExitCode::SUCCESS
        }
        Some("export") => {
            let Some(path) = args.get(1) else {
                eprintln!("retype: diary export needs a path");
                return ExitCode::FAILURE;
            };
            match fs::write(path, diary.export_text()) {
                Ok(()) => {
                    println!("exported to {path}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {path}: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("clear") => {
            diary.clear();
            match save_diary(&diary) {
                Ok(()) => {
                    println!("diary cleared");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some(other) => {
            eprintln!("retype: unknown diary action `{other}`");
            ExitCode::FAILURE
        }
    }
}

fn entry_at(history: &ClipboardHistory, index: Option<&String>) -> Option<String> {
    let Some(index) = index.and_then(|value| value.parse::<usize>().ok()) else {
        eprintln!("retype: expected an entry number");
        return None;
    };
    match history.get(index) {
        Some(entry) => Some(entry.to_string()),
        None => {
            eprintln!("retype: no entry {index}");
            None
        }
    }
}

fn print_record(record: &DiaryRecord) {
    println!(
        "[{}] {}: {}",
        record.timestamp,
        record.application.as_deref().unwrap_or("?"),
        record.text
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use retype_core::history::ClipboardHistory;

    #[test]
    fn history_roundtrip_through_the_file_format() {
        let mut history = ClipboardHistory::new(5, 100);
        history.push("one");
        history.push("two");
        let parsed = ClipboardHistory::from_text(&history.to_text(), 5, 100).unwrap();
        assert_eq!(parsed.entries().collect::<Vec<_>>(), ["two", "one"]);
    }

    #[test]
    fn entry_lookup_reports_missing_entries() {
        let mut history = ClipboardHistory::new(5, 100);
        history.push("only");
        assert_eq!(
            entry_at(&history, Some(&"0".to_string())),
            Some("only".into())
        );
        assert_eq!(entry_at(&history, Some(&"9".to_string())), None);
        assert_eq!(entry_at(&history, None), None);
    }
}
