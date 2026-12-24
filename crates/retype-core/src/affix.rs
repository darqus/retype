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
    /// Identifier of the affix flag (see [`FlagMode`]).
    flag: u32,
    prefix: bool,
    strip: String,
    add: String,
    condition: Vec<Token>,
}

/// How Hunspell encodes flag lists and rule headers (`FLAG` directive).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FlagMode {
    /// `FLAG UTF-8` (default): one character per flag.
    #[default]
    Char,
    /// `FLAG long`: two-character flags.
    Long,
    /// `FLAG num`: comma-separated decimal `u32` flags.
    Num,
    /// Unknown `FLAG` mode: refuse to build rules rather than misparse flags.
    Unsupported,
}

impl FlagMode {
    /// Identifier of a single flag header token.
    fn parse_header_flag(self, token: &str) -> Option<u32> {
        match self {
            Self::Char => {
                let mut chars = token.chars();
                let c = chars.next()?;
                chars.next().is_none().then_some(c as u32)
            }
            Self::Long => {
                let mut chars = token.chars();
                let first = chars.next()? as u32;
                let second = chars.next()? as u32;
                if chars.next().is_some() || first > 0xffff || second > 0xffff {
                    return None;
                }
                Some((first << 16) | second)
            }
            Self::Num => token.parse::<u32>().ok(),
            Self::Unsupported => None,
        }
    }

    /// Flag identifiers in a dictionary entry's flag string after `/`.
    fn parse_dic_flags(self, text: &str) -> Vec<u32> {
        let mut flags: Vec<u32> = match self {
            Self::Char => text.chars().map(|c| c as u32).collect(),
            Self::Long => {
                let chars: Vec<char> = text.chars().collect();
                let (pairs, _) = chars.as_chunks::<2>();
                pairs
                    .iter()
                    .filter_map(|pair| {
                        let first = pair[0] as u32;
                        let second = pair[1] as u32;
                        (first <= 0xffff && second <= 0xffff).then_some((first << 16) | second)
                    })
                    .collect()
            }
            Self::Num => text
                .split(',')
                .filter_map(|part| part.trim().parse::<u32>().ok())
                .collect(),
            Self::Unsupported => Vec::new(),
        };
        flags.sort_unstable();
        flags.dedup();
        flags
    }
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
    flag_mode: FlagMode,
}

impl Affixes {
    /// Whether no rule was parsed.
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Parse a Hunspell `.aff` file.
    pub fn parse(text: &str) -> Self {
        let mut affixes = Self::default();
        let lines: Vec<&str> = text.lines().collect();
        for raw in &lines {
            let line = raw.trim_start_matches('\u{feff}');
            let mut parts = line.split_whitespace();
            if parts.next() == Some("FLAG") {
                affixes.flag_mode = match parts.next() {
                    Some("UTF-8") | Some("utf-8") | Some("ASCII") => FlagMode::Char,
                    Some("long") => FlagMode::Long,
                    Some("num") => FlagMode::Num,
                    _ => FlagMode::Unsupported,
                };
            }
        }
        if affixes.flag_mode == FlagMode::Unsupported {
            return affixes;
        }
        let mut index = 0;
        while index < lines.len() {
            let parts: Vec<&str> = lines[index]
                .trim_start_matches('\u{feff}')
                .split_whitespace()
                .collect();
            index += 1;
            if parts.len() < 4 || (parts[0] != "SFX" && parts[0] != "PFX") {
                continue;
            }
            let prefix = parts[0] == "PFX";
            // Never fall back to a first character for malformed flags: rules
            // of a malformed header are skipped while their lines are consumed.
            let flag = affixes.flag_mode.parse_header_flag(parts[1]);
            let count: usize = parts[3].parse().unwrap_or(0);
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
                let Some(flag) = flag else {
                    continue;
                };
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

    /// Dictionary entries as `(word, sorted flag ids)`, lowercased.
    ///
    /// The first line of a Hunspell `.dic` is the entry count and is skipped.
    pub fn dictionary(&mut self, text: &str) -> Vec<(String, Vec<u32>)> {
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
            let flags = self.flag_mode.parse_dic_flags(flags);
            entries.push((word.to_lowercase(), flags));
        }
        entries
    }

    /// Whether `word` is a flagged stem with an affix applied.
    ///
    /// `has_stem` answers whether the dictionary contains the stem with the
    /// given flag identifier.
    pub fn contains(&self, word: &str, has_stem: impl Fn(&str, u32) -> bool) -> bool {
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
        assert!(!entries[0].1.is_empty());
    }

    #[test]
    fn checks_inflected_forms() {
        let mut affixes = affixes();
        let entries = affixes.dictionary(DIC);
        let has_stem = |stem: &str, flag: u32| {
            entries
                .iter()
                .any(|(word, flags)| word == stem && flags.binary_search(&flag).is_ok())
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

    fn assert_rules_work(aff: &str, dic: &str, positive: &[&str], negative: &[&str]) {
        let mut affixes = Affixes::parse(aff);
        assert!(!affixes.is_empty());
        let entries = affixes.dictionary(dic);
        let has_stem = |stem: &str, flag: u32| {
            entries
                .iter()
                .any(|(word, flags)| word == stem && flags.binary_search(&flag).is_ok())
        };
        for word in positive {
            assert!(
                affixes.contains(word, has_stem),
                "expected affixed `{word}`"
            );
        }
        for word in negative {
            assert!(
                !affixes.contains(word, has_stem),
                "unexpected affixed `{word}`"
            );
        }
    }

    #[test]
    fn more_than_sixty_four_flags_never_alias_or_panic() {
        // 75 non-overlapping non-ASCII flags, including #0 and #64 far apart.
        let mut aff = String::new();
        for i in 0..75u32 {
            let flag = char::from_u32(0x100 + i).unwrap();
            aff.push_str(&format!("SFX {flag} Y 1\nSFX {flag} 0 x{i} .\n"));
        }
        let f0 = char::from_u32(0x100).unwrap();
        let f64 = char::from_u32(0x100 + 64).unwrap();
        let dic = format!("2\nalpha/{f0}\nbeta/{f64}\n");
        assert_rules_work(
            &aff,
            &dic,
            &["alphax0", "betax64"],
            &["alphax64", "betax0", "alphax1"],
        );

        // ASCII flags beyond 64 must not wrap around onto flag #0 either.
        let mut ascii_aff = String::new();
        for i in 0..70u32 {
            let flag = char::from_u32(33 + i).unwrap();
            ascii_aff.push_str(&format!("SFX {flag} Y 1\nSFX {flag} 0 n{i} .\n"));
        }
        let first_flag = '!';
        let flag_66 = char::from_u32(33 + 66).unwrap();
        assert_rules_work(
            &ascii_aff,
            &format!("2\none/{first_flag}\ntwo/{flag_66}\n"),
            &["onen0", "twon66"],
            &["onen66", "twon0"],
        );

        // Non-ASCII Cyrillic flags work by character, not byte.
        let aff = "SFX Я Y 1\nSFX Я 0 ы .\nSFX Ж Y 1\nSFX Ж 0 ё .\n";
        assert_rules_work(aff, "1\ndom/Я\n", &["domы"], &["domё"]);
    }

    #[test]
    fn flag_long_mode_parses_two_char_flags() {
        let aff = "\
FLAG long
SFX AA Y 1
SFX AA 0 s .
SFX AB Y 1
SFX AB 0 ed .
PFX BA Y 1
PFX BA 0 pre .
";
        assert_rules_work(
            aff,
            "3\ncat/AABB\ndog/AB\nbird/BA\n",
            &["cats", "doged", "prebird"],
            &["dogs", "cated", "catpre"],
        );
        // Malformed header flag length is refused cleanly without panicking.
        let bad = Affixes::parse("FLAG long\nSFX A Y 1\nSFX A 0 s .\n");
        assert!(bad.is_empty());
        assert!(!bad.contains("cats", |_, _| true));
    }

    #[test]
    fn flag_num_mode_parses_numeric_flags() {
        let aff = "\
FLAG num
SFX 123 Y 1
SFX 123 0 s/124 .
SFX 456 Y 1
SFX 456 0 ed .
PFX 1000 Y 1
PFX 1000 0 un .
";
        assert_rules_work(
            aff,
            "3\ncat/123,456\ndog/123\nhappy/1000\n",
            &["cats", "cated", "dogs", "unhappy"],
            &["doged", "uned"],
        );
        // Malformed numeric header is skipped cleanly, valid ones survive.
        assert_rules_work(
            "FLAG num\nSFX abc Y 1\nSFX abc 0 s .\nSFX 7 Y 1\nSFX 7 0 ed .\n",
            "1\ncat/7\n",
            &["cated"],
            &["cats"],
        );
    }

    #[test]
    fn unknown_flag_mode_refuses_affix_rules() {
        let affixes = Affixes::parse("FLAG weird\nSFX A Y 1\nSFX A 0 s .\n");
        assert!(affixes.is_empty());
    }

    #[test]
    fn real_en_gb_hunspell_loads_and_matches_inflections() {
        let (Ok(aff), Ok(dic)) = (
            std::fs::read_to_string("/usr/share/hunspell/en_GB.aff"),
            std::fs::read_to_string("/usr/share/hunspell/en_GB.dic"),
        ) else {
            // Dictionary not installed on this host.
            return;
        };
        let affixes = Affixes::parse(&aff);
        assert!(!affixes.is_empty(), "en_GB affix rules must parse");

        let mut model = crate::model::LanguageModel::from_text(
            "en",
            "[alphabet]\nabcdefghijklmnopqrstuvwxyz\n[words]\nhello\n",
        )
        .unwrap();
        model.extend_hunspell(&dic, &aff);
        assert!(model.has_word("hello"));
        assert!(model.has_word("colours"), "expected colours from en_GB");
        assert!(
            model.has_word("organisations"),
            "expected organisations from en_GB"
        );
        assert!(!model.has_word("zzqqxyplugh"));
    }
}
