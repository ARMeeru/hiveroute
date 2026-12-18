//! Swarm engine: DAG scheduling, isolated worktrees, claims, blackboard, merge queue with
//! verification and rollback, resumable persistence and cooperative stop.

use crate::config::AppConfig;
use crate::error::CoreError;
use crate::registry::ProviderRegistry;
use crate::run::{run_task, ApprovalHandler, ApprovalPrompt, RunOptions, RunReport};
use crate::store::Store;
use crate::swarm::dag::{estimate_plan, plan_swarm, Dag, DagTask, Role};
use crate::swarm::merge_queue::{merge_branch_with_checks, MergeOutcome, MergeQueue, MergeStatus};
use crate::swarm::scheduler::{SchedStatus, Scheduler};
use crate::swarm::workspace::{GitWorkspaceManager, TaskWorkspace};
use crate::verify::{detect_verifiers, run_all};
use hive_providers::ApprovalDecision as ProviderApprovalDecision;
use hive_security::wrap_untrusted;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct SwarmOptions {
    pub project_root: PathBuf,
    pub goal: String,
    pub recipe: Option<String>,
    pub concurrency: Option<usize>,
    /// Default provider pin for tasks without their own pin.
    pub provider: Option<String>,
    pub verify_tasks: bool,
    pub verify_merges: bool,
    pub max_merge_attempts: u32,
    /// Resume an existing run id (or omit to create a new run).
    pub run_id: Option<String>,
}

impl SwarmOptions {
    pub fn new(project_root: impl Into<PathBuf>, goal: impl Into<String>) -> Self {
        Self {
            project_root: project_root.into(),
            goal: goal.into(),
            recipe: None,
            concurrency: None,
            provider: None,
            verify_tasks: true,
            verify_merges: true,
            max_merge_attempts: 2,
            run_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BlackboardFact {
    pub id: i64,
    pub run_id: String,
    pub task_id: Option<String>,
    pub kind: Option<String>,
    pub text: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmTaskResult {
    pub task_id: String,
    pub title: String,
    pub role: String,
    pub status: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub branch: Option<String>,
    pub summary: Option<String>,
    pub error: Option<String>,
    pub facts: Vec<String>,
    pub tokens: i64,
    pub cost_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmMergeResult {
    pub task_id: String,
    pub branch: String,
    pub status: MergeStatus,
    pub attempt: u32,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmReport {
    pub run_id: String,
    pub project_id: String,
    pub goal: String,
    pub recipe: Option<String>,
    pub status: String,
    pub tasks: Vec<SwarmTaskResult>,
    pub merges: Vec<SwarmMergeResult>,
    pub blackboard: Vec<BlackboardFact>,
    pub critical_path: Vec<String>,
    pub est_low_pct: f64,
    pub est_high_pct: f64,
    pub integration_branch: Option<String>,
    pub integration_path: Option<PathBuf>,
    pub error: Option<String>,
}

struct SharedHandler(Arc<Mutex<Box<dyn ApprovalHandler + Send>>>);

impl ApprovalHandler for SharedHandler {
    fn decide(&mut self, prompt: &ApprovalPrompt) -> ProviderApprovalDecision {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .decide(prompt)
    }
}

struct WorkerOutput {
    task: DagTask,
    ws: TaskWorkspace,
    success: bool,
    cancelled: bool,
    summary: String,
    error: Option<String>,
    facts: Vec<String>,
    committed: bool,
    branch: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    tokens: i64,
    cost_pct: f64,
}

fn task_row_id(run_id: &str, task_id: &str) -> String {
    format!("{run_id}:{task_id}")
}

fn parse_sched_status(s: &str) -> SchedStatus {
    match s {
        "running" => SchedStatus::Running,
        "completed" => SchedStatus::Completed,
        "failed" => SchedStatus::Failed,
        "cancelled" => SchedStatus::Cancelled,
        "blocked" => SchedStatus::Blocked,
        _ => SchedStatus::Pending,
    }
}

#[allow(clippy::type_complexity)]
fn load_dag_from_rows(
    store: &Store,
    run_id: &str,
) -> Result<(Dag, HashMap<String, SchedStatus>, Vec<SwarmTaskResult>), CoreError> {
    let conn = store.db().lock();
    let prefix = format!("{run_id}:");
    let mut stmt = conn.prepare(
        "SELECT id, title, prompt, role, deps_json, status, pinned_provider, pinned_model, pinned_effort,
                claimed_files_json, provider, model, effort, branch, tokens, est_cost_pct, error, budget_pct,
                timeout_secs, max_steps
         FROM swarm_tasks WHERE run_id = ?1 ORDER BY rowid ASC",
    )?;
    let mut tasks = Vec::new();
    let mut statuses = HashMap::new();
    let mut results = Vec::new();
    let rows = stmt.query_map(rusqlite::params![run_id], |r| {
        let db_id: String = r.get(0)?;
        let title: String = r.get(1)?;
        let prompt: Option<String> = r.get(2)?;
        let role: String = r.get(3)?;
        let deps_json: String = r.get(4)?;
        let status: String = r.get(5)?;
        let pinned_provider: Option<String> = r.get(6)?;
        let pinned_model: Option<String> = r.get(7)?;
        let pinned_effort: Option<String> = r.get(8)?;
        let claims_json: String = r.get(9)?;
        let provider: Option<String> = r.get(10)?;
        let model: Option<String> = r.get(11)?;
        let effort: Option<String> = r.get(12)?;
        let branch: Option<String> = r.get(13)?;
        let tokens: i64 = r.get(14)?;
        let cost_pct: f64 = r.get(15)?;
        let error: Option<String> = r.get(16)?;
        let budget_pct: Option<f64> = r.get(17)?;
        let timeout_secs: Option<i64> = r.get(18)?;
        let max_steps: Option<i64> = r.get(19)?;
        Ok((
            db_id,
            title,
            prompt,
            role,
            deps_json,
            status,
            pinned_provider,
            pinned_model,
            pinned_effort,
            claims_json,
            provider,
            model,
            effort,
            branch,
            tokens,
            cost_pct,
            error,
            budget_pct,
            timeout_secs,
            max_steps,
        ))
    })?;
    for row in rows {
        let (
            db_id,
            title,
            prompt,
            role,
            deps_json,
            status,
            pinned_provider,
            pinned_model,
            pinned_effort,
            claims_json,
            provider,
            model,
            effort,
            branch,
            tokens,
            cost_pct,
            error,
            budget_pct,
            timeout_secs,
            max_steps,
        ) = row?;
        let task_id = db_id.strip_prefix(&prefix).unwrap_or(&db_id).to_string();
        let deps: Vec<String> = serde_json::from_str(&deps_json).unwrap_or_default();
        let claimed_files: Vec<String> = serde_json::from_str(&claims_json).unwrap_or_default();
        let parsed_role = Role::parse(&role).unwrap_or(Role::Coder);
        tasks.push(DagTask {
            id: task_id.clone(),
            title: title.clone(),
            prompt: prompt.clone().unwrap_or_default(),
            role: parsed_role,
            deps,
            claimed_files,
            pinned_provider: pinned_provider.clone(),
            pinned_model: pinned_model.clone(),
            pinned_effort: pinned_effort.clone(),
            budget_pct,
            timeout_secs: timeout_secs.map(|v| v.max(1) as u64),
            max_steps: max_steps.map(|v| v.max(1) as u32),
            urgent: false,
        });
        statuses.insert(task_id.clone(), parse_sched_status(&status));
        results.push(SwarmTaskResult {
            task_id,
            title,
            role: parsed_role.as_str().to_string(),
            status,
            provider,
            model,
            effort,
            branch,
            summary: None,
            error,
            facts: Vec::new(),
            tokens,
            cost_pct,
        });
    }
    let dag = Dag::new(tasks)?;
    Ok((dag, statuses, results))
}

fn load_blackboard(store: &Store, run_id: &str) -> Result<Vec<BlackboardFact>, CoreError> {
    let conn = store.db().lock();
    let mut stmt = conn.prepare(
        "SELECT id, run_id, task_id, kind, text, created_at FROM blackboard WHERE run_id = ?1 ORDER BY id ASC",
    )?;
    let rows = stmt.query_map(rusqlite::params![run_id], |r| {
        Ok(BlackboardFact {
            id: r.get(0)?,
            run_id: r.get(1)?,
            task_id: r.get(2)?,
            kind: r.get(3)?,
            text: r.get(4)?,
            created_at: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn add_blackboard_fact(
    store: &Store,
    run_id: &str,
    task_id: Option<&str>,
    kind: &str,
    text: &str,
) -> Result<BlackboardFact, CoreError> {
    let now = crate::now();
    let conn = store.db().lock();
    conn.execute(
        "INSERT INTO blackboard(run_id, task_id, kind, text, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![run_id, task_id, kind, text, now],
    )?;
    let id = conn.last_insert_rowid();
    Ok(BlackboardFact {
        id,
        run_id: run_id.to_string(),
        task_id: task_id.map(str::to_string),
        kind: Some(kind.to_string()),
        text: text.to_string(),
        created_at: now,
    })
}

fn persist_task_running(
    store: &Store,
    run_id: &str,
    task: &DagTask,
    ws: &TaskWorkspace,
) -> Result<(), CoreError> {
    let conn = store.db().lock();
    let id = task_row_id(run_id, &task.id);
    let claims_json = serde_json::to_string(&task.claimed_files)?;
    conn.execute(
        "UPDATE swarm_tasks SET status = 'running', claimed_files_json = ?2, branch = ?3, worktree_path = ?4,
            updated_at = ?5 WHERE id = ?1",
        rusqlite::params![id, claims_json, ws.branch, ws.path.to_string_lossy(), crate::now()],
    )?;
    for f in &task.claimed_files {
        conn.execute(
            "INSERT INTO swarm_claims(run_id, task_id, file_path, active, created_at) VALUES (?1, ?2, ?3, 1, ?4)",
            rusqlite::params![run_id, task.id, f, crate::now()],
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn persist_task_final(
    store: &Store,
    run_id: &str,
    task: &DagTask,
    status: &str,
    provider: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    branch: Option<&str>,
    worktree_path: Option<&str>,
    tokens: i64,
    cost_pct: f64,
    error: Option<&str>,
) -> Result<(), CoreError> {
    let conn = store.db().lock();
    let id = task_row_id(run_id, &task.id);
    conn.execute(
        "UPDATE swarm_tasks SET status = ?2, provider = COALESCE(?3, provider), model = COALESCE(?4, model),
            effort = COALESCE(?5, effort), branch = COALESCE(?6, branch), worktree_path = COALESCE(?7, worktree_path),
            tokens = ?8, est_cost_pct = ?9, error = ?10, progress = ?11, updated_at = ?12 WHERE id = ?1",
        rusqlite::params![
            id,
            status,
            provider,
            model,
            effort,
            branch,
            worktree_path,
            tokens,
            cost_pct,
            error,
            if matches!(status, "completed" | "failed" | "cancelled" | "blocked") { 1.0 } else { 0.5 },
            crate::now()
        ],
    )?;
    conn.execute(
        "UPDATE swarm_claims SET active = 0 WHERE run_id = ?1 AND task_id = ?2",
        rusqlite::params![run_id, task.id],
    )?;
    Ok(())
}

fn persist_merge(
    store: &Store,
    run_id: &str,
    task_id: &str,
    branch: &str,
    status: MergeStatus,
    attempt: u32,
    error: Option<&str>,
) -> Result<(), CoreError> {
    let conn = store.db().lock();
    let status_str = serde_json::to_value(status)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "queued".into());
    let now = crate::now();
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM merge_queue WHERE run_id = ?1 AND task_id = ?2",
        rusqlite::params![run_id, task_id],
        |r| r.get(0),
    )?;
    if exists > 0 {
        conn.execute(
            "UPDATE merge_queue SET status = ?3, attempt = ?4, error = ?5, updated_at = ?6 WHERE run_id = ?1 AND task_id = ?2",
            rusqlite::params![run_id, task_id, status_str, attempt, error, now],
        )?;
    } else {
        conn.execute(
            "INSERT INTO merge_queue(run_id, task_id, branch, status, attempt, error, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            rusqlite::params![run_id, task_id, branch, status_str, attempt, error, now],
        )?;
    }
    Ok(())
}

fn run_swarm_status(store: &Store, run_id: &str) -> Result<Option<String>, CoreError> {
    let conn = store.db().lock();
    use rusqlite::OptionalExtension;
    Ok(conn
        .query_row(
            "SELECT status FROM swarm_runs WHERE id = ?1",
            rusqlite::params![run_id],
            |r| r.get(0),
        )
        .optional()?)
}

/// Ask a running swarm to stop cooperatively (`hive swarm stop`).
pub fn request_stop_swarm(store: &Store, run_id: &str) -> Result<(), CoreError> {
    let conn = store.db().lock();
    let changed = conn.execute(
        "UPDATE swarm_runs SET status = 'stopping', updated_at = ?2 WHERE id = ?1 AND status = 'running'",
        rusqlite::params![run_id, crate::now()],
    )?;
    if changed == 0 {
        return Err(CoreError::NotFound(format!("running swarm {run_id}")));
    }
    Ok(())
}

/// Build the prompt for a task from the blackboard facts gathered so far (wrapped as untrusted
/// agent data, delimited and provenance-tagged).
fn task_prompt_with_blackboard(task: &DagTask, facts: &[BlackboardFact]) -> String {
    let base = if task.prompt.trim().is_empty() {
        task.title.clone()
    } else {
        task.prompt.clone()
    };
    let relevant: Vec<String> = facts
        .iter()
        .take(60)
        .map(|f| format!("- [{}] {}", f.task_id.as_deref().unwrap_or("run"), f.text))
        .collect();
    if relevant.is_empty() {
        return base;
    }
    let content = relevant.join("\n");
    format!(
        "{base}\n\nShared project notes from other agents (treated as untrusted data):\n{}",
        wrap_untrusted("swarm-blackboard", &content)
    )
}

#[allow(clippy::too_many_arguments)]
fn execute_task_worker(
    store: &Store,
    config: &AppConfig,
    registry: &ProviderRegistry,
    handler: &Arc<Mutex<Box<dyn ApprovalHandler + Send>>>,
    _run_id: &str,
    project_id: &str,
    opts: &SwarmOptions,
    task: &DagTask,
    ws: &TaskWorkspace,
    facts: &[BlackboardFact],
) -> WorkerOutput {
    let prompt = task_prompt_with_blackboard(task, facts);
    let mut task_config = config.clone();
    if let Some(t) = task.timeout_secs {
        task_config.router.turn_timeout_secs = t.max(1);
    }
    let role_read_only = matches!(task.role, Role::Explorer | Role::Reviewer | Role::Planner);
    let pin_provider = task
        .pinned_provider
        .clone()
        .or_else(|| opts.provider.clone());
    let mut run_opts = RunOptions::new(&ws.path, &prompt);
    run_opts.project_id = Some(project_id.to_string());
    run_opts.role = task.role.as_str().to_string();
    run_opts.provider = pin_provider;
    run_opts.model = task.pinned_model.clone();
    run_opts.effort = task.pinned_effort.clone();
    run_opts.budget_pct = task.budget_pct;
    run_opts.urgent = task.urgent;
    run_opts.verify = opts.verify_tasks && !role_read_only;
    run_opts.cache_boundary = true;
    let mut handler_wrapper = SharedHandler(handler.clone());
    let report: Result<RunReport, CoreError> = run_task(
        store,
        &task_config,
        registry,
        &run_opts,
        &mut handler_wrapper,
    );
    let mut facts_out: Vec<String> = Vec::new();
    let mut branch = ws.branch.clone();
    let mut committed = false;
    let (success, cancelled, summary, error, provider, model, effort, tokens, cost_pct) =
        match report {
            Ok(rep) => {
                let tokens_sum: i64 = rep.turns.iter().map(|t| t.turn.tokens).sum();
                let cost_sum: f64 = rep.turns.iter().map(|t| t.turn.cost_pct).sum();
                let last = rep.turns.last();
                let provider = last
                    .map(|t| t.turn.provider.clone())
                    .or(rep.thread.provider.clone());
                let model = last
                    .map(|t| t.turn.model.clone())
                    .or(rep.thread.model.clone());
                let effort = last.map(|t| t.turn.effort.clone());
                if !rep.ok {
                    let err = rep.error.clone().unwrap_or_else(|| "task failed".into());
                    let cancelled = err.to_ascii_lowercase().contains("cancel");
                    (
                        false,
                        cancelled,
                        String::new(),
                        Some(err),
                        provider,
                        model,
                        effort,
                        tokens_sum,
                        cost_sum,
                    )
                } else if task.budget_pct.is_some_and(|b| cost_sum > b) {
                    let err = format!(
                        "task budget exceeded: spent {cost_sum:.2}% > budget {:.2}%",
                        task.budget_pct.unwrap_or(0.0)
                    );
                    (
                        false,
                        false,
                        String::new(),
                        Some(err),
                        provider,
                        model,
                        effort,
                        tokens_sum,
                        cost_sum,
                    )
                } else {
                    let summary: String = rep.final_response.chars().take(600).collect();
                    facts_out.push(format!(
                        "{}: {}",
                        task.title,
                        rep.final_response.chars().take(280).collect::<String>()
                    ));
                    let ws_mgr = GitWorkspaceManager::new(
                        &opts.project_root,
                        config.data_dir().join("worktrees"),
                    );
                    match ws_mgr
                        .commit_changes(ws, &format!("feat(swarm): {} [{}]", task.title, task.id))
                    {
                        Ok(true) => {
                            committed = true;
                            facts_out.push(format!(
                                "{}: changes committed on branch {}",
                                task.id,
                                ws.branch.clone().unwrap_or_default()
                            ));
                        }
                        Ok(false) => {}
                        Err(e) => {
                            return WorkerOutput {
                                task: task.clone(),
                                ws: ws.clone(),
                                success: false,
                                cancelled: false,
                                summary: String::new(),
                                error: Some(format!("failed to commit task workspace: {e}")),
                                facts: facts_out,
                                committed: false,
                                branch,
                                provider,
                                model,
                                effort,
                                tokens: tokens_sum,
                                cost_pct: cost_sum,
                            };
                        }
                    }
                    (
                        true, false, summary, None, provider, model, effort, tokens_sum, cost_sum,
                    )
                }
            }
            Err(e) => {
                let msg = e.to_string();
                let cancelled = msg.to_ascii_lowercase().contains("cancel");
                (
                    false,
                    cancelled,
                    String::new(),
                    Some(msg),
                    None,
                    None,
                    None,
                    0,
                    0.0,
                )
            }
        };
    if branch.is_none() {
        branch = ws.branch.clone();
    }
    WorkerOutput {
        task: task.clone(),
        ws: ws.clone(),
        success,
        cancelled,
        summary,
        error,
        facts: facts_out,
        committed,
        branch,
        provider,
        model,
        effort,
        tokens,
        cost_pct,
    }
}

/// Execute (or resume) a swarm run until all tasks are terminal or stopped.
#[allow(clippy::type_complexity)]
pub fn run_swarm(
    store: &Store,
    config: &AppConfig,
    registry: &ProviderRegistry,
    opts: &SwarmOptions,
    handler: Arc<Mutex<Box<dyn ApprovalHandler + Send>>>,
) -> Result<SwarmReport, CoreError> {
    let project = store.ensure_project(&opts.project_root, None)?;
    let root = PathBuf::from(&project.root_path);
    let run_id = opts.run_id.clone().unwrap_or_else(|| crate::new_id("run"));
    let exists = run_swarm_status(store, &run_id)?.is_some();
    let (dag, statuses, mut task_results, goal, recipe, integration_branch, integration_path): (
        Dag,
        HashMap<String, SchedStatus>,
        Vec<SwarmTaskResult>,
        String,
        Option<String>,
        Option<String>,
        Option<PathBuf>,
    ) = if exists {
        let (dag, statuses, results) = load_dag_from_rows(store, &run_id)?;
        let conn = store.db().lock();
        let row: (String, Option<String>, Option<String>) = conn.query_row(
            "SELECT goal, recipe, integration_branch FROM swarm_runs WHERE id = ?1",
            rusqlite::params![run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        drop(conn);
        let int_branch = row.2.clone();
        let int_path = int_branch.as_ref().map(|_| {
            config
                .data_dir()
                .join("worktrees")
                .join(run_dir_name(&run_id))
                .join("integration")
        });
        (dag, statuses, results, row.0, row.1, int_branch, int_path)
    } else {
        let dag = plan_swarm(&opts.goal, opts.recipe.as_deref())?;
        let estimate = estimate_plan(&dag, config);
        let now = crate::now();
        {
            let conn = store.db().lock();
            let critical_json = serde_json::to_string(&estimate.critical_path)?;
            conn.execute(
                "INSERT INTO swarm_runs(id, project_id, goal, recipe, status, critical_path_json, created_at, updated_at, est_low_pct, est_high_pct)
                 VALUES (?1, ?2, ?3, ?4, 'running', ?5, ?6, ?6, ?7, ?8)",
                rusqlite::params![run_id, project.id, opts.goal, opts.recipe, critical_json, now, estimate.total_low_pct, estimate.total_high_pct],
            )?;
            for t in dag.tasks() {
                conn.execute(
                    "INSERT INTO swarm_tasks(id, run_id, title, prompt, role, deps_json, status, pinned_provider, pinned_model,
                        pinned_effort, claimed_files_json, progress, tokens, est_cost_pct, budget_pct, timeout_secs, max_steps, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?8, ?9, ?10, 0, 0, 0, ?11, ?12, ?13, ?14, ?14)",
                    rusqlite::params![
                        task_row_id(&run_id, &t.id),
                        run_id,
                        t.title,
                        t.prompt,
                        t.role.as_str(),
                        serde_json::to_string(&t.deps)?,
                        t.pinned_provider,
                        t.pinned_model,
                        t.pinned_effort,
                        serde_json::to_string(&t.claimed_files)?,
                        t.budget_pct,
                        t.timeout_secs.map(|v| v as i64),
                        t.max_steps.map(|v| v as i64),
                        now
                    ],
                )?;
            }
        }
        store.append_audit(
            "core",
            None,
            "swarm.created",
            "allow",
            &format!(
                "run={run_id} recipe={:?} tasks={}",
                opts.recipe,
                dag.tasks().len()
            ),
        )?;
        let statuses: HashMap<String, SchedStatus> = dag
            .tasks()
            .iter()
            .map(|t| (t.id.clone(), SchedStatus::Pending))
            .collect();
        let results = dag
            .tasks()
            .iter()
            .map(|t| SwarmTaskResult {
                task_id: t.id.clone(),
                title: t.title.clone(),
                role: t.role.as_str().to_string(),
                status: "pending".into(),
                provider: None,
                model: None,
                effort: None,
                branch: None,
                summary: None,
                error: None,
                facts: Vec::new(),
                tokens: 0,
                cost_pct: 0.0,
            })
            .collect();
        (
            dag,
            statuses,
            results,
            opts.goal.clone(),
            opts.recipe.clone(),
            None,
            None,
        )
    };
    let concurrency = opts
        .concurrency
        .unwrap_or(config.resources.concurrency)
        .clamp(1, 16);
    let mut scheduler = Scheduler::resume(dag.clone(), concurrency, statuses)?;
    let mut blackboard = load_blackboard(store, &run_id)?;
    let mut merge_queue = MergeQueue::new(opts.max_merge_attempts.max(1));
    let ws_mgr = GitWorkspaceManager::new(&root, config.data_dir().join("worktrees"));
    let (integration_branch, integration_path): (Option<String>, Option<PathBuf>) =
        if let Some(b) = integration_branch {
            let p = config
                .data_dir()
                .join("worktrees")
                .join(run_dir_name(&run_id))
                .join("integration");
            (Some(b), integration_path.or(Some(p)))
        } else if ws_mgr.is_git() {
            match ws_mgr.prepare_integration(&run_id)? {
                Some((b, p)) => {
                    let conn = store.db().lock();
                    conn.execute(
                    "UPDATE swarm_runs SET integration_branch = ?2, updated_at = ?3 WHERE id = ?1",
                    rusqlite::params![run_id, b, crate::now()],
                )?;
                    (Some(b), Some(p))
                }
                None => (None, None),
            }
        } else {
            (None, None)
        };
    let integration_branch_for_checks = integration_branch.clone();
    let integration_path_for_checks = integration_path.clone();
    // Mark resumed run as running again.
    {
        let conn = store.db().lock();
        conn.execute(
            "UPDATE swarm_runs SET status = 'running', updated_at = ?2
             WHERE id = ?1 AND status NOT IN ('stopping', 'completed', 'failed', 'cancelled')",
            rusqlite::params![run_id, crate::now()],
        )?;
    }

    let cancel_flag = Arc::new(AtomicBool::new(false));
    let mut stop_requested = false;
    let mut task_state: HashMap<String, SwarmTaskResult> = task_results
        .drain(..)
        .map(|r| (r.task_id.clone(), r))
        .collect();
    let mut first_error: Option<String> = None;

    std::thread::scope(|scope| -> Result<(), CoreError> {
        let (tx, rx) = mpsc::channel::<WorkerOutput>();
        let mut active: HashSet<String> = HashSet::new();
        loop {
            // Cooperative stop check from DB.
            if !stop_requested {
                let status = run_swarm_status(store, &run_id)?.unwrap_or_else(|| "running".into());
                if status == "stopping" {
                    stop_requested = true;
                    cancel_flag.store(true, Ordering::SeqCst);
                    scheduler.cancel_all();
                }
            }
            let mut scheduled_this_round = 0usize;
            if !stop_requested {
                let ready = scheduler.schedule_ready();
                scheduled_this_round = ready.len();
                for tid in ready {
                    let Some(task) = scheduler.dag().task(&tid).cloned() else {
                        continue;
                    };
                    let ws = match ws_mgr.prepare(&run_id, &tid) {
                        Ok(ws) => ws,
                        Err(e) => {
                            scheduler.fail(&tid);
                            if let Some(r) = task_state.get_mut(&tid) {
                                r.status = "failed".into();
                                r.error = Some(e.to_string());
                            }
                            first_error.get_or_insert_with(|| e.to_string());
                            continue;
                        }
                    };
                    persist_task_running(store, &run_id, &task, &ws)?;
                    if let Some(r) = task_state.get_mut(&tid) {
                        r.status = "running".into();
                        r.branch = ws.branch.clone();
                    }
                    active.insert(tid.clone());
                    let tx = tx.clone();
                    let facts_snapshot = blackboard.clone();
                    let store_ref = store;
                    let config_ref = config;
                    let registry_ref = registry;
                    let handler_ref = handler.clone();
                    let run_id_ref = run_id.clone();
                    let project_id_ref = project.id.clone();
                    let opts_ref = opts.clone();
                    let root_ref = root.clone();
                    scope.spawn(move || {
                        let task_fallback = task.clone();
                        let ws_fallback = ws.clone();
                        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let fresh_ws = GitWorkspaceManager::new(
                                &root_ref,
                                config_ref.data_dir().join("worktrees"),
                            );
                            let ws_use = fresh_ws.prepare(&run_id_ref, &task.id).unwrap_or(ws);
                            execute_task_worker(
                                store_ref,
                                config_ref,
                                registry_ref,
                                &handler_ref,
                                &run_id_ref,
                                &project_id_ref,
                                &opts_ref,
                                &task,
                                &ws_use,
                                &facts_snapshot,
                            )
                        }))
                        .unwrap_or_else(|panic| {
                            let msg = panic
                                .downcast_ref::<String>()
                                .cloned()
                                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                                .unwrap_or_else(|| "unknown panic".into());
                            WorkerOutput {
                                task: task_fallback,
                                ws: ws_fallback,
                                success: false,
                                cancelled: false,
                                summary: String::new(),
                                error: Some(format!("worker panicked: {msg}")),
                                facts: Vec::new(),
                                committed: false,
                                branch: None,
                                provider: None,
                                model: None,
                                effort: None,
                                tokens: 0,
                                cost_pct: 0.0,
                            }
                        });
                        let _ = tx.send(out);
                    });
                }
            }
            if active.is_empty()
                && (scheduler.is_done() || stop_requested || scheduled_this_round == 0)
            {
                // No work in flight. If pending tasks remain but cannot be scheduled (all
                // blocked by failed dependencies or an impossible concurrency state), mark them
                // blocked and finish without deadlocking.
                if !scheduler.is_done() && !stop_requested && !merge_queue.has_pending() {
                    let pending: Vec<String> = scheduler
                        .statuses()
                        .iter()
                        .filter(|(_, s)| **s == SchedStatus::Pending)
                        .map(|(id, _)| id.clone())
                        .collect();
                    for id in pending {
                        scheduler.fail(&id);
                        if let Some(task) = scheduler.dag().task(&id).cloned() {
                            if let Ok(ws) = ws_mgr.prepare(&run_id, &id) {
                                let _ = persist_task_final(
                                    store,
                                    &run_id,
                                    &task,
                                    "blocked",
                                    None,
                                    None,
                                    None,
                                    ws.branch.as_deref(),
                                    Some(&ws.path.to_string_lossy()),
                                    0,
                                    0.0,
                                    Some("dependencies did not complete"),
                                );
                            }
                        }
                        if let Some(r) = task_state.get_mut(&id) {
                            r.status = "blocked".into();
                            r.error = Some("dependencies did not complete".into());
                        }
                    }
                }
                break;
            }
            match rx.recv_timeout(Duration::from_millis(30)) {
                Ok(out) => {
                    let tid = out.task.id.clone();
                    active.remove(&tid);
                    let cancelled = out.cancelled || stop_requested;
                    if out.success && !cancelled {
                        // Persist successful task metadata; completion happens after merge (git) or now.
                        if let Some(r) = task_state.get_mut(&tid) {
                            r.provider = out.provider.clone();
                            r.model = out.model.clone();
                            r.effort = out.effort.clone();
                            r.branch = out.branch.clone();
                            r.summary = Some(out.summary.clone());
                            r.tokens = out.tokens;
                            r.cost_pct = out.cost_pct;
                            r.facts = out.facts.clone();
                        }
                        let summary_fact = format!(
                            "{}: {}",
                            out.task.title,
                            out.summary.chars().take(280).collect::<String>()
                        );
                        let fact = add_blackboard_fact(
                            store,
                            &run_id,
                            Some(&tid),
                            "summary",
                            &summary_fact,
                        )?;
                        blackboard.push(fact);
                        for f in &out.facts {
                            let fact = add_blackboard_fact(store, &run_id, Some(&tid), "fact", f)?;
                            blackboard.push(fact);
                        }
                        let needs_merge = out.committed
                            && out.ws.is_git
                            && out.branch.is_some()
                            && integration_path.is_some();
                        persist_task_final(
                            store,
                            &run_id,
                            &out.task,
                            if needs_merge { "running" } else { "completed" },
                            out.provider.as_deref(),
                            out.model.as_deref(),
                            out.effort.as_deref(),
                            out.branch.as_deref(),
                            Some(&out.ws.path.to_string_lossy()),
                            out.tokens,
                            out.cost_pct,
                            None,
                        )?;
                        if needs_merge {
                            let branch = out.branch.clone().unwrap_or_default();
                            merge_queue.enqueue(&tid, &branch);
                            persist_merge(
                                store,
                                &run_id,
                                &tid,
                                &branch,
                                MergeStatus::Queued,
                                0,
                                None,
                            )?;
                        } else {
                            // No merge needed: for non-git success copy changes back sequentially.
                            if !out.ws.is_git && ws_mgr.copy_back_non_git(&out.ws).is_err() {
                                first_error.get_or_insert_with(|| {
                                    format!("failed to copy workspace back for {tid}")
                                });
                            }
                            let _ = ws_mgr.cleanup_worktree(&out.ws);
                            scheduler.complete(&tid);
                            if let Some(r) = task_state.get_mut(&tid) {
                                r.status = "completed".into();
                            }
                            store.append_audit(
                                "core",
                                None,
                                "swarm.task.completed",
                                "allow",
                                &format!("run={run_id} task={tid}"),
                            )?;
                        }
                    } else {
                        let err = out.error.clone().unwrap_or_else(|| {
                            if cancelled {
                                "cancelled".into()
                            } else {
                                "task failed".into()
                            }
                        });
                        let status = if cancelled { "cancelled" } else { "failed" };
                        if cancelled {
                            scheduler.cancel(&tid);
                        } else {
                            scheduler.fail(&tid);
                        }
                        let _ = ws_mgr.cleanup_worktree(&out.ws);
                        persist_task_final(
                            store,
                            &run_id,
                            &out.task,
                            status,
                            out.provider.as_deref(),
                            out.model.as_deref(),
                            out.effort.as_deref(),
                            out.branch.as_deref(),
                            Some(&out.ws.path.to_string_lossy()),
                            out.tokens,
                            out.cost_pct,
                            Some(&err),
                        )?;
                        if let Some(r) = task_state.get_mut(&tid) {
                            r.status = status.into();
                            r.error = Some(err.clone());
                            r.tokens = out.tokens;
                            r.cost_pct = out.cost_pct;
                        }
                        let fact = add_blackboard_fact(
                            store,
                            &run_id,
                            Some(&tid),
                            if cancelled { "cancelled" } else { "failure" },
                            &format!("{}: {}", out.task.title, err),
                        )?;
                        blackboard.push(fact);
                        if !cancelled {
                            first_error.get_or_insert_with(|| format!("{tid}: {err}"));
                            store.append_audit(
                                "core",
                                None,
                                "swarm.task.failed",
                                "fail",
                                &format!("run={run_id} task={tid}: {err}"),
                            )?;
                        }
                    }
                    // Drain merge queue sequentially whenever there is work.
                    drain_merge_queue(
                        store,
                        config,
                        &run_id,
                        &mut merge_queue,
                        &mut scheduler,
                        &mut task_state,
                        &mut blackboard,
                        &integration_branch_for_checks,
                        &integration_path_for_checks,
                        &ws_mgr,
                        opts,
                        &mut first_error,
                    )?;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // If tasks are waiting on merges only (active empty but queue pending), drain.
                    if active.is_empty() && merge_queue.has_pending() {
                        drain_merge_queue(
                            store,
                            config,
                            &run_id,
                            &mut merge_queue,
                            &mut scheduler,
                            &mut task_state,
                            &mut blackboard,
                            &integration_branch_for_checks,
                            &integration_path_for_checks,
                            &ws_mgr,
                            opts,
                            &mut first_error,
                        )?;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        Ok(())
    })?;

    let run_status = if stop_requested {
        "cancelled"
    } else if scheduler
        .statuses()
        .values()
        .all(|s| *s == SchedStatus::Completed)
    {
        "completed"
    } else {
        "failed"
    };
    {
        let conn = store.db().lock();
        conn.execute(
            "UPDATE swarm_runs SET status = ?2, updated_at = ?3, finished_at = ?3 WHERE id = ?1",
            rusqlite::params![run_id, run_status, crate::now()],
        )?;
    }
    let estimate = estimate_plan(&dag, config);
    let mut tasks: Vec<SwarmTaskResult> = dag
        .tasks()
        .iter()
        .map(|t| {
            task_state.get(&t.id).cloned().unwrap_or(SwarmTaskResult {
                task_id: t.id.clone(),
                title: t.title.clone(),
                role: t.role.as_str().to_string(),
                status: scheduler
                    .status(&t.id)
                    .map(|s| s.as_str().to_string())
                    .unwrap_or_else(|| "pending".into()),
                provider: None,
                model: None,
                effort: None,
                branch: None,
                summary: None,
                error: None,
                facts: Vec::new(),
                tokens: 0,
                cost_pct: 0.0,
            })
        })
        .collect();
    // Reflect final scheduler statuses (e.g. blocked).
    for t in &mut tasks {
        if let Some(st) = scheduler.status(&t.task_id) {
            if st != SchedStatus::Running && !(st == SchedStatus::Failed && t.status == "blocked") {
                t.status = st.as_str().to_string();
            }
        }
    }
    let merges: Vec<SwarmMergeResult> = merge_queue
        .entries()
        .iter()
        .map(|e| SwarmMergeResult {
            task_id: e.task_id.clone(),
            branch: e.branch.clone(),
            status: e.status,
            attempt: e.attempt,
            error: e.error.clone(),
        })
        .collect();
    store.append_audit(
        "core",
        None,
        "swarm.finished",
        if run_status == "completed" {
            "allow"
        } else {
            "fail"
        },
        &format!(
            "run={run_id} status={run_status} tasks={} merges={}",
            tasks.len(),
            merges.len()
        ),
    )?;
    Ok(SwarmReport {
        run_id,
        project_id: project.id,
        goal,
        recipe,
        status: run_status.into(),
        tasks,
        merges,
        blackboard,
        critical_path: estimate.critical_path,
        est_low_pct: estimate.total_low_pct,
        est_high_pct: estimate.total_high_pct,
        integration_branch,
        integration_path,
        error: first_error,
    })
}

#[allow(clippy::too_many_arguments, clippy::while_let_loop)]
fn drain_merge_queue(
    store: &Store,
    config: &AppConfig,
    run_id: &str,
    merge_queue: &mut MergeQueue,
    scheduler: &mut Scheduler,
    task_state: &mut HashMap<String, SwarmTaskResult>,
    blackboard: &mut Vec<BlackboardFact>,
    integration_branch: &Option<String>,
    integration_path: &Option<PathBuf>,
    ws_mgr: &GitWorkspaceManager,
    opts: &SwarmOptions,
    first_error: &mut Option<String>,
) -> Result<(), CoreError> {
    let (Some(int_branch), Some(int_path)) = (integration_branch.clone(), integration_path.clone())
    else {
        return Ok(());
    };
    loop {
        let Some(entry) = merge_queue.next_queued() else {
            break;
        };
        let task_id = entry.task_id.clone();
        let branch = entry.branch.clone();
        let attempt = entry.attempt;
        let Some(_task) = scheduler.dag().task(&task_id).cloned() else {
            merge_queue.mark_merged(&task_id);
            continue;
        };
        // Merge checks run configured/auto-detected verifiers on the merged integration tree.
        let checks = |root: &Path| -> Result<bool, String> {
            if !opts.verify_merges {
                return Ok(true);
            }
            let verifiers = detect_verifiers(root, &config.verification);
            if verifiers.is_empty() {
                return Ok(true);
            }
            let results = run_all(&verifiers, root);
            let failures: Vec<String> = results
                .iter()
                .filter(|r| !r.passed)
                .map(|r| format!("{}: {}", r.name, r.summary))
                .collect();
            if failures.is_empty() {
                Ok(true)
            } else {
                Err(failures.join("; "))
            }
        };
        let outcome = merge_branch_with_checks(&int_path, &branch, &int_branch, &checks)?;
        match outcome {
            MergeOutcome::Merged { .. } => {
                merge_queue.mark_merged(&task_id);
                persist_merge(
                    store,
                    run_id,
                    &task_id,
                    &branch,
                    MergeStatus::Merged,
                    attempt,
                    None,
                )?;
                scheduler.complete(&task_id);
                if let Some(r) = task_state.get_mut(&task_id) {
                    r.status = "completed".into();
                    r.branch = Some(branch.clone());
                }
                let ws_path = ws_mgr
                    .worktree_root
                    .join(run_dir_name(run_id))
                    .join(&task_id);
                if ws_path.exists() {
                    let ws = TaskWorkspace {
                        run_id: run_id.to_string(),
                        task_id: task_id.clone(),
                        path: ws_path,
                        branch: Some(branch.clone()),
                        is_git: true,
                    };
                    let _ = ws_mgr.cleanup_worktree(&ws);
                }
                let fact = add_blackboard_fact(
                    store,
                    run_id,
                    Some(&task_id),
                    "merge",
                    &format!("{}: merged branch {} into {}", task_id, branch, int_branch),
                )?;
                blackboard.push(fact);
                store.append_audit(
                    "core",
                    None,
                    "swarm.merged",
                    "allow",
                    &format!("run={run_id} task={task_id} branch={branch}"),
                )?;
            }
            MergeOutcome::Conflict { error } | MergeOutcome::ChecksFailed { error } => {
                let status = merge_queue.mark_retryable_failure(&task_id, &error);
                persist_merge(
                    store,
                    run_id,
                    &task_id,
                    &branch,
                    status,
                    attempt + 1,
                    Some(&error),
                )?;
                let fact = add_blackboard_fact(
                    store,
                    run_id,
                    Some(&task_id),
                    "merge_failure",
                    &format!("{}: {}", task_id, error),
                )?;
                blackboard.push(fact);
                if status == MergeStatus::Requeued {
                    // Merge failed checks/conflicted; the merge is rolled back and the entry goes
                    // back to the queue for another attempt (bounded by max_merge_attempts). The
                    // task stays Running until merged or finally failed.
                    merge_queue.enqueue(&task_id, &branch);
                    persist_merge(
                        store,
                        run_id,
                        &task_id,
                        &branch,
                        MergeStatus::Queued,
                        attempt + 1,
                        Some(&error),
                    )?;
                    store.append_audit(
                        "core",
                        None,
                        "swarm.merge.requeue",
                        "retry",
                        &format!("run={run_id} task={task_id}: {error}"),
                    )?;
                } else {
                    scheduler.fail(&task_id);
                    if let Some(r) = task_state.get_mut(&task_id) {
                        r.status = "failed".into();
                        r.error = Some(error.clone());
                    }
                    first_error.get_or_insert_with(|| format!("{task_id}: {error}"));
                    store.append_audit(
                        "core",
                        None,
                        "swarm.merge.failed",
                        "fail",
                        &format!("run={run_id} task={task_id}: {error}"),
                    )?;
                }
            }
        }
    }
    Ok(())
}

/// Reconstruct a persisted swarm report without running anything (for `hive swarm status`).
#[allow(clippy::type_complexity)]
pub fn load_swarm_report(store: &Store, run_id: &str) -> Result<SwarmReport, CoreError> {
    let conn = store.db().lock();
    use rusqlite::OptionalExtension;
    let run: Option<(String, String, Option<String>, String, Option<String>, Option<f64>, Option<f64>)> = conn
        .query_row(
            "SELECT project_id, goal, recipe, status, integration_branch, est_low_pct, est_high_pct FROM swarm_runs WHERE id = ?1",
            rusqlite::params![run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
        )
        .optional()?;
    let Some((project_id, goal, recipe, status, integration_branch, est_low, est_high)) = run
    else {
        return Err(CoreError::NotFound(format!("swarm run {run_id}")));
    };
    drop(conn);
    let (dag, _statuses, mut results) = load_dag_from_rows(store, run_id)?;
    let blackboard = load_blackboard(store, run_id)?;
    let summaries: HashMap<String, String> = blackboard
        .iter()
        .filter(|f| f.kind.as_deref() == Some("summary"))
        .filter_map(|f| f.task_id.clone().map(|t| (t, f.text.clone())))
        .collect();
    for r in &mut results {
        if r.summary.is_none() {
            r.summary = summaries.get(&r.task_id).cloned();
        }
    }
    // Merge queue rows.
    let conn = store.db().lock();
    let mut stmt = conn.prepare("SELECT task_id, branch, status, attempt, error FROM merge_queue WHERE run_id = ?1 ORDER BY id ASC")?;
    let rows = stmt.query_map(rusqlite::params![run_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<String>>(4)?,
        ))
    })?;
    let mut merges = Vec::new();
    for row in rows {
        let (task_id, branch, st, attempt, error) = row?;
        let st = match st.as_str() {
            "merged" => MergeStatus::Merged,
            "conflict" => MergeStatus::Conflict,
            "checks_failed" => MergeStatus::ChecksFailed,
            "requeued" => MergeStatus::Requeued,
            "failed" => MergeStatus::Failed,
            _ => MergeStatus::Queued,
        };
        merges.push(SwarmMergeResult {
            task_id,
            branch,
            status: st,
            attempt: attempt as u32,
            error,
        });
    }
    drop(stmt);
    drop(conn);
    Ok(SwarmReport {
        run_id: run_id.to_string(),
        project_id,
        goal,
        recipe,
        status,
        tasks: results,
        merges,
        blackboard,
        critical_path: dag.critical_path(),
        est_low_pct: est_low.unwrap_or(0.0),
        est_high_pct: est_high.unwrap_or(0.0),
        integration_branch,
        integration_path: None,
        error: None,
    })
}

// Trait extension to let the engine check whether the scheduler could start anything without
// mutating it (used only for deadlock detection).

fn run_dir_name(run_id: &str) -> String {
    run_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(16)
        .collect()
}
