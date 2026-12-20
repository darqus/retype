//! Conservative capitalization repair.
//!
//! Only unambiguous signatures are touched:
//! - a duplicated leading capital (`ПРивет` -> `Привет`);
//! - an apparent Caps Lock accident (`пРИВЕТ` -> `Привет`).
//!
//! All-caps words are left alone because they may be acronyms or emphasis.

/// Return the repaired word, or `None` when the capitalization is already
/// consistent or ambiguous.
pub fn fix_capitalization(word: &str) -> Option<String> {
    let chars: Vec<char> = word.chars().collect();
    if chars.len() < 3 || !chars.iter().all(|c| c.is_alphabetic()) {
        return None;
    }

    if is_caps_lock_accident(word) {
        return Some(title_case(&chars));
    }

    // Duplicated capital: `ПРивет`. Three-letter words are left alone:
    // `СПб` and `МГц` are abbreviations, not typing accidents.
    if chars.len() >= 4
        && chars[0].is_uppercase()
        && chars[1].is_uppercase()
        && chars[2].is_lowercase()
    {
        let mut out = String::with_capacity(word.len());
        out.push(chars[0]);
        out.extend(chars[1].to_lowercase());
        out.extend(&chars[2..]);
        return Some(out);
    }

    None
}

/// Whether the word has the Caps Lock signature: a lower-case first letter
/// followed by upper case only.
///
/// This signature is unambiguous enough to repair in place, before any layout
/// switch: Punto fixes `gHBDTN` to `Ghbdtn`, it does not reinterpret it.
pub fn is_caps_lock_accident(word: &str) -> bool {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_lowercase() {
        return false;
    }
    let rest: Vec<char> = chars.collect();
    rest.len() >= 2
        && rest.iter().all(|c| c.is_alphabetic())
        && rest.iter().filter(|c| c.is_uppercase()).count() >= 2
        && rest.iter().all(|c| c.is_uppercase())
}

fn title_case(chars: &[char]) -> String {
    let mut out = String::with_capacity(chars.len());
    out.extend(chars[0].to_uppercase());
    for c in &chars[1..] {
        out.extend(c.to_lowercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixes_a_duplicated_capital() {
        assert_eq!(fix_capitalization("ПРивет").as_deref(), Some("Привет"));
        assert_eq!(fix_capitalization("WOrd").as_deref(), Some("Word"));
    }

    #[test]
    fn fixes_a_caps_lock_accident() {
        assert_eq!(fix_capitalization("пРИВЕТ").as_deref(), Some("Привет"));
        assert_eq!(fix_capitalization("hELLO").as_deref(), Some("Hello"));
    }

    #[test]
    fn leaves_ambiguous_words_alone() {
        assert_eq!(fix_capitalization("ПРИВЕТ"), None);
        assert_eq!(fix_capitalization("МГУ"), None);
        assert_eq!(fix_capitalization("СПб"), None);
        assert_eq!(fix_capitalization("МГц"), None);
        assert_eq!(fix_capitalization("iPhone"), None);
        assert_eq!(fix_capitalization("eBay"), None);
        assert_eq!(fix_capitalization("Привет"), None);
        assert_eq!(fix_capitalization("hello"), None);
    }

    #[test]
    fn ignores_non_alphabetic_tokens() {
        assert_eq!(fix_capitalization("ПРи2"), None);
        assert_eq!(fix_capitalization("AB"), None);
    }
}
