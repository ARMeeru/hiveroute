//! Task workspaces: git worktrees with one branch per agent, or temp copies for non-git projects.

use crate::error::CoreError;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskWorkspace {
    pub run_id: String,
    pub task_id: String,
    pub path: PathBuf,
    pub branch: Option<String>,
    pub is_git: bool,
}

#[derive(Debug, Clone)]
pub struct GitWorkspaceManager {
    pub project_root: PathBuf,
    pub worktree_root: PathBuf,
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

fn short_id(id: &str) -> String {
    let clean: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    clean.chars().take(16).collect()
}

impl GitWorkspaceManager {
    pub fn new(project_root: impl Into<PathBuf>, worktree_root: impl Into<PathBuf>) -> Self {
        Self {
            project_root: project_root.into(),
            worktree_root: worktree_root.into(),
        }
    }

    pub fn is_git(&self) -> bool {
        git(&self.project_root, &["rev-parse", "--is-inside-work-tree"])
            .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true")
            .unwrap_or(false)
    }

    pub fn integration_branch_name(run_id: &str) -> String {
        format!("hive/run/{}", short_id(run_id))
    }

    pub fn task_branch_name(run_id: &str, task_id: &str) -> String {
        format!("hive/{}/{}", short_id(run_id), short_id(task_id))
    }

    /// Create (or reuse) the integration worktree and branch for a swarm run.
    pub fn prepare_integration(
        &self,
        run_id: &str,
    ) -> Result<Option<(String, PathBuf)>, CoreError> {
        if !self.is_git() {
            return Ok(None);
        }
        let branch = Self::integration_branch_name(run_id);
        let path = self
            .worktree_root
            .join(short_id(run_id))
            .join("integration");
        if path.exists() {
            return Ok(Some((branch, path)));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let exists = git(
            &self.project_root,
            &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
        )?
        .status
        .success();
        let path_str = path.to_string_lossy().to_string();
        if exists {
            git_ok(
                &self.project_root,
                &["worktree", "add", "-q", &path_str, &branch],
            )?;
        } else {
            git_ok(
                &self.project_root,
                &["worktree", "add", "-q", "-b", &branch, &path_str, "HEAD"],
            )?;
        }
        Ok(Some((branch, path)))
    }

    /// Prepare an isolated workspace for one task.
    pub fn prepare(&self, run_id: &str, task_id: &str) -> Result<TaskWorkspace, CoreError> {
        let path = self
            .worktree_root
            .join(short_id(run_id))
            .join(short_id(task_id));
        if self.is_git() {
            let branch = Self::task_branch_name(run_id, task_id);
            if path.exists() {
                let cur = git_ok(&path, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_default();
                if cur == branch {
                    return Ok(TaskWorkspace {
                        run_id: run_id.to_string(),
                        task_id: task_id.to_string(),
                        path,
                        branch: Some(branch),
                        is_git: true,
                    });
                }
            }
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let path_str = path.to_string_lossy().to_string();
            // Remove stale worktree registration if the directory disappeared.
            if !path.exists() {
                let _ = git(&self.project_root, &["worktree", "prune"]);
            }
            let branch_exists = git(
                &self.project_root,
                &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
            )?
            .status
            .success();
            if branch_exists {
                git_ok(
                    &self.project_root,
                    &["worktree", "add", "-q", &path_str, &branch],
                )?;
            } else {
                git_ok(
                    &self.project_root,
                    &["worktree", "add", "-q", "-b", &branch, &path_str, "HEAD"],
                )?;
            }
            Ok(TaskWorkspace {
                run_id: run_id.to_string(),
                task_id: task_id.to_string(),
                path,
                branch: Some(branch),
                is_git: true,
            })
        } else {
            if !path.exists() {
                copy_project_tree(&self.project_root, &path)?;
            }
            Ok(TaskWorkspace {
                run_id: run_id.to_string(),
                task_id: task_id.to_string(),
                path,
                branch: None,
                is_git: false,
            })
        }
    }

    /// Commit any changes made in the task workspace so they can be merged. Returns true if a
    /// commit was created.
    pub fn commit_changes(&self, ws: &TaskWorkspace, message: &str) -> Result<bool, CoreError> {
        if !ws.is_git {
            return Ok(false);
        }
        let status = git_ok(&ws.path, &["status", "--porcelain"])?;
        if status.trim().is_empty() {
            return Ok(false);
        }
        git_ok(&ws.path, &["add", "-A"])?;
        git_ok(
            &ws.path,
            &[
                "-c",
                "user.name=HiveRoute",
                "-c",
                "user.email=hiveroute@example.invalid",
                "commit",
                "-q",
                "-m",
                message,
            ],
        )?;
        Ok(true)
    }

    /// Remove the task worktree (keeping its branch for audit/merge history).
    pub fn cleanup_worktree(&self, ws: &TaskWorkspace) -> Result<(), CoreError> {
        if ws.is_git {
            let path_str = ws.path.to_string_lossy().to_string();
            let _ = git(
                &self.project_root,
                &["worktree", "remove", "--force", &path_str],
            );
            let _ = git(&self.project_root, &["worktree", "prune"]);
        } else if ws.path.exists() {
            let _ = std::fs::remove_dir_all(&ws.path);
        }
        Ok(())
    }

    /// Copy a non-git task workspace back into the project root after successful verification.
    pub fn copy_back_non_git(&self, ws: &TaskWorkspace) -> Result<(), CoreError> {
        if ws.is_git {
            return Ok(());
        }
        copy_contents(
            &ws.path,
            &self.project_root,
            &[".git", "target", "node_modules"],
        )
    }
}

const SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".hive",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
];

fn copy_project_tree(src: &Path, dst: &Path) -> Result<(), CoreError> {
    copy_contents(src, dst, SKIP_DIRS)
}

fn copy_contents(src: &Path, dst: &Path, skip: &[&str]) -> Result<(), CoreError> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if skip.iter().any(|s| *s == name_str) {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        if entry.file_type()?.is_dir() {
            copy_contents(&from, &to, skip)?;
        } else if entry.file_type()?.is_file() {
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}
