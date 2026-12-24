//! Per-application exclusions.
//!
//! Entries match by executable, window-title substring, or containing folder.
//! A soft exclusion disables automatic features; a hard exclusion disables all
//! interaction with the application.

use std::path::Path;

use retype_platform::AppContext;

/// What an exclusion entry matches against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExclusionKind {
    /// Match the executable name or path.
    Executable,
    /// Match a substring of the window title.
    Title,
    /// Match the folder containing the executable.
    Folder,
}

/// One exclusion entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExclusionEntry {
    /// What the entry matches.
    pub kind: ExclusionKind,
    /// Text or path to match.
    pub pattern: String,
    /// Whether the entry applies.
    pub enabled: bool,
}

impl ExclusionEntry {
    /// Enabled entry matching `pattern` by `kind`.
    pub fn new(kind: ExclusionKind, pattern: impl Into<String>) -> Self {
        Self {
            kind,
            pattern: pattern.into(),
            enabled: true,
        }
    }

    /// Turn the entry off.
    pub fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }

    /// Whether this entry matches the application.
    pub fn matches(&self, app: &AppContext) -> bool {
        if !self.enabled || self.pattern.is_empty() {
            return false;
        }
        match self.kind {
            ExclusionKind::Executable => executable_matches(&self.pattern, app),
            ExclusionKind::Title => app
                .window_title
                .as_deref()
                .is_some_and(|title| title.contains(&self.pattern)),
            ExclusionKind::Folder => folder_matches(&self.pattern, app),
        }
    }
}

/// A collection of exclusions and the hard/soft mode.
#[derive(Clone, Debug, Default)]
pub struct ExclusionSet {
    entries: Vec<ExclusionEntry>,
    hard: bool,
}

impl ExclusionSet {
    /// Set from the configured entries and the hard/soft mode.
    pub fn new(entries: Vec<ExclusionEntry>, hard: bool) -> Self {
        Self { entries, hard }
    }

    /// True when excluded applications must not be interacted with at all.
    pub fn hard(&self) -> bool {
        self.hard
    }

    /// The configured entries.
    pub fn entries(&self) -> &[ExclusionEntry] {
        &self.entries
    }

    /// Whether any entry matches the application.
    pub fn is_excluded(&self, app: &AppContext) -> bool {
        self.matching(app).is_some()
    }

    /// The first entry matching the application.
    pub fn matching(&self, app: &AppContext) -> Option<&ExclusionEntry> {
        self.entries.iter().find(|entry| entry.matches(app))
    }
}

fn executable_matches(pattern: &str, app: &AppContext) -> bool {
    let Some(executable) = app.executable.as_ref() else {
        return false;
    };
    let pattern_path = Path::new(pattern);
    if pattern_path.components().count() > 1 {
        return path_eq(executable, pattern_path);
    }
    let file_name = executable
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let process_name = app.process_name.as_deref().unwrap_or_default();
    name_eq(file_name, pattern) || name_eq(process_name, pattern)
}

fn folder_matches(pattern: &str, app: &AppContext) -> bool {
    let Some(executable) = app.executable.as_ref() else {
        return false;
    };
    path_starts_with(executable, Path::new(pattern))
}

#[cfg(windows)]
fn name_eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

#[cfg(not(windows))]
fn name_eq(a: &str, b: &str) -> bool {
    a == b
}

#[cfg(windows)]
fn path_eq(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

#[cfg(not(windows))]
fn path_eq(a: &Path, b: &Path) -> bool {
    a == b
}

fn path_starts_with(a: &Path, b: &Path) -> bool {
    let mut rest = a.components();
    b.components().all(|want| {
        rest.next()
            .is_some_and(|have| component_eq(have.as_os_str(), want.as_os_str()))
    })
}

#[cfg(windows)]
fn component_eq(a: &std::ffi::OsStr, b: &std::ffi::OsStr) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

#[cfg(not(windows))]
fn component_eq(a: &std::ffi::OsStr, b: &std::ffi::OsStr) -> bool {
    a == b
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn app(exe: &str, process: &str, title: &str) -> AppContext {
        AppContext {
            executable: Some(PathBuf::from(exe)),
            process_name: Some(process.into()),
            process_id: None,
            window_id: None,
            window_title: Some(title.into()),
        }
    }

    #[test]
    fn executable_by_file_name() {
        let app = app("/usr/bin/keeper", "keeper", "Keeper");
        assert!(ExclusionEntry::new(ExclusionKind::Executable, "keeper").matches(&app));
    }

    #[test]
    fn executable_by_full_path() {
        let app = app("/usr/bin/keeper", "keeper", "Keeper");
        assert!(ExclusionEntry::new(ExclusionKind::Executable, "/usr/bin/keeper").matches(&app));
        assert!(!ExclusionEntry::new(ExclusionKind::Executable, "/opt/keeper").matches(&app));
    }

    #[test]
    fn executable_by_process_name() {
        let app = app("/usr/bin/keeper", "keeper-process", "Keeper");
        assert!(ExclusionEntry::new(ExclusionKind::Executable, "keeper-process").matches(&app));
    }

    #[test]
    fn title_is_a_case_sensitive_substring() {
        let app = app("/usr/bin/bank", "bank", "Интернет-Банк — оплата");
        assert!(ExclusionEntry::new(ExclusionKind::Title, "Банк").matches(&app));
        assert!(!ExclusionEntry::new(ExclusionKind::Title, "банк").matches(&app));
    }

    #[test]
    fn folder_contains_executable() {
        let app = app("/opt/games/quake/quake", "quake", "Quake");
        assert!(ExclusionEntry::new(ExclusionKind::Folder, "/opt/games").matches(&app));
        assert!(!ExclusionEntry::new(ExclusionKind::Folder, "/opt/work").matches(&app));
    }

    #[test]
    fn folder_match_respects_component_boundaries() {
        let sibling = app("/opt/games2/quake", "quake", "Quake");
        assert!(!ExclusionEntry::new(ExclusionKind::Folder, "/opt/games").matches(&sibling));
        let inside = app("/opt/games/quake", "quake", "Quake");
        assert!(ExclusionEntry::new(ExclusionKind::Folder, "/opt/games").matches(&inside));
    }

    #[test]
    fn disabled_and_empty_entries_never_match() {
        let app = app("/usr/bin/keeper", "keeper", "Keeper");
        assert!(!ExclusionEntry::new(ExclusionKind::Executable, "keeper")
            .disabled()
            .matches(&app));
        assert!(!ExclusionEntry::new(ExclusionKind::Executable, "").matches(&app));
    }

    #[test]
    fn set_reports_match_and_mode() {
        let app = app("/usr/bin/keeper", "keeper", "Keeper");
        let set = ExclusionSet::new(
            vec![
                ExclusionEntry::new(ExclusionKind::Title, "nope"),
                ExclusionEntry::new(ExclusionKind::Executable, "keeper"),
            ],
            true,
        );
        assert!(set.is_excluded(&app));
        assert!(set.hard());
        assert_eq!(set.matching(&app).unwrap().kind, ExclusionKind::Executable);
    }

    #[test]
    fn missing_app_fields_do_not_match() {
        let app = AppContext::default();
        assert!(!ExclusionEntry::new(ExclusionKind::Executable, "keeper").matches(&app));
        assert!(!ExclusionEntry::new(ExclusionKind::Title, "Keeper").matches(&app));
        assert!(!ExclusionEntry::new(ExclusionKind::Folder, "/opt").matches(&app));
    }
}
