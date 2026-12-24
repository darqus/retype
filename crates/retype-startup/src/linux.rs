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

/// Whether the autostart entry exists and has a non-empty desktop Exec entry.
pub fn is_enabled() -> bool {
    default_path().is_some_and(|path| is_valid_entry(&path))
}

fn is_valid_entry(path: &Path) -> bool {
    fs::read_to_string(path).is_ok_and(|text| {
        !text.trim().is_empty()
            && text
                .lines()
                .any(|line| line.trim_start().starts_with("Exec="))
    })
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
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let temporary = path.with_extension(format!(
        "desktop.tmp.{}.{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o644);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(desktop_entry(executable).as_bytes())?;
        file.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o644))?;
        }
        drop(file);
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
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
    // Desktop Entry field codes use `%`; a literal percent must be doubled.
    let raw = executable.to_string_lossy().replace('%', "%%");
    if !raw
        .chars()
        .any(|c| matches!(c, ' ' | '\t' | '"' | '\'' | '\\' | '$' | '`'))
    {
        return raw;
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
        fs::write(&path, "").unwrap();
        assert!(!is_valid_entry(&path));
        enable_at(&path, Path::new("/usr/bin/retype")).unwrap();
        assert!(is_valid_entry(&path));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o644);
        }
        let contents = fs::read_to_string(&path).unwrap();
        assert!(contents.contains("Exec=/usr/bin/retype"));
        assert!(disable_at(&path).unwrap());
        assert!(!path.exists());
        assert!(!is_valid_entry(&path));
        assert!(!disable_at(&path).unwrap());
        // No temporary files left behind.
        let leftovers = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .contains(".desktop.tmp.")
            })
            .count();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn percent_in_exec_is_escaped_as_field_code_literal() {
        assert_eq!(quote_exec(Path::new("/opt/100%retype")), "/opt/100%%retype");
        assert_eq!(
            quote_exec(Path::new("/opt/100% apps/retype")),
            "\"/opt/100%% apps/retype\""
        );
        let entry = desktop_entry(Path::new("/opt/100%retype"));
        assert!(entry.contains("Exec=/opt/100%%retype\n"));
    }

    #[test]
    fn whitespace_only_desktop_file_is_not_enabled() {
        let path = temp_path("empty-check");
        let _ = fs::remove_file(&path);
        fs::write(&path, "   \n").unwrap();
        assert!(!is_valid_entry(&path));
        fs::write(&path, "[Desktop Entry]\nExec=/usr/bin/retype\n").unwrap();
        assert!(is_valid_entry(&path));
        let _ = fs::remove_file(&path);
    }
}
