//! Terminal styling, components and lightweight animations for the `hive` CLI.
//!
//! Design goals:
//! - pretty on an interactive terminal (256-colour palette, rounded panels, Unicode bars);
//! - clean and deterministic when piped or in tests (`NO_COLOR`, `HIVE_PLAIN=1`, non-TTY);
//! - zero extra dependencies: only ANSI escape sequences and threads.
//!
//! JSON output paths never call into this module.

use crate::i18n;
use std::io::{self, IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const C_ACCENT: &str = "81"; // bright cyan
pub const C_GREEN: &str = "78";
pub const C_YELLOW: &str = "220";
pub const C_RED: &str = "203";
pub const C_DIM: &str = "244";
pub const C_SOFT: &str = "250";
pub const C_WHITE: &str = "255";

pub fn color_enabled() -> bool {
    if std::env::var_os("NO_COLOR").is_some() {
        return false;
    }
    if std::env::var("HIVE_PLAIN").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")) {
        return false;
    }
    if std::env::var("TERM").is_ok_and(|v| v == "dumb") {
        return false;
    }
    if std::env::var("HIVE_FORCE_COLOR").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")) {
        return true;
    }
    io::stdout().is_terminal()
}

pub fn anim_enabled() -> bool {
    color_enabled() && io::stderr().is_terminal() && std::env::var_os("CI").is_none()
}

/// Pause background spinners while an interactive prompt owns stderr.
static ANIMATION_PAUSED: AtomicBool = AtomicBool::new(false);

pub fn pause_animation() {
    ANIMATION_PAUSED.store(true, Ordering::SeqCst);
}

pub fn resume_animation() {
    ANIMATION_PAUSED.store(false, Ordering::SeqCst);
}

pub fn wrap(code: &str, text: &str) -> String {
    if color_enabled() && !text.is_empty() {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

pub fn bold(text: impl AsRef<str>) -> String {
    wrap("1", text.as_ref())
}

pub fn muted(text: impl AsRef<str>) -> String {
    wrap(&format!("38;5;{C_DIM}"), text.as_ref())
}

pub fn soft(text: impl AsRef<str>) -> String {
    wrap(&format!("38;5;{C_SOFT}"), text.as_ref())
}

pub fn accent(text: impl AsRef<str>) -> String {
    wrap(&format!("1;38;5;{C_ACCENT}"), text.as_ref())
}

pub fn green(text: impl AsRef<str>) -> String {
    wrap(&format!("1;38;5;{C_GREEN}"), text.as_ref())
}

pub fn yellow(text: impl AsRef<str>) -> String {
    wrap(&format!("1;38;5;{C_YELLOW}"), text.as_ref())
}

pub fn red(text: impl AsRef<str>) -> String {
    wrap(&format!("1;38;5;{C_RED}"), text.as_ref())
}

pub fn white(text: impl AsRef<str>) -> String {
    wrap(&format!("1;38;5;{C_WHITE}"), text.as_ref())
}

/// Coloured `[label]` badge; plain brackets when colour is disabled.
pub fn badge(label: &str, color: &str) -> String {
    if color_enabled() {
        format!("\x1b[1;38;5;{color}m[{label}]\x1b[0m")
    } else {
        format!("[{label}]")
    }
}

pub fn ok_badge() -> String {
    badge(i18n::t("OK", "ОК"), C_GREEN)
}

pub fn warn_badge() -> String {
    badge(i18n::t("WARN", "ВНИМ"), C_YELLOW)
}

pub fn fail_badge() -> String {
    badge(i18n::t("FAIL", "ОШИБКА"), C_RED)
}

/// Remove ANSI SGR sequences (used for width calculations and tests).
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Visible length in characters (good enough for the glyphs used by this CLI).
pub fn vis_len(text: &str) -> usize {
    strip_ansi(text).chars().count()
}

pub fn truncate(text: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if vis_len(text) <= max {
        return text.to_string();
    }
    let mut out = String::new();
    let mut count = 0usize;
    let mut saw_ansi = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            saw_ansi = true;
            out.push(c);
            out.push(chars.next().unwrap_or('['));
            for next in chars.by_ref() {
                out.push(next);
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        if count + 1 >= max {
            out.push('…');
            if saw_ansi {
                out.push_str("\x1b[0m");
            }
            break;
        }
        out.push(c);
        count += 1;
    }
    out
}

/// Pad (or truncate) plain text to a visible width without counting ANSI sequences.
pub fn pad(text: &str, width: usize, right_align: bool) -> String {
    let clipped = truncate(text, width);
    let len = vis_len(&clipped);
    let fill = " ".repeat(width.saturating_sub(len));
    if right_align {
        format!("{fill}{clipped}")
    } else {
        format!("{clipped}{fill}")
    }
}

pub fn terminal_width() -> usize {
    if let Ok((w, _)) = crossterm::terminal::size() {
        if w > 0 {
            return w as usize;
        }
    }
    if let Ok(cols) = std::env::var("COLUMNS") {
        if let Ok(n) = cols.parse::<usize>() {
            if n > 0 {
                return n;
            }
        }
    }
    100
}

fn bar_glyphs() -> (&'static str, &'static str) {
    if color_enabled() {
        ("█", "░")
    } else {
        ("#", "-")
    }
}

/// Print the HiveRoute header used by human-facing commands.
pub fn print_header(title: &str, subtitle: &str) {
    println!();
    let mark = if color_enabled() { "⬡" } else { "*" };
    println!(
        "  {} {}  {}  {}",
        accent(mark),
        bold(accent("HiveRoute")),
        muted("›"),
        bold(white(title))
    );
    if !subtitle.is_empty() {
        println!("  {}", muted(subtitle));
    }
    println!();
}

/// Rounded panel with a title and pre-coloured lines.
pub fn panel(title: &str, lines: &[String]) -> Vec<String> {
    let max_term = terminal_width().saturating_sub(2).max(40);
    let title_len = vis_len(title);
    let wanted = lines
        .iter()
        .map(|l| vis_len(l))
        .max()
        .unwrap_or(0)
        .max(title_len + 2)
        .max(28);
    let inner = wanted.min(max_term.saturating_sub(4)).max(30);
    let outer = inner + 4;
    let (tl, tr, bl, br, h, v) = if color_enabled() {
        ("╭", "╮", "╰", "╯", "─", "│")
    } else {
        ("+", "+", "+", "+", "-", "|")
    };
    let mut out = Vec::new();
    let fill = outer.saturating_sub(5 + title_len);
    out.push(format!(
        "{tl}{h} {} {}{tr}",
        bold(accent(title)),
        muted(h.repeat(fill))
    ));
    for line in lines {
        let clipped = truncate(line, inner);
        let pad = inner.saturating_sub(vis_len(&clipped));
        out.push(format!("{v} {clipped}{} {v}", " ".repeat(pad)));
    }
    out.push(format!("{bl}{}{br}", h.repeat(outer.saturating_sub(2))));
    out
}

pub fn print_panel(title: &str, lines: &[String]) {
    for line in panel(title, lines) {
        println!("{line}");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarKind {
    /// Higher is better (limits remaining, success rate).
    Remaining,
    /// Neutral usage/cost bar.
    Cost,
    /// Accent/progress bar.
    Accent,
}

fn bar_color(kind: BarKind, ratio: f64) -> &'static str {
    match kind {
        BarKind::Remaining => {
            if ratio <= 0.10 {
                C_RED
            } else if ratio <= 0.30 {
                C_YELLOW
            } else {
                C_GREEN
            }
        }
        BarKind::Cost => {
            if ratio >= 0.8 {
                C_RED
            } else if ratio >= 0.5 {
                C_YELLOW
            } else {
                C_ACCENT
            }
        }
        BarKind::Accent => C_ACCENT,
    }
}

/// Horizontal progress bar. Width is the number of bar cells.
pub fn bar(ratio: f64, width: usize, kind: BarKind) -> String {
    let ratio = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let width = width.max(4);
    let filled = (ratio * width as f64).round() as usize;
    let filled = filled.min(width);
    let (full, empty) = bar_glyphs();
    let color = bar_color(kind, ratio);
    let f = full.repeat(filled);
    let e = empty.repeat(width - filled);
    if color_enabled() {
        format!(
            "{}{}",
            wrap(&format!("38;5;{color}"), &f),
            wrap("38;5;240", &e)
        )
    } else {
        format!("{f}{e}")
    }
}

pub fn format_duration_secs(secs: i64) -> String {
    if secs <= 0 {
        return i18n::t("due now", "срок наступил").into();
    }
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3_600;
    let m = (secs % 3_600) / 60;
    let s = secs % 60;
    if i18n::is_ru() {
        if d > 0 {
            format!("{d}д {h}ч")
        } else if h > 0 {
            format!("{h}ч {m:02}м")
        } else if m > 0 {
            format!("{m}м {s:02}с")
        } else {
            format!("{s}с")
        }
    } else if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}

/// Relative reset time and the absolute timestamp.
pub fn reset_parts(ts: Option<i64>) -> (String, String) {
    let Some(ts) = ts else {
        return (
            i18n::t("reset unknown", "сброс неизвестен").into(),
            String::new(),
        );
    };
    let now = chrono::Utc::now().timestamp();
    let rel = if ts <= now {
        i18n::t("due now", "срок наступил").to_string()
    } else if i18n::is_ru() {
        format!("через {}", format_duration_secs(ts - now))
    } else {
        format!("in {}", format_duration_secs(ts - now))
    };
    let iso = chrono::DateTime::from_timestamp(ts, 0)
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_else(|| ts.to_string());
    (rel, iso)
}

pub fn window_label(window_mins: Option<u32>) -> String {
    match window_mins {
        Some(300) => i18n::t("5-hour window (300 min)", "5-часовое окно (300 мин)").to_string(),
        Some(10_080) => {
            i18n::t("weekly window (10080 min)", "недельное окно (10080 мин)").to_string()
        }
        Some(m) => {
            if i18n::is_ru() {
                format!("окно {m} мин")
            } else {
                format!("window {m} min")
            }
        }
        None => i18n::t(
            "window (duration unknown)",
            "окно (длительность неизвестна)",
        )
        .to_string(),
    }
}

pub fn health_text(
    remaining_pct: f64,
    reserve_pct: f64,
    critical_pct: f64,
) -> (String, &'static str) {
    if remaining_pct <= critical_pct {
        (
            if i18n::is_ru() {
                format!("критично · ниже порога {:.0}%", critical_pct)
            } else {
                format!("critical · below {:.0}% threshold", critical_pct)
            },
            C_RED,
        )
    } else if remaining_pct < reserve_pct {
        (
            if i18n::is_ru() {
                format!("резервная зона · ниже резерва {:.0}%", reserve_pct)
            } else {
                format!("reserve zone · below {:.0}% reserve", reserve_pct)
            },
            C_YELLOW,
        )
    } else {
        (
            if i18n::is_ru() {
                format!(
                    "в норме · резерв {:.0}% / критично {:.0}%",
                    reserve_pct, critical_pct
                )
            } else {
                format!(
                    "healthy · reserve {:.0}% / critical {:.0}%",
                    reserve_pct, critical_pct
                )
            },
            C_GREEN,
        )
    }
}

pub fn clear_screen() {
    if color_enabled() {
        print!("\x1b[2J\x1b[H");
        let _ = io::stdout().flush();
    }
}

/// Braille spinner running on a background thread. No-op when stderr is not an interactive
/// terminal (tests, CI, pipes) or when colour/animations are disabled.
pub struct Spinner {
    stop: Option<Arc<AtomicBool>>,
    handle: Option<JoinHandle<()>>,
}

impl Spinner {
    pub fn start(label: impl Into<String>) -> Self {
        if !anim_enabled() {
            return Self {
                stop: None,
                handle: None,
            };
        }
        let label = label.into();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let handle = thread::Builder::new()
            .name("hive-spinner".into())
            .spawn(move || {
                const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
                let started = Instant::now();
                let mut idx = 0usize;
                let mut hidden = false;
                while !stop_flag.load(Ordering::Relaxed) {
                    if ANIMATION_PAUSED.load(Ordering::SeqCst) {
                        if !hidden {
                            eprint!("\r\x1b[2K");
                            let _ = io::stderr().flush();
                            hidden = true;
                        }
                        thread::sleep(Duration::from_millis(85));
                        continue;
                    }
                    hidden = false;
                    let elapsed = started.elapsed().as_secs_f32();
                    let frame = wrap(&format!("1;38;5;{C_ACCENT}"), FRAMES[idx % FRAMES.len()]);
                    let label_plain = label.clone();
                    let suffix = muted(format!("· {elapsed:.1}s"));
                    eprint!("\r\x1b[2K  {frame} {} {suffix}", bold(label_plain));
                    let _ = io::stderr().flush();
                    idx += 1;
                    thread::sleep(Duration::from_millis(85));
                }
                eprint!("\r\x1b[2K");
                let _ = io::stderr().flush();
            })
            .ok();
        Self {
            stop: Some(stop),
            handle,
        }
    }

    /// Stop the spinner and erase its line. Safe to call multiple times / via Drop.
    pub fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for Spinner {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Draw an animated waiting line for `seconds` on stderr (watch mode).
pub fn countdown(seconds: u64, label: &str) {
    if !anim_enabled() {
        thread::sleep(Duration::from_secs(seconds));
        return;
    }
    const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    let total_ticks = seconds * 5;
    for tick in 0..total_ticks {
        let remaining = seconds.saturating_sub(tick / 5);
        let frame = wrap(
            &format!("1;38;5;{C_ACCENT}"),
            FRAMES[(tick as usize) % FRAMES.len()],
        );
        eprint!(
            "\r\x1b[2K  {frame} {}  {}s",
            soft(label),
            muted(format!("{remaining:>2}"))
        );
        let _ = io::stderr().flush();
        thread::sleep(Duration::from_millis(200));
    }
    eprint!("\r\x1b[2K");
    let _ = io::stderr().flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_ansi_handles_colours_and_plain_text() {
        assert_eq!(
            strip_ansi("\x1b[1;38;5;81mhello\x1b[0m world"),
            "hello world"
        );
        assert_eq!(strip_ansi("plain"), "plain");
        assert_eq!(vis_len("\x1b[38;5;78mok\x1b[0m"), 2);
    }

    #[test]
    fn duration_formatting_is_human_readable() {
        assert_eq!(format_duration_secs(0), "due now");
        assert_eq!(format_duration_secs(42), "42s");
        assert_eq!(format_duration_secs(125), "2m 05s");
        assert_eq!(format_duration_secs(3_600 * 2 + 60 * 7), "2h 07m");
        assert_eq!(format_duration_secs(86_400 * 3 + 3_600 * 4), "3d 4h");
    }

    #[test]
    fn bars_render_fixed_width_in_plain_mode() {
        let plain = bar(0.5, 10, BarKind::Remaining);
        assert_eq!(strip_ansi(&plain).chars().count(), 10);
        let full = bar(2.0, 8, BarKind::Accent);
        assert_eq!(strip_ansi(&full).chars().count(), 8);
    }

    #[test]
    fn panels_align_with_ansi_content() {
        let lines = vec![format!("{} value", accent("label")), "plain".into()];
        let rendered = panel("Demo", &lines);
        assert!(rendered.len() == 4);
        let widths: Vec<usize> = rendered.iter().map(|l| vis_len(l)).collect();
        assert!(
            widths.windows(2).all(|w| w[0] == w[1]),
            "{widths:?}\n{rendered:#?}"
        );
    }

    #[test]
    fn panels_align_with_russian_content() {
        let lines = vec![
            format!(
                "[УСПЕХ] {:<21} {}  {}  {}",
                "точность сложности", "####", "100.0%", "цель ≥85%"
            ),
            format!(
                "[УСПЕХ] {:<21} {}  {}  {}",
                "точность глубокого анализа", "####", "100.0%", "цель ≥90%"
            ),
        ];
        let rendered = panel("Метрики", &lines);
        let widths: Vec<usize> = rendered.iter().map(|l| vis_len(l)).collect();
        assert!(
            widths.windows(2).all(|w| w[0] == w[1]),
            "{widths:?}\n{rendered:#?}"
        );
    }

    #[test]
    fn window_labels_follow_duration_not_slot_name() {
        assert!(window_label(Some(300)).contains("5-hour"));
        assert!(window_label(Some(10_080)).contains("weekly"));
        assert!(window_label(Some(42)).contains("42 min"));
        assert!(window_label(None).contains("unknown"));
    }
}
