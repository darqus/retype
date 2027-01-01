//! Platform-neutral CLI commands shared by the Windows and macOS shells.

use std::io;
use std::path::Path;
use std::process::ExitCode;

use retype_config::suggestions::Suggestions;
use retype_config::Config;

/// Ask a yes/no question on the terminal; `--yes`/`yes` skips the prompt.
pub fn confirm(args: &[String], prompt: &str) -> bool {
    if args.iter().any(|arg| arg == "--yes" || arg == "yes") {
        return true;
    }
    use std::io::Write as _;
    println!("{prompt}\nContinue? [y/N]");
    let _ = io::stdout().flush();
    let mut answer = String::new();
    if io::stdin().read_line(&mut answer).is_err() {
        return false;
    }
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

/// Write a text file with user-only permissions where the OS supports them.
pub fn write_private(path: &str, text: &str) -> io::Result<()> {
    use std::io::Write as _;

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// List built-in and user layout definitions (`layouts list`).
pub fn run_layouts_command(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("list") | None => {
            let (layouts, errors) = retype_config::layouts::load_layouts();
            for layout in layouts {
                println!(
                    "{}: {} [{}] ({} keys)",
                    layout.id,
                    layout.name,
                    layout.language,
                    layout.key_count()
                );
            }
            for error in errors {
                eprintln!("retype: {error}");
            }
            if let Some(dir) = retype_config::layouts::layouts_dir() {
                println!("layout files: {}", dir.display());
            }
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("retype: unknown layouts action `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// List, accept, or dismiss learning suggestions (`suggestions`).
pub fn run_suggestions_command(args: &[String], path: Option<&Path>) -> ExitCode {
    let mut list = Suggestions::load();
    match args.first().map(String::as_str) {
        Some("list") | None => {
            if list.is_empty() {
                println!("no suggestions");
            }
            for item in list.items() {
                println!("{item}");
            }
            ExitCode::SUCCESS
        }
        Some("accept") => {
            let Some(word) = args.get(1) else {
                eprintln!("retype: `suggestions accept` needs a word");
                return ExitCode::FAILURE;
            };
            if !list.remove(word) {
                eprintln!("retype: `{word}` is not a pending suggestion");
                return ExitCode::FAILURE;
            }
            let mut config = match Config::load(path) {
                Ok(config) => config,
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            };
            if let Err(error) = config.set("no-switch", word) {
                eprintln!("retype: {error}");
                return ExitCode::FAILURE;
            }
            if let Err(error) = config.save(path) {
                eprintln!("retype: {error}");
                return ExitCode::FAILURE;
            }
            if let Err(error) = list.save() {
                eprintln!("retype: {error}");
                return ExitCode::FAILURE;
            }
            println!("accepted: {word}");
            ExitCode::SUCCESS
        }
        Some("dismiss") => {
            let Some(word) = args.get(1) else {
                eprintln!("retype: `suggestions dismiss` needs a word");
                return ExitCode::FAILURE;
            };
            if !list.remove(word) {
                eprintln!("retype: `{word}` is not a pending suggestion");
                return ExitCode::FAILURE;
            }
            if let Err(error) = list.save() {
                eprintln!("retype: {error}");
                return ExitCode::FAILURE;
            }
            println!("dismissed: {word}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("retype: unknown suggestions command `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// List, add, or remove learned words (`words`).
pub fn run_words_command(args: &[String], path: Option<&Path>) -> ExitCode {
    let config = Config::load(path).unwrap_or_default();
    let (layouts, _) = retype_config::layouts::load_layouts();
    let language_of = |id: &str| {
        layouts
            .iter()
            .find(|layout| layout.id == id)
            .map(|layout| layout.language.clone())
            .unwrap_or_else(|| id.to_string())
    };
    let default_language = |word: &str| {
        if !word.is_ascii() {
            language_of(&config.layout_b)
        } else {
            language_of(&config.layout_a)
        }
    };
    match args.first().map(String::as_str) {
        Some("list") | None => {
            let all = retype_config::words::list_all();
            if all.is_empty() {
                println!("no learned words");
            }
            for (language, words) in all {
                for word in words {
                    println!("{language}\t{word}");
                }
            }
            ExitCode::SUCCESS
        }
        Some("add") => {
            let Some(word) = args.get(1) else {
                eprintln!("retype: `words add` needs a word");
                return ExitCode::FAILURE;
            };
            let language = args
                .get(2)
                .cloned()
                .unwrap_or_else(|| default_language(word));
            match retype_config::words::add(&language, word) {
                Ok(true) => {
                    println!("learned: {language} {word}");
                    ExitCode::SUCCESS
                }
                Ok(false) => {
                    println!("already learned: {language} {word}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: cannot save the word: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("remove" | "rm") => {
            let Some(word) = args.get(1) else {
                eprintln!("retype: `words remove` needs a word");
                return ExitCode::FAILURE;
            };
            let language = args
                .get(2)
                .cloned()
                .unwrap_or_else(|| default_language(word));
            match retype_config::words::remove(&language, word) {
                Ok(true) => {
                    println!("forgot: {language} {word}");
                    ExitCode::SUCCESS
                }
                Ok(false) => {
                    println!("not learned: {language} {word}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: cannot save the word: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some(other) => {
            eprintln!("retype: unknown words command `{other}`; expected list, add, or remove");
            ExitCode::FAILURE
        }
    }
}

/// Verify the detector against the bundled and optional system dictionaries.
pub fn run_verify_command(path: Option<&Path>) -> ExitCode {
    let config = Config::load(path).unwrap_or_default();
    let detector = retype_config::dictionaries::detector_for_config(&config);
    let (layouts, _) = retype_config::layouts::load_layouts();
    let find = |id: &str| layouts.iter().find(|layout| layout.id == id).cloned();
    let (Some(a), Some(b)) = (find(&config.layout_a), find(&config.layout_b)) else {
        eprintln!(
            "retype: layout pair `{}`/`{}` not found",
            config.layout_a, config.layout_b
        );
        return ExitCode::FAILURE;
    };
    if a.id == b.id || a.key_count() != b.key_count() {
        eprintln!(
            "retype: layouts `{}` and `{}` cannot be paired",
            config.layout_a, config.layout_b
        );
        return ExitCode::FAILURE;
    }
    let pair = retype_core::layout::LayoutPair::new(a.clone(), b.clone());

    let Some(a_lang_idx) = detector.lang_index(&a.language) else {
        eprintln!("retype: detector has no model for `{}`", a.language);
        return ExitCode::FAILURE;
    };
    let Some(b_lang_idx) = detector.lang_index(&b.language) else {
        eprintln!("retype: detector has no model for `{}`", b.language);
        return ExitCode::FAILURE;
    };

    let mut failures = 0usize;
    let mut checked = 0usize;
    println!(
        "pair: {} ({}) <-> {} ({})",
        a.name, a.language, b.name, b.language
    );

    for (word_lang_idx, typed_layout, typed_lang_idx, word_layout) in [
        (b_lang_idx, &a, a_lang_idx, &b),
        (a_lang_idx, &b, b_lang_idx, &a),
    ] {
        for word in detector.models()[word_lang_idx].words() {
            if word.chars().count() < 1 || !word.chars().all(char::is_alphabetic) {
                continue;
            }
            let typed = match pair.convert_from(
                word,
                &word_layout.id,
                retype_core::layout::ConversionMode::Strict,
            ) {
                Some(t) => t,
                None => continue,
            };
            if typed == *word || !typed.chars().all(char::is_alphabetic) {
                continue;
            }
            if typed.chars().count() <= 2 && !detector.models()[word_lang_idx].has_core_word(word) {
                continue;
            }
            checked += 1;
            // A pair where both forms are real words (e.g. "here" / "руку")
            // is intentionally left alone by the detector.
            if detector.models()[typed_lang_idx].has_word(&typed)
                || detector.models()[typed_lang_idx].has_common_word(&typed)
            {
                continue;
            }
            if detector.decide(&typed, word, typed_lang_idx, word_lang_idx, true)
                != (retype_core::detect::Decision::Switch {
                    target: word_lang_idx,
                })
            {
                failures += 1;
                eprintln!("not switched: {typed} (want {word})");
            }
        }

        for word in detector.models()[typed_lang_idx].words() {
            if word.chars().count() < 1 || !word.chars().all(char::is_alphabetic) {
                continue;
            }
            let converted = match pair.convert_from(
                word,
                &typed_layout.id,
                retype_core::layout::ConversionMode::Text,
            ) {
                Some(c) => c,
                None => continue,
            };
            checked += 1;
            if detector.models()[word_lang_idx].has_word(&converted)
                || detector.models()[word_lang_idx].has_common_word(&converted)
            {
                continue;
            }
            if detector.decide(word, &converted, typed_lang_idx, word_lang_idx, true)
                == (retype_core::detect::Decision::Switch {
                    target: word_lang_idx,
                })
            {
                failures += 1;
                eprintln!("wrongly switched: {word} -> {converted}");
            }
        }
    }

    println!("verified {checked} words, {failures} failures");
    if failures == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yes_flag_confirms_without_prompt() {
        assert!(confirm(&["--yes".to_string()], "Continue?"));
        assert!(confirm(&["yes".to_string()], "Continue?"));
    }

    #[cfg(unix)]
    #[test]
    fn exported_files_are_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let path =
            std::env::temp_dir().join(format!("retype-cli-export-{}.conf", std::process::id()));
        let _ = std::fs::remove_file(&path);
        write_private(&path.to_string_lossy(), "version = 1\n").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        let _ = std::fs::remove_file(&path);
        assert_eq!(mode, 0o600);
    }
}
