//! Learning feedback shared by the desktop shells: rule suggestions after
//! repeated undos and yes/no prompts for repeated unknown words.

use std::process::{Child, Command, Stdio};

use retype_agent::Agent;
use retype_config::suggestions::Suggestions;
use retype_config::{Config, UiLanguage};
use retype_core::learning::Suggestion;

/// A pending yes/no dialog offering a repeated word for the dictionary.
pub struct WordOffer {
    child: Child,
    word: String,
    language: String,
}

/// Record a repeated-undo suggestion and tell the user how to accept it.
pub fn offer_suggestion(suggestion: &Suggestion) {
    let mut list = Suggestions::load();
    if list.add(&suggestion.token) {
        let _ = list.save();
    }
    let program = retype_update::program_name();
    eprintln!(
        "retype: suggestion: `{}` keeps switching; run `{program} suggestions accept {}` \
         to stop switching it",
        suggestion.token, suggestion.token
    );
}

/// Localized prompt shown when a word is typed often enough to be learned.
pub fn word_offer_prompt(word: &str, language: &str, language_ui: UiLanguage) -> String {
    let threshold = retype_core::learning::DEFAULT_WORD_THRESHOLD;
    match language_ui {
        UiLanguage::Ru => {
            let lang_name = match language {
                "ru" => "русской".to_string(),
                "en" => "английской".to_string(),
                other => format!("«{other}»"),
            };
            format!(
                "Слово «{word}» встречалось {threshold} раз. Добавить его в словарь \
                 {lang_name} раскладки, чтобы автопереключение лучше подходило под ваш стиль?"
            )
        }
        UiLanguage::En => {
            let lang_name = match language {
                "ru" => "Russian".to_string(),
                "en" => "English".to_string(),
                other => other.to_string(),
            };
            format!(
                "«{word}» was typed {threshold} times. Add it to the {lang_name} \
                 dictionary so auto-switching better matches your style?"
            )
        }
    }
}

impl WordOffer {
    /// Ask whether to learn `word`; `None` when no dialog could be started.
    pub fn spawn(word: String, language: String, config: &Config) -> Option<Self> {
        let text = word_offer_prompt(&word, &language, config.ui_language);
        let exe = std::env::current_exe().ok()?;
        let mut command = Command::new(exe);
        command
            .arg("--ui-confirm")
            .env(
                "RETYPE_UI_LANG",
                match config.ui_language {
                    UiLanguage::Ru => "ru",
                    UiLanguage::En => "en",
                },
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        crate::hide_console(&mut command);
        let mut child = command.spawn().ok()?;
        {
            use std::io::Write as _;
            if let Some(mut stdin) = child.stdin.take() {
                if stdin.write_all(text.as_bytes()).is_err() {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
        Some(Self {
            child,
            word,
            language,
        })
    }

    /// Check the answer: a Yes adds the word to the user dictionary.
    pub fn poll(mut self, agent: &mut Agent) -> Option<Self> {
        match self.child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    match retype_config::words::add(&self.language, &self.word) {
                        Ok(_) => {
                            let _ = agent.learn_word(&self.word);
                        }
                        Err(error) => eprintln!("retype: cannot save the word: {error}"),
                    }
                }
                None
            }
            _ => Some(self),
        }
    }
}

/// Process any pending rule suggestion and poll an open learn-word dialog.
pub fn handle_learning(agent: &mut Agent, config: &Config, offer: &mut Option<WordOffer>) {
    if let Some(suggestion) = agent.take_suggestion() {
        offer_suggestion(&suggestion);
    }
    if let Some(pending) = offer.take() {
        *offer = pending.poll(agent);
    }
    if offer.is_some() {
        return;
    }
    let Some(word) = agent.take_learnable_word() else {
        return;
    };
    let language = agent.active_language().unwrap_or_default();
    match WordOffer::spawn(word.clone(), language.clone(), config) {
        Some(pending) => *offer = Some(pending),
        None => {
            let program = retype_update::program_name();
            eprintln!(
                "retype: `{word}` repeats often; run `{program} words add {word} {language}` \
                 to teach it"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_offer_prompt_is_localized() {
        let en = word_offer_prompt("hello", "en", UiLanguage::En);
        assert!(en.contains("hello"), "{en}");
        assert!(en.contains("English"), "{en}");
        let ru = word_offer_prompt("привет", "ru", UiLanguage::Ru);
        assert!(ru.contains("привет"), "{ru}");
        assert!(ru.contains("русской"), "{ru}");
    }
}
