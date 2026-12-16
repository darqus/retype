//! The optional typing diary.
//!
//! Recording is opt-in. Entries carry a timestamp and the source application
//! and window, so records from different windows are never merged. The diary
//! is a plain list of records; persistence and encryption belong to the
//! storage layer.

use crate::escape::{escape_field, unescape_field};

/// One recorded text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiaryRecord {
    /// Unix timestamp in seconds.
    pub timestamp: u64,
    /// Foreground application, when known.
    pub application: Option<String>,
    /// Window title, when known.
    pub window: Option<String>,
    /// The recorded text.
    pub text: String,
}

/// Default minimum number of words for a record.
pub const DEFAULT_MIN_WORDS: usize = 2;

/// Search options exposed by the viewer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    /// Whether case must match.
    pub case_sensitive: bool,
    /// Whether only whole words match.
    pub whole_word: bool,
}

/// In-memory diary.
#[derive(Clone, Debug)]
pub struct Diary {
    enabled: bool,
    min_words: usize,
    retention_days: Option<u32>,
    skip_passwords: bool,
    records: Vec<DiaryRecord>,
}

impl Default for Diary {
    fn default() -> Self {
        Self {
            enabled: false,
            min_words: DEFAULT_MIN_WORDS,
            retention_days: None,
            skip_passwords: true,
            records: Vec::new(),
        }
    }
}

impl Diary {
    /// Empty, disabled diary.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether recording is on.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Turn recording on or off.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Words needed before a text is recorded.
    pub fn min_words(&self) -> usize {
        self.min_words
    }

    /// Change the word minimum.
    pub fn set_min_words(&mut self, min_words: usize) {
        self.min_words = min_words;
    }

    /// Age limit in days, when set.
    pub fn retention_days(&self) -> Option<u32> {
        self.retention_days
    }

    /// Set the age limit; `None` keeps everything.
    pub fn set_retention_days(&mut self, days: Option<u32>) {
        self.retention_days = days;
    }

    /// Whether password-like lines are skipped.
    pub fn skip_passwords(&self) -> bool {
        self.skip_passwords
    }

    /// Skip password-like lines; on by default.
    pub fn set_skip_passwords(&mut self, skip: bool) {
        self.skip_passwords = skip;
    }

    /// All stored records, oldest first.
    pub fn records(&self) -> &[DiaryRecord] {
        &self.records
    }

    /// Number of records.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether nothing is stored.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Record a text. Returns whether it was stored.
    ///
    /// Nothing is stored while the diary is disabled, texts shorter than
    /// the configured minimum are skipped, and password-like lines are
    /// dropped unless [`Self::set_skip_passwords`] turned that off.
    pub fn record(
        &mut self,
        timestamp: u64,
        application: Option<&str>,
        window: Option<&str>,
        text: &str,
    ) -> bool {
        if !self.enabled || word_count(text) < self.min_words.max(1) {
            return false;
        }
        if self.skip_passwords && looks_like_password(text) {
            return false;
        }
        self.records.push(DiaryRecord {
            timestamp,
            application: application.map(str::to_string),
            window: window.map(str::to_string),
            text: text.to_string(),
        });
        true
    }

    /// Delete records older than the retention period, if one is set.
    pub fn retain(&mut self, now: u64) {
        let Some(days) = self.retention_days else {
            return;
        };
        let max_age = u64::from(days) * 86_400;
        self.records
            .retain(|record| now.saturating_sub(record.timestamp) <= max_age);
    }

    /// Records whose text matches the query.
    pub fn search(&self, query: &str, options: SearchOptions) -> Vec<&DiaryRecord> {
        self.records
            .iter()
            .filter(|record| matches(&record.text, query, options))
            .collect()
    }

    /// Drop every record.
    pub fn clear(&mut self) {
        self.records.clear();
    }

    /// Documented text format: a header, then one escaped record per line.
    pub fn export_text(&self) -> String {
        self.to_text()
    }

    /// Serialize for persistence.
    pub fn to_text(&self) -> String {
        let mut out = String::from(HEADER);
        out.push('\n');
        for record in &self.records {
            out.push_str(&record.timestamp.to_string());
            out.push('\t');
            out.push_str(&escape_field(record.application.as_deref().unwrap_or("")));
            out.push('\t');
            out.push_str(&escape_field(record.window.as_deref().unwrap_or("")));
            out.push('\t');
            out.push_str(&escape_field(&record.text));
            out.push('\n');
        }
        out
    }

    /// Parse the persistence format. Unknown lines are rejected.
    pub fn from_text(text: &str) -> Result<Self, String> {
        // Windows editors may add a UTF-8 BOM before the header.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut diary = Self::default();
        let mut lines = text.lines();
        match lines.next() {
            Some(HEADER) => {}
            _ => return Err("diary: missing header".into()),
        }
        for (index, line) in lines.enumerate() {
            if line.is_empty() {
                continue;
            }
            let mut fields = line.splitn(4, '\t');
            let timestamp = fields
                .next()
                .and_then(|value| value.parse().ok())
                .ok_or_else(|| format!("diary line {}: bad timestamp", index + 2))?;
            let application = unescape_field(fields.next().unwrap_or(""));
            let window = unescape_field(fields.next().unwrap_or(""));
            let text = unescape_field(
                fields
                    .next()
                    .ok_or_else(|| format!("diary line {}: missing text", index + 2))?,
            );
            diary.records.push(DiaryRecord {
                timestamp,
                application: (!application.is_empty()).then_some(application),
                window: (!window.is_empty()).then_some(window),
                text,
            });
        }
        Ok(diary)
    }
}

const HEADER: &str = "# retype diary v1";

fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

fn matches(text: &str, query: &str, options: SearchOptions) -> bool {
    if query.is_empty() {
        return true;
    }
    let (text, query) = if options.case_sensitive {
        (text.to_string(), query.to_string())
    } else {
        (text.to_lowercase(), query.to_lowercase())
    };
    if !options.whole_word {
        return text.contains(&query);
    }
    text.split(|c: char| !c.is_alphanumeric())
        .any(|word| word == query)
}

/// Best-effort guess that a line is a password or another secret.
///
/// One whitespace-free token of moderate length that mixes letters with
/// digits or symbols. Prose with spaces never matches; a passphrase does.
fn looks_like_password(text: &str) -> bool {
    let text = text.trim();
    let length = text.chars().count();
    if !(6..=256).contains(&length) || text.chars().any(char::is_whitespace) {
        return false;
    }
    let has_letter = text.chars().any(char::is_alphabetic);
    let has_other = text.chars().any(|c| !c.is_alphabetic());
    has_letter && has_other
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diary() -> Diary {
        let mut diary = Diary::new();
        diary.set_enabled(true);
        diary
    }

    #[test]
    fn password_like_lines_are_skipped_by_default() {
        let mut diary = diary();
        diary.set_min_words(1);
        assert!(!diary.record(1, None, None, "Passw0rd"));
        assert!(!diary.record(1, None, None, "Xk9#mP"));
        // Prose with spaces is not a password shape.
        assert!(diary.record(1, None, None, "привет мир"));
        // The filter can be turned off.
        diary.set_skip_passwords(false);
        assert!(diary.record(1, None, None, "Passw0rd"));
    }

    #[test]
    fn disabled_records_nothing() {
        let mut diary = Diary::new();
        assert!(!diary.record(1, Some("app"), None, "two words"));
        assert!(diary.is_empty());
    }

    #[test]
    fn enabled_records_with_context() {
        let mut diary = diary();
        assert!(diary.record(100, Some("editor"), Some("notes"), "hello world"));
        let record = &diary.records()[0];
        assert_eq!(record.timestamp, 100);
        assert_eq!(record.application.as_deref(), Some("editor"));
        assert_eq!(record.window.as_deref(), Some("notes"));
        assert_eq!(record.text, "hello world");
    }

    #[test]
    fn skips_short_records() {
        let mut diary = diary();
        diary.set_min_words(2);
        assert!(!diary.record(1, None, None, "one"));
        assert!(diary.record(2, None, None, "one two"));
    }

    #[test]
    fn keeps_windows_separate() {
        let mut diary = diary();
        diary.record(1, Some("a"), Some("w1"), "first window");
        diary.record(2, Some("a"), Some("w2"), "second window");
        assert_eq!(diary.records().len(), 2);
        assert_ne!(diary.records()[0].window, diary.records()[1].window);
    }

    #[test]
    fn retention_removes_old_records() {
        let mut diary = diary();
        diary.record(0, None, None, "old text");
        diary.record(86_400 * 10, None, None, "new text");
        diary.set_retention_days(Some(30));
        diary.retain(86_400 * 11);
        assert_eq!(diary.records().len(), 2);
        diary.retain(86_400 * 35);
        assert_eq!(diary.records().len(), 1);
        assert_eq!(diary.records()[0].text, "new text");
    }

    #[test]
    fn retention_disabled_keeps_everything() {
        let mut diary = diary();
        diary.record(0, None, None, "old text");
        diary.retain(u64::MAX);
        assert_eq!(diary.records().len(), 1);
    }

    #[test]
    fn search_is_case_insensitive_by_default() {
        let mut diary = diary();
        diary.record(1, None, None, "Hello World");
        assert_eq!(diary.search("hello", SearchOptions::default()).len(), 1);
        assert_eq!(
            diary
                .search(
                    "hello",
                    SearchOptions {
                        case_sensitive: true,
                        whole_word: false
                    }
                )
                .len(),
            0
        );
    }

    #[test]
    fn search_can_match_whole_words() {
        let mut diary = diary();
        diary.record(1, None, None, "cat category");
        let whole = SearchOptions {
            case_sensitive: false,
            whole_word: true,
        };
        assert_eq!(diary.search("cat", whole).len(), 1);
        assert_eq!(diary.search("cate", whole).len(), 0);
        assert_eq!(diary.search("cate", SearchOptions::default()).len(), 1);
    }

    #[test]
    fn text_roundtrip_preserves_records() {
        let mut diary = diary();
        diary.record(1, Some("app"), Some("win"), "line one\nline two\twith tab");
        diary.record(2, None, None, "plain");
        let parsed = Diary::from_text(&diary.to_text()).unwrap();
        assert_eq!(parsed.records(), diary.records());
    }

    #[test]
    fn text_requires_the_header() {
        assert!(Diary::from_text("1\t\t\ttext\n").is_err());
    }

    #[test]
    fn a_byte_order_mark_before_the_header_is_ignored() {
        let text = format!("\u{feff}{HEADER}\n1\tapp\twin\ttext\n");
        assert_eq!(Diary::from_text(&text).unwrap().len(), 1);
    }

    #[test]
    fn clear_removes_all_records() {
        let mut diary = diary();
        diary.record(1, None, None, "some text");
        diary.clear();
        assert!(diary.is_empty());
    }
}
