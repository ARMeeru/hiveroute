//! Task classification for HiveRoute.
//!
//! Two classifiers share one output type: a fast, deterministic
//! [`RuleClassifier`] and a [`LocalLlmClassifier`] that validates strict JSON
//! from a local model and falls back to the rules when anything goes wrong.
//! [`evaluate`] scores the rules against the labeled set in `fixtures/tasks`.

mod error;
mod eval;
mod llm;
mod rules;
mod types;

pub use error::ClassifierError;
pub use eval::{evaluate, load_eval_set, EvalExpected, EvalFailure, EvalReport, EvalTask};
pub use llm::{
    parse_llm_json, LlmBackend, LlmClassification, LocalLlmClassifier, OpenAiCompatBackend,
    SYSTEM_PROMPT,
};
pub use rules::RuleClassifier;
pub use types::{Classification, ClassificationSource, Risk, TaskType};
