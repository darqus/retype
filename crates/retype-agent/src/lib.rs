//! Platform-independent agent logic for Retype.
//!
//! This crate decides *whether* and *how* to act. OS backends provide the
//! primitives; the agent composes them into a safe replacement transaction,
//! application exclusions, and a guard against its own injected events.

pub mod agent;
pub mod clipboard;
pub mod exclusion;
pub mod layout_memory;
pub mod replacement;
pub mod selection;
pub mod synthetic;
pub mod text;

pub use agent::{is_editing_chord, Agent, AgentAction};
pub use exclusion::{ExclusionEntry, ExclusionKind, ExclusionSet};
pub use layout_memory::LayoutMemory;
pub use replacement::{
    ReplacementConfig, ReplacementExecutor, ReplacementOutcome, ReplacementRequest, SkipReason,
};
pub use selection::SelectionTool;
pub use synthetic::{KeySignature, SyntheticGuard};
