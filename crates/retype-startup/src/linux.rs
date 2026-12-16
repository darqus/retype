//! Linux XDG autostart.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::StartupLocation;

const FILE_NAME: &str = "retype.desktop";

/// Default autostart entry, under `$XDG_CONFIG_HOME` or `~/.config`.
pub fn default_path() -> Option<PathBuf> {
    config_home(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
    .map(|dir| dir.join("autostart").join(FILE_NAME))
}

fn config_home(xdg_config_home: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    // The XDG spec treats an empty variable as unset.
    if let Some(dir) = xdg_config_home.filter(|dir| !dir.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    home.map(|home| PathBuf::from(home).join(".config"))
}

/// Where autostart is registered on this platform.
pub fn location() -> Option<StartupLocation> {
    default_path().map(StartupLocation::Path)
}

/// Whether the autostart entry exists.
pub fn is_enabled() -> bool {
    default_path().is_some_and(|path| path.exists())
}

/// Create the autostart entry for the running executable.
pub fn enable() -> io::Result<StartupLocation> {
    let path = default_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no config directory"))?;
    let executable = std::env::current_exe()?;
    enable_at(&path, &executable)?;
    Ok(StartupLocation::Path(path))
}

/// Remove the autostart entry, returning whether one existed.
pub fn disable() -> io::Result<bool> {
    match default_path() {
        Some(path) => disable_at(&path),
        None => Ok(false),
    }
}

fn enable_at(path: &Path, executable: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, desktop_entry(executable))
}

fn disable_at(path: &Path) -> io::Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn desktop_entry(executable: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Retype\n\
         Comment=Keyboard layout switcher\n\
         Exec={}\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n",
        quote_exec(executable)
    )
}

fn quote_exec(executable: &Path) -> String {
    let raw = executable.to_string_lossy();
    if !raw
        .chars()
        .any(|c| matches!(c, ' ' | '\t' | '"' | '\'' | '\\' | '$' | '`'))
    {
        return raw.into_owned();
    }
    let mut quoted = String::with_capacity(raw.len() + 2);
    quoted.push('"');
    for c in raw.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                quoted.push('\\');
                quoted.push(c);
            }
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "retype-autostart-{}-{name}.desktop",
            std::process::id()
        ))
    }

    #[test]
    fn path_prefers_xdg_config_home() {
        let path = config_home(Some(OsStr::new("/xdg")), Some(OsStr::new("/home/u"))).unwrap();
        assert_eq!(path, PathBuf::from("/xdg"));
        // An empty XDG_CONFIG_HOME means unset, not the current directory.
        let path = config_home(Some(OsStr::new("")), Some(OsStr::new("/home/u"))).unwrap();
        assert_eq!(path, PathBuf::from("/home/u/.config"));
    }

    #[test]
    fn path_falls_back_to_home() {
        let path = config_home(None, Some(OsStr::new("/home/u"))).unwrap();
        assert_eq!(path, PathBuf::from("/home/u/.config"));
    }

    #[test]
    fn no_path_without_environment() {
        assert_eq!(config_home(None, None), None);
    }

    #[test]
    fn simple_exec_is_not_quoted() {
        assert_eq!(quote_exec(Path::new("/usr/bin/retype")), "/usr/bin/retype");
    }

    #[test]
    fn exec_with_spaces_is_quoted() {
        assert_eq!(
            quote_exec(Path::new("/opt/my apps/retype")),
            "\"/opt/my apps/retype\""
        );
    }

    #[test]
    fn exec_special_characters_are_escaped() {
        assert_eq!(
            quote_exec(Path::new("/opt/a$b/retype")),
            "\"/opt/a\\$b/retype\""
        );
    }

    #[test]
    fn desktop_entry_has_required_keys() {
        let entry = desktop_entry(Path::new("/usr/bin/retype"));
        assert!(entry.contains("[Desktop Entry]"));
        assert!(entry.contains("Exec=/usr/bin/retype"));
        assert!(entry.contains("Type=Application"));
    }

    #[test]
    fn enable_and_disable_at_a_path() {
        let path = temp_path("roundtrip");
        let _ = fs::remove_file(&path);
        enable_at(&path, Path::new("/usr/bin/retype")).unwrap();
        assert!(path.exists());
        let contents = fs::read_to_string(&path).unwrap();
        assert!(contents.contains("Exec=/usr/bin/retype"));
        assert!(disable_at(&path).unwrap());
        assert!(!path.exists());
        assert!(!disable_at(&path).unwrap());
    }
}
