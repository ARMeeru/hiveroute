use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Output, Stdio};
use tempfile::TempDir;

fn hive() -> Command {
    Command::new(env!("CARGO_BIN_EXE_hive"))
}

fn fake_codex_bin() -> PathBuf {
    if let Some(p) = std::env::var_os("FAKE_CODEX_BIN") {
        return PathBuf::from(p);
    }
    let name = if cfg!(windows) {
        "fake-codex-server.exe"
    } else {
        "fake-codex-server"
    };
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root");
    let target_root = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map(|p| if p.is_absolute() { p } else { root.join(p) })
        .unwrap_or_else(|| root.join("target"));
    let mut candidates = vec![target_root.join("debug").join(name)];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(debug_dir) = exe.parent().and_then(|p| p.parent()) {
            candidates.push(debug_dir.join(name));
        }
        if let Some(deps_dir) = exe.parent() {
            candidates.push(deps_dir.join(name));
        }
    }
    if let Some(found) = candidates.iter().find(|c| c.is_file()) {
        return found.clone();
    }
    let status = StdCommand::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["build", "-p", "fake-codex-server"])
        .current_dir(root)
        .status()
        .expect("build fake server");
    assert!(status.success());
    if let Some(found) = candidates.iter().find(|c| c.is_file()) {
        return found.clone();
    }
    panic!(
        "fake server binary missing; looked in: {}",
        candidates
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn write_png(path: &Path, width: u32, height: u32) {
    let mut out = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    out.extend_from_slice(&13u32.to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    out.extend_from_slice(b"IEND");
    fs::write(path, out).unwrap();
}

fn run_with_stdin(args: &[&str], envs: &[(&str, &str)], cwd: &Path, stdin_data: &str) -> Output {
    let mut cmd = StdCommand::new(env!("CARGO_BIN_EXE_hive"));
    cmd.args(args).current_dir(cwd);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn hive");
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(stdin_data.as_bytes());
    }
    child.wait_with_output().expect("wait hive")
}

fn parse_json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes)
        .unwrap_or_else(|e| panic!("invalid JSON: {e}\n{}", String::from_utf8_lossy(bytes)))
}

#[test]
fn version_help_and_usage_exit_codes() {
    hive()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "hive {}",
            env!("CARGO_PKG_VERSION")
        )));
    let out = hive().arg("--help").assert().success();
    let text = String::from_utf8_lossy(&out.get_output().stdout).to_string();
    for cmd in [
        "run",
        "doctor",
        "providers",
        "limits",
        "stats",
        "eval",
        "explain",
        "queue",
        "replay",
        "thread",
        "attach",
        "swarm",
        "config",
        "protocol",
        "completions",
        "tui",
        "mcp",
    ] {
        assert!(text.contains(cmd), "help missing {cmd}");
    }
    // With no subcommand and no TTY, `hive` prints the help (with interactive hint) instead of
    // hanging on raw keyboard input.
    let out = hive().assert().success().get_output().stdout.clone();
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Usage: hive"), "unexpected bare help: {text}");
    assert!(
        text.contains("interactive workspace"),
        "missing hint: {text}"
    );

    // Clap usage error -> exit code 2.
    hive().arg("definitely-not-a-command").assert().code(2);
    hive().args(["run"]).assert().code(2); // missing prompt
}

#[test]
fn run_fake_json_then_explain_stats_csv_replay_and_thread() {
    let dir = TempDir::new().unwrap();
    let proj = dir.path().join("proj");
    fs::create_dir_all(&proj).unwrap();
    let data = dir.path().join("data");
    let envs = [("HIVE_DATA_DIR", data.to_str().unwrap())];

    let out = hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args([
            "run",
            "--provider",
            "fake",
            "--no-verify",
            "--ci",
            "--json",
            "Fix failing parser test in CSV export",
        ])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let report = parse_json(&out);
    assert_eq!(report["ok"], true);
    assert_eq!(report["status"], "done");
    assert_eq!(report["task"]["status"], "done");
    assert!(report["finalResponse"]
        .as_str()
        .unwrap_or("")
        .contains("Fake response for:"));
    let turn_id = report["turns"][0]["turn"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let thread_id = report["thread"]["id"].as_str().unwrap().to_string();
    assert_eq!(report["turns"][0]["turn"]["provider"], "fake");
    assert!(report["turns"][0]["turn"]["routerDecisionJson"].is_string());

    // explain by turn id (JSON + text), unknown id -> exit 1.
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["explain", &turn_id, "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let decision = parse_json(&out);
    assert_eq!(decision["provider"], "fake");
    assert!(decision["trace"]["rules"]
        .as_array()
        .is_some_and(|r| !r.is_empty()));
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["explain", &turn_id])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("Router decision for turn"))
        .stdout(predicate::str::contains("candidate scores"));
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["explain", "trn_missing"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("not found"));

    // stats JSON + CSV.
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["stats", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let stats = parse_json(&out);
    assert!(stats["totalTurns"].as_u64().unwrap() >= 1);
    assert!(stats["modelStats"]
        .as_array()
        .is_some_and(|a| !a.is_empty()));
    assert!((stats["savings"]["coverageRatio"].as_f64().unwrap() - 1.0).abs() < 1e-9);
    assert!(stats["savings"]["methodology"]
        .as_str()
        .unwrap_or("")
        .contains("saved_pct"));
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["stats"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Savings vs always-high"));
    assert!(text.contains("Methodology:"));
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["stats", "--csv"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let csv = String::from_utf8_lossy(&out);
    assert!(csv.starts_with("turn_id,task_id,thread_id,provider,model"));
    assert!(csv.contains("fake,"));

    // replay.
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["replay", &thread_id])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("Replay of thread"))
        .stdout(predicate::str::contains("Fix failing parser test"));
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["replay", &thread_id, "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let replay = parse_json(&out);
    assert_eq!(replay["turns"].as_array().unwrap().len(), 1);
    assert!(!replay["events"].as_array().unwrap().is_empty());

    // thread list/show.
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["thread", "list", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let threads = parse_json(&out);
    assert_eq!(threads.as_array().unwrap().len(), 1);
    assert_eq!(threads[0]["threads"].as_array().unwrap().len(), 1);
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["thread", "show", &thread_id, "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let shown = parse_json(&out);
    assert_eq!(shown["thread"]["id"], thread_id);
    assert_eq!(shown["turns"].as_array().unwrap().len(), 1);
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["thread", "show", &thread_id])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("turn "));

    // Human-readable run output includes routing explanation.
    hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args([
            "run",
            "--provider",
            "fake",
            "--no-verify",
            "--ci",
            "Add dark theme toggle",
        ])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("routing:"))
        .stdout(predicate::str::contains("result: done"));
    let _ = envs;
}

#[test]
fn run_ci_denies_approvals_with_exit_4_and_interactive_allow_succeeds() {
    let dir = TempDir::new().unwrap();
    let proj = dir.path().join("proj");
    fs::create_dir_all(&proj).unwrap();
    let data = dir.path().join("data");

    // CI mode: non-interactive deny -> exit code 4, JSON report explains it.
    let out = hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .env("HIVE_FAKE_BEHAVIOR", "approval")
        .args([
            "run",
            "--provider",
            "fake",
            "--no-verify",
            "--ci",
            "--json",
            "Run the tests",
        ])
        .assert()
        .code(4)
        .get_output()
        .stdout
        .clone();
    let report = parse_json(&out);
    assert_eq!(report["ok"], false);
    assert_eq!(report["approvals"][0]["decision"], "deny");
    assert!(report["error"]
        .as_str()
        .unwrap_or("")
        .contains("approval declined"));

    // Interactive: pipe "y" to approve.
    let out = run_with_stdin(
        &[
            "run",
            "--provider",
            "fake",
            "--no-verify",
            "--json",
            "Run the tests",
        ],
        &[
            ("HIVE_DATA_DIR", data.to_str().unwrap()),
            ("HIVE_FAKE_BEHAVIOR", "approval"),
        ],
        &proj,
        "y\n",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report = parse_json(&out.stdout);
    assert_eq!(report["ok"], true);
    assert_eq!(report["approvals"][0]["decision"], "allow");
    assert!(report["finalResponse"]
        .as_str()
        .unwrap_or("")
        .contains("Approved and done"));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Approval requested"));
}

#[test]
fn unsupported_provider_and_missing_project_are_environment_errors_exit_3() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    hive()
        .current_dir(dir.path())
        .env("HIVE_DATA_DIR", &data)
        .args(["run", "--provider", "nonexistent", "--ci", "hello"])
        .assert()
        .code(3)
        .stderr(predicate::str::contains("not available"));
    hive()
        .current_dir(dir.path())
        .args([
            "run",
            "--provider",
            "fake",
            "-C",
            "does-not-exist",
            "--ci",
            "hello",
        ])
        .assert()
        .code(3)
        .stderr(predicate::str::contains("does not exist"));
}

#[test]
fn doctor_with_fake_codex_reports_ok_and_login_required_degrades_with_warning() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    let bin = fake_codex_bin();
    let out = hive()
        .current_dir(workspace_root())
        .env("HIVE_DATA_DIR", &data)
        .env("HIVE_CODEX_BIN", &bin)
        .env("FAKE_CODEX_SCENARIO", "happy")
        .args(["doctor", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let report = parse_json(&out);
    assert_eq!(report["status"], "ok", "doctor: {report}");
    let checks = report["checks"].as_array().unwrap();
    let names: Vec<&str> = checks.iter().filter_map(|c| c["name"].as_str()).collect();
    for expected in [
        "config",
        "database",
        "audit_chain",
        "codex_binary",
        "codex_auth",
    ] {
        assert!(
            names.contains(&expected),
            "missing check {expected}: {names:?}"
        );
    }
    assert!(checks
        .iter()
        .any(|c| c["name"] == "codex_auth" && c["status"] == "ok"));

    // Not logged in -> warning, still exit 0, clear remediation.
    let out = hive()
        .current_dir(workspace_root())
        .env("HIVE_DATA_DIR", &data)
        .env("HIVE_CODEX_BIN", &bin)
        .env("FAKE_CODEX_SCENARIO", "login_required")
        .args(["doctor", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let report = parse_json(&out);
    assert_eq!(report["status"], "degraded");
    assert!(report["warnings"].as_u64().unwrap() >= 1);
    let auth = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "codex_auth")
        .unwrap();
    assert_eq!(auth["status"], "warn");
    assert!(auth["detail"].as_str().unwrap().contains("codex login"));

    // Text output includes remediation.
    hive()
        .current_dir(workspace_root())
        .env("HIVE_DATA_DIR", &data)
        .env("HIVE_CODEX_BIN", &bin)
        .env("FAKE_CODEX_SCENARIO", "login_required")
        .arg("doctor")
        .assert()
        .code(0)
        .stdout(predicate::str::contains("WARN"))
        .stdout(predicate::str::contains("codex login"));
}

#[test]
fn limits_identify_windows_by_duration_not_slot_order() {
    let dir = TempDir::new().unwrap();
    let bin = fake_codex_bin();
    let data = dir.path().join("data");
    // Built-in fake provider.
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["limits", "--provider", "fake", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let usage = parse_json(&out);
    assert_eq!(usage["available"], true);
    let durations: Vec<u64> = usage["limits"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w["windowMins"].as_u64())
        .collect();
    assert!(durations.contains(&300) && durations.contains(&10080));

    // Fake Codex with swapped slots: primary is weekly (10080), secondary is 5h (300).
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .env("HIVE_CODEX_BIN", &bin)
        .env("FAKE_CODEX_SCENARIO", "limits_odd")
        .args(["limits", "--provider", "codex", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let usage = parse_json(&out);
    let limits = usage["limits"].as_array().unwrap();
    let weekly = limits.iter().find(|w| w["windowMins"] == 10080).unwrap();
    let five = limits.iter().find(|w| w["windowMins"] == 300).unwrap();
    assert!((weekly["usedPct"].as_f64().unwrap() - 61.0).abs() < 1e-9);
    assert!((five["usedPct"].as_f64().unwrap() - 12.0).abs() < 1e-9);

    // Text labels derive from durations even when primary/secondary are swapped.
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .env("HIVE_CODEX_BIN", &bin)
        .env("FAKE_CODEX_SCENARIO", "limits_odd")
        .args(["limits", "--provider", "codex"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&out);
    let weekly_line = text
        .lines()
        .find(|l| l.contains("weekly window (10080 min)"))
        .unwrap_or_else(|| panic!("no weekly line: {text}"));
    assert!(
        weekly_line.contains("used 61.0%"),
        "weekly line: {weekly_line}"
    );
    let five_line = text
        .lines()
        .find(|l| l.contains("5-hour window (300 min)"))
        .unwrap_or_else(|| panic!("no 5h line: {text}"));
    assert!(five_line.contains("used 12.0%"), "5h line: {five_line}");

    // Unknown method degrades cleanly.
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .env("HIVE_CODEX_BIN", &bin)
        .env("FAKE_CODEX_SCENARIO", "no_limits_method")
        .args(["limits", "--provider", "codex", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let usage = parse_json(&out);
    assert_eq!(usage["available"], false);
    assert!(usage["note"].as_str().unwrap_or("").contains("unavailable"));
}

#[test]
fn eval_json_passes_and_text_snapshot() {
    let out = hive()
        .current_dir(workspace_root())
        .args(["eval", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let report = parse_json(&out);
    assert!(report["total"].as_u64().unwrap() >= 60);
    assert_eq!(report["passed"], true);
    assert!(report["trapTotal"].as_u64().unwrap() >= 8);
    assert!(report["complexityExact"].as_f64().unwrap() >= 0.85);
    assert!(report["deepAccuracy"].as_f64().unwrap() >= 0.90);
    assert!(report["taskTypeAccuracy"].as_f64().unwrap() >= 0.85);

    let out = hive()
        .current_dir(workspace_root())
        .arg("eval")
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Rule classifier eval on"));
    assert!(text.contains("thresholds:           PASS"));
    insta::assert_snapshot!("eval_text", text);
}

#[test]
fn protocol_export_deterministic_and_completions_for_all_shells() {
    let dir = TempDir::new().unwrap();
    let out1 = dir.path().join("gen1");
    let out2 = dir.path().join("gen2");
    hive()
        .args(["protocol", "export", "--out-dir", out1.to_str().unwrap()])
        .assert()
        .code(0);
    hive()
        .args(["protocol", "export", "--out-dir", out2.to_str().unwrap()])
        .assert()
        .code(0);
    for file in ["protocol.ts", "protocol.schema.json"] {
        let a = fs::read(out1.join(file)).unwrap();
        let b = fs::read(out2.join(file)).unwrap();
        assert_eq!(a, b, "{file} export must be deterministic");
        assert!(!a.is_empty());
    }
    let ts = fs::read_to_string(out1.join("protocol.ts")).unwrap();
    assert!(ts.contains("export interface ClientHello"));
    assert!(ts.contains("export type ServerEvent"));
    assert!(ts.contains("// AUTO-GENERATED"));
    let schema = fs::read_to_string(out1.join("protocol.schema.json")).unwrap();
    assert!(schema.contains("ClientMessage"));
    hive()
        .args(["protocol", "version"])
        .assert()
        .code(0)
        .stdout("1\n");

    for shell in ["bash", "zsh", "fish", "powershell"] {
        let out = hive()
            .args(["completions", shell])
            .assert()
            .code(0)
            .get_output()
            .stdout
            .clone();
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("hive"), "{shell} completions missing hive");
        assert!(
            text.len() > 500,
            "{shell} completions suspiciously short: {}",
            text.len()
        );
    }
    hive().args(["completions", "tcsh"]).assert().code(2);
}

#[test]
fn swarm_plan_recipes_and_fake_run_status_resume() {
    let dir = TempDir::new().unwrap();
    let proj = dir.path().join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("readme.txt"), "hello").unwrap();
    let data = dir.path().join("data");

    let out = hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args(["swarm", "plan", "Add CSV export with tests", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let plan = parse_json(&out);
    assert_eq!(plan["tasks"].as_array().unwrap().len(), 5);
    assert!(plan["criticalPath"].as_array().unwrap().len() >= 3);
    assert!(plan["estLowPct"].as_f64().unwrap() < plan["estHighPct"].as_f64().unwrap());
    let out = hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args([
            "swarm",
            "plan",
            "Security audit",
            "--recipe",
            "security-audit",
            "--json",
        ])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let plan = parse_json(&out);
    assert_eq!(plan["tasks"].as_array().unwrap().len(), 5);
    let out = hive()
        .current_dir(&proj)
        .args(["swarm", "recipes"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let recipes = String::from_utf8_lossy(&out);
    for r in [
        "bugfix",
        "feature-tests",
        "security-audit",
        "refactor-module",
        "blender-script",
        "photoshop-script",
    ] {
        assert!(recipes.contains(r), "missing recipe {r}");
    }
    hive()
        .current_dir(&proj)
        .args(["swarm", "plan", "x", "--recipe", "nope"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("unknown recipe"));

    // Run with fake provider in non-git project.
    let out = hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args([
            "swarm",
            "run",
            "Add CSV export with tests",
            "--provider",
            "fake",
            "--concurrency",
            "3",
            "--no-verify",
            "--no-verify-merges",
            "--ci",
            "--json",
        ])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let report = parse_json(&out);
    assert_eq!(report["status"], "completed", "report: {report}");
    assert_eq!(report["tasks"].as_array().unwrap().len(), 5);
    assert!(report["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["status"] == "completed"));
    assert!(report["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["provider"] == "fake"));
    let run_id = report["runId"].as_str().unwrap().to_string();

    // Status (explicit + latest) via separate CLI process.
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["swarm", "status", "--code", "nope"])
        .assert()
        .code(2);
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["swarm", "status", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let status = parse_json(&out);
    assert_eq!(status["runId"], run_id);
    assert_eq!(status["status"], "completed");
    assert!(status["blackboard"]
        .as_array()
        .is_some_and(|b| !b.is_empty()));
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["swarm", "status"])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("swarm "))
        .stdout(predicate::str::contains("integration branch"));

    // Resume the completed run: exit 0 and still completed.
    let out = hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args([
            "swarm",
            "run",
            "--provider",
            "fake",
            "--no-verify",
            "--no-verify-merges",
            "--ci",
            "--json",
            "--run-id",
            &run_id,
        ])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let resumed = parse_json(&out);
    assert_eq!(resumed["status"], "completed");
    assert_eq!(resumed["tasks"].as_array().unwrap().len(), 5);

    // Stopping a completed run is an error.
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["swarm", "stop", "--run", &run_id])
        .assert()
        .code(1);
}

#[test]
fn attach_config_and_mcp_commands() {
    let dir = TempDir::new().unwrap();
    let proj = dir.path().join("proj");
    fs::create_dir_all(&proj).unwrap();
    let data = dir.path().join("data");
    let png = dir.path().join("shot.png");
    write_png(&png, 64, 48);

    // Attach JSON + dedup.
    let out = hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args(["attach", png.to_str().unwrap(), "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let att = parse_json(&out);
    assert_eq!(att["deduplicated"], false);
    assert_eq!(att["attachment"]["mimeType"], "image/png");
    assert_eq!(att["artifact"]["width"], 64);
    assert_eq!(att["artifact"]["height"], 48);
    let out = hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args(["attach", png.to_str().unwrap(), "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let att2 = parse_json(&out);
    assert_eq!(att2["deduplicated"], true);
    assert_eq!(att2["attachment"]["id"], att["attachment"]["id"]);
    let txt = dir.path().join("notes.txt");
    fs::write(&txt, "not an image").unwrap();
    hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args(["attach", txt.to_str().unwrap()])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("unsupported or invalid image"));

    // Config path/export/import validation.
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["config", "path"])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("data_dir:"));
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["config", "export"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let exported = String::from_utf8_lossy(&out);
    assert!(exported.contains("[router]"));
    assert!(exported.contains("[security]"));
    assert!(exported.contains("profile = \"workspace-write\""));
    let bad = dir.path().join("bad.toml");
    fs::write(
        &bad,
        "[router]\ncritical_limit_pct = 80.0\nlow_limit_pct = 10.0\n",
    )
    .unwrap();
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["config", "import", bad.to_str().unwrap()])
        .assert()
        .code(1)
        .stderr(
            predicate::str::contains("invalid config")
                .or(predicate::str::contains("critical_limit_pct")),
        );
    let good = dir.path().join("good.toml");
    fs::write(
        &good,
        "[router]\nmode = \"cost\"\n[ui]\ntheme = \"light\"\nlanguage = \"ru\"\n",
    )
    .unwrap();
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["config", "import", good.to_str().unwrap()])
        .assert()
        .code(0);
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["config", "export"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let exported = String::from_utf8_lossy(&out);
    assert!(exported.contains("mode = \"cost\""), "exported: {exported}");
    assert!(exported.contains("theme = \"light\""));

    // MCP: config sync + health + remove.
    let mcp_root = dir.path().join("mcp-proj");
    fs::create_dir_all(&mcp_root).unwrap();
    fs::write(mcp_root.join("hive.toml"), "[[mcp_servers]]\nname = \"git-tools\"\ncommand = \"git\"\nargs = [\"--version\"]\nenabled = true\n\n[[mcp_servers]]\nname = \"missing-tool\"\ncommand = \"definitely-not-a-real-binary-xyz\"\nenabled = true\n").unwrap();
    let out = hive()
        .current_dir(&mcp_root)
        .env("HIVE_DATA_DIR", &data)
        .args(["mcp", "list", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let mcp = parse_json(&out);
    let servers = mcp["servers"].as_array().unwrap();
    assert_eq!(servers.len(), 2);
    let health = mcp["health"].as_array().unwrap();
    assert!(health.iter().any(|h| h[0] == "git-tools" && h[1] == true));
    assert!(health
        .iter()
        .any(|h| h[0] == "missing-tool" && h[1] == false));
    // The imported config above sets `[ui] language = "ru"`; pin English for this assertion.
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["--lang", "en", "mcp", "remove", "git-tools"])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("removed MCP server"));
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["mcp", "remove", "git-tools"])
        .assert()
        .code(1);

    // Fresh data dir queue list is empty, providers lists fake + codex entries.
    let data2 = dir.path().join("data2");
    let out = hive()
        .env("HIVE_DATA_DIR", &data2)
        .args(["queue", "list", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    assert_eq!(parse_json(&out), serde_json::json!([]));
    let out = hive()
        .env("HIVE_DATA_DIR", &data2)
        .args(["queue", "run", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    assert_eq!(parse_json(&out)["executed"].as_array().unwrap().len(), 0);
    let out = hive()
        .env("HIVE_DATA_DIR", &data2)
        .args(["providers", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let providers = parse_json(&out);
    let ids: Vec<&str> = providers
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect();
    for expected in [
        "codex",
        "opencode",
        "claude-code",
        "ollama",
        "lm-studio",
        "fake",
    ] {
        assert!(
            ids.contains(&expected),
            "providers missing {expected}: {ids:?}"
        );
    }
}

#[test]
fn russian_localization_for_human_output_keeps_json_english() {
    let dir = TempDir::new().unwrap();
    let proj = dir.path().join("proj");
    fs::create_dir_all(&proj).unwrap();
    let data = dir.path().join("data");

    // Human text is Russian under --lang ru.
    hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args([
            "--lang",
            "ru",
            "run",
            "--provider",
            "fake",
            "--no-verify",
            "--ci",
            "Fix test",
        ])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("результат: готово"))
        .stdout(predicate::str::contains("маршрутизация:"));

    // JSON output stays machine-readable English even in Russian mode.
    let out = hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args([
            "--lang",
            "ru",
            "run",
            "--provider",
            "fake",
            "--no-verify",
            "--ci",
            "--json",
            "Fix test",
        ])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let report = parse_json(&out);
    assert_eq!(report["ok"], true);
    assert_eq!(report["status"], "done");
    assert!(report["finalResponse"].is_string());
    assert!(report.get("результат").is_none());

    // Limits card labels in Russian, numbers untouched.
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["--lang", "ru", "limits", "--provider", "fake"])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("осталось"))
        .stdout(predicate::str::contains("сброс"));

    // Swarm plan header/panel in Russian.
    hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args(["--lang", "ru", "swarm", "plan", "Add CSV export"])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("План роя"))
        .stdout(predicate::str::contains("критический путь"));

    // HIVE_LANG environment variable is equivalent to the flag.
    hive()
        .env("HIVE_DATA_DIR", &data)
        .env("HIVE_LANG", "ru")
        .args(["queue", "list"])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("Очередь пуста."));
}

#[test]
fn config_language_applies_unless_cli_overrides() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("hive.toml"), "[ui]\nlanguage = \"ru\"\n").unwrap();

    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["queue", "list"])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("Очередь пуста."));

    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["--lang", "en", "queue", "list"])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("Queue is empty."));
}

#[test]
fn cli_exit_code_contract_is_stable() {
    // Documented codes: 0 ok, 1 runtime/task failure, 2 usage, 3 environment, 4 policy denial.
    // 2: usage
    hive().args(["stats", "--nope"]).assert().code(2);
    // 3: environment (unsupported provider)
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    hive()
        .current_dir(dir.path())
        .env("HIVE_DATA_DIR", &data)
        .args(["run", "--provider", "bad-provider", "--ci", "x"])
        .assert()
        .code(3);
    // 1: runtime failure (explain unknown)
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["explain", "missing"])
        .assert()
        .code(1);
    // 0: successful offline task
    let proj = dir.path().join("proj");
    fs::create_dir_all(&proj).unwrap();
    hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args(["run", "--provider", "fake", "--no-verify", "--ci", "hello"])
        .assert()
        .code(0);
}

#[test]
fn ui_snapshot_reflects_real_store_without_demo_data() {
    let dir = TempDir::new().unwrap();
    let proj = dir.path().join("proj");
    fs::create_dir_all(&proj).unwrap();
    let data = dir.path().join("data");

    // Empty data dir => empty lists, not demo fixtures.
    let out = hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args(["ui", "snapshot", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let empty = parse_json(&out);
    assert_eq!(empty["projects"].as_array().unwrap().len(), 0);
    assert_eq!(empty["tasks"].as_array().unwrap().len(), 0);
    assert_eq!(empty["threads"].as_array().unwrap().len(), 0);
    assert_eq!(empty["decisions"].as_array().unwrap().len(), 0);
    assert_eq!(empty["stats"]["rows"].as_array().unwrap().len(), 0);
    assert_eq!(empty["settings"]["mode"], "balanced");
    assert!(empty["settings"]["roles"]["coder"].is_object());
    assert!(empty["doctor"]["paths"]["dataDir"].as_str().is_some());

    // After one real run the snapshot picks up project/task/turn/decision/stats.
    hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args([
            "run",
            "--provider",
            "fake",
            "--no-verify",
            "--ci",
            "Real snapshot task",
        ])
        .assert()
        .code(0);
    let out = hive()
        .current_dir(&proj)
        .env("HIVE_DATA_DIR", &data)
        .args(["ui", "snapshot", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let snap = parse_json(&out);
    assert_eq!(snap["projects"].as_array().unwrap().len(), 1);
    assert_eq!(snap["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(snap["tasks"][0]["title"], "Real snapshot task");
    assert_eq!(snap["threads"].as_array().unwrap().len(), 1);
    assert_eq!(snap["decisions"].as_array().unwrap().len(), 1);
    assert_eq!(snap["stats"]["rows"].as_array().unwrap().len(), 1);
    assert!(snap["stats"]["savings"]["methodology"].as_str().is_some());
    assert!(snap["settings"]["fallback"].as_array().unwrap().len() >= 3);
    let text = String::from_utf8_lossy(&out);
    assert!(!text.contains("Implement CSV export endpoint"));
    assert!(!text.contains("runtime-deep"));
}

#[test]
fn suggest_contract_without_network() {
    let out = hive()
        .args(["suggest", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let suggest = parse_json(&out);
    assert_eq!(
        suggest["url"],
        "https://github.com/endeprys/hiveroute/issues/new?template=feature_request.yml"
    );
    assert_eq!(suggest["opened"], false);
}

#[test]
fn providers_catalog_and_cli_connect_modes() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    let dummy = dir.path().join("opencode");
    fs::write(&dummy, b"#!/bin/sh\nexit 0\n").unwrap();

    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .env("HIVE_OPENCODE_BIN", &dummy)
        .args(["providers", "catalog", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let catalog = parse_json(&out);
    let entries = catalog.as_array().expect("catalog array");
    let ids: Vec<&str> = entries.iter().filter_map(|e| e["id"].as_str()).collect();
    for required in [
        "codex",
        "claude",
        "opencode",
        "antigravity",
        "openrouter",
        "grok-build",
        "kiro",
        "pi",
        "muse",
        "fx",
        "acp-registry",
        "ollama",
        "lm-studio",
        "llama-cpp",
    ] {
        assert!(
            ids.contains(&required),
            "catalog missing {required}: {ids:?}"
        );
    }
    assert!(
        !ids.contains(&"fake"),
        "fake is not a connectable catalog provider"
    );
    let opencode = entries.iter().find(|e| e["id"] == "opencode").unwrap();
    assert_eq!(opencode["installed"], true);
    let modes = opencode["modes"].as_array().unwrap();
    let cli = modes.iter().find(|m| m["id"] == "cli").unwrap();
    let api = modes.iter().find(|m| m["id"] == "api").unwrap();
    assert_eq!(cli["connectable"], true);
    assert_eq!(api["credentialKey"], "provider.opencode.api_key");
    assert_eq!(api["baseUrl"], "https://opencode.ai/inference/openai/v1");
    let antigravity = entries.iter().find(|e| e["id"] == "antigravity").unwrap();
    assert!(antigravity["modes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["transport"] == "antigravity-cli" && m["credentialKey"].is_null()));
    assert_eq!(
        antigravity["modes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == "api")
            .unwrap()["credentialKey"],
        "provider.antigravity.api_key"
    );
    assert!(
        entries.iter().find(|e| e["id"] == "claude").unwrap()["modes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["transport"] == "anthropic-api")
    );

    // CLI-mode connect verifies the installed binary and returns login guidance.
    let out = hive()
        .env("HIVE_OPENCODE_BIN", &dummy)
        .args([
            "providers",
            "connect",
            "opencode",
            "--mode",
            "cli",
            "--json",
        ])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let connected = parse_json(&out);
    assert_eq!(connected["provider"], "opencode");
    assert_eq!(connected["mode"], "cli");
    assert_eq!(connected["connected"], true);
    assert_eq!(connected["loginCommand"], "opencode auth login");

    // API-mode connect with empty stdin fails before touching the credential store.
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_hive"));
    cmd.args([
        "providers",
        "connect",
        "claude",
        "--mode",
        "api",
        "--key-stdin",
        "--json",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    drop(child.stdin.take());
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stderr).contains("API key is empty"));

    // Unknown provider is an environment error.
    hive()
        .args(["providers", "connect", "nope", "--mode", "cli"])
        .assert()
        .code(3);
}

#[test]
fn providers_model_toggle_json_roundtrip() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");

    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .args([
            "providers",
            "model",
            "codex",
            "test-model",
            "disable",
            "--json",
        ])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    assert_eq!(
        parse_json(&out),
        serde_json::json!({"provider": "codex", "model": "test-model", "enabled": false})
    );

    // The preference is persisted: re-enabling reads and updates the same row.
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .args([
            "providers",
            "model",
            "codex",
            "test-model",
            "enable",
            "--json",
        ])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    assert_eq!(
        parse_json(&out),
        serde_json::json!({"provider": "codex", "model": "test-model", "enabled": true})
    );

    // Empty ids are invalid CLI input (environment error), not a silent write.
    hive()
        .env("HIVE_DATA_DIR", &data)
        .args(["providers", "model", " ", "m", "disable"])
        .assert()
        .code(3);
}

#[test]
fn providers_models_json_shape_and_unknown_provider_error() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    let empty_path = dir.path().join("empty-path");
    fs::create_dir_all(&empty_path).unwrap();
    let missing_codex = dir.path().join("missing-codex");

    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .env("HIVE_CODEX_BIN", &missing_codex)
        .env("PATH", &empty_path)
        .args(["providers", "models", "--json"])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let value = parse_json(&out);
    let providers = value["providers"].as_array().expect("providers array");
    for provider in providers {
        assert!(provider["provider"].is_string());
        assert!(provider["models"].is_array());
        assert!(provider.as_object().unwrap().contains_key("error"));
    }

    // Unknown provider: same envelope with a soft error, exit 0 so the UI shows it inline.
    let out = hive()
        .env("HIVE_DATA_DIR", &data)
        .env("HIVE_CODEX_BIN", &missing_codex)
        .env("PATH", &empty_path)
        .args([
            "providers",
            "models",
            "--provider",
            "definitely-not-a-provider",
            "--json",
        ])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let value = parse_json(&out);
    assert_eq!(value["provider"], "definitely-not-a-provider");
    assert_eq!(value["models"], serde_json::json!([]));
    assert!(value["error"].as_str().is_some_and(|e| !e.is_empty()));
}

#[test]
fn fork_disables_upstream_updates() {
    let dir = TempDir::new().unwrap();
    for flag in ["--check", "--install"] {
        let out = hive()
            .env("HIVE_DATA_DIR", dir.path())
            .env("HIVE_GITHUB_API_BASE", "http://127.0.0.1:1")
            .args(["update", flag, "--json"])
            .assert()
            .code(if flag == "--install" { 1 } else { 0 })
            .get_output()
            .stdout
            .clone();
        let result = parse_json(&out);
        assert_eq!(result["error"], "Self-updates are disabled in this fork.");
        assert_eq!(result["current"], env!("CARGO_PKG_VERSION"));
        if flag == "--check" {
            assert_eq!(result["updateAvailable"], false);
            assert!(result["releaseUrl"].is_null());
        } else {
            assert_eq!(result["updated"], false);
            assert!(result["installedPath"].is_null());
        }
    }
}

#[cfg(unix)]
#[test]
fn auto_uses_only_subscription_models_and_waits_for_cli_completion() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let cli = dir.path().join("opencode");
    fs::write(
        &cli,
        r#"#!/bin/sh
case "$1" in
    --version) echo 2.6.6 ;;
    models) printf 'other/one\nplan/two\n' ;;
    run)
        if read -r unexpected; then exit 1; fi
        sleep 1.3
        echo '{"type":"text","part":{"text":"fixture completed"}}'
        ;;
    *) exit 1 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(
        dir.path().join("hive.toml"),
        r#"
[providers.subscription_models]
opencode = ["plan/two"]
[router]
event_timeout_secs = 1
turn_timeout_secs = 10
"#,
    )
    .unwrap();
    let mut cmd = hive();
    cmd.current_dir(dir.path())
        .env("HIVE_DATA_DIR", dir.path().join("data"))
        .env("HIVE_OPENCODE_BIN", cli)
        .args([
            "run",
            "--provider",
            "auto",
            "--ci",
            "--json",
            "--no-verify",
            "Reply briefly",
        ]);
    let out = cmd.output().unwrap();
    let result = parse_json(&out.stdout);
    assert_eq!(result["ok"], true, "{}", result["error"]);
    assert_eq!(result["thread"]["provider"], "opencode");
    assert_eq!(result["thread"]["model"], "plan/two");
    assert_eq!(result["finalResponse"], "fixture completed");
}
