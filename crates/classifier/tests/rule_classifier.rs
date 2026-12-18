use hive_classifier::{ClassificationSource, Risk, RuleClassifier, TaskType};

fn files(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

#[test]
fn classifies_bug_fix() {
    let classifier = RuleClassifier::new();
    let result = classifier.classify("Fix the crash when parsing an empty config file", &[]);
    assert_eq!(result.task_type, TaskType::BugFix);
    assert_eq!(result.source, ClassificationSource::Rules);
    assert!((1..=5).contains(&result.complexity));
    assert!(!result.reasons.is_empty());
}

#[test]
fn short_hard_trap_gets_high_complexity_and_deep_reasoning() {
    let classifier = RuleClassifier::new();
    let result = classifier.classify(
        "Fix the race condition in the async shutdown path of the scheduler.",
        &files(&["scheduler.rs"]),
    );
    assert!(
        result.complexity >= 4,
        "expected complexity >= 4, got {}",
        result.complexity
    );
    assert!(result.needs_deep_reasoning);
    assert!(result.risks.contains(&Risk::Architecture));
}

#[test]
fn long_mechanical_trap_stays_low_complexity() {
    let classifier = RuleClassifier::new();
    let mut prompt = String::from("Rename the variable `old_name` to `new_name` and reformat ");
    prompt.push_str(&"the imports in every module of the project ".repeat(20));
    prompt.push_str("Keep the behavior identical; this is a pure mechanical rename.");
    let all_files: Vec<String> = (0..40).map(|i| format!("src/module_{i}.rs")).collect();
    let result = classifier.classify(&prompt, &all_files);
    assert!(
        result.complexity <= 2,
        "expected mechanical cap, got {}",
        result.complexity
    );
    assert!(!result.needs_deep_reasoning);
}

#[test]
fn blender_domain_by_file_and_prompt() {
    let classifier = RuleClassifier::new();
    let result = classifier.classify(
        "Add a bevel modifier to the selected mesh in the bpy add-on",
        &files(&["addon.py"]),
    );
    assert_eq!(result.task_type, TaskType::Blender);
    assert!(result.risks.contains(&Risk::DomainTool));
}

#[test]
fn photoshop_domain_by_extension() {
    let classifier = RuleClassifier::new();
    let result = classifier.classify("Update the panel button styling", &files(&["panel.jsx"]));
    assert_eq!(result.task_type, TaskType::Photoshop);
    assert!(result.risks.contains(&Risk::DomainTool));
}

#[test]
fn mechanical_cad_domain() {
    let classifier = RuleClassifier::new();
    let result = classifier.classify(
        "Adjust the tolerance on the mounting bracket drawing",
        &files(&["bracket.step"]),
    );
    assert_eq!(result.task_type, TaskType::Mechanical);
}

#[test]
fn security_task_type_and_risk() {
    let classifier = RuleClassifier::new();
    let result = classifier.classify(
        "Audit the authentication flow for a session fixation vulnerability",
        &files(&["auth/session.rs"]),
    );
    assert_eq!(result.task_type, TaskType::Security);
    assert!(result.risks.contains(&Risk::Security));
}

#[test]
fn research_task_type() {
    let classifier = RuleClassifier::new();
    let result = classifier.classify(
        "Research the trade-offs between SQLite and DuckDB for local analytics",
        &[],
    );
    assert_eq!(result.task_type, TaskType::Research);
}

#[test]
fn data_loss_and_dependency_risks() {
    let classifier = RuleClassifier::new();
    let result = classifier.classify(
        "Upgrade the sqlx dependency and write a destructive migration that drops the old table",
        &files(&["Cargo.toml", "migrations/0002_drop.sql"]),
    );
    assert!(result.risks.contains(&Risk::Dependency));
    assert!(result.risks.contains(&Risk::DataLoss));
}

#[test]
fn performance_risk() {
    let classifier = RuleClassifier::new();
    let result = classifier.classify(
        "This query is slow on large tables; profile it and remove the O(n^2) loop",
        &files(&["src/query.rs"]),
    );
    assert!(result.risks.contains(&Risk::Performance));
}

#[test]
fn ui_visual_risk() {
    let classifier = RuleClassifier::new();
    let result = classifier.classify(
        "Adjust the dark mode theme colors and the modal layout in the settings dialog",
        &files(&["apps/desktop/src/Settings.svelte"]),
    );
    assert!(result.risks.contains(&Risk::UiVisual));
}

#[test]
fn is_deterministic() {
    let classifier = RuleClassifier::new();
    let first = classifier.classify(
        "Implement a retry queue with exponential backoff and tests",
        &files(&["src/queue.rs", "tests/queue.rs"]),
    );
    let second = classifier.classify(
        "Implement a retry queue with exponential backoff and tests",
        &files(&["src/queue.rs", "tests/queue.rs"]),
    );
    assert_eq!(first, second);
}

#[test]
fn feature_with_tests_prefers_tests_when_explicit() {
    let classifier = RuleClassifier::new();
    let result = classifier.classify(
        "Write unit tests for the mesh exporter in the Blender add-on",
        &files(&["addon.py"]),
    );
    assert_eq!(result.task_type, TaskType::Tests);
}

#[test]
fn docs_task() {
    let classifier = RuleClassifier::new();
    let result = classifier.classify(
        "Update the README and rustdoc comments for the new CLI flags",
        &files(&["README.md", "docs/CLI.md"]),
    );
    assert_eq!(result.task_type, TaskType::Docs);
}
