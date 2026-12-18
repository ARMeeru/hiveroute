use std::sync::{Arc, Mutex};

use hive_classifier::{
    parse_llm_json, ClassifierError, LlmBackend, LocalLlmClassifier, OpenAiCompatBackend, Risk,
    RuleClassifier, TaskType,
};

#[derive(Clone)]
struct FakeBackend {
    response: Result<String, String>,
    calls: Arc<Mutex<Vec<(u64, String)>>>,
}

impl FakeBackend {
    fn ok(response: &str) -> Self {
        Self {
            response: Ok(response.to_string()),
            calls: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn err(message: &str) -> Self {
        Self {
            response: Err(message.to_string()),
            calls: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl LlmBackend for FakeBackend {
    fn complete(
        &self,
        system: &str,
        _user: &str,
        timeout_ms: u64,
    ) -> Result<String, ClassifierError> {
        self.calls
            .lock()
            .unwrap()
            .push((timeout_ms, system.to_string()));
        match &self.response {
            Ok(value) => Ok(value.clone()),
            Err(message) => Err(ClassifierError::Backend(message.clone())),
        }
    }
}

fn valid_json() -> &'static str {
    r#"{"complexity":4,"needs_deep_reasoning":true,"task_type":"bug_fix","risks":["architecture","performance"]}"#
}

#[test]
fn parses_valid_json() {
    let parsed = parse_llm_json(valid_json()).unwrap();
    assert_eq!(parsed.complexity, 4);
    assert!(parsed.needs_deep_reasoning);
    assert_eq!(parsed.task_type, TaskType::BugFix);
    assert_eq!(parsed.risks, vec![Risk::Architecture, Risk::Performance]);
}

#[test]
fn trims_surrounding_whitespace_only() {
    let raw = format!("\n  {}\t\n", valid_json());
    assert!(parse_llm_json(&raw).is_ok());
}

#[test]
fn rejects_invalid_responses() {
    let cases = [
        "",
        "   ",
        "Here is the classification: {\"complexity\":3,\"needs_deep_reasoning\":false,\"task_type\":\"feature\",\"risks\":[]}",
        "```json\n{\"complexity\":3,\"needs_deep_reasoning\":false,\"task_type\":\"feature\",\"risks\":[]}\n```",
        "not json",
        r#"{"complexity":3,"needs_deep_reasoning":false,"task_type":"feature"}"#,
        r#"{"complexity":3,"needs_deep_reasoning":false,"task_type":"feature","risks":[],"extra":1}"#,
        r#"{"complexity":0,"needs_deep_reasoning":false,"task_type":"feature","risks":[]}"#,
        r#"{"complexity":6,"needs_deep_reasoning":false,"task_type":"feature","risks":[]}"#,
        r#"{"complexity":3.5,"needs_deep_reasoning":false,"task_type":"feature","risks":[]}"#,
        r#"{"complexity":"3","needs_deep_reasoning":false,"task_type":"feature","risks":[]}"#,
        r#"{"complexity":3,"needs_deep_reasoning":"no","task_type":"feature","risks":[]}"#,
        r#"{"complexity":3,"needs_deep_reasoning":false,"task_type":"unknown","risks":[]}"#,
        r#"{"complexity":3,"needs_deep_reasoning":false,"task_type":"feature","risks":["unknown"]}"#,
        r#"{"complexity":3,"needs_deep_reasoning":false,"task_type":"feature","risks":"security"}"#,
        "[]",
        "null",
    ];
    for case in cases {
        assert!(
            parse_llm_json(case).is_err(),
            "expected rejection for: {case:?}"
        );
    }
}

#[test]
fn valid_backend_response_is_used() {
    let backend = FakeBackend::ok(valid_json());
    let calls = backend.calls.clone();
    let classifier = LocalLlmClassifier::new(Box::new(backend), RuleClassifier::new(), 1234);
    let result = classifier.classify("Fix the race in shutdown", &["scheduler.rs".to_string()]);
    assert_eq!(
        result.source,
        hive_classifier::ClassificationSource::LocalLlm
    );
    assert_eq!(result.complexity, 4);
    assert_eq!(result.task_type, TaskType::BugFix);
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, 1234, "backend must receive the timeout");
    assert!(
        calls[0].1.to_lowercase().contains("json"),
        "system prompt should request JSON: {}",
        calls[0].1
    );
}

#[test]
fn backend_error_falls_back_to_rules() {
    let classifier = LocalLlmClassifier::new(
        Box::new(FakeBackend::err("connection refused")),
        RuleClassifier::new(),
        500,
    );
    let result = classifier.classify("Fix the crash on empty input", &[]);
    assert_eq!(
        result.source,
        hive_classifier::ClassificationSource::RulesFallback
    );
    assert_eq!(result.task_type, TaskType::BugFix);
    assert!(
        result
            .reasons
            .iter()
            .any(|r| r.to_lowercase().contains("fallback")),
        "reasons should mention fallback: {:?}",
        result.reasons
    );
}

#[test]
fn invalid_json_falls_back_to_rules() {
    let classifier = LocalLlmClassifier::new(
        Box::new(FakeBackend::ok("I think this is a feature")),
        RuleClassifier::new(),
        500,
    );
    let result = classifier.classify("Add a new export command", &[]);
    assert_eq!(
        result.source,
        hive_classifier::ClassificationSource::RulesFallback
    );
    assert_eq!(result.task_type, TaskType::Feature);
}

#[test]
fn openai_compat_backend_is_constructible() {
    let _backend = OpenAiCompatBackend::new(
        "http://127.0.0.1:1/v1".to_string(),
        "local-model".to_string(),
        None,
    );
    let _with_key = OpenAiCompatBackend::new(
        "http://127.0.0.1:1/v1".to_string(),
        "local-model".to_string(),
        Some("not-a-real-key".to_string()),
    );
}
