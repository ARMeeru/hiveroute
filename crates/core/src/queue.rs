//! Limit-aware task deferral queue: low, non-urgent tasks wait until the limit window resets.

use crate::config::AppConfig;
use crate::error::CoreError;
use crate::store::Store;
use hive_router::LimitWindow;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueJob {
    pub id: String,
    pub task_id: String,
    pub project_id: Option<String>,
    pub run_id: Option<String>,
    pub reason: Option<String>,
    pub due_at_unix: Option<i64>,
    pub urgent: bool,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

fn map_job(r: &rusqlite::Row<'_>) -> rusqlite::Result<QueueJob> {
    Ok(QueueJob {
        id: r.get(0)?,
        task_id: r.get(1)?,
        project_id: r.get(2)?,
        run_id: r.get(3)?,
        reason: r.get(4)?,
        due_at_unix: r.get(5)?,
        urgent: r.get::<_, i64>(6)? != 0,
        status: r.get(7)?,
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
    })
}

const JOB_COLS: &str =
    "id, task_id, project_id, run_id, reason, due_at_unix, urgent, status, created_at, updated_at";

/// Insert a deferred job for a task.
pub fn defer_task(
    store: &Store,
    task_id: &str,
    project_id: Option<&str>,
    run_id: Option<&str>,
    reason: &str,
    due_at_unix: i64,
) -> Result<QueueJob, CoreError> {
    let id = crate::new_id("job");
    let now = crate::now();
    {
        let conn = store.db().lock();
        conn.execute(
            "INSERT INTO queue_jobs(id, task_id, project_id, run_id, reason, due_at_unix, urgent, status, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, 'deferred', ?7, ?7)",
            rusqlite::params![id, task_id, project_id, run_id, reason, due_at_unix, now],
        )?;
        // Best effort update of the task status if the task exists.
        let _ = conn.execute(
            "UPDATE tasks SET status = 'deferred', updated_at = ?2 WHERE id = ?1",
            rusqlite::params![task_id, now],
        );
    }
    get_job(store, &id)
}

pub fn get_job(store: &Store, id: &str) -> Result<QueueJob, CoreError> {
    let conn = store.db().lock();
    let sql = format!("SELECT {JOB_COLS} FROM queue_jobs WHERE id = ?1");
    conn.query_row(&sql, rusqlite::params![id], map_job)
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => CoreError::NotFound(format!("queue job {id}")),
            other => CoreError::Db(other),
        })
}

/// List jobs (open by default: deferred or due).
pub fn list_queue(store: &Store, include_closed: bool) -> Result<Vec<QueueJob>, CoreError> {
    let conn = store.db().lock();
    let sql = format!(
        "SELECT {JOB_COLS} FROM queue_jobs {} ORDER BY due_at_unix ASC, created_at ASC, id ASC",
        if include_closed {
            ""
        } else {
            "WHERE status IN ('deferred', 'pending')"
        }
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], map_job)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Jobs whose due time has arrived (and are still deferred).
pub fn due_jobs(store: &Store, now_unix: i64) -> Result<Vec<QueueJob>, CoreError> {
    let conn = store.db().lock();
    let sql = format!(
        "SELECT {JOB_COLS} FROM queue_jobs WHERE status = 'deferred' AND (due_at_unix IS NULL OR due_at_unix <= ?1) ORDER BY due_at_unix ASC, id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params![now_unix], map_job)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn update_job_status(store: &Store, id: &str, status: &str) -> Result<QueueJob, CoreError> {
    {
        let conn = store.db().lock();
        let changed = conn.execute(
            "UPDATE queue_jobs SET status = ?2, updated_at = ?3 WHERE id = ?1",
            rusqlite::params![id, status, crate::now()],
        )?;
        if changed == 0 {
            return Err(CoreError::NotFound(format!("queue job {id}")));
        }
    }
    get_job(store, id)
}

/// If weekly limits are low and the task is not urgent, defer it until (just after) the weekly
/// window resets. Returns `Some(job)` when the task was deferred, `None` when it should run now.
#[allow(clippy::too_many_arguments)]
pub fn maybe_defer_for_limits(
    store: &Store,
    config: &AppConfig,
    task_id: &str,
    project_id: Option<&str>,
    run_id: Option<&str>,
    urgent: bool,
    limits: &[LimitWindow],
    now_unix: i64,
) -> Result<Option<QueueJob>, CoreError> {
    if urgent {
        return Ok(None);
    }
    let Some(week) = limits.iter().find(|w| w.duration_mins == 10_080) else {
        return Ok(None);
    };
    let remaining = week.remaining_pct();
    if remaining >= config.queue.low_watermark_pct {
        return Ok(None);
    }
    let base_due = week
        .resets_at
        .as_deref()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(now_unix + 3600)
        .max(now_unix);
    // Deterministic small jitter per task avoids a thundering herd right at reset.
    let jitter = if config.queue.jitter_secs == 0 {
        0
    } else {
        let mut h: u64 = 1469598103934665603;
        for b in task_id.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(1099511628211);
        }
        h % (config.queue.jitter_secs + 1)
    };
    let due = base_due + jitter as i64;
    let reason = format!(
        "weekly limit remaining {:.1}% < watermark {:.1}%; deferred until reset (due {due})",
        remaining, config.queue.low_watermark_pct
    );
    Ok(Some(defer_task(
        store, task_id, project_id, run_id, &reason, due,
    )?))
}

/// Marks due jobs as `ready` and returns them. Caller executes the tasks and marks them `done`.
pub fn claim_due_jobs(store: &Store, now_unix: i64) -> Result<Vec<QueueJob>, CoreError> {
    let jobs = due_jobs(store, now_unix)?;
    let mut out = Vec::new();
    for job in jobs {
        out.push(update_job_status(store, &job.id, "ready")?);
    }
    Ok(out)
}
