//! Lifecycle hooks (`pre_task`, `post_turn`, `on_failure`, `on_limit`, `on_switch`).

use crate::config::AppConfig;
use crate::error::CoreError;
use crate::store::Store;
use crate::verify::run_command_with_timeout;
use hive_security::mask_text;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookResult {
    pub event: String,
    pub command: String,
    pub success: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub duration_ms: u64,
    pub output: String,
}

pub fn hook_commands<'a>(config: &'a AppConfig, event: &str) -> Result<&'a [String], CoreError> {
    match event {
        "pre_task" => Ok(&config.hooks.pre_task),
        "post_turn" => Ok(&config.hooks.post_turn),
        "on_failure" => Ok(&config.hooks.on_failure),
        "on_limit" => Ok(&config.hooks.on_limit),
        "on_switch" => Ok(&config.hooks.on_switch),
        other => Err(CoreError::Invalid(format!("unknown hook event: {other}"))),
    }
}

/// Run configured hooks for an event with a hard timeout. Hook failures are recorded in the
/// audit log and returned, but never abort the main workflow.
pub fn run_hooks(
    store: &Store,
    config: &AppConfig,
    cwd: &Path,
    event: &str,
    task_id: Option<&str>,
    context: &str,
) -> Result<Vec<HookResult>, CoreError> {
    let commands = hook_commands(config, event)?;
    let timeout = Duration::from_secs(config.hooks.timeout());
    let mut out = Vec::new();
    for (idx, command) in commands.iter().enumerate() {
        let raw = run_command_with_timeout(command, cwd, timeout);
        let success = !raw.timed_out && raw.exit_code == Some(0);
        let output = format!("{}\n{}", raw.stdout, raw.stderr);
        let (masked_output, _) = mask_text(&output);
        let summary: String = masked_output.chars().take(400).collect();
        let _ = store.append_audit(
            "hook",
            task_id,
            &format!("hook.{event}"),
            if success { "ok" } else { "error" },
            &format!(
                "hook[{}] cmd={} exit={:?} timeout={} context={}",
                idx,
                mask_text(command).0,
                raw.exit_code,
                raw.timed_out,
                mask_text(context).0
            ),
        )?;
        out.push(HookResult {
            event: event.to_string(),
            command: command.clone(),
            success,
            exit_code: raw.exit_code,
            timed_out: raw.timed_out,
            duration_ms: raw.duration_ms,
            output: format!("{}\n{}", raw.stdout, summary),
        });
    }
    Ok(out)
}
