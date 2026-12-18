//! Local-LLM classifier with strict JSON validation and rule-based fallback.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::ClassifierError;
use crate::rules::RuleClassifier;
use crate::types::{Classification, ClassificationSource, Risk, TaskType};

/// A minimal text-completion backend.
pub trait LlmBackend: Send + Sync {
    fn complete(
        &self,
        system: &str,
        user: &str,
        timeout_ms: u64,
    ) -> Result<String, ClassifierError>;
}

/// The strict shape a local LLM is allowed to return.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LlmClassification {
    pub complexity: u8,
    pub needs_deep_reasoning: bool,
    pub task_type: TaskType,
    pub risks: Vec<Risk>,
}

/// Parse and validate a raw LLM response.
///
/// Only a pure JSON object is accepted: surrounding whitespace is trimmed, but
/// markdown fences or prose around the object are rejected. Missing or extra
/// keys, wrong types, unknown enum values and out-of-range complexity all fail.
pub fn parse_llm_json(raw: &str) -> Result<LlmClassification, ClassifierError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ClassifierError::InvalidResponse(
            "empty response".to_string(),
        ));
    }
    let parsed: LlmClassification = serde_json::from_str(trimmed)
        .map_err(|err| ClassifierError::InvalidResponse(format!("invalid JSON: {err}")))?;
    if !(1..=5).contains(&parsed.complexity) {
        return Err(ClassifierError::InvalidResponse(format!(
            "complexity {} is out of range 1..=5",
            parsed.complexity
        )));
    }
    Ok(parsed)
}

/// Instructions sent to the local model.
pub const SYSTEM_PROMPT: &str = r#"You classify software and creative tasks for a coding orchestrator.
Reply with ONE strict JSON object and nothing else. No markdown, no prose, no extra keys.
Schema:
{
  "complexity": <integer 1..5>,
  "needs_deep_reasoning": <true|false>,
  "task_type": <"bug_fix"|"feature"|"refactor"|"tests"|"docs"|"blender"|"photoshop"|"research"|"mechanical"|"security"|"other">,
  "risks": <array of "security"|"architecture"|"ui_visual"|"domain_tool"|"data_loss"|"performance"|"dependency">
}
Complexity 1 is a trivial edit, 5 is a deep cross-cutting change. Set needs_deep_reasoning when the task needs careful reasoning about concurrency, architecture, algorithms, security or performance."#;

/// Rules plus an optional local model, with a deterministic fallback.
pub struct LocalLlmClassifier {
    backend: Box<dyn LlmBackend>,
    rules: RuleClassifier,
    timeout_ms: u64,
}

impl LocalLlmClassifier {
    pub fn new(backend: Box<dyn LlmBackend>, rules: RuleClassifier, timeout_ms: u64) -> Self {
        Self {
            backend,
            rules,
            timeout_ms,
        }
    }

    pub fn classify(&self, prompt: &str, files: &[String]) -> Classification {
        let user = build_user_prompt(prompt, files);
        match self.backend.complete(SYSTEM_PROMPT, &user, self.timeout_ms) {
            Ok(raw) => match parse_llm_json(&raw) {
                Ok(parsed) => Classification {
                    complexity: parsed.complexity,
                    needs_deep_reasoning: parsed.needs_deep_reasoning,
                    task_type: parsed.task_type,
                    risks: parsed.risks,
                    source: ClassificationSource::LocalLlm,
                    reasons: vec!["classified by local LLM backend".to_string()],
                },
                Err(err) => self.fallback(prompt, files, &format!("invalid response: {err}")),
            },
            Err(err) => self.fallback(prompt, files, &format!("backend failed: {err}")),
        }
    }

    fn fallback(&self, prompt: &str, files: &[String], reason: &str) -> Classification {
        let mut classification = self.rules.classify(prompt, files);
        classification.source = ClassificationSource::RulesFallback;
        classification
            .reasons
            .push(format!("rules fallback used: {reason}"));
        classification
    }
}

fn build_user_prompt(prompt: &str, files: &[String]) -> String {
    let files = if files.is_empty() {
        "(none)".to_string()
    } else {
        files.join("\n")
    };
    format!("Task prompt:\n{prompt}\n\nFiles:\n{files}")
}

/// OpenAI-compatible chat-completions backend built on `ureq`.
pub struct OpenAiCompatBackend {
    base_url: String,
    model: String,
    api_key: Option<String>,
}

impl OpenAiCompatBackend {
    pub fn new(base_url: String, model: String, api_key: Option<String>) -> Self {
        Self {
            base_url,
            model,
            api_key,
        }
    }
}

impl LlmBackend for OpenAiCompatBackend {
    fn complete(
        &self,
        system: &str,
        user: &str,
        timeout_ms: u64,
    ) -> Result<String, ClassifierError> {
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_millis(timeout_ms))
            .build();
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let body = serde_json::json!({
            "model": self.model,
            "temperature": 0,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user}
            ]
        });

        let mut request = agent.post(&url);
        if let Some(api_key) = &self.api_key {
            request = request.set("Authorization", &format!("Bearer {api_key}"));
        }

        let response = request
            .send_json(body)
            .map_err(|err| ClassifierError::Backend(format!("request failed: {err}")))?;
        let value: serde_json::Value = response
            .into_json()
            .map_err(|err| ClassifierError::Backend(format!("invalid JSON response: {err}")))?;
        value
            .pointer("/choices/0/message/content")
            .and_then(|content| content.as_str())
            .map(|content| content.to_string())
            .ok_or_else(|| {
                ClassifierError::Backend("response missing choices[0].message.content".to_string())
            })
    }
}
