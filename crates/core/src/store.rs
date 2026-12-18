//! High-level persistence helpers over SQLite.

use crate::db::Database;
use crate::error::CoreError;
use crate::models::*;
use hive_providers::{RateLimitWindowInfo, UsageSnapshot};
use hive_router::OutcomeCell;
use hive_security::{AuditChain, AuditEntry};
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::path::Path;

pub struct Store {
    db: Database,
}

fn normalize_root(path: &Path) -> Result<String, CoreError> {
    let abs = std::path::absolute(path)?;
    let resolved = if abs.exists() {
        std::fs::canonicalize(&abs).unwrap_or(abs)
    } else {
        abs
    };
    #[cfg(windows)]
    {
        let s = resolved.to_string_lossy().to_string();
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            if rest.len() >= 2 && rest.as_bytes()[1] == b':' {
                return Ok(rest.to_string());
            }
        }
        Ok(s)
    }
    #[cfg(not(windows))]
    Ok(resolved.to_string_lossy().to_string())
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, CoreError> {
        Ok(Self {
            db: Database::open(path)?,
        })
    }

    pub fn open_in_memory() -> Result<Self, CoreError> {
        Ok(Self {
            db: Database::open_in_memory()?,
        })
    }

    pub fn db(&self) -> &Database {
        &self.db
    }

    pub fn migrate(&self) -> Result<Vec<u32>, CoreError> {
        self.db.migrate()
    }

    // ---- projects ----

    pub fn ensure_project(&self, root: &Path, name: Option<&str>) -> Result<Project, CoreError> {
        let root_path = normalize_root(root)?;
        let conn = self.db.lock();
        if let Some(p) = query_project_by_root(&conn, &root_path)? {
            let now = crate::now();
            conn.execute(
                "UPDATE projects SET last_opened_at = ?1, updated_at = ?2 WHERE id = ?3",
                params![now, now, p.id],
            )?;
            return query_project_by_id(&conn, &p.id)?
                .ok_or_else(|| CoreError::NotFound("project".into()));
        }
        let id = crate::new_id("prj");
        let now = crate::now();
        let name = name
            .map(str::to_string)
            .or_else(|| root.file_name().map(|n| n.to_string_lossy().to_string()))
            .unwrap_or_else(|| "project".into());
        conn.execute(
            "INSERT INTO projects(id, name, root_path, created_at, updated_at, last_opened_at)
             VALUES (?1, ?2, ?3, ?4, ?4, ?4)",
            params![id, name, root_path, now],
        )?;
        query_project_by_id(&conn, &id)?.ok_or_else(|| CoreError::NotFound("project".into()))
    }

    pub fn get_project(&self, id: &str) -> Result<Project, CoreError> {
        let conn = self.db.lock();
        query_project_by_id(&conn, id)?.ok_or_else(|| CoreError::NotFound(format!("project {id}")))
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, CoreError> {
        let conn = self.db.lock();
        let mut stmt = conn.prepare("SELECT id, name, root_path, created_at, updated_at, last_opened_at FROM projects ORDER BY updated_at DESC, id")?;
        let rows = stmt.query_map([], map_project)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // ---- threads ----

    pub fn create_thread(&self, project_id: &str, title: &str) -> Result<Thread, CoreError> {
        let conn = self.db.lock();
        let id = crate::new_id("thr");
        let now = crate::now();
        conn.execute(
            "INSERT INTO threads(id, project_id, title, status, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'idle', ?4, ?4)",
            params![id, project_id, title, now],
        )?;
        query_thread(&conn, &id)?.ok_or_else(|| CoreError::NotFound("thread".into()))
    }

    pub fn get_thread(&self, id: &str) -> Result<Thread, CoreError> {
        let conn = self.db.lock();
        query_thread(&conn, id)?.ok_or_else(|| CoreError::NotFound(format!("thread {id}")))
    }

    pub fn list_threads(&self, project_id: &str) -> Result<Vec<Thread>, CoreError> {
        let conn = self.db.lock();
        let mut stmt = conn.prepare(
            "SELECT id, project_id, title, provider, model, effort, status, created_at, updated_at
             FROM threads WHERE project_id = ?1 ORDER BY updated_at DESC, id",
        )?;
        let rows = stmt.query_map(params![project_id], map_thread)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn update_thread_route(
        &self,
        id: &str,
        provider: Option<&str>,
        model: Option<&str>,
        effort: Option<&str>,
        status: Option<&str>,
    ) -> Result<(), CoreError> {
        let conn = self.db.lock();
        conn.execute(
            "UPDATE threads SET
                provider = COALESCE(?2, provider),
                model = COALESCE(?3, model),
                effort = COALESCE(?4, effort),
                status = COALESCE(?5, status),
                updated_at = ?6
             WHERE id = ?1",
            params![id, provider, model, effort, status, crate::now()],
        )?;
        Ok(())
    }

    // ---- tasks ----

    pub fn create_task(&self, new: &NewTask) -> Result<Task, CoreError> {
        let conn = self.db.lock();
        let id = crate::new_id("tsk");
        let now = crate::now();
        conn.execute(
            "INSERT INTO tasks(id, project_id, thread_id, parent_task_id, title, prompt, role, status,
                priority, urgent, pinned_provider, pinned_model, pinned_effort, routing_mode,
                budget_pct, attempts, max_attempts, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, 0, ?16, ?17, ?17)",
            params![
                id,
                new.project_id,
                new.thread_id,
                new.parent_task_id,
                new.title,
                new.prompt,
                new.role,
                new.status,
                new.priority,
                new.urgent as i64,
                new.pinned_provider,
                new.pinned_model,
                new.pinned_effort,
                new.routing_mode,
                new.budget_pct,
                new.max_attempts,
                now
            ],
        )?;
        query_task(&conn, &id)?.ok_or_else(|| CoreError::NotFound("task".into()))
    }

    pub fn get_task(&self, id: &str) -> Result<Task, CoreError> {
        let conn = self.db.lock();
        query_task(&conn, id)?.ok_or_else(|| CoreError::NotFound(format!("task {id}")))
    }

    pub fn list_tasks(&self, project_id: &str) -> Result<Vec<Task>, CoreError> {
        let conn = self.db.lock();
        let mut stmt = conn.prepare(
            "SELECT id, project_id, thread_id, parent_task_id, title, prompt, role, status, priority,
                    urgent, pinned_provider, pinned_model, pinned_effort, routing_mode, budget_pct,
                    attempts, max_attempts, created_at, updated_at, completed_at
             FROM tasks WHERE project_id = ?1 ORDER BY created_at DESC, id",
        )?;
        let rows = stmt.query_map(params![project_id], map_task)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn update_task_status(&self, id: &str, status: &str) -> Result<(), CoreError> {
        let conn = self.db.lock();
        let now = crate::now();
        let completed = matches!(status, "done" | "failed" | "cancelled").then_some(now.clone());
        conn.execute(
            "UPDATE tasks SET status = ?2, updated_at = ?3, completed_at = COALESCE(?4, completed_at) WHERE id = ?1",
            params![id, status, now, completed],
        )?;
        Ok(())
    }

    pub fn increment_task_attempts(&self, id: &str) -> Result<i64, CoreError> {
        let conn = self.db.lock();
        conn.execute(
            "UPDATE tasks SET attempts = attempts + 1, updated_at = ?2 WHERE id = ?1",
            params![id, crate::now()],
        )?;
        let attempts: i64 = conn.query_row(
            "SELECT attempts FROM tasks WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?;
        Ok(attempts)
    }

    // ---- turns ----

    pub fn create_turn(&self, new: &NewTurn) -> Result<Turn, CoreError> {
        let conn = self.db.lock();
        let id = crate::new_id("trn");
        let now = crate::now();
        conn.execute(
            "INSERT INTO turns(id, task_id, thread_id, provider, model, effort, tier, task_type,
                prompt, tokens, input_tokens, output_tokens, limit_before_json, cost_pct,
                cost_is_estimated, duration_ms, status, escalation, router_decision_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, 0, 0, ?10, 0, 0, 0, 'running', ?11, ?12, ?13)",
            params![
                id,
                new.task_id,
                new.thread_id,
                new.provider,
                new.model,
                new.effort,
                new.tier,
                new.task_type,
                new.prompt,
                new.limit_before_json,
                new.escalation,
                new.router_decision_json,
                now
            ],
        )?;
        query_turn(&conn, &id)?.ok_or_else(|| CoreError::NotFound("turn".into()))
    }

    /// Finish a turn and index its prompt/response in the FTS history table.
    pub fn finish_turn(&self, turn_id: &str, finish: &FinishTurn) -> Result<Turn, CoreError> {
        let conn = self.db.lock();
        let now = crate::now();
        let existing = query_turn(&conn, turn_id)?
            .ok_or_else(|| CoreError::NotFound(format!("turn {turn_id}")))?;
        conn.execute(
            "UPDATE turns SET response = ?2, tokens = ?3, input_tokens = ?4, output_tokens = ?5,
                limit_after_json = ?6, cost_pct = ?7, cost_is_estimated = ?8, duration_ms = ?9,
                status = ?10, error = ?11
             WHERE id = ?1",
            params![
                turn_id,
                finish.response,
                finish.tokens,
                finish.input_tokens,
                finish.output_tokens,
                finish.limit_after_json,
                finish.cost_pct,
                finish.cost_is_estimated as i64,
                finish.duration_ms,
                finish.status,
                finish.error
            ],
        )?;
        // Replace any prior FTS row for this turn (idempotent re-finish).
        conn.execute(
            "DELETE FROM history_fts WHERE kind = 'turn' AND ref_id = ?1",
            params![turn_id],
        )?;
        let index_text = match &finish.response {
            Some(resp) if !resp.is_empty() => format!("{}\n{}", existing.prompt, resp),
            _ => existing.prompt.clone(),
        };
        insert_history_fts(
            &conn,
            "turn",
            turn_id,
            Some(&existing.task_id),
            project_id_for_task(&conn, &existing.task_id)?.as_deref(),
            &index_text,
        )?;
        let _ = now;
        query_turn(&conn, turn_id)?.ok_or_else(|| CoreError::NotFound(format!("turn {turn_id}")))
    }

    pub fn get_turn(&self, id: &str) -> Result<Turn, CoreError> {
        let conn = self.db.lock();
        query_turn(&conn, id)?.ok_or_else(|| CoreError::NotFound(format!("turn {id}")))
    }

    pub fn list_turns(&self, task_id: &str) -> Result<Vec<Turn>, CoreError> {
        let conn = self.db.lock();
        let mut stmt = conn.prepare(
            "SELECT id, task_id, thread_id, provider, model, effort, tier, task_type, prompt, response,
                    tokens, input_tokens, output_tokens, limit_before_json, limit_after_json, cost_pct,
                    cost_is_estimated, duration_ms, status, error, escalation, router_decision_json, created_at
             FROM turns WHERE task_id = ?1 ORDER BY created_at ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![task_id], map_turn)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn list_turns_by_thread(&self, thread_id: &str) -> Result<Vec<Turn>, CoreError> {
        let conn = self.db.lock();
        let mut stmt = conn.prepare(
            "SELECT id, task_id, thread_id, provider, model, effort, tier, task_type, prompt, response,
                    tokens, input_tokens, output_tokens, limit_before_json, limit_after_json, cost_pct,
                    cost_is_estimated, duration_ms, status, error, escalation, router_decision_json, created_at
             FROM turns WHERE thread_id = ?1 ORDER BY created_at ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![thread_id], map_turn)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn get_router_decision_json(&self, turn_id: &str) -> Result<serde_json::Value, CoreError> {
        let conn = self.db.lock();
        let raw: Option<String> = conn
            .query_row(
                "SELECT router_decision_json FROM turns WHERE id = ?1",
                params![turn_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(raw) = raw else {
            return Err(CoreError::NotFound(format!("turn {turn_id}")));
        };
        Ok(serde_json::from_str(&raw)?)
    }

    // ---- provider events ----

    pub fn insert_event(
        &self,
        thread_id: Option<&str>,
        task_id: Option<&str>,
        turn_id: Option<&str>,
        provider: Option<&str>,
        kind: &str,
        payload_json: &str,
    ) -> Result<i64, CoreError> {
        let conn = self.db.lock();
        conn.execute(
            "INSERT INTO provider_events(thread_id, task_id, turn_id, provider, kind, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![thread_id, task_id, turn_id, provider, kind, payload_json, crate::now()],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn list_events_for_turn(
        &self,
        turn_id: &str,
    ) -> Result<Vec<ProviderEventRecord>, CoreError> {
        let conn = self.db.lock();
        let mut stmt = conn.prepare(
            "SELECT id, thread_id, task_id, turn_id, provider, kind, payload_json, created_at
             FROM provider_events WHERE turn_id = ?1 ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![turn_id], map_event)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn list_events_for_thread(
        &self,
        thread_id: &str,
    ) -> Result<Vec<ProviderEventRecord>, CoreError> {
        let conn = self.db.lock();
        let mut stmt = conn.prepare(
            "SELECT id, thread_id, task_id, turn_id, provider, kind, payload_json, created_at
             FROM provider_events WHERE thread_id = ?1 ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![thread_id], map_event)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // ---- verifications ----

    #[allow(clippy::too_many_arguments)]
    pub fn insert_verification(
        &self,
        task_id: &str,
        turn_id: Option<&str>,
        command: &str,
        status: &str,
        baseline_status: Option<&str>,
        output: &str,
        duration_ms: i64,
    ) -> Result<i64, CoreError> {
        let conn = self.db.lock();
        conn.execute(
            "INSERT INTO verifications(task_id, turn_id, command, status, baseline_status, output, duration_ms, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![task_id, turn_id, command, status, baseline_status, output, duration_ms, crate::now()],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn list_verifications(&self, task_id: &str) -> Result<Vec<VerificationRecord>, CoreError> {
        let conn = self.db.lock();
        let mut stmt = conn.prepare(
            "SELECT id, task_id, turn_id, command, status, baseline_status, output, duration_ms, created_at
             FROM verifications WHERE task_id = ?1 ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![task_id], |r| {
            Ok(VerificationRecord {
                id: r.get(0)?,
                task_id: r.get(1)?,
                turn_id: r.get(2)?,
                command: r.get(3)?,
                status: r.get(4)?,
                baseline_status: r.get(5)?,
                output: r.get(6)?,
                duration_ms: r.get(7)?,
                created_at: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // ---- provider model preferences ----

    /// Persist whether a provider model participates in routing and model pickers.
    /// Rows are upserted; absent rows are treated as enabled.
    pub fn set_model_enabled(
        &self,
        provider: &str,
        model: &str,
        enabled: bool,
    ) -> Result<(), CoreError> {
        let provider = provider.trim();
        let model = model.trim();
        if provider.is_empty() || model.is_empty() {
            return Err(CoreError::Invalid(
                "provider and model must be non-empty".into(),
            ));
        }
        let conn = self.db.lock();
        conn.execute(
            "INSERT INTO provider_model_prefs(provider, model, enabled, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(provider, model) DO UPDATE SET
                 enabled = excluded.enabled,
                 updated_at = excluded.updated_at",
            params![provider, model, enabled as i64, crate::now()],
        )?;
        Ok(())
    }

    /// Every explicitly disabled `(provider, model)` pair, ordered deterministically.
    pub fn list_disabled_models(&self) -> Result<Vec<(String, String)>, CoreError> {
        let conn = self.db.lock();
        let mut stmt = conn.prepare(
            "SELECT provider, model FROM provider_model_prefs
             WHERE enabled = 0 ORDER BY provider, model",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Whether a model is enabled. Unknown pairs default to enabled.
    pub fn is_model_enabled(&self, provider: &str, model: &str) -> Result<bool, CoreError> {
        let conn = self.db.lock();
        let enabled: Option<i64> = conn
            .query_row(
                "SELECT enabled FROM provider_model_prefs WHERE provider = ?1 AND model = ?2",
                params![provider.trim(), model.trim()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(enabled.map(|v| v != 0).unwrap_or(true))
    }

    // ---- usage samples ----

    pub fn record_usage_sample(
        &self,
        provider: &str,
        turn_id: Option<&str>,
        task_id: Option<&str>,
        snapshot: &UsageSnapshot,
    ) -> Result<(), CoreError> {
        let conn = self.db.lock();
        let captured_at = crate::now();
        let snapshot_id = crate::new_id("usg");
        let raw = serde_json::to_string(snapshot)?;
        if snapshot.limits.is_empty() {
            conn.execute(
                "INSERT INTO usage_samples(snapshot_id, provider, turn_id, task_id, captured_at, window_mins, used_pct, remaining_pct, resets_at_unix, raw_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, NULL, NULL, ?6)",
                params![snapshot_id, provider, turn_id, task_id, captured_at, raw],
            )?;
        } else {
            for w in &snapshot.limits {
                conn.execute(
                    "INSERT INTO usage_samples(snapshot_id, provider, turn_id, task_id, captured_at, window_mins, used_pct, remaining_pct, resets_at_unix, raw_json)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        snapshot_id,
                        provider,
                        turn_id,
                        task_id,
                        captured_at,
                        w.window_mins.map(i64::from),
                        w.used_pct,
                        w.remaining_pct,
                        w.resets_at_unix,
                        raw
                    ],
                )?;
            }
        }
        Ok(())
    }

    pub fn latest_usage(&self, provider: &str) -> Result<Option<UsageSnapshot>, CoreError> {
        let conn = self.db.lock();
        let snapshot_id: Option<String> = conn
            .query_row(
                "SELECT snapshot_id FROM usage_samples WHERE provider = ?1 ORDER BY id DESC LIMIT 1",
                params![provider],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let Some(snapshot_id) = snapshot_id else {
            return Ok(None);
        };
        let mut stmt = conn.prepare(
            "SELECT window_mins, used_pct, remaining_pct, resets_at_unix FROM usage_samples
             WHERE snapshot_id = ?1 ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![snapshot_id], |r| {
            let window_mins: Option<i64> = r.get(0)?;
            Ok(RateLimitWindowInfo {
                window_mins: window_mins.map(|m| m as u32),
                used_pct: r.get::<_, Option<f64>>(1)?.unwrap_or(0.0),
                remaining_pct: r.get::<_, Option<f64>>(2)?.unwrap_or(100.0),
                resets_at_unix: r.get(3)?,
                slot: None,
            })
        })?;
        let mut limits = rows.collect::<Result<Vec<_>, _>>()?;
        // Keep deterministic order by window duration then used pct.
        limits.sort_by(|a, b| {
            a.window_mins
                .cmp(&b.window_mins)
                .then_with(|| a.used_pct.total_cmp(&b.used_pct))
        });
        Ok(Some(UsageSnapshot {
            available: true,
            limits,
            note: None,
        }))
    }

    pub fn usage_sample_count(&self, provider: &str) -> Result<i64, CoreError> {
        let conn = self.db.lock();
        Ok(conn.query_row(
            "SELECT COUNT(DISTINCT snapshot_id) FROM usage_samples WHERE provider = ?1",
            params![provider],
            |r| r.get(0),
        )?)
    }

    // ---- audit ----

    pub fn append_audit(
        &self,
        actor: &str,
        task_id: Option<&str>,
        action: &str,
        decision: &str,
        detail: &str,
    ) -> Result<AuditEntry, CoreError> {
        let conn = self.db.lock();
        let entries = query_audit(&conn)?;
        let mut chain = AuditChain::from_entries(entries);
        let entry = chain.append(actor, task_id, action, decision, detail);
        conn.execute(
            "INSERT INTO audit_log(ts, actor, task_id, action, decision, detail, prev_hash, entry_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                entry.ts,
                entry.actor,
                entry.task_id,
                entry.action,
                entry.decision,
                entry.detail,
                entry.prev_hash,
                entry.entry_hash
            ],
        )?;
        Ok(entry)
    }

    pub fn list_audit(&self) -> Result<Vec<AuditEntry>, CoreError> {
        let conn = self.db.lock();
        query_audit(&conn)
    }

    pub fn verify_audit(&self) -> Result<(), CoreError> {
        let entries = self.list_audit()?;
        hive_security::verify_chain(&entries).map_err(|e| CoreError::Audit(e.to_string()))
    }

    /// Tamper with an audit row (tests and forensics demos only - not exposed in UI).
    #[doc(hidden)]
    pub fn tamper_audit_for_test(&self, seq: i64) -> Result<(), CoreError> {
        let conn = self.db.lock();
        conn.execute(
            "UPDATE audit_log SET decision = 'tampered' WHERE seq = ?1",
            params![seq],
        )?;
        Ok(())
    }

    // ---- history search ----

    pub fn search_history(
        &self,
        query: &str,
        project_id: Option<&str>,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchHit>, CoreError> {
        let tokens: Vec<String> = query
            .split_whitespace()
            .filter(|t| !t.is_empty())
            .map(|t| format!("\"{}\"*", t.replace('"', "\"\"")))
            .collect();
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let fts_query = tokens.join(" ");
        let conn = self.db.lock();
        let mut sql = String::from(
            "SELECT kind, ref_id, task_id, project_id, snippet(history_fts, 0, '[', ']', '…', 12)
             FROM history_fts WHERE history_fts MATCH ?1",
        );
        if project_id.is_some() {
            sql.push_str(" AND project_id = ?2");
        }
        if kind.is_some() {
            sql.push_str(if project_id.is_some() {
                " AND kind = ?3"
            } else {
                " AND kind = ?2"
            });
        }
        sql.push_str(" ORDER BY rank LIMIT ?");
        let limit_idx = 1 + usize::from(project_id.is_some()) + usize::from(kind.is_some());
        sql.push_str(&(limit_idx + 1).to_string());
        let mut stmt = conn.prepare(&sql)?;
        let mut values: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(fts_query)];
        if let Some(p) = project_id {
            values.push(Box::new(p.to_string()));
        }
        if let Some(k) = kind {
            values.push(Box::new(k.to_string()));
        }
        values.push(Box::new(limit.clamp(1, 500) as i64));
        let refs: Vec<&dyn rusqlite::ToSql> = values.iter().map(|v| v.as_ref()).collect();
        let rows = stmt.query_map(refs.as_slice(), |r| {
            Ok(SearchHit {
                kind: r.get(0)?,
                ref_id: r.get(1)?,
                task_id: r.get(2)?,
                project_id: r.get(3)?,
                snippet: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // ---- artifacts ----

    #[allow(clippy::too_many_arguments)]
    pub fn insert_artifact(
        &self,
        id: &str,
        project_id: Option<&str>,
        task_id: Option<&str>,
        kind: &str,
        name: Option<&str>,
        mime_type: Option<&str>,
        sha256: Option<&str>,
        path: Option<&str>,
        size_bytes: i64,
        width: Option<i64>,
        height: Option<i64>,
        meta_json: Option<&str>,
        expires_at: Option<&str>,
    ) -> Result<Artifact, CoreError> {
        let conn = self.db.lock();
        let now = crate::now();
        conn.execute(
            "INSERT INTO artifacts(id, project_id, task_id, kind, name, mime_type, sha256, path, size_bytes, width, height, meta_json, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                id, project_id, task_id, kind, name, mime_type, sha256, path, size_bytes, width, height,
                meta_json, now, expires_at
            ],
        )?;
        query_artifact(&conn, id)?.ok_or_else(|| CoreError::NotFound("artifact".into()))
    }

    pub fn get_artifact(&self, id: &str) -> Result<Artifact, CoreError> {
        let conn = self.db.lock();
        query_artifact(&conn, id)?.ok_or_else(|| CoreError::NotFound(format!("artifact {id}")))
    }

    pub fn list_artifacts(&self, project_id: Option<&str>) -> Result<Vec<Artifact>, CoreError> {
        let conn = self.db.lock();
        let sql = "SELECT id, project_id, task_id, kind, name, mime_type, sha256, path, size_bytes, width, height, meta_json, created_at, expires_at FROM artifacts WHERE (?1 IS NULL OR project_id = ?1) ORDER BY created_at ASC, id";
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(params![project_id], map_artifact)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn find_artifact_by_sha(&self, sha256: &str) -> Result<Option<Artifact>, CoreError> {
        let conn = self.db.lock();
        Ok(conn
            .query_row(
                "SELECT id, project_id, task_id, kind, name, mime_type, sha256, path, size_bytes, width, height, meta_json, created_at, expires_at
                 FROM artifacts WHERE sha256 = ?1 LIMIT 1",
                params![sha256],
                map_artifact,
            )
            .optional()?)
    }

    // ---- feedback / router feedback ----

    pub fn record_feedback(
        &self,
        turn_id: &str,
        task_id: Option<&str>,
        rating: Option<i64>,
        wrong_decision: bool,
        comment: Option<&str>,
    ) -> Result<i64, CoreError> {
        let conn = self.db.lock();
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM turns WHERE id = ?1",
            params![turn_id],
            |r| r.get(0),
        )?;
        if exists == 0 {
            return Err(CoreError::NotFound(format!("turn {turn_id}")));
        }
        conn.execute(
            "INSERT INTO feedback(turn_id, task_id, rating, wrong_decision, comment, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                turn_id,
                task_id,
                rating,
                wrong_decision as i64,
                comment,
                crate::now()
            ],
        )?;
        if wrong_decision {
            conn.execute(
                "INSERT INTO router_feedback(turn_id, task_id, wrong, reason, created_at)
                 VALUES (?1, ?2, 1, ?3, ?4)",
                params![turn_id, task_id, comment, crate::now()],
            )?;
        }
        Ok(conn.last_insert_rowid())
    }

    pub fn wrong_decision_turn_ids(&self) -> Result<Vec<String>, CoreError> {
        let conn = self.db.lock();
        let mut stmt =
            conn.prepare("SELECT turn_id FROM router_feedback WHERE wrong = 1 ORDER BY id ASC")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // ---- stats ----

    pub fn model_stats(&self) -> Result<Vec<ModelStatRow>, CoreError> {
        let conn = self.db.lock();
        let mut stmt = conn.prepare(
            "SELECT provider, model, tier, task_type,
                    COUNT(*) AS turns,
                    SUM(CASE WHEN status = 'completed' THEN 1 ELSE 0 END) AS successes,
                    SUM(CASE WHEN status = 'completed' THEN 0 ELSE 1 END) AS failures,
                    AVG(cost_pct) AS avg_cost,
                    SUM(cost_pct) AS total_cost,
                    AVG(duration_ms) AS avg_duration,
                    SUM(tokens) AS tokens
             FROM turns GROUP BY provider, model, tier, task_type
             ORDER BY provider, model, tier, task_type",
        )?;
        let rows = stmt.query_map([], |r| {
            let turns: i64 = r.get(4)?;
            let successes: i64 = r.get(5)?;
            Ok(ModelStatRow {
                provider: r.get(0)?,
                model: r.get(1)?,
                tier: r.get(2)?,
                task_type: r.get(3)?,
                turns,
                successes,
                failures: r.get(6)?,
                success_rate: if turns > 0 {
                    successes as f64 / turns as f64
                } else {
                    0.0
                },
                avg_cost_pct: r.get(7)?,
                total_cost_pct: r.get(8)?,
                avg_duration_ms: r.get(9)?,
                tokens: r.get(10)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn outcome_cells(&self) -> Result<Vec<OutcomeCell>, CoreError> {
        let conn = self.db.lock();
        let mut stmt = conn.prepare(
            "SELECT task_type, tier,
                    SUM(CASE WHEN status = 'completed' THEN 1 ELSE 0 END),
                    SUM(CASE WHEN status = 'completed' THEN 0 ELSE 1 END),
                    SUM(cost_pct)
             FROM turns GROUP BY task_type, tier ORDER BY task_type, tier",
        )?;
        let rows = stmt.query_map([], |r| {
            let tt: String = r.get(0)?;
            let tier: String = r.get(1)?;
            Ok(OutcomeCell {
                task_type: parse_router_task_type(&tt),
                tier: parse_tier(&tier),
                successes: r.get::<_, i64>(2)? as u64,
                failures: r.get::<_, i64>(3)? as u64,
                total_cost_pct: r.get::<_, Option<f64>>(4)?.unwrap_or(0.0),
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Current persisted status of a swarm run (for cooperative stop polling in clients/tests).
    pub fn swarm_run_status(&self, run_id: &str) -> Result<Option<String>, CoreError> {
        use rusqlite::OptionalExtension;
        let conn = self.db.lock();
        Ok(conn
            .query_row(
                "SELECT status FROM swarm_runs WHERE id = ?1",
                params![run_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Most recently created swarm run id, if any.
    pub fn latest_swarm_run_id(&self) -> Result<Option<String>, CoreError> {
        use rusqlite::OptionalExtension;
        let conn = self.db.lock();
        Ok(conn
            .query_row(
                "SELECT id FROM swarm_runs ORDER BY created_at DESC, rowid DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn all_turns(&self) -> Result<Vec<Turn>, CoreError> {
        let conn = self.db.lock();
        let mut stmt = conn.prepare(
            "SELECT id, task_id, thread_id, provider, model, effort, tier, task_type, prompt, response,
                    tokens, input_tokens, output_tokens, limit_before_json, limit_after_json, cost_pct,
                    cost_is_estimated, duration_ms, status, error, escalation, router_decision_json, created_at
             FROM turns ORDER BY created_at ASC, id ASC",
        )?;
        let rows = stmt.query_map([], map_turn)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // ---- export / retention / wipe ----

    pub fn export_project_json(&self, project_id: &str) -> Result<serde_json::Value, CoreError> {
        let project = self.get_project(project_id)?;
        let threads = self.list_threads(project_id)?;
        let tasks = self.list_tasks(project_id)?;
        let mut turns = Vec::new();
        let mut verifications = Vec::new();
        for t in &tasks {
            turns.extend(self.list_turns(&t.id)?);
            verifications.extend(self.list_verifications(&t.id)?);
        }
        let artifacts = self.list_artifacts(Some(project_id))?;
        Ok(serde_json::json!({
            "project": project,
            "threads": threads,
            "tasks": tasks,
            "turns": turns,
            "verifications": verifications,
            "artifacts": artifacts,
            "exportedAt": crate::now(),
            "format": "hiveroute-export-v1"
        }))
    }

    /// CSV export of turns for a project (or all projects when `project_id` is None).
    pub fn export_turns_csv(&self, project_id: Option<&str>) -> Result<String, CoreError> {
        let conn = self.db.lock();
        let mut stmt = conn.prepare(
            "SELECT t.id, t.task_id, COALESCE(t.thread_id,''), t.provider, t.model, t.effort, t.tier,
                    t.task_type, t.status, t.tokens, t.cost_pct, t.cost_is_estimated, t.duration_ms,
                    t.escalation, t.created_at
             FROM turns t JOIN tasks k ON k.id = t.task_id
             WHERE (?1 IS NULL OR k.project_id = ?1)
             ORDER BY t.created_at ASC, t.id ASC",
        )?;
        let mut out = String::from(
            "turn_id,task_id,thread_id,provider,model,effort,tier,task_type,status,tokens,cost_pct,cost_is_estimated,duration_ms,escalation,created_at\n",
        );
        let rows = stmt.query_map(params![project_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, i64>(9)?,
                r.get::<_, f64>(10)?,
                r.get::<_, i64>(11)?,
                r.get::<_, i64>(12)?,
                r.get::<_, i64>(13)?,
                r.get::<_, String>(14)?,
            ))
        })?;
        for row in rows {
            let (
                id,
                task,
                thread,
                provider,
                model,
                effort,
                tier,
                tt,
                status,
                tokens,
                cost,
                est,
                dur,
                esc,
                created,
            ) = row?;
            out.push_str(&format!(
                "{},{},{},{},{},{},{},{},{},{},{:.4},{},{},{},{}\n",
                csv_field(&id),
                csv_field(&task),
                csv_field(&thread),
                csv_field(&provider),
                csv_field(&model),
                csv_field(&effort),
                csv_field(&tier),
                csv_field(&tt),
                csv_field(&status),
                tokens,
                cost,
                est,
                dur,
                esc,
                csv_field(&created)
            ));
        }
        Ok(out)
    }

    /// Remove all data for a project (DB rows; caller removes artifact files on disk).
    pub fn wipe_project(&self, project_id: &str) -> Result<usize, CoreError> {
        let conn = self.db.lock();
        // Verify the project exists.
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM projects WHERE id = ?1",
            params![project_id],
            |r| r.get(0),
        )?;
        if exists == 0 {
            return Err(CoreError::NotFound(format!("project {project_id}")));
        }
        conn.execute(
            "DELETE FROM history_fts WHERE project_id = ?1",
            params![project_id],
        )?;
        conn.execute("DELETE FROM provider_events WHERE task_id IN (SELECT id FROM tasks WHERE project_id = ?1) OR thread_id IN (SELECT id FROM threads WHERE project_id = ?1)", params![project_id])?;
        conn.execute(
            "DELETE FROM artifacts WHERE project_id = ?1",
            params![project_id],
        )?;
        conn.execute(
            "DELETE FROM project_memory WHERE project_id = ?1",
            params![project_id],
        )?;
        let affected = conn.execute("DELETE FROM projects WHERE id = ?1", params![project_id])?;
        Ok(affected)
    }

    pub fn purge_expired_artifacts(&self, now_iso: &str) -> Result<Vec<Artifact>, CoreError> {
        let conn = self.db.lock();
        let mut stmt = conn.prepare(
            "SELECT id, project_id, task_id, kind, name, mime_type, sha256, path, size_bytes, width, height, meta_json, created_at, expires_at
             FROM artifacts WHERE expires_at IS NOT NULL AND expires_at < ?1",
        )?;
        let rows = stmt.query_map(params![now_iso], map_artifact)?;
        let expired = rows.collect::<Result<Vec<_>, _>>()?;
        conn.execute(
            "DELETE FROM artifacts WHERE expires_at IS NOT NULL AND expires_at < ?1",
            params![now_iso],
        )?;
        Ok(expired)
    }
}

// ---- row mappers ----

fn map_project(r: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: r.get(0)?,
        name: r.get(1)?,
        root_path: r.get(2)?,
        created_at: r.get(3)?,
        updated_at: r.get(4)?,
        last_opened_at: r.get(5)?,
    })
}

fn query_project_by_id(conn: &Connection, id: &str) -> Result<Option<Project>, CoreError> {
    Ok(conn
        .query_row(
            "SELECT id, name, root_path, created_at, updated_at, last_opened_at FROM projects WHERE id = ?1",
            params![id],
            map_project,
        )
        .optional()?)
}

fn query_project_by_root(conn: &Connection, root: &str) -> Result<Option<Project>, CoreError> {
    Ok(conn
        .query_row(
            "SELECT id, name, root_path, created_at, updated_at, last_opened_at FROM projects WHERE root_path = ?1",
            params![root],
            map_project,
        )
        .optional()?)
}

fn map_thread(r: &Row<'_>) -> rusqlite::Result<Thread> {
    Ok(Thread {
        id: r.get(0)?,
        project_id: r.get(1)?,
        title: r.get(2)?,
        provider: r.get(3)?,
        model: r.get(4)?,
        effort: r.get(5)?,
        status: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

fn query_thread(conn: &Connection, id: &str) -> Result<Option<Thread>, CoreError> {
    Ok(conn
        .query_row(
            "SELECT id, project_id, title, provider, model, effort, status, created_at, updated_at FROM threads WHERE id = ?1",
            params![id],
            map_thread,
        )
        .optional()?)
}

fn map_task(r: &Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task {
        id: r.get(0)?,
        project_id: r.get(1)?,
        thread_id: r.get(2)?,
        parent_task_id: r.get(3)?,
        title: r.get(4)?,
        prompt: r.get(5)?,
        role: r.get(6)?,
        status: r.get(7)?,
        priority: r.get(8)?,
        urgent: r.get::<_, i64>(9)? != 0,
        pinned_provider: r.get(10)?,
        pinned_model: r.get(11)?,
        pinned_effort: r.get(12)?,
        routing_mode: r.get(13)?,
        budget_pct: r.get(14)?,
        attempts: r.get(15)?,
        max_attempts: r.get(16)?,
        created_at: r.get(17)?,
        updated_at: r.get(18)?,
        completed_at: r.get(19)?,
    })
}

fn query_task(conn: &Connection, id: &str) -> Result<Option<Task>, CoreError> {
    Ok(conn
        .query_row(
            "SELECT id, project_id, thread_id, parent_task_id, title, prompt, role, status, priority,
                    urgent, pinned_provider, pinned_model, pinned_effort, routing_mode, budget_pct,
                    attempts, max_attempts, created_at, updated_at, completed_at
             FROM tasks WHERE id = ?1",
            params![id],
            map_task,
        )
        .optional()?)
}

fn map_turn(r: &Row<'_>) -> rusqlite::Result<Turn> {
    Ok(Turn {
        id: r.get(0)?,
        task_id: r.get(1)?,
        thread_id: r.get(2)?,
        provider: r.get(3)?,
        model: r.get(4)?,
        effort: r.get(5)?,
        tier: r.get(6)?,
        task_type: r.get(7)?,
        prompt: r.get(8)?,
        response: r.get(9)?,
        tokens: r.get(10)?,
        input_tokens: r.get(11)?,
        output_tokens: r.get(12)?,
        limit_before_json: r.get(13)?,
        limit_after_json: r.get(14)?,
        cost_pct: r.get(15)?,
        cost_is_estimated: r.get::<_, i64>(16)? != 0,
        duration_ms: r.get(17)?,
        status: r.get(18)?,
        error: r.get(19)?,
        escalation: r.get(20)?,
        router_decision_json: r.get(21)?,
        created_at: r.get(22)?,
    })
}

const TURN_COLS: &str = "id, task_id, thread_id, provider, model, effort, tier, task_type, prompt, response, tokens, input_tokens, output_tokens, limit_before_json, limit_after_json, cost_pct, cost_is_estimated, duration_ms, status, error, escalation, router_decision_json, created_at";

fn query_turn(conn: &Connection, id: &str) -> Result<Option<Turn>, CoreError> {
    let sql = format!("SELECT {TURN_COLS} FROM turns WHERE id = ?1");
    Ok(conn.query_row(&sql, params![id], map_turn).optional()?)
}

fn map_event(r: &Row<'_>) -> rusqlite::Result<ProviderEventRecord> {
    Ok(ProviderEventRecord {
        id: r.get(0)?,
        thread_id: r.get(1)?,
        task_id: r.get(2)?,
        turn_id: r.get(3)?,
        provider: r.get(4)?,
        kind: r.get(5)?,
        payload_json: r.get(6)?,
        created_at: r.get(7)?,
    })
}

fn map_artifact(r: &Row<'_>) -> rusqlite::Result<Artifact> {
    Ok(Artifact {
        id: r.get(0)?,
        project_id: r.get(1)?,
        task_id: r.get(2)?,
        kind: r.get(3)?,
        name: r.get(4)?,
        mime_type: r.get(5)?,
        sha256: r.get(6)?,
        path: r.get(7)?,
        size_bytes: r.get(8)?,
        width: r.get(9)?,
        height: r.get(10)?,
        meta_json: r.get(11)?,
        created_at: r.get(12)?,
        expires_at: r.get(13)?,
    })
}

fn query_artifact(conn: &Connection, id: &str) -> Result<Option<Artifact>, CoreError> {
    Ok(conn
        .query_row(
            "SELECT id, project_id, task_id, kind, name, mime_type, sha256, path, size_bytes, width, height, meta_json, created_at, expires_at FROM artifacts WHERE id = ?1",
            params![id],
            map_artifact,
        )
        .optional()?)
}

fn query_audit(conn: &Connection) -> Result<Vec<AuditEntry>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT seq, ts, actor, task_id, action, decision, detail, prev_hash, entry_hash
         FROM audit_log ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(AuditEntry {
            seq: r.get::<_, i64>(0)? as u64,
            ts: r.get(1)?,
            actor: r.get(2)?,
            task_id: r.get(3)?,
            action: r.get(4)?,
            decision: r.get(5)?,
            detail: r.get(6)?,
            prev_hash: r.get(7)?,
            entry_hash: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn project_id_for_task(conn: &Connection, task_id: &str) -> Result<Option<String>, CoreError> {
    Ok(conn
        .query_row(
            "SELECT project_id FROM tasks WHERE id = ?1",
            params![task_id],
            |r| r.get(0),
        )
        .optional()?)
}

fn insert_history_fts(
    conn: &Connection,
    kind: &str,
    ref_id: &str,
    task_id: Option<&str>,
    project_id: Option<&str>,
    text: &str,
) -> Result<(), CoreError> {
    conn.execute(
        "INSERT INTO history_fts(text, kind, ref_id, task_id, project_id) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![text, kind, ref_id, task_id, project_id],
    )?;
    Ok(())
}

pub(crate) fn index_artifact_fts(
    conn: &Connection,
    ref_id: &str,
    project_id: Option<&str>,
    text: &str,
) -> Result<(), CoreError> {
    insert_history_fts(conn, "artifact", ref_id, None, project_id, text)
}

pub fn parse_tier(s: &str) -> hive_router::Tier {
    match s {
        "micro" => hive_router::Tier::Micro,
        "low" => hive_router::Tier::Low,
        "medium" => hive_router::Tier::Medium,
        _ => hive_router::Tier::High,
    }
}

pub fn parse_router_task_type(s: &str) -> hive_router::TaskType {
    match s {
        "bug_fix" | "bugfix" => hive_router::TaskType::BugFix,
        "feature" => hive_router::TaskType::Feature,
        "refactor" => hive_router::TaskType::Refactor,
        "tests" => hive_router::TaskType::Tests,
        "docs" => hive_router::TaskType::Docs,
        "blender" => hive_router::TaskType::Blender,
        "photoshop" => hive_router::TaskType::Photoshop,
        "research" => hive_router::TaskType::Research,
        "mechanical" => hive_router::TaskType::Mechanical,
        "security" => hive_router::TaskType::Security,
        _ => hive_router::TaskType::Other,
    }
}

pub fn router_task_type_to_str(t: hive_router::TaskType) -> String {
    match t {
        hive_router::TaskType::BugFix => "bug_fix",
        hive_router::TaskType::Feature => "feature",
        hive_router::TaskType::Refactor => "refactor",
        hive_router::TaskType::Tests => "tests",
        hive_router::TaskType::Docs => "docs",
        hive_router::TaskType::Blender => "blender",
        hive_router::TaskType::Photoshop => "photoshop",
        hive_router::TaskType::Research => "research",
        hive_router::TaskType::Mechanical => "mechanical",
        hive_router::TaskType::Security => "security",
        hive_router::TaskType::Other => "other",
    }
    .to_string()
}

fn csv_field(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}
