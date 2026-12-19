//! Pure, platform-independent core for Retype.
//!
//! This crate contains no OS calls and no third-party dependencies. It owns
//! layout conversion, token buffering, plausibility detection, rules, and the
//! small decision engine that ties them together.

mod affix;
pub mod buffer;
pub mod caps;
pub mod detect;
pub mod diary;
pub mod engine;
pub mod escape;
pub mod history;
pub mod layout;
pub mod learning;
pub mod model;
pub mod rules;
pub mod snippets;
pub mod text_tools;

pub use buffer::{Token, TokenBuffer};
pub use detect::{Decision, Detector, DetectorConfig};
pub use engine::{Engine, EngineAction};
pub use layout::{
    default_pair, english_layout, russian_layout, ukrainian_layout, ConversionMode, KeySlot,
    Layout, LayoutPair,
};
pub use model::{english_model, russian_model, LanguageModel, ModelError};
pub use rules::{MatchMode, Rule, RuleAction, RuleSet};

/// Common imports for applications and examples.
pub mod prelude {
    pub use crate::buffer::{Token, TokenBuffer};
    pub use crate::detect::{Decision, Detector, DetectorConfig};
    pub use crate::engine::{Engine, EngineAction};
    pub use crate::layout::{
        default_pair, english_layout, russian_layout, ukrainian_layout, ConversionMode, KeySlot,
        Layout, LayoutPair,
    };
    pub use crate::learning::{Learning, Suggestion};
    pub use crate::model::{english_model, russian_model, LanguageModel};
    pub use crate::rules::{MatchMode, Rule, RuleAction, RuleSet};
    pub use crate::snippets::{Snippet, SnippetSet};
}
