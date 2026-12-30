//! Bounded token buffer.
//!
//! The buffer collects the word currently being typed. Whitespace and
//! terminating punctuation flush it. Cursor movement or a focus change resets
//! it. The buffer never grows without bound.

/// Default maximum token length in characters.
pub const DEFAULT_MAX_TOKEN: usize = 64;

/// A flushed token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    /// Everything typed since the last boundary, without surrounding spaces.
    pub raw: String,
    /// `raw` with leading and trailing non-alphanumeric characters removed.
    pub core: String,
    /// True when the token exceeded the buffer limit and was truncated.
    pub overflowed: bool,
    /// Whitespace that ended the token, if any. Terminating punctuation is
    /// already part of `raw`.
    pub terminator: Option<char>,
}

impl Token {
    /// A token is usable for detection when it has a core and was not truncated.
    pub fn is_usable(&self) -> bool {
        !self.core.is_empty() && !self.overflowed
    }
}

/// A bounded buffer for the current token.
#[derive(Clone, Debug)]
pub struct TokenBuffer {
    raw: String,
    chars: usize,
    max_len: usize,
    /// Characters typed past `max_len` that are still present in the field
    /// and have not been backspaced yet.
    overflow_excess: usize,
}

impl Default for TokenBuffer {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_TOKEN)
    }
}

impl TokenBuffer {
    /// Empty buffer that holds at most `max_len` characters.
    pub fn new(max_len: usize) -> Self {
        Self {
            raw: String::with_capacity(max_len),
            chars: 0,
            max_len: max_len.max(1),
            overflow_excess: 0,
        }
    }

    /// Whether nothing has been typed.
    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }

    /// Number of typed characters.
    pub fn len(&self) -> usize {
        self.chars
    }

    /// Feed one typed character.
    ///
    /// Returns `Some(token)` when the character ended the token.
    pub fn push(&mut self, c: char) -> Option<Token> {
        if c.is_whitespace() {
            return self.flush_with(Some(c));
        }

        if c == '&' && !self.raw.is_empty() {
            if self.chars < self.max_len {
                self.raw.push(c);
                self.chars += 1;
            } else {
                self.overflow_excess += 1;
            }
            return self.flush_with(None);
        }

        if self.raw.is_empty() {
            if !starts_token(c) {
                return None;
            }
            self.raw.push(c);
            self.chars = 1;
            self.overflow_excess = 0;
            return None;
        }

        // Everything else joins the token, punctuation included: `;` is the
        // letter `ж` typed in the other layout, so only a whitespace boundary
        // tells whether it was punctuation. `core` still trims the edges.
        if self.chars < self.max_len {
            self.raw.push(c);
            self.chars += 1;
        } else {
            self.overflow_excess += 1;
        }
        None
    }

    /// Remove the last character. Returns false when the buffer was empty.
    pub fn backspace(&mut self) -> bool {
        if self.overflow_excess > 0 {
            // The excess characters in the field are not in `raw`: drain them
            // before touching `raw`, so the buffer never drops ahead of the field.
            self.overflow_excess -= 1;
            return true;
        }
        let removed = self.raw.pop().is_some();
        if removed {
            self.chars = self.chars.saturating_sub(1);
        }
        removed
    }

    /// Flush the current token, if any, and clear the buffer.
    pub fn flush(&mut self) -> Option<Token> {
        self.flush_with(None)
    }

    fn flush_with(&mut self, terminator: Option<char>) -> Option<Token> {
        if self.raw.is_empty() {
            return None;
        }
        let raw = std::mem::take(&mut self.raw);
        let overflowed = self.overflow_excess > 0;
        self.chars = 0;
        self.overflow_excess = 0;
        let core = raw.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
        Some(Token {
            raw,
            core,
            overflowed,
            terminator,
        })
    }

    /// The token currently being typed, without consuming it.
    pub fn current(&self) -> Option<Token> {
        if self.raw.is_empty() {
            return None;
        }
        let core = self
            .raw
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_string();
        Some(Token {
            raw: self.raw.clone(),
            core,
            overflowed: self.overflow_excess > 0,
            terminator: None,
        })
    }

    /// Drop the token without producing it.
    pub fn reset(&mut self) {
        self.raw.clear();
        self.chars = 0;
        self.overflow_excess = 0;
    }
}

/// True for a non-whitespace character that ends a token (for example `&`,
/// `,`, `!`).
pub fn is_token_terminator(c: char) -> bool {
    !c.is_alphanumeric()
        && !c.is_whitespace()
        && !matches!(c, '_' | '\'' | '-' | '@' | '.' | '/' | ':' | '\\')
}

fn starts_token(c: char) -> bool {
    // Any non-whitespace character can begin a token: on another layout a
    // punctuation key may be a letter (`э` = `'`, `ж` = `;`, `ю` = `.`). Keeping
    // every non-whitespace char in `raw` guarantees the typed/backspace count
    // matches the field exactly; `core` still trims edges for detection and
    // `raw_with_surroundings` handles surrounding punctuation.
    !c.is_whitespace()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(buffer: &mut TokenBuffer, text: &str) -> Option<Token> {
        let mut last = None;
        for c in text.chars() {
            if let Some(token) = buffer.push(c) {
                last = Some(token);
            }
        }
        last
    }

    #[test]
    fn current_token_can_be_read_without_consuming_it() {
        let mut buffer = TokenBuffer::default();
        feed(&mut buffer, "ltkf");
        let token = buffer.current().unwrap();
        assert_eq!(token.raw, "ltkf");
        assert_eq!(token.core, "ltkf");
        assert_eq!(token.terminator, None);
        assert!(!buffer.is_empty());
        assert!(buffer.push(' ').is_some());
        assert!(buffer.current().is_none());
    }

    #[test]
    fn word_then_space() {
        let mut buffer = TokenBuffer::default();
        assert!(feed(&mut buffer, "ghbdtn").is_none());
        let token = buffer.push(' ').unwrap();
        assert_eq!(token.raw, "ghbdtn");
        assert_eq!(token.core, "ghbdtn");
        assert_eq!(token.terminator, Some(' '));
        assert!(!token.overflowed);
        assert!(buffer.is_empty());
    }

    #[test]
    fn backspace_edits() {
        let mut buffer = TokenBuffer::default();
        feed(&mut buffer, "ghbdtn");
        assert!(buffer.backspace());
        let token = buffer.push(' ').unwrap();
        assert_eq!(token.core, "ghbdt");
    }

    #[test]
    fn punctuation_waits_for_the_word_boundary() {
        let mut buffer = TokenBuffer::default();
        // `;` is the letter `ж` in the other layout, so it stays in the core
        // until the space decides the word ended.
        assert!(feed(&mut buffer, "ghjljk;fq").is_none());
        let token = buffer.push(' ').unwrap();
        assert_eq!(token.raw, "ghjljk;fq");
        assert_eq!(token.core, "ghjljk;fq");
        assert_eq!(token.terminator, Some(' '));
    }

    #[test]
    fn ampersand_ends_the_word_immediately() {
        let mut buffer = TokenBuffer::default();
        assert!(feed(&mut buffer, "ltkf").is_none());
        let token = buffer.push('&').unwrap();
        assert_eq!(token.raw, "ltkf&");
        assert_eq!(token.core, "ltkf");
        assert_eq!(token.terminator, None);
    }

    #[test]
    fn trailing_punctuation_stays_in_raw_but_not_core() {
        let mut buffer = TokenBuffer::default();
        assert!(feed(&mut buffer, "ghbdtn,").is_none());
        let token = buffer.push(' ').unwrap();
        assert_eq!(token.raw, "ghbdtn,");
        assert_eq!(token.core, "ghbdtn");
    }

    #[test]
    fn url_stays_one_token() {
        let mut buffer = TokenBuffer::default();
        let token = feed(&mut buffer, "https://example.com ").unwrap();
        assert_eq!(token.raw, "https://example.com");
        assert_eq!(token.core, "https://example.com");
    }

    #[test]
    fn trailing_colon_is_kept_in_raw_for_rules() {
        let mut buffer = TokenBuffer::default();
        let token = feed(&mut buffer, "Логин: ").unwrap();
        assert_eq!(token.raw, "Логин:");
        assert_eq!(token.core, "Логин");
    }

    #[test]
    fn leading_punctuation_kept_in_raw_for_exact_backspace_count() {
        // A leading symbol may be a letter key in the other layout (`, ` = `б`,
        // `'` = `э`): `raw` keeps it so backspace counts match the field, while
        // `core` trims it for detection.
        let mut buffer = TokenBuffer::default();
        assert!(buffer.push(',').is_none());
        let token = buffer.push(' ').unwrap();
        assert_eq!(token.raw, ",");
        assert!(token.core.is_empty());
        assert!(!token.is_usable());
        assert!(buffer.is_empty());
    }

    #[test]
    fn overflow_is_marked() {
        let mut buffer = TokenBuffer::new(4);
        let token = feed(&mut buffer, "abcdef ").unwrap();
        assert!(token.overflowed);
        assert!(!token.is_usable());
        assert_eq!(token.raw.chars().count(), 4);
    }

    #[test]
    fn backspace_recovers_after_overflow() {
        let mut buffer = TokenBuffer::new(4);
        let mut field: Vec<char> = "abcdef".chars().collect();
        for &c in &field {
            assert!(buffer.push(c).is_none());
        }
        assert!(buffer.current().is_some_and(|token| token.overflowed));

        // Two excess characters must be removed first, leaving "abcd".
        for expected_len in (1..6).rev() {
            assert!(buffer.backspace());
            field.pop();
            let token = buffer.current().unwrap();
            assert_eq!(token.overflowed, expected_len > 4);
            assert_eq!(token.is_usable(), expected_len <= 4);
            if expected_len <= 4 {
                let expected: String = field.iter().collect();
                assert_eq!(token.raw, expected);
            }
        }
        // One more backspace removes the last character and empties the field.
        assert!(buffer.backspace());
        assert!(buffer.current().is_none());
        assert!(buffer.is_empty());
    }

    #[test]
    fn multi_overflow_backspace_tracks_the_real_field_suffix() {
        let mut buffer = TokenBuffer::new(64);
        let alphabet = "abcdefghijklmnopqrstuvwxyz0123456789";
        let mut field: Vec<char> = (0..72)
            .map(|i| alphabet.chars().nth(i % alphabet.len()).unwrap())
            .collect();
        for &c in &field {
            buffer.push(c);
        }
        assert!(buffer.current().unwrap().overflowed);

        // 72 - 64 = 8 excess characters; 6 backspaces leave 2 excess.
        for _ in 0..6 {
            assert!(buffer.backspace());
            field.pop();
        }
        assert!(buffer
            .current()
            .is_some_and(|t| t.overflowed && !t.is_usable()));

        // Two more backspaces drain all excess: 64 chars remain, matching `raw`.
        assert!(buffer.backspace());
        field.pop();
        assert!(buffer.current().unwrap().overflowed);
        assert!(buffer.backspace());
        field.pop();
        let token = buffer.current().unwrap();
        assert_eq!(token.raw, field.iter().collect::<String>());
        assert!(!token.overflowed);
        assert!(token.is_usable());

        // Further backspaces keep matching the field exactly.
        for _ in 0..10 {
            assert!(buffer.backspace());
            field.pop();
            let token = buffer.current().unwrap();
            assert_eq!(token.raw, field.iter().collect::<String>());
            assert!(!token.overflowed);
        }
    }

    #[test]
    fn reset_drops_token() {
        let mut buffer = TokenBuffer::default();
        feed(&mut buffer, "abc");
        buffer.reset();
        assert!(buffer.is_empty());
        assert!(buffer.push(' ').is_none());
    }

    #[test]
    fn punctuation_only_has_empty_unusable_core() {
        let mut buffer = TokenBuffer::default();
        let token = feed(&mut buffer, "--- ").unwrap();
        assert!(token.core.is_empty());
        assert!(!token.is_usable());
        assert!(buffer.is_empty());
    }
}
