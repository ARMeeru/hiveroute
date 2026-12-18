//! Swarm DAG: tasks, roles, validation, recipes, critical path and cost estimation.

use crate::config::AppConfig;
use crate::error::CoreError;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Planner,
    Coder,
    Reviewer,
    Tester,
    Explorer,
    Integrator,
    #[serde(rename = "doc-writer", alias = "doc_writer")]
    DocWriter,
}

impl Role {
    pub const ALL: [Role; 7] = [
        Role::Planner,
        Role::Coder,
        Role::Reviewer,
        Role::Tester,
        Role::Explorer,
        Role::Integrator,
        Role::DocWriter,
    ];

    pub const fn as_str(&self) -> &'static str {
        match self {
            Role::Planner => "planner",
            Role::Coder => "coder",
            Role::Reviewer => "reviewer",
            Role::Tester => "tester",
            Role::Explorer => "explorer",
            Role::Integrator => "integrator",
            Role::DocWriter => "doc-writer",
        }
    }

    pub fn parse(s: &str) -> Option<Role> {
        match s.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "planner" => Some(Role::Planner),
            "coder" => Some(Role::Coder),
            "reviewer" => Some(Role::Reviewer),
            "tester" => Some(Role::Tester),
            "explorer" => Some(Role::Explorer),
            "integrator" => Some(Role::Integrator),
            "doc-writer" => Some(Role::DocWriter),
            _ => None,
        }
    }

    /// Default permission profile for this role (see docs/SECURITY_MODEL.md).
    pub const fn default_permissions(&self) -> &'static str {
        match self {
            Role::Planner | Role::Reviewer | Role::Explorer => "read-only",
            Role::Coder | Role::Tester | Role::DocWriter => "workspace-write",
            Role::Integrator => "workspace-write",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DagTask {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub prompt: String,
    pub role: Role,
    #[serde(default)]
    pub deps: Vec<String>,
    #[serde(default)]
    pub claimed_files: Vec<String>,
    #[serde(default)]
    pub pinned_provider: Option<String>,
    #[serde(default)]
    pub pinned_model: Option<String>,
    #[serde(default)]
    pub pinned_effort: Option<String>,
    #[serde(default)]
    pub budget_pct: Option<f64>,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub max_steps: Option<u32>,
    #[serde(default)]
    pub urgent: bool,
}

impl DagTask {
    pub fn new(id: &str, title: &str, role: Role, prompt: &str) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            prompt: prompt.into(),
            role,
            deps: Vec::new(),
            claimed_files: Vec::new(),
            pinned_provider: None,
            pinned_model: None,
            pinned_effort: None,
            budget_pct: None,
            timeout_secs: None,
            max_steps: None,
            urgent: false,
        }
    }

    pub fn with_deps(mut self, deps: &[&str]) -> Self {
        self.deps = deps.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn claiming(mut self, files: &[&str]) -> Self {
        self.claimed_files = files.iter().map(|s| s.to_string()).collect();
        self
    }
}

/// Validate a task list: unique ids, existing dependencies, no cycles. Returns a deterministic
/// topological order (input order is used as the tie-break).
pub fn validate_dag(tasks: &[DagTask]) -> Result<Vec<String>, CoreError> {
    if tasks.is_empty() {
        return Err(CoreError::Invalid(
            "DAG must contain at least one task".into(),
        ));
    }
    let mut index: HashMap<&str, usize> = HashMap::new();
    for (i, t) in tasks.iter().enumerate() {
        if t.id.trim().is_empty() {
            return Err(CoreError::Invalid("task id must not be empty".into()));
        }
        if index.insert(t.id.as_str(), i).is_some() {
            return Err(CoreError::Invalid(format!("duplicate task id: {}", t.id)));
        }
        if let Some(r) = &t.pinned_model {
            if t.pinned_provider.is_none() {
                return Err(CoreError::Invalid(format!(
                    "task {} pins model {} without provider",
                    t.id, r
                )));
            }
        }
        if let Some(b) = t.budget_pct {
            if !b.is_finite() || b < 0.0 {
                return Err(CoreError::Invalid(format!(
                    "task {} has invalid budget",
                    t.id
                )));
            }
        }
    }
    for t in tasks {
        for d in &t.deps {
            if !index.contains_key(d.as_str()) {
                return Err(CoreError::Invalid(format!(
                    "task {} depends on missing task {}",
                    t.id, d
                )));
            }
            if d == &t.id {
                return Err(CoreError::Invalid(format!(
                    "task {} depends on itself",
                    t.id
                )));
            }
        }
    }
    // Kahn's algorithm with deterministic input order.
    let mut indegree = vec![0usize; tasks.len()];
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); tasks.len()];
    for (i, t) in tasks.iter().enumerate() {
        indegree[i] = t.deps.len();
        for d in &t.deps {
            let di = index[d.as_str()];
            dependents[di].push(i);
        }
    }
    let mut ready: VecDeque<usize> = VecDeque::new();
    for (i, &deg) in indegree.iter().enumerate() {
        if deg == 0 {
            ready.push_back(i);
        }
    }
    let mut order_indices = Vec::with_capacity(tasks.len());
    while let Some(i) = ready.pop_front() {
        order_indices.push(i);
        // Keep input order among newly ready nodes as much as possible.
        let mut newly: Vec<usize> = Vec::new();
        for &j in &dependents[i] {
            indegree[j] -= 1;
            if indegree[j] == 0 {
                newly.push(j);
            }
        }
        newly.sort_unstable();
        for j in newly {
            ready.push_back(j);
        }
    }
    if order_indices.len() != tasks.len() {
        let cyclic: Vec<String> = tasks
            .iter()
            .enumerate()
            .filter(|(i, _)| indegree[*i] > 0)
            .map(|(_, t)| t.id.clone())
            .collect();
        return Err(CoreError::Invalid(format!(
            "DAG contains a cycle involving: {}",
            cyclic.join(", ")
        )));
    }
    Ok(order_indices
        .into_iter()
        .map(|i| tasks[i].id.clone())
        .collect())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dag {
    tasks: Vec<DagTask>,
    topo_order: Vec<String>,
}

impl Dag {
    pub fn new(tasks: Vec<DagTask>) -> Result<Self, CoreError> {
        let topo_order = validate_dag(&tasks)?;
        Ok(Self { tasks, topo_order })
    }

    pub fn tasks(&self) -> &[DagTask] {
        &self.tasks
    }

    pub fn topo_order(&self) -> &[String] {
        &self.topo_order
    }

    pub fn task(&self, id: &str) -> Option<&DagTask> {
        self.tasks.iter().find(|t| t.id == id)
    }

    /// Longest dependency chain (by number of tasks). Deterministic tie-break.
    pub fn critical_path(&self) -> Vec<String> {
        let mut by_id: HashMap<&str, &DagTask> = HashMap::new();
        for t in &self.tasks {
            by_id.insert(t.id.as_str(), t);
        }
        let mut length: HashMap<&str, usize> = HashMap::new();
        let mut prev: HashMap<&str, Option<&str>> = HashMap::new();
        for id in &self.topo_order {
            let task = by_id[id.as_str()];
            let mut best_len = 0usize;
            let mut best_prev: Option<&str> = None;
            for dep in &task.deps {
                let l = *length.get(dep.as_str()).unwrap_or(&0);
                if l > best_len
                    || (l == best_len && l > 0 && best_prev.is_none_or(|p| dep.as_str() < p))
                {
                    best_len = l;
                    best_prev = Some(dep.as_str());
                }
            }
            length.insert(id.as_str(), best_len + 1);
            prev.insert(id.as_str(), best_prev);
        }
        // Pick deterministic max: largest length, then lexicographically smallest id.
        let mut best: Option<(&str, usize)> = None;
        for id in &self.topo_order {
            let l = length[id.as_str()];
            let better = match best {
                None => true,
                Some((bid, bl)) => l > bl || (l == bl && id.as_str() < bid),
            };
            if better {
                best = Some((id.as_str(), l));
            }
        }
        let mut path = Vec::new();
        let mut cur = best.map(|(id, _)| id);
        while let Some(id) = cur {
            path.push(id.to_string());
            cur = prev.get(id).copied().flatten();
        }
        path.reverse();
        path
    }

    /// Map of dependencies for each task.
    pub fn deps_map(&self) -> BTreeMap<String, Vec<String>> {
        self.tasks
            .iter()
            .map(|t| (t.id.clone(), t.deps.clone()))
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// Recipes / generic planning / cost estimate
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
struct RecipeFile {
    name: String,
    #[serde(default)]
    description: String,
    tasks: Vec<DagTask>,
}

const RECIPE_BUGFIX: &str = include_str!("../../../../recipes/bugfix.toml");
const RECIPE_FEATURE_TESTS: &str = include_str!("../../../../recipes/feature-tests.toml");
const RECIPE_SECURITY_AUDIT: &str = include_str!("../../../../recipes/security-audit.toml");
const RECIPE_REFACTOR_MODULE: &str = include_str!("../../../../recipes/refactor-module.toml");
const RECIPE_BLENDER_SCRIPT: &str = include_str!("../../../../recipes/blender-script.toml");
const RECIPE_PHOTOSHOP_SCRIPT: &str = include_str!("../../../../recipes/photoshop-script.toml");

pub const BUILTIN_RECIPES: &[(&str, &str)] = &[
    ("bugfix", RECIPE_BUGFIX),
    ("feature-tests", RECIPE_FEATURE_TESTS),
    ("security-audit", RECIPE_SECURITY_AUDIT),
    ("refactor-module", RECIPE_REFACTOR_MODULE),
    ("blender-script", RECIPE_BLENDER_SCRIPT),
    ("photoshop-script", RECIPE_PHOTOSHOP_SCRIPT),
];

pub fn builtin_recipe_names() -> Vec<&'static str> {
    BUILTIN_RECIPES.iter().map(|(n, _)| *n).collect()
}

fn substitute_goal(text: &str, goal: &str) -> String {
    text.replace("{goal}", goal)
}

/// Load a built-in recipe (or a recipe name) and bind the goal text into its prompts.
pub fn load_recipe(name: &str, goal: &str) -> Result<Dag, CoreError> {
    let normalized = name.trim().to_ascii_lowercase().replace('_', "-");
    let alias = match normalized.as_str() {
        "feature" | "feature-with-tests" => "feature-tests",
        "security" | "security_review" => "security-audit",
        "refactor" => "refactor-module",
        "blender" => "blender-script",
        "photoshop" => "photoshop-script",
        "bug" | "bug-fix" => "bugfix",
        other => other,
    };
    let (_, raw) = BUILTIN_RECIPES
        .iter()
        .find(|(n, _)| *n == alias)
        .ok_or_else(|| {
            CoreError::Invalid(format!(
                "unknown recipe {name:?}; available: {}",
                builtin_recipe_names().join(", ")
            ))
        })?;
    let parsed: RecipeFile = toml::from_str(raw)
        .map_err(|e| CoreError::Config(format!("built-in recipe {alias} is invalid: {e}")))?;
    let _ = parsed.name;
    let _ = parsed.description;
    let tasks: Vec<DagTask> = parsed
        .tasks
        .into_iter()
        .map(|mut t| {
            t.title = substitute_goal(&t.title, goal);
            t.prompt = substitute_goal(&t.prompt, goal);
            if t.prompt.trim().is_empty() {
                t.prompt = t.title.clone();
            }
            t
        })
        .collect();
    Dag::new(tasks)
}

/// Generic plan when no recipe is chosen: explore, then three parallel branches with
/// non-overlapping claims (implementation, tests, docs), then review.
pub fn generic_plan(goal: &str) -> Result<Dag, CoreError> {
    let mut explore = DagTask::new(
        "explore",
        "Explore project context",
        Role::Explorer,
        &format!("Explore the repository for this goal: {goal}\nReport relevant files, existing patterns, build/test commands and constraints as concise blackboard facts."),
    );
    explore.claimed_files = vec![];

    let mut implement = DagTask::new(
        "implement",
        "Implement the change",
        Role::Coder,
        &format!("Implement: {goal}\nUse the explorer's blackboard facts. Keep the change focused and run relevant checks."),
    );
    implement.deps = vec!["explore".into()];
    implement.claimed_files = vec!["src".into()];

    let mut tests = DagTask::new(
        "tests",
        "Add or update tests",
        Role::Tester,
        &format!("Add or update tests for: {goal}\nWork only in test paths; use the explorer's blackboard facts."),
    );
    tests.deps = vec!["explore".into()];
    tests.claimed_files = vec!["tests".into()];

    let mut docs = DagTask::new(
        "docs",
        "Update documentation",
        Role::DocWriter,
        &format!("Update documentation for: {goal}\nWork only in docs/README paths."),
    );
    docs.deps = vec!["explore".into()];
    docs.claimed_files = vec!["docs".into(), "README.md".into()];

    let mut review = DagTask::new(
        "review",
        "Review the change",
        Role::Reviewer,
        &format!("Review the implementation, tests and docs for: {goal}\nReport concrete issues; do not edit files."),
    );
    review.deps = vec!["implement".into(), "tests".into(), "docs".into()];
    review.claimed_files = vec![];

    Dag::new(vec![explore, implement, tests, docs, review])
}

pub fn plan_swarm(goal: &str, recipe: Option<&str>) -> Result<Dag, CoreError> {
    if goal.trim().is_empty() {
        return Err(CoreError::Invalid("goal must not be empty".into()));
    }
    match recipe {
        Some(name) => load_recipe(name, goal),
        None => generic_plan(goal),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanTaskEstimate {
    pub id: String,
    pub title: String,
    pub role: Role,
    pub deps: Vec<String>,
    pub claimed_files: Vec<String>,
    pub tier: String,
    pub est_low_pct: f64,
    pub est_high_pct: f64,
    pub pinned_provider: Option<String>,
    pub pinned_model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmEstimate {
    pub tasks: Vec<PlanTaskEstimate>,
    pub critical_path: Vec<String>,
    pub total_low_pct: f64,
    pub total_high_pct: f64,
}

/// Estimate cost per task from role/pins and config tier prices, before any provider call.
pub fn estimate_plan(dag: &Dag, config: &AppConfig) -> SwarmEstimate {
    let mut tasks = Vec::new();
    let mut total_low = 0.0;
    let mut total_high = 0.0;
    for t in dag.tasks() {
        let tier_idx = match t.role {
            Role::DocWriter => 1usize, // low
            Role::Explorer | Role::Reviewer | Role::Tester | Role::Coder => 2usize, // medium
            Role::Planner | Role::Integrator => 3usize, // high
        };
        let pinned_high = t.pinned_effort.as_deref() == Some("high");
        let idx = if pinned_high { 3 } else { tier_idx };
        let cost = config.router.cost_pct_by_tier[idx];
        let low = (cost * 0.8).min(100.0);
        let high = (cost * 1.6).min(100.0);
        total_low += low;
        total_high += high;
        tasks.push(PlanTaskEstimate {
            id: t.id.clone(),
            title: t.title.clone(),
            role: t.role,
            deps: t.deps.clone(),
            claimed_files: t.claimed_files.clone(),
            tier: hive_router::Tier::from_index(idx as u8).to_string(),
            est_low_pct: low,
            est_high_pct: high,
            pinned_provider: t.pinned_provider.clone(),
            pinned_model: t.pinned_model.clone(),
        });
    }
    SwarmEstimate {
        tasks,
        critical_path: dag.critical_path(),
        total_low_pct: total_low,
        total_high_pct: total_high,
    }
}

/// Claims overlap if they share an exact path or one is a path prefix of the other.
pub fn claims_overlap(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        s.replace('\\', "/")
            .trim_matches('/')
            .trim_start_matches("./")
            .to_ascii_lowercase()
    };
    let (a, b) = (norm(a), norm(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a == b || a.starts_with(&format!("{b}/")) || b.starts_with(&format!("{a}/"))
}

/// Set of files claimed by currently running tasks.
#[derive(Debug, Clone, Default)]
pub struct ClaimBook {
    claims: Vec<(String, String)>, // (task_id, file)
}

impl ClaimBook {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn can_claim(&self, task_id: &str, files: &[String]) -> bool {
        for (owner, held) in &self.claims {
            if owner == task_id {
                continue;
            }
            for f in files {
                if claims_overlap(f, held) {
                    return false;
                }
            }
        }
        true
    }

    pub fn claim(&mut self, task_id: &str, files: &[String]) {
        for f in files {
            if !self
                .claims
                .iter()
                .any(|(t, held)| t == task_id && held == f)
            {
                self.claims.push((task_id.to_string(), f.clone()));
            }
        }
    }

    pub fn release(&mut self, task_id: &str) {
        self.claims.retain(|(t, _)| t != task_id);
    }

    pub fn active_claims(&self) -> &[(String, String)] {
        &self.claims
    }
}

/// Return tasks that claim overlapping files (for integrator conflict resolution).
pub fn conflicting_tasks(tasks: &[DagTask]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    for i in 0..tasks.len() {
        for j in (i + 1)..tasks.len() {
            let overlap = tasks[i]
                .claimed_files
                .iter()
                .any(|a| tasks[j].claimed_files.iter().any(|b| claims_overlap(a, b)));
            if overlap {
                let pair = if tasks[i].id <= tasks[j].id {
                    (tasks[i].id.clone(), tasks[j].id.clone())
                } else {
                    (tasks[j].id.clone(), tasks[i].id.clone())
                };
                if seen.insert(pair.clone()) {
                    out.push(pair);
                }
            }
        }
    }
    out
}
