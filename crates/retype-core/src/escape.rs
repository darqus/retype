//! Escaping for the line-based history and diary formats.

/// Escape tabs, newlines, carriage returns, and backslashes so a record fits
/// on one line.
pub fn escape_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

/// Inverse of [`escape_field`].
pub fn unescape_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let text = "a\tb\nc\\d\r";
        assert_eq!(unescape_field(&escape_field(text)), text);
    }

    #[test]
    fn roundtrip_keeps_escape_like_text() {
        // Text that already looks escaped must survive unchanged.
        for text in ["\\n", "\\\\", "a\\", "\\\\n\\t", "\\\\", "\u{0}x"] {
            assert_eq!(unescape_field(&escape_field(text)), text, "{text:?}");
        }
    }

    #[test]
    fn plain_text_is_unchanged() {
        assert_eq!(escape_field("привет мир"), "привет мир");
        assert_eq!(unescape_field("hello"), "hello");
    }
}
