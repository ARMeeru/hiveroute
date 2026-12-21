//! Configuration (`hive.toml`) and data directory resolution.

use crate::error::CoreError;
use hive_router::{FallbackStep, RouterPolicy, RoutingMode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RouterSettings {
    pub mode: RoutingMode,
    pub low_limit_pct: f64,
    pub critical_limit_pct: f64,
    pub reserve_pct: f64,
    pub hard_stop_pct: f64,
    pub overkill_penalty: f64,
    pub cost_weight: f64,
    pub quality_weight: f64,
    pub cache_switch_penalty: f64,
    pub hysteresis_margin: f64,
    pub large_context_tokens: u64,
    pub max_escalations: u8,
    pub bandit_enabled: bool,
    pub bandit_min_samples: u64,
    pub exploration_rate: f64,
    pub allow_paid_api: bool,
    pub fallback_steps: Vec<FallbackStep>,
    pub event_timeout_secs: u64,
    pub turn_timeout_secs: u64,
    /// Estimated weekly-limit cost percentage per task for [micro, low, medium, high].
    pub cost_pct_by_tier: [f64; 4],
    pub classifier_local_enabled: bool,
    pub classifier_timeout_ms: u64,
    pub classifier_base_url: Option<String>,
    pub classifier_model: Option<String>,
}

impl Default for RouterSettings {
    fn default() -> Self {
        Self {
            mode: RoutingMode::Balanced,
            low_limit_pct: 30.0,
            critical_limit_pct: 10.0,
            reserve_pct: 15.0,
            hard_stop_pct: 2.0,
            overkill_penalty: 4.0,
            cost_weight: 1.0,
            quality_weight: 10.0,
            cache_switch_penalty: 8.0,
            hysteresis_margin: 6.0,
            large_context_tokens: 100_000,
            max_escalations: 2,
            bandit_enabled: true,
            bandit_min_samples: 20,
            exploration_rate: 0.05,
            allow_paid_api: false,
            fallback_steps: vec![
                FallbackStep::Tier {
                    tier: hive_router::Tier::Medium,
                    effort: None,
                },
                FallbackStep::Tier {
                    tier: hive_router::Tier::Low,
                    effort: None,
                },
                FallbackStep::Local { min_strength: 2 },
                FallbackStep::PaidApi {
                    require_user_allow: true,
                },
            ],
            event_timeout_secs: 60,
            turn_timeout_secs: 600,
            cost_pct_by_tier: [0.6, 1.5, 3.0, 6.0],
            classifier_local_enabled: false,
            classifier_timeout_ms: 800,
            classifier_base_url: None,
            classifier_model: None,
        }
    }
}

impl RouterSettings {
    pub fn policy(&self) -> RouterPolicy {
        RouterPolicy {
            low_limit_pct: self.low_limit_pct,
            critical_limit_pct: self.critical_limit_pct,
            reserve_pct: self.reserve_pct,
            hard_stop_pct: self.hard_stop_pct,
            overkill_penalty: self.overkill_penalty,
            cost_weight: self.cost_weight,
            quality_weight: self.quality_weight,
            cache_switch_penalty: self.cache_switch_penalty,
            hysteresis_margin: self.hysteresis_margin,
            large_context_tokens: self.large_context_tokens,
            max_escalations: self.max_escalations,
            bandit_enabled: self.bandit_enabled,
            bandit_min_samples: self.bandit_min_samples,
            exploration_rate: self.exploration_rate,
            allow_paid_api: self.allow_paid_api,
        }
    }

    pub fn validate(&self) -> Result<(), CoreError> {
        self.policy()
            .validate()
            .map_err(|e| CoreError::Config(format!("[router]: {e}")))?;
        if self.max_escalations > 5 {
            return Err(CoreError::Config(
                "[router] max_escalations must be <= 5".into(),
            ));
        }
        if self
            .cost_pct_by_tier
            .iter()
            .any(|c| !c.is_finite() || *c < 0.0)
        {
            return Err(CoreError::Config(
                "[router] cost_pct_by_tier must contain finite non-negative numbers".into(),
            ));
        }
        if self.exploration_rate < 0.0 || self.exploration_rate > 0.05 + 1e-9 {
            return Err(CoreError::Config(
                "[router] exploration_rate is capped at 0.05 by policy".into(),
            ));
        }
        if self.fallback_steps.is_empty() {
            return Err(CoreError::Config(
                "[router] fallback_steps must not be empty".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SecuritySettings {
    /// read-only | workspace-write | full-access
    pub profile: String,
    /// deny | allowlist
    pub network_policy: String,
    pub allow_hosts: Vec<String>,
    pub command_deny: Vec<String>,
    pub command_ask: Vec<String>,
    pub command_allow: Vec<String>,
    pub block_on_secret: bool,
    pub session_allow_secs: u64,
    /// When false (default), every provider approval request is decided explicitly by the
    /// handler (or denied in non-interactive mode); policy Allow does not auto-accept.
    pub auto_allow_policy_allowed: bool,
}

impl Default for SecuritySettings {
    fn default() -> Self {
        Self {
            profile: "workspace-write".into(),
            network_policy: "deny".into(),
            allow_hosts: Vec::new(),
            command_deny: Vec::new(),
            command_ask: Vec::new(),
            command_allow: Vec::new(),
            block_on_secret: true,
            session_allow_secs: 1800,
            auto_allow_policy_allowed: false,
        }
    }
}

impl SecuritySettings {
    pub fn validate(&self) -> Result<(), CoreError> {
        match self.profile.as_str() {
            "read-only" | "workspace-write" | "full-access" => {}
            other => {
                return Err(CoreError::Config(format!(
                    "[security] unknown profile {other:?} (expected read-only, workspace-write or full-access)"
                )))
            }
        }
        match self.network_policy.as_str() {
            "deny" | "allowlist" => {}
            other => {
                return Err(CoreError::Config(format!(
                    "[security] unknown network_policy {other:?} (expected deny or allowlist)"
                )))
            }
        }
        // Validate regex patterns early with a clear error.
        hive_security::CommandPolicy::from_config(
            &self.command_deny,
            &self.command_ask,
            &self.command_allow,
        )
        .map_err(|e| CoreError::Config(format!("[security] {e}")))?;
        if self.session_allow_secs == 0 || self.session_allow_secs > 86_400 {
            return Err(CoreError::Config(
                "[security] session_allow_secs must be in 1..=86400".into(),
            ));
        }
        Ok(())
    }

    pub fn workspace_write(&self) -> bool {
        self.profile != "read-only"
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HooksConfig {
    pub pre_task: Vec<String>,
    pub post_turn: Vec<String>,
    pub on_failure: Vec<String>,
    pub on_limit: Vec<String>,
    pub on_switch: Vec<String>,
    pub timeout_secs: u64,
}

impl HooksConfig {
    pub fn timeout(&self) -> u64 {
        if self.timeout_secs == 0 {
            30
        } else {
            self.timeout_secs
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RoleConfig {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permissions: Option<String>,
    pub instructions: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenAiCompatConfig {
    pub name: String,
    pub base_url: String,
    /// Name of the key in the OS credential store (never the key itself).
    pub credential_key: Option<String>,
    pub paid_api: bool,
    pub enabled: bool,
    pub models: Vec<String>,
}

impl Default for OpenAiCompatConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            base_url: String::new(),
            credential_key: None,
            paid_api: false,
            enabled: true,
            models: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AcpConfig {
    pub name: String,
    pub command: Vec<String>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CodexProfileConfig {
    pub name: String,
    pub codex_home: Option<PathBuf>,
    pub command: Option<PathBuf>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProvidersSettings {
    /// When set, limit runs to these exact models on the specified native CLIs.
    pub subscription_models: Option<BTreeMap<String, Vec<String>>>,
    pub codex_profiles: Vec<CodexProfileConfig>,
    pub openai_compat: Vec<OpenAiCompatConfig>,
    pub acp: Vec<AcpConfig>,
    pub local_concurrency: usize,
    pub local_idle_unload_secs: u64,
    pub local_benchmark_on_connect: bool,
    pub dnd_on_battery: bool,
    pub dnd_fullscreen: bool,
}

impl Default for ProvidersSettings {
    fn default() -> Self {
        Self {
            subscription_models: None,
            codex_profiles: Vec::new(),
            openai_compat: Vec::new(),
            acp: Vec::new(),
            local_concurrency: 1,
            local_idle_unload_secs: 900,
            local_benchmark_on_connect: true,
            dnd_on_battery: true,
            dnd_fullscreen: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VerificationConfig {
    pub auto_detect: bool,
    pub commands: Vec<String>,
    pub timeout_secs: u64,
}

impl Default for VerificationConfig {
    fn default() -> Self {
        Self {
            auto_detect: true,
            commands: Vec::new(),
            timeout_secs: 300,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ResourcesConfig {
    pub concurrency: usize,
    pub subscription_concurrency: usize,
    pub local_concurrency: usize,
    pub enable_dnd_pause: bool,
}

impl Default for ResourcesConfig {
    fn default() -> Self {
        Self {
            concurrency: 3,
            subscription_concurrency: 2,
            local_concurrency: 1,
            enable_dnd_pause: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct QueueConfig {
    pub low_watermark_pct: f64,
    pub jitter_secs: u64,
}

impl Default for QueueConfig {
    fn default() -> Self {
        Self {
            low_watermark_pct: 30.0,
            jitter_secs: 30,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    /// dark | light | system
    pub theme: String,
    /// en | ru
    pub language: String,
    pub notifications: bool,
    pub tray: bool,
    pub onboarding_complete: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: "light".into(),
            language: "en".into(),
            notifications: true,
            tray: true,
            onboarding_complete: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServerConfig {
    pub name: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub enabled: bool,
    pub projects: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub data_dir: Option<PathBuf>,
    pub default_project: Option<PathBuf>,
    pub router: RouterSettings,
    pub security: SecuritySettings,
    pub hooks: HooksConfig,
    pub roles: BTreeMap<String, RoleConfig>,
    pub providers: ProvidersSettings,
    pub verification: VerificationConfig,
    pub resources: ResourcesConfig,
    pub queue: QueueConfig,
    pub ui: UiConfig,
    pub mcp_servers: Vec<McpServerConfig>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let mut roles = BTreeMap::new();
        let read_only = RoleConfig {
            permissions: Some("read-only".into()),
            ..Default::default()
        };
        let workspace = RoleConfig {
            permissions: Some("workspace-write".into()),
            ..Default::default()
        };
        roles.insert("planner".into(), read_only.clone());
        roles.insert("explorer".into(), read_only.clone());
        roles.insert("reviewer".into(), read_only);
        roles.insert("coder".into(), workspace.clone());
        roles.insert("tester".into(), workspace.clone());
        roles.insert("doc-writer".into(), workspace.clone());
        roles.insert("integrator".into(), workspace);
        Self {
            data_dir: None,
            default_project: None,
            router: RouterSettings::default(),
            security: SecuritySettings::default(),
            hooks: HooksConfig::default(),
            roles,
            providers: ProvidersSettings::default(),
            verification: VerificationConfig::default(),
            resources: ResourcesConfig::default(),
            queue: QueueConfig::default(),
            ui: UiConfig::default(),
            mcp_servers: Vec::new(),
        }
    }
}

impl AppConfig {
    pub fn validate(&self) -> Result<(), CoreError> {
        self.router.validate()?;
        self.security.validate()?;
        if let Some(pool) = &self.providers.subscription_models {
            if pool.is_empty()
                || pool.iter().any(|(provider, models)| {
                    !matches!(provider.as_str(), "codex" | "claude-code" | "opencode")
                        || models.is_empty()
                        || models.iter().any(|id| id.trim().is_empty())
                })
            {
                return Err(CoreError::Config(
                    "[providers.subscription_models] list nonempty model IDs for codex, claude-code or opencode".into(),
                ));
            }
        }
        if self.resources.concurrency == 0 || self.resources.concurrency > 32 {
            return Err(CoreError::Config(
                "[resources] concurrency must be in 1..=32".into(),
            ));
        }
        if self.resources.subscription_concurrency == 0
            || self.resources.subscription_concurrency > 8
        {
            return Err(CoreError::Config(
                "[resources] subscription_concurrency must be in 1..=8".into(),
            ));
        }
        if !matches!(self.ui.theme.as_str(), "dark" | "light" | "system") {
            return Err(CoreError::Config(
                "[ui] theme must be dark, light or system".into(),
            ));
        }
        if !matches!(self.ui.language.as_str(), "en" | "ru") {
            return Err(CoreError::Config("[ui] language must be en or ru".into()));
        }
        if self.verification.timeout_secs == 0 {
            return Err(CoreError::Config(
                "[verification] timeout_secs must be positive".into(),
            ));
        }
        for p in &self.providers.openai_compat {
            if p.base_url.trim().is_empty() {
                return Err(CoreError::Config(format!(
                    "[providers.openai_compat] {} has empty base_url",
                    p.name
                )));
            }
            if p.base_url.to_ascii_lowercase().starts_with("http://")
                && !p.base_url.contains("127.0.0.1")
                && !p.base_url.contains("localhost")
                && !p.base_url.contains("[::1]")
            {
                return Err(CoreError::Config(format!(
                    "[providers.openai_compat] {} uses plain http for a non-local host",
                    p.name
                )));
            }
        }
        Ok(())
    }

    /// Resolve the data directory: explicit config > HIVE_DATA_DIR > platform default.
    pub fn data_dir(&self) -> PathBuf {
        resolve_data_dir(self.data_dir.as_deref())
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir().join("hiveroute.db")
    }

    pub fn projects_dir(&self) -> PathBuf {
        self.data_dir().join("projects")
    }

    pub fn attachments_dir(&self, project_id: &str) -> PathBuf {
        self.projects_dir().join(project_id).join("attachments")
    }

    /// Load config from `<project_root>/hive.toml` or `<data_dir>/hive.toml`, else defaults.
    pub fn load(project_root: Option<&Path>) -> Result<Self, CoreError> {
        let mut config = AppConfig::default();
        let data_dir = resolve_data_dir(None);
        let candidates: Vec<PathBuf> = project_root
            .map(|p| p.join("hive.toml"))
            .into_iter()
            .chain(std::iter::once(data_dir.join("hive.toml")))
            .collect();
        let mut loaded = false;
        for path in candidates {
            if path.is_file() {
                let text = std::fs::read_to_string(&path).map_err(|e| {
                    CoreError::Config(format!("failed to read {}: {e}", path.display()))
                })?;
                let parsed: AppConfig = toml::from_str(&text).map_err(|e| {
                    CoreError::Config(format!("failed to parse {}: {e}", path.display()))
                })?;
                config = parsed;
                loaded = true;
                break;
            }
        }
        if !loaded {
            // Apply HIVE_DATA_DIR override to the default config when no file sets it.
            if let Some(env_dir) = std::env::var_os("HIVE_DATA_DIR") {
                config.data_dir = Some(PathBuf::from(env_dir));
            }
        }
        config.validate()?;
        Ok(config)
    }
}

pub fn resolve_data_dir(explicit: Option<&Path>) -> PathBuf {
    if let Some(p) = explicit {
        return p.to_path_buf();
    }
    if let Some(env_dir) = std::env::var_os("HIVE_DATA_DIR") {
        if !env_dir.is_empty() {
            return PathBuf::from(env_dir);
        }
    }
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(local).join("HiveRoute");
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            return PathBuf::from(profile).join(".hiveroute");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("HiveRoute");
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            return PathBuf::from(xdg).join("hiveroute");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("hiveroute");
        }
    }
    std::env::temp_dir().join("hiveroute")
}
