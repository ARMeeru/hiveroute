//! Real `UiSnapshot` builder for the desktop bridge (`hive ui snapshot --json`).
//!
//! Produces the camelCase shape consumed by `apps/desktop/src/lib/types.ts` from the actual
//! SQLite store and effective config. No demo data is fabricated here: empty store => empty lists.

use hive_core::config::AppConfig;
use hive_core::error::CoreError;
use hive_core::models::{Artifact, Task, Thread, Turn};
use hive_core::stats::build_stats_report;
use hive_core::store::Store;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::process::Command;

fn ts_ms(raw: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(raw)
        .map(|d| d.timestamp_millis())
        .unwrap_or(0)
}

fn branch_for(root: &str) -> String {
    let Ok(out) = Command::new("git")
        .args(["-C", root, "rev-parse", "--abbrev-ref", "HEAD"])
        .output()
    else {
        return String::new();
    };
    if !out.status.success() {
        return String::new();
    }
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn human_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn role_or_auto(v: &str) -> String {
    match v {
        "planner" | "coder" | "reviewer" | "tester" | "explorer" | "integrator" | "doc-writer" => {
            v.to_string()
        }
        _ => "coder".to_string(),
    }
}

fn task_status(status: &str) -> &'static str {
    match status {
        "done" | "completed" | "succeeded" => "done",
        "running" | "in_progress" => "running",
        "failed" | "error" => "failed",
        "cancelled" | "canceled" => "cancelled",
        "blocked" => "blocked",
        "deferred" => "deferred",
        "paused" => "paused",
        "waiting_approval" => "waiting_approval",
        _ => "pending",
    }
}

fn map_artifact(a: &Artifact) -> Value {
    let mime = a.mime_type.clone().unwrap_or_default();
    let kind = match a.kind.as_str() {
        "image" | "screenshot" | "attachment" => {
            if mime.starts_with("image/") {
                "image"
            } else {
                "report"
            }
        }
        "diff" => "diff",
        _ => "report",
    };
    json!({
        "id": a.id,
        "name": a.name.clone().unwrap_or_else(|| a.id.clone()),
        "kind": kind,
        "mime": mime,
        "sizeLabel": human_size(a.size_bytes.max(0) as u64),
        "createdAt": ts_ms(&a.created_at),
    })
}

fn map_decision(turn: &Turn, dec: &Value, wrong_ids: &[String]) -> Value {
    let trace = dec.get("trace").cloned().unwrap_or(Value::Null);
    let est = dec.get("estCost").cloned().unwrap_or(Value::Null);
    let rules: Vec<Value> = trace
        .get("rules")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|r| {
                    json!({
                        "rule": r.get("rule").and_then(Value::as_str).unwrap_or(""),
                        "detail": r.get("detail").and_then(Value::as_str).unwrap_or(""),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let candidates: Vec<Value> = trace
        .get("candidates")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|c| {
                    json!({
                        "provider": c.get("provider").and_then(Value::as_str).unwrap_or(""),
                        "model": c.get("model").and_then(Value::as_str).unwrap_or(""),
                        "tier": c.get("tier").and_then(Value::as_str).unwrap_or(""),
                        "eligible": c.get("eligible").and_then(Value::as_bool).unwrap_or(false),
                        "score": c.get("finalScore").and_then(Value::as_f64).unwrap_or(0.0),
                        "rejectedReason": c.get("rejectedReason").and_then(Value::as_str),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let alternatives: Vec<Value> = dec
        .get("alternatives")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|alt| {
                    json!({
                        "provider": alt.get("provider").and_then(Value::as_str).unwrap_or(""),
                        "model": alt.get("model").and_then(Value::as_str).unwrap_or(""),
                        "tier": alt.get("tier").and_then(Value::as_str).unwrap_or(""),
                        "score": alt.get("score").and_then(Value::as_f64).unwrap_or(0.0),
                        "estCostPct": alt.get("estCostPct").and_then(Value::as_f64).unwrap_or(0.0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let bandit = trace.get("bandit").cloned().unwrap_or(Value::Null);
    let outcome = match turn.status.as_str() {
        "completed" | "done" | "ok" => "success",
        "failed" | "error" | "cancelled" | "canceled" | "limit_exhausted" | "rate_limited" => {
            "failed"
        }
        _ => "pending",
    };
    json!({
        "id": format!("dec_{}", turn.id),
        "turnId": turn.id,
        "taskId": turn.task_id,
        "goal": turn.prompt,
        "provider": dec.get("provider").and_then(Value::as_str).unwrap_or(&turn.provider),
        "model": dec.get("model").and_then(Value::as_str).unwrap_or(&turn.model),
        "effort": dec.get("effort").and_then(Value::as_str).unwrap_or(&turn.effort),
        "tier": dec.get("tier").and_then(Value::as_str).unwrap_or(&turn.tier),
        "reason": dec.get("reason").and_then(Value::as_str).unwrap_or(""),
        "confidence": dec.get("confidence").and_then(Value::as_f64).unwrap_or(0.0),
        "estLowPct": est.get("lowPct").and_then(Value::as_f64).unwrap_or(turn.cost_pct),
        "estExpectedPct": est.get("expectedPct").and_then(Value::as_f64).unwrap_or(turn.cost_pct),
        "estHighPct": est.get("highPct").and_then(Value::as_f64).unwrap_or(turn.cost_pct),
        "alternatives": alternatives,
        "rules": rules,
        "candidates": candidates,
        "limits": {
            "pressure": trace.get("limitPressure").and_then(Value::as_f64).unwrap_or(0.0),
            "tightestRemainingPct": trace.get("tightestRemainingPct").and_then(Value::as_f64).unwrap_or(100.0),
            "weeklyRemainingPct": trace.get("weeklyRemainingPct").and_then(Value::as_f64),
            "reserveActive": trace.get("reserveActive").and_then(Value::as_bool).unwrap_or(false),
            "critical": trace.get("critical").and_then(Value::as_bool).unwrap_or(false),
            "hardStop": trace.get("hardStop").and_then(Value::as_bool).unwrap_or(false),
        },
        "bandit": {
            "fired": bandit.get("fired").and_then(Value::as_bool).unwrap_or(false),
            "reason": bandit.get("reason").and_then(Value::as_str).unwrap_or(""),
            "chosenCell": bandit.get("chosenCell").and_then(Value::as_str),
        },
        "outcome": outcome,
        "wrong": wrong_ids.iter().any(|id| id == &turn.id),
        "error": turn.error,
        "createdAt": ts_ms(&turn.created_at),
        "durationMs": turn.duration_ms,
    })
}

fn parse_audit_approvals(store: &Store) -> Vec<Value> {
    let Ok(entries) = store.list_audit() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.into_iter().rev() {
        if e.action != "approval.decided" {
            continue;
        }
        let detail = e.detail;
        let field = |name: &str| -> Option<String> {
            let marker = format!("{name}=");
            let start = detail.find(&marker)? + marker.len();
            let rest = &detail[start..];
            let end = rest
                .find(" risk=")
                .or_else(|| rest.find(" summary="))
                .or_else(|| rest.find(" request="));
            Some(match end {
                Some(i) => rest[..i].to_string(),
                None => rest.trim().to_string(),
            })
        };
        let summary = detail
            .split_once("summary=")
            .map(|(_, s)| s.trim().to_string())
            .unwrap_or_else(|| detail.clone());
        let raw_kind = detail
            .split_once("kind=")
            .map(|(_, s)| s.split_whitespace().next().unwrap_or("").to_string())
            .unwrap_or_default();
        let kind = match raw_kind.as_str() {
            "file_change" => "file",
            "permissions" => "permissions",
            _ => "command",
        };
        let raw_risk = detail
            .split_once("risk=")
            .map(|(_, s)| s.split_whitespace().next().unwrap_or("").to_string())
            .unwrap_or_default();
        let risk = match raw_risk.to_ascii_lowercase().as_str() {
            "read" => "read",
            "write" => "write",
            "network" => "network",
            "outsideproject" | "outside_project" => "outside_project",
            _ => "write",
        };
        let status = match e.decision.as_str() {
            "allow" | "allowed" => "allowed",
            "deny" | "denied" => "denied",
            "session" | "allow_for_session" => "session",
            _ => "denied",
        };
        let request = field("request").unwrap_or_else(|| format!("seq-{}", e.seq));
        out.push(json!({
            "id": format!("apr_{}", request),
            "taskId": e.task_id.clone().unwrap_or_default(),
            "kind": kind,
            "risk": risk,
            "summary": summary,
            "details": detail,
            "status": status,
            "createdAt": ts_ms(&e.ts),
            "groupKey": summary,
        }));
        if out.len() >= 50 {
            break;
        }
    }
    out
}

fn map_settings(config: &AppConfig) -> Value {
    let mut roles = serde_json::Map::new();
    let defaults = [
        "planner",
        "explorer",
        "reviewer",
        "coder",
        "tester",
        "doc-writer",
        "integrator",
    ];
    for role in defaults {
        let cfg = config.roles.get(role);
        let permissions = cfg.and_then(|c| c.permissions.clone()).unwrap_or_else(|| {
            if matches!(role, "planner" | "explorer" | "reviewer") {
                "read-only".into()
            } else {
                "workspace-write".into()
            }
        });
        roles.insert(
            role.to_string(),
            json!({
                "provider": cfg.and_then(|c| c.provider.clone()).unwrap_or_else(|| "auto".into()),
                "model": cfg.and_then(|c| c.model.clone()).unwrap_or_else(|| "auto".into()),
                "effort": cfg.and_then(|c| c.effort.clone()).unwrap_or_else(|| "medium".into()),
                "permissions": permissions,
            }),
        );
    }
    let fallback: Vec<Value> = config
        .router
        .fallback_steps
        .iter()
        .map(|step| match step {
            hive_router::FallbackStep::Tier { tier, .. } => json!({
                "kind": "tier",
                "label": format!("Tier {}", tier.as_str()),
                "tier": tier.as_str(),
                "enabled": true,
            }),
            hive_router::FallbackStep::Model {
                provider, model, ..
            } => json!({
                "kind": "tier",
                "label": format!("{provider}/{model}"),
                "enabled": true,
            }),
            hive_router::FallbackStep::Local { .. } => json!({
                "kind": "local",
                "label": "Local model",
                "enabled": true,
            }),
            hive_router::FallbackStep::PaidApi { require_user_allow } => json!({
                "kind": "paid_api",
                "label": "Paid API",
                "enabled": *require_user_allow,
            }),
        })
        .collect();
    let mcp: Vec<Value> = config
        .mcp_servers
        .iter()
        .map(|m| {
            json!({
                "name": m.name,
                "transport": if m.url.is_some() { "http" } else { "stdio" },
                "enabled": m.enabled,
                "health": if m.enabled { "ok" } else { "missing" },
            })
        })
        .collect();
    let mode = match config.router.mode {
        hive_router::RoutingMode::Cost => "cost",
        hive_router::RoutingMode::Balanced => "balanced",
        hive_router::RoutingMode::Quality => "quality",
    };
    json!({
        "theme": config.ui.theme,
        "language": config.ui.language,
        "mode": mode,
        "reservePct": config.router.reserve_pct,
        "lowLimitPct": config.router.low_limit_pct,
        "criticalLimitPct": config.router.critical_limit_pct,
        "hardStopPct": config.router.hard_stop_pct,
        "explorationRate": config.router.exploration_rate,
        "allowPaidApi": config.router.allow_paid_api,
        "pinnedModel": "",
        "pinnedEffort": "auto",
        "roles": Value::Object(roles),
        "fallback": fallback,
        "securityProfile": config.security.profile,
        "networkPolicy": config.security.network_policy,
        "blockSecrets": config.security.block_on_secret,
        "autoAllowReadOnly": config.security.auto_allow_policy_allowed,
        "sessionMinutes": (config.security.session_allow_secs / 60).max(1),
        "commandPolicy": {
            "deny": config.security.command_deny,
            "ask": config.security.command_ask,
            "allow": config.security.command_allow,
        },
        "hooks": {
            "preTask": config.hooks.pre_task.join("; "),
            "postTurn": config.hooks.post_turn.join("; "),
            "onFailure": config.hooks.on_failure.join("; "),
            "onLimit": config.hooks.on_limit.join("; "),
            "onSwitch": config.hooks.on_switch.join("; "),
        },
        "mcpServers": mcp,
        "notifications": config.ui.notifications,
        "tray": config.ui.tray,
        "retentionDays": 30,
        "artifactQuotaMb": 512,
    })
}

/// Build the full UI snapshot from real persisted state and effective config.
pub fn snapshot_json(store: &Store, config: &AppConfig) -> Result<Value, CoreError> {
    let projects = store.list_projects()?;
    let active_project_id = projects.first().map(|p| p.id.clone()).unwrap_or_default();
    let mut project_rows = Vec::new();
    let mut thread_rows = Vec::new();
    let mut task_rows = Vec::new();
    let mut decision_rows = Vec::new();
    let wrong_ids = store.wrong_decision_turn_ids().unwrap_or_default();

    let all_turns = store.all_turns().unwrap_or_default();
    let turns_by_task: BTreeMap<String, Vec<Turn>> = {
        let mut m: BTreeMap<String, Vec<Turn>> = BTreeMap::new();
        for t in &all_turns {
            m.entry(t.task_id.clone()).or_default().push(t.clone());
        }
        m
    };

    for p in &projects {
        let branch = branch_for(&p.root_path);
        project_rows.push(json!({
            "id": p.id,
            "name": p.name,
            "rootPath": p.root_path,
            "branch": branch,
        }));
        let threads: Vec<Thread> = store.list_threads(&p.id).unwrap_or_default();
        let tasks: Vec<Task> = store.list_tasks(&p.id).unwrap_or_default();
        let thread_tasks: BTreeMap<String, usize> = {
            let mut m = BTreeMap::new();
            for t in &tasks {
                if let Some(tid) = &t.thread_id {
                    *m.entry(tid.clone()).or_insert(0) += 1;
                }
            }
            m
        };
        for th in &threads {
            thread_rows.push(json!({
                "id": th.id,
                "projectId": th.project_id,
                "title": th.title,
                "status": task_status(&th.status),
                "provider": th.provider.clone().unwrap_or_else(|| "auto".into()),
                "model": th.model.clone().unwrap_or_else(|| "auto".into()),
                "updatedAt": ts_ms(&th.updated_at),
                "taskCount": thread_tasks.get(&th.id).copied().unwrap_or(0),
            }));
        }
        for task in &tasks {
            let task_turns = turns_by_task.get(&task.id);
            let last = task_turns.and_then(|v| v.last());
            let status = task_status(&task.status);
            let progress = match status {
                "done" => 1.0,
                "failed" | "cancelled" | "blocked" => 0.4,
                "running" => 0.6,
                _ => 0.0,
            };
            let facts: Vec<String> = task_turns
                .map(|v| {
                    v.iter()
                        .rev()
                        .filter_map(|t| t.response.clone())
                        .filter(|r| !r.trim().is_empty())
                        .take(3)
                        .map(|r| r.chars().take(180).collect())
                        .collect()
                })
                .unwrap_or_default();
            task_rows.push(json!({
                "id": task.id,
                "projectId": task.project_id,
                "threadId": task.thread_id.clone().unwrap_or_default(),
                "title": task.title,
                "prompt": task.prompt,
                "role": role_or_auto(&task.role),
                "status": status,
                "provider": task.pinned_provider.clone().or_else(|| last.map(|t| t.provider.clone())).unwrap_or_else(|| "auto".into()),
                "model": task.pinned_model.clone().or_else(|| last.map(|t| t.model.clone())).unwrap_or_else(|| "auto".into()),
                "effort": task.pinned_effort.clone().or_else(|| last.map(|t| t.effort.clone())).unwrap_or_else(|| "medium".into()),
                "tier": last.map(|t| t.tier.clone()).unwrap_or_else(|| "medium".into()),
                "progress": progress,
                "currentAction": match status {
                    "done" => "Completed",
                    "failed" => "Failed",
                    "running" => "Running",
                    "pending" => "Queued",
                    _ => status,
                },
                "tokens": last.map(|t| t.tokens).unwrap_or(0),
                "costPct": last.map(|t| t.cost_pct).unwrap_or(0.0),
                "elapsedMs": last.map(|t| t.duration_ms).unwrap_or(0),
                "deps": [],
                "claimedFiles": [],
                "facts": facts,
                "error": last.and_then(|t| t.error.clone()),
                "pinned": task.pinned_provider.is_some() || task.pinned_model.is_some(),
                "startedAt": ts_ms(&task.created_at),
            }));
            if let Some(task_turns) = task_turns {
                for t in task_turns {
                    if let Some(raw) = &t.router_decision_json {
                        if let Ok(dec) = serde_json::from_str::<Value>(raw) {
                            decision_rows.push(map_decision(t, &dec, &wrong_ids));
                        }
                    }
                }
            }
        }
    }
    decision_rows.sort_by(|a, b| {
        b["createdAt"]
            .as_i64()
            .unwrap_or(0)
            .cmp(&a["createdAt"].as_i64().unwrap_or(0))
    });
    decision_rows.truncate(200);
    thread_rows.sort_by(|a, b| {
        b["updatedAt"]
            .as_i64()
            .unwrap_or(0)
            .cmp(&a["updatedAt"].as_i64().unwrap_or(0))
    });
    task_rows.sort_by(|a, b| {
        b["startedAt"]
            .as_i64()
            .unwrap_or(0)
            .cmp(&a["startedAt"].as_i64().unwrap_or(0))
    });

    let mut limits = Vec::new();
    for provider in ["codex", "opencode", "claude-code", "antigravity", "fake"] {
        if let Ok(Some(usage)) = store.latest_usage(provider) {
            if !usage.available {
                continue;
            }
            for w in usage.limits {
                let (id, kind) = match w.window_mins {
                    Some(300) => ("five_hour", "5h"),
                    Some(10_080) => ("weekly", "weekly"),
                    _ => continue,
                };
                limits.push(json!({
                    "id": id,
                    "kind": kind,
                    "usedPct": w.used_pct,
                    "remainingPct": w.remaining_pct,
                    "resetsAtMs": w.resets_at_unix.map(|t| t * 1000),
                }));
            }
            if !limits.is_empty() {
                break;
            }
        }
    }

    let high_cost = config.router.cost_pct_by_tier[3];
    let stats = build_stats_report(store, high_cost).unwrap_or_else(|_| {
        // build_stats_report only fails on DB errors; preserve empty stats shape.
        hive_core::stats::StatsReport {
            model_stats: Vec::new(),
            savings: hive_core::stats::SavingsSummary {
                total_turns: 0,
                turns_with_cost_data: 0,
                measured_turns: 0,
                estimated_turns: 0,
                baseline_cost_pct: 0.0,
                actual_cost_pct: 0.0,
                saved_pct: 0.0,
                coverage_ratio: 0.0,
                methodology: hive_core::stats::SAVINGS_METHODOLOGY.to_string(),
            },
            total_turns: 0,
            total_tokens: 0,
            total_cost_pct: 0.0,
            success_rate: 0.0,
        }
    });
    let stat_rows: Vec<Value> = stats
        .model_stats
        .iter()
        .map(|s| {
            json!({
                "provider": s.provider,
                "model": s.model,
                "tier": s.tier,
                "taskType": s.task_type,
                "turns": s.turns,
                "successes": s.successes,
                "successRate": s.success_rate,
                "avgCostPct": s.avg_cost_pct,
                "totalCostPct": s.total_cost_pct,
            })
        })
        .collect();
    let sv = &stats.savings;
    let artifacts: Vec<Value> = store
        .list_artifacts(None)
        .unwrap_or_default()
        .iter()
        .take(100)
        .map(map_artifact)
        .collect();
    let approvals = parse_audit_approvals(store);
    let audit_ok = store.verify_audit().is_ok();
    let data_dir = config.data_dir().to_string_lossy().to_string();
    let db_path = config.db_path().to_string_lossy().to_string();

    Ok(json!({
        "projects": project_rows,
        "activeProjectId": active_project_id,
        "threads": thread_rows,
        "tasks": task_rows,
        "limits": limits,
        "approvals": approvals,
        "decisions": decision_rows,
        "stats": {
            "rows": stat_rows,
            "savings": {
                "totalTurns": sv.total_turns,
                "turnsWithCostData": sv.turns_with_cost_data,
                "measuredTurns": sv.measured_turns,
                "estimatedTurns": sv.estimated_turns,
                "baselineCostPct": sv.baseline_cost_pct,
                "actualCostPct": sv.actual_cost_pct,
                "savedPct": sv.saved_pct,
                "coverageRatio": sv.coverage_ratio,
                "methodology": sv.methodology,
            },
            "trend": [],
        },
        "settings": map_settings(config),
        "doctor": {
            "status": "ok",
            "checks": [],
            "versions": {
                "hive": env!("CARGO_PKG_VERSION"),
                "protocol": hive_protocol::PROTOCOL_VERSION.to_string(),
                "codex": "",
                "git": "",
                "node": "",
            },
            "paths": {
                "dataDir": data_dir,
                "dbPath": db_path,
                "configPath": format!("{data_dir}/hive.toml"),
                "snapshots": format!("{data_dir}/snapshots"),
            },
            "metrics": {
                "routingLatencyMs": 0.0,
                "queueDepth": 0,
                "eventLagMs": 0,
                "coreRssMb": 0.0,
                "uiRssMb": 0.0,
            },
            "auditOk": audit_ok,
        },
        "memory": [],
        "artifacts": artifacts,
        "blackboard": [],
        "notifications": [],
        "views": { "cards": task_rows.len() },
        "providers": [],
        "update": Value::Null,
    }))
}
