//! Loading of large system dictionaries for better detection.
//!
//! The bundled models are small on purpose. At startup the app supplements
//! them with the user's installed Hunspell dictionaries when available.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;

use retype_core::model::{bundled_model, LanguageModel};
use retype_core::prelude::*;

/// Detector for the configured layout pair.
///
/// Uses the layout pair's language tags and the per-language dictionary
/// paths from config. Falls back to the bundled en/ru pair when the
/// configured layouts are unavailable.
pub fn detector_for_config(config: &crate::Config) -> Detector {
    let (layouts, _) = crate::layouts::load_layouts();
    let mut languages = Vec::new();
    for id in [&config.layout_a, &config.layout_b] {
        if let Some(layout) = layouts.iter().find(|layout| layout.id == *id) {
            if !languages.iter().any(|l| l == &layout.language) {
                languages.push(layout.language.clone());
            }
        }
    }
    if languages.is_empty() {
        languages = vec!["en".to_string(), "ru".to_string()];
    }
    let mut paths: HashMap<String, String> = HashMap::new();
    for lang in &languages {
        if let Some(path) = config.dictionary_for(lang) {
            paths.insert(lang.clone(), path.to_string());
        }
    }
    let refs: Vec<&str> = languages.iter().map(String::as_str).collect();
    detector_for_languages(&refs, &paths)
}

/// Detector for an ordered list of language tags.
///
/// For each language, loads extra words from `paths[lang]` if present,
/// otherwise from built-in system dictionary locations. If no bundled model
/// exists for a language, that language is skipped.
pub fn detector_for_languages(languages: &[&str], paths: &HashMap<String, String>) -> Detector {
    let models = languages
        .iter()
        .filter_map(|lang| model_for_language(lang, paths.get(*lang).map(String::as_str)))
        .collect();
    Detector::new(models, retype_core::detect::DetectorConfig::default())
}

fn model_for_language(language: &str, custom_path: Option<&str>) -> Option<LanguageModel> {
    let Some(mut model) = load_model(language) else {
        eprintln!(
            "retype: no language model for `{language}`; \
             add ~/.config/retype/models/{language}.txt or use a bundled language"
        );
        return None;
    };
    let mut loaded = 0;
    if let Some(path) = custom_path {
        match extend_from_path(&mut model, Path::new(path)) {
            Ok(count) => loaded = count,
            Err(error) => eprintln!("retype: cannot load dictionary `{path}`: {error}"),
        }
    }
    if loaded == 0 {
        for path in system_paths(language) {
            if let Ok(count) = extend_from_path(&mut model, Path::new(&path)) {
                if count > 0 {
                    break;
                }
            }
        }
    }
    // Words the user taught, kept apart from the curated core words.
    model.extend_words(crate::words::load(language));
    Some(model)
}

/// Add a dictionary file to the model and return how many entries it added.
///
/// A Hunspell `.dic` with a sibling `.aff` brings its affix rules too, so
/// inflected forms are recognized without expanding them into memory.
fn extend_from_path(model: &mut LanguageModel, path: &Path) -> io::Result<usize> {
    let text = fs::read_to_string(path)?;
    let affix = (path.extension().and_then(|extension| extension.to_str()) == Some("dic"))
        .then(|| path.with_extension("aff"))
        .filter(|affix| affix.is_file())
        .and_then(|affix| fs::read_to_string(affix).ok());
    match affix {
        Some(affix) => Ok(model.extend_hunspell(&text, &affix)),
        None => {
            let words = words_from_text(&text);
            let count = words.len();
            model.extend_words(words);
            Ok(count)
        }
    }
}

/// Load a language model: user file overrides/extends availability, bundled is fallback.
fn load_model(language: &str) -> Option<LanguageModel> {
    if let Some(model) = load_user_model(language) {
        return Some(model);
    }
    bundled_model(language).cloned()
}

fn load_user_model(language: &str) -> Option<LanguageModel> {
    let dir = crate::default_path()?.parent()?.join("models");
    let path = dir.join(format!("{language}.txt"));
    let text = fs::read_to_string(path).ok()?;
    LanguageModel::from_text(language, &text).ok()
}

fn system_paths(language: &str) -> Vec<String> {
    let mut paths = Vec::new();
    match language {
        "en" => {
            paths.extend(ENGLISH_PATHS.iter().map(|s| (*s).to_string()));
        }
        "ru" => {
            paths.extend(RUSSIAN_PATHS.iter().map(|s| (*s).to_string()));
        }
        _ => {}
    }
    // Generic Hunspell locations: exact name, then locale variants like de_DE.dic.
    for dir in ["/usr/share/hunspell", "/usr/share/myspell/dicts"] {
        let exact = format!("{dir}/{language}.dic");
        if !paths.iter().any(|p| p == &exact) {
            paths.push(exact);
        }
        if let Ok(entries) = fs::read_dir(dir) {
            let mut candidates: Vec<String> = entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .filter(|name| {
                    let lower = name.to_ascii_lowercase();
                    lower.starts_with(&format!("{}_", language.to_ascii_lowercase()))
                        && lower.ends_with(".dic")
                })
                .map(|name| format!("{dir}/{name}"))
                .collect();
            candidates.sort();
            for candidate in candidates {
                if !paths.iter().any(|p| p == &candidate) {
                    paths.push(candidate);
                }
            }
        }
    }
    paths
}

/// Paths searched for installed English and Russian word lists.
const ENGLISH_PATHS: &[&str] = &[
    "/usr/share/hunspell/en_US.dic",
    "/usr/share/myspell/dicts/en_US.dic",
    "/usr/share/dict/words",
];
const RUSSIAN_PATHS: &[&str] = &[
    "/usr/share/hunspell/ru_RU.dic",
    "/usr/share/myspell/dicts/ru_RU.dic",
];

/// Load words from a Hunspell `.dic` file or a plain one-word-per-line list.
#[cfg(test)]
pub fn load_words(path: &Path) -> io::Result<Vec<String>> {
    Ok(words_from_text(&fs::read_to_string(path)?))
}

/// Parse a Hunspell `.dic` file or a plain one-word-per-line list.
fn words_from_text(text: &str) -> Vec<String> {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    let mut words = Vec::new();
    if first.trim().parse::<usize>().is_err() {
        words.extend(normalize(first));
    }
    for line in lines {
        words.extend(normalize(line));
    }
    words
}

fn normalize(line: &str) -> Option<String> {
    let word = line
        .trim()
        .trim_start_matches('\u{feff}')
        .split('/')
        .next()?
        .trim();
    if word.is_empty() || word.chars().any(char::is_whitespace) {
        return None;
    }
    Some(word.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("retype-dict-{}-{name}.dic", std::process::id()))
    }

    #[test]
    fn loads_hunspell_dictionary() {
        let path = temp("hunspell");
        fs::write(&path, "3\nпривет/ABC\nдела\nзвуки\n").unwrap();
        let words = load_words(&path).unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!(words, vec!["привет", "дела", "звуки"]);
    }

    #[test]
    fn loads_plain_word_list() {
        let path = temp("plain");
        fs::write(&path, "hello\nWorld\n").unwrap();
        let words = load_words(&path).unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!(words, vec!["hello", "world"]);
    }

    #[test]
    fn custom_dictionaries_are_loaded_into_the_detector() {
        let english = temp("custom-en");
        let russian = temp("custom-ru");
        fs::write(&english, "2\nhello\nworld\n").unwrap();
        fs::write(&russian, "2\nпривет\nмир\n").unwrap();
        let mut paths = HashMap::new();
        paths.insert("en".to_string(), english.to_str().unwrap().to_string());
        paths.insert("ru".to_string(), russian.to_str().unwrap().to_string());
        let detector = detector_for_languages(&["en", "ru"], &paths);
        let _ = fs::remove_file(&english);
        let _ = fs::remove_file(&russian);
        assert_eq!(detector.correct("hellp", 0), Some("hello".to_string()));
        assert_eq!(detector.correct("привит", 1), Some("привет".to_string()));
    }

    #[test]
    fn skips_lines_with_spaces() {
        let path = temp("spaces");
        fs::write(&path, "1\ntwo words\nok\n").unwrap();
        let words = load_words(&path).unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!(words, vec!["ok"]);
    }

    #[test]
    fn ltkf_sequence_decides_to_switch() {
        let mut agent = retype_agent::Agent::new_with_detector(
            retype_agent::ExclusionSet::default(),
            detector_for_languages(&["en", "ru"], &HashMap::new()),
        );
        agent.set_active_layout("en");
        for c in "ltkf".chars() {
            assert_eq!(
                agent.on_key(retype_platform::KeyEvent {
                    key: retype_platform::Key::Char(c),
                    pressed: true,
                    ctrl: false,
                    alt: false,
                    shift: false,
                    meta: false,
                }),
                retype_agent::AgentAction::None
            );
        }
        let action = agent.on_key(retype_platform::KeyEvent {
            key: retype_platform::Key::Char('&'),
            pressed: true,
            ctrl: false,
            alt: false,
            shift: true,
            meta: false,
        });
        match action {
            retype_agent::AgentAction::Switch {
                target_language,
                converted,
                ..
            } => {
                assert_eq!(target_language, "ru");
                assert_eq!(converted, "дела?");
            }
            other => panic!("expected switch, got {other:?}"),
        }
    }

    fn press(c: char) -> retype_platform::KeyEvent {
        let key = match c {
            ' ' => retype_platform::Key::Space,
            '\n' => retype_platform::Key::Enter,
            '\t' => retype_platform::Key::Tab,
            _ => retype_platform::Key::Char(c),
        };
        retype_platform::KeyEvent {
            key,
            pressed: true,
            ctrl: false,
            alt: false,
            shift: c.is_uppercase() || c == '&',
            meta: false,
        }
    }

    fn press_key(key: retype_platform::Key) -> retype_platform::KeyEvent {
        retype_platform::KeyEvent {
            key,
            pressed: true,
            ctrl: false,
            alt: false,
            shift: false,
            meta: false,
        }
    }

    fn new_agent() -> retype_agent::Agent {
        let mut agent = retype_agent::Agent::new_with_detector(
            retype_agent::ExclusionSet::default(),
            detector_for_languages(&["en", "ru"], &HashMap::new()),
        );
        agent.set_active_layout("en");
        agent
    }

    /// Type `text` and collect every `(typed, converted)` switch.
    fn type_text(agent: &mut retype_agent::Agent, text: &str) -> Vec<(String, String)> {
        let mut switches = Vec::new();
        for c in text.chars() {
            if let retype_agent::AgentAction::Switch {
                typed, converted, ..
            } = agent.on_key(press(c))
            {
                switches.push((typed, converted));
            }
        }
        switches
    }

    #[test]
    fn full_phrase_switches_every_token() {
        let mut agent = new_agent();
        assert_eq!(
            type_text(&mut agent, "ghbdtn rfr ltkf& "),
            [
                ("ghbdtn ".into(), "привет ".into()),
                ("rfr ".into(), "как ".into()),
                ("ltkf&".into(), "дела?".into()),
            ]
        );
    }

    #[test]
    fn correct_russian_is_left_alone_between_wrong_words() {
        let mut agent = new_agent();
        assert_eq!(
            type_text(&mut agent, "ghbdtn привет rfr "),
            [
                ("ghbdtn ".into(), "привет ".into()),
                ("rfr ".into(), "как ".into()),
            ]
        );
    }

    #[test]
    fn backspace_edits_before_the_decision() {
        let mut agent = new_agent();
        type_text(&mut agent, "ghbdtnx");
        agent.on_key(press_key(retype_platform::Key::Backspace));
        assert_eq!(
            type_text(&mut agent, " "),
            [("ghbdtn ".into(), "привет ".into())]
        );
    }

    #[test]
    fn punctuation_boundaries_are_converted() {
        let mut agent = new_agent();
        assert_eq!(
            type_text(&mut agent, "ghbdtn, ltkf& "),
            [
                ("ghbdtn, ".into(), "привет, ".into()),
                ("ltkf&".into(), "дела?".into()),
            ]
        );
    }

    #[test]
    fn caps_lock_signature_is_repaired() {
        let mut agent = new_agent();
        agent.set_active_layout("ru");
        assert_eq!(
            type_text(&mut agent, "пРИВЕТ "),
            [("пРИВЕТ ".into(), "Привет ".into())]
        );
    }

    #[test]
    fn common_russian_word_switches_without_system_dictionary() {
        use retype_core::detect::Decision;
        use retype_core::layout::{default_pair, ConversionMode};
        let detector = detector_for_languages(&["en", "ru"], &HashMap::new());
        let pair = default_pair();
        let typed = "hf,jnftn";
        let converted = pair
            .convert_from(typed, "en", ConversionMode::Strict)
            .unwrap();
        assert_eq!(converted, "работает");
        let en = detector.lang_index("en").unwrap();
        let ru = detector.lang_index("ru").unwrap();
        assert_eq!(
            detector.decide(typed, &converted, en, ru, true),
            Decision::Switch { target: ru }
        );
    }

    #[test]
    fn detector_has_both_languages() {
        let detector = detector_for_languages(&["en", "ru"], &HashMap::new());
        assert!(detector.lang_index("en").is_some());
        assert!(detector.lang_index("ru").is_some());
    }

    #[test]
    fn system_paths_include_generic_hunspell_candidates() {
        let paths = system_paths("de");
        assert!(paths.iter().any(|p| p == "/usr/share/hunspell/de.dic"));
        assert!(paths
            .iter()
            .any(|p| p.starts_with("/usr/share/myspell/dicts/de")));
    }

    #[test]
    fn ukrainian_pair_converts_wrong_layout() {
        use retype_core::layout::{english_layout, ukrainian_layout, LayoutPair};
        let mut agent = retype_agent::Agent::new_with_detector(
            retype_agent::ExclusionSet::default(),
            detector_for_languages(&["en", "uk"], &HashMap::new()),
        );
        agent.set_pair(LayoutPair::new(english_layout(), ukrainian_layout()));
        agent.set_active_layout("en");
        // "ghbdsn " is "привіт " typed on EN layout.
        assert_eq!(
            type_text(&mut agent, "ghbdsn "),
            [("ghbdsn ".into(), "привіт ".into())]
        );
    }
}
