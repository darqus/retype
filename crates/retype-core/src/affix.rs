//! A subset of the Hunspell affix format.
//!
//! A Hunspell dictionary lists stems with flags, and the `.aff` file turns
//! them into inflected forms. Expanding every form costs a lot of memory
//! (Russian is about 1.4 million forms), so the model keeps the stems with
//! their flags and checks a candidate by stripping a matching affix instead.

use std::collections::HashMap;

/// One affix rule: `SFX/PFX flag strip add condition`.
#[derive(Clone, Debug)]
struct Rule {
    /// Bit of the affix flag, matching the dictionary entry's mask.
    flag: u64,
    prefix: bool,
    strip: String,
    add: String,
    condition: Vec<Token>,
}

/// One element of a Hunspell condition pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    /// `.`: any character.
    Any,
    /// A literal character.
    Char(char),
    /// `[abc]` or `[^abc]`, with optional `a-z` ranges.
    Class(bool, Vec<(char, char)>),
}

impl Token {
    fn matches(&self, c: char) -> bool {
        match self {
            Self::Any => true,
            Self::Char(expected) => *expected == c,
            Self::Class(negated, ranges) => {
                let inside = ranges.iter().any(|(low, high)| *low <= c && c <= *high);
                inside != *negated
            }
        }
    }
}

/// Parsed affix rules and the flag-to-bit mapping of one `.aff` file.
#[derive(Clone, Debug, Default)]
pub struct Affixes {
    rules: Vec<Rule>,
    /// Rule indices by the last character of a suffix `add`.
    suffix_buckets: HashMap<char, Vec<usize>>,
    /// Rule indices by the first character of a prefix `add`.
    prefix_buckets: HashMap<char, Vec<usize>>,
    /// Suffix and prefix rules whose `add` is empty.
    any_suffix: Vec<usize>,
    any_prefix: Vec<usize>,
    /// Bit of each affix flag character.
    flags: HashMap<char, u32>,
}

impl Affixes {
    /// Whether no rule was parsed.
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Assign (or reuse) the bit of one flag character.
    fn flag_bit(&mut self, flag: char) -> u64 {
        let next = self.flags.len() as u32;
        let bit = *self.flags.entry(flag).or_insert(next);
        1u64 << bit
    }

    /// Parse a Hunspell `.aff` file.
    pub fn parse(text: &str) -> Self {
        let mut affixes = Self::default();
        let lines: Vec<&str> = text.lines().collect();
        let mut index = 0;
        while index < lines.len() {
            let parts: Vec<&str> = lines[index].split_whitespace().collect();
            index += 1;
            if parts.len() < 4 || (parts[0] != "SFX" && parts[0] != "PFX") {
                continue;
            }
            let prefix = parts[0] == "PFX";
            let flag = parts[1].chars().next().unwrap_or('?');
            let count: usize = parts[3].parse().unwrap_or(0);
            let flag = affixes.flag_bit(flag);
            for _ in 0..count {
                while index < lines.len() && lines[index].trim().is_empty() {
                    index += 1;
                }
                let Some(line) = lines.get(index) else {
                    break;
                };
                index += 1;
                let rule_parts: Vec<&str> = line.split_whitespace().collect();
                if rule_parts.len() < 4 || rule_parts[0] != parts[0] {
                    continue;
                }
                let strip = rule_parts[2];
                let strip = if strip == "0" { "" } else { strip };
                let add = rule_parts[3].split('/').next().unwrap_or("");
                let add = if add == "0" { "" } else { add };
                let condition = rule_parts
                    .get(4)
                    .map(|condition| parse_condition(condition))
                    .unwrap_or_default();
                let rule_index = affixes.rules.len();
                affixes.rules.push(Rule {
                    flag,
                    prefix,
                    strip: strip.to_string(),
                    add: add.to_string(),
                    condition,
                });
                match add.chars().next() {
                    None if prefix => affixes.any_prefix.push(rule_index),
                    None => affixes.any_suffix.push(rule_index),
                    Some(first) if prefix => affixes
                        .prefix_buckets
                        .entry(first)
                        .or_default()
                        .push(rule_index),
                    Some(first) => {
                        let last = add.chars().last().unwrap_or(first);
                        affixes
                            .suffix_buckets
                            .entry(last)
                            .or_default()
                            .push(rule_index);
                    }
                }
            }
        }
        affixes
    }

    /// Dictionary entries as `(word, flag mask)`, lowercased.
    ///
    /// The first line of a Hunspell `.dic` is the entry count and is skipped.
    pub fn dictionary(&mut self, text: &str) -> Vec<(String, u64)> {
        let mut entries = Vec::new();
        for (index, raw) in text.lines().enumerate() {
            let line = raw.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if index == 0 && line.parse::<usize>().is_ok() {
                continue;
            }
            // Morphological fields follow the word after a tab or space.
            let line = line.split_whitespace().next().unwrap_or(line);
            let (word, flags) = match line.split_once('/') {
                Some((word, flags)) => (word, flags),
                None => (line, ""),
            };
            if word.is_empty() || word.chars().any(char::is_whitespace) {
                continue;
            }
            let mut mask = 0u64;
            for flag in flags.chars() {
                if let Some(bit) = self.flags.get(&flag) {
                    mask |= 1u64 << bit;
                }
            }
            entries.push((word.to_lowercase(), mask));
        }
        entries
    }

    /// Whether `word` is a flagged stem with an affix applied.
    ///
    /// `has_stem` answers whether the dictionary contains the stem with the
    /// given flag bit.
    pub fn contains(&self, word: &str, has_stem: impl Fn(&str, u64) -> bool) -> bool {
        let check = |rule: &Rule| -> bool {
            if rule.prefix {
                let Some(rest) = word.strip_prefix(rule.add.as_str()) else {
                    return false;
                };
                let stem = format!("{}{rest}", rule.strip);
                matches_start(&rule.condition, &stem) && has_stem(&stem, rule.flag)
            } else {
                let Some(rest) = word.strip_suffix(rule.add.as_str()) else {
                    return false;
                };
                let stem = format!("{rest}{}", rule.strip);
                matches_end(&rule.condition, &stem) && has_stem(&stem, rule.flag)
            }
        };
        let first = word.chars().next();
        let last = word.chars().last();
        for (bucket, rules) in [(last, &self.suffix_buckets), (first, &self.prefix_buckets)] {
            if let Some(indices) = bucket.and_then(|c| rules.get(&c)) {
                for &index in indices {
                    if check(&self.rules[index]) {
                        return true;
                    }
                }
            }
        }
        for &index in self.any_suffix.iter().chain(&self.any_prefix) {
            if check(&self.rules[index]) {
                return true;
            }
        }
        false
    }
}

/// Parse a Hunspell condition pattern.
fn parse_condition(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '.' => {
                tokens.push(Token::Any);
                index += 1;
            }
            '[' => {
                let mut end = index + 1;
                let negated = chars.get(end) == Some(&'^');
                if negated {
                    end += 1;
                }
                let mut ranges = Vec::new();
                while end < chars.len() && chars[end] != ']' {
                    let low = chars[end];
                    if chars.get(end + 1) == Some(&'-') && chars.get(end + 2) != Some(&']') {
                        ranges.push((low, chars[end + 2]));
                        end += 3;
                    } else {
                        ranges.push((low, low));
                        end += 1;
                    }
                }
                tokens.push(Token::Class(negated, ranges));
                index = end + 1;
            }
            c => {
                tokens.push(Token::Char(c));
                index += 1;
            }
        }
    }
    tokens
}

/// Match the pattern against the end of `text`.
fn matches_end(pattern: &[Token], text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    if pattern.len() > chars.len() {
        return false;
    }
    let start = chars.len() - pattern.len();
    pattern
        .iter()
        .zip(&chars[start..])
        .all(|(token, c)| token.matches(*c))
}

/// Match the pattern against the start of `text`.
fn matches_start(pattern: &[Token], text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    if pattern.len() > chars.len() {
        return false;
    }
    pattern
        .iter()
        .zip(chars.iter())
        .all(|(token, c)| token.matches(*c))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AFF: &str = "\
SFX A Y 2
SFX A 0 s [^sy]
SFX A y ies [^aeiou]y

PFX B Y 1
PFX B 0 un .
";

    const DIC: &str = "\
3
cat/AB
city/A
happy/B
";

    fn affixes() -> Affixes {
        Affixes::parse(AFF)
    }

    #[test]
    fn parses_rules_and_flags() {
        let affixes = affixes();
        assert!(!affixes.is_empty());
        assert_eq!(affixes.rules.len(), 3);
    }

    #[test]
    fn dictionary_keeps_flags() {
        let mut affixes = affixes();
        let entries = affixes.dictionary(DIC);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].0, "cat");
        assert_ne!(entries[0].1, 0);
    }

    #[test]
    fn checks_inflected_forms() {
        let mut affixes = affixes();
        let entries = affixes.dictionary(DIC);
        let has_stem = |stem: &str, flag: u64| {
            entries
                .iter()
                .any(|(word, mask)| word == stem && mask & flag != 0)
        };
        assert!(affixes.contains("cats", has_stem));
        assert!(affixes.contains("cities", has_stem));
        assert!(affixes.contains("unhappy", has_stem));
        assert!(!affixes.contains("cat", has_stem));
        assert!(!affixes.contains("citys", has_stem));
        assert!(!affixes.contains("dogs", has_stem));
    }

    #[test]
    fn condition_classes_and_ranges() {
        let pattern = parse_condition("[^a-c]y");
        assert!(matches_end(&pattern, "dzy"));
        assert!(!matches_end(&pattern, "acy"));
        let pattern = parse_condition("[a-z].");
        assert!(matches_end(&pattern, "qz"));
    }
}
