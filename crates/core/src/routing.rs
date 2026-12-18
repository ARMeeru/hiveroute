//! Glue between persisted state, provider catalogs, the classifier and the pure router.

use crate::config::{AppConfig, RouterSettings};
use crate::error::CoreError;
use crate::models::ModelStatRow;
use crate::registry::ProviderRegistry;
use hive_classifier::{
    Classification, LocalLlmClassifier, OpenAiCompatBackend, RuleClassifier,
    TaskType as ClassifierTaskType,
};
use hive_providers::{
    AuthState, CostClass, ModelInfo, ProviderCapabilities, ProviderKind, UsageSnapshot,
};
use hive_router::{
    Effort, LimitWindow, ModelCandidate, OutcomeCell, Pin, RouterDecision, RouterInput,
    RouterPolicy, RoutingMode, TaskType, Tier,
};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct ProviderSnapshot {
    pub id: String,
    pub kind: ProviderKind,
    pub models: Vec<ModelInfo>,
    pub caps: ProviderCapabilities,
    pub usage: UsageSnapshot,
    pub auth: AuthState,
    pub healthy: bool,
    pub last_error: Option<String>,
}

/// Query every registered provider for its runtime catalog, capabilities and limits.
/// Failures are recorded in the circuit breaker and reported in the snapshot instead of
/// aborting catalog collection.
pub fn collect_provider_snapshots(registry: &ProviderRegistry) -> Vec<ProviderSnapshot> {
    let mut out = Vec::new();
    for id in registry.ids() {
        let Some(shared) = registry.get(&id) else {
            continue;
        };
        // Check health before touching the provider; half-open probes are allowed.
        let available_before = registry.is_available(&id);
        if !available_before {
            out.push(ProviderSnapshot {
                id: id.clone(),
                kind: shared.lock().unwrap_or_else(|p| p.into_inner()).kind(),
                models: Vec::new(),
                caps: shared
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .capabilities(),
                usage: UsageSnapshot::default(),
                auth: AuthState::Unknown("circuit breaker open".into()),
                healthy: false,
                last_error: Some("circuit breaker open".into()),
            });
            continue;
        }
        let (kind, caps, models_res, usage_res, auth) = {
            let mut guard = shared.lock().unwrap_or_else(|p| p.into_inner());
            let kind = guard.kind();
            let caps = guard.capabilities();
            let models = guard.list_models();
            let usage = guard.usage();
            let auth = guard.auth_state();
            (kind, caps, models, usage, auth)
        };
        let mut errors = Vec::new();
        let models = match models_res {
            Ok(m) => m,
            Err(e) => {
                registry.note_failure(&id, format!("model/list failed: {e}"));
                errors.push(format!("model/list failed: {e}"));
                Vec::new()
            }
        };
        let usage = match usage_res {
            Ok(u) => u,
            Err(e) => {
                errors.push(format!("rate limits unavailable: {e}"));
                UsageSnapshot::default()
            }
        };
        let healthy = !models.is_empty() && errors.is_empty();
        if errors.is_empty() {
            registry.note_success(&id);
        }
        out.push(ProviderSnapshot {
            id,
            kind,
            models,
            caps,
            usage,
            auth,
            healthy,
            last_error: if errors.is_empty() {
                None
            } else {
                Some(errors.join("; "))
            },
        });
    }
    out
}

/// Drop models disabled by persisted user preferences from a snapshot before routing.
/// When every model of a provider is disabled the snapshot records why, so the
/// no-eligible-candidate error stays actionable instead of saying "no models".
pub fn retain_enabled_models(
    snapshot: &mut ProviderSnapshot,
    disabled: &HashSet<(String, String)>,
) {
    if disabled.is_empty() {
        return;
    }
    let had_models = !snapshot.models.is_empty();
    let provider = snapshot.id.clone();
    snapshot
        .models
        .retain(|m| !disabled.contains(&(provider.clone(), m.id.clone())));
    if had_models && snapshot.models.is_empty() {
        let note = "all models disabled in provider model preferences";
        snapshot.last_error = Some(match snapshot.last_error.take() {
            Some(existing) => format!("{existing}; {note}"),
            None => note.to_string(),
        });
    }
}

pub fn tier_from_strength(strength_hint: u8) -> Tier {
    match strength_hint {
        0 | 1 => Tier::Micro,
        2 => Tier::Low,
        3 => Tier::Medium,
        _ => Tier::High,
    }
}

pub fn effort_from_default(default_effort: &str) -> Effort {
    match default_effort.to_ascii_lowercase().as_str() {
        "minimal" | "low" | "none" => Effort::Low,
        "high" | "xhigh" | "max" => Effort::High,
        _ => Effort::Medium,
    }
}

/// Convert runtime model catalog entries into router candidates. No model names are special-cased.
pub fn build_candidates(
    snapshot: &ProviderSnapshot,
    settings: &RouterSettings,
    stats: &[ModelStatRow],
) -> Vec<ModelCandidate> {
    if !snapshot.healthy {
        return Vec::new();
    }
    let mut agg: HashMap<(String, String), (i64, i64)> = HashMap::new();
    for s in stats {
        let e = agg
            .entry((s.provider.clone(), s.model.clone()))
            .or_insert((0, 0));
        e.0 += s.turns;
        e.1 += s.successes;
    }
    let mut out = Vec::new();
    for m in &snapshot.models {
        if m.hidden {
            continue;
        }
        let tier = tier_from_strength(m.strength_hint);
        let is_local =
            snapshot.caps.local || matches!(m.cost_class, CostClass::Free) && snapshot.caps.local;
        let is_metered = matches!(m.cost_class, CostClass::Metered) || snapshot.caps.paid_api;
        let is_subscription =
            matches!(m.cost_class, CostClass::Subscription) && snapshot.caps.subscription;
        let cost_pct = if snapshot.caps.local {
            0.0
        } else {
            settings.cost_pct_by_tier[tier.index() as usize]
        };
        let (turns, successes) = agg
            .get(&(snapshot.id.clone(), m.id.clone()))
            .copied()
            .unwrap_or((0, 0));
        let (success_rate, samples) = if turns > 0 {
            (successes as f64 / turns as f64, turns as u64)
        } else {
            (0.5, 0)
        };
        out.push(ModelCandidate {
            provider: snapshot.id.clone(),
            model: m.id.clone(),
            tier,
            effort: effort_from_default(&m.default_effort),
            strength: m.strength_hint,
            context_window: m.context_window,
            supports_tools: m.supports_tools && snapshot.caps.tools,
            supports_vision: m.supports_vision && snapshot.caps.vision,
            local: is_local,
            subscription: is_subscription && !is_metered,
            paid_api: is_metered,
            healthy: snapshot.healthy,
            cost_pct,
            success_rate,
            samples,
            benchmark_passed: None,
        });
    }
    out
}

pub fn limits_from_usage(usage: &UsageSnapshot) -> Vec<LimitWindow> {
    if !usage.available {
        return Vec::new();
    }
    usage
        .limits
        .iter()
        .map(|w| LimitWindow {
            // Windows with unknown duration still contribute pressure under duration 0; the UI
            // displays them as "unknown window". Duration identities 300/10080 are preserved.
            duration_mins: w.window_mins.unwrap_or(0),
            used_pct: w.used_pct,
            resets_at: w.resets_at_unix.map(|t| t.to_string()),
        })
        .collect()
}

pub fn latest_limits(snapshots: &[ProviderSnapshot]) -> Vec<LimitWindow> {
    // Prefer the Codex provider's subscription limits for routing pressure; if multiple
    // subscription providers report limits, merge windows (the tightest pressure wins later).
    let mut all = Vec::new();
    for s in snapshots {
        if s.kind == ProviderKind::Codex || s.caps.subscription {
            all.extend(limits_from_usage(&s.usage));
        }
    }
    all
}

pub fn classifier_task_to_router(tt: ClassifierTaskType) -> TaskType {
    match tt {
        ClassifierTaskType::BugFix => TaskType::BugFix,
        ClassifierTaskType::Feature => TaskType::Feature,
        ClassifierTaskType::Refactor => TaskType::Refactor,
        ClassifierTaskType::Tests => TaskType::Tests,
        ClassifierTaskType::Docs => TaskType::Docs,
        ClassifierTaskType::Blender => TaskType::Blender,
        ClassifierTaskType::Photoshop => TaskType::Photoshop,
        ClassifierTaskType::Research => TaskType::Research,
        ClassifierTaskType::Mechanical => TaskType::Mechanical,
        ClassifierTaskType::Security => TaskType::Security,
        ClassifierTaskType::Other => TaskType::Other,
    }
}

pub fn classify(goal: &str, files: &[String]) -> Classification {
    RuleClassifier::new().classify(goal, files)
}

/// Optional local-LLM classification using a strict JSON backend; errors fall back to rules.
pub fn classify_with_config(
    goal: &str,
    files: &[String],
    settings: &RouterSettings,
    api_key: Option<String>,
) -> Classification {
    if settings.classifier_local_enabled {
        if let (Some(base), Some(model)) =
            (&settings.classifier_base_url, &settings.classifier_model)
        {
            if !base.trim().is_empty() && !model.trim().is_empty() {
                let backend = OpenAiCompatBackend::new(base.clone(), model.clone(), api_key);
                let classifier = LocalLlmClassifier::new(
                    Box::new(backend),
                    RuleClassifier::new(),
                    settings.classifier_timeout_ms,
                );
                return classifier.classify(goal, files);
            }
        }
    }
    classify(goal, files)
}

pub struct RouteQuery<'a> {
    pub task_id: &'a str,
    pub prompt: &'a str,
    pub files: &'a [String],
    pub context_tokens: u64,
    pub classification: &'a Classification,
    pub mode: RoutingMode,
    pub budget_pct: Option<f64>,
    pub urgent: bool,
    pub pinned: Option<Pin>,
    pub limits: Vec<LimitWindow>,
    pub candidates: Vec<ModelCandidate>,
    pub current: Option<hive_router::CurrentRoute>,
    pub cache_boundary: bool,
    pub escalation_level: u8,
    pub history: Vec<OutcomeCell>,
    pub requires_vision: bool,
    pub seed: u64,
}

pub fn build_router_input(query: RouteQuery<'_>, config: &AppConfig) -> RouterInput {
    RouterInput {
        task_id: query.task_id.to_string(),
        prompt: query.prompt.to_string(),
        task_type: classifier_task_to_router(query.classification.task_type),
        context_tokens: query.context_tokens,
        complexity: query.classification.complexity.clamp(1, 5),
        needs_deep_reasoning: query.classification.needs_deep_reasoning,
        requires_vision: query.requires_vision,
        has_tools_requirement: true,
        mode: query.mode,
        budget_pct: query.budget_pct,
        urgent: query.urgent,
        pinned: query.pinned,
        limits: query.limits,
        candidates: query.candidates,
        current: query.current,
        cache_boundary: query.cache_boundary,
        escalation_level: query.escalation_level,
        history: query.history,
        seed: query.seed,
        policy: config.router.policy(),
        paid_api_allowed: config.router.allow_paid_api,
    }
}

/// Convenience wrapper: build input from a query and route.
pub fn route_query(query: RouteQuery<'_>, config: &AppConfig) -> Result<RouterDecision, CoreError> {
    let input = build_router_input(query, config);
    Ok(hive_router::route(&input)?)
}

pub fn router_policy(settings: &RouterSettings) -> RouterPolicy {
    settings.policy()
}

/// Record usage snapshots from a catalog pass (if any windows were returned).
pub fn record_snapshots_usage(
    store: &crate::store::Store,
    snapshots: &[ProviderSnapshot],
    turn_id: Option<&str>,
    task_id: Option<&str>,
) -> Result<(), CoreError> {
    for s in snapshots {
        if s.usage.available {
            store.record_usage_sample(&s.id, turn_id, task_id, &s.usage)?;
        }
    }
    Ok(())
}

/// A helper used by tests and callers to wait until a breaker cooldown passes without sleeping.
pub fn breaker_available_at(registry: &ProviderRegistry, id: &str, now: Instant) -> bool {
    let _ = now;
    registry.is_available(id)
}
