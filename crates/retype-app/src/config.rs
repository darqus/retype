//! Minimal configuration for the headless agent.
//!
//! Format: one `key = value` per line, `#` comments. Unknown keys are errors
//! so a typo never silently disables a setting.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use retype_agent::{ExclusionEntry, ExclusionKind};

/// Runtime configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub auto_switch: bool,
    pub hard_exclusions: bool,
    pub exclusions: Vec<ExclusionEntry>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            auto_switch: true,
            hard_exclusions: false,
            exclusions: Vec::new(),
        }
    }
}

/// A configuration error. `line` is `None` for I/O errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    pub line: Option<usize>,
    pub message: String,
}

impl ConfigError {
    fn at(line: usize, message: impl Into<String>) -> Self {
        Self {
            line: Some(line),
            message: message.into(),
        }
    }

    fn io(message: impl Into<String>) -> Self {
        Self {
            line: None,
            message: message.into(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "config line {line}: {}", self.message),
            None => write!(f, "config: {}", self.message),
        }
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let mut config = Self::default();
        for (index, raw) in text.lines().enumerate() {
            let line_no = index + 1;
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                return Err(ConfigError::at(line_no, "expected `key = value`"));
            };
            let key = key.trim();
            let value = value.trim();
            match key {
                "auto-switch" => config.auto_switch = parse_bool(line_no, value)?,
                "hard-exclusions" => config.hard_exclusions = parse_bool(line_no, value)?,
                "exclude-exe" => {
                    config
                        .exclusions
                        .push(entry(line_no, value, ExclusionKind::Executable)?)
                }
                "exclude-title" => {
                    config
                        .exclusions
                        .push(entry(line_no, value, ExclusionKind::Title)?)
                }
                "exclude-folder" => {
                    config
                        .exclusions
                        .push(entry(line_no, value, ExclusionKind::Folder)?)
                }
                other => {
                    return Err(ConfigError::at(line_no, format!("unknown key `{other}`")));
                }
            }
        }
        Ok(config)
    }

    /// Load from `path`, or from the default location. A missing file is not
    /// an error and yields the defaults.
    pub fn load(path: Option<&Path>) -> Result<Self, ConfigError> {
        let path = match path {
            Some(path) => Some(path.to_path_buf()),
            None => default_path(),
        };
        let Some(path) = path else {
            return Ok(Self::default());
        };
        match fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(ConfigError::io(format!("{}: {error}", path.display()))),
        }
    }
}

fn entry(line: usize, value: &str, kind: ExclusionKind) -> Result<ExclusionEntry, ConfigError> {
    if value.is_empty() {
        return Err(ConfigError::at(line, "empty exclusion pattern"));
    }
    Ok(ExclusionEntry::new(kind, value))
}

fn parse_bool(line: usize, value: &str) -> Result<bool, ConfigError> {
    match value {
        "true" | "yes" | "1" => Ok(true),
        "false" | "no" | "0" => Ok(false),
        other => Err(ConfigError::at(
            line,
            format!("expected a boolean, got `{other}`"),
        )),
    }
}

/// `$XDG_CONFIG_HOME/retype/config.conf` or `~/.config/retype/config.conf`.
pub fn default_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(dir).join("retype").join("config.conf"));
    }
    std::env::var_os("HOME").map(|home| {
        PathBuf::from(home)
            .join(".config")
            .join("retype")
            .join("config.conf")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_full_config() {
        let config = Config::parse(
            "\
# comment
auto-switch = false
hard-exclusions = yes
exclude-exe = keeper
exclude-title = Банк
exclude-folder = /opt/games
",
        )
        .unwrap();
        assert!(!config.auto_switch);
        assert!(config.hard_exclusions);
        assert_eq!(config.exclusions.len(), 3);
        assert_eq!(config.exclusions[0].kind, ExclusionKind::Executable);
        assert_eq!(config.exclusions[1].pattern, "Банк");
        assert_eq!(config.exclusions[2].kind, ExclusionKind::Folder);
    }

    #[test]
    fn empty_config_is_default() {
        assert_eq!(Config::parse("").unwrap(), Config::default());
        assert_eq!(
            Config::parse("# only a comment\n\n").unwrap(),
            Config::default()
        );
    }

    #[test]
    fn unknown_key_is_an_error() {
        let error = Config::parse("auto-swich = true\n").unwrap_err();
        assert_eq!(error.line, Some(1));
        assert!(error.message.contains("unknown key"));
    }

    #[test]
    fn invalid_boolean_is_an_error() {
        let error = Config::parse("auto-switch = maybe\n").unwrap_err();
        assert_eq!(error.line, Some(1));
        assert!(error.message.contains("boolean"));
    }

    #[test]
    fn empty_exclusion_is_an_error() {
        let error = Config::parse("exclude-exe = \n").unwrap_err();
        assert!(error.message.contains("empty exclusion"));
    }

    #[test]
    fn missing_line_separator_is_an_error() {
        let error = Config::parse("auto-switch true\n").unwrap_err();
        assert!(error.message.contains("key = value"));
    }

    #[test]
    fn values_may_contain_equals() {
        let config = Config::parse("exclude-title = a=b\n").unwrap();
        assert_eq!(config.exclusions[0].pattern, "a=b");
    }

    #[test]
    fn missing_file_yields_defaults() {
        let path = std::env::temp_dir().join(format!("retype-missing-{}.conf", std::process::id()));
        let _ = fs::remove_file(&path);
        assert_eq!(Config::load(Some(&path)).unwrap(), Config::default());
    }

    #[test]
    fn loads_an_existing_file() {
        let path =
            std::env::temp_dir().join(format!("retype-existing-{}.conf", std::process::id()));
        fs::write(&path, "auto-switch = false\n").unwrap();
        let config = Config::load(Some(&path)).unwrap();
        let _ = fs::remove_file(&path);
        assert!(!config.auto_switch);
    }
}
