//! Human-facing renderers for the `hive` CLI. Every function here is called only for non-JSON
//! output; JSON/CI-machine output stays untouched.

use crate::ui::*;
use hive_classifier::EvalReport;
use hive_core::run::RunReport;
use hive_core::stats::StatsReport;
use hive_core::swarm::dag::SwarmEstimate;
use hive_core::swarm::engine::SwarmReport;
use hive_providers::UsageSnapshot;
use serde_json::Value;

fn status_color(status: &str) -> &'static str {
    match status {
        "completed" | "done" | "ok" | "passed" | "success" => C_GREEN,
        "failed" | "fail" | "blocked" | "denied" | "error" | "timeout" => C_RED,
        "pending" | "paused" | "cancelled" | "canceled" | "warn" | "warned" | "degraded"
        | "reserve" => C_YELLOW,
        _ => C_ACCENT,
    }
}

fn risk_color(risk: &str) -> &'static str {
    match risk.to_ascii_lowercase().as_str() {
        "read" => C_GREEN,
        "write" | "network" | "exec" | "command" => C_YELLOW,
        _ => C_RED,
    }
}

pub fn run_report(report: &RunReport) {
    for (i, tr) in report.turns.iter().enumerate() {
        if i > 0 {
            println!();
        }
        let status_badge = badge(
            &tr.turn.status.to_ascii_uppercase(),
            status_color(&tr.turn.status),
        );
        println!(
            "  {} {}  {}  {}",
            status_badge,
            accent(format!("turn {}", tr.turn.id)),
            bold(format!("{}/{}", tr.turn.provider, tr.turn.model)),
            muted(format!(
                "effort={} tier={} · {:.0}ms · {} tokens",
                tr.turn.effort, tr.turn.tier, tr.turn.duration_ms as f64, tr.turn.tokens
            ))
        );
        if let Some(d) = &tr.decision {
            println!(
                "  routing: {:.0}% confidence  {}  est {:.2}% (range {:.2}–{:.2}%)",
                d.confidence * 100.0,
                bar(d.confidence, 14, BarKind::Accent),
                d.est_cost.expected_pct,
                d.est_cost.low_pct,
                d.est_cost.high_pct
            );
            println!("           {} {}", muted("reason:"), d.reason);
            if !d.alternatives.is_empty() {
                let alt: Vec<String> = d
                    .alternatives
                    .iter()
                    .map(|a| format!("{}/{} {} ({:.1})", a.provider, a.model, a.tier, a.score))
                    .collect();
                println!("           {} {}", muted("alternatives:"), alt.join(" · "));
            }
            if d.fallback_required {
                if let Some(reason) = &d.fallback_reason {
                    println!("           {} {}", yellow("fallback:"), reason);
                }
            }
        }
        if let Some(vs) = &tr.verification {
            for v in vs {
                let (mark, color) = if v.passed {
                    ("PASS", C_GREEN)
                } else {
                    ("FAIL", C_RED)
                };
                println!(
                    "  verify [{}] {}  {}  {}",
                    badge(mark, color),
                    bold(&v.name),
                    v.summary,
                    muted(format!("{}ms", v.duration_ms))
                );
            }
        }
        if !tr.response.trim().is_empty() {
            let lines: Vec<String> = tr
                .response
                .trim()
                .lines()
                .take(18)
                .map(|l| truncate(l, terminal_width().saturating_sub(8).max(40)))
                .collect();
            let mut panel_lines = lines;
            if tr.response.lines().count() > 18 {
                panel_lines.push(muted(format!(
                    "… {} more lines",
                    tr.response.lines().count() - 18
                )));
            }
            print_panel("Response", &panel_lines);
        }
    }

    if !report.verification.is_empty() && report.turns.is_empty() {
        for v in &report.verification {
            let (mark, color) = if v.passed {
                ("PASS", C_GREEN)
            } else {
                ("FAIL", C_RED)
            };
            println!(
                "  verify [{}] {}  {}",
                badge(mark, color),
                bold(&v.name),
                v.summary
            );
        }
    }

    if !report.approvals.is_empty() {
        println!();
        let mut lines = Vec::new();
        for a in &report.approvals {
            let decision_color = if a.decision == "deny" || a.decision == "denied" {
                C_RED
            } else {
                C_GREEN
            };
            lines.push(format!(
                "{} {}  {}  {}  {}",
                badge(&a.decision, decision_color),
                bold(&a.summary),
                muted(format!("kind={}", a.kind)),
                badge(&a.risk, risk_color(&a.risk)),
                muted(&a.request_id)
            ));
        }
        print_panel("Approvals", &lines);
    }

    if let Some(sw) = &report.switched_to {
        println!();
        print_panel(
            "Fallback switch",
            &[format!(
                "{}  {}",
                bold(sw),
                muted(report.switch_reason.clone().unwrap_or_default())
            )],
        );
    }

    println!();
    if report.ok {
        println!(
            "  {} result: done  {}  {}",
            badge("OK", C_GREEN),
            muted(format!("task {}", report.task.id)),
            muted(format!("thread {}", report.thread.id))
        );
    } else {
        println!(
            "  {} result: {} — {}",
            badge("FAIL", C_RED),
            report.status,
            report
                .error
                .clone()
                .unwrap_or_else(|| "unknown error".into())
        );
    }
}

pub fn doctor_report(
    checks: &[Value],
    status: &str,
    failures: usize,
    warnings: usize,
    data_dir: &str,
    db_path: &str,
) {
    let (overall, color) = match status {
        "ok" => ("ALL CHECKS PASSED", C_GREEN),
        "degraded" => ("DEGRADED — WARNINGS PRESENT", C_YELLOW),
        _ => ("FAILED — ACTION REQUIRED", C_RED),
    };
    for c in checks {
        let st = c["status"].as_str().unwrap_or("?");
        let b = match st {
            "ok" => ok_badge(),
            "warn" => warn_badge(),
            _ => fail_badge(),
        };
        let name = c["name"].as_str().unwrap_or("?");
        let detail = c["detail"].as_str().unwrap_or("");
        println!("  {} {:<24} {}", b, bold(name), soft(detail));
    }
    println!();
    let summary = vec![
        format!(
            "{}  {}  ·  {} failure(s)  ·  {} warning(s)",
            badge("DOCTOR", color),
            bold(overall),
            failures,
            warnings
        ),
        format!("{} {}", muted("data dir:"), data_dir),
        format!("{} {}", muted("database:"), db_path),
    ];
    print_panel("Environment", &summary);
    if warnings > 0 || failures > 0 {
        println!(
            "  {} see warnings above; `hive run --provider fake \"...\"` works offline without Codex.",
            yellow("Next:")
        );
    }
}

pub fn providers_report(list: &[Value]) {
    let mut installed = 0usize;
    println!(
        "  {:<26} {:<16} {:<8} {:<22} {}",
        bold(muted("ID")),
        bold(muted("KIND")),
        bold(muted("STATUS")),
        bold(muted("VERSION")),
        bold(muted("PATH / NOTES"))
    );
    println!(
        "  {}",
        muted("─".repeat(terminal_width().saturating_sub(4).min(96)))
    );
    for item in list {
        let id = item["id"].as_str().unwrap_or("?");
        let kind = item["kind"].as_str().unwrap_or("?");
        let ok = item["installed"].as_bool().unwrap_or(false);
        if ok {
            installed += 1;
        }
        let status = if ok {
            badge("yes", C_GREEN)
        } else {
            badge("no", C_DIM)
        };
        let version = item["version"].as_str().unwrap_or("");
        let path = item["path"].as_str().unwrap_or("");
        let notes: Vec<String> = item["notes"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let detail = if !path.is_empty() {
            path.to_string()
        } else {
            notes.join("; ")
        };
        let detail = truncate(&detail, terminal_width().saturating_sub(78).max(24));
        println!(
            "  {:<26} {:<16} {:<8} {:<22} {}",
            if ok { accent(id) } else { muted(id) },
            soft(kind),
            status,
            soft(version),
            if ok { soft(&detail) } else { muted(&detail) }
        );
    }
    println!();
    print_panel(
        "Providers",
        &[format!(
            "{} of {} configured providers are available on this machine.",
            green(installed.to_string()),
            list.len()
        )],
    );
}

fn limits_lines(
    usage: &UsageSnapshot,
    provider: &str,
    reserve_pct: f64,
    critical_pct: f64,
    previous: Option<&UsageSnapshot>,
) -> Vec<String> {
    let mut out = Vec::new();
    if !usage.available {
        out.push(format!(
            "{} {}",
            warn_badge(),
            soft(
                usage
                    .note
                    .clone()
                    .unwrap_or_else(|| "provider does not expose limit windows".into())
            )
        ));
        return out;
    }
    if usage.limits.is_empty() {
        out.push(format!(
            "{} {}",
            ok_badge(),
            soft("provider answered, but reported no windows (normal, not exhaustion)")
        ));
        return out;
    }
    let mut limits = usage.limits.clone();
    limits.sort_by_key(|w| w.window_mins);
    let mut prev_map: std::collections::HashMap<Option<u32>, f64> =
        std::collections::HashMap::new();
    if let Some(prev) = previous {
        for w in &prev.limits {
            prev_map.insert(w.window_mins, w.remaining_pct);
        }
    }
    for w in &limits {
        let remaining = w.remaining_pct.clamp(0.0, 100.0);
        let ratio = remaining / 100.0;
        let (health, health_color) = health_text(remaining, reserve_pct, critical_pct);
        let (rel, iso) = reset_parts(w.resets_at_unix);
        let mut lines = vec![
            format!(
                "{}  {}",
                bar(ratio, 34, BarKind::Remaining),
                bold(white(format!("{remaining:.1}% remaining")))
            ),
            format!(
                "used {:.1}% · remaining {:.1}% · resets {}  ({})",
                w.used_pct, w.remaining_pct, rel, iso
            ),
            format!("{} {}", badge("HEALTH", health_color), soft(health)),
        ];
        if let Some(prev_remaining) = prev_map.get(&w.window_mins) {
            let delta = remaining - prev_remaining;
            let arrow = if delta > 0.05 {
                green(format!("▲ +{delta:.1}% since last check"))
            } else if delta < -0.05 {
                red(format!("▼ {delta:.1}% since last check"))
            } else {
                muted("• unchanged since last check")
            };
            lines.push(arrow);
        }
        let title = format!(
            "{}  ·  used {:.1}% / remaining {:.1}%",
            window_label(w.window_mins),
            w.used_pct,
            w.remaining_pct
        );
        out.extend(panel(&title, &lines));
        out.push(String::new());
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    let _ = provider;
    out
}

/// Render limits cards, optionally with deltas from a previous snapshot.
pub fn limits_report(
    usage: &UsageSnapshot,
    provider: &str,
    reserve_pct: f64,
    critical_pct: f64,
    previous: Option<&UsageSnapshot>,
) {
    let mark = if provider == "fake" { "✦" } else { "⬡" };
    println!(
        "  {} {}  {}",
        accent(mark),
        bold(accent(format!("hive limits · {provider}"))),
        muted(format!(
            "reserve {reserve_pct:.0}% · critical {critical_pct:.0}%"
        ))
    );
    println!();
    for line in limits_lines(usage, provider, reserve_pct, critical_pct, previous) {
        println!("  {line}");
    }
}

pub fn stats_report(report: &StatsReport) {
    let sv = &report.savings;
    let kpis = vec![
        format!(
            "{} {}   {} {}   {} {}   {} {}",
            muted("turns"),
            bold(white(report.total_turns.to_string())),
            muted("success"),
            green(format!("{:.1}%", report.success_rate * 100.0)),
            muted("tokens"),
            bold(white(report.total_tokens.to_string())),
            muted("cost"),
            accent(format!("{:.2}%", report.total_cost_pct))
        ),
        format!(
            "{} {}  {}  {}",
            accent("saved vs always-high"),
            green(format!("{:.2}%", sv.saved_pct)),
            bar(sv.coverage_ratio, 18, BarKind::Remaining),
            muted(format!(
                "coverage {:.0}% ({} of {} turns; {} measured, {} estimated)",
                sv.coverage_ratio * 100.0,
                sv.turns_with_cost_data,
                sv.total_turns,
                sv.measured_turns,
                sv.estimated_turns
            ))
        ),
    ];
    print_panel("Overview", &kpis);
    println!();

    if report.model_stats.is_empty() {
        print_panel(
            "Model statistics",
            &[muted(
                "no turns recorded yet — run `hive run --provider fake \"...\"` to populate stats",
            )
            .to_string()],
        );
    } else {
        let mut lines = Vec::new();
        lines.push(format!(
            "  {:<10} {:<18} {:<7} {:<11} {:>5}  {:<14} {:>8} {:>10} {:>10}",
            bold(muted("provider")),
            bold(muted("model")),
            bold(muted("tier")),
            bold(muted("task")),
            bold(muted("turns")),
            bold(muted("success")),
            bold(muted("avg cost")),
            bold(muted("total cost")),
            bold(muted("tokens"))
        ));
        for s in &report.model_stats {
            let rate = s.success_rate.clamp(0.0, 1.0);
            let (mark, color) = if rate >= 0.9 {
                ("●", C_GREEN)
            } else if rate >= 0.6 {
                ("●", C_YELLOW)
            } else {
                ("●", C_RED)
            };
            let provider = truncate(&s.provider, 10);
            let model = truncate(&s.model, 18);
            let tier = wrap(&format!("38;5;{}", status_color(&s.tier)), &s.tier);
            let success = format!(
                "{:>3.0}% {}",
                rate * 100.0,
                bar(rate, 10, BarKind::Remaining)
            );
            lines.push(format!(
                "  {:<10} {:<18} {:<7} {:<11} {:>5}  {} {} {:>8.2} {:>10.2} {:>10}",
                accent(provider),
                soft(model),
                tier,
                soft(truncate(&s.task_type, 11)),
                s.turns,
                wrap(&format!("38;5;{color}"), mark),
                success,
                s.avg_cost_pct,
                s.total_cost_pct,
                s.tokens
            ));
        }
        println!(
            "  {}",
            bold(accent(
                "Model statistics (turns by model × tier × task type)"
            ))
        );
        for l in &lines {
            println!("{l}");
        }
    }

    println!();
    let method = vec![
        format!(
            "{} saved {:.2}% across {} of {} turns with cost data ({} measured, {} estimated; coverage {:.0}%)",
            bold(accent("Savings vs always-high:")),
            sv.saved_pct,
            sv.turns_with_cost_data,
            sv.total_turns,
            sv.measured_turns,
            sv.estimated_turns,
            sv.coverage_ratio * 100.0
        ),
        format!("{} {}", bold("Methodology:"), soft(&sv.methodology)),
    ];
    print_panel("Savings methodology", &method);
}

pub fn eval_report(report: &EvalReport, passed: bool) {
    print_header(
        "Classifier evaluation",
        &format!(
            "Rule classifier eval on {} labeled tasks ({} traps)",
            report.total, report.trap_total
        ),
    );
    let metrics: [(&str, f64, f64, &str); 4] = [
        ("complexity exact", report.complexity_exact, 0.85, "≥85%"),
        (
            "complexity within 1",
            report.complexity_within_one,
            0.85,
            "≥85%",
        ),
        ("deep-reasoning acc.", report.deep_accuracy, 0.90, "≥90%"),
        (
            "task type accuracy",
            report.task_type_accuracy,
            0.85,
            "≥85%",
        ),
    ];
    let trap_ratio = if report.trap_total == 0 {
        0.0
    } else {
        report.trap_passed as f64 / report.trap_total as f64
    };
    let mut lines = Vec::new();
    for (name, value, threshold, target) in metrics {
        let ok = value + 1e-9 >= threshold;
        let mark = if ok {
            badge("PASS", C_GREEN)
        } else {
            badge("FAIL", C_RED)
        };
        lines.push(format!(
            "{} {:<21} {}  {}  {}",
            mark,
            bold(name),
            bar(value, 20, BarKind::Remaining),
            bold(format!("{:>5.1}%", value * 100.0)),
            muted(format!("target {target}"))
        ));
    }
    let trap_ok = trap_ratio + 1e-9 >= 0.80;
    lines.push(format!(
        "{} {:<21} {}  {}  {}",
        if trap_ok {
            badge("PASS", C_GREEN)
        } else {
            badge("FAIL", C_RED)
        },
        bold("traps passed"),
        bar(trap_ratio, 20, BarKind::Remaining),
        bold(format!("{}/{}", report.trap_passed, report.trap_total)),
        muted("target ≥80%")
    ));
    print_panel("Metrics", &lines);
    println!();
    // Keep the canonical threshold line intact for scripts/tests and make it loud.
    let threshold_line = if passed {
        format!("  {} thresholds:           PASS", ok_badge())
    } else {
        format!("  {} thresholds:           FAIL", fail_badge())
    };
    println!("{threshold_line}");
    if !report.failures.is_empty() {
        println!();
        let failures: Vec<String> = report
            .failures
            .iter()
            .take(12)
            .map(|f| {
                format!(
                    "{} [{}] expected {}, got {}",
                    badge("MISS", C_RED),
                    f.id,
                    f.expected,
                    f.actual
                )
            })
            .collect();
        print_panel("Misclassified tasks", &failures);
    }
}

pub fn swarm_plan_report(est: &SwarmEstimate, goal: &str, recipe: Option<&str>, task_count: usize) {
    print_header(
        "Swarm plan",
        &format!(
            "{} task(s) · recipe {} · goal: {}",
            task_count,
            recipe.unwrap_or("generic"),
            goal
        ),
    );
    let cost_ratio = (est.total_high_pct / 100.0).clamp(0.0, 1.0);
    let summary = vec![
        format!(
            "estimated weekly-limit cost  {}  {}",
            bold(accent(format!(
                "{:.2}–{:.2}%",
                est.total_low_pct, est.total_high_pct
            ))),
            bar(cost_ratio, 26, BarKind::Cost)
        ),
        format!(
            "critical path  {}",
            est.critical_path
                .iter()
                .map(accent)
                .collect::<Vec<_>>()
                .join(&muted(" → "))
        ),
    ];
    print_panel("Plan summary", &summary);
    println!();
    for t in &est.tasks {
        let tier_color = match t.tier.as_str() {
            "high" => C_RED,
            "medium" => C_YELLOW,
            _ => C_GREEN,
        };
        let on_path = est.critical_path.iter().any(|c| c == &t.id);
        println!(
            "  {} {}  {}  {}  {}  {}",
            if on_path { accent("◆") } else { muted("◇") },
            bold(white(&t.id)),
            badge(t.role.as_str(), C_ACCENT),
            badge(&t.tier, tier_color),
            accent(format!("{:.2}–{:.2}%", t.est_low_pct, t.est_high_pct)),
            muted(format!(
                "deps: {} · claims: {}",
                if t.deps.is_empty() {
                    "—".into()
                } else {
                    t.deps.join(", ")
                },
                if t.claimed_files.is_empty() {
                    "—".into()
                } else {
                    t.claimed_files.join(", ")
                }
            ))
        );
        println!(
            "      {}{}",
            if on_path {
                format!("{} ", accent("critical path →"))
            } else {
                String::new()
            },
            soft(&t.title)
        );
    }
}

pub fn swarm_report(report: &SwarmReport) {
    print_header(
        &format!("Swarm {}", report.status),
        &format!("swarm {} · goal: {}", report.run_id, report.goal),
    );
    let done_count = report
        .tasks
        .iter()
        .filter(|t| t.status == "completed" || t.status == "done")
        .count();
    let progress = if report.tasks.is_empty() {
        0.0
    } else {
        done_count as f64 / report.tasks.len() as f64
    };
    let summary = vec![
        format!(
            "{}  {}  {}",
            badge("PROGRESS", status_color(&report.status)),
            bar(progress, 28, BarKind::Accent),
            muted(format!("{done_count}/{} tasks done", report.tasks.len()))
        ),
        format!(
            "estimated cost {:.2}–{:.2}% of weekly limits · recipe {}",
            report.est_low_pct,
            report.est_high_pct,
            report.recipe.as_deref().unwrap_or("generic")
        ),
        format!(
            "critical path: {}",
            report
                .critical_path
                .iter()
                .map(accent)
                .collect::<Vec<_>>()
                .join(&muted(" → "))
        ),
        format!(
            "integration branch: {}",
            report
                .integration_branch
                .clone()
                .unwrap_or_else(|| "(non-git temp copies)".into())
        ),
    ];
    print_panel("Swarm summary", &summary);
    println!();
    for t in &report.tasks {
        let (label, color) = match t.status.as_str() {
            "done" | "completed" => ("DONE", C_GREEN),
            "failed" | "error" => ("FAILED", C_RED),
            "blocked" => ("BLOCKED", C_RED),
            "cancelled" | "canceled" => ("CANCELLED", C_YELLOW),
            "running" => ("RUNNING", C_ACCENT),
            "pending" | "queued" => ("PENDING", C_DIM),
            other => (other, C_SOFT),
        };
        let model = format!(
            "{} / {}",
            t.provider.clone().unwrap_or_else(|| "-".into()),
            t.model.clone().unwrap_or_else(|| "-".into())
        );
        println!(
            "  {} {}  {}  {}  {}",
            badge(label, color),
            bold(white(&t.task_id)),
            badge(&t.role, C_ACCENT),
            soft(truncate(&model, 34)),
            muted(format!("tokens={} cost={:.2}%", t.tokens, t.cost_pct))
        );
        if let Some(s) = &t.summary {
            if !s.trim().is_empty() {
                println!(
                    "      {}",
                    truncate(s.trim(), terminal_width().saturating_sub(8).max(40))
                );
            }
        }
        if let Some(e) = &t.error {
            println!("      {} {}", red("error:"), e);
        }
    }
    if !report.merges.is_empty() {
        println!();
        let lines: Vec<String> = report
            .merges
            .iter()
            .map(|m| {
                let st = format!("{:?}", m.status).to_lowercase();
                format!(
                    "{} {}  {}  attempt {}  {}",
                    badge(&st, status_color(&st)),
                    bold(&m.task_id),
                    soft(&m.branch),
                    m.attempt,
                    m.error.clone().map(red).unwrap_or_default()
                )
            })
            .collect();
        print_panel("Merge queue", &lines);
    }
    println!();
    println!(
        "  {} {}  {}",
        muted("blackboard facts:"),
        bold(report.blackboard.len().to_string()),
        muted(format!("{} task(s) recorded", report.tasks.len()))
    );
    if let Some(err) = &report.error {
        println!("  {} {}", red("error:"), err);
    }
    println!();
    if report.status == "completed" {
        println!("  {} result: done", ok_badge());
    } else {
        println!("  {} result: {}", fail_badge(), report.status);
    }
}
