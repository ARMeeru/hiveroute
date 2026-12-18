//! Domain and persistence models.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub created_at: String,
    pub updated_at: String,
    pub last_opened_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub project_id: String,
    pub thread_id: Option<String>,
    pub parent_task_id: Option<String>,
    pub title: String,
    pub prompt: String,
    pub role: String,
    pub status: String,
    pub priority: i64,
    pub urgent: bool,
    pub pinned_provider: Option<String>,
    pub pinned_model: Option<String>,
    pub pinned_effort: Option<String>,
    pub routing_mode: Option<String>,
    pub budget_pct: Option<f64>,
    pub attempts: i64,
    pub max_attempts: i64,
    pub created_at: String,
    pub updated_at: String,
    pub completed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTask {
    pub project_id: String,
    pub thread_id: Option<String>,
    pub parent_task_id: Option<String>,
    pub title: String,
    pub prompt: String,
    pub role: String,
    pub status: String,
    pub priority: i64,
    pub urgent: bool,
    pub pinned_provider: Option<String>,
    pub pinned_model: Option<String>,
    pub pinned_effort: Option<String>,
    pub routing_mode: Option<String>,
    pub budget_pct: Option<f64>,
    pub max_attempts: i64,
}

impl NewTask {
    pub fn simple(project_id: impl Into<String>, prompt: impl Into<String>) -> Self {
        let prompt = prompt.into();
        let title: String = prompt.chars().take(72).collect();
        Self {
            project_id: project_id.into(),
            thread_id: None,
            parent_task_id: None,
            title,
            prompt,
            role: "coder".into(),
            status: "queued".into(),
            priority: 0,
            urgent: false,
            pinned_provider: None,
            pinned_model: None,
            pinned_effort: None,
            routing_mode: None,
            budget_pct: None,
            max_attempts: 3,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Turn {
    pub id: String,
    pub task_id: String,
    pub thread_id: Option<String>,
    pub provider: String,
    pub model: String,
    pub effort: String,
    pub tier: String,
    pub task_type: String,
    pub prompt: String,
    pub response: Option<String>,
    pub tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub limit_before_json: Option<String>,
    pub limit_after_json: Option<String>,
    pub cost_pct: f64,
    pub cost_is_estimated: bool,
    pub duration_ms: i64,
    pub status: String,
    pub error: Option<String>,
    pub escalation: i64,
    pub router_decision_json: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTurn {
    pub task_id: String,
    pub thread_id: Option<String>,
    pub provider: String,
    pub model: String,
    pub effort: String,
    pub tier: String,
    pub task_type: String,
    pub prompt: String,
    pub limit_before_json: Option<String>,
    pub escalation: i64,
    pub router_decision_json: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinishTurn {
    pub response: Option<String>,
    pub tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub limit_after_json: Option<String>,
    pub cost_pct: f64,
    pub cost_is_estimated: bool,
    pub duration_ms: i64,
    pub status: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VerificationRecord {
    pub id: i64,
    pub task_id: String,
    pub turn_id: Option<String>,
    pub command: String,
    pub status: String,
    pub baseline_status: Option<String>,
    pub output: Option<String>,
    pub duration_ms: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderEventRecord {
    pub id: i64,
    pub thread_id: Option<String>,
    pub task_id: Option<String>,
    pub turn_id: Option<String>,
    pub provider: Option<String>,
    pub kind: String,
    pub payload_json: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub kind: String,
    pub ref_id: String,
    pub task_id: Option<String>,
    pub project_id: Option<String>,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatRow {
    pub provider: String,
    pub model: String,
    pub tier: String,
    pub task_type: String,
    pub turns: i64,
    pub successes: i64,
    pub failures: i64,
    pub success_rate: f64,
    pub avg_cost_pct: f64,
    pub total_cost_pct: f64,
    pub avg_duration_ms: f64,
    pub tokens: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Artifact {
    pub id: String,
    pub project_id: Option<String>,
    pub task_id: Option<String>,
    pub kind: String,
    pub name: Option<String>,
    pub mime_type: Option<String>,
    pub sha256: Option<String>,
    pub path: Option<String>,
    pub size_bytes: i64,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub meta_json: Option<String>,
    pub created_at: String,
    pub expires_at: Option<String>,
}
