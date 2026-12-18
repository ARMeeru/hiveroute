//! Deterministic DAG scheduler with concurrency limit and file-claim locking.

use crate::error::CoreError;
use crate::swarm::dag::{ClaimBook, Dag, DagTask};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SchedStatus {
    Pending,
    Running,
    Completed,
    Failed,
    Cancelled,
    /// A dependency failed/was cancelled, so this task can never run.
    Blocked,
}

impl SchedStatus {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            SchedStatus::Completed
                | SchedStatus::Failed
                | SchedStatus::Cancelled
                | SchedStatus::Blocked
        )
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            SchedStatus::Pending => "pending",
            SchedStatus::Running => "running",
            SchedStatus::Completed => "completed",
            SchedStatus::Failed => "failed",
            SchedStatus::Cancelled => "cancelled",
            SchedStatus::Blocked => "blocked",
        }
    }
}

pub struct Scheduler {
    dag: Dag,
    max_concurrency: usize,
    statuses: HashMap<String, SchedStatus>,
    claims: ClaimBook,
    running: HashSet<String>,
}

impl Scheduler {
    pub fn new(dag: Dag, max_concurrency: usize) -> Result<Self, CoreError> {
        if max_concurrency == 0 {
            return Err(CoreError::Invalid("concurrency must be at least 1".into()));
        }
        let statuses = dag
            .tasks()
            .iter()
            .map(|t| (t.id.clone(), SchedStatus::Pending))
            .collect();
        Ok(Self {
            dag,
            max_concurrency,
            statuses,
            claims: ClaimBook::new(),
            running: HashSet::new(),
        })
    }

    /// Resume a scheduler from persisted statuses. Any task that was `Running` when the process
    /// died is reset to `Pending` (crash recovery); releases its claims.
    pub fn resume(
        dag: Dag,
        max_concurrency: usize,
        statuses: HashMap<String, SchedStatus>,
    ) -> Result<Self, CoreError> {
        let mut sched = Self::new(dag, max_concurrency)?;
        for task in sched.dag.tasks() {
            let st = statuses
                .get(&task.id)
                .copied()
                .unwrap_or(SchedStatus::Pending);
            let st = if st == SchedStatus::Running {
                SchedStatus::Pending
            } else {
                st
            };
            sched.statuses.insert(task.id.clone(), st);
        }
        // If a dependency failed, pending dependents should become Blocked on the next scheduling pass.
        Ok(sched)
    }

    pub fn dag(&self) -> &Dag {
        &self.dag
    }

    pub fn status(&self, id: &str) -> Option<SchedStatus> {
        self.statuses.get(id).copied()
    }

    pub fn statuses(&self) -> &HashMap<String, SchedStatus> {
        &self.statuses
    }

    pub fn running(&self) -> Vec<String> {
        let mut v: Vec<String> = self.running.iter().cloned().collect();
        v.sort();
        v
    }

    pub fn running_count(&self) -> usize {
        self.running.len()
    }

    pub fn active_claims(&self) -> &[(String, String)] {
        self.claims.active_claims()
    }

    pub fn is_done(&self) -> bool {
        self.running.is_empty() && self.statuses.values().all(|s| s.is_terminal())
    }

    pub fn progress(&self) -> f64 {
        let total = self.statuses.len();
        if total == 0 {
            return 1.0;
        }
        let terminal = self.statuses.values().filter(|s| s.is_terminal()).count();
        terminal as f64 / total as f64
    }

    fn mark_blocked_dependents(&mut self) {
        let order = self.dag.topo_order().to_vec();
        for id in order {
            if self.statuses.get(&id) != Some(&SchedStatus::Pending) {
                continue;
            }
            let deps = self
                .dag
                .task(&id)
                .map(|t| t.deps.clone())
                .unwrap_or_default();
            let blocked = deps.iter().any(|d| {
                matches!(
                    self.statuses.get(d),
                    Some(SchedStatus::Failed | SchedStatus::Cancelled | SchedStatus::Blocked)
                )
            });
            if blocked {
                self.statuses.insert(id.clone(), SchedStatus::Blocked);
            }
        }
    }

    /// Select and start as many ready tasks as concurrency and file claims allow.
    /// Starts are marked `Running` and their claims recorded before returning.
    pub fn schedule_ready(&mut self) -> Vec<String> {
        self.mark_blocked_dependents();
        let mut selected = Vec::new();
        if self.running.len() >= self.max_concurrency {
            return selected;
        }
        let order = self.dag.topo_order().to_vec();
        for id in order {
            if self.running.len() >= self.max_concurrency {
                break;
            }
            if self.statuses.get(&id) != Some(&SchedStatus::Pending) {
                continue;
            }
            let Some(task) = self.dag.task(&id) else {
                continue;
            };
            let deps_done = task
                .deps
                .iter()
                .all(|d| self.statuses.get(d) == Some(&SchedStatus::Completed));
            if !deps_done {
                continue;
            }
            if !self.claims.can_claim(&id, &task.claimed_files) {
                continue;
            }
            self.claims.claim(&id, &task.claimed_files);
            self.statuses.insert(id.clone(), SchedStatus::Running);
            self.running.insert(id.clone());
            selected.push(id);
        }
        selected
    }

    pub fn complete(&mut self, id: &str) {
        if self.running.remove(id) {
            self.claims.release(id);
            self.statuses.insert(id.to_string(), SchedStatus::Completed);
        }
    }

    pub fn fail(&mut self, id: &str) {
        if self.running.remove(id) {
            self.claims.release(id);
            self.statuses.insert(id.to_string(), SchedStatus::Failed);
        } else if self.statuses.get(id) == Some(&SchedStatus::Pending) {
            self.statuses.insert(id.to_string(), SchedStatus::Failed);
        }
    }

    pub fn cancel(&mut self, id: &str) {
        if self.running.remove(id) {
            self.claims.release(id);
            self.statuses.insert(id.to_string(), SchedStatus::Cancelled);
        } else if self.statuses.get(id) == Some(&SchedStatus::Pending) {
            self.statuses.insert(id.to_string(), SchedStatus::Cancelled);
        }
    }

    /// Re-open a failed task (e.g. merge queue check failed) and any dependents blocked by it.
    pub fn retry(&mut self, id: &str) -> Result<(), CoreError> {
        if !self.statuses.contains_key(id) {
            return Err(CoreError::NotFound(format!("task {id}")));
        }
        self.running.remove(id);
        self.claims.release(id);
        self.statuses.insert(id.to_string(), SchedStatus::Pending);
        let order = self.dag.topo_order().to_vec();
        let mut changed = true;
        while changed {
            changed = false;
            for tid in &order {
                if self.statuses.get(tid) != Some(&SchedStatus::Blocked) {
                    continue;
                }
                let deps = self
                    .dag
                    .task(tid)
                    .map(|t| t.deps.clone())
                    .unwrap_or_default();
                let still_blocked = deps.iter().any(|d| {
                    matches!(
                        self.statuses.get(d),
                        Some(SchedStatus::Failed | SchedStatus::Cancelled | SchedStatus::Blocked)
                    )
                });
                if !still_blocked {
                    self.statuses.insert(tid.clone(), SchedStatus::Pending);
                    changed = true;
                }
            }
        }
        Ok(())
    }

    /// Stop everything: cancel pending/running tasks, release all claims.
    pub fn cancel_all(&mut self) {
        let ids: Vec<String> = self.statuses.keys().cloned().collect();
        for id in ids {
            if let Some(SchedStatus::Pending | SchedStatus::Running) = self.statuses.get(&id) {
                self.cancel(&id);
            }
        }
        self.running.clear();
        self.claims = ClaimBook::new();
    }

    pub fn runnable_tasks(&self) -> Vec<&DagTask> {
        self.dag
            .tasks()
            .iter()
            .filter(|t| self.statuses.get(&t.id) == Some(&SchedStatus::Pending))
            .collect()
    }

    pub fn claim_conflicts_for(&self, task_id: &str) -> Vec<String> {
        let Some(task) = self.dag.task(task_id) else {
            return Vec::new();
        };
        self.claims
            .active_claims()
            .iter()
            .filter(|(owner, _)| owner != task_id)
            .filter(|(_, held)| {
                task.claimed_files
                    .iter()
                    .any(|f| crate::swarm::dag::claims_overlap(f, held))
            })
            .map(|(owner, file)| format!("{owner}:{file}"))
            .collect()
    }
}
