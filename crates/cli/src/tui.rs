//! Ratatui dashboard for the CLI/TUI (`hive tui`).
//!
//! Visual language mirrors the desktop app: dark slate panels, cyan accent, green/amber/red
//! status colours, rounded borders, live spinners and limit gauges with reset countdowns.

use hive_core::config::AppConfig;
use hive_core::store::Store;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Cell, Gauge, Paragraph, Row, Table, Tabs, Wrap,
};
use ratatui::{Frame, Terminal};
use std::io;
use std::time::Duration;

pub const TAB_COUNT: usize = 4;

const ACCENT: Color = Color::Rgb(92, 200, 255);
const GREEN: Color = Color::Rgb(88, 214, 141);
const YELLOW: Color = Color::Rgb(245, 185, 66);
const RED: Color = Color::Rgb(255, 107, 107);
const MUTED: Color = Color::Rgb(125, 145, 165);
const SOFT: Color = Color::Rgb(190, 202, 214);
const WHITE: Color = Color::Rgb(238, 244, 250);
const BORDER: Color = Color::Rgb(58, 76, 94);
const TRACK: Color = Color::Rgb(34, 46, 58);

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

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
                let progress = match t.status.as_str() {
                    "done" | "completed" => 1.0,
                    "running" | "in_progress" => 0.62,
                    "failed" | "error" => 0.45,
                    _ => 0.12,
                };
                TuiTaskRow {
                    title: t.title.chars().take(38).collect(),
                    role: t.role,
                    status: t.status,
                    model: format!(
                        "{}/{}",
                        t.pinned_provider.clone().unwrap_or_else(|| "auto".into()),
                        t.pinned_model.clone().unwrap_or_else(|| "model".into())
                    ),
                    progress,
                }
            })
            .collect();
    }
    if let Some(swarm) = store.latest_swarm_run_id().ok().flatten() {
        data.last_swarm = Some(swarm);
    }
    // Limits: prefer Codex then fake. Prefer the most recent provider sample.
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

fn panel(title: impl Into<String>, color: Color) -> Block<'static> {
    let title = title.into();
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER))
        .title(Line::from(Span::styled(
            format!(" {title} "),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        )))
}

fn status_color(status: &str) -> Color {
    match status {
        "done" | "completed" | "passed" | "ok" | "allow" | "allowed" => GREEN,
        "failed" | "error" | "deny" | "denied" | "blocked" => RED,
        "running" | "in_progress" | "pending" | "queued" | "paused" => YELLOW,
        _ => ACCENT,
    }
}

fn risk_color(risk: &str) -> Color {
    match risk.to_ascii_lowercase().as_str() {
        "read" => GREEN,
        "write" | "network" | "exec" | "command" => YELLOW,
        _ => RED,
    }
}

fn progress_bar(ratio: f64, width: usize, color: Color) -> Line<'static> {
    let ratio = ratio.clamp(0.0, 1.0);
    let filled = (ratio * width as f64).round() as usize;
    let mut spans = vec![Span::styled("█".repeat(filled), Style::default().fg(color))];
    spans.push(Span::styled(
        "░".repeat(width.saturating_sub(filled)),
        Style::default().fg(TRACK),
    ));
    spans.push(Span::styled(
        format!(" {:>3.0}%", ratio * 100.0),
        Style::default().fg(SOFT),
    ));
    Line::from(spans)
}

fn draw_ui(frame: &mut Frame<'_>, data: &TuiData, tab: usize, config: &AppConfig, tick: u64) {
    let area: Rect = frame.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),
            Constraint::Length(3),
            Constraint::Min(5),
            Constraint::Length(2),
        ])
        .split(area);

    let running = data.tasks.iter().any(|t| {
        matches!(
            t.status.as_str(),
            "running" | "in_progress" | "pending" | "queued"
        )
    });
    let spin = if running {
        SPINNER[(tick as usize) % SPINNER.len()]
    } else {
        "●"
    };
    let header = vec![
        Line::from(vec![
            Span::styled(
                " ⬡ HiveRoute ",
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                " Swarm Dashboard ",
                Style::default().fg(WHITE).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {spin} {} ", if running { "working" } else { "idle" }),
                Style::default().fg(if running { YELLOW } else { GREEN }),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                format!("  mode={:?}", config.router.mode),
                Style::default().fg(SOFT),
            ),
            Span::styled(
                format!("  profile={}", config.security.profile),
                Style::default().fg(SOFT),
            ),
            Span::styled(
                format!("  network={}", config.security.network_policy),
                Style::default().fg(SOFT),
            ),
            Span::styled(
                format!("  audit={}", if data.audit_ok { "ok" } else { "INVALID" }),
                Style::default().fg(if data.audit_ok { GREEN } else { RED }),
            ),
        ]),
    ];
    frame.render_widget(
        Paragraph::new(header).block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(BORDER)),
        ),
        chunks[0],
    );

    let tab_titles = [" ◆ Agents ", " ◈ Limits ", " ⚖ Approvals ", " ▤ Stats "];
    let tabs = Tabs::new(tab_titles)
        .select(tab)
        .highlight_style(
            Style::default()
                .fg(Color::Rgb(10, 16, 22))
                .bg(ACCENT)
                .add_modifier(Modifier::BOLD),
        )
        .divider(Span::styled(" │ ", Style::default().fg(BORDER)))
        .block(panel(
            format!(" Panels · {}/{} ", tab + 1, TAB_COUNT),
            ACCENT,
        ));
    frame.render_widget(tabs, chunks[1]);

    match tab {
        0 => draw_agents(frame, chunks[2], data, tick),
        1 => draw_limits(frame, chunks[2], data, config),
        2 => draw_approvals(frame, chunks[2], data),
        _ => draw_stats(frame, chunks[2], data),
    }

    let footer = Paragraph::new(vec![
        Line::from(vec![
            Span::styled(" Tab: switch panel ", Style::default().fg(ACCENT)),
            Span::styled(" ←/→ or 1-4 ", Style::default().fg(SOFT)),
            Span::styled(" r: refresh ", Style::default().fg(ACCENT)),
            Span::styled(" q: quit ", Style::default().fg(ACCENT)),
            Span::styled("│ ", Style::default().fg(BORDER)),
            Span::styled(
                format!("projects: {} ", data.project_count),
                Style::default().fg(SOFT),
            ),
            Span::styled(
                format!("audit: {} ", if data.audit_ok { "ok" } else { "INVALID" }),
                Style::default().fg(if data.audit_ok { GREEN } else { RED }),
            ),
            Span::styled(
                format!("last swarm: {}", data.last_swarm.as_deref().unwrap_or("-")),
                Style::default().fg(MUTED),
            ),
        ]),
        Line::from(vec![Span::styled(
            " local-first · SQLite WAL · ratio bars are remaining limits (green ≥30% · amber 10–30% · red <10%)",
            Style::default().fg(MUTED),
        )]),
    ]);
    frame.render_widget(footer, chunks[3]);
}

fn draw_agents(frame: &mut Frame<'_>, area: Rect, data: &TuiData, tick: u64) {
    let done = data
        .tasks
        .iter()
        .filter(|t| matches!(t.status.as_str(), "done" | "completed"))
        .count();
    let block = panel(
        format!(
            " Swarm Agents · {} task(s) · {} done ",
            data.tasks.len(),
            done
        ),
        ACCENT,
    );
    if data.tasks.is_empty() {
        let p = Paragraph::new(vec![
            Line::from(Span::styled(
                "  No tasks yet.",
                Style::default().fg(WHITE).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(vec![
                Span::styled("  Run ", Style::default().fg(MUTED)),
                Span::styled(
                    "hive run --provider fake \"...\"",
                    Style::default().fg(ACCENT),
                ),
                Span::styled(" or ", Style::default().fg(MUTED)),
                Span::styled(
                    "hive swarm run --provider fake \"...\"",
                    Style::default().fg(ACCENT),
                ),
            ]),
            Line::from(vec![
                Span::styled("  to fill the board.", Style::default().fg(MUTED)),
                Span::styled(
                    format!("  {}", SPINNER[(tick as usize) % SPINNER.len()]),
                    Style::default().fg(BORDER),
                ),
            ]),
        ])
        .wrap(Wrap { trim: true })
        .block(block);
        frame.render_widget(p, area);
        return;
    }
    let header = Row::new(vec![
        Cell::from("Task"),
        Cell::from("Role"),
        Cell::from("Status"),
        Cell::from("Model"),
        Cell::from("Progress"),
    ])
    .style(Style::default().fg(MUTED).add_modifier(Modifier::BOLD));
    let rows: Vec<Row> = data
        .tasks
        .iter()
        .map(|t| {
            let color = status_color(&t.status);
            let progress = if matches!(t.status.as_str(), "running" | "in_progress") {
                // Subtle live pulse for running tasks while the TUI loop ticks.
                let pulse = ((tick % 12) as f64 / 12.0) * 0.18;
                (t.progress + pulse).min(0.95)
            } else {
                t.progress
            };
            Row::new(vec![
                Cell::from(Span::styled(t.title.clone(), Style::default().fg(WHITE))),
                Cell::from(Span::styled(t.role.clone(), Style::default().fg(SOFT))),
                Cell::from(Span::styled(
                    t.status.clone(),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                )),
                Cell::from(Span::styled(t.model.clone(), Style::default().fg(SOFT))),
                Cell::from(progress_bar(progress, 12, color)),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Percentage(34),
            Constraint::Length(11),
            Constraint::Length(12),
            Constraint::Percentage(25),
            Constraint::Length(21),
        ],
    )
    .header(header)
    .block(block);
    frame.render_widget(table, area);
}

fn draw_limits(frame: &mut Frame<'_>, area: Rect, data: &TuiData, config: &AppConfig) {
    let reserve = config.router.reserve_pct;
    let critical = config.router.critical_limit_pct;
    let block = panel(
        format!(" Limits & Fallback Chain · reserve {reserve:.0}% · critical {critical:.0}% "),
        ACCENT,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if data.limits.is_empty() {
        let p = Paragraph::new(vec![
            Line::from(Span::styled(
                " No limit snapshot recorded yet.",
                Style::default().fg(WHITE),
            )),
            Line::from(""),
            Line::from(Span::styled(
                " Run a task or `hive limits --provider codex` (and `hive limits --watch` for live bars).",
                Style::default().fg(MUTED),
            )),
        ])
        .wrap(Wrap { trim: true });
        frame.render_widget(p, inner);
        return;
    }
    let visible = data.limits.len().min(4);
    let mut constraints: Vec<Constraint> = (0..visible).map(|_| Constraint::Length(5)).collect();
    constraints.push(Constraint::Min(1));
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(inner);
    for (i, (label, remaining, reset)) in data.limits.iter().take(visible).enumerate() {
        if i >= chunks.len() {
            break;
        }
        let ratio = (remaining / 100.0).clamp(0.0, 1.0);
        let color = if *remaining <= critical {
            RED
        } else if *remaining < reserve {
            YELLOW
        } else {
            GREEN
        };
        let (rel, iso) = crate::ui::reset_parts(
            chrono::DateTime::parse_from_rfc3339(reset)
                .ok()
                .map(|dt| dt.timestamp()),
        );
        let card = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(3), Constraint::Length(2)])
            .split(chunks[i]);
        let gauge = Gauge::default()
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(BORDER))
                    .title(Line::from(vec![
                        Span::styled(
                            format!(" {label} "),
                            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!("· {remaining:.1}% left · resets {rel} "),
                            Style::default().fg(SOFT),
                        ),
                    ])),
            )
            .ratio(ratio)
            .gauge_style(Style::default().fg(color).bg(TRACK))
            .label(Span::styled(
                format!("{:.1}% left", remaining),
                Style::default().fg(WHITE).add_modifier(Modifier::BOLD),
            ));
        frame.render_widget(gauge, card[0]);
        let health = if *remaining <= critical {
            format!("critical · ≤{critical:.0}% threshold")
        } else if *remaining < reserve {
            format!("reserve zone · below {reserve:.0}% reserve")
        } else {
            format!("healthy · reserve {reserve:.0}% / critical {critical:.0}%")
        };
        let info = Paragraph::new(vec![
            Line::from(vec![
                Span::styled(
                    format!(
                        "  {}% used · {:.1}% remaining",
                        100.0 - remaining,
                        remaining
                    ),
                    Style::default().fg(SOFT),
                ),
                Span::styled(format!("  ·  resets {rel}"), Style::default().fg(MUTED)),
                if iso.is_empty() {
                    Span::raw("")
                } else {
                    Span::styled(format!("  ({iso})"), Style::default().fg(MUTED))
                },
            ]),
            Line::from(vec![Span::styled(
                format!("  {health}"),
                Style::default().fg(color),
            )]),
        ]);
        frame.render_widget(info, card[1]);
    }
}

fn draw_approvals(frame: &mut Frame<'_>, area: Rect, data: &TuiData) {
    let block = panel(" Approval Queue (recent decisions) ", ACCENT);
    if data.approvals.is_empty() {
        let p = Paragraph::new(vec![
            Line::from(Span::styled(
                " No approval requests recorded.",
                Style::default().fg(WHITE),
            )),
            Line::from(""),
            Line::from(Span::styled(
                " Provider commands, file changes and permission requests always appear here with their risk level.",
                Style::default().fg(MUTED),
            )),
        ])
        .wrap(Wrap { trim: true })
        .block(block);
        frame.render_widget(p, area);
        return;
    }
    let header = Row::new(vec![
        Cell::from("Summary"),
        Cell::from("Risk"),
        Cell::from("Decision"),
        Cell::from("When"),
    ])
    .style(Style::default().fg(MUTED).add_modifier(Modifier::BOLD));
    let rows: Vec<Row> = data
        .approvals
        .iter()
        .map(|(s, r, d, ts)| {
            let style = Style::default()
                .fg(status_color(d))
                .add_modifier(Modifier::BOLD);
            Row::new(vec![
                Cell::from(Span::styled(
                    s.chars().take(60).collect::<String>(),
                    Style::default().fg(WHITE),
                )),
                Cell::from(Span::styled(r.clone(), Style::default().fg(risk_color(r)))),
                Cell::from(Span::styled(d.clone(), style)),
                Cell::from(Span::styled(
                    ts.chars().take(19).collect::<String>(),
                    Style::default().fg(MUTED),
                )),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Percentage(48),
            Constraint::Length(14),
            Constraint::Length(14),
            Constraint::Length(21),
        ],
    )
    .header(header)
    .block(block);
    frame.render_widget(table, area);
}

fn draw_stats(frame: &mut Frame<'_>, area: Rect, data: &TuiData) {
    let block = panel(" Statistics by Model x Tier x Task type ", ACCENT);
    if data.stats.is_empty() {
        let p = Paragraph::new(vec![
            Line::from(Span::styled(
                " No completed turns yet.",
                Style::default().fg(WHITE),
            )),
            Line::from(""),
            Line::from(Span::styled(
                " Run a task, then check `hive stats` for savings vs always-high.",
                Style::default().fg(MUTED),
            )),
        ])
        .wrap(Wrap { trim: true })
        .block(block);
        frame.render_widget(p, area);
        return;
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(3)])
        .split(inner);
    let total_turns: i64 = data.stats.iter().map(|s| s.3).sum();
    let total_cost: f64 = data.stats.iter().map(|s| s.5).sum();
    let avg_success = if data.stats.is_empty() {
        0.0
    } else {
        data.stats.iter().map(|s| s.4).sum::<f64>() / data.stats.len() as f64
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("  turns ", Style::default().fg(MUTED)),
            Span::styled(
                total_turns.to_string(),
                Style::default().fg(WHITE).add_modifier(Modifier::BOLD),
            ),
            Span::styled("  ·  avg success ", Style::default().fg(MUTED)),
            Span::styled(
                format!("{:.0}%", avg_success * 100.0),
                Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
            ),
            Span::styled("  ·  total cost ", Style::default().fg(MUTED)),
            Span::styled(
                format!("{total_cost:.2}%"),
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
        ])),
        chunks[0],
    );
    let header = Row::new(vec![
        Cell::from("Provider"),
        Cell::from("Model"),
        Cell::from("Tier"),
        Cell::from("Turns"),
        Cell::from("Success"),
        Cell::from("Cost %"),
    ])
    .style(Style::default().fg(MUTED).add_modifier(Modifier::BOLD));
    let rows: Vec<Row> = data
        .stats
        .iter()
        .map(|(p, m, t, turns, rate, cost)| {
            let color = if *rate >= 0.9 {
                GREEN
            } else if *rate >= 0.6 {
                YELLOW
            } else {
                RED
            };
            Row::new(vec![
                Cell::from(Span::styled(p.clone(), Style::default().fg(ACCENT))),
                Cell::from(Span::styled(
                    m.chars().take(24).collect::<String>(),
                    Style::default().fg(SOFT),
                )),
                Cell::from(Span::styled(
                    t.clone(),
                    Style::default().fg(match t.as_str() {
                        "high" => RED,
                        "medium" => YELLOW,
                        _ => GREEN,
                    }),
                )),
                Cell::from(turns.to_string()),
                Cell::from(progress_bar(*rate, 10, color)),
                Cell::from(Span::styled(
                    format!("{cost:.2}"),
                    Style::default().fg(SOFT),
                )),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Percentage(18),
            Constraint::Percentage(28),
            Constraint::Length(9),
            Constraint::Length(7),
            Constraint::Length(21),
            Constraint::Length(9),
        ],
    )
    .header(header)
    .block(Block::default());
    frame.render_widget(table, chunks[1]);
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
        .draw(|f| draw_ui(f, &data, tab % TAB_COUNT, config, 0))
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
    execute!(
        stdout,
        EnterAlternateScreen,
        crossterm::cursor::Hide,
        crossterm::terminal::Clear(crossterm::terminal::ClearType::All)
    )?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    let mut tab = 0usize;
    let mut data = load_tui_data(store);
    let mut tick: u64 = 0;
    let result = (|| -> io::Result<()> {
        loop {
            terminal.draw(|f| draw_ui(f, &data, tab, config, tick))?;
            tick = tick.wrapping_add(1);
            // Refresh from SQLite roughly every 2.4s so running swarms update live.
            if tick % 20 == 0 {
                data = load_tui_data(store);
            }
            if event::poll(Duration::from_millis(120))? {
                if let Event::Key(key) = event::read()? {
                    if key.modifiers.contains(KeyModifiers::CONTROL)
                        && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
                    {
                        break;
                    }
                    match key.code {
                        KeyCode::Char('q') | KeyCode::Esc => break,
                        KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => {
                            tab = (tab + 1) % TAB_COUNT
                        }
                        KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => {
                            tab = (tab + TAB_COUNT - 1) % TAB_COUNT
                        }
                        KeyCode::Char(c @ '1'..='4') => {
                            tab = (c as usize - '1' as usize).min(TAB_COUNT - 1)
                        }
                        KeyCode::Char('r') | KeyCode::Char('R') => {
                            data = load_tui_data(store);
                            tick = 0;
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    })();
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        crossterm::cursor::Show
    )?;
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

        let limits = render_snapshot(&store, &config, 1, 110, 30);
        assert!(limits.contains("Limits"));
        assert!(limits.contains("5h"));
        assert!(limits.contains("weekly"));
        assert!(limits.contains("90.0% left"));
        assert!(limits.contains("80.0% left"));
        assert!(limits.contains("reserve"));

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
