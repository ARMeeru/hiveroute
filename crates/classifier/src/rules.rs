//! Deterministic, explainable rule-based task classifier.
//!
//! The classifier is intentionally heuristic rather than model-specific: it
//! scores keyword groups, file extensions and structural signals, then derives
//! complexity, risk areas and a short list of human-readable reasons.

use crate::types::{Classification, ClassificationSource, Risk, TaskType};

/// Rule-based classifier. Holds no state, so it is cheap to clone and share.
#[derive(Debug, Default, Clone, Copy)]
pub struct RuleClassifier;

impl RuleClassifier {
    pub fn new() -> Self {
        Self
    }

    /// Classify a prompt, optionally with the files the task is expected to touch.
    pub fn classify(&self, prompt: &str, files: &[String]) -> Classification {
        let lower = prompt.to_lowercase();
        let file_names: Vec<String> = files.iter().map(|f| f.to_lowercase()).collect();

        let words = lower.split_whitespace().count();
        let file_count = files.len();

        let (task_type, type_matches) = pick_task_type(&lower, &file_names);
        let risks = detect_risks(&lower, &file_names, task_type);
        let hard_groups = hard_signal_groups(&lower);
        // Describing a hard topic in docs or tests is not the same as doing the hard work.
        let effective_hard = if task_type == TaskType::Docs {
            hard_groups.saturating_sub(1)
        } else {
            hard_groups
        };
        let mechanical = is_mechanical(&lower);

        let complexity = complexity(words, file_count, effective_hard, mechanical, task_type);
        let needs_deep_reasoning =
            effective_hard >= 1 || (complexity >= 4 && !mechanical && task_type != TaskType::Other);

        let mut reasons = Vec::new();
        if !type_matches.is_empty() {
            reasons.push(format!(
                "task type {}: matched {}",
                task_type.as_str(),
                type_matches.join(", ")
            ));
        } else {
            reasons.push(format!("task type {}: default", task_type.as_str()));
        }
        for risk in &risks {
            reasons.push(format!("risk {}: signal in prompt or files", risk.as_str()));
        }
        reasons.push(format!(
            "complexity {complexity}: {words} words, {file_count} files, {effective_hard} hard signal group(s)"
        ));
        if mechanical && effective_hard == 0 {
            reasons.push("mechanical edit indicators keep complexity low".to_string());
        }
        if effective_hard >= 1 {
            reasons.push("hard reasoning signals present".to_string());
        }

        Classification {
            complexity,
            needs_deep_reasoning,
            task_type,
            risks,
            source: ClassificationSource::Rules,
            reasons,
        }
    }
}

fn contains_phrase(haystack: &str, needle: &str) -> bool {
    if needle.contains(' ')
        || needle.contains('-')
        || needle.contains('.')
        || needle.contains('(')
        || needle.contains('/')
    {
        return haystack.contains(needle);
    }
    haystack
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '#')
        .any(|token| token == needle)
}

fn matched<'a>(haystack: &str, needles: &'a [&'a str]) -> Vec<&'a str> {
    needles
        .iter()
        .filter(|needle| contains_phrase(haystack, needle))
        .copied()
        .collect()
}

fn score(haystack: &str, strong: &[&str], weak: &[&str]) -> i32 {
    (matched(haystack, strong).len() as i32) * 4 + (matched(haystack, weak).len() as i32)
}

/// Tie-breaking order: the more specific intent wins.
const PRIORITY: [TaskType; 11] = [
    TaskType::Security,
    TaskType::Tests,
    TaskType::BugFix,
    TaskType::Blender,
    TaskType::Photoshop,
    TaskType::Mechanical,
    TaskType::Refactor,
    TaskType::Docs,
    TaskType::Feature,
    TaskType::Research,
    TaskType::Other,
];

fn pick_task_type(lower: &str, file_names: &[String]) -> (TaskType, Vec<&'static str>) {
    let mut scores: Vec<(TaskType, i32, Vec<&'static str>)> = Vec::new();

    let bug_fix = score(
        lower,
        &[
            "stack trace",
            "doesn't work",
            "does not work",
            "segfault",
            "regression",
            "failing test",
            "flaky test",
        ],
        &[
            "fix",
            "bug",
            "error",
            "crash",
            "panic",
            "broken",
            "failing",
            "failure",
            "incorrect",
            "exception",
            "traceback",
            "reproduce",
            "defect",
            "hang",
            "leak",
            "wrong",
        ],
    );
    let feature = score(
        lower,
        &[
            "add support",
            "implement",
            "new feature",
            "set up",
            "build a",
            "create a",
            "introduce",
        ],
        &[
            "add", "feature", "support", "create", "build", "enable", "allow", "extend", "expose",
            "new", "endpoint", "command",
        ],
    );
    let refactor = score(
        lower,
        &[
            "refactor",
            "restructure",
            "extract method",
            "split into",
            "decouple",
            "clean up",
            "reformat all",
            "formatting pass",
        ],
        &[
            "simplify",
            "rename",
            "extract",
            "split",
            "reorganize",
            "cleanup",
            "duplicate",
            "abstraction",
            "module",
        ],
    );
    let tests = score(
        lower,
        &[
            "unit test",
            "integration test",
            "test coverage",
            "write tests",
            "add tests",
            "regression test",
            "test suite",
        ],
        &[
            "test", "tests", "testing", "coverage", "assert", "mock", "fixture", "spec", "pytest",
            "jest",
        ],
    );
    let docs = score(
        lower,
        &[
            "documentation",
            "readme",
            "rustdoc",
            "docstring",
            "changelog",
            "api docs",
        ],
        &[
            "docs",
            "document",
            "comment",
            "comments",
            "guide",
            "explain",
            "translate",
        ],
    );
    let blender = score(
        lower,
        &[
            "blender",
            "bpy",
            "geometry nodes",
            "shader node",
            "blend file",
        ],
        &[
            "mesh",
            "addon",
            "armature",
            "rig",
            "sculpt",
            "viewport",
            "render engine",
            "modifier",
        ],
    );
    let photoshop = score(
        lower,
        &["photoshop", "adobe", "uxp", "psd"],
        &["jsx", "plugin panel", "layers", "layer"],
    );
    let research = score(
        lower,
        &[
            "research",
            "investigate",
            "compare",
            "trade-off",
            "tradeoff",
            "spike",
            "survey",
            "evaluate",
            "look into",
            "find out",
        ],
        &[
            "explore",
            "options",
            "recommend",
            "analysis",
            "pros and cons",
        ],
    );
    let mechanical = score(
        lower,
        &[
            "cad",
            "solidworks",
            "fusion 360",
            "step file",
            "stl",
            "gcode",
            "tolerance",
            "mechanical engineering",
            "3d print",
            "bracket",
            "mounting",
        ],
        &[
            "drawing", "assembly", "bolt", "screw", "fillet", "chamfer", "hardware",
        ],
    );
    let security = score(
        lower,
        &[
            "vulnerability",
            "security audit",
            "exploit",
            "injection",
            "xss",
            "csrf",
            "ssrf",
            "session fixation",
            "privilege escalation",
            "cve",
            "path traversal",
        ],
        &[
            "security",
            "authentication",
            "authorization",
            "auth",
            "sanitize",
            "sandbox",
            "secret",
            "token",
            "keychain",
            "password",
            "credential",
            "unsafe",
            "deserialize",
            "permission",
        ],
    );

    let mut push = |task_type: TaskType, value: i32, is_domain_file: bool| {
        let mut value = value;
        let has_tests_intent = tests >= 4;
        let has_docs_intent = docs >= 4;
        if is_domain_file && !has_tests_intent && !has_docs_intent {
            value += 6;
        }
        let matches = match task_type {
            TaskType::BugFix => matched(
                lower,
                &[
                    "fix",
                    "bug",
                    "error",
                    "crash",
                    "panic",
                    "regression",
                    "broken",
                    "failing",
                    "failure",
                    "stack trace",
                ],
            ),
            TaskType::Feature => matched(
                lower,
                &[
                    "add",
                    "implement",
                    "feature",
                    "support",
                    "create",
                    "build",
                    "new",
                ],
            ),
            TaskType::Refactor => matched(
                lower,
                &["refactor", "restructure", "rename", "extract", "simplify"],
            ),
            TaskType::Tests => matched(lower, &["test", "tests", "coverage", "mock", "assert"]),
            TaskType::Docs => matched(lower, &["docs", "documentation", "readme", "comment"]),
            TaskType::Blender => matched(lower, &["blender", "bpy", "mesh", "addon", "modifier"]),
            TaskType::Photoshop => matched(lower, &["photoshop", "adobe", "uxp", "jsx", "panel"]),
            TaskType::Research => matched(
                lower,
                &["research", "investigate", "compare", "evaluate", "survey"],
            ),
            TaskType::Mechanical => matched(
                lower,
                &["cad", "tolerance", "bracket", "drawing", "mechanical"],
            ),
            TaskType::Security => matched(
                lower,
                &[
                    "vulnerability",
                    "security",
                    "exploit",
                    "injection",
                    "auth",
                    "sandbox",
                ],
            ),
            TaskType::Other => Vec::new(),
        };
        scores.push((task_type, value, matches));
    };

    push(TaskType::BugFix, bug_fix, false);
    push(TaskType::Feature, feature, false);
    push(TaskType::Refactor, refactor, false);
    push(TaskType::Tests, tests, false);
    push(TaskType::Docs, docs, false);
    let blender_file = file_names
        .iter()
        .any(|f| f.ends_with(".blend") || (f.ends_with(".py") && lower.contains("bpy")));
    let photoshop_file = file_names.iter().any(|f| {
        f.ends_with(".psd") || f.ends_with(".jsx") || f.ends_with(".jsxbin") || f.ends_with(".uxp")
    });
    let mechanical_file = file_names.iter().any(|f| {
        f.ends_with(".step")
            || f.ends_with(".stp")
            || f.ends_with(".stl")
            || f.ends_with(".gcode")
            || f.ends_with(".sldprt")
            || f.ends_with(".f3d")
    });
    push(TaskType::Blender, blender, blender_file);
    push(TaskType::Photoshop, photoshop, photoshop_file);
    push(TaskType::Mechanical, mechanical, mechanical_file);
    push(TaskType::Research, research, false);
    push(TaskType::Security, security, false);

    let mut best: Option<(TaskType, i32, Vec<&'static str>)> = None;
    for (task_type, value, matches) in scores {
        let replace = match &best {
            None => true,
            Some((best_type, best_value, _)) => {
                value > *best_value
                    || (value == *best_value
                        && priority_index(task_type) < priority_index(*best_type))
            }
        };
        if replace {
            best = Some((task_type, value, matches));
        }
    }

    match best {
        Some((task_type, value, matches)) if value > 0 => (task_type, matches),
        _ => (TaskType::Other, Vec::new()),
    }
}

fn priority_index(task_type: TaskType) -> usize {
    PRIORITY
        .iter()
        .position(|candidate| *candidate == task_type)
        .unwrap_or(PRIORITY.len())
}

const SECURITY_RISK: &[&str] = &[
    "security",
    "vulnerability",
    "exploit",
    "injection",
    "xss",
    "csrf",
    "ssrf",
    "authentication",
    "authorization",
    "password",
    "credential",
    "token",
    "secret",
    "crypto",
    "encrypt",
    "decrypt",
    "oauth",
    "keychain",
    "permission",
    "sanitize",
    "sandbox",
    "untrusted",
    "input validation",
    "path traversal",
    "sql",
    "shell",
    "exec",
    "unsafe",
    "deserialize",
];

const ARCHITECTURE_RISK: &[&str] = &[
    "architecture",
    "redesign",
    "migration",
    "migrate",
    "schema",
    "protocol",
    "race condition",
    "race",
    "concurrency",
    "concurrent",
    "deadlock",
    "async",
    "shutdown",
    "ownership",
    "lifetime",
    "thread",
    "lock",
    "mutex",
    "atomic",
    "distributed",
    "consensus",
    "state machine",
    "breaking change",
    "module",
    "abstraction",
    "interface",
    "refactor",
    "restructure",
    "queue",
    "scheduler",
];

const UI_RISK: &[&str] = &[
    "ui",
    "ux",
    "frontend",
    "css",
    "styling",
    "styles",
    "layout",
    "color",
    "colors",
    "theme",
    "dark mode",
    "light mode",
    "component",
    "button",
    "dialog",
    "modal",
    "animation",
    "responsive",
    "accessibility",
    "a11y",
    "figma",
    "screenshot",
    "pixel",
    "font",
    "typography",
    "tauri",
    "svelte",
    "react",
    "tailwind",
    "panel",
    "wizard",
    "onboarding",
    "progress indicator",
];

const DATA_LOSS_RISK: &[&str] = &[
    "delete",
    "remove all",
    "drop table",
    "drop the",
    "truncate",
    "wipe",
    "purge",
    "overwrite",
    "destructive",
    "force push",
    "reset --hard",
    "rm -rf",
    "irreversible",
    "data loss",
    "migrate data",
    "data migration",
];

const PERFORMANCE_RISK: &[&str] = &[
    "performance",
    "slow",
    "latency",
    "throughput",
    "optimize",
    "optimization",
    "memory",
    "cpu",
    "gpu",
    "cache",
    "benchmark",
    "profile",
    "o(n",
    "quadratic",
    "bottleneck",
    "speed up",
    "faster",
    "large tables",
];

const DEPENDENCY_RISK: &[&str] = &[
    "dependency",
    "dependencies",
    "upgrade",
    "bump",
    "lockfile",
    "cargo.toml",
    "package.json",
    "npm",
    "pnpm",
    "supply chain",
    "renovate",
    "semver",
    "sqlx",
];

fn detect_risks(lower: &str, file_names: &[String], task_type: TaskType) -> Vec<Risk> {
    let mut risks = Vec::new();
    let domain_task = matches!(
        task_type,
        TaskType::Blender | TaskType::Photoshop | TaskType::Mechanical
    );
    let domain_file = file_names.iter().any(|f| {
        [
            ".blend", ".psd", ".jsx", ".jsxbin", ".uxp", ".step", ".stp", ".stl", ".gcode",
            ".sldprt", ".f3d",
        ]
        .iter()
        .any(|ext| f.ends_with(ext))
    });

    for risk in Risk::ALL {
        let hit = match risk {
            Risk::Security => !matched(lower, SECURITY_RISK).is_empty(),
            Risk::Architecture => !matched(lower, ARCHITECTURE_RISK).is_empty(),
            Risk::UiVisual => !matched(lower, UI_RISK).is_empty(),
            Risk::DomainTool => domain_task || domain_file,
            Risk::DataLoss => !matched(lower, DATA_LOSS_RISK).is_empty(),
            Risk::Performance => !matched(lower, PERFORMANCE_RISK).is_empty(),
            Risk::Dependency => {
                !matched(lower, DEPENDENCY_RISK).is_empty()
                    || file_names.iter().any(|f| {
                        f.ends_with("cargo.toml")
                            || f.ends_with("package.json")
                            || f.contains("lock")
                    })
            }
        };
        if hit {
            risks.push(risk);
        }
    }
    risks
}

const CONCURRENCY_SIGNALS: &[&str] = &[
    "race condition",
    "race",
    "concurrency",
    "concurrent",
    "deadlock",
    "async",
    "shutdown",
    "mutex",
    "atomic",
    "thread",
    "lock",
];

const ARCHITECTURE_SIGNALS: &[&str] = &[
    "architecture",
    "redesign",
    "migration",
    "migrate",
    "schema",
    "protocol",
    "distributed",
    "consensus",
    "ownership",
    "lifetime",
    "state machine",
    "breaking change",
];

const ALGORITHM_SIGNALS: &[&str] = &[
    "algorithm",
    "complexity",
    "o(n",
    "quadratic",
    "dynamic programming",
    "graph",
    "solver",
    "optimal",
];

const SECURITY_DEEP_SIGNALS: &[&str] = &[
    "exploit",
    "vulnerability",
    "injection",
    "xss",
    "csrf",
    "sandbox escape",
    "privilege escalation",
    "session fixation",
    "crypto",
];

const PERFORMANCE_DEEP_SIGNALS: &[&str] = &[
    "performance",
    "latency",
    "throughput",
    "profile",
    "benchmark",
    "memory",
    "bottleneck",
];

fn hard_signal_groups(lower: &str) -> usize {
    [
        CONCURRENCY_SIGNALS,
        ARCHITECTURE_SIGNALS,
        ALGORITHM_SIGNALS,
        SECURITY_DEEP_SIGNALS,
        PERFORMANCE_DEEP_SIGNALS,
    ]
    .iter()
    .filter(|signals| !matched(lower, signals).is_empty())
    .count()
}

const MECHANICAL_SIGNALS: &[&str] = &[
    "rename",
    "typo",
    "format",
    "reformat",
    "lint",
    "indentation",
    "find and replace",
    "bulk",
    "mechanical",
    "no behavior change",
    "behavior identical",
    "pure mechanical",
    "simple edits",
    "across all files",
];

fn is_mechanical(lower: &str) -> bool {
    !matched(lower, MECHANICAL_SIGNALS).is_empty()
}

fn complexity(
    words: usize,
    files: usize,
    hard_groups: usize,
    mechanical: bool,
    task_type: TaskType,
) -> u8 {
    let mut value: i32 = 2;

    if words >= 40 || files >= 3 {
        value += 1;
    }
    if words >= 120 || files >= 10 {
        value += 1;
    }
    if hard_groups >= 1 {
        value += 1;
    }
    if hard_groups >= 2 || words >= 250 {
        value += 1;
    }

    if mechanical && hard_groups == 0 {
        value = value.min(if words >= 20 || files >= 5 { 2 } else { 1 });
    }
    if hard_groups >= 1 {
        // Short prompts can still hide genuinely hard work.
        value = value.max(4);
    }
    if task_type == TaskType::Other && words < 10 && !mechanical {
        value = value.min(2);
    }

    value.clamp(1, 5) as u8
}
