//! Verification plugins and anti-regression evaluation.
//!
//! Verifiers are pluggable: built-ins cover Cargo, npm/pnpm/yarn, pytest, Go, dotnet, linters,
//! Blender/Photoshop scripts (exception-free run) and a generic exit-code parser. The engine
//! compares post-turn results with a baseline captured before edits so projects with pre-existing
//! failures are not escalated forever.

use crate::config::VerificationConfig;
use crate::error::CoreError;
use hive_providers::process::ProcessTreeGuard;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParserKind {
    Generic,
    CargoTest,
    NpmTest,
    Pytest,
    GoTest,
    DotnetTest,
    Lint,
    BlenderScript,
    PhotoshopScript,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawOutcome {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedVerification {
    pub passed: bool,
    pub failing_tests: Vec<String>,
    pub summary: String,
}

/// Verification plugin interface.
pub trait Verifier: Send + Sync {
    fn name(&self) -> &str;
    fn command(&self) -> &str;
    fn timeout(&self) -> Duration;
    fn parse(&self, raw: &RawOutcome) -> ParsedVerification;
}

#[derive(Debug, Clone)]
pub struct CommandVerifier {
    pub name: String,
    pub command: String,
    pub timeout: Duration,
    pub parser: ParserKind,
}

impl CommandVerifier {
    pub fn new(
        name: impl Into<String>,
        command: impl Into<String>,
        timeout_secs: u64,
        parser: ParserKind,
    ) -> Self {
        Self {
            name: name.into(),
            command: command.into(),
            timeout: Duration::from_secs(timeout_secs.max(1)),
            parser,
        }
    }
}

impl Verifier for CommandVerifier {
    fn name(&self) -> &str {
        &self.name
    }

    fn command(&self) -> &str {
        &self.command
    }

    fn timeout(&self) -> Duration {
        self.timeout
    }

    fn parse(&self, raw: &RawOutcome) -> ParsedVerification {
        parse_output(self.parser, raw)
    }
}

pub fn parse_output(parser: ParserKind, raw: &RawOutcome) -> ParsedVerification {
    let combined = format!("{}\n{}", raw.stdout, raw.stderr);
    if raw.timed_out {
        return ParsedVerification {
            passed: false,
            failing_tests: Vec::new(),
            summary: format!("timed out after {} ms", raw.duration_ms),
        };
    }
    let exit_ok = raw.exit_code == Some(0);
    let exit = raw.exit_code.unwrap_or(-1);
    let capture = |re: &str| -> Vec<String> {
        let regex = Regex::new(re).expect("valid built-in regex");
        regex
            .captures_iter(&combined)
            .filter_map(|c| c.get(1).map(|m| m.as_str().trim().to_string()))
            .collect()
    };
    match parser {
        ParserKind::Generic => ParsedVerification {
            passed: exit_ok,
            failing_tests: Vec::new(),
            summary: if exit_ok {
                "exit code 0".into()
            } else {
                format!("exit code {exit}")
            },
        },
        ParserKind::CargoTest => {
            let mut fails = capture(r"(?m)^test\s+(\S+)\s+\.\.\.\s+FAILED\s*$");
            fails.sort();
            fails.dedup();
            let failed_summary = combined.contains("test result: FAILED");
            let passed = exit_ok && !failed_summary && fails.is_empty();
            ParsedVerification {
                passed,
                failing_tests: fails,
                summary: if passed {
                    "cargo tests passed".into()
                } else {
                    format!("cargo tests failed (exit {exit})")
                },
            }
        }
        ParserKind::Pytest => {
            let mut fails = capture(r"(?m)^FAILED\s+(\S+)");
            fails.sort();
            fails.dedup();
            let passed = exit_ok && fails.is_empty();
            ParsedVerification {
                passed,
                failing_tests: fails,
                summary: if passed {
                    "pytest passed".into()
                } else {
                    format!("pytest failed (exit {exit})")
                },
            }
        }
        ParserKind::NpmTest => {
            let mut fails = capture(r"(?m)^\s*[✕×]\s+(.+?)(?:\s+\(\d+.*)?$");
            fails.sort();
            fails.dedup();
            let passed = exit_ok && fails.is_empty();
            ParsedVerification {
                passed,
                failing_tests: fails,
                summary: if passed {
                    "npm/pnpm tests passed".into()
                } else {
                    format!("npm/pnpm tests failed (exit {exit})")
                },
            }
        }
        ParserKind::GoTest => {
            let mut fails = capture(r"(?m)^\s*---\s+FAIL:\s+(\S+)");
            fails.sort();
            fails.dedup();
            let passed = exit_ok && fails.is_empty();
            ParsedVerification {
                passed,
                failing_tests: fails,
                summary: if passed {
                    "go tests passed".into()
                } else {
                    format!("go tests failed (exit {exit})")
                },
            }
        }
        ParserKind::DotnetTest => {
            let mut fails = capture(r"(?m)^\s*Failed\s+(\S+)");
            fails.sort();
            fails.dedup();
            let passed = exit_ok && fails.is_empty();
            ParsedVerification {
                passed,
                failing_tests: fails,
                summary: if passed {
                    "dotnet tests passed".into()
                } else {
                    format!("dotnet tests failed (exit {exit})")
                },
            }
        }
        ParserKind::Lint => {
            let mut issues = capture(r"(?m)^([^:\r\n]+:\d+(?::\d+)?)(?::|\s)");
            issues.sort();
            issues.dedup();
            let passed = exit_ok;
            ParsedVerification {
                passed,
                failing_tests: issues,
                summary: if passed {
                    "lint passed".into()
                } else {
                    format!("lint failed (exit {exit})")
                },
            }
        }
        ParserKind::BlenderScript | ParserKind::PhotoshopScript => {
            let lower = combined.to_lowercase();
            let bad = combined.contains("Traceback (most recent call last)")
                || combined.contains("Error:")
                || combined.contains("Exception:")
                || combined.contains("SyntaxError")
                || combined.contains("ReferenceError")
                || (parser == ParserKind::PhotoshopScript
                    && (lower.contains("uncaught") || lower.contains("script error")));
            let passed = exit_ok && !bad;
            ParsedVerification {
                passed,
                failing_tests: if bad {
                    vec!["script_exception".into()]
                } else {
                    Vec::new()
                },
                summary: if passed {
                    "script ran without exceptions".into()
                } else {
                    format!("script reported an exception (exit {exit})")
                },
            }
        }
    }
}

/// Run a shell command with a hard timeout, draining stdout/stderr on helper threads.
pub fn run_command_with_timeout(command: &str, cwd: &Path, timeout: Duration) -> RawOutcome {
    let start = Instant::now();
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("cmd");
        c.args(["/C", command]);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    };
    cmd.current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return RawOutcome {
                exit_code: None,
                stdout: String::new(),
                stderr: format!("failed to start verifier: {e}"),
                timed_out: false,
                duration_ms: start.elapsed().as_millis() as u64,
            }
        }
    };
    let mut guard = ProcessTreeGuard::new(child.id());
    guard.assign(&child);
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let read_stream = |stream: Option<Box<dyn Read + Send>>| -> mpsc::Receiver<String> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = String::new();
            if let Some(mut s) = stream {
                let mut bytes = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    match s.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            bytes.extend_from_slice(&chunk[..n]);
                            if bytes.len() > 512 * 1024 {
                                break;
                            }
                        }
                    }
                }
                buf = String::from_utf8_lossy(&bytes).to_string();
            }
            let _ = tx.send(buf);
        });
        rx
    };
    let out_rx = read_stream(stdout.map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err_rx = read_stream(stderr.map(|s| Box::new(s) as Box<dyn Read + Send>));
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let exit_code;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                break;
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    guard.terminate();
                    let _ = child.kill();
                    let _ = child.wait();
                    exit_code = None;
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                exit_code = None;
                break;
            }
        }
    }
    let stdout = out_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    let stderr = err_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    let duration_ms = start.elapsed().as_millis() as u64;
    drop(guard);
    RawOutcome {
        exit_code,
        stdout: truncate_output(&stdout),
        stderr: truncate_output(&stderr),
        timed_out,
        duration_ms,
    }
}

fn truncate_output(s: &str) -> String {
    const MAX: usize = 32_000;
    if s.len() <= MAX {
        return s.to_string();
    }
    let mut end = MAX;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n...[output truncated]", &s[..end])
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyResult {
    pub name: String,
    pub command: String,
    pub passed: bool,
    pub status: String,
    pub failing_tests: Vec<String>,
    pub summary: String,
    pub output: String,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
}

pub fn run_verifier(verifier: &dyn Verifier, cwd: &Path) -> VerifyResult {
    let raw = run_command_with_timeout(verifier.command(), cwd, verifier.timeout());
    let parsed = verifier.parse(&raw);
    let status = if raw.timed_out {
        "timeout"
    } else if parsed.passed {
        "passed"
    } else {
        "failed"
    };
    let mut output = raw.stdout.clone();
    if !raw.stderr.trim().is_empty() {
        if !output.is_empty() {
            output.push('\n');
        }
        output.push_str(&raw.stderr);
    }
    VerifyResult {
        name: verifier.name().to_string(),
        command: verifier.command().to_string(),
        passed: parsed.passed,
        status: status.to_string(),
        failing_tests: parsed.failing_tests,
        summary: parsed.summary,
        output,
        exit_code: raw.exit_code,
        duration_ms: raw.duration_ms,
    }
}

/// Build the configured and/or auto-detected verifiers for a project.
pub fn detect_verifiers(project_root: &Path, config: &VerificationConfig) -> Vec<CommandVerifier> {
    let timeout = config.timeout_secs.max(1);
    if !config.commands.is_empty() {
        return config
            .commands
            .iter()
            .enumerate()
            .map(|(i, cmd)| {
                CommandVerifier::new(
                    format!("config:{}", i + 1),
                    cmd.clone(),
                    timeout,
                    infer_parser(cmd),
                )
            })
            .collect();
    }
    if !config.auto_detect {
        return Vec::new();
    }
    let mut out = Vec::new();
    let exists = |name: &str| project_root.join(name).is_file();
    if exists("Cargo.toml") {
        out.push(CommandVerifier::new(
            "cargo",
            "cargo test --quiet",
            timeout,
            ParserKind::CargoTest,
        ));
    }
    if exists("pnpm-lock.yaml") && exists("package.json") {
        out.push(CommandVerifier::new(
            "pnpm",
            "pnpm test",
            timeout,
            ParserKind::NpmTest,
        ));
    } else if exists("yarn.lock") && exists("package.json") {
        out.push(CommandVerifier::new(
            "yarn",
            "yarn test",
            timeout,
            ParserKind::NpmTest,
        ));
    } else if exists("package.json") {
        out.push(CommandVerifier::new(
            "npm",
            "npm test",
            timeout,
            ParserKind::NpmTest,
        ));
    }
    if exists("pyproject.toml") || exists("pytest.ini") || exists("setup.cfg") || exists("tox.ini")
    {
        out.push(CommandVerifier::new(
            "pytest",
            "pytest -q",
            timeout,
            ParserKind::Pytest,
        ));
        let ruff_configured = std::fs::read_to_string(project_root.join("pyproject.toml"))
            .map(|t| t.contains("[tool.ruff"))
            .unwrap_or(false)
            || exists("ruff.toml")
            || exists(".ruff.toml");
        if ruff_configured {
            out.push(CommandVerifier::new(
                "ruff",
                "ruff check .",
                timeout,
                ParserKind::Lint,
            ));
        }
    }
    if exists("go.mod") {
        out.push(CommandVerifier::new(
            "go",
            "go test ./...",
            timeout,
            ParserKind::GoTest,
        ));
    }
    let dotnet = std::fs::read_dir(project_root)
        .map(|entries| {
            entries.flatten().any(|e| {
                let name = e.file_name().to_string_lossy().to_ascii_lowercase();
                name.ends_with(".csproj") || name.ends_with(".sln")
            })
        })
        .unwrap_or(false);
    if dotnet {
        out.push(CommandVerifier::new(
            "dotnet",
            "dotnet test --nologo",
            timeout,
            ParserKind::DotnetTest,
        ));
    }
    let eslint = exists(".eslintrc")
        || exists(".eslintrc.js")
        || exists(".eslintrc.cjs")
        || exists(".eslintrc.json")
        || exists("eslint.config.js")
        || exists("eslint.config.mjs");
    if eslint && exists("package.json") {
        out.push(CommandVerifier::new(
            "eslint",
            "npx --no-install eslint .",
            timeout,
            ParserKind::Lint,
        ));
    }
    out
}

fn infer_parser(command: &str) -> ParserKind {
    let c = command.to_ascii_lowercase();
    if c.contains("cargo test") {
        ParserKind::CargoTest
    } else if c.contains("pytest") {
        ParserKind::Pytest
    } else if c.contains("go test") {
        ParserKind::GoTest
    } else if c.contains("dotnet test") {
        ParserKind::DotnetTest
    } else if c.contains("eslint") || c.contains("ruff") || c.contains("clippy") {
        ParserKind::Lint
    } else if c.contains("blender") || c.contains("bpy") {
        ParserKind::BlenderScript
    } else if c.contains("photoshop") || c.contains(".jsx") {
        ParserKind::PhotoshopScript
    } else if c.contains("npm test")
        || c.contains("pnpm test")
        || c.contains("yarn test")
        || c.contains("vitest")
        || c.contains("jest")
    {
        ParserKind::NpmTest
    } else {
        ParserKind::Generic
    }
}

/// Helper for Blender script verification (exception-free run).
pub fn blender_verifier(script: &Path, blender_bin: &str, timeout_secs: u64) -> CommandVerifier {
    CommandVerifier::new(
        "blender-script",
        format!("{blender_bin} --background --python {}", quote_path(script)),
        timeout_secs,
        ParserKind::BlenderScript,
    )
}

/// Helper for Photoshop JSX/UXP script verification (exception-free run via given launcher).
pub fn photoshop_verifier(script: &Path, launcher: &str, timeout_secs: u64) -> CommandVerifier {
    CommandVerifier::new(
        "photoshop-script",
        format!("{launcher} {}", quote_path(script)),
        timeout_secs,
        ParserKind::PhotoshopScript,
    )
}

fn quote_path(p: &Path) -> String {
    let s = p.to_string_lossy();
    if s.contains(' ') {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

/// Compare two screenshots byte-for-byte (baseline exact screenshot diff fallback).
pub fn compare_screenshots(expected: &Path, actual: &Path) -> Result<bool, CoreError> {
    let a = std::fs::read(expected)?;
    let b = std::fs::read(actual)?;
    Ok(a == b)
}

/// Capture a baseline run before edits.
pub fn capture_baseline(verifiers: &[CommandVerifier], project_root: &Path) -> Vec<VerifyResult> {
    verifiers
        .iter()
        .map(|v| run_verifier(v, project_root))
        .collect()
}

/// Run all verifiers now.
pub fn run_all(verifiers: &[CommandVerifier], project_root: &Path) -> Vec<VerifyResult> {
    verifiers
        .iter()
        .map(|v| run_verifier(v, project_root))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AntiRegressionReport {
    /// True when no verifier got worse relative to the baseline.
    pub passed: bool,
    pub regressions: Vec<String>,
    pub notes: Vec<String>,
}

/// Anti-regression: failure means "worse than baseline", not "red in absolute terms".
/// A failing baseline test that stays failing does not count; a newly failing test does.
pub fn evaluate_anti_regression(
    before: &[VerifyResult],
    after: &[VerifyResult],
) -> AntiRegressionReport {
    let mut regressions = Vec::new();
    let mut notes = Vec::new();
    for post in after {
        let pre = before.iter().find(|b| b.name == post.name);
        let Some(pre) = pre else {
            // No baseline for this verifier: treat a failure as a regression.
            if !post.passed {
                regressions.push(format!("{}: failed (no baseline)", post.name));
            }
            continue;
        };
        if post.passed {
            if !pre.passed {
                notes.push(format!(
                    "{}: improved from failing baseline to passing",
                    post.name
                ));
            }
            continue;
        }
        if pre.passed {
            let detail = if post.failing_tests.is_empty() {
                format!(
                    "{}: passed at baseline but failed after edits ({})",
                    post.name, post.summary
                )
            } else {
                format!(
                    "{}: new failures: {}",
                    post.name,
                    post.failing_tests.join(", ")
                )
            };
            regressions.push(detail);
            continue;
        }
        // Baseline was already failing. Only new failures count.
        if pre.failing_tests.is_empty() {
            notes.push(format!("{}: baseline was already failing without parsed test names; post-edit failure treated as pre-existing", post.name));
            continue;
        }
        if post.failing_tests.is_empty() {
            regressions.push(format!(
                "{}: baseline had parsed failures [{}] but post-edit failure is unparsed/new ({})",
                post.name,
                pre.failing_tests.join(", "),
                post.summary
            ));
            continue;
        }
        let new_failures: Vec<&String> = post
            .failing_tests
            .iter()
            .filter(|t| !pre.failing_tests.contains(t))
            .collect();
        if new_failures.is_empty() {
            notes.push(format!(
                "{}: only pre-existing failures remain ({})",
                post.name,
                post.failing_tests.join(", ")
            ));
        } else {
            regressions.push(format!(
                "{}: new failures vs baseline: {}",
                post.name,
                new_failures
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    AntiRegressionReport {
        passed: regressions.is_empty(),
        regressions,
        notes,
    }
}

/// Convenience helper for callers that only need the command list of auto-detected verifiers.
pub fn auto_detected_commands(project_root: &Path) -> Vec<PathBuf> {
    let _ = project_root;
    Vec::new()
}
