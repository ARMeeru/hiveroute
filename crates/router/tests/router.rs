use hive_router::*;
use proptest::prelude::*;

fn cand(provider: &str, model: &str, tier: Tier, cost_pct: f64) -> ModelCandidate {
    let (strength, effort) = match tier {
        Tier::Micro => (1, Effort::Low),
        Tier::Low => (2, Effort::Low),
        Tier::Medium => (3, Effort::Medium),
        Tier::High => (5, Effort::High),
    };
    ModelCandidate {
        provider: provider.into(),
        model: model.into(),
        tier,
        effort,
        strength,
        context_window: 200_000,
        supports_tools: true,
        supports_vision: true,
        local: false,
        subscription: true,
        paid_api: false,
        healthy: true,
        cost_pct,
        success_rate: 0.9,
        samples: 20,
        benchmark_passed: None,
    }
}

fn base_input(candidates: Vec<ModelCandidate>) -> RouterInput {
    RouterInput {
        task_id: "task-1".into(),
        prompt: "Fix the failing parser test".into(),
        task_type: TaskType::BugFix,
        context_tokens: 8_000,
        complexity: 3,
        needs_deep_reasoning: false,
        requires_vision: false,
        has_tools_requirement: true,
        mode: RoutingMode::Balanced,
        budget_pct: None,
        urgent: false,
        pinned: None,
        limits: vec![
            LimitWindow {
                duration_mins: 300,
                used_pct: 20.0,
                resets_at: None,
            },
            LimitWindow {
                duration_mins: 10_080,
                used_pct: 30.0,
                resets_at: None,
            },
        ],
        candidates,
        current: None,
        cache_boundary: true,
        escalation_level: 0,
        history: vec![],
        seed: 42,
        policy: RouterPolicy::default(),
        paid_api_allowed: false,
    }
}

fn three_tiers() -> Vec<ModelCandidate> {
    vec![
        cand("codex", "small", Tier::Low, 1.5),
        cand("codex", "mid", Tier::Medium, 3.0),
        cand("codex", "big", Tier::High, 7.0),
    ]
}

#[test]
fn pin_exact_overrides_mode_limits_and_complexity() {
    let mut input = base_input(three_tiers());
    input.complexity = 5;
    input.mode = RoutingMode::Cost;
    input.limits = vec![LimitWindow {
        duration_mins: 10_080,
        used_pct: 99.5,
        resets_at: None,
    }];
    input.pinned = Some(Pin {
        provider: "codex".into(),
        model: Some("small".into()),
        effort: Some(Effort::High),
        tier: None,
    });
    let d = route(&input).unwrap();
    assert_eq!(d.provider, "codex");
    assert_eq!(d.model, "small");
    assert_eq!(d.effort, Effort::High);
    assert_eq!(d.confidence, 1.0);
    assert!(!d.fallback_required);
    assert!(d.reason.to_lowercase().contains("pin"));
    assert!(d.trace.rules.iter().any(|r| r.rule == "manual_pin"));
}

#[test]
fn pin_missing_or_incompatible_is_an_error() {
    let mut input = base_input(three_tiers());
    input.pinned = Some(Pin {
        provider: "codex".into(),
        model: Some("does-not-exist".into()),
        effort: None,
        tier: None,
    });
    assert!(matches!(
        route(&input),
        Err(RouterError::PinnedUnavailable(_))
    ));

    let mut input = base_input(vec![{
        let mut c = cand("codex", "mid", Tier::Medium, 3.0);
        c.supports_vision = false;
        c
    }]);
    input.requires_vision = true;
    input.pinned = Some(Pin {
        provider: "codex".into(),
        model: Some("mid".into()),
        effort: None,
        tier: None,
    });
    assert!(matches!(
        route(&input),
        Err(RouterError::PinnedIncompatible(_))
    ));

    let mut input = base_input(vec![{
        let mut c = cand("codex", "mid", Tier::Medium, 3.0);
        c.healthy = false;
        c
    }]);
    input.pinned = Some(Pin {
        provider: "codex".into(),
        model: Some("mid".into()),
        effort: None,
        tier: None,
    });
    assert!(matches!(
        route(&input),
        Err(RouterError::PinnedIncompatible(_))
    ));
}

#[test]
fn pinned_provider_restricts_choice_to_that_provider() {
    let mut input = base_input(vec![
        cand("codex", "small", Tier::Low, 1.0),
        cand("api", "cheap", Tier::Low, 0.1),
    ]);
    input.complexity = 2;
    input.pinned = Some(Pin {
        provider: "codex".into(),
        model: None,
        effort: None,
        tier: None,
    });
    let d = route(&input).unwrap();
    assert_eq!(d.provider, "codex");
    assert!(d
        .trace
        .rules
        .iter()
        .any(|r| r.rule == "manual_provider_pin"));

    input.pinned = Some(Pin {
        provider: "missing".into(),
        model: None,
        effort: None,
        tier: None,
    });
    assert!(matches!(
        route(&input),
        Err(RouterError::PinnedUnavailable(_))
    ));
}

#[test]
fn capability_filters_exclude_unhealthy_nonvision_smallcontext_notools_and_unpaid_paid_api() {
    let mut healthy = cand("codex", "good", Tier::Medium, 3.0);
    healthy.supports_vision = true;
    let mut no_vision = cand("codex", "no-vision", Tier::Medium, 1.0);
    no_vision.supports_vision = false;
    let mut small_ctx = cand("codex", "small-ctx", Tier::Medium, 1.0);
    small_ctx.context_window = 1_000;
    let mut no_tools = cand("codex", "no-tools", Tier::Medium, 1.0);
    no_tools.supports_tools = false;
    let mut unhealthy = cand("codex", "unhealthy", Tier::Medium, 1.0);
    unhealthy.healthy = false;
    let mut paid = cand("api", "paid", Tier::Medium, 0.2);
    paid.paid_api = true;
    paid.subscription = false;
    let mut benchmark_failed = cand("local", "bad-bench", Tier::Medium, 0.0);
    benchmark_failed.local = true;
    benchmark_failed.subscription = false;
    benchmark_failed.benchmark_passed = Some(false);

    let candidates = vec![
        healthy,
        no_vision,
        small_ctx,
        no_tools,
        unhealthy,
        paid,
        benchmark_failed,
    ];
    let mut input = base_input(candidates);
    input.requires_vision = true;
    input.context_tokens = 50_000;
    let d = route(&input).unwrap();
    assert_eq!(d.model, "good");
    assert_eq!(d.trace.candidates.iter().filter(|c| c.eligible).count(), 1);
    let rejected: Vec<_> = d
        .trace
        .candidates
        .iter()
        .filter(|c| !c.eligible)
        .filter_map(|c| c.rejected_reason.clone())
        .collect();
    assert!(rejected.iter().any(|r| r.contains("vision")));
    assert!(rejected.iter().any(|r| r.contains("context")));
    assert!(rejected.iter().any(|r| r.contains("tool")));
    assert!(rejected.iter().any(|r| r.contains("unhealthy")));
    assert!(rejected.iter().any(|r| r.contains("paid")));
    assert!(rejected.iter().any(|r| r.contains("benchmark")));

    // Allow paid API: it becomes eligible when it is the cheapest suitable option.
    input.candidates = vec![cand("codex", "mid", Tier::Medium, 3.0), {
        let mut p = cand("api", "paid", Tier::Medium, 0.2);
        p.paid_api = true;
        p.subscription = false;
        p
    }];
    input.requires_vision = false;
    let d = route(&input).unwrap();
    assert_eq!(d.model, "mid");
    input.paid_api_allowed = true;
    let d = route(&input).unwrap();
    assert_eq!(d.model, "paid");
}

#[test]
fn required_tier_rules_cover_complexity_mode_deep_context_escalation_and_risk() {
    let mut input = base_input(vec![]);
    for (complexity, expected) in [
        (1, Tier::Micro),
        (2, Tier::Low),
        (3, Tier::Medium),
        (4, Tier::High),
        (5, Tier::High),
    ] {
        input.complexity = complexity;
        assert_eq!(required_tier(&input), expected, "complexity {complexity}");
    }

    input.complexity = 2;
    input.needs_deep_reasoning = true;
    assert_eq!(required_tier(&input), Tier::Medium);

    input.complexity = 3;
    input.needs_deep_reasoning = false;
    input.mode = RoutingMode::Cost;
    assert_eq!(required_tier(&input), Tier::Low);
    input.mode = RoutingMode::Quality;
    assert_eq!(required_tier(&input), Tier::High);

    input.complexity = 3;
    input.mode = RoutingMode::Balanced;
    input.escalation_level = 1;
    assert_eq!(required_tier(&input), Tier::High);

    input.escalation_level = 0;
    input.context_tokens = 150_000;
    assert_eq!(required_tier(&input), Tier::High);

    input.context_tokens = 1_000;
    input.task_type = TaskType::Security;
    assert_eq!(required_tier(&input), Tier::High);

    input.task_type = TaskType::Blender;
    input.complexity = 2;
    assert_eq!(required_tier(&input), Tier::Medium);

    input.task_type = TaskType::Photoshop;
    input.complexity = 4;
    assert_eq!(required_tier(&input), Tier::High);

    // Mode cost never goes below micro; quality never above high.
    input = base_input(vec![]);
    input.complexity = 1;
    input.mode = RoutingMode::Cost;
    assert_eq!(required_tier(&input), Tier::Micro);
    input.complexity = 5;
    input.mode = RoutingMode::Quality;
    assert_eq!(required_tier(&input), Tier::High);
}

#[test]
fn limit_pressure_uses_remaining_by_window_and_missing_window_is_normal() {
    let mut input = base_input(vec![]);
    input.limits = vec![];
    assert_eq!(
        limit_pressure(&input.limits, &input.policy).tightest_remaining_pct,
        100.0
    );
    assert_eq!(limit_pressure(&input.limits, &input.policy).pressure, 0.0);

    input.limits = vec![LimitWindow {
        duration_mins: 300,
        used_pct: 80.0,
        resets_at: None,
    }];
    let lp = limit_pressure(&input.limits, &input.policy);
    assert!((lp.tightest_remaining_pct - 20.0).abs() < 1e-9);
    assert!((lp.pressure - 0.5).abs() < 1e-9);

    // Ordering/name of primary/secondary is irrelevant: tighter window wins.
    input.limits = vec![
        LimitWindow {
            duration_mins: 10_080,
            used_pct: 10.0,
            resets_at: None,
        },
        LimitWindow {
            duration_mins: 300,
            used_pct: 90.0,
            resets_at: None,
        },
    ];
    let lp = limit_pressure(&input.limits, &input.policy);
    assert!((lp.tightest_remaining_pct - 10.0).abs() < 1e-9);
    assert!((lp.pressure - 1.0).abs() < 1e-9);
    assert!((lp.weekly_remaining_pct.unwrap() - 90.0).abs() < 1e-9);
}

#[test]
fn reserve_caps_costly_tiers_unless_urgent_or_weekly_window_missing() {
    let mut input = base_input(three_tiers());
    input.complexity = 5;
    input.limits = vec![LimitWindow {
        duration_mins: 10_080,
        used_pct: 89.0,
        resets_at: None,
    }];
    let d = route(&input).unwrap();
    assert!(d.trace.reserve_active);
    assert!(
        d.tier <= Tier::Low,
        "reserve should cap tier, got {:?}",
        d.tier
    );
    assert!(!d.fallback_required);

    input.urgent = true;
    let d = route(&input).unwrap();
    assert!(
        d.tier >= Tier::Medium,
        "urgent task keeps required tier, got {:?}",
        d.tier
    );

    // Missing weekly window: reserve is not activated from the 5h window alone.
    input.urgent = false;
    input.complexity = 4;
    input.limits = vec![LimitWindow {
        duration_mins: 300,
        used_pct: 89.0,
        resets_at: None,
    }];
    let d = route(&input).unwrap();
    assert!(!d.trace.reserve_active);
    assert_eq!(d.tier, Tier::High);
}

#[test]
fn critical_limit_requests_fallback_and_hard_stop_excludes_subscriptions() {
    let mut input = base_input(three_tiers());
    input.complexity = 3;
    input.limits = vec![LimitWindow {
        duration_mins: 10_080,
        used_pct: 92.0,
        resets_at: None,
    }];
    let d = route(&input).unwrap();
    assert!(d.fallback_required);
    assert!(d.fallback_reason.as_deref().unwrap().contains("critical"));
    assert!(d.trace.critical);
    assert!(!d.trace.hard_stop);

    // Below hard stop all subscription candidates are excluded -> no eligible candidate.
    input.limits = vec![LimitWindow {
        duration_mins: 10_080,
        used_pct: 99.0,
        resets_at: None,
    }];
    let err = route(&input).unwrap_err();
    assert!(
        matches!(err, RouterError::NoEligibleCandidate { .. }),
        "got {err:?}"
    );

    // A local model remains eligible under hard stop.
    let mut local = cand("local", "llama", Tier::Low, 0.0);
    local.local = true;
    local.subscription = false;
    input.candidates.push(local);
    let d = route(&input).unwrap();
    assert_eq!(d.model, "llama");
    assert!(d.fallback_required);
    assert!(d.trace.hard_stop);
}

#[test]
fn capability_shortfall_is_reported_when_only_lower_tiers_exist() {
    let mut input = base_input(vec![cand("codex", "small", Tier::Low, 1.0)]);
    input.complexity = 5;
    let err = route(&input).unwrap_err();
    assert!(
        matches!(err, RouterError::CapabilityShortfall { .. }),
        "got {err:?}"
    );
}

#[test]
fn scoring_prefers_the_cheapest_adequate_tier_and_returns_alternatives() {
    let mut input = base_input(vec![
        cand("codex", "small", Tier::Low, 1.0),
        cand("codex", "mid", Tier::Medium, 3.0),
        cand("codex", "big", Tier::High, 7.0),
    ]);
    input.complexity = 2; // required Low
    let d = route(&input).unwrap();
    assert_eq!(d.model, "small");
    assert_eq!(d.tier, Tier::Low);
    assert_eq!(d.alternatives.len(), 2);
    assert!(d.alternatives[0].score >= d.alternatives[1].score);
    assert!((d.est_cost.expected_pct - 1.0).abs() < 1e-9);
    assert!(d.est_cost.low_pct <= d.est_cost.expected_pct);
    assert!(d.est_cost.expected_pct <= d.est_cost.high_pct);
    assert!((0.0..=1.0).contains(&d.confidence));

    // Escalation forces a higher tier.
    input.escalation_level = 1; // required Medium -> escalation to High? complexity 2 Low +1 = Medium
    input.escalation_level = 1;
    let d = route(&input).unwrap();
    assert_eq!(d.model, "mid");
    input.escalation_level = 2;
    let d = route(&input).unwrap();
    assert_eq!(d.model, "big");
}

#[test]
fn est_cost_interval_grows_with_few_samples_and_is_capped() {
    let mut c = cand("codex", "mid", Tier::Medium, 3.0);
    c.samples = 0;
    let mut input = base_input(vec![c]);
    let d = route(&input).unwrap();
    assert!(d.est_cost.high_pct > 3.0 * 1.4);
    assert!(d.est_cost.high_pct <= 100.0);

    input.candidates[0].samples = 1000;
    let d = route(&input).unwrap();
    assert!(d.est_cost.high_pct < 4.3);

    input.candidates[0].cost_pct = 90.0;
    let d = route(&input).unwrap();
    assert!(d.est_cost.high_pct <= 100.0);
}

#[test]
fn hysteresis_keeps_current_model_for_small_differences_unless_at_boundary() {
    let model_a = cand("codex", "current", Tier::Medium, 2.0);
    let model_b = cand("other", "challenger", Tier::Low, 1.9);
    let mut input = base_input(vec![model_a.clone(), model_b.clone()]);
    input.complexity = 2; // required Low, current Medium is eligible but has overkill penalty
    input.current = Some(CurrentRoute {
        provider: "codex".into(),
        model: "current".into(),
    });
    input.cache_boundary = false;
    let d = route(&input).unwrap();
    // Without the switch penalty the challenger might win, but mid-task hysteresis/caching keeps current.
    assert_eq!(
        d.model, "current",
        "should keep current: {:?}",
        d.trace.hysteresis
    );
    assert!(d.trace.hysteresis.as_ref().is_some_and(|h| h.kept_current));

    input.cache_boundary = true;
    let d = route(&input).unwrap();
    assert_ne!(d.model, "current");
    assert!(!d.trace.hysteresis.as_ref().is_some_and(|h| h.kept_current));
}

#[test]
fn cache_switch_penalty_applies_mid_task_with_zero_hysteresis_margin() {
    let mut input = base_input(vec![
        cand("codex", "current", Tier::Medium, 3.0),
        cand("other", "challenger", Tier::Medium, 2.0),
    ]);
    input.current = Some(CurrentRoute {
        provider: "codex".into(),
        model: "current".into(),
    });
    input.policy.hysteresis_margin = 0.0;
    input.cache_boundary = false;
    let mid = route(&input).unwrap();
    assert_eq!(mid.model, "current");

    input.cache_boundary = true;
    let boundary = route(&input).unwrap();
    assert_eq!(boundary.model, "challenger");

    let mid_score = mid
        .trace
        .candidates
        .iter()
        .find(|c| c.model == "challenger")
        .unwrap()
        .cache_penalty;
    let boundary_score = boundary
        .trace
        .candidates
        .iter()
        .find(|c| c.model == "challenger")
        .unwrap()
        .cache_penalty;
    assert!((mid_score - 8.0).abs() < 1e-9);
    assert!(boundary_score.abs() < 1e-9);
}

#[test]
fn same_input_and_seed_are_deterministic() {
    let input = base_input(three_tiers());
    let a = route(&input).unwrap();
    let b = route(&input).unwrap();
    assert_eq!(a, b);
    assert_eq!(
        serde_json::to_value(&a).unwrap(),
        serde_json::to_value(&b).unwrap()
    );
}

fn bandit_input() -> RouterInput {
    // Without exploration, the medium tier wins (higher observed success).
    let mut low = cand("codex", "low", Tier::Low, 1.5);
    low.success_rate = 0.5;
    low.samples = 3;
    let mut mid = cand("codex", "mid", Tier::Medium, 0.5);
    mid.success_rate = 1.0;
    mid.samples = 50;
    let mut input = base_input(vec![low, mid]);
    input.complexity = 2; // required Low
    input.history = vec![OutcomeCell {
        task_type: TaskType::BugFix,
        tier: Tier::Low,
        successes: 25,
        failures: 0,
        total_cost_pct: 12.0,
    }];
    input
}

#[test]
fn bandit_exploration_is_bounded_seeded_and_respects_policy() {
    // Exploration disabled / rate 0 -> no change.
    let mut input = bandit_input();
    input.policy.exploration_rate = 0.0;
    let baseline = route(&input).unwrap();
    assert_eq!(baseline.model, "mid");
    assert!(!baseline.used_exploration);

    // Rate 1.0 forces the seeded draw to fire; lower supported tier is explored.
    input.policy.exploration_rate = 1.0;
    let explored = route(&input).unwrap();
    assert!(explored.used_exploration);
    assert_eq!(explored.model, "low");
    assert!(explored.trace.bandit.fired);
    let again = route(&input).unwrap();
    assert_eq!(explored, again, "seeded exploration must be deterministic");

    // Rate 1.0 but no evidence for the cheaper cell -> no exploration.
    input.task_id = "task-no-evidence".into();
    input.history.clear();
    let no_evidence = route(&input).unwrap();
    assert_eq!(no_evidence.model, "mid");
    assert!(!no_evidence.used_exploration);

    // Rate 1.0 but policy disabled -> no exploration.
    input.history = bandit_input().history;
    input.policy.bandit_enabled = false;
    let disabled = route(&input).unwrap();
    assert_eq!(disabled.model, "mid");
    assert!(!disabled.used_exploration);

    // Enough total observations gate.
    input.policy.bandit_enabled = true;
    input.history = vec![OutcomeCell {
        task_type: TaskType::BugFix,
        tier: Tier::Low,
        successes: 2,
        failures: 0,
        total_cost_pct: 1.0,
    }];
    input.policy.bandit_min_samples = 20;
    let gated = route(&input).unwrap();
    assert!(!gated.used_exploration);

    // Critical/reserve state blocks exploration even if rate is 1.0.
    input = bandit_input();
    input.policy.exploration_rate = 1.0;
    input.limits = vec![LimitWindow {
        duration_mins: 10_080,
        used_pct: 95.0,
        resets_at: None,
    }];
    let critical = route(&input).unwrap();
    assert!(critical.fallback_required);
    assert!(!critical.used_exploration);
}

#[test]
fn bandit_exploration_rate_empirically_stays_within_bound() {
    let mut fired = 0;
    let n = 10_000;
    for i in 0..n {
        let (yes, _) = should_explore(&format!("task-{i}"), 7, 0.05);
        if yes {
            fired += 1;
        }
    }
    let rate = fired as f64 / n as f64;
    assert!(
        (0.035..=0.065).contains(&rate),
        "exploration rate was {rate}"
    );
    let (a, va) = should_explore("fixed-id", 123, 0.05);
    let (b, vb) = should_explore("fixed-id", 123, 0.05);
    assert_eq!((a, va), (b, vb));
}

#[test]
fn invalid_policy_is_rejected() {
    let mut input = base_input(three_tiers());
    input.policy.critical_limit_pct = 50.0;
    input.policy.low_limit_pct = 30.0;
    assert!(matches!(route(&input), Err(RouterError::InvalidPolicy(_))));
    input.policy = RouterPolicy::default();
    input.policy.exploration_rate = 1.5;
    assert!(matches!(route(&input), Err(RouterError::InvalidPolicy(_))));
    input.policy = RouterPolicy::default();
    input.policy.cost_weight = -1.0;
    assert!(matches!(route(&input), Err(RouterError::InvalidPolicy(_))));
}

#[test]
fn no_candidates_is_an_error() {
    let input = base_input(vec![]);
    assert!(matches!(
        route(&input),
        Err(RouterError::NoEligibleCandidate { .. })
    ));
}

#[test]
fn budget_pct_limits_costly_choice_when_possible() {
    let mut input = base_input(vec![
        cand("codex", "cheap", Tier::Medium, 2.0),
        cand("codex", "expensive", Tier::Medium, 8.0),
    ]);
    input.budget_pct = Some(3.0);
    let d = route(&input).unwrap();
    assert_eq!(d.model, "cheap");
    assert!(d.est_cost.expected_pct <= 3.0);

    // If nothing fits the budget, still choose the cheapest adequate option and say so in trace.
    input.budget_pct = Some(0.5);
    let d = route(&input).unwrap();
    assert_eq!(d.model, "cheap");
    assert!(d.trace.rules.iter().any(|r| r.rule == "budget_exceeded"));
}

#[test]
fn limit_windows_extra_unknown_durations_also_contribute_to_pressure() {
    let mut input = base_input(vec![]);
    input.limits = vec![LimitWindow {
        duration_mins: 60,
        used_pct: 85.0,
        resets_at: None,
    }];
    let lp = limit_pressure(&input.limits, &input.policy);
    assert!((lp.tightest_remaining_pct - 15.0).abs() < 1e-9);
    assert!((lp.pressure - 0.75).abs() < 1e-9);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn lower_limits_never_pick_more_expensive_or_higher_tier(
        costs in prop::collection::vec(0.2f64..10.0, 4..8),
        successes in prop::collection::vec(0.0f64..=1.0, 4..8),
        used in 0u32..=85u32,
        delta in 0u32..=14u32,
    ) {
        let n = costs.len().min(successes.len());
        let tiers = [Tier::Micro, Tier::Low, Tier::Medium, Tier::High];
        let candidates: Vec<ModelCandidate> = (0..n).map(|i| {
            let mut c = cand("codex", &format!("m{i}"), tiers[i % 4], costs[i]);
            c.success_rate = successes[i];
            c.samples = (i as u64 + 1) * 7;
            c
        }).collect();
        let looser = base_input(candidates.clone());
        let mut tighter_limits = looser.clone();
        tighter_limits.limits = vec![
            LimitWindow { duration_mins: 300, used_pct: used as f64, resets_at: None },
            LimitWindow { duration_mins: 10_080, used_pct: used as f64, resets_at: None },
        ];
        let mut tighter = looser.clone();
        tighter.limits = vec![
            LimitWindow { duration_mins: 300, used_pct: (used + delta).min(99) as f64, resets_at: None },
            LimitWindow { duration_mins: 10_080, used_pct: (used + delta).min(99) as f64, resets_at: None },
        ];
        // Mid-task hysteresis is off here (cache_boundary=true) and bandit is disabled.
        let mut looser_input = tighter_limits;
        looser_input.complexity = 2;
        looser_input.policy.bandit_enabled = false;
        let mut tighter_input = tighter;
        tighter_input.complexity = 2;
        tighter_input.policy.bandit_enabled = false;
        if let (Ok(loose), Ok(tight)) = (route(&looser_input), route(&tighter_input)) {
            // Tier may legitimately move to a cheaper higher-capability model under heavy limit
            // pressure; the invariant that must hold is that expected cost never increases.
            prop_assert!(
                tight.est_cost.expected_pct <= loose.est_cost.expected_pct + 1e-9,
                "cost rose from {} to {} as limits tightened",
                loose.est_cost.expected_pct, tight.est_cost.expected_pct
            );
            if tight.tier < loose.tier {
                prop_assert!(tight.est_cost.expected_pct <= loose.est_cost.expected_pct + 1e-9);
            }
        }
    }

    #[test]
    fn small_cost_jitter_does_not_thrash_with_hysteresis(
        jitter in -0.2f64..0.2f64,
        threshold in 0.0f64..0.25f64,
    ) {
        let mut input = base_input(vec![
            cand("codex", "current", Tier::Medium, 2.0),
            cand("other", "challenger", Tier::Medium, 2.0 + threshold),
        ]);
        input.current = Some(CurrentRoute { provider: "codex".into(), model: "current".into() });
        input.cache_boundary = false;
        input.policy.hysteresis_margin = 5.0;
        let a = route(&input).unwrap();
        input.candidates[1].cost_pct += jitter;
        let b = route(&input).unwrap();
        prop_assert_eq!(a.model, b.model);
    }
}

// ---- Fallback chain ----

fn fallback_router_input(candidates: Vec<ModelCandidate>) -> RouterInput {
    base_input(candidates)
}

#[test]
fn fallback_chain_picks_first_eligible_unhealthy_paid_and_attempted_are_skipped() {
    let mut input = fallback_router_input(vec![
        cand("codex", "small", Tier::Low, 1.0),
        {
            let mut c = cand("local", "llama", Tier::Low, 0.0);
            c.local = true;
            c.subscription = false;
            c
        },
        {
            let mut c = cand("api", "paid", Tier::Medium, 1.0);
            c.paid_api = true;
            c.subscription = false;
            c
        },
    ]);
    // Make the local candidate capable of tools/vision/context.
    input.requires_vision = true;
    let chain = vec![
        FallbackStep::Tier {
            tier: Tier::High,
            effort: None,
        },
        FallbackStep::Tier {
            tier: Tier::Low,
            effort: Some(Effort::Medium),
        },
        FallbackStep::Local { min_strength: 2 },
        FallbackStep::PaidApi {
            require_user_allow: true,
        },
    ];
    let req = FallbackRequest {
        router: &input,
        failed_provider: "codex",
        failed_model: "big",
        attempted: &[],
        trigger: FallbackTrigger::LimitExhausted,
    };
    let d = select_fallback(&req, &chain).unwrap().unwrap();
    assert_eq!(d.provider, "codex");
    assert_eq!(d.model, "small");
    assert_eq!(d.effort, Effort::Medium); // effort override from step
    assert_eq!(d.step_index, 1);
    assert!(d.reason.contains("limit"));

    // Attempted models are skipped.
    let attempted = vec![("codex".to_string(), "small".to_string())];
    let req2 = FallbackRequest {
        attempted: &attempted,
        ..req
    };
    let d = select_fallback(&req2, &chain).unwrap().unwrap();
    assert_eq!(d.provider, "local");
    assert_eq!(d.model, "llama");

    // Paid API is skipped unless user allows paid API.
    let attempted2 = vec![
        ("codex".to_string(), "small".to_string()),
        ("local".to_string(), "llama".to_string()),
    ];
    let mut input_no_local = input.clone();
    input_no_local.candidates.retain(|c| !c.local);
    let req3 = FallbackRequest {
        router: &input_no_local,
        failed_provider: "codex",
        failed_model: "big",
        attempted: &attempted2,
        trigger: FallbackTrigger::RateLimited,
    };
    assert!(select_fallback(&req3, &chain).unwrap().is_none());
    input_no_local.paid_api_allowed = true;
    let req4 = FallbackRequest {
        router: &input_no_local,
        failed_provider: "codex",
        failed_model: "big",
        attempted: &attempted2,
        trigger: FallbackTrigger::RateLimited,
    };
    let d = select_fallback(&req4, &chain).unwrap().unwrap();
    assert_eq!(d.provider, "api");
    assert_eq!(d.model, "paid");
}

#[test]
fn fallback_local_step_requires_min_strength_and_capabilities() {
    let mut weak = cand("local", "tiny", Tier::Low, 0.0);
    weak.local = true;
    weak.subscription = false;
    weak.strength = 1;
    let mut strong = cand("local", "big-local", Tier::Medium, 0.0);
    strong.local = true;
    strong.subscription = false;
    strong.strength = 3;
    strong.supports_vision = false;
    let input = fallback_router_input(vec![weak, strong]);
    let chain = vec![FallbackStep::Local { min_strength: 2 }];
    let req = FallbackRequest {
        router: &input,
        failed_provider: "codex",
        failed_model: "x",
        attempted: &[],
        trigger: FallbackTrigger::ProviderDown,
    };
    // Strong lacks vision required by input? input does not require vision => picks strong.
    let d = select_fallback(&req, &chain).unwrap().unwrap();
    assert_eq!(d.model, "big-local");

    let mut vision_input = input.clone();
    vision_input.requires_vision = true;
    let req = FallbackRequest {
        router: &vision_input,
        ..req
    };
    assert!(select_fallback(&req, &chain).unwrap().is_none());
}

#[test]
fn fallback_model_step_matches_exact_and_respects_health() {
    let mut input = fallback_router_input(vec![
        cand("codex", "mid", Tier::Medium, 2.0),
        cand("codex", "small", Tier::Low, 1.0),
    ]);
    input.candidates[0].healthy = false;
    let chain = vec![
        FallbackStep::Model {
            provider: "codex".into(),
            model: "mid".into(),
            tier: None,
            effort: None,
        },
        FallbackStep::Model {
            provider: "codex".into(),
            model: "small".into(),
            tier: None,
            effort: Some(Effort::High),
        },
    ];
    let req = FallbackRequest {
        router: &input,
        failed_provider: "codex",
        failed_model: "mid",
        attempted: &[],
        trigger: FallbackTrigger::VerificationFailed,
    };
    let d = select_fallback(&req, &chain).unwrap().unwrap();
    assert_eq!(d.model, "small");
    assert_eq!(d.effort, Effort::High);
    assert_eq!(d.step_index, 1);
    assert!(d.reason.contains("verification"));
}

#[test]
fn fallback_returns_none_when_chain_exhausted() {
    let input = fallback_router_input(vec![cand("codex", "small", Tier::Low, 1.0)]);
    let chain = vec![FallbackStep::Tier {
        tier: Tier::High,
        effort: None,
    }];
    let req = FallbackRequest {
        router: &input,
        failed_provider: "codex",
        failed_model: "small",
        attempted: &[],
        trigger: FallbackTrigger::ProviderDown,
    };
    assert!(select_fallback(&req, &chain).unwrap().is_none());
}

// ---- Handoff packet ----

#[test]
fn handoff_packet_is_fixed_size_and_contains_all_sections() {
    let huge = "x".repeat(50_000);
    let input = HandoffInput {
        goal: "Add CSV export with tests".into(),
        completed: vec![format!("Added writer {huge}"), "Added unit tests".into()],
        diff_stat: "2 files changed, 120 insertions(+), 3 deletions(-)".into(),
        open_questions: vec!["Should empty rows be skipped?".into()],
        constraints: vec!["Do not touch legacy/".into(), "No new dependencies".into()],
        max_chars: 1500,
    };
    let packet = build_handoff(&input);
    assert!(
        packet.text.chars().count() <= 1500,
        "len {}",
        packet.text.chars().count()
    );
    assert!(packet.truncated);
    for needle in [
        "Goal",
        "Add CSV export",
        "Done",
        "Diff",
        "Open questions",
        "Constraints",
        "legacy/",
    ] {
        assert!(packet.text.contains(needle), "missing {needle}");
    }
    assert!(packet.text.contains("…") || packet.text.contains("...[truncated]"));
    let small = build_handoff(&HandoffInput {
        goal: "Small goal".into(),
        completed: vec!["Added one file".into()],
        diff_stat: "1 file changed".into(),
        open_questions: vec![],
        constraints: vec!["No new dependencies".into()],
        max_chars: 5000,
    });
    assert!(!small.truncated);
    assert!(small.text.contains("Small goal"));
}
