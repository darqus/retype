//! macOS LaunchAgent autostart.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::{launch_agent_plist, StartupLocation};

const FILE_NAME: &str = "com.retype.agent.plist";

pub fn default_path() -> Option<PathBuf> {
    home_path(std::env::var_os("HOME").as_deref())
}

fn home_path(home: Option<&OsStr>) -> Option<PathBuf> {
    home.map(|home| {
        PathBuf::from(home)
            .join("Library")
            .join("LaunchAgents")
            .join(FILE_NAME)
    })
}

pub fn location() -> Option<StartupLocation> {
    default_path().map(StartupLocation::Path)
}

pub fn is_enabled() -> bool {
    default_path().is_some_and(|path| path.exists())
}

pub fn enable() -> io::Result<StartupLocation> {
    let path = default_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home directory"))?;
    let executable = std::env::current_exe()?;
    enable_at(&path, &executable)?;
    Ok(StartupLocation::Path(path))
}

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
    fs::write(path, launch_agent_plist(executable))
}

fn disable_at(path: &Path) -> io::Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}
