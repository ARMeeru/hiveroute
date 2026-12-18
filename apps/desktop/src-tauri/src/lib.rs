//! HiveRoute desktop shell.
//!
//! The shell only exposes one narrow command (`hive_cli`) that runs the local `hive` binary with
//! explicit arguments and returns its stdout. No shell, filesystem or arbitrary network plugin is
//! granted to the webview; the CSP is locked to self + IPC + localhost websockets.

use std::process::Command;

/// Run the local `hive` binary with explicit arguments (used by the UI's Tauri bridge).
/// The binary path can be overridden with the `HIVE_BIN` environment variable.
#[tauri::command]
fn hive_cli(args: Vec<String>) -> Result<String, String> {
    if args.len() > 32 || args.iter().any(|a| a.contains('\0') || a.len() > 8192) {
        return Err("invalid hive_cli arguments".into());
    }
    let bin = std::env::var("HIVE_BIN").unwrap_or_else(|_| "hive".to_string());
    let output = Command::new(&bin)
        .args(&args)
        .output()
        .map_err(|e| format!("failed to start {bin}: {e}. Install the hive CLI or set HIVE_BIN."))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![hive_cli])
        .run(tauri::generate_context!())
        .expect("error while running HiveRoute desktop");
}
