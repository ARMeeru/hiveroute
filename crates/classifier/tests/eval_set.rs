use std::collections::HashSet;
use std::path::Path;

use hive_classifier::{evaluate, load_eval_set, RuleClassifier, TaskType};

fn eval_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/tasks")
}

#[test]
fn loads_at_least_sixty_tasks_with_eight_traps() {
    let tasks = load_eval_set(&eval_dir()).expect("eval set should load");
    assert!(
        tasks.len() >= 60,
        "expected >= 60 tasks, got {}",
        tasks.len()
    );
    let traps = tasks.iter().filter(|t| t.trap.is_some()).count();
    assert!(traps >= 8, "expected >= 8 traps, got {traps}");
    let ids: HashSet<_> = tasks.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids.len(), tasks.len(), "task ids must be unique");

    let types: HashSet<TaskType> = tasks.iter().map(|t| t.expected.task_type).collect();
    assert!(types.contains(&TaskType::BugFix));
    assert!(types.contains(&TaskType::Feature));
    assert!(types.contains(&TaskType::Refactor));
    assert!(types.contains(&TaskType::Tests));
    assert!(types.contains(&TaskType::Docs));
    assert!(types.contains(&TaskType::Blender));
    assert!(types.contains(&TaskType::Photoshop));
    assert!(types.contains(&TaskType::Research));
    assert!(types.contains(&TaskType::Mechanical));
    assert!(types.contains(&TaskType::Security));
    assert!(types.contains(&TaskType::Other));
}

#[test]
fn eval_report_passes_thresholds() {
    let tasks = load_eval_set(&eval_dir()).expect("eval set should load");
    let report = evaluate(&tasks, &RuleClassifier::new());
    assert!(
        report.passing_thresholds(),
        "thresholds not met: {report:#?}"
    );
    assert_eq!(report.total, tasks.len());
}

#[test]
fn eval_is_deterministic() {
    let tasks = load_eval_set(&eval_dir()).expect("eval set should load");
    let classifier = RuleClassifier::new();
    let first = evaluate(&tasks, &classifier);
    let second = evaluate(&tasks, &classifier);
    assert_eq!(first, second);
}

#[test]
fn missing_directory_is_an_error() {
    let err = load_eval_set(Path::new("definitely/not/a/real/dir")).unwrap_err();
    assert!(!err.to_string().is_empty());
}
