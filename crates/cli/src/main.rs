//! `hive` — HiveRoute command line interface and TUI.

mod tui;

use clap::{Args, Parser, Subcommand, ValueEnum};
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
    discovery, AcpProvider, AcpProviderConfig, AuthState, ClaudeCodeProvider, CliAgentConfig,
    CodexProvider, CodexProviderConfig, FakeBehavior, FakeProvider, FakeScript,
    OpenAiCompatConfig as CompatProviderConfig, OpenAiCompatProvider, OpenCodeProvider, Provider,
};
use serde_json::{json, Value};
use std::io::{self, Write};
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
#[command(name = "hive", version, about = "HiveRoute — local-first swarm orchestrator with explainable model routing", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Command,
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
    /// List provider availability and runtime model catalogs
    Providers {
        #[arg(long)]
        json: bool,
    },
    /// Show current rate-limit windows (5h = 300 min, weekly = 10080 min)
    Limits {
        #[arg(long, default_value = "codex")]
        provider: String,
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
    /// Interactive TUI dashboard
    Tui,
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
        eprintln!();
        eprintln!(
            "Approval requested: kind={} risk={:?} policy={:?}",
            prompt.kind.as_str(),
            prompt.risk,
            prompt.policy_action
        );
        eprintln!("  {}", prompt.summary);
        if let Some(cmd) = &prompt.command {
            eprintln!("  command: {cmd}");
        }
        eprintln!("  reason: {}", prompt.policy_reason);
        if let Some(diff) = &prompt.diff {
            if !diff.trim().is_empty() {
                eprintln!("  diff:\n{}", diff.chars().take(2000).collect::<String>());
            }
        }
        eprint!("Allow? [y]es / [N]o / [s]ession: ");
        let _ = io::stderr().flush();
        let mut line = String::new();
        if io::stdin().read_line(&mut line).is_err() {
            return hive_providers::ApprovalDecision::Deny;
        }
        match line.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => hive_providers::ApprovalDecision::Allow,
            "s" | "session" => hive_providers::ApprovalDecision::AllowForSession,
            _ => hive_providers::ApprovalDecision::Deny,
        }
    }
}

fn current_dir() -> CliResult<PathBuf> {
    std::env::current_dir()
        .map_err(|e| CliError::failed(format!("cannot determine current directory: {e}")))
}

fn project_dir(dir: Option<&PathBuf>) -> CliResult<PathBuf> {
    let p = match dir {
        Some(d) => d.clone(),
        None => current_dir()?,
    };
    if !p.is_dir() {
        return Err(CliError::env(format!(
            "project directory does not exist: {}",
            p.display()
        )));
    }
    match std::fs::canonicalize(&p) {
        Ok(c) => Ok(c),
        Err(_) => Ok(p),
    }
}

fn load_config_for(dir: Option<&Path>) -> CliResult<AppConfig> {
    AppConfig::load(dir).map_err(CliError::from)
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
    let mut reg = ProviderRegistry::new();
    let register_codex = |reg: &mut ProviderRegistry| -> CliResult<()> {
        let detection = discovery::detect_codex();
        if !detection.installed {
            return Err(CliError::env(
                "Codex CLI was not found. Install it and run `codex login`, or use `--provider fake` for an offline demo.",
            ));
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
                return Err(CliError::env(
                    "Codex is not logged in. Run `codex login` (official login) and retry, or use `--provider fake`.",
                ));
            }
            AuthState::Unknown(msg) => {
                return Err(CliError::env(format!(
                    "Could not determine Codex login state: {msg}. Run `hive doctor` for details."
                )));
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
                    "rate_limit" => provider.with_script(FakeScript::new([FakeBehavior::RateLimit])),
                    "fail" => provider.with_behavior(FakeBehavior::Fail("fake provider failure".into())),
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
            if count == 0 {
                return Err(CliError::env(format!(
                    "No usable provider found ({}). Use `--provider fake` for an offline demo or configure [providers.openai_compat] / a local endpoint.",
                    notes.join("; ")
                )));
            }
            Ok((reg, None))
        }
        "local" => {
            if register_discovered_local(&mut reg, config)? == 0 {
                return Err(CliError::env(
                    "No local OpenAI-compatible endpoint is listening on 127.0.0.1:11434, :1234 or :8080.",
                ));
            }
            let pin = if reg.len() == 1 { reg.ids().into_iter().next() } else { None };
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
                        CliError::env(format!(
                            "No enabled [providers.openai_compat] entry named {name:?}."
                        ))
                    })?;
                register_openai_compat(&mut reg, config, entry)?;
                Ok((reg, Some(other.to_string())))
            } else {
                let name = other.trim_start_matches("local:");
                let (_, port, open) = hive_providers::probe_local_endpoints(Duration::from_millis(120))
                    .into_iter()
                    .find(|(n, _, _)| n == name)
                    .ok_or_else(|| CliError::env(format!("Unknown local provider {name:?}.")))?;
                if !open {
                    return Err(CliError::env(format!(
                        "Local endpoint {name} is not listening on port {port}."
                    )));
                }
                let id = other.to_string();
                let mut pcfg = CompatProviderConfig::local(format!("http://127.0.0.1:{port}/v1"), id.clone());
                pcfg.request_timeout = Duration::from_secs(config.router.turn_timeout_secs.clamp(5, 120));
                reg.register(Box::new(OpenAiCompatProvider::new(pcfg)))
                    .map_err(CliError::from)?;
                Ok((reg, Some(id)))
            }
        }
        "opencode" => {
            let cfg = CliAgentConfig::opencode();
            if !discovery::detect_command(&cfg.command).installed {
                return Err(CliError::env(
                    "OpenCode CLI not found. Install it and run `opencode auth login`.",
                ));
            }
            reg.register(Box::new(OpenCodeProvider::new(cfg)))
                .map_err(CliError::from)?;
            Ok((reg, Some("opencode".into())))
        }
        "claude-code" | "claude" => {
            let cfg = CliAgentConfig::claude_code();
            if !discovery::detect_command(&cfg.command).installed {
                return Err(CliError::env(
                    "Claude Code CLI not found. Install it and run `claude` login once.",
                ));
            }
            reg.register(Box::new(ClaudeCodeProvider::new(cfg)))
                .map_err(CliError::from)?;
            Ok((reg, Some("claude-code".into())))
        }
        other if other.starts_with("acp:") => {
            let name = other.trim_start_matches("acp:");
            let entry = config
                .providers
                .acp
                .iter()
                .find(|p| p.name == name && p.enabled && !p.command.is_empty())
                .ok_or_else(|| {
                    CliError::env(format!(
                        "No enabled [providers.acp] entry named {name:?} with a command."
                    ))
                })?;
            let id = other.to_string();
            let mut cfg = AcpProviderConfig::new(entry.command.iter().cloned());
            cfg.request_timeout = Duration::from_secs(config.router.event_timeout_secs.clamp(5, 60));
            reg.register(Box::new(AcpProvider::new(id.clone(), cfg)))
                .map_err(CliError::from)?;
            Ok((reg, Some(id)))
        }
        other => Err(CliError::env(format!(
            "Provider {other:?} is not available. Use `--provider auto`, `fake`, `codex`, `opencode`, `claude-code`, `local`, `openai-compat:<name>`, `local:<name>` or `acp:<name>`."
        ))),
    }
}

fn print_run_report(report: &RunReport) {
    for (i, tr) in report.turns.iter().enumerate() {
        if i > 0 {
            println!("---");
        }
        println!(
            "turn {}: {} / {}  effort={}  tier={}  status={}",
            tr.turn.id,
            tr.turn.provider,
            tr.turn.model,
            tr.turn.effort,
            tr.turn.tier,
            tr.turn.status
        );
        if let Some(d) = &tr.decision {
            println!(
                "  routing: {:.0}% confidence, est {:.2}% (range {:.2}–{:.2}%) — {}",
                d.confidence * 100.0,
                d.est_cost.expected_pct,
                d.est_cost.low_pct,
                d.est_cost.high_pct,
                d.reason
            );
            if !d.alternatives.is_empty() {
                let alt: Vec<String> = d
                    .alternatives
                    .iter()
                    .map(|a| format!("{}/{} {} ({:.1})", a.provider, a.model, a.tier, a.score))
                    .collect();
                println!("  alternatives: {}", alt.join(", "));
            }
        }
        if !tr.response.trim().is_empty() {
            println!("  response: {}", tr.response.trim());
        }
        if let Some(vs) = &tr.verification {
            for v in vs {
                println!("  verify [{}] {} — {}", v.status, v.name, v.summary);
            }
        }
    }
    if !report.approvals.is_empty() {
        println!("approvals:");
        for a in &report.approvals {
            println!(
                "  - {} [{} risk={}]: {}",
                a.kind, a.decision, a.risk, a.summary
            );
        }
    }
    if let Some(sw) = &report.switched_to {
        println!(
            "switched to {} — {}",
            sw,
            report.switch_reason.clone().unwrap_or_default()
        );
    }
    if report.ok {
        println!("result: done");
    } else {
        println!(
            "result: {} — {}",
            report.status,
            report.error.clone().unwrap_or_default()
        );
    }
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
    let mut opts = RunOptions::new(&root, goal);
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
    let report = if args.ci {
        run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals)?
    } else {
        run_task(&store, &config, &reg, &opts, &mut HumanApprovalHandler)?
    };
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
        println!(
            "HiveRoute doctor — v{} (protocol v{})",
            env!("CARGO_PKG_VERSION"),
            hive_protocol::PROTOCOL_VERSION
        );
        println!("data dir: {}", config.data_dir().display());
        println!("database: {}", config.db_path().display());
        for c in &checks {
            let st = c["status"].as_str().unwrap_or("?");
            let icon = match st {
                "ok" => "OK  ",
                "warn" => "WARN",
                _ => "FAIL",
            };
            println!(
                "[{icon}] {:<24} {}",
                c["name"].as_str().unwrap_or(""),
                c["detail"].as_str().unwrap_or("")
            );
        }
        if warnings > 0 || failures > 0 {
            println!("\nNext steps: see warnings above; `hive run --provider fake \"...\"` works offline without Codex.");
        }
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

fn cmd_providers(json_out: bool) -> CliResult<i32> {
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
        for item in &list {
            let id = item["id"].as_str().unwrap_or("?");
            let kind = item["kind"].as_str().unwrap_or("?");
            let installed = item["installed"].as_bool().unwrap_or(false);
            let version = item["version"].as_str().unwrap_or("");
            let path = item["path"].as_str().unwrap_or("");
            println!(
                "{:<28} {:<18} {} {:<18} {}",
                id,
                kind,
                if installed { "yes" } else { "no " },
                version,
                path
            );
        }
    }
    Ok(EXIT_OK)
}

fn cmd_limits(provider: &str, json_out: bool) -> CliResult<i32> {
    let usage = match provider {
        "fake" => {
            let mut p = FakeProvider::new("fake");
            p.usage()?
        }
        "codex" | "auto" => {
            let det = discovery::detect_codex();
            if !det.installed {
                return Err(CliError::env(
                    "Codex CLI not found; run `hive doctor` or `--provider fake`.",
                ));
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
            return Err(CliError::env(format!(
                "Unsupported provider for limits: {other}"
            )))
        }
    };
    if json_out {
        println!("{}", serde_json::to_string_pretty(&usage)?);
    } else if !usage.available {
        println!(
            "Limits unavailable: {}",
            usage
                .note
                .clone()
                .unwrap_or_else(|| "provider does not expose limits".into())
        );
    } else if usage.limits.is_empty() {
        println!("Limits available, but the provider reported no windows (this is normal, not exhaustion).");
    } else {
        let mut limits = usage.limits.clone();
        limits.sort_by_key(|a| a.window_mins);
        for w in &limits {
            let label = match w.window_mins {
                Some(300) => "5-hour window (300 min)".to_string(),
                Some(10_080) => "weekly window (10080 min)".to_string(),
                Some(m) => format!("window {m} min"),
                None => "window (duration unknown)".to_string(),
            };
            let reset = w
                .resets_at_unix
                .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
                .map(|dt| dt.to_rfc3339())
                .unwrap_or_else(|| "unknown".into());
            println!(
                "{label}: used {:.1}% / remaining {:.1}% / resets {reset}",
                w.used_pct, w.remaining_pct
            );
        }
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
        println!("Model statistics (turns by model × tier × task type)");
        if report.model_stats.is_empty() {
            println!("  (no turns recorded yet)");
        } else {
            println!(
                "{:<10} {:<16} {:<7} {:<10} {:>5} {:>8} {:>10} {:>10}",
                "provider",
                "model",
                "tier",
                "task_type",
                "turns",
                "success",
                "avg_cost%",
                "total_cost%"
            );
            for s in &report.model_stats {
                println!(
                    "{:<10} {:<16} {:<7} {:<10} {:>5} {:>7.0}% {:>10.2} {:>10.2}",
                    s.provider,
                    s.model,
                    s.tier,
                    s.task_type,
                    s.turns,
                    s.success_rate * 100.0,
                    s.avg_cost_pct,
                    s.total_cost_pct
                );
            }
        }
        let sv = &report.savings;
        println!();
        println!("Savings vs always-high: saved {:.2}% across {} of {} turns with cost data ({} measured, {} estimated; coverage {:.0}%)",
            sv.saved_pct, sv.turns_with_cost_data, sv.total_turns, sv.measured_turns, sv.estimated_turns, sv.coverage_ratio * 100.0);
        println!("Methodology: {}", sv.methodology);
    }
    Ok(EXIT_OK)
}

fn cmd_eval(json_out: bool) -> CliResult<i32> {
    let dir = fixtures_dir()
        .map(|f| f.join("tasks"))
        .ok_or_else(|| CliError::env("fixtures/tasks not found; set HIVE_FIXTURES_DIR"))?;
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
        println!(
            "Rule classifier eval on {} labeled tasks ({} traps)",
            report.total, report.trap_total
        );
        println!(
            "  complexity exact:     {:.1}%",
            report.complexity_exact * 100.0
        );
        println!(
            "  complexity within 1:  {:.1}%",
            report.complexity_within_one * 100.0
        );
        println!(
            "  deep-reasoning acc.:  {:.1}%",
            report.deep_accuracy * 100.0
        );
        println!(
            "  task type accuracy:   {:.1}%",
            report.task_type_accuracy * 100.0
        );
        println!(
            "  traps passed:         {}/{}",
            report.trap_passed, report.trap_total
        );
        println!(
            "  thresholds:           {}",
            if passed { "PASS" } else { "FAIL" }
        );
        for f in report.failures.iter().take(12) {
            println!(
                "  miss {} [{}]: expected {} got {}",
                f.id, f.field, f.expected, f.actual
            );
        }
    }
    Ok(if passed { EXIT_OK } else { EXIT_FAILED })
}

fn cmd_explain(turn_id: &str, json_out: bool) -> CliResult<i32> {
    let config = load_config_for(None)?;
    let store = Store::open(config.db_path())?;
    let decision = match store.get_router_decision_json(turn_id) {
        Ok(d) => d,
        Err(hive_core::CoreError::NotFound(_)) => {
            return Err(CliError::failed(format!("turn {turn_id} not found")))
        }
        Err(e) => return Err(CliError::from(e)),
    };
    if json_out {
        println!("{}", serde_json::to_string_pretty(&decision)?);
    } else {
        println!("Router decision for turn {turn_id}");
        println!(
            "  provider/model: {} / {}",
            decision["provider"].as_str().unwrap_or("?"),
            decision["model"].as_str().unwrap_or("?")
        );
        println!(
            "  effort/tier:    {} / {}",
            decision["effort"].as_str().unwrap_or("?"),
            decision["tier"].as_str().unwrap_or("?")
        );
        println!(
            "  reason:         {}",
            decision["reason"].as_str().unwrap_or("?")
        );
        println!(
            "  confidence:     {:.2}",
            decision["confidence"].as_f64().unwrap_or(0.0)
        );
        println!(
            "  estimated cost: expected {:.2}% (range {:.2}–{:.2}%)",
            decision["estCost"]["expectedPct"].as_f64().unwrap_or(0.0),
            decision["estCost"]["lowPct"].as_f64().unwrap_or(0.0),
            decision["estCost"]["highPct"].as_f64().unwrap_or(0.0)
        );
        if let Some(alts) = decision["alternatives"].as_array() {
            if !alts.is_empty() {
                println!("  alternatives:");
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
            println!("  rules fired:");
            for r in rules {
                println!(
                    "    - {}: {}",
                    r["rule"].as_str().unwrap_or(""),
                    r["detail"].as_str().unwrap_or("")
                );
            }
        }
        if let Some(cands) = decision["trace"]["candidates"].as_array() {
            println!("  candidate scores:");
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
        println!("  limits at decision: tightest_remaining={:.1}% pressure={:.2} reserve={} critical={} hard_stop={}",
            trace["tightestRemainingPct"].as_f64().unwrap_or(100.0), trace["limitPressure"].as_f64().unwrap_or(0.0),
            trace["reserveActive"].as_bool().unwrap_or(false), trace["critical"].as_bool().unwrap_or(false), trace["hardStop"].as_bool().unwrap_or(false));
        if let Some(h) = trace.get("hysteresis").filter(|h| !h.is_null()) {
            println!("  hysteresis: kept_current={} current_score={:.2} challenger_score={:.2} margin={:.2}",
                h["keptCurrent"].as_bool().unwrap_or(false), h["currentScore"].as_f64().unwrap_or(0.0), h["challengerScore"].as_f64().unwrap_or(0.0), h["margin"].as_f64().unwrap_or(0.0));
        }
        println!(
            "  bandit: fired={} reason={}",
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
                println!("Queue is empty.");
            } else {
                for j in &jobs {
                    println!(
                        "{} task={} status={} due_at={} reason={}",
                        j.id,
                        j.task_id,
                        j.status,
                        j.due_at_unix
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "-".into()),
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
                    println!("No due jobs (now={now_unix}).");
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
                        "job {} task {} -> {}",
                        e["job"].as_str().unwrap_or(""),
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
                println!("No projects yet. Run `hive run --provider fake \"...\"` first.");
            } else {
                for entry in &out {
                    println!(
                        "project {} — {}",
                        entry["project"]["id"].as_str().unwrap_or(""),
                        entry["project"]["rootPath"].as_str().unwrap_or("")
                    );
                    for t in entry["threads"].as_array().cloned().unwrap_or_default() {
                        println!(
                            "  thread {}  {:<40} provider={} model={} status={}",
                            t["id"].as_str().unwrap_or(""),
                            t["title"].as_str().unwrap_or(""),
                            t["provider"].as_str().unwrap_or("-"),
                            t["model"].as_str().unwrap_or("-"),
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
                    "thread {} — {} (provider={} model={} status={})",
                    thread.id,
                    thread.title,
                    thread.provider.clone().unwrap_or_else(|| "-".into()),
                    thread.model.clone().unwrap_or_else(|| "-".into()),
                    thread.status
                );
                for t in &turns {
                    println!(
                        "  turn {} [{}] {}/{} effort={} tier={} status={} cost={:.2}% tokens={}",
                        t.id,
                        t.task_type,
                        t.provider,
                        t.model,
                        t.effort,
                        t.tier,
                        t.status,
                        t.cost_pct,
                        t.tokens
                    );
                }
                if turns.is_empty() {
                    println!("  (no turns recorded)");
                }
                println!("  events: {}", events.len());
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
        if let Some(w) = &stored.secret_warning {
            println!("WARNING: {w}");
        }
    }
    Ok(EXIT_OK)
}

fn print_swarm_report(report: &SwarmReport) {
    println!("swarm {} — {}", report.run_id, report.status);
    println!("goal: {}", report.goal);
    if let Some(recipe) = &report.recipe {
        println!("recipe: {recipe}");
    }
    println!(
        "estimated cost: {:.2}–{:.2}% of weekly limits; critical path: {}",
        report.est_low_pct,
        report.est_high_pct,
        report.critical_path.join(" → ")
    );
    println!(
        "integration branch: {}",
        report
            .integration_branch
            .clone()
            .unwrap_or_else(|| "(non-git temp copies)".into())
    );
    for t in &report.tasks {
        println!(
            "  [{:<9}] {:<16} {:<10} {:<28} {}{}",
            t.status,
            t.task_id,
            t.role,
            format!(
                "{} / {}",
                t.provider.clone().unwrap_or_else(|| "-".into()),
                t.model.clone().unwrap_or_else(|| "-".into())
            ),
            t.summary
                .clone()
                .map(|s| s.chars().take(70).collect::<String>())
                .unwrap_or_default(),
            t.error
                .clone()
                .map(|e| format!(" error={e}"))
                .unwrap_or_default()
        );
    }
    if !report.merges.is_empty() {
        println!("merges:");
        for m in &report.merges {
            println!(
                "  - {} {} attempt={} {}{}",
                m.task_id,
                m.branch,
                m.attempt,
                format!("{:?}", m.status).to_lowercase(),
                m.error
                    .clone()
                    .map(|e| format!(" ({e})"))
                    .unwrap_or_default()
            );
        }
    }
    println!("blackboard facts: {}", report.blackboard.len());
    if let Some(err) = &report.error {
        println!("error: {err}");
    }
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
        println!(
            "Swarm plan ({} tasks, recipe={})",
            dag.tasks().len(),
            recipe.unwrap_or("generic")
        );
        println!(
            "estimated weekly-limit cost: {:.2}–{:.2}%",
            est.total_low_pct, est.total_high_pct
        );
        println!("critical path: {}", est.critical_path.join(" → "));
        for t in &est.tasks {
            println!(
                "  {:<12} {:<10} tier={:<6} {:.2}–{:.2}% deps=[{}] claims=[{}]  {}",
                t.id,
                t.role.as_str(),
                t.tier,
                t.est_low_pct,
                t.est_high_pct,
                t.deps.join(","),
                t.claimed_files.join(","),
                t.title
            );
        }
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
    let report = run_swarm(&store, &config, &reg, &opts, handler).map_err(CliError::from)?;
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
        None => store
            .latest_swarm_run_id()?
            .ok_or_else(|| CliError::failed("no swarm runs recorded yet"))?,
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
        None => store
            .latest_swarm_run_id()?
            .ok_or_else(|| CliError::failed("no swarm runs recorded yet"))?,
    };
    request_stop_swarm(&store, &run_id).map_err(CliError::from)?;
    println!("stop requested for swarm {run_id}");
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
                    println!("exported configuration to {}", path.display());
                }
                None => print!("{text}"),
            }
            Ok(EXIT_OK)
        }
        ConfigAction::Import { file } => {
            let text = std::fs::read_to_string(&file)
                .map_err(|e| CliError::failed(format!("failed to read {}: {e}", file.display())))?;
            let parsed: AppConfig = toml::from_str(&text)
                .map_err(|e| CliError::failed(format!("invalid config {}: {e}", file.display())))?;
            parsed
                .validate()
                .map_err(|e| CliError::failed(e.to_string()))?;
            let data_dir = parsed.data_dir();
            std::fs::create_dir_all(&data_dir)?;
            let target = data_dir.join("hive.toml");
            let tmp = data_dir.join(format!(".hive.toml.{}.tmp", std::process::id()));
            std::fs::write(&tmp, &text)?;
            std::fs::rename(&tmp, &target)?;
            println!("imported configuration to {}", target.display());
            Ok(EXIT_OK)
        }
        ConfigAction::Path => {
            let config = load_config_for(None)?;
            println!(
                "data_dir: {}\ndb: {}\nconfig: {}",
                config.data_dir().display(),
                config.db_path().display(),
                config.data_dir().join("hive.toml").display()
            );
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
                println!("No MCP servers configured. Add [[mcp_servers]] entries in hive.toml.");
            } else {
                for s in &servers {
                    println!(
                        "{:<20} enabled={} command={} url={} health={}",
                        s.name,
                        s.enabled,
                        s.command.clone().unwrap_or_else(|| "-".into()),
                        s.url.clone().unwrap_or_else(|| "-".into()),
                        health
                            .iter()
                            .find(|(n, _)| n == &s.name)
                            .map(|(_, h)| if *h { "ok" } else { "missing" })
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
                    format!("removed MCP server {name}")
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
                "exported {} ({}) and {} ({})",
                schema_path.display(),
                human_size(std::fs::metadata(&schema_path)?.len()),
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
        return Err(CliError::failed(format!("TUI unavailable: {e}")));
    }
    Ok(EXIT_OK)
}

fn real_main(cli: Cli) -> CliResult<i32> {
    match cli.command {
        Command::Run(args) => cmd_run(args),
        Command::Doctor { json } => cmd_doctor(json),
        Command::Providers { json } => cmd_providers(json),
        Command::Limits { provider, json } => cmd_limits(&provider, json),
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
    }
}

fn main() {
    let cli = Cli::parse();
    match real_main(cli) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("error: {}", e.message);
            std::process::exit(e.code);
        }
    }
}
