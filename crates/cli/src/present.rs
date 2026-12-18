//! Human-facing renderers for the `hive` CLI. Every function here is called only for non-JSON
//! output; JSON/CI-machine output stays untouched.

use crate::i18n;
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

fn display_status(status: &str) -> String {
    if !i18n::is_ru() {
        return status.to_ascii_uppercase();
    }
    match status {
        "completed" => "ЗАВЕРШЕНО".into(),
        "done" => "ГОТОВО".into(),
        "failed" | "error" => "ОШИБКА".into(),
        "cancelled" | "canceled" => "ОТМЕНЕНО".into(),
        "limit_exhausted" | "rate_limited" => "ЛИМИТ".into(),
        "blocked" => "ЗАБЛОКИРОВАНО".into(),
        "pending" | "queued" => "В ОЧЕРЕДИ".into(),
        "running" | "in_progress" => "ВЫПОЛНЯЕТСЯ".into(),
        other => other.to_ascii_uppercase(),
    }
}

fn display_decision(decision: &str) -> String {
    if !i18n::is_ru() {
        return decision.to_string();
    }
    match decision {
        "allow" | "allowed" => "разрешено".into(),
        "deny" | "denied" => "запрещено".into(),
        "session" | "allow_for_session" => "на сессию".into(),
        "cancel" | "cancelled" => "отмена".into(),
        other => other.to_string(),
    }
}

fn display_risk(risk: &str) -> String {
    if !i18n::is_ru() {
        return risk.to_string();
    }
    match risk.to_ascii_lowercase().as_str() {
        "read" => "чтение".into(),
        "write" => "запись".into(),
        "network" => "сеть".into(),
        "exec" | "command" => "команда".into(),
        "outsideproject" | "outside_project" => "вне проекта".into(),
        "permissions" => "права".into(),
        "destructive" => "разрушительное".into(),
        other => other.to_string(),
    }
}

fn display_kind(kind: &str) -> String {
    if !i18n::is_ru() {
        return kind.to_string();
    }
    match kind {
        "command_execution" => "команда".into(),
        "file_change" => "файл".into(),
        "permissions" => "права".into(),
        other => other.to_string(),
    }
}

pub fn run_report(report: &RunReport) {
    for (i, tr) in report.turns.iter().enumerate() {
        if i > 0 {
            println!();
        }
        let status_badge = badge(
            &display_status(&tr.turn.status),
            status_color(&tr.turn.status),
        );
        let meta = if i18n::is_ru() {
            format!(
                "усилие={} уровень={} · {:.0}мс · {} токенов",
                tr.turn.effort, tr.turn.tier, tr.turn.duration_ms as f64, tr.turn.tokens
            )
        } else {
            format!(
                "effort={} tier={} · {:.0}ms · {} tokens",
                tr.turn.effort, tr.turn.tier, tr.turn.duration_ms as f64, tr.turn.tokens
            )
        };
        println!(
            "  {} {}  {}  {}",
            status_badge,
            accent(format!("{} {}", i18n::t("turn", "ход"), tr.turn.id)),
            bold(format!("{}/{}", tr.turn.provider, tr.turn.model)),
            muted(meta)
        );
        if let Some(d) = &tr.decision {
            if i18n::is_ru() {
                println!(
                    "  маршрутизация: {:.0}% уверенности  {}  оценка {:.2}% (диапазон {:.2}–{:.2}%)",
                    d.confidence * 100.0,
                    bar(d.confidence, 14, BarKind::Accent),
                    d.est_cost.expected_pct,
                    d.est_cost.low_pct,
                    d.est_cost.high_pct
                );
            } else {
                println!(
                    "  routing: {:.0}% confidence  {}  est {:.2}% (range {:.2}–{:.2}%)",
                    d.confidence * 100.0,
                    bar(d.confidence, 14, BarKind::Accent),
                    d.est_cost.expected_pct,
                    d.est_cost.low_pct,
                    d.est_cost.high_pct
                );
            }
            println!(
                "           {} {}",
                muted(i18n::t("reason:", "причина:")),
                d.reason
            );
            if !d.alternatives.is_empty() {
                let alt: Vec<String> = d
                    .alternatives
                    .iter()
                    .map(|a| format!("{}/{} {} ({:.1})", a.provider, a.model, a.tier, a.score))
                    .collect();
                println!(
                    "           {} {}",
                    muted(i18n::t("alternatives:", "альтернативы:")),
                    alt.join(" · ")
                );
            }
            if d.fallback_required {
                if let Some(reason) = &d.fallback_reason {
                    println!(
                        "           {} {}",
                        yellow(i18n::t("fallback:", "резерв:")),
                        reason
                    );
                }
            }
        }
        if let Some(vs) = &tr.verification {
            for v in vs {
                let (mark, color) = if v.passed {
                    (i18n::t("PASS", "УСПЕХ"), C_GREEN)
                } else {
                    (i18n::t("FAIL", "ПРОВАЛ"), C_RED)
                };
                println!(
                    "  {} [{}] {}  {}  {}",
                    i18n::t("verify", "проверка"),
                    badge(mark, color),
                    bold(&v.name),
                    v.summary,
                    muted(if i18n::is_ru() {
                        format!("{}мс", v.duration_ms)
                    } else {
                        format!("{}ms", v.duration_ms)
                    })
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
                panel_lines.push(muted(if i18n::is_ru() {
                    format!("… ещё строк: {}", tr.response.lines().count() - 18)
                } else {
                    format!("… {} more lines", tr.response.lines().count() - 18)
                }));
            }
            print_panel(i18n::t("Response", "Ответ"), &panel_lines);
        }
    }

    if !report.verification.is_empty() && report.turns.is_empty() {
        for v in &report.verification {
            let (mark, color) = if v.passed {
                (i18n::t("PASS", "УСПЕХ"), C_GREEN)
            } else {
                (i18n::t("FAIL", "ПРОВАЛ"), C_RED)
            };
            println!(
                "  {} [{}] {}  {}",
                i18n::t("verify", "проверка"),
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
                badge(&display_decision(&a.decision), decision_color),
                bold(&a.summary),
                muted(format!(
                    "{}={}",
                    i18n::t("kind", "тип"),
                    display_kind(&a.kind)
                )),
                badge(&display_risk(&a.risk), risk_color(&a.risk)),
                muted(&a.request_id)
            ));
        }
        print_panel(i18n::t("Approvals", "Подтверждения"), &lines);
    }

    if let Some(sw) = &report.switched_to {
        println!();
        print_panel(
            i18n::t("Fallback switch", "Переключение на резерв"),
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
            "  {} {}  {}  {}",
            badge(i18n::t("OK", "ОК"), C_GREEN),
            i18n::t("result: done", "результат: готово"),
            muted(format!("{} {}", i18n::t("task", "задача"), report.task.id)),
            muted(format!(
                "{} {}",
                i18n::t("thread", "поток"),
                report.thread.id
            ))
        );
    } else {
        println!(
            "  {} {}: {} — {}",
            badge(i18n::t("FAIL", "ОШИБКА"), C_RED),
            i18n::t("result", "результат"),
            report.status,
            report
                .error
                .clone()
                .unwrap_or_else(|| i18n::t("unknown error", "неизвестная ошибка").into())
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
        "ok" => (
            i18n::t("ALL CHECKS PASSED", "ВСЕ ПРОВЕРКИ ПРОЙДЕНЫ"),
            C_GREEN,
        ),
        "degraded" => (
            i18n::t(
                "DEGRADED — WARNINGS PRESENT",
                "ОГРАНИЧЕНО — ЕСТЬ ПРЕДУПРЕЖДЕНИЯ",
            ),
            C_YELLOW,
        ),
        _ => (
            i18n::t("FAILED — ACTION REQUIRED", "ОШИБКА — ТРЕБУЕТСЯ ДЕЙСТВИЕ"),
            C_RED,
        ),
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
        if i18n::is_ru() {
            format!(
                "{}  {}  ·  сбоев: {}  ·  предупреждений: {}",
                badge("ДОКТОР", color),
                bold(overall),
                failures,
                warnings
            )
        } else {
            format!(
                "{}  {}  ·  {} failure(s)  ·  {} warning(s)",
                badge("DOCTOR", color),
                bold(overall),
                failures,
                warnings
            )
        },
        format!(
            "{} {}",
            muted(i18n::t("data dir:", "каталог данных:")),
            data_dir
        ),
        format!(
            "{} {}",
            muted(i18n::t("database:", "база данных:")),
            db_path
        ),
    ];
    print_panel(i18n::t("Environment", "Окружение"), &summary);
    if warnings > 0 || failures > 0 {
        println!(
            "  {} {}",
            yellow(i18n::t("Next:", "Далее:")),
            i18n::t(
                "see warnings above; `hive run --provider fake \"...\"` works offline without Codex.",
                "смотрите предупреждения выше; `hive run --provider fake \"...\"` работает офлайн без Codex."
            )
        );
    }
}

pub fn providers_report(list: &[Value]) {
    let mut installed = 0usize;
    println!(
        "  {:<26} {:<16} {:<8} {:<22} {}",
        bold(muted("ID")),
        bold(muted(i18n::t("KIND", "ТИП"))),
        bold(muted(i18n::t("STATUS", "СТАТУС"))),
        bold(muted(i18n::t("VERSION", "ВЕРСИЯ"))),
        bold(muted(i18n::t("PATH / NOTES", "ПУТЬ / ЗАМЕТКИ")))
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
            badge(i18n::t("yes", "да"), C_GREEN)
        } else {
            badge(i18n::t("no", "нет"), C_DIM)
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
        i18n::t("Providers", "Провайдеры"),
        &[if i18n::is_ru() {
            format!(
                "доступно {} из {} настроенных провайдеров на этой машине.",
                green(installed.to_string()),
                list.len()
            )
        } else {
            format!(
                "{} of {} configured providers are available on this machine.",
                green(installed.to_string()),
                list.len()
            )
        }],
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
            soft(usage.note.clone().unwrap_or_else(|| {
                i18n::t(
                    "provider does not expose limit windows",
                    "провайдер не предоставляет окна лимитов",
                )
                .into()
            }))
        ));
        return out;
    }
    if usage.limits.is_empty() {
        out.push(format!(
            "{} {}",
            ok_badge(),
            soft(i18n::t(
                "provider answered, but reported no windows (normal, not exhaustion)",
                "провайдер ответил, но окон не сообщил (это нормально, не исчерпание)"
            ))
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
                bold(white(if i18n::is_ru() {
                    format!("осталось {remaining:.1}%")
                } else {
                    format!("{remaining:.1}% remaining")
                }))
            ),
            if i18n::is_ru() {
                format!(
                    "использовано {:.1}% · осталось {:.1}% · сброс {}  ({})",
                    w.used_pct, w.remaining_pct, rel, iso
                )
            } else {
                format!(
                    "used {:.1}% · remaining {:.1}% · resets {}  ({})",
                    w.used_pct, w.remaining_pct, rel, iso
                )
            },
            format!(
                "{} {}",
                badge(i18n::t("HEALTH", "СОСТОЯНИЕ"), health_color),
                soft(health)
            ),
        ];
        if let Some(prev_remaining) = prev_map.get(&w.window_mins) {
            let delta = remaining - prev_remaining;
            let arrow = if delta > 0.05 {
                green(if i18n::is_ru() {
                    format!("▲ +{delta:.1}% с прошлой проверки")
                } else {
                    format!("▲ +{delta:.1}% since last check")
                })
            } else if delta < -0.05 {
                red(if i18n::is_ru() {
                    format!("▼ {delta:.1}% с прошлой проверки")
                } else {
                    format!("▼ {delta:.1}% since last check")
                })
            } else {
                muted(i18n::t(
                    "• unchanged since last check",
                    "• без изменений с прошлой проверки",
                ))
            };
            lines.push(arrow);
        }
        let title = if i18n::is_ru() {
            format!(
                "{}  ·  использовано {:.1}% / осталось {:.1}%",
                window_label(w.window_mins),
                w.used_pct,
                w.remaining_pct
            )
        } else {
            format!(
                "{}  ·  used {:.1}% / remaining {:.1}%",
                window_label(w.window_mins),
                w.used_pct,
                w.remaining_pct
            )
        };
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
        muted(if i18n::is_ru() {
            format!("резерв {reserve_pct:.0}% · критично {critical_pct:.0}%")
        } else {
            format!("reserve {reserve_pct:.0}% · critical {critical_pct:.0}%")
        })
    );
    println!();
    for line in limits_lines(usage, provider, reserve_pct, critical_pct, previous) {
        println!("  {line}");
    }
}

pub fn stats_report(report: &StatsReport) {
    let sv = &report.savings;
    let mut kpis = vec![format!(
        "{} {}   {} {}   {} {}   {} {}",
        muted(i18n::t("turns", "ходов")),
        bold(white(report.total_turns.to_string())),
        muted(i18n::t("success", "успех")),
        green(format!("{:.1}%", report.success_rate * 100.0)),
        muted(i18n::t("tokens", "токены")),
        bold(white(report.total_tokens.to_string())),
        muted(i18n::t("cost", "стоимость")),
        accent(format!("{:.2}%", report.total_cost_pct))
    )];
    if i18n::is_ru() {
        kpis.push(format!(
            "{} {}  {}",
            accent("экономия против always-high"),
            green(format!("{:.2}%", sv.saved_pct)),
            bar(sv.coverage_ratio, 18, BarKind::Remaining)
        ));
        kpis.push(muted(format!(
            "покрытие {:.0}% ({} из {} ходов; {} измерено, {} оценено)",
            sv.coverage_ratio * 100.0,
            sv.turns_with_cost_data,
            sv.total_turns,
            sv.measured_turns,
            sv.estimated_turns
        )));
    } else {
        kpis.push(format!(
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
        ));
    }
    print_panel(i18n::t("Overview", "Обзор"), &kpis);
    println!();

    if report.model_stats.is_empty() {
        print_panel(
            i18n::t("Model statistics", "Статистика по моделям"),
            &[muted(i18n::t(
                "no turns recorded yet — run `hive run --provider fake \"...\"` to populate stats",
                "ходов пока нет — выполните `hive run --provider fake \"...\"`, чтобы заполнить статистику",
            ))
            .to_string()],
        );
    } else {
        let cols = [12usize, 20, 8, 12, 6, 17, 9, 11, 8];
        let header_plain: Vec<String> = [
            i18n::t("provider", "провайдер"),
            i18n::t("model", "модель"),
            i18n::t("tier", "уровень"),
            i18n::t("task", "задача"),
            i18n::t("turns", "ходов"),
            i18n::t("success", "успех"),
            i18n::t("avg cost", "ср. цена"),
            i18n::t("total cost", "всего"),
            i18n::t("tokens", "токены"),
        ]
        .iter()
        .enumerate()
        .map(|(i, label)| bold(muted(pad(label, cols[i], i == 4))))
        .collect();
        let mut lines = Vec::new();
        lines.push(format!("  {}", header_plain.join("  ")));
        for s in &report.model_stats {
            let rate = s.success_rate.clamp(0.0, 1.0);
            let (mark, color) = if rate >= 0.9 {
                ("●", C_GREEN)
            } else if rate >= 0.6 {
                ("●", C_YELLOW)
            } else {
                ("●", C_RED)
            };
            let provider = accent(pad(&s.provider, cols[0], false));
            let model = soft(pad(&s.model, cols[1], false));
            let tier_color = match s.tier.as_str() {
                "high" => C_RED,
                "medium" => C_YELLOW,
                _ => C_GREEN,
            };
            let tier = wrap(&format!("38;5;{tier_color}"), &pad(&s.tier, cols[2], false));
            let task = soft(pad(&s.task_type, cols[3], false));
            let turns = muted(pad(&s.turns.to_string(), cols[4], true));
            let success = format!(
                "{} {} {}",
                wrap(&format!("38;5;{color}"), mark),
                pad(&format!("{:>3.0}%", rate * 100.0), 4, true),
                bar(rate, 10, BarKind::Remaining)
            );
            let avg = soft(pad(&format!("{:.2}", s.avg_cost_pct), cols[6], true));
            let total = soft(pad(&format!("{:.2}", s.total_cost_pct), cols[7], true));
            let tokens = muted(pad(&s.tokens.to_string(), cols[8], true));
            lines.push(format!(
                "  {}  {}  {}  {}  {}  {}  {}  {}  {}",
                provider, model, tier, task, turns, success, avg, total, tokens
            ));
        }
        println!(
            "  {}",
            bold(accent(i18n::t(
                "Model statistics (turns by model × tier × task type)",
                "Статистика по моделям (ходы по модели × уровню × типу задачи)"
            )))
        );
        for l in &lines {
            println!("{l}");
        }
    }

    println!();
    let mut method = vec![format!(
        "{} saved {:.2}% across {} of {} turns with cost data ({} measured, {} estimated; coverage {:.0}%)",
        bold(accent("Savings vs always-high:")),
        sv.saved_pct,
        sv.turns_with_cost_data,
        sv.total_turns,
        sv.measured_turns,
        sv.estimated_turns,
        sv.coverage_ratio * 100.0
    )];
    if i18n::is_ru() {
        method = vec![
            bold(accent(format!(
                "Сэкономлено {:.2}% на {} из {} ходов ({} измерено, {} оценено; покрытие {:.0}%).",
                sv.saved_pct,
                sv.turns_with_cost_data,
                sv.total_turns,
                sv.measured_turns,
                sv.estimated_turns,
                sv.coverage_ratio * 100.0
            ))),
            format!(
                "{} для ходов с данными о стоимости saved_pct = max(0, baseline_cost_pct − actual_cost_pct),",
                bold(i18n::t("Methodology:", "Методика:"))
            ),
            soft("baseline — стоимость high-маршрута, actual — измеренная дельта лимита или ожидаемая стоимость (оценка)."),
            soft("Ходы без данных о стоимости исключены и учтены в покрытии."),
        ];
    } else {
        method.push(format!(
            "{} {}",
            bold(i18n::t("Methodology:", "Методика:")),
            soft(&sv.methodology)
        ));
    }
    print_panel(i18n::t("Savings methodology", "Методика экономии"), &method);
}

pub fn eval_report(report: &EvalReport, passed: bool) {
    print_header(
        i18n::t("Classifier evaluation", "Оценка классификатора"),
        &if i18n::is_ru() {
            format!(
                "Оценка rule-классификатора на {} размеченных задачах ({} ловушек)",
                report.total, report.trap_total
            )
        } else {
            format!(
                "Rule classifier eval on {} labeled tasks ({} traps)",
                report.total, report.trap_total
            )
        },
    );
    let metrics: [(&str, f64, f64, &str); 4] = [
        (
            i18n::t("complexity exact", "точность сложности"),
            report.complexity_exact,
            0.85,
            "≥85%",
        ),
        (
            i18n::t("complexity within 1", "сложность ±1"),
            report.complexity_within_one,
            0.85,
            "≥85%",
        ),
        (
            i18n::t("deep-reasoning acc.", "глубокий анализ"),
            report.deep_accuracy,
            0.90,
            "≥90%",
        ),
        (
            i18n::t("task type accuracy", "точность типа задачи"),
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
            badge(i18n::t("PASS", "УСПЕХ"), C_GREEN)
        } else {
            badge(i18n::t("FAIL", "ПРОВАЛ"), C_RED)
        };
        lines.push(format!(
            "{} {:<21} {}  {}  {}",
            mark,
            bold(truncate(name, 21)),
            bar(value, 20, BarKind::Remaining),
            bold(format!("{:>5.1}%", value * 100.0)),
            muted(format!("{} {target}", i18n::t("target", "цель")))
        ));
    }
    let trap_ok = trap_ratio + 1e-9 >= 0.80;
    lines.push(format!(
        "{} {:<21} {}  {}  {}",
        if trap_ok {
            badge(i18n::t("PASS", "УСПЕХ"), C_GREEN)
        } else {
            badge(i18n::t("FAIL", "ПРОВАЛ"), C_RED)
        },
        bold(truncate(i18n::t("traps passed", "ловушки пройдены"), 21)),
        bar(trap_ratio, 20, BarKind::Remaining),
        bold(format!("{}/{}", report.trap_passed, report.trap_total)),
        muted(if i18n::is_ru() {
            "цель ≥80%"
        } else {
            "target ≥80%"
        })
    ));
    print_panel(i18n::t("Metrics", "Метрики"), &lines);
    println!();
    // Keep the canonical threshold line intact for scripts/tests and make it loud.
    let threshold_line = if i18n::is_ru() {
        if passed {
            format!("  {} пороги:             ПРОЙДЕНО", ok_badge())
        } else {
            format!("  {} пороги:             ПРОВАЛ", fail_badge())
        }
    } else if passed {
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
                if i18n::is_ru() {
                    format!(
                        "{} [{}] ожидалось {}, получено {}",
                        badge("ПРОМАХ", C_RED),
                        f.id,
                        f.expected,
                        f.actual
                    )
                } else {
                    format!(
                        "{} [{}] expected {}, got {}",
                        badge("MISS", C_RED),
                        f.id,
                        f.expected,
                        f.actual
                    )
                }
            })
            .collect();
        print_panel(
            i18n::t("Misclassified tasks", "Ошибочно классифицированные задачи"),
            &failures,
        );
    }
}

pub fn swarm_plan_report(est: &SwarmEstimate, goal: &str, recipe: Option<&str>, task_count: usize) {
    print_header(
        i18n::t("Swarm plan", "План роя"),
        &if i18n::is_ru() {
            format!(
                "задач: {} · рецепт {} · цель: {}",
                task_count,
                recipe.unwrap_or("generic"),
                goal
            )
        } else {
            format!(
                "{} task(s) · recipe {} · goal: {}",
                task_count,
                recipe.unwrap_or("generic"),
                goal
            )
        },
    );
    let cost_ratio = (est.total_high_pct / 100.0).clamp(0.0, 1.0);
    let summary = vec![
        format!(
            "{}  {}  {}",
            i18n::t(
                "estimated weekly-limit cost",
                "оценка расхода недельного лимита"
            ),
            bold(accent(format!(
                "{:.2}–{:.2}%",
                est.total_low_pct, est.total_high_pct
            ))),
            bar(cost_ratio, 26, BarKind::Cost)
        ),
        format!(
            "{}  {}",
            i18n::t("critical path", "критический путь"),
            est.critical_path
                .iter()
                .map(accent)
                .collect::<Vec<_>>()
                .join(&muted(" → "))
        ),
    ];
    print_panel(i18n::t("Plan summary", "Сводка плана"), &summary);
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
                "{}: {} · {}: {}",
                i18n::t("deps", "зависимости"),
                if t.deps.is_empty() {
                    "—".into()
                } else {
                    t.deps.join(", ")
                },
                i18n::t("claims", "файлы"),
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
                format!(
                    "{} ",
                    accent(i18n::t("critical path →", "критический путь →"))
                )
            } else {
                String::new()
            },
            soft(&t.title)
        );
    }
}

pub fn swarm_report(report: &SwarmReport) {
    print_header(
        &if i18n::is_ru() {
            format!("Рой {}", report.status)
        } else {
            format!("Swarm {}", report.status)
        },
        &if i18n::is_ru() {
            format!("рой {} · цель: {}", report.run_id, report.goal)
        } else {
            format!("swarm {} · goal: {}", report.run_id, report.goal)
        },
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
            badge(
                i18n::t("PROGRESS", "ПРОГРЕСС"),
                status_color(&report.status)
            ),
            bar(progress, 28, BarKind::Accent),
            muted(if i18n::is_ru() {
                format!("выполнено {done_count}/{} задач", report.tasks.len())
            } else {
                format!("{done_count}/{} tasks done", report.tasks.len())
            })
        ),
        if i18n::is_ru() {
            format!(
                "оценка стоимости {:.2}–{:.2}% недельных лимитов · рецепт {}",
                report.est_low_pct,
                report.est_high_pct,
                report.recipe.as_deref().unwrap_or("generic")
            )
        } else {
            format!(
                "estimated cost {:.2}–{:.2}% of weekly limits · recipe {}",
                report.est_low_pct,
                report.est_high_pct,
                report.recipe.as_deref().unwrap_or("generic")
            )
        },
        format!(
            "{}: {}",
            i18n::t("critical path", "критический путь"),
            report
                .critical_path
                .iter()
                .map(accent)
                .collect::<Vec<_>>()
                .join(&muted(" → "))
        ),
        format!(
            "{}: {}",
            i18n::t("integration branch", "интеграционная ветка"),
            report.integration_branch.clone().unwrap_or_else(|| i18n::t(
                "(non-git temp copies)",
                "(временные копии без git)"
            )
            .into())
        ),
    ];
    print_panel(i18n::t("Swarm summary", "Сводка роя"), &summary);
    println!();
    for t in &report.tasks {
        let (label, color) = match t.status.as_str() {
            "done" | "completed" => (i18n::t("DONE", "ГОТОВО"), C_GREEN),
            "failed" | "error" => (i18n::t("FAILED", "ОШИБКА"), C_RED),
            "blocked" => (i18n::t("BLOCKED", "ЗАБЛОКИРОВАНО"), C_RED),
            "cancelled" | "canceled" => (i18n::t("CANCELLED", "ОТМЕНЕНО"), C_YELLOW),
            "running" => (i18n::t("RUNNING", "ВЫПОЛНЯЕТСЯ"), C_ACCENT),
            "pending" | "queued" => (i18n::t("PENDING", "ОЖИДАЕТ"), C_DIM),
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
            muted(if i18n::is_ru() {
                format!("токены={} стоимость={:.2}%", t.tokens, t.cost_pct)
            } else {
                format!("tokens={} cost={:.2}%", t.tokens, t.cost_pct)
            })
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
            println!("      {} {}", red(i18n::t("error:", "ошибка:")), e);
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
                    "{} {}  {}  {} {}  {}",
                    badge(&st, status_color(&st)),
                    bold(&m.task_id),
                    soft(&m.branch),
                    i18n::t("attempt", "попытка"),
                    m.attempt,
                    m.error.clone().map(red).unwrap_or_default()
                )
            })
            .collect();
        print_panel(i18n::t("Merge queue", "Очередь слияний"), &lines);
    }
    println!();
    println!(
        "  {} {}  {}",
        muted(i18n::t("blackboard facts:", "факты доски:")),
        bold(report.blackboard.len().to_string()),
        muted(if i18n::is_ru() {
            format!("записано задач: {}", report.tasks.len())
        } else {
            format!("{} task(s) recorded", report.tasks.len())
        })
    );
    if let Some(err) = &report.error {
        println!("  {} {}", red(i18n::t("error:", "ошибка:")), err);
    }
    println!();
    if report.status == "completed" {
        println!(
            "  {} {}",
            ok_badge(),
            i18n::t("result: done", "результат: готово")
        );
    } else {
        println!(
            "  {} {}: {}",
            fail_badge(),
            i18n::t("result", "результат"),
            report.status
        );
    }
}

/// Human-readable provider catalog (same JSON shape as `providers catalog --json`).
pub fn providers_catalog_report(entries: &[Value]) {
    print_header(
        i18n::t("Providers catalog", "Каталог провайдеров"),
        i18n::t(
            "CLI/subscription login and API modes · API keys live only in the OS credential store",
            "Режимы CLI/подписка и API · API-ключи хранятся только в системном хранилище",
        ),
    );
    for e in entries {
        let name = e["name"].as_str().unwrap_or("?");
        let id = e["id"].as_str().unwrap_or("?");
        let category = e["category"].as_str().unwrap_or("agent");
        let installed = e["installed"].as_bool().unwrap_or(false);
        let connected = e["connected"].as_bool().unwrap_or(false);
        let desc = e["description"].as_str().unwrap_or("");
        println!(
            "  {} {}  {}  {}",
            badge(category, C_ACCENT),
            bold(white(format!("{name} ({id})"))),
            if connected {
                badge(i18n::t("connected", "подключён"), C_GREEN)
            } else if installed {
                badge(i18n::t("installed", "установлен"), C_YELLOW)
            } else {
                badge(i18n::t("not installed", "не установлен"), C_DIM)
            },
            muted(desc)
        );
        for m in e["modes"].as_array().cloned().unwrap_or_default() {
            let mode_id = m["id"].as_str().unwrap_or("?");
            let label = m["label"].as_str().unwrap_or("");
            let transport = m["transport"].as_str().unwrap_or("");
            let m_installed = m["installed"].as_bool().unwrap_or(false);
            let m_connected = m["connected"].as_bool().unwrap_or(false);
            let connectable = m["connectable"].as_bool().unwrap_or(false);
            let status = if m_connected {
                badge(i18n::t("connected", "подключён"), C_GREEN)
            } else if connectable {
                badge(i18n::t("available", "доступен"), C_YELLOW)
            } else {
                badge(i18n::t("guided", "вручную"), C_DIM)
            };
            println!(
                "      {} {}  {}  {}  {}",
                accent(format!("--mode {mode_id}")),
                bold(label),
                status,
                muted(format!("transport={transport}")),
                if m_installed {
                    muted(i18n::t("installed", "установлен"))
                } else {
                    muted(i18n::t("not installed", "не установлен"))
                }
            );
            if let Some(cmd) = m["loginCommand"].as_str() {
                println!(
                    "          {} {}",
                    muted(i18n::t("login:", "вход:")),
                    accent(cmd)
                );
            }
            if let Some(cmd) = m["installCommand"].as_str() {
                println!(
                    "          {} {}",
                    muted(i18n::t("install:", "установка:")),
                    soft(cmd)
                );
            }
            if let Some(base) = m["baseUrl"].as_str() {
                println!("          {} {}", muted("API:"), soft(base));
            }
            if let Some(notes) = m["notes"].as_str() {
                println!("          {}", muted(notes));
            }
        }
        if let Some(url) = e["docsUrl"].as_str() {
            println!(
                "      {} {}",
                muted(i18n::t("docs:", "документация:")),
                muted(url)
            );
        }
        println!();
    }
    println!(
        "  {}",
        muted(i18n::t(
            "Connect API modes with `hive providers connect <id> --mode api --key-stdin`; verify CLI installs with `--mode cli`.",
            "Подключение API: `hive providers connect <id> --mode api --key-stdin`; проверка CLI: `--mode cli`."
        ))
    );
}
