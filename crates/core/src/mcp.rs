//! MCP server registry (configured servers persisted in SQLite) and lightweight health checks.

use crate::config::{AppConfig, McpServerConfig};
use crate::error::CoreError;
use crate::store::Store;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerRecord {
    pub name: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub enabled: bool,
    pub projects: Vec<String>,
}

impl McpServerRecord {
    pub fn from_config(cfg: &McpServerConfig) -> Self {
        Self {
            name: cfg.name.clone(),
            command: cfg.command.clone(),
            args: cfg.args.clone(),
            url: cfg.url.clone(),
            enabled: cfg.enabled,
            projects: cfg.projects.clone(),
        }
    }

    /// Validate that the record has either a command or a URL, but not neither.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.name.trim().is_empty() {
            return Err(CoreError::Invalid(
                "MCP server name must not be empty".into(),
            ));
        }
        let has_command = self
            .command
            .as_deref()
            .is_some_and(|c| !c.trim().is_empty());
        let has_url = self.url.as_deref().is_some_and(|u| !u.trim().is_empty());
        if !has_command && !has_url {
            return Err(CoreError::Invalid(format!(
                "MCP server {} needs either command or url",
                self.name
            )));
        }
        if let Some(url) = &self.url {
            let lower = url.to_ascii_lowercase();
            if !(lower.starts_with("http://") || lower.starts_with("https://")) {
                return Err(CoreError::Invalid(format!(
                    "MCP server {} url must be http(s)",
                    self.name
                )));
            }
        }
        Ok(())
    }
}

pub fn upsert_mcp_server(store: &Store, server: &McpServerRecord) -> Result<(), CoreError> {
    server.validate()?;
    let conn = store.db().lock();
    conn.execute(
        "INSERT INTO mcp_servers(name, command, args_json, url, enabled, projects_json, config_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(name) DO UPDATE SET command = excluded.command, args_json = excluded.args_json,
            url = excluded.url, enabled = excluded.enabled, projects_json = excluded.projects_json,
            config_json = excluded.config_json",
        rusqlite::params![
            server.name,
            server.command,
            serde_json::to_string(&server.args)?,
            server.url,
            server.enabled as i64,
            serde_json::to_string(&server.projects)?,
            serde_json::to_string(server)?
        ],
    )?;
    Ok(())
}

pub fn list_mcp_servers(store: &Store) -> Result<Vec<McpServerRecord>, CoreError> {
    let conn = store.db().lock();
    let mut stmt = conn.prepare(
        "SELECT name, command, args_json, url, enabled, projects_json FROM mcp_servers ORDER BY name ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        let args_json: Option<String> = r.get(2)?;
        let projects_json: Option<String> = r.get(5)?;
        Ok(McpServerRecord {
            name: r.get(0)?,
            command: r.get(1)?,
            args: args_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_default(),
            url: r.get(3)?,
            enabled: r.get::<_, i64>(4)? != 0,
            projects: projects_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_default(),
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn remove_mcp_server(store: &Store, name: &str) -> Result<bool, CoreError> {
    let conn = store.db().lock();
    let n = conn.execute(
        "DELETE FROM mcp_servers WHERE name = ?1",
        rusqlite::params![name],
    )?;
    Ok(n > 0)
}

/// Synchronise `[[mcp_servers]]` from `hive.toml` into SQLite (upsert, does not delete extras).
pub fn sync_mcp_from_config(store: &Store, config: &AppConfig) -> Result<usize, CoreError> {
    let mut count = 0;
    for cfg in &config.mcp_servers {
        let rec = McpServerRecord::from_config(cfg);
        upsert_mcp_server(store, &rec)?;
        count += 1;
    }
    Ok(count)
}

/// Lightweight health check: command servers are healthy if the executable exists on PATH (or is
/// an existing path); URL servers only need a syntactically valid URL (no network call here).
pub fn check_mcp_health(server: &McpServerRecord) -> Result<bool, CoreError> {
    server.validate()?;
    if let Some(command) = &server.command {
        let cmd_path = Path::new(command);
        if cmd_path.components().count() > 1 {
            return Ok(cmd_path.is_file());
        }
        let found = std::env::var_os("PATH")
            .map(|p| {
                std::env::split_paths(&p).any(|dir| {
                    let direct = dir.join(command);
                    #[cfg(not(windows))]
                    {
                        direct.is_file()
                    }
                    #[cfg(windows)]
                    {
                        if direct.is_file() {
                            return true;
                        }
                        let exts =
                            std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT".into());
                        exts.split(';').filter(|e| !e.is_empty()).any(|ext| {
                            dir.join(format!("{command}{}", ext.to_ascii_lowercase()))
                                .is_file()
                        })
                    }
                })
            })
            .unwrap_or(false);
        return Ok(found);
    }
    Ok(server.url.is_some())
}

/// Health summary for all registered servers: `(name, healthy)`.
pub fn mcp_health_summary(servers: &[McpServerRecord]) -> Vec<(String, bool)> {
    servers
        .iter()
        .map(|s| (s.name.clone(), check_mcp_health(s).unwrap_or(false)))
        .collect()
}

/// Return only the servers enabled for a project (global entries with empty project list apply
/// everywhere; entries with a project list apply only when the project root/id matches).
pub fn servers_for_project(servers: &[McpServerRecord], project: &str) -> Vec<McpServerRecord> {
    servers
        .iter()
        .filter(|s| s.enabled)
        .filter(|s| {
            s.projects.is_empty()
                || s.projects
                    .iter()
                    .any(|p| p == project || Path::new(p) == Path::new(project))
        })
        .cloned()
        .collect()
}
