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
    overflowed: bool,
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
            overflowed: false,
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
                self.overflowed = true;
            }
            return self.flush_with(None);
        }

        if self.raw.is_empty() {
            if !starts_token(c) {
                return None;
            }
            self.raw.push(c);
            self.chars = 1;
            return None;
        }

        // Everything else joins the token, punctuation included: `;` is the
        // letter `ж` typed in the other layout, so only a whitespace boundary
        // tells whether it was punctuation. `core` still trims the edges.
        if self.chars < self.max_len {
            self.raw.push(c);
            self.chars += 1;
        } else {
            self.overflowed = true;
        }
        None
    }

    /// Remove the last character. Returns false when the buffer was empty.
    pub fn backspace(&mut self) -> bool {
        let removed = self.raw.pop().is_some();
        if removed {
            self.chars = self.chars.saturating_sub(1);
            if self.raw.is_empty() || self.chars < self.max_len {
                self.overflowed = false;
            }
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
        let overflowed = self.overflowed;
        self.chars = 0;
        self.overflowed = false;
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
            overflowed: self.overflowed,
            terminator: None,
        })
    }

    /// Drop the token without producing it.
    pub fn reset(&mut self) {
        self.raw.clear();
        self.chars = 0;
        self.overflowed = false;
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
    c.is_alphanumeric() || c == '_'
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
    fn leading_punctuation_is_ignored() {
        let mut buffer = TokenBuffer::default();
        assert!(buffer.push(',').is_none());
        assert!(buffer.push(' ').is_none());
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
        for c in "abcdef".chars() {
            assert!(buffer.push(c).is_none());
        }
        assert!(buffer.current().is_some_and(|token| token.overflowed));

        for _ in 0..3 {
            assert!(buffer.backspace());
        }
        let token = buffer.current().unwrap();
        assert_eq!(token.raw, "a");
        assert!(!token.overflowed);
        assert!(token.is_usable());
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
    fn punctuation_only_produces_nothing() {
        let mut buffer = TokenBuffer::default();
        assert!(feed(&mut buffer, "---").is_none());
        assert!(buffer.is_empty());
    }
}
