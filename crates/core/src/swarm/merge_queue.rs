//! Sequential merge queue with checks on the merged state and rollback on failure.

use crate::error::CoreError;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeStatus {
    Queued,
    Merged,
    Conflict,
    ChecksFailed,
    Requeued,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeEntry {
    pub task_id: String,
    pub branch: String,
    pub status: MergeStatus,
    pub attempt: u32,
    pub max_attempts: u32,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MergeQueue {
    entries: Vec<MergeEntry>,
    max_attempts: u32,
}

impl MergeQueue {
    pub fn new(max_attempts: u32) -> Self {
        Self {
            entries: Vec::new(),
            max_attempts: max_attempts.max(1),
        }
    }

    pub fn enqueue(&mut self, task_id: &str, branch: &str) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.task_id == task_id) {
            if e.status == MergeStatus::Requeued {
                e.status = MergeStatus::Queued;
            }
            return;
        }
        self.entries.push(MergeEntry {
            task_id: task_id.to_string(),
            branch: branch.to_string(),
            status: MergeStatus::Queued,
            attempt: 0,
            max_attempts: self.max_attempts,
            error: None,
        });
    }

    pub fn entries(&self) -> &[MergeEntry] {
        &self.entries
    }

    pub fn get(&self, task_id: &str) -> Option<&MergeEntry> {
        self.entries.iter().find(|e| e.task_id == task_id)
    }

    /// Next queued entry in FIFO order.
    pub fn next_queued(&mut self) -> Option<&mut MergeEntry> {
        self.entries
            .iter_mut()
            .find(|e| e.status == MergeStatus::Queued)
    }

    pub fn mark_merged(&mut self, task_id: &str) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.task_id == task_id) {
            e.status = MergeStatus::Merged;
            e.error = None;
        }
    }

    /// Record a failed merge attempt. The task is requeued while attempts remain, else failed.
    pub fn mark_retryable_failure(&mut self, task_id: &str, error: &str) -> MergeStatus {
        if let Some(e) = self.entries.iter_mut().find(|e| e.task_id == task_id) {
            e.attempt += 1;
            e.error = Some(error.to_string());
            if e.attempt < e.max_attempts {
                e.status = MergeStatus::Requeued;
            } else {
                e.status = MergeStatus::Failed;
            }
            e.status
        } else {
            MergeStatus::Failed
        }
    }

    pub fn has_pending(&self) -> bool {
        self.entries
            .iter()
            .any(|e| matches!(e.status, MergeStatus::Queued | MergeStatus::Requeued))
    }

    pub fn all_resolved(&self) -> bool {
        self.entries
            .iter()
            .all(|e| matches!(e.status, MergeStatus::Merged | MergeStatus::Failed))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "outcome",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum MergeOutcome {
    Merged {
        sha: Option<String>,
        already_up_to_date: bool,
    },
    Conflict {
        error: String,
    },
    ChecksFailed {
        error: String,
    },
}

fn git(root: &Path, args: &[&str]) -> Result<std::process::Output, CoreError> {
    Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| CoreError::Git(format!("failed to run git: {e}")))
}

fn git_ok(root: &Path, args: &[&str]) -> Result<String, CoreError> {
    let out = git(root, args)?;
    if !out.status.success() {
        return Err(CoreError::Git(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Merge `task_branch` into the currently checked-out integration branch in `integration_worktree`.
/// The merge is rolled back if `checks` fails on the merged state. The task branch is never
/// modified, so a failed merge can be retried after fixes.
pub fn merge_branch_with_checks(
    integration_worktree: &Path,
    task_branch: &str,
    integration_branch: &str,
    checks: &dyn Fn(&Path) -> Result<bool, String>,
) -> Result<MergeOutcome, CoreError> {
    let current = git_ok(integration_worktree, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if current != integration_branch {
        return Err(CoreError::Git(format!(
            "integration worktree is on branch {current}, expected {integration_branch}"
        )));
    }
    let pre_sha = git_ok(integration_worktree, &["rev-parse", "HEAD"])?;
    // Verify the branch exists.
    if !git(
        integration_worktree,
        &["rev-parse", "--verify", task_branch],
    )?
    .status
    .success()
    {
        return Ok(MergeOutcome::Conflict {
            error: format!("task branch {task_branch} does not exist"),
        });
    }
    let out = git(
        integration_worktree,
        &[
            "-c",
            "user.name=HiveRoute",
            "-c",
            "user.email=hiveroute@example.invalid",
            "merge",
            "--no-ff",
            "--no-edit",
            task_branch,
        ],
    )?;
    if !out.status.success() {
        let _ = git(integration_worktree, &["merge", "--abort"]);
        let _ = git(integration_worktree, &["reset", "--hard", &pre_sha]);
        return Ok(MergeOutcome::Conflict {
            error: format!(
                "merge conflict merging {task_branch}: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        });
    }
    let post_sha = git_ok(integration_worktree, &["rev-parse", "HEAD"])?;
    let already = post_sha == pre_sha;
    match checks(integration_worktree) {
        Ok(true) => Ok(MergeOutcome::Merged {
            sha: Some(post_sha),
            already_up_to_date: already,
        }),
        Ok(false) => {
            let _ = git(integration_worktree, &["reset", "--hard", &pre_sha]);
            Ok(MergeOutcome::ChecksFailed {
                error: format!(
                    "checks failed after merging {task_branch}; merge rolled back: post-merge checks failed"
                ),
            })
        }
        Err(msg) => {
            let _ = git(integration_worktree, &["reset", "--hard", &pre_sha]);
            Ok(MergeOutcome::ChecksFailed {
                error: format!(
                    "checks failed after merging {task_branch}; merge rolled back: {msg}"
                ),
            })
        }
    }
}
