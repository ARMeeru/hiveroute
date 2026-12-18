# Router Policy

The router (`crates/router`) is a pure function: it performs no I/O and returns the same
decision for the same input and seed. All thresholds are configurable in `hive.toml` under
`[router]`; this document describes defaults and rationale.

## 1. Tiers and efforts

Tiers represent required capability, independent of model names: `micro`, `low`, `medium`,
`high`. Providers declare each runtime model's strength (1–5), context window, tool/vision
support, locality, subscription/paid-API nature and health. The router candidate list is built
from those runtime records — no model ids exist in policy.

| Tier | Strength | Typical work |
|---|---|---|
| `micro` | 1 | mechanical renames, formatting, tiny doc fixes, classification |
| `low` | 2 | single-file edits, simple tests, exploration |
| `medium` | 3 | multi-file features, bug fixes, refactors with tests |
| `high` | 4–5 | architecture, hard debugging, security review, Blender/Photoshop scripts |

Effort is `low`, `medium`, `high` and is raised for deep reasoning or repeated failures.

## 2. Inputs

```
task_id, prompt, task_type, context_tokens, complexity (1–5), needs_deep_reasoning,
requires_vision, attachments, mode (cost|balanced|quality), budget_pct, pinned override,
limits [{duration_mins, used_pct, resets_at}], candidates [provider, model, tier, effort,
strength, capabilities, cost_pct, success_rate, samples, local, paid_api, healthy],
current_thread_model, cache_boundary, escalation_level, history, seed, policy
```

Limit windows are matched by `windowDurationMins` (`300` = 5-hour, `10080` = weekly); a missing
window is normal and contributes no pressure. `used_pct` is clamped to 0–100. Unknown limits are
treated as `used = 0` (no invented restriction) and shown as unknown in UI.

## 3. Algorithm (ordered rules, all traced)

1. **Pins.** An exact model pin (`provider` + `model`) wins over automatic policy, limits and
   mode with `reason = "manual pin: ..."` and `confidence = 1.0`, as long as the runtime catalog
   contains the model and it is capability-compatible (healthy, tools/vision/context, paid-API
   gate, benchmark). A critical-limit state adds a `pin_over_limit_warning` trace. A provider
   pin restricts candidates to that provider and still routes normally within it.
2. **Candidate filter.** Remove unhealthy candidates, tool/vision/context mismatches, models
   whose measured benchmark discards them, and paid-API models unless the user allowed paid API
   usage. If none remain, return a structured "no eligible model" error with the rejected list
   (the caller can trigger the fallback chain).
3. **Required tier.** Start from task type/complexity:
   - `complexity 1` → `micro`; `2` → `low`; `3` → `medium`; `4–5` → `high`;
   - deep reasoning raises to at least `medium` (complexity ≥4 → `high`);
   - context > `large_context_tokens` adds +1 strength requirement;
   - risk `security`/`architecture` raises to `high`;
   - attachments/vision require vision, and image-heavy hard tasks raise one level;
   - escalation `+1` per confirmed failure (up to `max_escalations`, default 2);
   - mode: `cost` −1 level (not below `micro`), `quality` +1 level (not above `high`);
     `balanced` unchanged.
4. **Limit pressure.** Compute remaining percent for each window (`100 − used`). Pressure is
   the maximum of configured window pressures:
   - `remaining >= low_limit_pct` (default 30): pressure 0;
   - between `critical_limit_pct` (default 10) and `low_limit_pct`: linearly 0→1;
   - `remaining <= critical` → 1.0 and the reserve/critical logic activates.
   The same pressure is used for 5-hour and weekly windows; whichever is tighter dominates.
5. **Reserve and critical limit.** If weekly remaining < `reserve_pct` (default 15) and the
   task is not marked urgent, the **required tier is capped at `low`** and **cost penalty is
   doubled** (`reserve_downgrade` trace). This is a soft preference for cheaper tiers, not a
   hard block: higher-tier candidates stay eligible and can win if their capability advantage
   outweighs the doubled cost (for example a task that truly needs `high`). If either window is
   at/below `critical_limit_pct`, the decision still picks the best available candidate but sets
   `fallback_required = true` with a `critical_limit` trace so the caller can escalate along the
   fallback chain. Below `hard_stop_pct` (default 2), subscription candidates are excluded.
6. **Eligibility and scoring.** Candidates with tier ≥ required tier are eligible. If none,
   an explicit error `capability_shortfall` lists what was missing. Score:
   ```
   score = match_quality(tier, required)          // base 100; overkill penalty 4 per tier
         + quality_block(mode) * success_rate     // quality_weight 10: cost ×0.4, balanced ×1, quality ×2
         + history_bonus                          // +6 × (success_rate − 0.5) when samples ≥ 5
         − cost_penalty                           // cost_weight × cost_pct × (0.5 + pressure), ×2 under reserve
         − cache_switch_penalty                   // if switching provider/model mid-task
         + exploration_bonus                      // only when bandit fires (§4)
   ```
   Defaults: `overkill_penalty = 4`, `cost_weight = 1.0`, `quality_weight = 10.0`,
   `cache_switch_penalty = 8` (charged when `cache_boundary = false` and the candidate differs
   from the current model/provider; zero at boundaries), `history_shrink = 5` (pseudo-count),
   `budget_pct` adds `2 × (cost − budget)` when exceeded (soft; traced as `budget_exceeded`).
7. **Hysteresis.** When `cache_boundary = false` and a current model is valid, the challenger
   must beat the current choice's score by `hysteresis_margin` (default 6), otherwise the
   current model is kept. This prevents flapping when limits/costs jitter. At task boundaries
   the router may switch freely, especially away from an overpriced tier.
8. **Bandit exploration (optional).** After `bandit_min_samples` (default 20) total
   observations, with probability ≤ `exploration_rate` (default 0.05, may be 0) and when
   `bandit_enabled`, the router may pick a cheaper eligible tier for the `(task_type, tier)`
   cell using a seeded draw (seed derived from `task_id` + `seed`). Exploration never violates
   reserve/critical/capability/pin rules. Exploration is recorded in the trace and result
   (`used_exploration`). Seeded RNG = deterministic.
9. **Output.** Chosen candidate becomes `provider/model/effort/tier`; `reason` is a short
   human-readable string; `confidence` combines candidate score margin and sample support;
   `alternatives` are top-2 other candidates with their scores; `est_cost` is
   `{low: 0.8 × cost_pct, expected: cost_pct, high: 1.4 × cost_pct}` (interval grows when
   samples are few: `high = cost_pct × (1.4 + 1.0 / sqrt(samples+1))`, capped at 100).
10. **Menu / preview.** `preview_plan` routes every task in a DAG without execution and sums
    expected limits to show "this swarm will cost roughly X–Y %" before launch.

## 4. Explainability

Every decision stores a structured trace (`RouterTrace`): rules fired with inputs/thresholds,
each candidate's base score and each penalty/bonus, final scores, hysteresis comparison,
bandit draw, limit before/after, and the seeded RNG value. `hive explain <turn_id>` and the
"Decisions" UI page show it. Mistakes can be flagged (`feedback` table) and feed back into
history/bandit cells (marked as a negative outcome, not silently retrained online).

## 5. Fallback chain

Configured ordered list, e.g.:

```
[router.fallback]
steps = [
  { kind = "tier", tier = "medium" },
  { kind = "tier", tier = "low" },
  { kind = "local", min_strength = 2 },
  { kind = "paid_api", require_user_allow = true }
]
```

`select_fallback(input, failed, chain)` returns the first step that is available, healthy,
capability-compatible, allowed and not already attempted. Reasons: `limit_exhausted`,
`rate_limited`, `provider_down`, `verification_failed`. A fixed-size handoff packet (goal,
completed work summary, diff stat, open questions, constraints) is built for cross-model
continuity; full history is not sent. Return to the primary route occurs automatically after
the limiting window's `resets_at` (with small jitter to avoid a thundering herd) or manually.
When remaining is low and the task is not urgent, the scheduler defers it until `resets_at`
(`hive queue`) instead of consuming the reserve.

## 6. Context switches and prompt cache

Changing model/provider mid-task loses the prompt cache. The router charges
`cache_switch_penalty` unless `cache_boundary` is true (start of a new task or explicit
compaction). Sticky App Server overrides are never relied on: every `turn/start` explicitly
sets `model` and `effort`.

## 7. Local models

Local models fill lower tiers and the end of the fallback chain. Their `cost_pct = 0`.
Connection runs a short benchmark (JSON validity, tool call, tiny edit); poor results lower
their effective strength/health so they do not trap tasks. Local concurrency defaults to 1, idle
models are unloaded after a timeout, and "do not disturb" can pause local work on battery,
full-screen games or video calls. Stats record time and energy proxy (duration × load) as cost.

## 8. Savings methodology ("how much vs always-high")

For each completed turn, `saved_pct = max(0, baseline_cost_pct − actual_cost_pct)` where
`baseline_cost_pct` is the estimated limit cost of the highest-capability (tier `high`) eligible
model at the same context/task size and `actual_cost_pct` is the measured limit delta (or the
router's expected cost when a limit delta is unavailable, clearly marked). Savings are reported
only where both numbers exist; turns where always-high would not have been eligible/available
are excluded and counted separately. The UI shows the coverage ratio ("savings measured on N of
M turns") to avoid misleading totals. `docs/PROGRESS.md`/stats exports include the method.

## 9. Configuration defaults (`hive.toml`)

```toml
[router]
mode = "balanced"
low_limit_pct = 30.0
critical_limit_pct = 10.0
reserve_pct = 15.0
hard_stop_pct = 2.0
overkill_penalty = 4.0
cost_weight = 1.0
cache_switch_penalty = 8.0
hysteresis_margin = 6.0
large_context_tokens = 100_000
max_escalations = 2
bandit_enabled = true
bandit_min_samples = 20
exploration_rate = 0.05
allow_paid_api = false
```

All values are validated on load (ranges, non-negative costs, critical ≤ low ≤ 100). Changing
them records an audit entry.
