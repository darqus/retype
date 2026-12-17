//! User layout definitions.
//!
//! Layouts are data: each file in the layouts directory maps physical keys to
//! their unshifted and shifted characters, so a new layout needs no rebuild.

use std::fs;
use std::path::{Path, PathBuf};

use retype_core::layout::{english_layout, russian_layout, ukrainian_layout, Layout};

/// Directory with user layout definitions: `<config dir>/layouts`.
pub fn layouts_dir() -> Option<PathBuf> {
    Some(crate::default_path()?.parent()?.join("layouts"))
}

/// Built-in layouts plus every valid file in [`layouts_dir`].
///
/// Returns the layouts and one message per rejected file.
pub fn load_layouts() -> (Vec<Layout>, Vec<String>) {
    match layouts_dir() {
        Some(dir) => load_layouts_from(&dir),
        None => (builtin_layouts(), Vec::new()),
    }
}

/// The shipped layouts.
pub fn builtin_layouts() -> Vec<Layout> {
    vec![english_layout(), russian_layout(), ukrainian_layout()]
}

/// Built-in layouts plus every valid file in `dir`, sorted by file name.
///
/// A file with an existing id replaces that layout; a malformed file is
/// reported and skipped, leaving the built-ins available.
pub fn load_layouts_from(dir: &Path) -> (Vec<Layout>, Vec<String>) {
    let mut layouts = builtin_layouts();
    let mut errors = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return (layouts, errors);
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    for file in files {
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) => {
                errors.push(format!("{}: {error}", file.display()));
                continue;
            }
        };
        match Layout::from_text(&text) {
            Ok(layout) => {
                layouts.retain(|known| known.id != layout.id);
                layouts.push(layout);
            }
            Err(error) => errors.push(format!("{}: {error}", file.display())),
        }
    }
    (layouts, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_files_and_reports_bad_ones() {
        let dir = std::env::temp_dir().join(format!("retype-layouts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("de.conf"),
            "id = de\nname = German\nkeys = qwertz\nshifted = QWERTZ\n",
        )
        .unwrap();
        fs::write(
            dir.join("ru.conf"),
            "id = ru\nname = Custom Russian\nkeys = йцукен\nshifted = ЙЦУКЕН\n",
        )
        .unwrap();
        fs::write(dir.join("bad.conf"), "id = bad\nkeys = ab\n").unwrap();
        let (layouts, errors) = load_layouts_from(&dir);
        let _ = fs::remove_dir_all(&dir);
        assert!(layouts.iter().any(|layout| layout.id == "de"));
        // The custom Russian definition replaces the built-in one.
        let russian: Vec<&Layout> = layouts.iter().filter(|layout| layout.id == "ru").collect();
        assert_eq!(russian.len(), 1);
        assert_eq!(russian[0].name, "Custom Russian");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("bad.conf"));
    }
}
