//! HiveRoute desktop shell.
//!
//! The shell only exposes a small command bridge to the local `hive` binary: run CLI with explicit
//! arguments, pass a provider secret over stdin (never argv), and open validated HTTPS links in
//! the system browser. No shell, filesystem or arbitrary network plugin is granted to the webview;
//! the CSP is locked to self + IPC + localhost websockets.

use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn validate_args(args: &[String]) -> Result<(), String> {
    if args.len() > 32 || args.iter().any(|a| a.contains('\0') || a.len() > 8192) {
        return Err("invalid hive_cli arguments".into());
    }
    Ok(())
}

fn local_hive_candidates() -> Vec<PathBuf> {
    let suffix = std::env::consts::EXE_SUFFIX;
    let profiles: &[&str] = if cfg!(debug_assertions) {
        &["debug", "release"]
    } else {
        &["release", "debug"]
    };
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            roots.push(parent.to_path_buf());
        }
    }
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for root in roots {
        for ancestor in root.ancestors().take(8) {
            for profile in profiles {
                let candidate = ancestor
                    .join("target")
                    .join(profile)
                    .join(format!("hive{suffix}"));
                if candidate.is_file() && seen.insert(candidate.clone()) {
                    found.push(candidate);
                }
            }
        }
    }
    found
}

/// Resolve the local `hive` binary: explicit `HIVE_BIN`, then a workspace build next to the
/// desktop app/current directory (`target/debug|release/hive`), then `hive` on PATH.
fn resolve_hive_bin() -> PathBuf {
    if let Ok(explicit) = std::env::var("HIVE_BIN") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    local_hive_candidates()
        .into_iter()
        .next()
        .unwrap_or_else(|| PathBuf::from("hive"))
}

fn run_hive(args: &[String], stdin_data: Option<&str>) -> Result<String, String> {
    validate_args(args)?;
    let bin = resolve_hive_bin();
    let bin_display = bin.display().to_string();
    let mut cmd = Command::new(&bin);
    cmd.args(args);
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        format!(
            "failed to start {bin_display}: {e}. Build local hive (cargo build -p hive-cli), install it, or set HIVE_BIN."
        )
    })?;
    if let Some(data) = stdin_data {
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(data.as_bytes())
                .map_err(|e| format!("failed to pass data to hive: {e}"))?;
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("failed to wait for {bin_display}: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.is_empty() {
            Err(String::from_utf8_lossy(&output.stdout).trim().to_string())
        } else {
            Err(stderr)
        }
    }
}

fn validate_slug(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 96
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    {
        return Err(format!("invalid {label}"));
    }
    Ok(())
}

/// Run the local `hive` binary with explicit arguments (used by the UI's Tauri bridge).
/// Resolution order: `HIVE_BIN`, workspace `target/{debug,release}/hive`, then `hive` on PATH.
#[tauri::command]
fn hive_cli(args: Vec<String>) -> Result<String, String> {
    run_hive(&args, None)
}

/// Connect/enable a provider. API keys are sent to the CLI over stdin with `--key-stdin`, never
/// as command-line arguments, so they do not appear in process listings.
#[tauri::command]
fn hive_provider_connect(
    provider: String,
    mode: String,
    secret: Option<String>,
) -> Result<String, String> {
    validate_slug("provider id", &provider)?;
    validate_slug("provider mode", &mode)?;
    let mut args = vec![
        "providers".to_string(),
        "connect".to_string(),
        provider,
        "--mode".to_string(),
        mode,
        "--json".to_string(),
    ];
    let has_secret = secret.as_deref().is_some_and(|s| !s.is_empty());
    if has_secret {
        args.push("--key-stdin".to_string());
    }
    run_hive(&args, if has_secret { secret.as_deref() } else { None })
}

#[tauri::command]
fn hive_provider_disconnect(provider: String, mode: String) -> Result<String, String> {
    validate_slug("provider id", &provider)?;
    validate_slug("provider mode", &mode)?;
    let args = vec![
        "providers".to_string(),
        "disconnect".to_string(),
        provider,
        "--mode".to_string(),
        mode,
        "--json".to_string(),
    ];
    run_hive(&args, None)
}

/// Open an HTTPS link in the system browser. Only https URLs without control characters or
/// credentials are accepted; providers docs and GitHub links use this.
#[tauri::command]
fn hive_open_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://")
        || trimmed.len() > 2048
        || trimmed.chars().any(|c| {
            c.is_control() || c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`')
        })
    {
        return Err("only plain https URLs can be opened".into());
    }
    let rest = &trimmed["https://".len()..];
    let host = rest.split('/').next().unwrap_or("");
    if host.is_empty() || host.contains('@') {
        return Err("invalid URL host".into());
    }
    #[cfg(windows)]
    {
        Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", trimmed])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("failed to open browser: {e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(trimmed)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("failed to open browser: {e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(trimmed)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("failed to open browser: {e}"))?;
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            hive_cli,
            hive_provider_connect,
            hive_provider_disconnect,
            hive_open_url
        ])
        .run(tauri::generate_context!())
        .expect("error while running HiveRoute desktop");
}
