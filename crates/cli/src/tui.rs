//! Minimal ratatui dashboard for the CLI/TUI (`hive tui`).

use hive_core::config::AppConfig;
use hive_core::store::Store;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Gauge, Paragraph, Row, Table, Tabs, Wrap};
use ratatui::{Frame, Terminal};
use std::io;
use std::time::Duration;

pub const TABS: [&str; 4] = ["Agents", "Limits", "Approvals", "Stats"];
pub const TAB_COUNT: usize = 4;

#[derive(Debug, Clone, Default)]
pub struct TuiData {
    pub project_count: usize,
    pub tasks: Vec<TuiTaskRow>,
    pub limits: Vec<(String, f64, String)>,
    pub approvals: Vec<(String, String, String, String)>, // summary, risk, decision, time
    pub stats: Vec<(String, String, String, i64, f64, f64)>, // provider, model, tier, turns, success_rate, total_cost
    pub audit_ok: bool,
    pub last_swarm: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct TuiTaskRow {
    pub title: String,
    pub role: String,
    pub status: String,
    pub model: String,
    pub progress: f64,
}

pub fn load_tui_data(store: &Store) -> TuiData {
    let mut data = TuiData::default();
    if let Ok(projects) = store.list_projects() {
        data.project_count = projects.len();
        let mut tasks = Vec::new();
        for p in &projects {
            if let Ok(list) = store.list_tasks(&p.id) {
                tasks.extend(list);
            }
        }
        tasks.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        tasks.truncate(12);
        data.tasks = tasks
            .into_iter()
            .map(|t| {
                let progress = if t.status == "done" { 1.0 } else { 0.4 };
                TuiTaskRow {
                    title: t.title.chars().take(36).collect(),
                    role: t.role,
                    status: t.status,
                    model: format!(
                        "{}/{}",
                        t.pinned_provider.unwrap_or_else(|| "auto".into()),
                        t.pinned_model.unwrap_or_else(|| "model".into())
                    ),
                    progress,
                }
            })
            .collect();
    }
    if let Some(swarm) = store.latest_swarm_run_id().ok().flatten() {
        data.last_swarm = Some(swarm);
    }
    // Limits: prefer Codex then fake.
    for provider in ["codex", "fake"] {
        if let Ok(Some(usage)) = store.latest_usage(provider) {
            for w in usage.limits {
                let label = match w.window_mins {
                    Some(300) => "5h".to_string(),
                    Some(10_080) => "weekly".to_string(),
                    Some(m) => format!("{m}m"),
                    None => "window".to_string(),
                };
                let reset = w
                    .resets_at_unix
                    .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
                    .map(|dt| dt.to_rfc3339())
                    .unwrap_or_else(|| "reset unknown".into());
                data.limits
                    .push((format!("{provider} {label}"), w.remaining_pct, reset));
            }
            break;
        }
    }
    if let Ok(audit) = store.list_audit() {
        data.audit_ok = store.verify_audit().is_ok();
        for e in audit {
            if e.action == "approval.decided" {
                let summary = e
                    .detail
                    .split_once("summary=")
                    .map(|(_, s)| {
                        s.split_once(" risk=")
                            .map(|(a, _)| a)
                            .unwrap_or(s)
                            .to_string()
                    })
                    .unwrap_or_else(|| e.detail.clone());
                let risk = e
                    .detail
                    .split_once("risk=")
                    .and_then(|(_, s)| s.split_whitespace().next())
                    .map(str::to_string)
                    .unwrap_or_default();
                data.approvals.push((summary, risk, e.decision, e.ts));
            }
        }
        data.approvals.reverse();
        data.approvals.truncate(12);
    }
    if let Ok(stats) = store.model_stats() {
        data.stats = stats
            .into_iter()
            .map(|s| {
                (
                    s.provider,
                    s.model,
                    s.tier,
                    s.turns,
                    s.success_rate,
                    s.total_cost_pct,
                )
            })
            .collect();
    }
    data
}

fn draw_ui(frame: &mut Frame<'_>, data: &TuiData, tab: usize, config: &AppConfig) {
    let area: Rect = frame.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Min(5),
            Constraint::Length(2),
        ])
        .split(area);
    let title = Paragraph::new(Line::from(vec![
        Span::styled(
            "HiveRoute",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  Swarm Dashboard  "),
        Span::styled(
            format!(
                "mode={:?} profile={} theme={}",
                config.router.mode, config.security.profile, config.ui.theme
            ),
            Style::default().fg(Color::DarkGray),
        ),
    ]))
    .block(Block::default().borders(Borders::ALL));
    frame.render_widget(title, chunks[0]);
    let tabs = Tabs::new(TABS.iter().map(|t| Line::from(*t)))
        .select(tab)
        .highlight_style(
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
        .block(Block::default().borders(Borders::ALL).title(" Panels "));
    frame.render_widget(tabs, chunks[1]);

    match tab {
        0 => draw_agents(frame, chunks[2], data),
        1 => draw_limits(frame, chunks[2], data),
        2 => draw_approvals(frame, chunks[2], data),
        _ => draw_stats(frame, chunks[2], data),
    }

    let footer = Paragraph::new(format!(
        " Tab: switch panel   r: refresh   q: quit   | projects: {}   audit: {}   last swarm: {}",
        data.project_count,
        if data.audit_ok { "ok" } else { "INVALID" },
        data.last_swarm.as_deref().unwrap_or("-")
    ))
    .style(Style::default().fg(Color::DarkGray));
    frame.render_widget(footer, chunks[3]);
}

fn draw_agents(frame: &mut Frame<'_>, area: Rect, data: &TuiData) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Swarm Agents ");
    if data.tasks.is_empty() {
        let p = Paragraph::new("No tasks yet.\nRun `hive run --provider fake \"...\"` or `hive swarm run --provider fake \"...\"` to fill the board.")
            .wrap(Wrap { trim: true })
            .block(block);
        frame.render_widget(p, area);
        return;
    }
    let header = Row::new(["Task", "Role", "Status", "Model", "Progress"])
        .style(Style::default().add_modifier(Modifier::BOLD));
    let rows: Vec<Row> = data
        .tasks
        .iter()
        .map(|t| {
            Row::new(vec![
                Cell::from(t.title.clone()),
                Cell::from(t.role.clone()),
                Cell::from(t.status.clone()),
                Cell::from(t.model.clone()),
                Cell::from(format!("{:.0}%", t.progress * 100.0)),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Percentage(34),
            Constraint::Length(11),
            Constraint::Length(11),
            Constraint::Percentage(26),
            Constraint::Length(9),
        ],
    )
    .header(header)
    .block(block);
    frame.render_widget(table, area);
}

fn draw_limits(frame: &mut Frame<'_>, area: Rect, data: &TuiData) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Limits & Fallback Chain ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if data.limits.is_empty() {
        let p = Paragraph::new("No limit snapshot recorded yet.\nRun a task or `hive limits --provider codex` to refresh.").wrap(Wrap { trim: true });
        frame.render_widget(p, inner);
        return;
    }
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(
            data.limits
                .iter()
                .map(|_| Constraint::Length(3))
                .chain(std::iter::once(Constraint::Min(1)))
                .collect::<Vec<_>>(),
        )
        .split(inner);
    for (i, (label, remaining, reset)) in data.limits.iter().enumerate() {
        if i >= chunks.len() {
            break;
        }
        let gauge = Gauge::default()
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!(" {label} — {remaining:.1}% left — resets {reset} ")),
            )
            .gauge_style(Style::default().fg(if *remaining < 15.0 {
                Color::Red
            } else if *remaining < 30.0 {
                Color::Yellow
            } else {
                Color::Green
            }))
            .ratio((remaining / 100.0).clamp(0.0, 1.0));
        frame.render_widget(gauge, chunks[i]);
    }
}

fn draw_approvals(frame: &mut Frame<'_>, area: Rect, data: &TuiData) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Approval Queue (recent decisions) ");
    if data.approvals.is_empty() {
        let p = Paragraph::new("No approval requests recorded.\nProvider commands, file changes and permission requests always appear here with their risk level.")
            .wrap(Wrap { trim: true })
            .block(block);
        frame.render_widget(p, area);
        return;
    }
    let header = Row::new(["Summary", "Risk", "Decision", "When"])
        .style(Style::default().add_modifier(Modifier::BOLD));
    let rows: Vec<Row> = data
        .approvals
        .iter()
        .map(|(s, r, d, ts)| {
            let style = if d == "deny" {
                Style::default().fg(Color::Red)
            } else {
                Style::default().fg(Color::Green)
            };
            Row::new(vec![
                Cell::from(s.chars().take(60).collect::<String>()),
                Cell::from(r.clone()),
                Cell::from(d.clone()).style(style),
                Cell::from(ts.chars().take(19).collect::<String>()),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Percentage(48),
            Constraint::Length(14),
            Constraint::Length(16),
            Constraint::Length(21),
        ],
    )
    .header(header)
    .block(block);
    frame.render_widget(table, area);
}

fn draw_stats(frame: &mut Frame<'_>, area: Rect, data: &TuiData) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Statistics by Model x Tier x Task type ");
    if data.stats.is_empty() {
        let p = Paragraph::new("No completed turns yet.").block(block);
        frame.render_widget(p, area);
        return;
    }
    let header = Row::new(["Provider", "Model", "Tier", "Turns", "Success", "Cost %"])
        .style(Style::default().add_modifier(Modifier::BOLD));
    let rows: Vec<Row> = data
        .stats
        .iter()
        .map(|(p, m, t, turns, rate, cost)| {
            Row::new(vec![
                Cell::from(p.clone()),
                Cell::from(m.clone()),
                Cell::from(t.clone()),
                Cell::from(turns.to_string()),
                Cell::from(format!("{:.0}%", rate * 100.0)),
                Cell::from(format!("{cost:.2}")),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Percentage(20),
            Constraint::Percentage(30),
            Constraint::Length(10),
            Constraint::Length(7),
            Constraint::Length(9),
            Constraint::Length(9),
        ],
    )
    .header(header)
    .block(block);
    frame.render_widget(table, area);
}

/// Render one frame into an in-memory test backend and return the text (for snapshot tests).
#[cfg(test)]
pub fn render_snapshot(
    store: &Store,
    config: &AppConfig,
    tab: usize,
    width: u16,
    height: u16,
) -> String {
    use ratatui::backend::TestBackend;
    let data = load_tui_data(store);
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|f| draw_ui(f, &data, tab % TAB_COUNT, config))
        .expect("draw tui");
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..height {
        for x in 0..width {
            if let Some(cell) = buffer.cell((x, y)) {
                out.push_str(cell.symbol());
            }
        }
        out.push('\n');
    }
    out
}

/// Interactive TUI loop. Returns on `q`/Esc or when the terminal is not available.
pub fn run_tui(store: &Store, config: &AppConfig) -> io::Result<()> {
    use crossterm::event::{self, Event, KeyCode, KeyModifiers};
    use crossterm::execute;
    use crossterm::terminal::{
        disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
    };
    use ratatui::backend::CrosstermBackend;

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    let mut tab = 0usize;
    let mut data = load_tui_data(store);
    let result = (|| -> io::Result<()> {
        loop {
            terminal.draw(|f| draw_ui(f, &data, tab, config))?;
            if event::poll(Duration::from_millis(250))? {
                if let Event::Key(key) = event::read()? {
                    if key.modifiers.contains(KeyModifiers::CONTROL)
                        && key.code == KeyCode::Char('c')
                    {
                        break;
                    }
                    match key.code {
                        KeyCode::Char('q') | KeyCode::Esc => break,
                        KeyCode::Tab | KeyCode::Right => tab = (tab + 1) % TAB_COUNT,
                        KeyCode::BackTab | KeyCode::Left => tab = (tab + TAB_COUNT - 1) % TAB_COUNT,
                        KeyCode::Char('r') => data = load_tui_data(store),
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    })();
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use hive_core::models::NewTask;
    use hive_providers::{RateLimitWindowInfo, UsageSnapshot};

    fn demo_store() -> (Store, tempfile::TempDir) {
        let store = Store::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = store
            .ensure_project(dir.path(), Some("Demo Project"))
            .unwrap();
        let task = store
            .create_task(&NewTask::simple(
                &project.id,
                "Fix parser bug in CSV export",
            ))
            .unwrap();
        store.update_task_status(&task.id, "done").unwrap();
        store
            .append_audit(
                "user",
                Some(&task.id),
                "approval.decided",
                "deny",
                "summary=rm -rf / risk=OutsideProject",
            )
            .unwrap();
        store
            .record_usage_sample(
                "fake",
                None,
                None,
                &UsageSnapshot {
                    available: true,
                    limits: vec![
                        RateLimitWindowInfo {
                            window_mins: Some(300),
                            used_pct: 10.0,
                            remaining_pct: 90.0,
                            resets_at_unix: Some(1_800_000_000),
                            slot: None,
                        },
                        RateLimitWindowInfo {
                            window_mins: Some(10_080),
                            used_pct: 20.0,
                            remaining_pct: 80.0,
                            resets_at_unix: Some(1_900_000_000),
                            slot: None,
                        },
                    ],
                    note: None,
                },
            )
            .unwrap();
        (store, dir)
    }

    #[test]
    fn tui_renders_all_panels_with_live_store_data() {
        let (store, _dir) = demo_store();
        let config = AppConfig::default();
        let agents = render_snapshot(&store, &config, 0, 110, 28);
        assert!(agents.contains("HiveRoute"));
        assert!(agents.contains("Swarm Dashboard"));
        assert!(agents.contains("Agents"));
        assert!(agents.contains("Fix parser bug in CSV export"));
        assert!(agents.contains("done"));
        assert!(agents.contains("Tab: switch panel"));

        let limits = render_snapshot(&store, &config, 1, 110, 28);
        assert!(limits.contains("Limits"));
        assert!(limits.contains("5h"));
        assert!(limits.contains("weekly"));
        assert!(limits.contains("90.0% left"));
        assert!(limits.contains("80.0% left"));

        let approvals = render_snapshot(&store, &config, 2, 110, 28);
        assert!(approvals.contains("Approval Queue"));
        assert!(approvals.contains("rm -rf /"));
        assert!(approvals.contains("OutsideProject"));
        assert!(approvals.contains("deny"));

        let stats = render_snapshot(&store, &config, 3, 110, 28);
        assert!(stats.contains("Statistics"));
        assert!(stats.contains("No completed turns yet") || stats.contains("fake"));

        let narrow = render_snapshot(&store, &config, 0, 60, 20);
        assert!(narrow.contains("HiveRoute"));
    }
}
