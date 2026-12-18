//! Pure, deterministic routing policy for HiveRoute.
//!
//! No I/O, no clock reads, no global state: the same input and seed always produce the same
//! decision. See `docs/ROUTER_POLICY.md` for the human-readable policy.

use rand::rngs::SmallRng;
use rand::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use thiserror::Error;

pub const POLICY_VERSION: &str = "1.0";

// ---------------------------------------------------------------------------------------------
// Core enums / simple types
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskType {
    BugFix,
    Feature,
    Refactor,
    Tests,
    Docs,
    Blender,
    Photoshop,
    Research,
    Mechanical,
    Security,
    Other,
}

impl TaskType {
    pub const fn as_str(&self) -> &'static str {
        match self {
            TaskType::BugFix => "bugfix",
            TaskType::Feature => "feature",
            TaskType::Refactor => "refactor",
            TaskType::Tests => "tests",
            TaskType::Docs => "docs",
            TaskType::Blender => "blender",
            TaskType::Photoshop => "photoshop",
            TaskType::Research => "research",
            TaskType::Mechanical => "mechanical",
            TaskType::Security => "security",
            TaskType::Other => "other",
        }
    }
}

impl fmt::Display for TaskType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RoutingMode {
    Cost,
    #[default]
    Balanced,
    Quality,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Micro,
    Low,
    Medium,
    High,
}

impl Tier {
    pub const ALL: [Tier; 4] = [Tier::Micro, Tier::Low, Tier::Medium, Tier::High];

    pub const fn index(&self) -> u8 {
        match self {
            Tier::Micro => 0,
            Tier::Low => 1,
            Tier::Medium => 2,
            Tier::High => 3,
        }
    }

    pub fn from_index(i: u8) -> Tier {
        match i {
            0 => Tier::Micro,
            1 => Tier::Low,
            2 => Tier::Medium,
            _ => Tier::High,
        }
    }

    pub fn raise(&self, steps: u8) -> Tier {
        Tier::from_index((self.index() + steps).min(3))
    }

    pub fn lower(&self, steps: u8) -> Tier {
        Tier::from_index(self.index().saturating_sub(steps))
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            Tier::Micro => "micro",
            Tier::Low => "low",
            Tier::Medium => "medium",
            Tier::High => "high",
        }
    }
}

impl fmt::Display for Tier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    Low,
    Medium,
    High,
}

impl Effort {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
        }
    }
}

impl fmt::Display for Effort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pin {
    pub provider: String,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub tier: Option<Tier>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitWindow {
    /// Window length in minutes (300 = 5h, 10080 = weekly). Windows are identified by this
    /// field, never by `primary`/`secondary` ordering.
    pub duration_mins: u32,
    pub used_pct: f64,
    pub resets_at: Option<String>,
}

impl LimitWindow {
    pub fn remaining_pct(&self) -> f64 {
        let used = if self.used_pct.is_finite() {
            self.used_pct
        } else {
            0.0
        };
        (100.0 - used).clamp(0.0, 100.0)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCandidate {
    pub provider: String,
    pub model: String,
    pub tier: Tier,
    pub effort: Effort,
    pub strength: u8,
    pub context_window: u64,
    pub supports_tools: bool,
    pub supports_vision: bool,
    pub local: bool,
    pub subscription: bool,
    pub paid_api: bool,
    pub healthy: bool,
    /// Expected limit cost in percentage points of the weekly limit for this task.
    pub cost_pct: f64,
    pub success_rate: f64,
    pub samples: u64,
    pub benchmark_passed: Option<bool>,
}

impl ModelCandidate {
    pub fn key(&self) -> (String, String) {
        (self.provider.clone(), self.model.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentRoute {
    pub provider: String,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutcomeCell {
    pub task_type: TaskType,
    pub tier: Tier,
    pub successes: u64,
    pub failures: u64,
    pub total_cost_pct: f64,
}

impl OutcomeCell {
    pub fn total(&self) -> u64 {
        self.successes + self.failures
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouterInput {
    pub task_id: String,
    #[serde(default)]
    pub prompt: String,
    pub task_type: TaskType,
    pub context_tokens: u64,
    pub complexity: u8,
    pub needs_deep_reasoning: bool,
    pub requires_vision: bool,
    pub has_tools_requirement: bool,
    pub mode: RoutingMode,
    pub budget_pct: Option<f64>,
    pub urgent: bool,
    pub pinned: Option<Pin>,
    pub limits: Vec<LimitWindow>,
    pub candidates: Vec<ModelCandidate>,
    pub current: Option<CurrentRoute>,
    pub cache_boundary: bool,
    pub escalation_level: u8,
    pub history: Vec<OutcomeCell>,
    pub seed: u64,
    pub policy: RouterPolicy,
    pub paid_api_allowed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouterPolicy {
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
}

impl Default for RouterPolicy {
    fn default() -> Self {
        Self {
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
        }
    }
}

impl RouterPolicy {
    pub fn validate(&self) -> Result<(), String> {
        let finite = |name: &str, v: f64| -> Result<(), String> {
            if v.is_finite() {
                Ok(())
            } else {
                Err(format!("{name} must be finite"))
            }
        };
        finite("low_limit_pct", self.low_limit_pct)?;
        finite("critical_limit_pct", self.critical_limit_pct)?;
        finite("reserve_pct", self.reserve_pct)?;
        finite("hard_stop_pct", self.hard_stop_pct)?;
        finite("overkill_penalty", self.overkill_penalty)?;
        finite("cost_weight", self.cost_weight)?;
        finite("quality_weight", self.quality_weight)?;
        finite("cache_switch_penalty", self.cache_switch_penalty)?;
        finite("hysteresis_margin", self.hysteresis_margin)?;
        finite("exploration_rate", self.exploration_rate)?;

        if !(0.0..=100.0).contains(&self.low_limit_pct) {
            return Err("low_limit_pct must be in 0..=100".into());
        }
        if !(0.0..=100.0).contains(&self.critical_limit_pct) {
            return Err("critical_limit_pct must be in 0..=100".into());
        }
        if self.critical_limit_pct > self.low_limit_pct {
            return Err("critical_limit_pct must be <= low_limit_pct".into());
        }
        if !(0.0..=100.0).contains(&self.reserve_pct) {
            return Err("reserve_pct must be in 0..=100".into());
        }
        if !(0.0..=100.0).contains(&self.hard_stop_pct) {
            return Err("hard_stop_pct must be in 0..=100".into());
        }
        if self.hard_stop_pct > self.critical_limit_pct {
            return Err("hard_stop_pct must be <= critical_limit_pct".into());
        }
        for (name, v) in [
            ("overkill_penalty", self.overkill_penalty),
            ("cost_weight", self.cost_weight),
            ("quality_weight", self.quality_weight),
            ("cache_switch_penalty", self.cache_switch_penalty),
            ("hysteresis_margin", self.hysteresis_margin),
        ] {
            if v < 0.0 {
                return Err(format!("{name} must be non-negative"));
            }
        }
        if !(0.0..=1.0).contains(&self.exploration_rate) {
            return Err("exploration_rate must be in 0..=1".into());
        }
        if self.large_context_tokens == 0 {
            return Err("large_context_tokens must be positive".into());
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Outputs / trace
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleTrace {
    pub rule: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateScoreTrace {
    pub provider: String,
    pub model: String,
    pub tier: Tier,
    pub effort: Effort,
    pub eligible: bool,
    pub rejected_reason: Option<String>,
    pub match_score: f64,
    pub quality_bonus: f64,
    pub history_bonus: f64,
    pub cost_penalty: f64,
    pub cache_penalty: f64,
    pub exploration_bonus: f64,
    pub final_score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HysteresisTrace {
    pub current: String,
    pub challenger: String,
    pub current_score: f64,
    pub challenger_score: f64,
    pub margin: f64,
    pub kept_current: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BanditTrace {
    pub fired: bool,
    pub draw: f64,
    pub chosen_cell: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouterTrace {
    pub policy_version: String,
    pub rules: Vec<RuleTrace>,
    pub base_required_tier: Tier,
    pub effective_required_tier: Tier,
    pub limit_pressure: f64,
    pub tightest_remaining_pct: f64,
    pub weekly_remaining_pct: Option<f64>,
    pub reserve_active: bool,
    pub critical: bool,
    pub hard_stop: bool,
    pub candidates: Vec<CandidateScoreTrace>,
    pub hysteresis: Option<HysteresisTrace>,
    pub bandit: BanditTrace,
    pub seed: u64,
    pub rng_value: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CostEstimate {
    pub low_pct: f64,
    pub expected_pct: f64,
    pub high_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Alternative {
    pub provider: String,
    pub model: String,
    pub tier: Tier,
    pub effort: Effort,
    pub score: f64,
    pub est_cost_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouterDecision {
    pub provider: String,
    pub model: String,
    pub effort: Effort,
    pub tier: Tier,
    pub reason: String,
    pub confidence: f64,
    pub alternatives: Vec<Alternative>,
    pub est_cost: CostEstimate,
    pub trace: RouterTrace,
    pub fallback_required: bool,
    pub fallback_reason: Option<String>,
    pub used_exploration: bool,
}

#[derive(Debug, Error, PartialEq)]
pub enum RouterError {
    #[error("invalid router policy: {0}")]
    InvalidPolicy(String),
    #[error("pinned route unavailable: {0}")]
    PinnedUnavailable(String),
    #[error("pinned route incompatible: {0}")]
    PinnedIncompatible(String),
    #[error("no eligible candidate: {rejected:?}")]
    NoEligibleCandidate { rejected: Vec<String> },
    #[error("capability shortfall for required tier {required_tier}: {detail}")]
    CapabilityShortfall { required_tier: Tier, detail: String },
}

// ---------------------------------------------------------------------------------------------
// Limits and tier rules
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct LimitPressure {
    pub pressure: f64,
    pub tightest_remaining_pct: f64,
    pub weekly_remaining_pct: Option<f64>,
    pub reserve_active: bool,
    pub critical: bool,
    pub hard_stop: bool,
}

pub fn limit_pressure(limits: &[LimitWindow], policy: &RouterPolicy) -> LimitPressure {
    let mut tightest = 100.0_f64;
    let mut weekly: Option<f64> = None;
    for w in limits {
        let remaining = w.remaining_pct();
        if remaining < tightest {
            tightest = remaining;
        }
        if w.duration_mins == 10_080 {
            weekly = Some(match weekly {
                Some(prev) => prev.min(remaining),
                None => remaining,
            });
        }
    }
    let pressure = if tightest >= policy.low_limit_pct {
        0.0
    } else if tightest <= policy.critical_limit_pct {
        1.0
    } else {
        let span = policy.low_limit_pct - policy.critical_limit_pct;
        if span <= 0.0 {
            1.0
        } else {
            ((policy.low_limit_pct - tightest) / span).clamp(0.0, 1.0)
        }
    };
    let critical = !limits.is_empty() && tightest <= policy.critical_limit_pct + 1e-9;
    let hard_stop = !limits.is_empty() && tightest <= policy.hard_stop_pct + 1e-9;
    let reserve_active = weekly.is_some_and(|w| w < policy.reserve_pct);
    LimitPressure {
        pressure,
        tightest_remaining_pct: tightest,
        weekly_remaining_pct: weekly,
        reserve_active,
        critical,
        hard_stop,
    }
}

/// Base required capability tier before limit pressure/reserve (but including escalation and mode).
pub fn required_tier(input: &RouterInput) -> Tier {
    let complexity = input.complexity.clamp(1, 5);
    let mut tier = match complexity {
        1 => Tier::Micro,
        2 => Tier::Low,
        3 => Tier::Medium,
        _ => Tier::High,
    };
    if input.needs_deep_reasoning && tier < Tier::Medium {
        tier = Tier::Medium;
    }
    if input.context_tokens > input.policy.large_context_tokens {
        tier = tier.raise(1);
    }
    if input.requires_vision && complexity >= 4 {
        tier = tier.raise(1);
    }
    match input.task_type {
        TaskType::Security => tier = Tier::High,
        TaskType::Blender | TaskType::Photoshop => {
            let floor = if complexity <= 1 {
                Tier::Low
            } else {
                Tier::Medium
            };
            if tier < floor {
                tier = floor;
            }
        }
        _ => {}
    }
    let esc = input.escalation_level.min(input.policy.max_escalations);
    if esc > 0 {
        tier = tier.raise(esc);
    }
    match input.mode {
        RoutingMode::Cost => tier = tier.lower(1),
        RoutingMode::Balanced => {}
        RoutingMode::Quality => tier = tier.raise(1),
    }
    tier
}

fn quality_weight(mode: RoutingMode, base: f64) -> f64 {
    match mode {
        RoutingMode::Cost => base * 0.4,
        RoutingMode::Balanced => base,
        RoutingMode::Quality => base * 2.0,
    }
}

// ---------------------------------------------------------------------------------------------
// Deterministic RNG helpers / bandit
// ---------------------------------------------------------------------------------------------

fn seeded_rng(task_id: &str, seed: u64) -> SmallRng {
    let mut hasher = Sha256::new();
    hasher.update(seed.to_le_bytes());
    hasher.update(task_id.as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    SmallRng::seed_from_u64(u64::from_le_bytes(bytes))
}

/// Deterministic exploration draw. Returns `(fire, rng_bits)`.
pub fn should_explore(task_id: &str, seed: u64, exploration_rate: f64) -> (bool, u64) {
    if !exploration_rate.is_finite() || exploration_rate <= 0.0 {
        let mut rng = seeded_rng(task_id, seed);
        rng.gen::<u64>();
        return (false, 0);
    }
    let mut rng = seeded_rng(task_id, seed);
    let bits = rng.gen::<u64>();
    let draw = (bits >> 11) as f64 / ((1u64 << 53) as f64);
    (draw < exploration_rate, bits)
}

fn total_samples(history: &[OutcomeCell]) -> u64 {
    history.iter().map(OutcomeCell::total).sum()
}

fn cell_score(cell: &OutcomeCell, total: u64) -> f64 {
    let n = cell.total();
    if n == 0 {
        return 0.0;
    }
    let mean = cell.successes as f64 / n as f64;
    let exploration = ((2.0 * ((total as f64 + 2.0).ln())) / n as f64).sqrt();
    mean + exploration
}

// ---------------------------------------------------------------------------------------------
// Scoring
// ---------------------------------------------------------------------------------------------

fn effective_success_rate(c: &ModelCandidate) -> f64 {
    const SHRINK: f64 = 5.0;
    let sr = if c.success_rate.is_finite() {
        c.success_rate.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let n = c.samples as f64;
    (sr * n + 0.5 * SHRINK) / (n + SHRINK)
}

fn cache_penalty(c: &ModelCandidate, input: &RouterInput) -> f64 {
    if input.cache_boundary {
        return 0.0;
    }
    match &input.current {
        Some(cur) if cur.provider == c.provider && cur.model == c.model => 0.0,
        Some(_) => input.policy.cache_switch_penalty,
        None => 0.0,
    }
}

fn score_candidate(
    c: &ModelCandidate,
    input: &RouterInput,
    effective_required: Tier,
    pressure: f64,
    reserve_extra: bool,
) -> CandidateScoreTrace {
    let match_score = 100.0
        - input.policy.overkill_penalty
            * (c.tier.index() as f64 - effective_required.index() as f64).max(0.0);
    let qw = quality_weight(input.mode, input.policy.quality_weight);
    let quality_bonus = qw * effective_success_rate(c);
    let history_bonus = if c.samples >= 5 && c.success_rate.is_finite() {
        6.0 * (c.success_rate.clamp(0.0, 1.0) - 0.5)
    } else {
        0.0
    };
    let cost = if c.cost_pct.is_finite() {
        c.cost_pct.max(0.0)
    } else {
        1_000.0
    };
    let mut cost_penalty = input.policy.cost_weight * cost * (0.5 + pressure);
    if let Some(budget) = input.budget_pct {
        if budget.is_finite() && cost > budget {
            cost_penalty += (cost - budget) * 2.0;
        }
    }
    if reserve_extra {
        cost_penalty *= 2.0;
    }
    let cache_pen = cache_penalty(c, input);
    let final_score = match_score + quality_bonus + history_bonus - cost_penalty - cache_pen;
    CandidateScoreTrace {
        provider: c.provider.clone(),
        model: c.model.clone(),
        tier: c.tier,
        effort: c.effort,
        eligible: true,
        rejected_reason: None,
        match_score,
        quality_bonus,
        history_bonus,
        cost_penalty,
        cache_penalty: cache_pen,
        exploration_bonus: 0.0,
        final_score,
    }
}

fn estimate_cost(c: &ModelCandidate) -> CostEstimate {
    let cost = if c.cost_pct.is_finite() {
        c.cost_pct.max(0.0)
    } else {
        100.0
    };
    let expected = cost.min(100.0);
    let low = (cost * 0.8).clamp(0.0, 100.0).min(expected);
    let grow = 1.4 + 1.0 / ((c.samples as f64) + 1.0).sqrt();
    let high = (cost * grow).clamp(expected, 100.0);
    CostEstimate {
        low_pct: low,
        expected_pct: expected,
        high_pct: high,
    }
}

fn alternative_from(c: &ModelCandidate, trace: &CandidateScoreTrace) -> Alternative {
    Alternative {
        provider: c.provider.clone(),
        model: c.model.clone(),
        tier: c.tier,
        effort: c.effort,
        score: trace.final_score,
        est_cost_pct: estimate_cost(c).expected_pct,
    }
}

fn eligible_key(
    c: &ModelCandidate,
    input: &RouterInput,
    effective_required: Tier,
    hard_stop: bool,
    allow_paid_override: bool,
) -> Result<(), String> {
    if !c.healthy {
        return Err("unhealthy".into());
    }
    if input.requires_vision && !c.supports_vision {
        return Err("lacks vision capability".into());
    }
    if c.context_window < input.context_tokens {
        return Err(format!(
            "context window {} < required {}",
            c.context_window, input.context_tokens
        ));
    }
    if input.has_tools_requirement && !c.supports_tools {
        return Err("lacks tool calling".into());
    }
    if c.benchmark_passed == Some(false) {
        return Err("local benchmark failed".into());
    }
    if c.paid_api
        && !allow_paid_override
        && !(input.policy.allow_paid_api || input.paid_api_allowed)
    {
        return Err("paid API not allowed".into());
    }
    if hard_stop && c.subscription {
        return Err("hard-stop limit reached for subscription models".into());
    }
    if c.tier < effective_required {
        return Err(format!(
            "tier {} below required {}",
            c.tier, effective_required
        ));
    }
    Ok(())
}

fn sort_traces(indices: &mut [usize], traces: &[CandidateScoreTrace]) {
    indices.sort_by(|&a, &b| {
        traces[b]
            .final_score
            .total_cmp(&traces[a].final_score)
            .then_with(|| traces[a].provider.cmp(&traces[b].provider))
            .then_with(|| traces[a].model.cmp(&traces[b].model))
            .then_with(|| traces[a].tier.cmp(&traces[b].tier))
    });
}

// ---------------------------------------------------------------------------------------------
// Routing
// ---------------------------------------------------------------------------------------------

pub fn route(input: &RouterInput) -> Result<RouterDecision, RouterError> {
    input
        .policy
        .validate()
        .map_err(RouterError::InvalidPolicy)?;

    let lp = limit_pressure(&input.limits, &input.policy);
    let base_required = required_tier(input);
    let mut rules: Vec<RuleTrace> = Vec::new();
    rules.push(RuleTrace {
        rule: "required_tier".into(),
        detail: format!(
            "complexity={} task_type={} mode={:?} deep={} escalation={} -> {}",
            input.complexity,
            input.task_type,
            input.mode,
            input.needs_deep_reasoning,
            input.escalation_level,
            base_required
        ),
    });
    rules.push(RuleTrace {
        rule: "limit_pressure".into(),
        detail: format!(
            "tightest_remaining={:.2}% weekly_remaining={:?} pressure={:.3} critical={} reserve_active={} hard_stop={}",
            lp.tightest_remaining_pct, lp.weekly_remaining_pct, lp.pressure, lp.critical, lp.reserve_active, lp.hard_stop
        ),
    });

    // Exact model pin: takes precedence over automatic policy, limits and mode.
    if let Some(pin) = &input.pinned {
        if let Some(model_name) = &pin.model {
            let mut matching: Vec<&ModelCandidate> = input
                .candidates
                .iter()
                .filter(|c| {
                    c.provider == pin.provider
                        && c.model == *model_name
                        && pin.tier.is_none_or(|t| t == c.tier)
                })
                .collect();
            if matching.is_empty() {
                return Err(RouterError::PinnedUnavailable(format!(
                    "{}/{} is not available",
                    pin.provider, model_name
                )));
            }
            // Deterministic pick if a runtime lists duplicates.
            matching.sort_by(|a, b| a.tier.cmp(&b.tier).then_with(|| a.effort.cmp(&b.effort)));
            let chosen = matching[0];
            if let Err(reason) = eligible_key(chosen, input, Tier::Micro, false, true) {
                return Err(RouterError::PinnedIncompatible(format!(
                    "{}/{}: {}",
                    pin.provider, model_name, reason
                )));
            }
            rules.push(RuleTrace {
                rule: "manual_pin".into(),
                detail: format!(
                    "pinned {} / {:?} (effort override {:?})",
                    pin.provider, pin.model, pin.effort
                ),
            });
            if lp.critical {
                rules.push(RuleTrace {
                    rule: "pin_over_limit_warning".into(),
                    detail: "limits are critical but a manual pin wins".into(),
                });
            }
            let effort = pin.effort.unwrap_or(chosen.effort);
            let est = estimate_cost(chosen);
            let trace = RouterTrace {
                policy_version: POLICY_VERSION.into(),
                rules,
                base_required_tier: base_required,
                effective_required_tier: base_required,
                limit_pressure: lp.pressure,
                tightest_remaining_pct: lp.tightest_remaining_pct,
                weekly_remaining_pct: lp.weekly_remaining_pct,
                reserve_active: lp.reserve_active,
                critical: lp.critical,
                hard_stop: lp.hard_stop,
                candidates: input
                    .candidates
                    .iter()
                    .map(|c| CandidateScoreTrace {
                        provider: c.provider.clone(),
                        model: c.model.clone(),
                        tier: c.tier,
                        effort: c.effort,
                        eligible: c.provider == pin.provider && c.model == *model_name,
                        rejected_reason: if c.provider == pin.provider && c.model == *model_name {
                            None
                        } else {
                            Some("manual pin selected another model".into())
                        },
                        match_score: 0.0,
                        quality_bonus: 0.0,
                        history_bonus: 0.0,
                        cost_penalty: 0.0,
                        cache_penalty: 0.0,
                        exploration_bonus: 0.0,
                        final_score: if c.provider == pin.provider && c.model == *model_name {
                            1.0
                        } else {
                            0.0
                        },
                    })
                    .collect(),
                hysteresis: None,
                bandit: BanditTrace {
                    fired: false,
                    draw: 0.0,
                    chosen_cell: None,
                    reason: "bandit skipped: manual pin".into(),
                },
                seed: input.seed,
                rng_value: 0,
            };
            return Ok(RouterDecision {
                provider: chosen.provider.clone(),
                model: chosen.model.clone(),
                effort,
                tier: chosen.tier,
                reason: format!(
                    "manual pin: {} / {} ({}, effort {})",
                    chosen.provider, chosen.model, chosen.tier, effort
                ),
                confidence: 1.0,
                alternatives: vec![],
                est_cost: est,
                trace,
                fallback_required: false,
                fallback_reason: None,
                used_exploration: false,
            });
        }
        rules.push(RuleTrace {
            rule: "manual_provider_pin".into(),
            detail: format!("restricted to provider {}", pin.provider),
        });
    }

    // Reserve caps the required tier and doubles cost pressure for non-urgent tasks.
    let reserve_cap = lp.reserve_active && !input.urgent;
    let mut effective_required = base_required;
    if reserve_cap {
        effective_required = effective_required.min(Tier::Low);
        rules.push(RuleTrace {
            rule: "reserve_downgrade".into(),
            detail: format!(
                "weekly remaining {:.2}% < reserve {:.2}%: required tier capped at low and cost pressure doubled",
                lp.weekly_remaining_pct.unwrap_or(0.0),
                input.policy.reserve_pct
            ),
        });
    }

    let allow_paid_override = input.pinned.as_ref().is_some_and(|p| p.model.is_none());
    let mut traces: Vec<CandidateScoreTrace> = Vec::with_capacity(input.candidates.len());
    let mut capable_but_low_tier: Vec<String> = Vec::new();
    let mut rejected_for_tier: Vec<String> = Vec::new();
    let mut indices: Vec<usize> = Vec::new();
    let provider_pin_present = input.pinned.as_ref().is_some_and(|p| p.model.is_none());

    for (idx, c) in input.candidates.iter().enumerate() {
        let provider_mismatch = input
            .pinned
            .as_ref()
            .is_some_and(|p| p.model.is_none() && p.provider != c.provider);
        let pin_tier_mismatch = input
            .pinned
            .as_ref()
            .is_some_and(|p| p.model.is_none() && p.tier.is_some_and(|t| t != c.tier));
        let reason = if provider_mismatch {
            Err(format!(
                "provider pin selects {}",
                input.pinned.as_ref().unwrap().provider
            ))
        } else if pin_tier_mismatch {
            Err("provider pin requested another tier".into())
        } else {
            eligible_key(
                c,
                input,
                effective_required,
                lp.hard_stop,
                allow_paid_override,
            )
        };
        match reason {
            Ok(()) => {
                let t = score_candidate(c, input, effective_required, lp.pressure, reserve_cap);
                traces.push(t);
                indices.push(idx);
            }
            Err(r) => {
                if !provider_mismatch && !pin_tier_mismatch {
                    let capable =
                        eligible_key(c, input, Tier::Micro, false, allow_paid_override).is_ok();
                    if capable && r.starts_with("tier ") {
                        capable_but_low_tier.push(format!("{}/{}: {r}", c.provider, c.model));
                    }
                }
                rejected_for_tier.push(format!("{}/{}: {r}", c.provider, c.model));
                traces.push(CandidateScoreTrace {
                    provider: c.provider.clone(),
                    model: c.model.clone(),
                    tier: c.tier,
                    effort: c.effort,
                    eligible: false,
                    rejected_reason: Some(r),
                    match_score: 0.0,
                    quality_bonus: 0.0,
                    history_bonus: 0.0,
                    cost_penalty: 0.0,
                    cache_penalty: 0.0,
                    exploration_bonus: 0.0,
                    final_score: 0.0,
                });
            }
        }
    }

    if provider_pin_present && indices.is_empty() {
        let provider = input.pinned.as_ref().unwrap().provider.clone();
        return Err(RouterError::PinnedUnavailable(format!(
            "no eligible model for pinned provider {provider}"
        )));
    }

    // Traces are pushed one per candidate in candidate order, so trace index == candidate index.
    let trace_index_of = |candidate_idx: usize| -> usize { candidate_idx };

    if indices.is_empty() {
        // Distinguish a capability/limit block from a genuine tier shortfall.
        let any_capable_without_tier_or_reserve = input
            .candidates
            .iter()
            .any(|c| eligible_key(c, input, Tier::Micro, false, allow_paid_override).is_ok());
        if capable_but_low_tier.is_empty() || !any_capable_without_tier_or_reserve {
            return Err(RouterError::NoEligibleCandidate {
                rejected: rejected_for_tier,
            });
        }
        return Err(RouterError::CapabilityShortfall {
            required_tier: effective_required,
            detail: format!(
                "no candidate at or above required tier: {}",
                capable_but_low_tier.join("; ")
            ),
        });
    }

    sort_traces(&mut indices, &traces);
    let best_idx = indices[0];
    let best_trace_idx = trace_index_of(best_idx);
    let mut winner_idx = best_idx;

    // ---- Bandit exploration (bounded, seeded, boundary-only) ----
    let mut bandit = BanditTrace {
        fired: false,
        draw: 0.0,
        chosen_cell: None,
        reason: "not evaluated".into(),
    };
    let mut rng_value = 0u64;
    let mut used_exploration = false;
    let total_hist = total_samples(&input.history);
    let bandit_gate_ok = input.policy.bandit_enabled
        && input.policy.exploration_rate > 0.0
        && total_hist >= input.policy.bandit_min_samples
        && input.cache_boundary
        && !lp.critical
        && !lp.reserve_active
        && input.pinned.is_none();
    if bandit_gate_ok {
        let (fire, bits) =
            should_explore(&input.task_id, input.seed, input.policy.exploration_rate);
        rng_value = bits;
        let draw = (bits >> 11) as f64 / ((1u64 << 53) as f64);
        bandit.draw = draw;
        bandit.fired = fire;
        if fire {
            let winning_tier = input.candidates[winner_idx].tier;
            let mut best_cell: Option<(usize, f64, String)> = None;
            for &ci in &indices {
                let cand = &input.candidates[ci];
                if cand.tier >= winning_tier {
                    continue;
                }
                if cand.tier < effective_required {
                    continue;
                }
                let Some(cell) = input
                    .history
                    .iter()
                    .find(|h| h.task_type == input.task_type && h.tier == cand.tier)
                else {
                    continue;
                };
                if cell.total() < 3 {
                    continue;
                }
                let sr = cell.successes as f64 / cell.total() as f64;
                if sr < 0.6 {
                    continue;
                }
                let s = cell_score(cell, total_hist);
                let better = match &best_cell {
                    None => true,
                    Some((_, bs, _)) => {
                        s > *bs + 1e-12
                            || ((s - *bs).abs() <= 1e-12 && cand.tier < input.candidates[ci].tier)
                    }
                };
                if better {
                    best_cell = Some((
                        ci,
                        s,
                        format!(
                            "{}x{} (n={}, success={:.2})",
                            input.task_type,
                            cand.tier,
                            cell.total(),
                            sr
                        ),
                    ));
                }
            }
            if let Some((ci, _, cell_desc)) = best_cell {
                let ci_trace = trace_index_of(ci);
                let delta = (traces[best_trace_idx].final_score - traces[ci_trace].final_score)
                    .max(0.0)
                    + 1.0;
                traces[ci_trace].exploration_bonus = delta;
                traces[ci_trace].final_score += delta;
                winner_idx = ci;
                used_exploration = true;
                bandit.chosen_cell = Some(cell_desc.clone());
                bandit.reason = format!("explored cheaper cell {cell_desc}");
                sort_traces(&mut indices, &traces);
            } else {
                bandit.reason =
                    "draw fired but no cheaper tier had sufficient positive evidence".into();
            }
        } else {
            bandit.reason = format!(
                "draw {:.4} >= exploration_rate {:.4}",
                draw, input.policy.exploration_rate
            );
        }
    } else {
        bandit.reason = if !input.policy.bandit_enabled {
            "disabled by policy".into()
        } else if input.policy.exploration_rate <= 0.0 {
            "exploration rate is zero".into()
        } else if total_hist < input.policy.bandit_min_samples {
            format!(
                "history samples {} < minimum {}",
                total_hist, input.policy.bandit_min_samples
            )
        } else if !input.cache_boundary {
            "not at a task boundary".into()
        } else if lp.critical || lp.reserve_active {
            "limit reserve/critical state".into()
        } else if input.pinned.is_some() {
            "manual pin".into()
        } else {
            "gate closed".into()
        };
    }

    let mut hysteresis: Option<HysteresisTrace> = None;
    if !used_exploration && !input.cache_boundary {
        if let Some(cur) = &input.current {
            if let Some(cur_ci) = indices.iter().copied().find(|&ci| {
                input.candidates[ci].provider == cur.provider
                    && input.candidates[ci].model == cur.model
            }) {
                let cur_ti = trace_index_of(cur_ci);
                let cur_score = traces[cur_ti].final_score;
                let win_ti = trace_index_of(winner_idx);
                let win_score = traces[win_ti].final_score;
                let mut kept = false;
                if winner_idx != cur_ci && win_score < cur_score + input.policy.hysteresis_margin {
                    winner_idx = cur_ci;
                    kept = true;
                } else if winner_idx == cur_ci {
                    kept = true;
                }
                let challenger = if winner_idx == cur_ci {
                    indices
                        .iter()
                        .copied()
                        .find(|&ci| ci != cur_ci)
                        .map(|ci| {
                            format!(
                                "{}/{}",
                                input.candidates[ci].provider, input.candidates[ci].model
                            )
                        })
                        .unwrap_or_default()
                } else {
                    format!(
                        "{}/{}",
                        input.candidates[winner_idx].provider, input.candidates[winner_idx].model
                    )
                };
                hysteresis = Some(HysteresisTrace {
                    current: format!("{}/{}", cur.provider, cur.model),
                    challenger,
                    current_score: cur_score,
                    challenger_score: win_score,
                    margin: input.policy.hysteresis_margin,
                    kept_current: kept,
                });
            }
        }
    }

    // Apply provider-pin effort override if requested.
    let pin_effort = input
        .pinned
        .as_ref()
        .filter(|p| p.model.is_none())
        .and_then(|p| p.effort);

    let winner_cand = &input.candidates[winner_idx];
    let winner_trace = &traces[trace_index_of(winner_idx)];
    let effort = pin_effort.unwrap_or(winner_cand.effort);
    let est = estimate_cost(winner_cand);

    // Alternatives: top 2 other eligible candidates by final score.
    let mut others: Vec<usize> = indices
        .iter()
        .copied()
        .filter(|&ci| ci != winner_idx)
        .collect();
    sort_traces(&mut others, &traces);
    let alternatives: Vec<Alternative> = others
        .into_iter()
        .take(2)
        .map(|ci| alternative_from(&input.candidates[ci], &traces[trace_index_of(ci)]))
        .collect();

    let second_score = indices
        .iter()
        .copied()
        .filter(|&ci| ci != winner_idx)
        .map(|ci| traces[trace_index_of(ci)].final_score)
        .fold(f64::NEG_INFINITY, f64::max);
    let margin = if second_score.is_finite() {
        (winner_trace.final_score - second_score).max(0.0)
    } else {
        10.0
    };
    let support = 1.0 - 1.0 / (1.0 + winner_cand.samples as f64 / 10.0);
    let confidence = (0.5 + (margin / 40.0).min(0.3) + 0.2 * support).clamp(0.5, 0.99);

    let mut fallback_reason: Option<String> = None;
    if lp.critical {
        let why = format!(
            "critical limit: tightest remaining {:.1}% <= critical {:.1}%",
            lp.tightest_remaining_pct, input.policy.critical_limit_pct
        );
        rules.push(RuleTrace {
            rule: "critical_limit".into(),
            detail: why.clone(),
        });
        fallback_reason = Some(why);
    }
    if lp.hard_stop {
        rules.push(RuleTrace {
            rule: "hard_stop".into(),
            detail: format!(
                "remaining {:.1}% <= hard stop {:.1}%: subscription candidates excluded",
                lp.tightest_remaining_pct, input.policy.hard_stop_pct
            ),
        });
    }
    if let Some(budget) = input.budget_pct {
        rules.push(RuleTrace {
            rule: "budget_applied".into(),
            detail: format!("task budget {budget:.2}%"),
        });
        if est.expected_pct > budget {
            rules.push(RuleTrace {
                rule: "budget_exceeded".into(),
                detail: format!(
                    "cheapest adequate option costs {:.2}% > budget {:.2}%",
                    est.expected_pct, budget
                ),
            });
        }
    }
    if lp.reserve_active && input.urgent {
        rules.push(RuleTrace {
            rule: "reserve_override_urgent".into(),
            detail: "task marked urgent; reserve cap not applied".into(),
        });
    }
    if used_exploration {
        rules.push(RuleTrace {
            rule: "bandit_exploration".into(),
            detail: bandit
                .chosen_cell
                .clone()
                .unwrap_or_else(|| "cheaper tier explored".into()),
        });
    }
    if let Some(h) = &hysteresis {
        if h.kept_current && h.current_score > 0.0 {
            rules.push(RuleTrace {
                rule: "hysteresis".into(),
                detail: format!(
                    "kept current {} (score {:.2}) over challenger {} (score {:.2}); margin {:.2}",
                    h.current, h.current_score, h.challenger, h.challenger_score, h.margin
                ),
            });
        }
    }

    let reason = if used_exploration {
        format!(
            "exploration: {} selected {} at tier {} (seeded bandit, cost ~{:.2}%)",
            bandit.reason, winner_cand.model, winner_cand.tier, est.expected_pct
        )
    } else if lp.reserve_active && !input.urgent && base_required > effective_required {
        format!(
            "reserve {:.0}%: downgraded from {} to {} ({}/{}, cost ~{:.2}%)",
            input.policy.reserve_pct,
            base_required,
            winner_cand.tier,
            winner_cand.provider,
            winner_cand.model,
            est.expected_pct
        )
    } else if hysteresis
        .as_ref()
        .is_some_and(|h| h.kept_current && h.current != h.challenger)
        && winner_idx != best_idx
    {
        format!(
            "kept current model for prompt-cache continuity ({} / {}, tier {}, cost ~{:.2}%)",
            winner_cand.provider, winner_cand.model, winner_cand.tier, est.expected_pct
        )
    } else {
        format!(
            "tier {} for complexity {} / {} (score {:.1}, cost ~{:.2}%, pressure {:.2})",
            winner_cand.tier,
            input.complexity,
            input.task_type,
            winner_trace.final_score,
            est.expected_pct,
            lp.pressure
        )
    };

    if let Some(w) = lp.weekly_remaining_pct {
        if w < input.policy.reserve_pct && !input.urgent {
            rules.push(RuleTrace {
                rule: "reserve_pressure".into(),
                detail: format!(
                    "weekly remaining {w:.1}% below reserve {:.1}%",
                    input.policy.reserve_pct
                ),
            });
        }
    }

    let trace = RouterTrace {
        policy_version: POLICY_VERSION.into(),
        rules,
        base_required_tier: base_required,
        effective_required_tier: effective_required,
        limit_pressure: lp.pressure,
        tightest_remaining_pct: lp.tightest_remaining_pct,
        weekly_remaining_pct: lp.weekly_remaining_pct,
        reserve_active: lp.reserve_active,
        critical: lp.critical,
        hard_stop: lp.hard_stop,
        candidates: traces,
        hysteresis,
        bandit,
        seed: input.seed,
        rng_value,
    };

    Ok(RouterDecision {
        provider: winner_cand.provider.clone(),
        model: winner_cand.model.clone(),
        effort,
        tier: winner_cand.tier,
        reason,
        confidence,
        alternatives,
        est_cost: est,
        trace,
        fallback_required: lp.critical,
        fallback_reason,
        used_exploration,
    })
}

// ---------------------------------------------------------------------------------------------
// Fallback chain
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FallbackTrigger {
    LimitExhausted,
    RateLimited,
    ProviderDown,
    VerificationFailed,
}

impl FallbackTrigger {
    pub const fn as_str(&self) -> &'static str {
        match self {
            FallbackTrigger::LimitExhausted => "limit_exhausted",
            FallbackTrigger::RateLimited => "rate_limited",
            FallbackTrigger::ProviderDown => "provider_down",
            FallbackTrigger::VerificationFailed => "verification_failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum FallbackStep {
    Tier {
        tier: Tier,
        effort: Option<Effort>,
    },
    Model {
        provider: String,
        model: String,
        tier: Option<Tier>,
        effort: Option<Effort>,
    },
    Local {
        min_strength: u8,
    },
    PaidApi {
        require_user_allow: bool,
    },
}

#[derive(Debug, Clone)]
pub struct FallbackRequest<'a> {
    pub router: &'a RouterInput,
    pub failed_provider: &'a str,
    pub failed_model: &'a str,
    pub attempted: &'a [(String, String)],
    pub trigger: FallbackTrigger,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FallbackDecision {
    pub provider: String,
    pub model: String,
    pub effort: Effort,
    pub tier: Tier,
    pub reason: String,
    pub step_index: usize,
    pub handoff_required: bool,
}

fn fallback_capable(c: &ModelCandidate, input: &RouterInput) -> bool {
    if !c.healthy {
        return false;
    }
    if input.requires_vision && !c.supports_vision {
        return false;
    }
    if c.context_window < input.context_tokens {
        return false;
    }
    if input.has_tools_requirement && !c.supports_tools {
        return false;
    }
    if c.benchmark_passed == Some(false) {
        return false;
    }
    true
}

fn was_attempted(req: &FallbackRequest<'_>, c: &ModelCandidate) -> bool {
    (c.provider == req.failed_provider && c.model == req.failed_model)
        || req
            .attempted
            .iter()
            .any(|(p, m)| p == &c.provider && m == &c.model)
}

fn paid_allowed(require_user_allow: bool, req: &FallbackRequest<'_>) -> bool {
    !require_user_allow || req.router.policy.allow_paid_api || req.router.paid_api_allowed
}

fn pick_best_candidate(
    req: &FallbackRequest<'_>,
    predicate: impl Fn(&ModelCandidate) -> bool,
    require_paid_allow: bool,
) -> Option<ModelCandidate> {
    let lp = limit_pressure(&req.router.limits, &req.router.policy);
    let req_tier = Tier::Micro;
    let mut best: Option<(f64, ModelCandidate)> = None;
    for c in &req.router.candidates {
        if !predicate(c) || was_attempted(req, c) || !fallback_capable(c, req.router) {
            continue;
        }
        if c.paid_api
            && !(paid_allowed(require_paid_allow, req) && paid_allowed(require_paid_allow, req))
        {
            continue;
        }
        if c.paid_api
            && !(req.router.policy.allow_paid_api
                || req.router.paid_api_allowed
                || !require_paid_allow)
        {
            continue;
        }
        let score = score_candidate(c, req.router, req_tier, lp.pressure, false).final_score;
        let better = match &best {
            None => true,
            Some((bs, bc)) => {
                score > *bs + 1e-12
                    || ((score - *bs).abs() <= 1e-12
                        && (c.provider < bc.provider
                            || (c.provider == bc.provider
                                && (c.model < bc.model
                                    || (c.model == bc.model && c.effort < bc.effort)))))
            }
        };
        if better {
            best = Some((score, c.clone()));
        }
    }
    best.map(|(_, c)| c)
}

pub fn select_fallback(
    req: &FallbackRequest<'_>,
    chain: &[FallbackStep],
) -> Result<Option<FallbackDecision>, RouterError> {
    req.router
        .policy
        .validate()
        .map_err(RouterError::InvalidPolicy)?;

    for (step_index, step) in chain.iter().enumerate() {
        let found: Option<(ModelCandidate, Option<Effort>)> = match step {
            FallbackStep::Tier { tier, effort } => pick_best_candidate(
                req,
                |c| c.tier == *tier && !c.local && (!c.paid_api || paid_allowed(true, req)),
                true,
            )
            .map(|c| (c, *effort)),
            FallbackStep::Model {
                provider,
                model,
                tier,
                effort,
            } => {
                let mut matches: Vec<&ModelCandidate> = req
                    .router
                    .candidates
                    .iter()
                    .filter(|c| {
                        &c.provider == provider
                            && &c.model == model
                            && tier.is_none_or(|t| t == c.tier)
                            && fallback_capable(c, req.router)
                            && !was_attempted(req, c)
                            && (!c.paid_api || paid_allowed(true, req))
                    })
                    .collect();
                matches.sort_by(|a, b| a.tier.cmp(&b.tier).then_with(|| a.effort.cmp(&b.effort)));
                matches.first().map(|c| ((*c).clone(), *effort))
            }
            FallbackStep::Local { min_strength } => pick_best_candidate(
                req,
                |c| c.local && c.strength >= *min_strength && !c.paid_api,
                false,
            )
            .map(|c| (c, None)),
            FallbackStep::PaidApi { require_user_allow } => {
                if !paid_allowed(*require_user_allow, req) {
                    None
                } else {
                    pick_best_candidate(req, |c| c.paid_api, *require_user_allow).map(|c| (c, None))
                }
            }
        };
        if let Some((cand, effort_override)) = found {
            return Ok(Some(FallbackDecision {
                provider: cand.provider.clone(),
                model: cand.model.clone(),
                effort: effort_override.unwrap_or(cand.effort),
                tier: cand.tier,
                reason: format!(
                    "{}: switched from {}/{} to {}/{} via fallback step {}",
                    req.trigger.as_str(),
                    req.failed_provider,
                    req.failed_model,
                    cand.provider,
                    cand.model,
                    step_index
                ),
                step_index,
                handoff_required: true,
            }));
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------------------------
// Handoff packet
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffInput {
    pub goal: String,
    pub completed: Vec<String>,
    pub diff_stat: String,
    pub open_questions: Vec<String>,
    pub constraints: Vec<String>,
    pub max_chars: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffPacket {
    pub text: String,
    pub truncated: bool,
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    if max_chars == 0 {
        return String::new();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Build a fixed-size context handoff packet (goal, done, diff, open questions, constraints).
pub fn build_handoff(input: &HandoffInput) -> HandoffPacket {
    let sections: [(&str, String, f64); 5] = [
        ("Goal", input.goal.clone(), 3.0),
        ("Done", input.completed.join("; "), 2.0),
        ("Diff", input.diff_stat.clone(), 1.0),
        ("Open questions", input.open_questions.join("; "), 1.0),
        ("Constraints", input.constraints.join("; "), 2.0),
    ];
    let render = |contents: &[String]| -> String {
        let mut out = String::new();
        for (i, (header, _, _)) in sections.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str("## ");
            out.push_str(header);
            out.push('\n');
            out.push_str(&contents[i]);
            out.push('\n');
        }
        out
    };
    let full_contents: Vec<String> = sections.iter().map(|(_, c, _)| c.clone()).collect();
    let full = render(&full_contents);
    if full.chars().count() <= input.max_chars {
        return HandoffPacket {
            text: full,
            truncated: false,
        };
    }
    // Reserve space for headers/newlines, distribute the remaining budget weighted by importance.
    let headers_len: usize = sections
        .iter()
        .map(|(h, _, _)| h.chars().count() + 5) // "## " + header + "\n"
        .sum();
    let separators = sections.len().saturating_sub(1);
    let total_chars = input.max_chars;
    let available = total_chars.saturating_sub(headers_len + separators + 1);
    let weight_sum: f64 = sections.iter().map(|(_, _, w)| *w).sum();
    let mut remaining_budget = available;
    let mut contents: Vec<String> = Vec::with_capacity(sections.len());
    for (i, (_, content, weight)) in sections.iter().enumerate() {
        let share = if i == sections.len() - 1 {
            remaining_budget
        } else {
            ((available as f64) * (*weight) / weight_sum).floor() as usize
        };
        let share = share.min(remaining_budget);
        contents.push(truncate_chars(content, share));
        remaining_budget -= share.min(content.chars().count());
    }
    let mut text = render(&contents);
    if text.chars().count() > total_chars {
        text = truncate_chars(&text, total_chars);
    }
    HandoffPacket {
        text,
        truncated: true,
    }
}
