//! `hive` — HiveRoute command line interface and TUI.

mod i18n;
mod present;
mod provider_catalog;
mod provider_models;
mod suggest;
mod tui;
mod ui;
mod ui_snapshot;
mod update;
mod workspace;

use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum};
use clap_complete::{generate, Shell as CompletionShell};
use hive_classifier::{evaluate, load_eval_set, RuleClassifier};
use hive_core::attachments::{attach_image_file, AttachOptions};
use hive_core::config::AppConfig;
use hive_core::credentials::{redact_config_secrets, CredentialStore, OsCredentialStore};
use hive_core::mcp::{list_mcp_servers, mcp_health_summary};
use hive_core::queue::{claim_due_jobs, list_queue};
use hive_core::replay::replay_thread;
use hive_core::run::{
    mode_from_str, run_task, ApprovalHandler, ApprovalPrompt, DenyAllApprovals, RunOptions,
    RunReport,
};
use hive_core::stats::build_stats_report;
use hive_core::store::Store;
use hive_core::swarm::dag::{builtin_recipe_names, estimate_plan, plan_swarm};
use hive_core::swarm::engine::{
    load_swarm_report, request_stop_swarm, run_swarm, SwarmOptions, SwarmReport,
};
use hive_core::ProviderRegistry;
use hive_providers::{
    discovery, AcpProvider, AcpProviderConfig, AnthropicConfig, AnthropicProvider,
    AntigravityConfig, AntigravityProvider, AuthState, ClaudeCodeProvider, CliAgentConfig,
    CodexProvider, CodexProviderConfig, FakeBehavior, FakeProvider, FakeScript,
    OpenAiCompatConfig as CompatProviderConfig, OpenAiCompatProvider, OpenCodeProvider, Provider,
};
use serde_json::{json, Value};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const EXIT_OK: i32 = 0;
const EXIT_FAILED: i32 = 1;
const EXIT_ENV: i32 = 3;
const EXIT_POLICY: i32 = 4;

#[derive(Debug)]
struct CliError {
    code: i32,
    message: String,
}

impl CliError {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
    fn failed(message: impl Into<String>) -> Self {
        Self::new(EXIT_FAILED, message)
    }
    fn env(message: impl Into<String>) -> Self {
        Self::new(EXIT_ENV, message)
    }
}

impl From<hive_core::CoreError> for CliError {
    fn from(e: hive_core::CoreError) -> Self {
        Self::new(EXIT_FAILED, e.to_string())
    }
}
impl From<hive_providers::ProviderError> for CliError {
    fn from(e: hive_providers::ProviderError) -> Self {
        Self::new(EXIT_FAILED, e.to_string())
    }
}
impl From<std::io::Error> for CliError {
    fn from(e: std::io::Error) -> Self {
        Self::new(EXIT_FAILED, e.to_string())
    }
}
impl From<serde_json::Error> for CliError {
    fn from(e: serde_json::Error) -> Self {
        Self::new(EXIT_FAILED, e.to_string())
    }
}
impl From<hive_classifier::ClassifierError> for CliError {
    fn from(e: hive_classifier::ClassifierError) -> Self {
        Self::new(EXIT_FAILED, e.to_string())
    }
}

type CliResult<T> = Result<T, CliError>;

#[derive(Parser, Debug)]
#[command(
    name = "hive",
    version,
    about = "HiveRoute - local-first swarm orchestrator with explainable model routing",
    long_about = None,
    after_help = "Run `hive` with no arguments to open the interactive workspace (chat, models, providers, sessions) directly in your terminal."
)]
struct Cli {
    /// Human output language: en or ru (defaults to [ui] language from hive.toml)
    #[arg(long, global = true, env = "HIVE_LANG", value_name = "LANG")]
    lang: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ShellArg {
    Bash,
    Zsh,
    Fish,
    Powershell,
}

#[derive(Args, Debug, Clone)]
struct RunArgs {
    /// Project directory (defaults to current directory)
    #[arg(short = 'C', long, value_name = "DIR")]
    dir: Option<PathBuf>,
    /// Provider: auto (default), fake (built-in deterministic) or codex
    #[arg(long, default_value = "auto")]
    provider: String,
    /// Pin a model (requires --provider)
    #[arg(long)]
    model: Option<String>,
    /// Pin effort: low, medium or high
    #[arg(long)]
    effort: Option<String>,
    /// Routing mode: cost, balanced or quality
    #[arg(long)]
    mode: Option<String>,
    /// Task budget in weekly-limit percent
    #[arg(long)]
    budget: Option<f64>,
    #[arg(long)]
    urgent: bool,
    #[arg(long)]
    role: Option<String>,
    #[arg(long, default_value_t = 0)]
    context_tokens: u64,
    #[arg(long)]
    thread: Option<String>,
    #[arg(long)]
    seed: Option<u64>,
    /// Skip post-turn verification commands
    #[arg(long)]
    no_verify: bool,
    /// Machine-readable JSON on stdout
    #[arg(long)]
    json: bool,
    /// Non-interactive CI mode: never prompt, deny approvals, strict timeouts
    #[arg(long)]
    ci: bool,
    /// Override turn timeout in seconds
    #[arg(long)]
    timeout_secs: Option<u64>,
    /// Task prompt
    #[arg(required = true, num_args = 1.., value_name = "PROMPT")]
    prompt: Vec<String>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Run a single task end-to-end through routing and a provider
    Run(RunArgs),
    /// Diagnose environment, database, Codex and configuration
    Doctor {
        #[arg(long)]
        json: bool,
    },
    /// List providers, or manage provider connections (catalog/connect/disconnect)
    Providers {
        #[command(subcommand)]
        action: Option<ProvidersAction>,
        #[arg(long, global = true)]
        json: bool,
    },
    /// Show current rate-limit windows (5h = 300 min, weekly = 10080 min)
    Limits {
        #[arg(long, default_value = "codex")]
        provider: String,
        #[arg(long, conflicts_with = "json")]
        watch: bool,
        /// Refresh interval in seconds for --watch
        #[arg(long, default_value_t = 30)]
        interval: u64,
        #[arg(long)]
        json: bool,
    },
    /// Show model success/cost statistics and savings vs always-high
    Stats {
        #[arg(long, conflicts_with = "csv")]
        json: bool,
        #[arg(long, conflicts_with = "json")]
        csv: bool,
    },
    /// Evaluate the rule classifier against the labeled fixture set
    Eval {
        #[arg(long)]
        json: bool,
    },
    /// Explain a stored router decision by turn id
    Explain {
        turn_id: String,
        #[arg(long)]
        json: bool,
    },
    /// Limit-aware deferred task queue
    Queue {
        #[command(subcommand)]
        action: QueueAction,
    },
    /// Replay a thread from stored events and turns
    Replay {
        thread_id: String,
        #[arg(long)]
        json: bool,
    },
    /// Inspect projects and threads
    Thread {
        #[command(subcommand)]
        action: ThreadAction,
    },
    /// Validate and store a screenshot/image attachment
    Attach {
        file: PathBuf,
        #[arg(short = 'C', long, value_name = "DIR")]
        dir: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Swarm orchestration (DAG planning, isolated worktrees, merge queue)
    Swarm {
        #[command(subcommand)]
        action: SwarmAction,
    },
    /// Configuration export/import (never contains secrets)
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// MCP server registry
    Mcp {
        #[command(subcommand)]
        action: McpAction,
    },
    /// Protocol schema and TypeScript bindings export
    Protocol {
        #[command(subcommand)]
        action: ProtocolAction,
    },
    /// Shell completions
    Completions {
        #[arg(value_enum)]
        shell: ShellArg,
    },
    /// Suggested feature ideas and bug reports on GitHub
    Suggest {
        /// Open the GitHub issue form in the default browser
        #[arg(long)]
        open: bool,
        #[arg(long)]
        json: bool,
    },
    /// Check GitHub Releases for a newer HiveRoute and optionally install it
    Update {
        /// Only check for an update (default when --install is omitted)
        #[arg(long)]
        check: bool,
        /// Download, verify and replace the current hive binary
        #[arg(long)]
        install: bool,
        #[arg(long)]
        json: bool,
    },
    /// Legacy swarm dashboard TUI (run `hive` with no command for the interactive workspace)
    Tui,
    /// Desktop UI support endpoints (machine-readable snapshots)
    #[command(hide = true)]
    Ui {
        #[command(subcommand)]
        action: UiAction,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ModelToggle {
    Enable,
    Disable,
}

#[derive(Subcommand, Debug)]
enum ProvidersAction {
    /// Show the full provider catalog (CLI/official-login and API modes)
    Catalog,
    /// List each provider's runtime model pool with enabled/disabled state
    Models {
        /// Limit output to one runtime provider id (e.g. codex, opencode, local:ollama)
        #[arg(long)]
        provider: Option<String>,
    },
    /// Enable or disable one provider model for routing and model pickers
    Model {
        provider: String,
        model: String,
        #[arg(value_enum)]
        action: ModelToggle,
    },
    /// Enable/verify a provider mode. API keys are read from stdin, never argv.
    Connect {
        provider: String,
        #[arg(long, default_value = "cli")]
        mode: String,
        /// Read the API key from stdin (required for non-interactive/Tauri use)
        #[arg(long)]
        key_stdin: bool,
    },
    /// Remove a stored API key for a provider mode (CLI logins are managed by the vendor CLI)
    Disconnect {
        provider: String,
        #[arg(long, default_value = "cli")]
        mode: String,
    },
}

#[derive(Subcommand, Debug)]
enum UiAction {
    /// Dump the real UI snapshot (projects, tasks, stats, decisions, settings) as JSON
    Snapshot {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
enum QueueAction {
    List {
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    Run {
        #[arg(long, default_value = "fake")]
        provider: String,
        #[arg(long)]
        json: bool,
        /// Treat this Unix timestamp as "now" (for tests/demos)
        #[arg(long)]
        now: Option<i64>,
    },
}

#[derive(Subcommand, Debug)]
enum ThreadAction {
    List {
        #[arg(long)]
        json: bool,
    },
    Show {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
enum SwarmAction {
    /// Plan a DAG and preview cost without executing anything
    Plan {
        #[arg(required = true)]
        goal: String,
        #[arg(long)]
        recipe: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Run (or resume) a swarm
    Run {
        #[arg(default_value = "")]
        goal: String,
        #[arg(long)]
        recipe: Option<String>,
        #[arg(long, default_value = "auto")]
        provider: String,
        #[arg(long)]
        concurrency: Option<usize>,
        #[arg(long)]
        no_verify: bool,
        /// Skip merge verification checks (still merges sequentially)
        #[arg(long)]
        no_verify_merges: bool,
        #[arg(long)]
        ci: bool,
        #[arg(long)]
        json: bool,
        /// Resume an existing run id
        #[arg(long)]
        run_id: Option<String>,
    },
    /// Show status of a swarm run (latest if --run omitted)
    Status {
        #[arg(long)]
        run: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Request cooperative stop of a running swarm
    Stop {
        #[arg(long)]
        run: Option<String>,
    },
    /// List built-in recipes
    Recipes,
}

#[derive(Subcommand, Debug)]
enum ConfigAction {
    /// Print configuration as TOML (or write to --out)
    Export {
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Validate and import a TOML config into the data directory
    Import { file: PathBuf },
    /// Print resolved data directory and database path
    Path,
}

#[derive(Subcommand, Debug)]
enum McpAction {
    /// Sync [[mcp_servers]] from config and list registered servers with health
    List {
        #[arg(long)]
        json: bool,
    },
    Remove {
        name: String,
    },
}

#[derive(Subcommand, Debug)]
enum ProtocolAction {
    /// Export JSON Schema and TypeScript bindings
    Export {
        #[arg(long, default_value = "apps/desktop/src/lib/generated")]
        out_dir: PathBuf,
    },
    Version,
}

struct HumanApprovalHandler;

impl ApprovalHandler for HumanApprovalHandler {
    fn decide(&mut self, prompt: &ApprovalPrompt) -> hive_providers::ApprovalDecision {
        ui::pause_animation();
        eprintln!();
        if i18n::is_ru() {
            eprintln!(
                "Запрошено подтверждение: тип={} риск={:?} политика={:?}",
                prompt.kind.as_str(),
                prompt.risk,
                prompt.policy_action
            );
        } else {
            eprintln!(
                "Approval requested: kind={} risk={:?} policy={:?}",
                prompt.kind.as_str(),
                prompt.risk,
                prompt.policy_action
            );
        }
        eprintln!("  {}", prompt.summary);
        if let Some(cmd) = &prompt.command {
            eprintln!("  {} {cmd}", i18n::t("command:", "команда:"));
        }
        eprintln!(
            "  {} {}",
            i18n::t("reason:", "причина:"),
            prompt.policy_reason
        );
        if let Some(diff) = &prompt.diff {
            if !diff.trim().is_empty() {
                eprintln!(
                    "  {}:\n{}",
                    i18n::t("diff", "изменения"),
                    diff.chars().take(2000).collect::<String>()
                );
            }
        }
        eprint!(
            "{}",
            i18n::t(
                "Allow? [y]es / [N]o / [s]ession: ",
                "Разрешить? [y] да / [N] нет / [s] сессия: "
            )
        );
        let _ = io::stderr().flush();
        let mut line = String::new();
        let decision = if io::stdin().read_line(&mut line).is_err() {
            hive_providers::ApprovalDecision::Deny
        } else {
            match line.trim().to_ascii_lowercase().as_str() {
                "y" | "yes" => hive_providers::ApprovalDecision::Allow,
                "s" | "session" => hive_providers::ApprovalDecision::AllowForSession,
                _ => hive_providers::ApprovalDecision::Deny,
            }
        };
        ui::resume_animation();
        decision
    }
}

fn current_dir() -> CliResult<PathBuf> {
    std::env::current_dir().map_err(|e| {
        CliError::failed(if i18n::is_ru() {
            format!("не удалось определить текущий каталог: {e}")
        } else {
            format!("cannot determine current directory: {e}")
        })
    })
}

fn project_dir(dir: Option<&PathBuf>) -> CliResult<PathBuf> {
    let p = match dir {
        Some(d) => d.clone(),
        None => current_dir()?,
    };
    if !p.is_dir() {
        return Err(CliError::env(if i18n::is_ru() {
            format!("каталог проекта не существует: {}", p.display())
        } else {
            format!("project directory does not exist: {}", p.display())
        }));
    }
    match std::fs::canonicalize(&p) {
        Ok(c) => Ok(c),
        Err(_) => Ok(p),
    }
}

fn load_config_for(dir: Option<&Path>) -> CliResult<AppConfig> {
    let config = AppConfig::load(dir).map_err(CliError::from)?;
    // CLI flag / HIVE_LANG win; config only fills in when neither was given.
    i18n::set_config_lang(&config.ui.language);
    Ok(config)
}

fn register_openai_compat(
    reg: &mut ProviderRegistry,
    config: &AppConfig,
    entry: &hive_core::config::OpenAiCompatConfig,
) -> CliResult<()> {
    let api_key = match &entry.credential_key {
        Some(key) if !key.trim().is_empty() => {
            OsCredentialStore::new().get(key).map_err(CliError::from)?
        }
        _ => None,
    };
    let lower = entry.base_url.to_ascii_lowercase();
    let local =
        lower.contains("127.0.0.1") || lower.contains("localhost") || lower.contains("[::1]");
    let mut pcfg = if local && !entry.paid_api {
        let mut c = CompatProviderConfig::local(
            entry.base_url.clone(),
            format!("openai-compat:{}", entry.name),
        );
        c.api_key = api_key;
        c
    } else {
        CompatProviderConfig::paid(
            entry.base_url.clone(),
            format!("openai-compat:{}", entry.name),
            api_key,
        )
    };
    pcfg.supports_tools = true;
    pcfg.request_timeout = Duration::from_secs(config.router.turn_timeout_secs.clamp(5, 120));
    if local {
        pcfg.local = true;
    }
    // Local endpoints are free even when mislabeled; paid endpoints always require opt-in.
    if local && !entry.paid_api {
        pcfg.paid_api = false;
    }
    let provider = OpenAiCompatProvider::new(pcfg);
    reg.register(Box::new(provider)).map_err(CliError::from)
}

fn register_discovered_local(reg: &mut ProviderRegistry, config: &AppConfig) -> CliResult<usize> {
    let mut count = 0;
    for (name, port, open) in hive_providers::probe_local_endpoints(Duration::from_millis(80)) {
        if !open {
            continue;
        }
        let id = format!("local:{name}");
        if reg.get(&id).is_some() {
            continue;
        }
        let mut pcfg = CompatProviderConfig::local(format!("http://127.0.0.1:{port}/v1"), id);
        pcfg.request_timeout = Duration::from_secs(config.router.turn_timeout_secs.clamp(5, 120));
        pcfg.system_prompt = Some(
            "You are a coding agent. Reply with concrete, minimal changes and explain commands you would run.".into(),
        );
        reg.register(Box::new(OpenAiCompatProvider::new(pcfg)))
            .map_err(CliError::from)?;
        count += 1;
    }
    Ok(count)
}

fn register_antigravity(reg: &mut ProviderRegistry, config: &AppConfig) -> CliResult<bool> {
    let mut cfg = AntigravityConfig::real();
    cfg.request_timeout = Duration::from_secs(config.router.turn_timeout_secs.clamp(5, 120));
    if discovery::detect_command(&cfg.command).installed && reg.get("antigravity").is_none() {
        reg.register(Box::new(AntigravityProvider::new(cfg)))
            .map_err(CliError::from)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn register_grok_acp(reg: &mut ProviderRegistry, config: &AppConfig) -> CliResult<bool> {
    if discovery::detect_command(Path::new("grok")).installed && reg.get("acp:grok-build").is_none()
    {
        let mut cfg = AcpProviderConfig::new(["grok", "agent", "stdio"]);
        cfg.request_timeout = Duration::from_secs(config.router.event_timeout_secs.clamp(5, 60));
        reg.register(Box::new(AcpProvider::new("acp:grok-build", cfg)))
            .map_err(CliError::from)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn register_api_provider(
    reg: &mut ProviderRegistry,
    config: &AppConfig,
    runtime_id: &str,
    transport: &str,
    base_url: &str,
    secret: String,
) -> CliResult<()> {
    match transport {
        "anthropic-api" => {
            let mut cfg = AnthropicConfig::new(runtime_id.to_string(), Some(secret));
            if let Ok(override_url) = std::env::var("HIVE_ANTHROPIC_BASE_URL") {
                if !override_url.trim().is_empty() {
                    cfg.base_url = override_url;
                }
            }
            cfg.request_timeout =
                Duration::from_secs(config.router.turn_timeout_secs.clamp(5, 120));
            reg.register(Box::new(AnthropicProvider::new(cfg)))
                .map_err(CliError::from)
        }
        "openai-compatible" => {
            let mut pcfg = CompatProviderConfig::paid(
                base_url.to_string(),
                runtime_id.to_string(),
                Some(secret),
            );
            pcfg.request_timeout =
                Duration::from_secs(config.router.turn_timeout_secs.clamp(5, 120));
            reg.register(Box::new(OpenAiCompatProvider::new(pcfg)))
                .map_err(CliError::from)
        }
        other => Err(CliError::env(format!(
            "unsupported API transport {other:?} for provider {runtime_id}"
        ))),
    }
}

fn register_connected_api_providers(
    reg: &mut ProviderRegistry,
    config: &AppConfig,
) -> CliResult<usize> {
    let store = OsCredentialStore::new();
    let mut count = 0usize;
    for entry in provider_catalog::catalog() {
        for mode in &entry.modes {
            if !mode.execution || !mode.connected || mode.credential_key.is_none() {
                continue;
            }
            let Some((runtime_id, transport, base_url, cred_key)) =
                provider_catalog::api_provider_spec(&entry.id, &mode.id)
            else {
                continue;
            };
            if reg.get(&runtime_id).is_some() {
                continue;
            }
            let secret = match store.get(&cred_key) {
                Ok(Some(value)) if !value.trim().is_empty() => value,
                _ => continue,
            };
            register_api_provider(reg, config, &runtime_id, &transport, &base_url, secret)?;
            count += 1;
        }
    }
    Ok(count)
}

/// Find the catalog entry/mode that backs a runtime API provider id (e.g. `anthropic`,
/// `opencode-api`, `gemini-api`, `openai-api`, `openrouter`).
fn find_api_mode_for_runtime(
    runtime_id: &str,
) -> Option<(String, String, String, String, String, String)> {
    for entry in provider_catalog::catalog() {
        for mode in &entry.modes {
            if mode.provider_id == runtime_id && mode.credential_key.is_some() {
                let (pid, transport, base_url, cred_key) =
                    provider_catalog::api_provider_spec(&entry.id, &mode.id)?;
                return Some((
                    entry.id.clone(),
                    mode.id.clone(),
                    pid,
                    transport,
                    base_url,
                    cred_key,
                ));
            }
        }
    }
    None
}

fn register_cli_agents(reg: &mut ProviderRegistry, config: &AppConfig) -> CliResult<usize> {
    let mut count = 0;
    let opencode = CliAgentConfig::opencode();
    if discovery::detect_command(&opencode.command).installed && reg.get("opencode").is_none() {
        reg.register(Box::new(OpenCodeProvider::new(opencode)))
            .map_err(CliError::from)?;
        count += 1;
    }
    let claude = CliAgentConfig::claude_code();
    if discovery::detect_command(&claude.command).installed && reg.get("claude-code").is_none() {
        reg.register(Box::new(ClaudeCodeProvider::new(claude)))
            .map_err(CliError::from)?;
        count += 1;
    }
    if register_antigravity(reg, config)? {
        count += 1;
    }
    if register_grok_acp(reg, config)? {
        count += 1;
    }
    for entry in &config.providers.acp {
        if !entry.enabled || entry.command.is_empty() {
            continue;
        }
        let id = format!("acp:{}", entry.name);
        if reg.get(&id).is_some() {
            continue;
        }
        let mut cfg = AcpProviderConfig::new(entry.command.iter().cloned());
        cfg.request_timeout = Duration::from_secs(config.router.event_timeout_secs.clamp(5, 60));
        reg.register(Box::new(AcpProvider::new(id, cfg)))
            .map_err(CliError::from)?;
        count += 1;
    }
    Ok(count)
}

/// Build a provider registry from the `--provider` selector. Returns explicit pin id if any.
fn build_registry(
    selector: &str,
    config: &AppConfig,
) -> CliResult<(ProviderRegistry, Option<String>)> {
    build_registry_with(selector, config, true)
}

/// Like [`build_registry`] but tolerates an empty `auto` registry, for read-only listing
/// commands that must report "no providers" instead of failing.
fn build_registry_lenient(
    selector: &str,
    config: &AppConfig,
) -> CliResult<(ProviderRegistry, Option<String>)> {
    build_registry_with(selector, config, false)
}

fn build_registry_with(
    selector: &str,
    config: &AppConfig,
    require_any: bool,
) -> CliResult<(ProviderRegistry, Option<String>)> {
    let mut reg = ProviderRegistry::new();
    let register_codex = |reg: &mut ProviderRegistry| -> CliResult<()> {
        let detection = discovery::detect_codex();
        if !detection.installed {
            return Err(CliError::env(i18n::t(
                "Codex CLI was not found. Install it and run `codex login`, or use `--provider fake` for an offline demo.",
                "Codex CLI не найден. Установите его и выполните `codex login` или используйте `--provider fake` для офлайн-демо.",
            )));
        }
        let mut cfg = CodexProviderConfig::real();
        cfg.request_timeout = Duration::from_secs(config.router.event_timeout_secs.clamp(5, 20));
        if cfg.command == Path::new("codex") {
            if let Some(path) = &detection.path {
                cfg.command = path.clone();
            }
        }
        let mut provider = CodexProvider::new(cfg);
        match provider.auth_state() {
            AuthState::LoggedIn { .. } => {}
            AuthState::NotLoggedIn => {
                return Err(CliError::env(i18n::t(
                    "Codex is not logged in. Run `codex login` (official login) and retry, or use `--provider fake`.",
                    "Codex не выполнил вход. Выполните `codex login` (официальный вход) и повторите или используйте `--provider fake`.",
                )));
            }
            AuthState::Unknown(msg) => {
                return Err(CliError::env(if i18n::is_ru() {
                    format!(
                        "Не удалось определить состояние входа Codex: {msg}. Выполните `hive doctor` для подробностей."
                    )
                } else {
                    format!(
                        "Could not determine Codex login state: {msg}. Run `hive doctor` for details."
                    )
                }));
            }
        }
        reg.register(Box::new(provider)).map_err(CliError::from)
    };
    let register_configured = |reg: &mut ProviderRegistry| -> CliResult<usize> {
        let mut n = 0;
        for entry in &config.providers.openai_compat {
            if !entry.enabled || entry.name.trim().is_empty() {
                continue;
            }
            register_openai_compat(reg, config, entry)?;
            n += 1;
        }
        Ok(n)
    };

    match selector {
        "fake" => {
            let mut provider = FakeProvider::new("fake");
            if let Ok(behavior) = std::env::var("HIVE_FAKE_BEHAVIOR") {
                provider = match behavior.as_str() {
                    "rate_limit" => {
                        provider.with_script(FakeScript::new([FakeBehavior::RateLimit]))
                    }
                    "fail" => {
                        provider.with_behavior(FakeBehavior::Fail("fake provider failure".into()))
                    }
                    "approval" => provider.with_behavior(FakeBehavior::NeedsApproval {
                        command: "cargo test --workspace".into(),
                        allow_response: "Approved and done".into(),
                        deny_response: "Denied by user".into(),
                    }),
                    "slow" => provider.with_behavior(FakeBehavior::Slow {
                        delay: Duration::from_millis(300),
                        response: "Slow fake response".into(),
                    }),
                    _ => provider,
                };
            }
            reg.register(Box::new(provider)).map_err(CliError::from)?;
            Ok((reg, Some("fake".into())))
        }
        "codex" => {
            register_codex(&mut reg)?;
            let _ = register_configured(&mut reg)?;
            Ok((reg, Some("codex".into())))
        }
        "auto" => {
            let mut count = 0usize;
            let mut notes: Vec<String> = Vec::new();
            match register_codex(&mut reg) {
                Ok(()) => count += 1,
                Err(e) => notes.push(e.message),
            }
            count += register_configured(&mut reg)?;
            count += register_discovered_local(&mut reg, config)?;
            count += register_cli_agents(&mut reg, config)?;
            count += register_connected_api_providers(&mut reg, config)?;
            if count == 0 && require_any {
                return Err(CliError::env(if i18n::is_ru() {
                    format!(
                        "Не найден доступный провайдер ({}). Используйте `--provider fake` для офлайн-демо или настройте [providers.openai_compat] / локальную конечную точку.",
                        notes.join("; ")
                    )
                } else {
                    format!(
                        "No usable provider found ({}). Use `--provider fake` for an offline demo or configure [providers.openai_compat] / a local endpoint.",
                        notes.join("; ")
                    )
                }));
            }
            Ok((reg, None))
        }
        "local" => {
            if register_discovered_local(&mut reg, config)? == 0 {
                return Err(CliError::env(i18n::t(
                    "No local OpenAI-compatible endpoint is listening on 127.0.0.1:11434, :1234 or :8080.",
                    "Ни одна локальная OpenAI-совместимая конечная точка не слушает 127.0.0.1:11434, :1234 или :8080.",
                )));
            }
            let pin = if reg.len() == 1 {
                reg.ids().into_iter().next()
            } else {
                None
            };
            Ok((reg, pin))
        }
        other if other.starts_with("openai-compat:") || other.starts_with("local:") => {
            if other.starts_with("openai-compat:") {
                let name = other.trim_start_matches("openai-compat:");
                let entry = config
                    .providers
                    .openai_compat
                    .iter()
                    .find(|p| p.name == name && p.enabled)
                    .ok_or_else(|| {
                        CliError::env(if i18n::is_ru() {
                            format!(
                                "Нет включённой записи [providers.openai_compat] с именем {name:?}."
                            )
                        } else {
                            format!("No enabled [providers.openai_compat] entry named {name:?}.")
                        })
                    })?;
                register_openai_compat(&mut reg, config, entry)?;
                Ok((reg, Some(other.to_string())))
            } else {
                let name = other.trim_start_matches("local:");
                let (_, port, open) =
                    hive_providers::probe_local_endpoints(Duration::from_millis(120))
                        .into_iter()
                        .find(|(n, _, _)| n == name)
                        .ok_or_else(|| {
                            CliError::env(if i18n::is_ru() {
                                format!("Неизвестный локальный провайдер {name:?}.")
                            } else {
                                format!("Unknown local provider {name:?}.")
                            })
                        })?;
                if !open {
                    return Err(CliError::env(if i18n::is_ru() {
                        format!("Локальная конечная точка {name} не слушает порт {port}.")
                    } else {
                        format!("Local endpoint {name} is not listening on port {port}.")
                    }));
                }
                let id = other.to_string();
                let mut pcfg =
                    CompatProviderConfig::local(format!("http://127.0.0.1:{port}/v1"), id.clone());
                pcfg.request_timeout =
                    Duration::from_secs(config.router.turn_timeout_secs.clamp(5, 120));
                reg.register(Box::new(OpenAiCompatProvider::new(pcfg)))
                    .map_err(CliError::from)?;
                Ok((reg, Some(id)))
            }
        }
        "opencode" => {
            let cfg = CliAgentConfig::opencode();
            if !discovery::detect_command(&cfg.command).installed {
                return Err(CliError::env(i18n::t(
                    "OpenCode CLI not found. Install it and run `opencode auth login`.",
                    "OpenCode CLI не найден. Установите его и выполните `opencode auth login`.",
                )));
            }
            reg.register(Box::new(OpenCodeProvider::new(cfg)))
                .map_err(CliError::from)?;
            Ok((reg, Some("opencode".into())))
        }
        "claude-code" | "claude" => {
            let cfg = CliAgentConfig::claude_code();
            if !discovery::detect_command(&cfg.command).installed {
                return Err(CliError::env(i18n::t(
                    "Claude Code CLI not found. Install it and run `claude` login once.",
                    "Claude Code CLI не найден. Установите его и один раз выполните вход через `claude`.",
                )));
            }
            reg.register(Box::new(ClaudeCodeProvider::new(cfg)))
                .map_err(CliError::from)?;
            Ok((reg, Some("claude-code".into())))
        }
        "antigravity" => {
            let cfg = AntigravityConfig::real();
            if !discovery::detect_command(&cfg.command).installed {
                return Err(CliError::env(i18n::t(
                    "Antigravity CLI (`agy`) not found. Install it from https://antigravity.google/docs/getting-started and run `agy login`.",
                    "Antigravity CLI (`agy`) не найден. Установите его по инструкции https://antigravity.google/docs/getting-started и выполните `agy login`.",
                )));
            }
            register_antigravity(&mut reg, config)?;
            Ok((reg, Some("antigravity".into())))
        }
        "grok-build" | "acp:grok-build" => {
            if !discovery::detect_command(Path::new("grok")).installed {
                return Err(CliError::env(i18n::t(
                    "Grok CLI (`grok`) not found. Install it, run `grok login`, and retry.",
                    "Grok CLI (`grok`) не найден. Установите его, выполните `grok login` и повторите.",
                )));
            }
            register_grok_acp(&mut reg, config)?;
            Ok((reg, Some("acp:grok-build".into())))
        }
        other if find_api_mode_for_runtime(other).is_some() => {
            let (catalog_id, mode_id, runtime_id, transport, base_url, cred_key) =
                find_api_mode_for_runtime(other).unwrap();
            let secret = OsCredentialStore::new()
                .get(&cred_key)
                .map_err(CliError::from)?
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| {
                    CliError::env(if i18n::is_ru() {
                        format!(
                            "API-ключ для {runtime_id} не настроен. Выполните `hive providers connect {catalog_id} --mode {mode_id} --key-stdin` или задайте ключ в Настройках."
                        )
                    } else {
                        format!(
                            "API key for {runtime_id} is not configured. Run `hive providers connect {catalog_id} --mode {mode_id} --key-stdin` or add it in Settings."
                        )
                    })
                })?;
            register_api_provider(&mut reg, config, &runtime_id, &transport, &base_url, secret)?;
            Ok((reg, Some(runtime_id)))
        }
        other if other.starts_with("acp:") => {
            let name = other.trim_start_matches("acp:");
            let entry = config
                .providers
                .acp
                .iter()
                .find(|p| p.name == name && p.enabled && !p.command.is_empty())
                .ok_or_else(|| {
                    CliError::env(if i18n::is_ru() {
                        format!(
                            "Нет включённой записи [providers.acp] с именем {name:?} и командой."
                        )
                    } else {
                        format!("No enabled [providers.acp] entry named {name:?} with a command.")
                    })
                })?;
            let id = other.to_string();
            let mut cfg = AcpProviderConfig::new(entry.command.iter().cloned());
            cfg.request_timeout =
                Duration::from_secs(config.router.event_timeout_secs.clamp(5, 60));
            reg.register(Box::new(AcpProvider::new(id.clone(), cfg)))
                .map_err(CliError::from)?;
            Ok((reg, Some(id)))
        }
        other => Err(CliError::env(if i18n::is_ru() {
            format!(
                "Провайдер {other:?} недоступен. Используйте `--provider auto`, `fake`, `codex`, `opencode`, `claude-code`, `local`, `openai-compat:<name>`, `local:<name>` или `acp:<name>`."
            )
        } else {
            format!(
                "Provider {other:?} is not available. Use `--provider auto`, `fake`, `codex`, `opencode`, `claude-code`, `local`, `openai-compat:<name>`, `local:<name>` or `acp:<name>`."
            )
        })),
    }
}

fn print_run_report(report: &RunReport) {
    present::run_report(report);
}

fn run_exit_code(report: &RunReport) -> i32 {
    if report.ok {
        EXIT_OK
    } else if report.approvals.iter().any(|a| a.decision == "deny") {
        EXIT_POLICY
    } else {
        EXIT_FAILED
    }
}

fn cmd_run(args: RunArgs) -> CliResult<i32> {
    let root = project_dir(args.dir.as_ref())?;
    let mut config = load_config_for(Some(&root))?;
    if args.ci {
        config.router.turn_timeout_secs = config.router.turn_timeout_secs.clamp(1, 120);
        config.router.event_timeout_secs = config.router.event_timeout_secs.clamp(1, 20);
    }
    if let Some(t) = args.timeout_secs {
        config.router.turn_timeout_secs = t.max(1);
    }
    let store = Store::open(config.db_path())?;
    let (reg, pin_provider) = build_registry(&args.provider, &config)?;
    let mode = match &args.mode {
        Some(m) => Some(mode_from_str(m).map_err(CliError::from)?),
        None => None,
    };
    let goal = args.prompt.join(" ");
    let mut opts = RunOptions::new(&root, goal.clone());
    opts.provider = pin_provider;
    opts.model = args.model.clone();
    opts.effort = args.effort.clone();
    opts.mode = mode;
    opts.budget_pct = args.budget;
    opts.urgent = args.urgent;
    if let Some(role) = &args.role {
        opts.role = role.clone();
    }
    opts.context_tokens = args.context_tokens;
    opts.thread_id = args.thread.clone();
    if let Some(seed) = args.seed {
        opts.seed = seed;
    }
    opts.verify = !args.no_verify;
    if !args.json {
        let mode_value = mode.unwrap_or(config.router.mode);
        ui::print_header(
            i18n::t("Task run", "Запуск задачи"),
            &if i18n::is_ru() {
                format!(
                    "провайдер {} · режим маршрутизации {:?} · проект {}",
                    args.provider,
                    mode_value,
                    root.display()
                )
            } else {
                format!(
                    "provider {} · routing mode {:?} · project {}",
                    args.provider,
                    mode_value,
                    root.display()
                )
            },
        );
        println!(
            "  {} {}",
            ui::muted(i18n::t("goal:", "цель:")),
            ui::bold(ui::white(&goal))
        );
        if let Some(m) = &args.model {
            println!(
                "  {} {}",
                ui::muted(i18n::t("pinned model:", "закреплённая модель:")),
                ui::accent(m)
            );
        }
        if let Some(e) = &args.effort {
            println!(
                "  {} {}",
                ui::muted(i18n::t("pinned effort:", "закреплённое усилие:")),
                ui::accent(e)
            );
        }
        println!();
    }
    let spinner = if args.json {
        None
    } else {
        Some(ui::Spinner::start(if i18n::is_ru() {
            format!("Маршрутизация и выполнение через {} ...", args.provider)
        } else {
            format!("Routing and executing via {} ...", args.provider)
        }))
    };
    let report = if args.ci {
        run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals)?
    } else {
        run_task(&store, &config, &reg, &opts, &mut HumanApprovalHandler)?
    };
    drop(spinner);
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_run_report(&report);
    }
    Ok(run_exit_code(&report))
}

fn check(name: &str, status: &str, detail: &str) -> Value {
    json!({"name": name, "status": status, "detail": detail})
}

fn cmd_doctor(json_out: bool) -> CliResult<i32> {
    let cwd = current_dir()?;
    let config = load_config_for(Some(&cwd))?;
    let mut checks: Vec<Value> = Vec::new();
    let mut failures = 0usize;
    let mut warnings = 0usize;
    let spinner = if json_out {
        None
    } else {
        Some(ui::Spinner::start(i18n::t(
            "Running environment diagnostics ...",
            "Запуск диагностики окружения ...",
        )))
    };

    checks.push(check(
        "config",
        "ok",
        &format!(
            "profile={} network={} mode={:?}",
            config.security.profile, config.security.network_policy, config.router.mode
        ),
    ));
    // Database check.
    match Store::open(config.db_path()) {
        Ok(store) => {
            let detail = format!(
                "schema_version={} integrity={}",
                store.db().schema_version().unwrap_or(0),
                store
                    .db()
                    .integrity_check()
                    .unwrap_or_else(|e| e.to_string())
            );
            let ok = store
                .db()
                .integrity_check()
                .map(|s| s == "ok")
                .unwrap_or(false);
            checks.push(check("database", if ok { "ok" } else { "fail" }, &detail));
            if !ok {
                failures += 1;
            }
            match store.verify_audit() {
                Ok(()) => checks.push(check(
                    "audit_chain",
                    "ok",
                    &format!(
                        "{} entries verified",
                        store.list_audit().map(|v| v.len()).unwrap_or(0)
                    ),
                )),
                Err(e) => {
                    failures += 1;
                    checks.push(check("audit_chain", "fail", &e.to_string()));
                }
            }
        }
        Err(e) => {
            failures += 1;
            checks.push(check("database", "fail", &e.to_string()));
        }
    }
    // Git.
    match std::process::Command::new("git").arg("--version").output() {
        Ok(o) if o.status.success() => checks.push(check(
            "git",
            "ok",
            String::from_utf8_lossy(&o.stdout).trim(),
        )),
        _ => {
            warnings += 1;
            checks.push(check(
                "git",
                "warn",
                "git not found on PATH; worktree isolation and rollback require git",
            ));
        }
    }
    // Codex.
    let det = discovery::detect_codex();
    if !det.installed {
        warnings += 1;
        checks.push(check("codex", "warn", "not found. Install Codex CLI and run `codex login`; or use `hive run --provider fake`."));
    } else {
        let path = det
            .path
            .clone()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        checks.push(check(
            "codex_binary",
            "ok",
            &format!(
                "version={} channel={} path={}",
                det.version.clone().unwrap_or_else(|| "unknown".into()),
                det.channel.clone().unwrap_or_else(|| "unknown".into()),
                path
            ),
        ));
        if let Some(version) = &det.version {
            if let Some(dir) = fixtures_dir() {
                let version_num = extract_version(version).unwrap_or_default();
                let snap = dir.join("schemas").join(&version_num);
                if version_num.is_empty() || !snap.is_dir() {
                    warnings += 1;
                    checks.push(check("codex_schema_snapshot", "warn", &format!("no schema snapshot for {version:?} under fixtures/schemas; protocol may have changed — update provider bindings")));
                } else {
                    checks.push(check(
                        "codex_schema_snapshot",
                        "ok",
                        &format!("fixtures/schemas/{version_num} present"),
                    ));
                }
            }
        }
        if !det.wsl.is_empty() {
            let notes: Vec<String> = det
                .wsl
                .iter()
                .map(|w| {
                    format!(
                        "{}: {}",
                        w.distro,
                        w.path.clone().unwrap_or_else(|| "codex not found".into())
                    )
                })
                .collect();
            checks.push(check("codex_wsl", "ok", &notes.join("; ")));
        }
        // Auth state (never reads credentials; goes through official app-server account/read).
        let mut cfg = CodexProviderConfig::real();
        cfg.request_timeout = Duration::from_secs(6);
        if cfg.command == Path::new("codex") {
            if let Some(p) = &det.path {
                cfg.command = p.clone();
            }
        }
        let mut provider = CodexProvider::new(cfg);
        match provider.auth_state() {
            AuthState::LoggedIn { account_type, plan } => checks.push(check(
                "codex_auth",
                "ok",
                &format!(
                    "logged in ({account_type}, plan={})",
                    plan.unwrap_or_else(|| "unknown".into())
                ),
            )),
            AuthState::NotLoggedIn => {
                warnings += 1;
                checks.push(check("codex_auth", "warn", "not logged in — run `codex login` (official login; HiveRoute never reads or copies credentials)"));
            }
            AuthState::Unknown(msg) => {
                warnings += 1;
                checks.push(check(
                    "codex_auth",
                    "warn",
                    &format!("login state unknown: {msg}"),
                ));
            }
        }
    }
    // Local accounts/providers summary.
    checks.push(check(
        "providers_builtin",
        "ok",
        "fake provider available for offline tests; codex is the primary subscription provider",
    ));
    if !config.providers.openai_compat.is_empty() || !config.providers.acp.is_empty() {
        checks.push(check(
            "providers_configured",
            "ok",
            &format!(
                "{} openai-compatible, {} ACP",
                config.providers.openai_compat.len(),
                config.providers.acp.len()
            ),
        ));
    }
    let ok = failures == 0;
    let status = if failures > 0 {
        "fail"
    } else if warnings > 0 {
        "degraded"
    } else {
        "ok"
    };
    drop(spinner);
    if json_out {
        let report = json!({
            "hiveVersion": env!("CARGO_PKG_VERSION"),
            "protocolVersion": hive_protocol::PROTOCOL_VERSION,
            "dataDir": config.data_dir().to_string_lossy(),
            "dbPath": config.db_path().to_string_lossy(),
            "status": status,
            "failures": failures,
            "warnings": warnings,
            "checks": checks,
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        ui::print_header(
            i18n::t("Doctor", "Диагностика"),
            &if i18n::is_ru() {
                format!(
                    "v{} · протокол v{} · профиль {} · сеть {} · режим {:?}",
                    env!("CARGO_PKG_VERSION"),
                    hive_protocol::PROTOCOL_VERSION,
                    config.security.profile,
                    config.security.network_policy,
                    config.router.mode
                )
            } else {
                format!(
                    "v{} · protocol v{} · profile {} · network {} · mode {:?}",
                    env!("CARGO_PKG_VERSION"),
                    hive_protocol::PROTOCOL_VERSION,
                    config.security.profile,
                    config.security.network_policy,
                    config.router.mode
                )
            },
        );
        present::doctor_report(
            &checks,
            status,
            failures,
            warnings,
            &config.data_dir().to_string_lossy(),
            &config.db_path().to_string_lossy(),
        );
    }
    Ok(if ok { EXIT_OK } else { EXIT_ENV })
}

fn extract_version(text: &str) -> Option<String> {
    for token in text.split_whitespace() {
        let t = token.trim_start_matches('v').trim_end_matches(',');
        let parts: Vec<&str> = t.split('.').collect();
        if parts.len() >= 2
            && parts
                .iter()
                .all(|p| p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty())
        {
            return Some(t.to_string());
        }
    }
    None
}

fn fixtures_dir() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("HIVE_FIXTURES_DIR") {
        let p = PathBuf::from(p);
        if p.is_dir() {
            return Some(p);
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let candidate = manifest.join("..").join("..").join("fixtures");
    if candidate.is_dir() {
        return Some(candidate);
    }
    let cwd = std::env::current_dir().ok()?;
    let c = cwd.join("fixtures");
    if c.is_dir() {
        return Some(c);
    }
    None
}

fn probe_version(exe: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(exe).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .find(|l| !l.trim().is_empty())
        .map(|l| l.trim().to_string())
}

fn local_endpoint_open(port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(120)).is_ok()
}

fn read_api_secret(key_stdin: bool) -> CliResult<String> {
    let mut buf = String::new();
    if key_stdin {
        io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| CliError::failed(format!("failed to read API key from stdin: {e}")))?;
    } else {
        eprint!(
            "{}",
            i18n::t(
                "API key (input is visible; paste and press Enter): ",
                "API-ключ (ввод видимый; вставьте и нажмите Enter): "
            )
        );
        let _ = io::stderr().flush();
        io::stdin()
            .read_line(&mut buf)
            .map_err(|e| CliError::failed(format!("failed to read API key: {e}")))?;
    }
    let secret = buf.trim().to_string();
    if secret.is_empty() {
        return Err(CliError::env(i18n::t("API key is empty", "API-ключ пуст")));
    }
    Ok(secret)
}

fn cmd_provider_connect(
    provider: &str,
    mode: &str,
    key_stdin: bool,
    json_out: bool,
) -> CliResult<i32> {
    let entry = provider_catalog::find(provider).ok_or_else(|| {
        CliError::env(if i18n::is_ru() {
            format!("Неизвестный провайдер {provider:?}. Список: `hive providers catalog`.")
        } else {
            format!("Unknown provider {provider:?}. Run `hive providers catalog` for the list.")
        })
    })?;
    let mode_def = entry.modes.iter().find(|m| m.id == mode).ok_or_else(|| {
        let available: Vec<&str> = entry.modes.iter().map(|m| m.id.as_str()).collect();
        CliError::env(if i18n::is_ru() {
            format!(
                "У провайдера {} нет режима {mode:?}. Доступно: {}.",
                provider,
                available.join(", ")
            )
        } else {
            format!(
                "Provider {} has no mode {mode:?}. Available: {}.",
                provider,
                available.join(", ")
            )
        })
    })?;
    if !mode_def.connectable {
        let hint = mode_def
            .login_command
            .clone()
            .or_else(|| mode_def.install_command.clone())
            .or_else(|| mode_def.install_url.clone())
            .unwrap_or_else(|| mode_def.docs_url.clone().unwrap_or_default());
        return Err(CliError::env(if i18n::is_ru() {
            format!(
                "Режим {mode} провайдера {} подключается вручную. Инструкция: {hint} (документация: {}).",
                entry.name, entry.docs_url
            )
        } else {
            format!(
                "The {mode} mode of {} is guided setup. Use: {hint} (docs: {}).",
                entry.name, entry.docs_url
            )
        }));
    }
    if let Some(cred_key) = &mode_def.credential_key {
        let secret = read_api_secret(key_stdin)?;
        OsCredentialStore::new()
            .set(cred_key, &secret)
            .map_err(|e| CliError::env(e.to_string()))?;
        let message = if i18n::is_ru() {
            format!(
                "API-ключ для {} сохранён в системном хранилище ({}).",
                entry.name, cred_key
            )
        } else {
            format!(
                "API key for {} stored in the OS credential store ({}).",
                entry.name, cred_key
            )
        };
        if json_out {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "provider": provider,
                    "mode": mode,
                    "connected": true,
                    "credentialKey": cred_key,
                    "message": message,
                }))?
            );
        } else {
            println!("  {} {}", ui::ok_badge(), message);
            let note = mode_def.notes.clone().unwrap_or_default();
            if !note.is_empty() {
                println!("  {}", ui::muted(note));
            }
        }
        return Ok(EXIT_OK);
    }
    if !mode_def.installed {
        let hint = mode_def
            .install_command
            .clone()
            .or_else(|| mode_def.install_url.clone())
            .unwrap_or_else(|| mode_def.docs_url.clone().unwrap_or_default());
        return Err(CliError::env(if i18n::is_ru() {
            format!(
                "{} не установлен. Установка: {hint}. Документация: {}.",
                entry.name, entry.docs_url
            )
        } else {
            format!(
                "{} is not installed. Install: {hint}. Docs: {}.",
                entry.name, entry.docs_url
            )
        }));
    }
    let message = if let Some(login) = &mode_def.login_command {
        if i18n::is_ru() {
            format!(
                "{} установлен. Если вход ещё не выполнен, выполните: `{}`.",
                entry.name, login
            )
        } else {
            format!(
                "{} is installed. If you have not signed in yet, run: `{}`.",
                entry.name, login
            )
        }
    } else if i18n::is_ru() {
        format!("{} установлен и готов к работе.", entry.name)
    } else {
        format!("{} is installed and ready.", entry.name)
    };
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "provider": provider,
                "mode": mode,
                "connected": true,
                "installed": true,
                "authenticated": mode_def.authenticated,
                "loginCommand": mode_def.login_command,
                "message": message,
            }))?
        );
    } else {
        println!("  {} {}", ui::ok_badge(), message);
    }
    Ok(EXIT_OK)
}

fn cmd_provider_disconnect(provider: &str, mode: &str, json_out: bool) -> CliResult<i32> {
    let entry = provider_catalog::find(provider).ok_or_else(|| {
        CliError::env(format!(
            "Unknown provider {provider:?}. Run `hive providers catalog` for the list."
        ))
    })?;
    let mode_def =
        entry.modes.iter().find(|m| m.id == mode).ok_or_else(|| {
            CliError::env(format!("Provider {} has no mode {mode:?}.", entry.name))
        })?;
    let Some(cred_key) = &mode_def.credential_key else {
        let login = mode_def
            .login_command
            .clone()
            .unwrap_or_else(|| "the provider CLI logout command".into());
        return Err(CliError::env(if i18n::is_ru() {
            format!(
                "Режим {mode} использует собственный вход CLI; HiveRoute не хранит его секреты. Выход выполните командой `{login}`."
            )
        } else {
            format!(
                "The {mode} mode uses the CLI's own login; HiveRoute stores no secret for it. Sign out with `{login}`."
            )
        }));
    };
    OsCredentialStore::new()
        .delete(cred_key)
        .map_err(|e| CliError::env(e.to_string()))?;
    let message = if i18n::is_ru() {
        format!(
            "API-ключ для {} удалён из системного хранилища.",
            entry.name
        )
    } else {
        format!(
            "API key for {} removed from the OS credential store.",
            entry.name
        )
    };
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "provider": provider,
                "mode": mode,
                "connected": false,
                "disconnected": true,
                "credentialKey": cred_key,
                "message": message,
            }))?
        );
    } else {
        println!("  {} {}", ui::ok_badge(), message);
    }
    Ok(EXIT_OK)
}

fn cmd_providers(action: Option<ProvidersAction>, json_out: bool) -> CliResult<i32> {
    match action {
        None => cmd_providers_list(json_out),
        Some(ProvidersAction::Catalog) => {
            let entries = provider_catalog::catalog_json();
            if json_out {
                println!("{}", serde_json::to_string_pretty(&entries)?);
            } else {
                present::providers_catalog_report(&entries);
            }
            Ok(EXIT_OK)
        }
        Some(ProvidersAction::Models { provider }) => cmd_providers_models(provider, json_out),
        Some(ProvidersAction::Model {
            provider,
            model,
            action,
        }) => cmd_providers_model(&provider, &model, action, json_out),
        Some(ProvidersAction::Connect {
            provider,
            mode,
            key_stdin,
        }) => cmd_provider_connect(&provider, &mode, key_stdin, json_out),
        Some(ProvidersAction::Disconnect { provider, mode }) => {
            cmd_provider_disconnect(&provider, &mode, json_out)
        }
    }
}

/// `hive providers models [--provider P] [--json]`: runtime model pool with enabled state.
/// Listing failures are reported per provider as a soft `error` field and exit 0.
fn cmd_providers_models(provider: Option<String>, json_out: bool) -> CliResult<i32> {
    let config = load_config_for(None)?;
    let store = Store::open(config.db_path())?;
    let disabled = provider_models::disabled_models(&store)?;
    let (registry, _pin) = build_registry_lenient("auto", &config)?;
    match provider {
        Some(provider) => {
            let result = provider_models::provider_models(&registry, &provider, &disabled);
            if json_out {
                println!("{}", serde_json::to_string(&result)?);
            } else {
                provider_models::present_provider_models(&result);
            }
        }
        None => {
            let result = provider_models::all_provider_models(&registry, &disabled);
            if json_out {
                println!("{}", serde_json::to_string(&result)?);
            } else {
                provider_models::present_all_provider_models(&result);
            }
        }
    }
    Ok(EXIT_OK)
}

/// `hive providers model <provider> <model> enable|disable [--json]`: persist a preference.
fn cmd_providers_model(
    provider: &str,
    model: &str,
    action: ModelToggle,
    json_out: bool,
) -> CliResult<i32> {
    let provider = provider.trim();
    let model = model.trim();
    if provider.is_empty() || model.is_empty() {
        return Err(CliError::env(i18n::t(
            "Provider and model must be non-empty.",
            "Провайдер и модель не должны быть пустыми.",
        )));
    }
    let enabled = matches!(action, ModelToggle::Enable);
    let config = load_config_for(None)?;
    let store = Store::open(config.db_path())?;
    store.set_model_enabled(provider, model, enabled)?;
    let result = provider_models::ModelToggleResult {
        provider: provider.to_string(),
        model: model.to_string(),
        enabled,
    };
    if json_out {
        println!("{}", serde_json::to_string(&result)?);
    } else {
        provider_models::present_toggle(&result);
    }
    Ok(EXIT_OK)
}

fn cmd_providers_list(json_out: bool) -> CliResult<i32> {
    let config = load_config_for(None)?;
    let mut list: Vec<Value> = Vec::new();
    let codex = discovery::detect_codex();
    list.push(json!({
        "id": "codex", "kind": "codex", "installed": codex.installed,
        "path": codex.path, "version": codex.version, "channel": codex.channel,
        "notes": codex.notes, "wsl": codex.wsl
    }));
    for (id, kind, bin) in [
        ("opencode", "opencode", "opencode"),
        ("claude-code", "claude-code", "claude"),
    ] {
        let path = discovery::find_on_path(Path::new(bin));
        let version = path.as_ref().and_then(|p| probe_version(p, &["--version"]));
        list.push(json!({"id": id, "kind": kind, "installed": path.is_some(), "path": path, "version": version}));
    }
    for (id, port) in [
        ("ollama", 11434u16),
        ("lm-studio", 1234u16),
        ("llama-cpp", 8080u16),
    ] {
        let open = local_endpoint_open(port);
        list.push(json!({
            "id": id, "kind": "local", "installed": open,
            "path": format!("http://127.0.0.1:{port}/v1"),
            "notes": [if open { "local endpoint reachable" } else { "local endpoint not listening (optional)" }]
        }));
    }
    for p in &config.providers.openai_compat {
        list.push(json!({
            "id": format!("openai-compat:{}", p.name), "kind": "openai-compatible",
            "installed": p.enabled, "path": p.base_url, "paidApi": p.paid_api,
            "credentialKey": p.credential_key,
            "notes": [if p.paid_api { "paid API (fallback only unless allowed)" } else { "configured endpoint" }]
        }));
    }
    for a in &config.providers.acp {
        list.push(json!({"id": format!("acp:{}", a.name), "kind": "acp", "installed": a.enabled, "command": a.command}));
    }
    list.push(json!({"id": "fake", "kind": "fake", "installed": true, "notes": ["built-in deterministic offline provider (--provider fake)"]}));
    if json_out {
        println!("{}", serde_json::to_string_pretty(&list)?);
    } else {
        ui::print_header(
            i18n::t("Providers", "Провайдеры"),
            i18n::t(
                "runtime availability · model catalogs are read from each provider at runtime",
                "доступность во время работы · каталоги моделей читаются у каждого провайдера при запуске",
            ),
        );
        present::providers_report(&list);
    }
    Ok(EXIT_OK)
}

fn query_limits(provider: &str) -> CliResult<hive_providers::UsageSnapshot> {
    Ok(match provider {
        "fake" => {
            let mut p = FakeProvider::new("fake");
            p.usage()?
        }
        "codex" | "auto" => {
            let det = discovery::detect_codex();
            if !det.installed {
                return Err(CliError::env(i18n::t(
                    "Codex CLI not found; run `hive doctor` or `--provider fake`.",
                    "Codex CLI не найден; выполните `hive doctor` или `--provider fake`.",
                )));
            }
            let mut cfg = CodexProviderConfig::real();
            cfg.request_timeout = Duration::from_secs(12);
            if cfg.command == Path::new("codex") {
                if let Some(p) = &det.path {
                    cfg.command = p.clone();
                }
            }
            let mut p = CodexProvider::new(cfg);
            p.usage()?
        }
        other => {
            return Err(CliError::env(if i18n::is_ru() {
                format!("Провайдер не поддерживает лимиты: {other}")
            } else {
                format!("Unsupported provider for limits: {other}")
            }))
        }
    })
}

fn cmd_limits(provider: &str, json_out: bool, watch: bool, interval: u64) -> CliResult<i32> {
    let config = load_config_for(None)?;
    let reserve = config.router.reserve_pct;
    let critical = config.router.critical_limit_pct;
    if json_out {
        let usage = query_limits(provider)?;
        println!("{}", serde_json::to_string_pretty(&usage)?);
        return Ok(EXIT_OK);
    }
    let mut previous: Option<hive_providers::UsageSnapshot> = None;
    loop {
        let spinner = Some(ui::Spinner::start(if i18n::is_ru() {
            format!("Чтение окон лимитов {provider} ...")
        } else {
            format!("Reading {provider} rate-limit windows ...")
        }));
        let usage = query_limits(provider)?;
        drop(spinner);
        if watch {
            ui::clear_screen();
        }
        present::limits_report(&usage, provider, reserve, critical, previous.as_ref());
        if !watch {
            break;
        }
        previous = Some(usage);
        println!();
        println!(
            "  {}",
            ui::muted(if i18n::is_ru() {
                format!(
                    "автообновление каждые {}с · Ctrl+C для выхода",
                    interval.max(1)
                )
            } else {
                format!("auto-refresh every {}s · Ctrl+C to exit", interval.max(1))
            })
        );
        ui::countdown(
            interval.max(1),
            i18n::t("next refresh", "следующее обновление"),
        );
    }
    Ok(EXIT_OK)
}

fn cmd_stats(json_out: bool, csv: bool) -> CliResult<i32> {
    let config = load_config_for(None)?;
    let store = Store::open(config.db_path())?;
    if csv {
        print!("{}", store.export_turns_csv(None)?);
        return Ok(EXIT_OK);
    }
    let high_cost = config.router.cost_pct_by_tier[3];
    let report = build_stats_report(&store, high_cost)?;
    if json_out {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        ui::print_header(
            i18n::t("Statistics", "Статистика"),
            i18n::t(
                "turns by model × tier × task type · savings vs always-high",
                "ходы по модели × уровню × типу задачи · экономия против always-high",
            ),
        );
        present::stats_report(&report);
    }
    Ok(EXIT_OK)
}

fn cmd_eval(json_out: bool) -> CliResult<i32> {
    let dir = fixtures_dir().map(|f| f.join("tasks")).ok_or_else(|| {
        CliError::env(i18n::t(
            "fixtures/tasks not found; set HIVE_FIXTURES_DIR",
            "fixtures/tasks не найдены; задайте HIVE_FIXTURES_DIR",
        ))
    })?;
    let tasks = load_eval_set(&dir)?;
    let report = evaluate(&tasks, &RuleClassifier::new());
    let passed = report.passing_thresholds();
    if json_out {
        let value = json!({
            "total": report.total,
            "complexityExact": report.complexity_exact,
            "complexityWithinOne": report.complexity_within_one,
            "deepAccuracy": report.deep_accuracy,
            "taskTypeAccuracy": report.task_type_accuracy,
            "trapTotal": report.trap_total,
            "trapPassed": report.trap_passed,
            "passed": passed,
            "failures": report.failures,
            "thresholds": {"complexityExact": 0.85, "deepAccuracy": 0.90, "taskTypeAccuracy": 0.85, "trapRate": 0.80}
        });
        println!("{}", serde_json::to_string_pretty(&value)?);
    } else {
        present::eval_report(&report, passed);
    }
    Ok(if passed { EXIT_OK } else { EXIT_FAILED })
}

fn cmd_explain(turn_id: &str, json_out: bool) -> CliResult<i32> {
    let config = load_config_for(None)?;
    let store = Store::open(config.db_path())?;
    let decision = match store.get_router_decision_json(turn_id) {
        Ok(d) => d,
        Err(hive_core::CoreError::NotFound(_)) => {
            return Err(CliError::failed(if i18n::is_ru() {
                format!("ход {turn_id} не найден")
            } else {
                format!("turn {turn_id} not found")
            }))
        }
        Err(e) => return Err(CliError::from(e)),
    };
    if json_out {
        println!("{}", serde_json::to_string_pretty(&decision)?);
    } else {
        if i18n::is_ru() {
            println!("Решение маршрутизатора для хода {turn_id}");
        } else {
            println!("Router decision for turn {turn_id}");
        }
        println!(
            "  {} {} / {}",
            i18n::t("provider/model:", "провайдер/модель:"),
            decision["provider"].as_str().unwrap_or("?"),
            decision["model"].as_str().unwrap_or("?")
        );
        println!(
            "  {}    {} / {}",
            i18n::t("effort/tier:", "усилие/уровень:"),
            decision["effort"].as_str().unwrap_or("?"),
            decision["tier"].as_str().unwrap_or("?")
        );
        println!(
            "  {}         {}",
            i18n::t("reason:", "причина:"),
            decision["reason"].as_str().unwrap_or("?")
        );
        println!(
            "  {}     {:.2}",
            i18n::t("confidence:", "уверенность:"),
            decision["confidence"].as_f64().unwrap_or(0.0)
        );
        if i18n::is_ru() {
            println!(
                "  оценка стоимости: ожидалось {:.2}% (диапазон {:.2}–{:.2}%)",
                decision["estCost"]["expectedPct"].as_f64().unwrap_or(0.0),
                decision["estCost"]["lowPct"].as_f64().unwrap_or(0.0),
                decision["estCost"]["highPct"].as_f64().unwrap_or(0.0)
            );
        } else {
            println!(
                "  estimated cost: expected {:.2}% (range {:.2}–{:.2}%)",
                decision["estCost"]["expectedPct"].as_f64().unwrap_or(0.0),
                decision["estCost"]["lowPct"].as_f64().unwrap_or(0.0),
                decision["estCost"]["highPct"].as_f64().unwrap_or(0.0)
            );
        }
        if let Some(alts) = decision["alternatives"].as_array() {
            if !alts.is_empty() {
                println!("  {}", i18n::t("alternatives:", "альтернативы:"));
                for a in alts {
                    println!(
                        "    - {}/{} {} score={:.2} est={:.2}%",
                        a["provider"].as_str().unwrap_or(""),
                        a["model"].as_str().unwrap_or(""),
                        a["tier"].as_str().unwrap_or(""),
                        a["score"].as_f64().unwrap_or(0.0),
                        a["estCostPct"].as_f64().unwrap_or(0.0)
                    );
                }
            }
        }
        if let Some(rules) = decision["trace"]["rules"].as_array() {
            println!("  {}", i18n::t("rules fired:", "сработавшие правила:"));
            for r in rules {
                println!(
                    "    - {}: {}",
                    r["rule"].as_str().unwrap_or(""),
                    r["detail"].as_str().unwrap_or("")
                );
            }
        }
        if let Some(cands) = decision["trace"]["candidates"].as_array() {
            println!("  {}", i18n::t("candidate scores:", "оценки кандидатов:"));
            for c in cands {
                println!(
                    "    - {}/{} {} eligible={} score={:.2} rejected={}",
                    c["provider"].as_str().unwrap_or(""),
                    c["model"].as_str().unwrap_or(""),
                    c["tier"].as_str().unwrap_or(""),
                    c["eligible"].as_bool().unwrap_or(false),
                    c["finalScore"].as_f64().unwrap_or(0.0),
                    c["rejectedReason"].as_str().unwrap_or("-")
                );
            }
        }
        let trace = &decision["trace"];
        println!(
            "  {} tightest_remaining={:.1}% pressure={:.2} reserve={} critical={} hard_stop={}",
            i18n::t("limits at decision:", "лимиты на момент решения:"),
            trace["tightestRemainingPct"].as_f64().unwrap_or(100.0),
            trace["limitPressure"].as_f64().unwrap_or(0.0),
            trace["reserveActive"].as_bool().unwrap_or(false),
            trace["critical"].as_bool().unwrap_or(false),
            trace["hardStop"].as_bool().unwrap_or(false)
        );
        if let Some(h) = trace.get("hysteresis").filter(|h| !h.is_null()) {
            println!(
                "  {} kept_current={} current_score={:.2} challenger_score={:.2} margin={:.2}",
                i18n::t("hysteresis:", "гистерезис:"),
                h["keptCurrent"].as_bool().unwrap_or(false),
                h["currentScore"].as_f64().unwrap_or(0.0),
                h["challengerScore"].as_f64().unwrap_or(0.0),
                h["margin"].as_f64().unwrap_or(0.0)
            );
        }
        println!(
            "  {} fired={} reason={}",
            i18n::t("bandit:", "бандит:"),
            trace["bandit"]["fired"].as_bool().unwrap_or(false),
            trace["bandit"]["reason"].as_str().unwrap_or("")
        );
    }
    Ok(EXIT_OK)
}

fn cmd_queue(action: QueueAction) -> CliResult<i32> {
    let config = load_config_for(None)?;
    let store = Store::open(config.db_path())?;
    match action {
        QueueAction::List {
            all,
            json: json_out,
        } => {
            let jobs = list_queue(&store, all)?;
            if json_out {
                println!("{}", serde_json::to_string_pretty(&jobs)?);
            } else if jobs.is_empty() {
                println!("{}", i18n::t("Queue is empty.", "Очередь пуста."));
            } else {
                for j in &jobs {
                    println!(
                        "{} {}={} {}={} {}={} {}={}",
                        j.id,
                        i18n::t("task", "задача"),
                        j.task_id,
                        i18n::t("status", "статус"),
                        j.status,
                        i18n::t("due_at", "срок"),
                        j.due_at_unix
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "-".into()),
                        i18n::t("reason", "причина"),
                        j.reason.clone().unwrap_or_default()
                    );
                }
            }
            Ok(EXIT_OK)
        }
        QueueAction::Run {
            provider,
            json: json_out,
            now,
        } => {
            let now_unix = now.unwrap_or_else(|| chrono::Utc::now().timestamp());
            let jobs = claim_due_jobs(&store, now_unix)?;
            if jobs.is_empty() {
                if json_out {
                    println!("{}", json!({"executed": [], "message": "no due jobs"}));
                } else {
                    println!(
                        "{}",
                        if i18n::is_ru() {
                            format!("Нет задач к выполнению (now={now_unix}).")
                        } else {
                            format!("No due jobs (now={now_unix}).")
                        }
                    );
                }
                return Ok(EXIT_OK);
            }
            let (reg, pin) = build_registry(&provider, &config)?;
            let mut executed = Vec::new();
            for job in jobs {
                let task = store.get_task(&job.task_id)?;
                let project = store.get_project(&task.project_id)?;
                let mut opts =
                    RunOptions::new(PathBuf::from(&project.root_path), task.prompt.clone());
                opts.project_id = Some(project.id.clone());
                opts.role = task.role.clone();
                opts.provider = pin.clone();
                opts.model = task.pinned_model.clone();
                opts.effort = task.pinned_effort.clone();
                opts.budget_pct = task.budget_pct;
                opts.urgent = task.urgent;
                let report = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals);
                let (ok, status) = match &report {
                    Ok(r) => (r.ok, r.status.clone()),
                    Err(e) => (false, e.to_string()),
                };
                let new_status = if ok { "done" } else { "failed" };
                hive_core::queue::update_job_status(&store, &job.id, new_status)?;
                executed
                    .push(json!({"job": job.id, "task": job.task_id, "ok": ok, "status": status}));
            }
            if json_out {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({"executed": executed}))?
                );
            } else {
                for e in &executed {
                    println!(
                        "{} {} {} {} -> {}",
                        i18n::t("job", "задание"),
                        e["job"].as_str().unwrap_or(""),
                        i18n::t("task", "задача"),
                        e["task"].as_str().unwrap_or(""),
                        e["status"].as_str().unwrap_or("")
                    );
                }
            }
            Ok(EXIT_OK)
        }
    }
}

fn cmd_replay(thread_id: &str, json_out: bool) -> CliResult<i32> {
    let config = load_config_for(None)?;
    let store = Store::open(config.db_path())?;
    match replay_thread(&store, thread_id) {
        Ok(session) => {
            if json_out {
                println!("{}", serde_json::to_string_pretty(&session)?);
            } else {
                print!("{}", session.transcript);
            }
            Ok(EXIT_OK)
        }
        Err(e) => Err(CliError::failed(e.to_string())),
    }
}

fn cmd_thread(action: ThreadAction) -> CliResult<i32> {
    let config = load_config_for(None)?;
    let store = Store::open(config.db_path())?;
    match action {
        ThreadAction::List { json: json_out } => {
            let projects = store.list_projects()?;
            let mut out = Vec::new();
            for p in &projects {
                let threads = store.list_threads(&p.id)?;
                out.push(json!({"project": p, "threads": threads}));
            }
            if json_out {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else if out.is_empty() {
                println!(
                    "{}",
                    i18n::t(
                        "No projects yet. Run `hive run --provider fake \"...\"` first.",
                        "Проектов пока нет. Сначала выполните `hive run --provider fake \"...\"`.",
                    )
                );
            } else {
                for entry in &out {
                    println!(
                        "{} {} — {}",
                        i18n::t("project", "проект"),
                        entry["project"]["id"].as_str().unwrap_or(""),
                        entry["project"]["rootPath"].as_str().unwrap_or("")
                    );
                    for t in entry["threads"].as_array().cloned().unwrap_or_default() {
                        println!(
                            "  {} {}  {:<40} {}={} {}={} {}={}",
                            i18n::t("thread", "поток"),
                            t["id"].as_str().unwrap_or(""),
                            t["title"].as_str().unwrap_or(""),
                            i18n::t("provider", "провайдер"),
                            t["provider"].as_str().unwrap_or("-"),
                            i18n::t("model", "модель"),
                            t["model"].as_str().unwrap_or("-"),
                            i18n::t("status", "статус"),
                            t["status"].as_str().unwrap_or("-")
                        );
                    }
                }
            }
            Ok(EXIT_OK)
        }
        ThreadAction::Show { id, json: json_out } => {
            let thread = store.get_thread(&id)?;
            let turns = store.list_turns_by_thread(&id)?;
            let events = store.list_events_for_thread(&id)?;
            if json_out {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &json!({"thread": thread, "turns": turns, "events": events})
                    )?
                );
            } else {
                println!(
                    "{} {} — {} ({}={} {}={} {}={})",
                    i18n::t("thread", "поток"),
                    thread.id,
                    thread.title,
                    i18n::t("provider", "провайдер"),
                    thread.provider.clone().unwrap_or_else(|| "-".into()),
                    i18n::t("model", "модель"),
                    thread.model.clone().unwrap_or_else(|| "-".into()),
                    i18n::t("status", "статус"),
                    thread.status
                );
                for t in &turns {
                    println!(
                        "  {} {} [{}] {}/{} {}={} {}={} {}={} {}={:.2}% {}={}",
                        i18n::t("turn", "ход"),
                        t.id,
                        t.task_type,
                        t.provider,
                        t.model,
                        i18n::t("effort", "усилие"),
                        t.effort,
                        i18n::t("tier", "уровень"),
                        t.tier,
                        i18n::t("status", "статус"),
                        t.status,
                        i18n::t("cost", "стоимость"),
                        t.cost_pct,
                        i18n::t("tokens", "токены"),
                        t.tokens
                    );
                }
                if turns.is_empty() {
                    println!(
                        "{}",
                        i18n::t("  (no turns recorded)", "  (ходы не записаны)")
                    );
                }
                println!("  {} {}", i18n::t("events:", "событий:"), events.len());
            }
            Ok(EXIT_OK)
        }
    }
}

fn cmd_attach(file: &Path, dir: Option<&PathBuf>, json_out: bool) -> CliResult<i32> {
    let root = project_dir(dir)?;
    let config = load_config_for(Some(&root))?;
    let store = Store::open(config.db_path())?;
    let project = store.ensure_project(&root, None)?;
    let stored = attach_image_file(
        &store,
        &config,
        &project.id,
        None,
        file,
        &AttachOptions::default(),
    )
    .map_err(|e| CliError::failed(e.to_string()))?;
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "attachment": stored.attachment_ref,
                "artifact": stored.artifact,
                "deduplicated": stored.deduplicated,
                "secretWarning": stored.secret_warning,
            }))?
        );
    } else {
        if i18n::is_ru() {
            println!(
                "вложение сохранено {} ({}) sha256={} размер={} байт{}",
                stored.attachment_ref.id,
                stored.attachment_ref.mime_type,
                stored.attachment_ref.sha256,
                stored.attachment_ref.size_bytes,
                if stored.deduplicated {
                    " [дедуплицировано]"
                } else {
                    ""
                }
            );
        } else {
            println!(
                "stored attachment {} ({}) sha256={} size={} bytes{}",
                stored.attachment_ref.id,
                stored.attachment_ref.mime_type,
                stored.attachment_ref.sha256,
                stored.attachment_ref.size_bytes,
                if stored.deduplicated {
                    " [deduplicated]"
                } else {
                    ""
                }
            );
        }
        if let Some(w) = &stored.secret_warning {
            println!("{} {w}", i18n::t("WARNING:", "ВНИМАНИЕ:"));
        }
    }
    Ok(EXIT_OK)
}

fn print_swarm_report(report: &SwarmReport) {
    present::swarm_report(report);
}

fn cmd_swarm_plan(goal: &str, recipe: Option<&str>, json_out: bool) -> CliResult<i32> {
    let config = load_config_for(None)?;
    let dag = plan_swarm(goal, recipe).map_err(CliError::from)?;
    let est = estimate_plan(&dag, &config);
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "goal": goal, "recipe": recipe, "criticalPath": est.critical_path,
                "tasks": est.tasks, "estLowPct": est.total_low_pct, "estHighPct": est.total_high_pct
            }))?
        );
    } else {
        present::swarm_plan_report(&est, goal, recipe, dag.tasks().len());
    }
    Ok(EXIT_OK)
}

#[allow(clippy::too_many_arguments)]
fn cmd_swarm_run(
    goal: &str,
    recipe: Option<&str>,
    provider: &str,
    concurrency: Option<usize>,
    no_verify: bool,
    no_verify_merges: bool,
    ci: bool,
    json_out: bool,
    run_id: Option<String>,
) -> CliResult<i32> {
    let root = current_dir()?;
    let mut config = load_config_for(Some(&root))?;
    if ci {
        config.router.turn_timeout_secs = config.router.turn_timeout_secs.clamp(1, 120);
    }
    let store = Store::open(config.db_path())?;
    let (reg, pin) = build_registry(provider, &config)?;
    let handler: Arc<Mutex<Box<dyn ApprovalHandler + Send>>> = if ci {
        Arc::new(Mutex::new(Box::new(DenyAllApprovals)))
    } else {
        Arc::new(Mutex::new(Box::new(HumanApprovalHandler)))
    };
    let mut opts = SwarmOptions::new(&root, goal);
    opts.recipe = recipe.map(str::to_string);
    opts.provider = pin;
    opts.concurrency = concurrency;
    opts.verify_tasks = !no_verify;
    opts.verify_merges = !no_verify_merges;
    opts.run_id = run_id;
    let spinner = if json_out {
        None
    } else {
        Some(ui::Spinner::start(i18n::t(
            "Scheduling swarm workers and merging results ...",
            "Планирование исполнителей роя и слияние результатов ...",
        )))
    };
    let report = run_swarm(&store, &config, &reg, &opts, handler).map_err(CliError::from)?;
    drop(spinner);
    if json_out {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_swarm_report(&report);
    }
    Ok(if report.status == "completed" {
        EXIT_OK
    } else {
        EXIT_FAILED
    })
}

fn cmd_swarm_status(run: Option<&str>, json_out: bool) -> CliResult<i32> {
    let config = load_config_for(None)?;
    let store = Store::open(config.db_path())?;
    let run_id = match run {
        Some(r) => r.to_string(),
        None => store.latest_swarm_run_id()?.ok_or_else(|| {
            CliError::failed(i18n::t(
                "no swarm runs recorded yet",
                "запуски роя ещё не записаны",
            ))
        })?,
    };
    let report = load_swarm_report(&store, &run_id).map_err(CliError::from)?;
    if json_out {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_swarm_report(&report);
    }
    Ok(EXIT_OK)
}

fn cmd_swarm_stop(run: Option<&str>) -> CliResult<i32> {
    let config = load_config_for(None)?;
    let store = Store::open(config.db_path())?;
    let run_id = match run {
        Some(r) => r.to_string(),
        None => store.latest_swarm_run_id()?.ok_or_else(|| {
            CliError::failed(i18n::t(
                "no swarm runs recorded yet",
                "запуски роя ещё не записаны",
            ))
        })?,
    };
    request_stop_swarm(&store, &run_id).map_err(CliError::from)?;
    println!(
        "{}",
        if i18n::is_ru() {
            format!("запрошена остановка роя {run_id}")
        } else {
            format!("stop requested for swarm {run_id}")
        }
    );
    Ok(EXIT_OK)
}

fn cmd_swarm(action: SwarmAction) -> CliResult<i32> {
    match action {
        SwarmAction::Plan { goal, recipe, json } => cmd_swarm_plan(&goal, recipe.as_deref(), json),
        SwarmAction::Run {
            goal,
            recipe,
            provider,
            concurrency,
            no_verify,
            no_verify_merges,
            ci,
            json,
            run_id,
        } => cmd_swarm_run(
            &goal,
            recipe.as_deref(),
            &provider,
            concurrency,
            no_verify,
            no_verify_merges,
            ci,
            json,
            run_id,
        ),
        SwarmAction::Status { run, json } => cmd_swarm_status(run.as_deref(), json),
        SwarmAction::Stop { run } => cmd_swarm_stop(run.as_deref()),
        SwarmAction::Recipes => {
            for name in builtin_recipe_names() {
                println!("{name}");
            }
            Ok(EXIT_OK)
        }
    }
}

fn cmd_config(action: ConfigAction) -> CliResult<i32> {
    match action {
        ConfigAction::Export { out } => {
            let config = load_config_for(None)?;
            let text =
                toml::to_string_pretty(&config).map_err(|e| CliError::failed(e.to_string()))?;
            // Secrets never live in AppConfig; redaction is a belt-and-braces guard for comments/raw keys.
            let text = redact_config_secrets(&text);
            match out {
                Some(path) => {
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::write(&path, &text)?;
                    println!(
                        "{} {}",
                        i18n::t("exported configuration to", "конфигурация экспортирована в"),
                        path.display()
                    );
                }
                None => print!("{text}"),
            }
            Ok(EXIT_OK)
        }
        ConfigAction::Import { file } => {
            let text = std::fs::read_to_string(&file).map_err(|e| {
                CliError::failed(if i18n::is_ru() {
                    format!("не удалось прочитать {}: {e}", file.display())
                } else {
                    format!("failed to read {}: {e}", file.display())
                })
            })?;
            let parsed: AppConfig = toml::from_str(&text).map_err(|e| {
                CliError::failed(if i18n::is_ru() {
                    format!("некорректная конфигурация {}: {e}", file.display())
                } else {
                    format!("invalid config {}: {e}", file.display())
                })
            })?;
            parsed
                .validate()
                .map_err(|e| CliError::failed(e.to_string()))?;
            let data_dir = parsed.data_dir();
            std::fs::create_dir_all(&data_dir)?;
            let target = data_dir.join("hive.toml");
            let tmp = data_dir.join(format!(".hive.toml.{}.tmp", std::process::id()));
            std::fs::write(&tmp, &text)?;
            std::fs::rename(&tmp, &target)?;
            println!(
                "{} {}",
                i18n::t("imported configuration to", "конфигурация импортирована в"),
                target.display()
            );
            Ok(EXIT_OK)
        }
        ConfigAction::Path => {
            let config = load_config_for(None)?;
            if i18n::is_ru() {
                println!(
                    "каталог данных: {}\nБД: {}\nконфигурация: {}",
                    config.data_dir().display(),
                    config.db_path().display(),
                    config.data_dir().join("hive.toml").display()
                );
            } else {
                println!(
                    "data_dir: {}\ndb: {}\nconfig: {}",
                    config.data_dir().display(),
                    config.db_path().display(),
                    config.data_dir().join("hive.toml").display()
                );
            }
            Ok(EXIT_OK)
        }
    }
}

fn cmd_mcp(action: McpAction) -> CliResult<i32> {
    let cwd = current_dir()?;
    let config = load_config_for(Some(&cwd))?;
    let store = Store::open(config.db_path())?;
    match action {
        McpAction::List { json: json_out } => {
            hive_core::mcp::sync_mcp_from_config(&store, &config).map_err(CliError::from)?;
            let servers = list_mcp_servers(&store).map_err(CliError::from)?;
            let health = mcp_health_summary(&servers);
            if json_out {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({"servers": servers, "health": health}))?
                );
            } else if servers.is_empty() {
                println!(
                    "{}",
                    i18n::t(
                        "No MCP servers configured. Add [[mcp_servers]] entries in hive.toml.",
                        "MCP-серверы не настроены. Добавьте записи [[mcp_servers]] в hive.toml.",
                    )
                );
            } else {
                for s in &servers {
                    println!(
                        "{:<20} {}={} {}={} {}={} {}={}",
                        s.name,
                        i18n::t("enabled", "включён"),
                        s.enabled,
                        i18n::t("command", "команда"),
                        s.command.clone().unwrap_or_else(|| "-".into()),
                        i18n::t("url", "url"),
                        s.url.clone().unwrap_or_else(|| "-".into()),
                        i18n::t("health", "здоровье"),
                        health
                            .iter()
                            .find(|(n, _)| n == &s.name)
                            .map(|(_, h)| {
                                if *h {
                                    i18n::t("ok", "ок")
                                } else {
                                    i18n::t("missing", "нет")
                                }
                            })
                            .unwrap_or("?")
                    );
                }
            }
            Ok(EXIT_OK)
        }
        McpAction::Remove { name } => {
            let removed =
                hive_core::mcp::remove_mcp_server(&store, &name).map_err(CliError::from)?;
            println!(
                "{}",
                if removed {
                    if i18n::is_ru() {
                        format!("MCP-сервер {name} удалён")
                    } else {
                        format!("removed MCP server {name}")
                    }
                } else if i18n::is_ru() {
                    format!("MCP-сервер {name} не найден")
                } else {
                    format!("MCP server {name} not found")
                }
            );
            Ok(if removed { EXIT_OK } else { EXIT_FAILED })
        }
    }
}

fn cmd_protocol(action: ProtocolAction) -> CliResult<i32> {
    match action {
        ProtocolAction::Version => {
            println!("{}", hive_protocol::PROTOCOL_VERSION);
            Ok(EXIT_OK)
        }
        ProtocolAction::Export { out_dir } => {
            std::fs::create_dir_all(&out_dir)?;
            let schema = hive_protocol::protocol_schema_json();
            let schema_path = out_dir.join("protocol.schema.json");
            let ts_path = out_dir.join("protocol.ts");
            std::fs::write(&schema_path, serde_json::to_string_pretty(&schema)?)?;
            std::fs::write(&ts_path, hive_protocol::typescript_bindings())?;
            println!(
                "{} {} ({}) {} {} ({})",
                i18n::t("exported", "экспортировано"),
                schema_path.display(),
                human_size(std::fs::metadata(&schema_path)?.len()),
                i18n::t("and", "и"),
                ts_path.display(),
                human_size(std::fs::metadata(&ts_path)?.len())
            );
            Ok(EXIT_OK)
        }
    }
}

fn human_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn cmd_completions(shell: ShellArg) -> CliResult<i32> {
    let sh: CompletionShell = match shell {
        ShellArg::Bash => CompletionShell::Bash,
        ShellArg::Zsh => CompletionShell::Zsh,
        ShellArg::Fish => CompletionShell::Fish,
        ShellArg::Powershell => CompletionShell::PowerShell,
    };
    let mut cmd = <Cli as clap::CommandFactory>::command();
    generate(sh, &mut cmd, "hive", &mut io::stdout());
    Ok(EXIT_OK)
}

fn cmd_tui() -> CliResult<i32> {
    let cwd = current_dir()?;
    let config = load_config_for(Some(&cwd))?;
    let store = Store::open(config.db_path())?;
    if let Err(e) = tui::run_tui(&store, &config) {
        return Err(CliError::failed(if i18n::is_ru() {
            format!("TUI недоступен: {e}")
        } else {
            format!("TUI unavailable: {e}")
        }));
    }
    Ok(EXIT_OK)
}

fn cmd_suggest(open: bool, json_out: bool) -> CliResult<i32> {
    let url = suggest::suggestion_url();
    let mut opened = false;
    if open {
        suggest::open_url(&url).map_err(|e| {
            CliError::failed(if i18n::is_ru() {
                format!("не удалось открыть браузер: {e}")
            } else {
                format!("failed to open browser: {e}")
            })
        })?;
        opened = true;
    }
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({"url": url, "opened": opened}))?
        );
    } else if i18n::is_ru() {
        println!("Идеи и сообщения об ошибках: {url}");
        if opened {
            println!("  Открыто в браузере.");
        } else {
            println!("  Запустите с --open, чтобы открыть форму в браузере.");
        }
    } else {
        println!("Feature requests and bug reports: {url}");
        if opened {
            println!("  Opened in the default browser.");
        } else {
            println!("  Re-run with --open to open the form in your browser.");
        }
    }
    Ok(EXIT_OK)
}

fn cmd_update(install: bool, _check: bool, json_out: bool) -> CliResult<i32> {
    if install {
        let result = update::install_update();
        let failed = result.error.is_some();
        if json_out {
            println!("{}", serde_json::to_string_pretty(&result)?);
        } else if i18n::is_ru() {
            ui::print_header(
                "Обновление",
                &format!(
                    "текущая версия {} · последняя {}",
                    result.current,
                    result.latest.as_deref().unwrap_or("неизвестно")
                ),
            );
            if let Some(err) = &result.error {
                println!("  {} {}", ui::fail_badge(), err);
            } else {
                println!(
                    "  {} {}",
                    if result.updated {
                        ui::ok_badge()
                    } else {
                        ui::warn_badge()
                    },
                    result.message
                );
            }
            if result.restart_required {
                println!(
                    "  {}",
                    ui::yellow(
                        "Бинарник будет заменён после выхода процесса — перезапустите hive."
                    )
                );
            }
            if let Some(path) = &result.installed_path {
                println!("  {} {}", ui::muted("путь:"), ui::soft(path));
            }
        } else {
            ui::print_header(
                "Update",
                &format!(
                    "current {} · latest {}",
                    result.current,
                    result.latest.as_deref().unwrap_or("unknown")
                ),
            );
            if let Some(err) = &result.error {
                println!("  {} {}", ui::fail_badge(), err);
            } else {
                println!(
                    "  {} {}",
                    if result.updated {
                        ui::ok_badge()
                    } else {
                        ui::warn_badge()
                    },
                    result.message
                );
            }
            if result.restart_required {
                println!(
                    "  {}",
                    ui::yellow(
                        "The binary will be replaced after this process exits — restart hive."
                    )
                );
            }
            if let Some(path) = &result.installed_path {
                println!("  {} {}", ui::muted("path:"), ui::soft(path));
            }
        }
        return Ok(if failed { EXIT_FAILED } else { EXIT_OK });
    }
    let check = update::check_update();
    if json_out {
        println!("{}", serde_json::to_string_pretty(&check)?);
        return Ok(EXIT_OK);
    }
    if i18n::is_ru() {
        ui::print_header(
            "Обновления",
            "проверка последнего релиза на GitHub (endeprys/hiveroute)",
        );
        println!(
            "  {} {}",
            ui::muted("текущая версия:"),
            ui::bold(&check.current)
        );
        if let Some(err) = &check.error {
            println!("  {} {}", ui::warn_badge(), err);
            println!(
                "  {}",
                ui::muted(
                    "Проверьте сеть или откройте https://github.com/endeprys/hiveroute/releases"
                )
            );
        } else if check.update_available {
            let latest = check.latest.clone().unwrap_or_default();
            println!(
                "  {} {}",
                ui::ok_badge(),
                ui::green(format!("Доступна новая версия {latest}"))
            );
            if let Some(url) = &check.release_url {
                println!("  {} {}", ui::muted("релиз:"), url);
            }
            if let Some(asset) = &check.asset_name {
                println!("  {} {}", ui::muted("файл для вашей платформы:"), asset);
            }
            if let Some(notes) = &check.notes {
                let preview: Vec<String> = notes
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .take(8)
                    .map(|l| ui::truncate(l, 96))
                    .collect();
                if !preview.is_empty() {
                    ui::print_panel("Что нового", &preview);
                }
            }
            println!("  {} hive update --install", ui::muted("Установить:"));
        } else {
            println!(
                "  {} {}",
                ui::ok_badge(),
                ui::green("Установлена последняя версия.")
            );
        }
    } else {
        ui::print_header(
            "Updates",
            "checking the latest GitHub release (endeprys/hiveroute)",
        );
        println!(
            "  {} {}",
            ui::muted("current version:"),
            ui::bold(&check.current)
        );
        if let Some(err) = &check.error {
            println!("  {} {}", ui::warn_badge(), err);
            println!(
                "  {}",
                ui::muted(
                    "Check your network or open https://github.com/endeprys/hiveroute/releases"
                )
            );
        } else if check.update_available {
            let latest = check.latest.clone().unwrap_or_default();
            println!(
                "  {} {}",
                ui::ok_badge(),
                ui::green(format!("New version {latest} is available"))
            );
            if let Some(url) = &check.release_url {
                println!("  {} {}", ui::muted("release:"), url);
            }
            if let Some(asset) = &check.asset_name {
                println!("  {} {}", ui::muted("asset for your platform:"), asset);
            }
            if let Some(notes) = &check.notes {
                let preview: Vec<String> = notes
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .take(8)
                    .map(|l| ui::truncate(l, 96))
                    .collect();
                if !preview.is_empty() {
                    ui::print_panel("What's new", &preview);
                }
            }
            println!("  {} hive update --install", ui::muted("Install:"));
        } else {
            println!(
                "  {} {}",
                ui::ok_badge(),
                ui::green("You are running the latest version.")
            );
        }
    }
    Ok(EXIT_OK)
}

fn cmd_ui(action: UiAction) -> CliResult<i32> {
    match action {
        UiAction::Snapshot { json } => {
            let cwd = current_dir()?;
            let config = load_config_for(Some(&cwd))?;
            let store = Store::open(config.db_path())?;
            let snapshot = ui_snapshot::snapshot_json(&store, &config).map_err(CliError::from)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&snapshot)?);
            } else {
                let projects = snapshot["projects"]
                    .as_array()
                    .map(|a| a.len())
                    .unwrap_or(0);
                let tasks = snapshot["tasks"].as_array().map(|a| a.len()).unwrap_or(0);
                let decisions = snapshot["decisions"]
                    .as_array()
                    .map(|a| a.len())
                    .unwrap_or(0);
                println!(
                    "projects={} tasks={} decisions={} (use --json for the full desktop snapshot)",
                    projects, tasks, decisions
                );
            }
            Ok(EXIT_OK)
        }
    }
}

fn cmd_workspace() -> CliResult<i32> {
    use std::io::IsTerminal;
    // Without an interactive terminal (pipes, CI, tests) print help instead of hanging on raw
    // keyboard input.
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        let mut cmd = Cli::command();
        let _ = cmd.print_help();
        println!();
        return Ok(EXIT_OK);
    }
    let cwd = current_dir()?;
    let config = load_config_for(Some(&cwd))?;
    let store = Store::open(config.db_path())?;
    if let Err(e) = workspace::run_workspace(&store, &config, &cwd) {
        return Err(CliError::failed(if i18n::is_ru() {
            format!("Интерактивный режим недоступен: {e}")
        } else {
            format!("Interactive workspace unavailable: {e}")
        }));
    }
    Ok(EXIT_OK)
}

fn real_main(command: Command) -> CliResult<i32> {
    match command {
        Command::Run(args) => cmd_run(args),
        Command::Doctor { json } => cmd_doctor(json),
        Command::Providers { action, json } => cmd_providers(action, json),
        Command::Limits {
            provider,
            watch,
            interval,
            json,
        } => cmd_limits(&provider, json, watch, interval),
        Command::Stats { json, csv } => cmd_stats(json, csv),
        Command::Eval { json } => cmd_eval(json),
        Command::Explain { turn_id, json } => cmd_explain(&turn_id, json),
        Command::Queue { action } => cmd_queue(action),
        Command::Replay { thread_id, json } => cmd_replay(&thread_id, json),
        Command::Thread { action } => cmd_thread(action),
        Command::Attach { file, dir, json } => cmd_attach(&file, dir.as_ref(), json),
        Command::Swarm { action } => cmd_swarm(action),
        Command::Config { action } => cmd_config(action),
        Command::Mcp { action } => cmd_mcp(action),
        Command::Protocol { action } => cmd_protocol(action),
        Command::Completions { shell } => cmd_completions(shell),
        Command::Tui => cmd_tui(),
        Command::Suggest { open, json } => cmd_suggest(open, json),
        Command::Update {
            check,
            install,
            json,
        } => cmd_update(install, check, json),
        Command::Ui { action } => cmd_ui(action),
    }
}

fn main() {
    let cli = Cli::parse();
    i18n::set_cli_lang(cli.lang.as_deref());
    let result = match cli.command {
        Some(command) => real_main(command),
        None => cmd_workspace(),
    };
    match result {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("{} {}", i18n::t("error:", "ошибка:"), e.message);
            std::process::exit(e.code);
        }
    }
}
