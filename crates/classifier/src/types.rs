use serde::{Deserialize, Serialize};

/// The kind of work a task asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskType {
    BugFix,
    Feature,
    Refactor,
    Tests,
    Docs,
    Blender,
    Photoshop,
    Research,
    Mechanical,
    Security,
    Other,
}

impl TaskType {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskType::BugFix => "bug_fix",
            TaskType::Feature => "feature",
            TaskType::Refactor => "refactor",
            TaskType::Tests => "tests",
            TaskType::Docs => "docs",
            TaskType::Blender => "blender",
            TaskType::Photoshop => "photoshop",
            TaskType::Research => "research",
            TaskType::Mechanical => "mechanical",
            TaskType::Security => "security",
            TaskType::Other => "other",
        }
    }
}

/// A risk area a task touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Security,
    Architecture,
    UiVisual,
    DomainTool,
    DataLoss,
    Performance,
    Dependency,
}

impl Risk {
    pub fn as_str(self) -> &'static str {
        match self {
            Risk::Security => "security",
            Risk::Architecture => "architecture",
            Risk::UiVisual => "ui_visual",
            Risk::DomainTool => "domain_tool",
            Risk::DataLoss => "data_loss",
            Risk::Performance => "performance",
            Risk::Dependency => "dependency",
        }
    }

    pub const ALL: [Risk; 7] = [
        Risk::Security,
        Risk::Architecture,
        Risk::UiVisual,
        Risk::DomainTool,
        Risk::DataLoss,
        Risk::Performance,
        Risk::Dependency,
    ];
}

/// Where a classification came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClassificationSource {
    Rules,
    LocalLlm,
    RulesFallback,
}

/// The result of classifying a task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Classification {
    pub complexity: u8,
    pub needs_deep_reasoning: bool,
    pub task_type: TaskType,
    pub risks: Vec<Risk>,
    pub source: ClassificationSource,
    pub reasons: Vec<String>,
}
