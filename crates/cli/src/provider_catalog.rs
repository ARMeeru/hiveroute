//! Provider catalog shared by the CLI and the desktop UI.
//!
//! The catalog is static metadata plus live status: whether a CLI is installed, whether an API key
//! is present in the OS credential store, and whether a local OpenAI-compatible port answers.
//! Secret values are never read into the output; only credential *key names* appear.

#![allow(dead_code)]

use hive_core::credentials::{CredentialStore, OsCredentialStore};
use hive_providers::{discovery, probe_local_endpoints};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;

pub const CATALOG_VERSION: &str = "2026-12-18";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogMode {
    pub id: String,
    pub label: String,
    pub transport: String,
    pub provider_id: String,
    pub execution: bool,
    pub connectable: bool,
    pub installed: bool,
    pub authenticated: Option<bool>,
    pub connected: bool,
    pub login_command: Option<String>,
    pub install_command: Option<String>,
    pub install_url: Option<String>,
    pub credential_key: Option<String>,
    pub base_url: Option<String>,
    pub docs_url: Option<String>,
    pub notes: Option<String>,
    pub command: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub docs_url: String,
    pub install_url: Option<String>,
    pub install_command: Option<String>,
    pub installed: bool,
    pub connected: bool,
    pub modes: Vec<CatalogMode>,
}

fn entry(id: &str, name: &str, category: &str, description: &str, docs_url: &str) -> CatalogEntry {
    CatalogEntry {
        id: id.into(),
        name: name.into(),
        category: category.into(),
        description: description.into(),
        docs_url: docs_url.into(),
        install_url: None,
        install_command: None,
        installed: false,
        connected: false,
        modes: Vec::new(),
    }
}

fn mode(id: &str, label: &str, transport: &str, provider_id: &str) -> CatalogMode {
    CatalogMode {
        id: id.into(),
        label: label.into(),
        transport: transport.into(),
        provider_id: provider_id.into(),
        execution: false,
        connectable: false,
        installed: false,
        authenticated: None,
        connected: false,
        login_command: None,
        install_command: None,
        install_url: None,
        credential_key: None,
        base_url: None,
        docs_url: None,
        notes: None,
        command: None,
    }
}

/// Static catalog definitions (no OS lookups, no process spawns).
fn static_catalog() -> Vec<CatalogEntry> {
    let mut entries = Vec::new();

    // Codex -------------------------------------------------------------------------------
    let mut codex = entry(
        "codex",
        "Codex",
        "agent",
        "OpenAI Codex CLI via official ChatGPT login or app-server",
        "https://t3.codes/docs/providers-codex",
    );
    codex.install_url = Some("https://developers.openai.com/codex/cli".into());
    let mut codex_cli = mode(
        "cli",
        "Codex CLI (ChatGPT subscription / official login)",
        "codex-cli",
        "codex",
    );
    codex_cli.execution = true;
    codex_cli.connectable = true;
    codex_cli.login_command = Some("codex login".into());
    codex_cli.install_url = codex.install_url.clone();
    codex_cli.docs_url = Some(codex.docs_url.clone());
    let mut codex_api = mode("api", "OpenAI API key", "openai-compatible", "openai-api");
    codex_api.execution = true;
    codex_api.connectable = true;
    codex_api.base_url = Some("https://api.openai.com/v1".into());
    codex_api.credential_key = Some("provider.codex.api_key".into());
    codex_api.docs_url = Some(codex.docs_url.clone());
    codex.modes = vec![codex_cli, codex_api];
    entries.push(codex);

    // Claude Code -------------------------------------------------------------------------
    let mut claude = entry(
        "claude",
        "Claude Code",
        "agent",
        "Anthropic Claude Code via official CLI login or API key",
        "https://t3.codes/docs/providers-claude",
    );
    let mut claude_cli = mode(
        "cli",
        "Claude Code (official CLI login)",
        "claude-code-cli",
        "claude-code",
    );
    claude_cli.execution = true;
    claude_cli.connectable = true;
    claude_cli.login_command = Some("claude auth login".into());
    claude_cli.docs_url = Some(claude.docs_url.clone());
    let mut claude_api = mode("api", "Anthropic API key", "anthropic-api", "anthropic");
    claude_api.execution = true;
    claude_api.connectable = true;
    claude_api.base_url = Some("https://api.anthropic.com/v1".into());
    claude_api.credential_key = Some("provider.claude.api_key".into());
    claude_api.docs_url = Some(claude.docs_url.clone());
    claude.modes = vec![claude_cli, claude_api];
    entries.push(claude);

    // OpenCode ----------------------------------------------------------------------------
    let mut opencode = entry(
        "opencode",
        "OpenCode",
        "agent",
        "OpenCode agent CLI or OpenAI-compatible inference API",
        "https://opencode.ai/docs/",
    );
    opencode.install_command = Some("npm install -g @opencode/cli".into());
    opencode.install_url = Some("https://opencode.ai/docs/".into());
    let mut opencode_cli = mode("cli", "OpenCode CLI", "opencode-cli", "opencode");
    opencode_cli.execution = true;
    opencode_cli.connectable = true;
    opencode_cli.login_command = Some("opencode auth login".into());
    opencode_cli.install_command = opencode.install_command.clone();
    opencode_cli.install_url = opencode.install_url.clone();
    opencode_cli.docs_url = Some(opencode.docs_url.clone());
    let mut opencode_api = mode(
        "api",
        "OpenCode inference API",
        "openai-compatible",
        "opencode-api",
    );
    opencode_api.execution = true;
    opencode_api.connectable = true;
    opencode_api.base_url = Some("https://opencode.ai/inference/openai/v1".into());
    opencode_api.credential_key = Some("provider.opencode.api_key".into());
    opencode_api.notes = Some("OpenCode Zen/Console OpenAI-compatible inference API".into());
    opencode_api.docs_url = Some(opencode.docs_url.clone());
    opencode.modes = vec![opencode_cli, opencode_api];
    entries.push(opencode);

    // Google Antigravity ------------------------------------------------------------------
    let mut antigravity = entry(
        "antigravity",
        "Google Antigravity",
        "agent",
        "Google Antigravity CLI or Gemini API",
        "https://antigravity.google/docs/cli/overview",
    );
    antigravity.install_url = Some("https://antigravity.google/docs/getting-started".into());
    let mut antigravity_cli = mode(
        "cli",
        "Antigravity CLI (Google login)",
        "antigravity-cli",
        "antigravity",
    );
    antigravity_cli.execution = true;
    antigravity_cli.connectable = true;
    antigravity_cli.login_command = Some("agy login".into());
    antigravity_cli.install_url = antigravity.install_url.clone();
    antigravity_cli.docs_url = Some(antigravity.docs_url.clone());
    let mut antigravity_api = mode("api", "Gemini API key", "openai-compatible", "gemini-api");
    antigravity_api.execution = true;
    antigravity_api.connectable = true;
    antigravity_api.base_url =
        Some("https://generativelanguage.googleapis.com/v1beta/openai".into());
    antigravity_api.credential_key = Some("provider.antigravity.api_key".into());
    antigravity_api.notes = Some("Gemini API via OpenAI-compatible endpoint".into());
    antigravity_api.docs_url = Some(antigravity.docs_url.clone());
    antigravity.modes = vec![antigravity_cli, antigravity_api];
    entries.push(antigravity);

    // OpenRouter --------------------------------------------------------------------------
    let mut openrouter = entry(
        "openrouter",
        "OpenRouter",
        "api",
        "OpenRouter unified model API",
        "https://openrouter.ai/docs",
    );
    let mut openrouter_api = mode(
        "api",
        "OpenRouter API key",
        "openai-compatible",
        "openrouter",
    );
    openrouter_api.execution = true;
    openrouter_api.connectable = true;
    openrouter_api.base_url = Some("https://openrouter.ai/api/v1".into());
    openrouter_api.credential_key = Some("provider.openrouter.api_key".into());
    openrouter_api.docs_url = Some(openrouter.docs_url.clone());
    openrouter.modes = vec![openrouter_api];
    entries.push(openrouter);

    // Grok Build (ACP) --------------------------------------------------------------------
    let mut grok = entry(
        "grok-build",
        "Grok Build (Cursor)",
        "agent",
        "Grok Build agent over Agent Client Protocol",
        "https://t3.codes/docs/providers-grok",
    );
    let mut grok_acp = mode("acp", "Grok Build (ACP)", "acp", "acp:grok-build");
    grok_acp.execution = true;
    grok_acp.connectable = true;
    grok_acp.login_command = Some("grok login".into());
    grok_acp.command = Some(vec!["grok".into(), "agent".into(), "stdio".into()]);
    grok_acp.notes =
        Some("Generic ACP provider; model catalog comes from the agent or HIVE_ACP_MODELS".into());
    grok_acp.docs_url = Some(grok.docs_url.clone());
    grok.modes = vec![grok_acp];
    entries.push(grok);

    // Kiro --------------------------------------------------------------------------------
    let mut kiro = entry(
        "kiro",
        "Kiro",
        "agent",
        "Kiro CLI agent (guided setup)",
        "https://kiro.dev/docs/cli/",
    );
    kiro.install_command = Some("curl -fsSL https://cli.kiro.dev/install | bash".into());
    let mut kiro_cli = mode("cli", "Kiro CLI (guided)", "cli", "kiro");
    kiro_cli.login_command = Some("kiro-cli login".into());
    kiro_cli.install_command = kiro.install_command.clone();
    kiro_cli.docs_url = Some(kiro.docs_url.clone());
    kiro_cli.notes = Some("Guided provider: configure it in hive.toml".into());
    kiro.modes = vec![kiro_cli];
    entries.push(kiro);

    // Pi ----------------------------------------------------------------------------------
    let mut pi = entry(
        "pi",
        "Pi",
        "agent",
        "Pi coding agent (guided setup)",
        "https://pi.dev/",
    );
    pi.install_command =
        Some("npm install -g --ignore-scripts @earendil-works/pi-coding-agent".into());
    let mut pi_cli = mode("cli", "Pi CLI (guided)", "cli", "pi");
    pi_cli.login_command = Some("pi (then /login)".into());
    pi_cli.install_command = pi.install_command.clone();
    pi_cli.docs_url = Some(pi.docs_url.clone());
    pi.modes = vec![pi_cli];
    entries.push(pi);

    // Muse Code ---------------------------------------------------------------------------
    let mut muse = entry(
        "muse",
        "Muse Code",
        "agent",
        "Muse Code agent (guided setup)",
        "https://dev.meta.ai/docs/muse-code",
    );
    let mut muse_cli = mode("cli", "Muse Code CLI (guided)", "cli", "muse");
    muse_cli.login_command = Some("muse login".into());
    muse_cli.docs_url = Some(muse.docs_url.clone());
    muse.modes = vec![muse_cli];
    entries.push(muse);

    // fx ----------------------------------------------------------------------------------
    let mut fx = entry(
        "fx",
        "fx",
        "agent",
        "fx coding agent (guided setup)",
        "https://fx.sh/",
    );
    fx.install_command = Some("curl -fsSL https://fx.sh/setup.sh | bash".into());
    let mut fx_cli = mode("cli", "fx CLI (guided)", "cli", "fx");
    fx_cli.login_command = Some("fx login".into());
    fx_cli.install_command = fx.install_command.clone();
    fx_cli.docs_url = Some(fx.docs_url.clone());
    fx.modes = vec![fx_cli];
    entries.push(fx);

    // ACP registry ------------------------------------------------------------------------
    let mut acp_registry = entry(
        "acp-registry",
        "ACP Registry (GitHub Copilot, Devin, Cline, Amp, Factory Droid and more)",
        "acp",
        "Agent Client Protocol registry of coding agents",
        "https://agentclientprotocol.com/get-started/registry",
    );
    let mut acp_mode = mode("acp", "ACP Registry (guided)", "acp", "acp-registry");
    acp_mode.docs_url = Some(acp_registry.docs_url.clone());
    acp_mode.notes = Some("Configure [providers.acp] in hive.toml".into());
    acp_registry.modes = vec![acp_mode];
    entries.push(acp_registry);

    // Local OpenAI-compatible servers -----------------------------------------------------
    for (id, name, port, docs) in [
        ("ollama", "Ollama", 11434u16, "https://ollama.com"),
        ("lm-studio", "LM Studio", 1234u16, "https://lmstudio.ai"),
        (
            "llama-cpp",
            "llama.cpp",
            8080u16,
            "https://github.com/ggml-org/llama.cpp",
        ),
    ] {
        let mut local = entry(
            id,
            name,
            "local",
            &format!("Local {name} OpenAI-compatible server"),
            docs,
        );
        let mut local_mode = mode(
            "local",
            &format!("{name} (local server)"),
            "openai-compatible",
            &format!("local:{id}"),
        );
        local_mode.execution = true;
        local_mode.base_url = Some(format!("http://127.0.0.1:{port}/v1"));
        local_mode.docs_url = Some(local.docs_url.clone());
        local_mode.notes = Some(format!(
            "Auto-discovered on 127.0.0.1:{port}; start the server to enable it"
        ));
        local.modes = vec![local_mode];
        entries.push(local);
    }

    entries
}

fn credential_present(key: &str) -> bool {
    OsCredentialStore::new()
        .get(key)
        .map(|value| value.is_some_and(|v| !v.trim().is_empty()))
        .unwrap_or(false)
}

fn detect_binary(env_override: Option<&str>, default: &str) -> bool {
    let command = env_override
        .and_then(std::env::var_os)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(default));
    discovery::detect_command(&command).installed
}

fn binary_spec(provider_id: &str) -> Option<(Option<&'static str>, &'static str)> {
    match provider_id {
        "codex" => Some((Some("HIVE_CODEX_BIN"), "codex")),
        "claude-code" => Some((Some("HIVE_CLAUDE_BIN"), "claude")),
        "opencode" => Some((Some("HIVE_OPENCODE_BIN"), "opencode")),
        "antigravity" => Some((Some("HIVE_ANTIGRAVITY_BIN"), "agy")),
        "acp:grok-build" => Some((None, "grok")),
        "kiro" => Some((None, "kiro-cli")),
        "pi" => Some((None, "pi")),
        "muse" => Some((None, "muse")),
        "fx" => Some((None, "fx")),
        _ => None,
    }
}

fn refresh_mode(mode: &mut CatalogMode, local_ports: &[(String, u16, bool)]) {
    if let Some(key) = mode.credential_key.clone() {
        let has_key = credential_present(&key);
        mode.installed = true;
        mode.authenticated = Some(has_key);
        mode.connected = has_key;
        return;
    }
    if let Some(name) = mode.provider_id.strip_prefix("local:") {
        let open = local_ports
            .iter()
            .find(|(probe, _, _)| probe == name)
            .map(|(_, _, open)| *open)
            .unwrap_or(false);
        mode.installed = open;
        mode.connected = open;
        return;
    }
    if mode.provider_id == "acp-registry" {
        mode.installed = true;
        mode.connected = false;
        return;
    }
    if let Some((env, default)) = binary_spec(&mode.provider_id) {
        let installed = detect_binary(env, default);
        mode.installed = installed;
        mode.authenticated = None;
        mode.connected = installed && mode.connectable;
    }
}

pub fn catalog() -> Vec<CatalogEntry> {
    let mut entries = static_catalog();
    let local_ports = probe_local_endpoints(Duration::from_millis(50));
    for catalog_entry in &mut entries {
        for mode in &mut catalog_entry.modes {
            refresh_mode(mode, &local_ports);
        }
        catalog_entry.installed = catalog_entry.modes.iter().any(|m| m.installed);
        catalog_entry.connected = catalog_entry.modes.iter().any(|m| m.connected);
    }
    entries
}

pub fn catalog_json() -> Vec<Value> {
    catalog()
        .into_iter()
        .filter_map(|entry| serde_json::to_value(entry).ok())
        .collect()
}

pub fn find(id: &str) -> Option<CatalogEntry> {
    catalog().into_iter().find(|entry| entry.id == id)
}

pub fn credential_key(provider_id: &str, mode_id: &str) -> Option<String> {
    static_catalog()
        .into_iter()
        .find(|entry| entry.id == provider_id)
        .and_then(|entry| entry.modes.into_iter().find(|mode| mode.id == mode_id))
        .and_then(|mode| mode.credential_key)
}

pub fn api_provider_spec(
    provider_id: &str,
    mode_id: &str,
) -> Option<(String, String, String, String)> {
    let entry = static_catalog()
        .into_iter()
        .find(|entry| entry.id == provider_id)?;
    let mode = entry.modes.into_iter().find(|mode| mode.id == mode_id)?;
    let transport = match mode.transport.as_str() {
        "openai-compatible" | "anthropic-api" => mode.transport.clone(),
        _ => return None,
    };
    Some((
        mode.provider_id,
        transport,
        mode.base_url?,
        mode.credential_key?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn static_entry(id: &str) -> CatalogEntry {
        static_catalog()
            .into_iter()
            .find(|entry| entry.id == id)
            .unwrap_or_else(|| panic!("missing catalog entry {id}"))
    }

    #[test]
    fn required_entries_and_modes_are_present() {
        let entries = static_catalog();
        for id in [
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
                entries.iter().any(|entry| entry.id == id),
                "missing entry {id}"
            );
        }
        assert_eq!(
            static_entry("codex")
                .modes
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            vec!["cli", "api"]
        );
        assert_eq!(static_entry("grok-build").modes[0].id, "acp");
        assert_eq!(static_entry("ollama").modes[0].id, "local");
        assert_eq!(static_entry("openrouter").category, "api");
        assert_eq!(static_entry("ollama").category, "local");
    }

    #[test]
    fn every_entry_and_mode_has_labels_and_docs() {
        for entry in static_catalog() {
            assert!(!entry.id.is_empty());
            assert!(!entry.name.is_empty());
            assert!(!entry.description.is_empty());
            assert!(!entry.docs_url.is_empty(), "entry {} lacks docs", entry.id);
            assert!(!entry.modes.is_empty(), "entry {} has no modes", entry.id);
            for mode in &entry.modes {
                assert!(!mode.id.is_empty());
                assert!(!mode.label.is_empty(), "{} mode label", entry.id);
                assert!(!mode.transport.is_empty());
                assert!(!mode.provider_id.is_empty());
                assert!(
                    mode.docs_url.is_some(),
                    "{}:{} lacks docs url",
                    entry.id,
                    mode.id
                );
            }
        }
    }

    #[test]
    fn api_specs_and_credential_keys_are_stable() {
        assert_eq!(
            credential_key("opencode", "api").as_deref(),
            Some("provider.opencode.api_key")
        );
        assert_eq!(
            credential_key("claude", "api").as_deref(),
            Some("provider.claude.api_key")
        );
        assert_eq!(
            credential_key("antigravity", "api").as_deref(),
            Some("provider.antigravity.api_key")
        );
        assert_eq!(credential_key("codex", "cli"), None);

        assert_eq!(
            api_provider_spec("opencode", "api"),
            Some((
                "opencode-api".into(),
                "openai-compatible".into(),
                "https://opencode.ai/inference/openai/v1".into(),
                "provider.opencode.api_key".into()
            ))
        );
        assert_eq!(
            api_provider_spec("claude", "api"),
            Some((
                "anthropic".into(),
                "anthropic-api".into(),
                "https://api.anthropic.com/v1".into(),
                "provider.claude.api_key".into()
            ))
        );
        assert_eq!(
            api_provider_spec("antigravity", "api"),
            Some((
                "gemini-api".into(),
                "openai-compatible".into(),
                "https://generativelanguage.googleapis.com/v1beta/openai".into(),
                "provider.antigravity.api_key".into()
            ))
        );
        assert_eq!(
            api_provider_spec("openrouter", "api").map(|spec| spec.0),
            Some("openrouter".into())
        );
        assert_eq!(api_provider_spec("codex", "cli"), None);
        assert_eq!(api_provider_spec("nope", "api"), None);
    }

    #[test]
    fn execution_flags_match_provider_nature() {
        let codex = static_entry("codex");
        assert!(codex.modes[0].execution && codex.modes[0].connectable);
        let kiro = static_entry("kiro");
        assert!(!kiro.modes[0].execution && !kiro.modes[0].connectable);
        let local = static_entry("ollama");
        assert!(local.modes[0].execution);
        assert!(!local.modes[0].connectable);
        let grok = static_entry("grok-build");
        assert!(grok.modes[0].execution && grok.modes[0].connectable);
        assert_eq!(
            grok.modes[0].command.as_deref(),
            Some(["grok".to_string(), "agent".into(), "stdio".into()].as_slice())
        );
    }

    #[test]
    fn catalog_json_serializes_camel_case() {
        let json = catalog_json();
        assert!(!json.is_empty());
        let codex = json
            .iter()
            .find(|value| value.get("id").and_then(Value::as_str) == Some("codex"))
            .expect("codex in json");
        assert!(codex.get("docsUrl").is_some());
        assert!(codex.get("provider_id").is_none());
        let modes = codex.get("modes").and_then(Value::as_array).unwrap();
        let cli = modes
            .iter()
            .find(|mode| mode.get("id").and_then(Value::as_str) == Some("cli"))
            .unwrap();
        assert_eq!(cli.get("providerId").and_then(Value::as_str), Some("codex"));
        assert_eq!(
            cli.get("loginCommand").and_then(Value::as_str),
            Some("codex login")
        );
        assert!(cli.get("credentialKey").map(Value::is_null).unwrap_or(true));
        let api = modes
            .iter()
            .find(|mode| mode.get("id").and_then(Value::as_str) == Some("api"))
            .unwrap();
        assert_eq!(
            api.get("credentialKey").and_then(Value::as_str),
            Some("provider.codex.api_key")
        );
        assert_eq!(
            api.get("baseUrl").and_then(Value::as_str),
            Some("https://api.openai.com/v1")
        );
    }
}
