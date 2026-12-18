//! Labeled eval set loading and metrics for the rule classifier.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::ClassifierError;
use crate::rules::RuleClassifier;
use crate::types::{Risk, TaskType};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvalExpected {
    pub complexity: u8,
    pub needs_deep_reasoning: bool,
    pub task_type: TaskType,
    pub risks: Vec<Risk>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvalTask {
    pub id: String,
    pub prompt: String,
    #[serde(default)]
    pub files: Vec<String>,
    pub expected: EvalExpected,
    #[serde(default)]
    pub trap: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvalFailure {
    pub id: String,
    pub field: String,
    pub expected: String,
    pub actual: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvalReport {
    pub total: usize,
    pub complexity_exact: f64,
    pub complexity_within_one: f64,
    pub deep_accuracy: f64,
    pub task_type_accuracy: f64,
    pub trap_total: usize,
    pub trap_passed: usize,
    pub failures: Vec<EvalFailure>,
}

impl EvalReport {
    /// Gate used by CI and `hive eval`.
    pub fn passing_thresholds(&self) -> bool {
        self.total >= 60
            && self.complexity_exact >= 0.85
            && self.deep_accuracy >= 0.90
            && self.task_type_accuracy >= 0.85
            && self.trap_total > 0
            && (self.trap_passed as f64 / self.trap_total as f64) >= 0.80
    }
}

/// Load every `*.json` file in `dir`, sorted by path.
pub fn load_eval_set(dir: &Path) -> Result<Vec<EvalTask>, ClassifierError> {
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("json") {
            paths.push(path);
        }
    }
    paths.sort();

    let mut tasks = Vec::with_capacity(paths.len());
    for path in paths {
        let raw = std::fs::read_to_string(&path)?;
        let task: EvalTask = serde_json::from_str(&raw)?;
        tasks.push(task);
    }
    Ok(tasks)
}

fn ratio(count: usize, total: usize) -> f64 {
    if total == 0 {
        0.0
    } else {
        count as f64 / total as f64
    }
}

fn sorted_risks(risks: &[Risk]) -> Vec<Risk> {
    let mut sorted = risks.to_vec();
    sorted.sort_by_key(|risk| Risk::ALL.iter().position(|r| r == risk).unwrap_or(0));
    sorted.dedup();
    sorted
}

/// Score the classifier against the eval set. Deterministic for a fixed input.
pub fn evaluate(tasks: &[EvalTask], classifier: &RuleClassifier) -> EvalReport {
    let total = tasks.len();
    let mut complexity_exact = 0usize;
    let mut complexity_within_one = 0usize;
    let mut deep_correct = 0usize;
    let mut type_correct = 0usize;
    let mut trap_total = 0usize;
    let mut trap_passed = 0usize;
    let mut failures = Vec::new();

    for task in tasks {
        let actual = classifier.classify(&task.prompt, &task.files);
        let expected = &task.expected;

        let mut task_ok = true;

        if actual.complexity == expected.complexity {
            complexity_exact += 1;
        } else {
            task_ok = false;
            failures.push(EvalFailure {
                id: task.id.clone(),
                field: "complexity".to_string(),
                expected: expected.complexity.to_string(),
                actual: actual.complexity.to_string(),
            });
        }

        let distance = (actual.complexity as i16 - expected.complexity as i16).abs();
        if distance <= 1 {
            complexity_within_one += 1;
        } else {
            task_ok = false;
        }

        if actual.needs_deep_reasoning == expected.needs_deep_reasoning {
            deep_correct += 1;
        } else {
            task_ok = false;
            failures.push(EvalFailure {
                id: task.id.clone(),
                field: "needs_deep_reasoning".to_string(),
                expected: expected.needs_deep_reasoning.to_string(),
                actual: actual.needs_deep_reasoning.to_string(),
            });
        }

        if actual.task_type == expected.task_type {
            type_correct += 1;
        } else {
            task_ok = false;
            failures.push(EvalFailure {
                id: task.id.clone(),
                field: "task_type".to_string(),
                expected: expected.task_type.as_str().to_string(),
                actual: actual.task_type.as_str().to_string(),
            });
        }

        let expected_risks = sorted_risks(&expected.risks);
        let actual_risks = sorted_risks(&actual.risks);
        if expected_risks != actual_risks {
            task_ok = false;
            failures.push(EvalFailure {
                id: task.id.clone(),
                field: "risks".to_string(),
                expected: format!("{expected_risks:?}"),
                actual: format!("{actual_risks:?}"),
            });
        }

        if task.trap.is_some() {
            trap_total += 1;
            if task_ok {
                trap_passed += 1;
            }
        }
    }

    EvalReport {
        total,
        complexity_exact: ratio(complexity_exact, total),
        complexity_within_one: ratio(complexity_within_one, total),
        deep_accuracy: ratio(deep_correct, total),
        task_type_accuracy: ratio(type_correct, total),
        trap_total,
        trap_passed,
        failures,
    }
}
