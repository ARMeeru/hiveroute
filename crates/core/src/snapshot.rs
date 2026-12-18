//! Git snapshots and rollback for tasks and swarms.
//!
//! Before a task edits files we record the current HEAD, the working-tree diff and the list of
//! pre-existing untracked files, plus a snapshot ref `refs/hive/snapshots/<id>`. Rolling back
//! resets tracked files to the snapshot HEAD, re-applies the recorded pre-existing working-tree
//! patch (so unrelated edits the user had before the task survive), and removes untracked files
//! created after the snapshot while leaving pre-existing untracked files untouched. Pre-existing
//! untracked contents are backed up (bounded) so they survive even if a task commits them.

use crate::config::AppConfig;
use crate::error::CoreError;
use crate::store::Store;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotInfo {
    pub id: String,
    pub project_id: String,
    pub run_id: Option<String>,
    pub task_id: Option<String>,
    pub git_ref: Option<String>,
    pub head_sha: Option<String>,
    pub patch: Option<String>,
    pub untracked: Vec<String>,
    /// Hex-encoded contents of pre-existing untracked files (internal backup, not serialized).
    #[serde(skip)]
    pub untracked_blobs: std::collections::BTreeMap<String, String>,
    pub created_at: String,
}

impl SnapshotInfo {
    pub fn empty_untracked_blobs() -> std::collections::BTreeMap<String, String> {
        std::collections::BTreeMap::new()
    }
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
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn is_git_repo(root: &Path) -> bool {
    git(root, &["rev-parse", "--is-inside-work-tree"])
        .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true")
        .unwrap_or(false)
}

fn untracked_files(root: &Path) -> Vec<String> {
    git_ok(root, &["ls-files", "--others", "--exclude-standard"])
        .map(|s| {
            s.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn row_to_snapshot(r: &rusqlite::Row<'_>) -> rusqlite::Result<SnapshotInfo> {
    let untracked_json: Option<String> = r.get(7)?;
    let untracked_blobs_json: Option<String> = r.get(8)?;
    let untracked: Vec<String> = untracked_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let untracked_blobs: std::collections::BTreeMap<String, String> = untracked_blobs_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    Ok(SnapshotInfo {
        id: r.get(0)?,
        project_id: r.get(1)?,
        run_id: r.get(2)?,
        task_id: r.get(3)?,
        git_ref: r.get(4)?,
        head_sha: r.get(5)?,
        patch: r.get(6)?,
        untracked,
        untracked_blobs,
        created_at: r.get(9)?,
    })
}

const SNAP_COLS: &str = "id, project_id, run_id, task_id, git_ref, head_sha, patch, untracked_json, untracked_blobs_json, created_at";

/// Create a snapshot before an agent task edits files.
pub fn create_snapshot(
    store: &Store,
    root: &Path,
    project_id: &str,
    run_id: Option<&str>,
    task_id: Option<&str>,
) -> Result<SnapshotInfo, CoreError> {
    let id = crate::new_id("snp");
    let created_at = crate::now();
    let head_sha = git_ok(root, &["rev-parse", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string());
    let git_ref = head_sha
        .as_ref()
        .map(|_| format!("refs/hive/snapshots/{id}"));
    if let (Some(sha), Some(reference)) = (&head_sha, &git_ref) {
        git_ok(root, &["update-ref", reference, sha])?;
    }
    let patch_bytes = git(root, &["diff", "--binary", "HEAD"])?.stdout;
    let patch = if patch_bytes.is_empty() {
        None
    } else if patch_bytes.len() > 2 * 1024 * 1024 {
        Some("[patch omitted: larger than 2 MiB]".into())
    } else {
        Some(String::from_utf8_lossy(&patch_bytes).to_string())
    };
    let untracked = if head_sha.is_some() {
        untracked_files(root)
    } else {
        Vec::new()
    };
    let untracked_json = serde_json::to_string(&untracked)?;
    // Back up the contents of pre-existing untracked files (bounded) so rollback can restore
    // them even if the task ran `git add -A` and committed them.
    let mut untracked_blobs: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();
    let mut total_bytes = 0usize;
    for rel in &untracked {
        let p = root.join(rel);
        let Ok(meta) = std::fs::metadata(&p) else {
            continue;
        };
        if !meta.is_file() || meta.len() > 1_048_576 {
            continue;
        }
        if total_bytes + meta.len() as usize > 4 * 1_048_576 {
            break;
        }
        if let Ok(bytes) = std::fs::read(&p) {
            total_bytes += bytes.len();
            untracked_blobs.insert(rel.clone(), hex::encode(bytes));
        }
    }
    let blobs_json = serde_json::to_string(&untracked_blobs)?;
    {
        let conn = store.db().lock();
        conn.execute(
            "INSERT INTO snapshots(id, project_id, run_id, task_id, git_ref, head_sha, patch, untracked_json, untracked_blobs_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            rusqlite::params![id, project_id, run_id, task_id, git_ref, head_sha, patch, untracked_json, blobs_json, created_at],
        )?;
    }
    Ok(SnapshotInfo {
        id,
        project_id: project_id.to_string(),
        run_id: run_id.map(str::to_string),
        task_id: task_id.map(str::to_string),
        git_ref,
        head_sha,
        patch,
        untracked,
        untracked_blobs,
        created_at,
    })
}

pub fn get_snapshot(store: &Store, id: &str) -> Result<SnapshotInfo, CoreError> {
    let conn = store.db().lock();
    let sql = format!("SELECT {SNAP_COLS} FROM snapshots WHERE id = ?1");
    conn.query_row(&sql, rusqlite::params![id], row_to_snapshot)
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => CoreError::NotFound(format!("snapshot {id}")),
            other => CoreError::Db(other),
        })
}

fn apply_patch(root: &Path, patch: &str) -> Result<(), CoreError> {
    let mut child = Command::new("git")
        .args(["apply", "--whitespace=nowarn", "-"])
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| CoreError::Git(format!("failed to start git apply: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(patch.as_bytes())
            .map_err(|e| CoreError::Git(format!("failed to write patch: {e}")))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| CoreError::Git(format!("git apply failed: {e}")))?;
    if !out.status.success() {
        return Err(CoreError::Git(format!(
            "git apply failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

fn restore_snapshot(root: &Path, snap: &SnapshotInfo) -> Result<(), CoreError> {
    if !is_git_repo(root) {
        return Err(CoreError::Git(
            "rollback requires a git repository; no changes were discarded".into(),
        ));
    }
    let Some(sha) = &snap.head_sha else {
        return Err(CoreError::Git(
            "snapshot has no git HEAD (project was not a git repository); nothing rolled back"
                .into(),
        ));
    };
    git_ok(root, &["reset", "--hard", sha])?;
    if let Some(patch) = &snap.patch {
        if patch != "[patch omitted: larger than 2 MiB]" {
            apply_patch(root, patch)?;
        }
    }
    // Remove untracked files created after the snapshot, preserving pre-existing untracked ones.
    let allowed: std::collections::HashSet<&str> =
        snap.untracked.iter().map(String::as_str).collect();
    for file in untracked_files(root) {
        if !allowed.contains(file.as_str()) {
            let path = root.join(&file);
            if path.is_file() {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    // Restore pre-existing untracked file contents (even if a task committed/modified them).
    for (rel, hex_data) in &snap.untracked_blobs {
        if let Ok(bytes) = hex::decode(hex_data) {
            let path = root.join(rel);
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(&path, bytes);
        }
    }
    if let Some(reference) = &snap.git_ref {
        let _ = git(root, &["update-ref", "-d", reference]);
    }
    Ok(())
}

/// Roll back one task to its latest snapshot.
pub fn rollback_task(
    store: &Store,
    root: &Path,
    project_id: &str,
    task_id: &str,
) -> Result<SnapshotInfo, CoreError> {
    let snap = {
        let conn = store.db().lock();
        let sql = format!(
            "SELECT {SNAP_COLS} FROM snapshots WHERE project_id = ?1 AND task_id = ?2 ORDER BY created_at DESC, id DESC LIMIT 1"
        );
        conn.query_row(
            &sql,
            rusqlite::params![project_id, task_id],
            row_to_snapshot,
        )
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => {
                CoreError::NotFound(format!("snapshot for task {task_id}"))
            }
            other => CoreError::Db(other),
        })?
    };
    restore_snapshot(root, &snap)?;
    store.append_audit(
        "core",
        Some(task_id),
        "rollback.task",
        "allow",
        &format!("restored snapshot {} ({:?})", snap.id, snap.head_sha),
    )?;
    Ok(snap)
}

/// Roll back a whole swarm run to its earliest snapshot.
pub fn rollback_swarm(
    store: &Store,
    root: &Path,
    project_id: &str,
    run_id: &str,
) -> Result<SnapshotInfo, CoreError> {
    let snap = {
        let conn = store.db().lock();
        let sql = format!(
            "SELECT {SNAP_COLS} FROM snapshots WHERE project_id = ?1 AND run_id = ?2 ORDER BY created_at ASC, id ASC LIMIT 1"
        );
        conn.query_row(&sql, rusqlite::params![project_id, run_id], row_to_snapshot)
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => {
                    CoreError::NotFound(format!("snapshot for run {run_id}"))
                }
                other => CoreError::Db(other),
            })?
    };
    restore_snapshot(root, &snap)?;
    store.append_audit(
        "core",
        None,
        "rollback.swarm",
        "allow",
        &format!(
            "restored snapshot {} ({:?}) for run {run_id}",
            snap.id, snap.head_sha
        ),
    )?;
    Ok(snap)
}

/// Initialize a git repo for tests/demos (never called automatically on user projects).
pub fn init_git_repo(root: &Path, initial_commit: bool) -> Result<(), CoreError> {
    std::fs::create_dir_all(root)?;
    git_ok(root, &["init", "-q"])?;
    let _ = git(root, &["config", "user.email", "hiveroute@example.invalid"]);
    let _ = git(root, &["config", "user.name", "HiveRoute"]);
    let _ = git(root, &["config", "commit.gpgsign", "false"]);
    if initial_commit {
        git_ok(root, &["add", "-A"])?;
        let out = git(root, &["status", "--porcelain"])?;
        if !out.stdout.is_empty() {
            git_ok(root, &["commit", "-q", "-m", "chore: initial snapshot"])?;
        }
    }
    Ok(())
}

/// Files changed relative to HEAD (used for rollback summaries).
pub fn changed_files(root: &Path) -> Vec<PathBuf> {
    git(root, &["status", "--porcelain"])
        .ok()
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .filter_map(|l| l.get(3..).map(|s| root.join(s.trim())))
                .collect()
        })
        .unwrap_or_default()
}

pub fn snapshot_storage_dir(config: &AppConfig) -> PathBuf {
    config.data_dir().join("snapshots")
}
