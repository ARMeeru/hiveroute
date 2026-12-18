# HiveRoute Architecture (v0.1.0)

## 1. Goals and constraints

HiveRoute is a local-first daemon/library that orchestrates a swarm of coding agents. It is
compiled from one Rust workspace into the `hive` binary. The same core API powers the CLI/TUI,
the Tauri desktop shell and future loopback clients. Desktop clients are thin; all scheduling,
policy, persistence and provider I/O live in the core.

Hard constraints:

- Windows 10/11 first; macOS and Linux supported by CI. No Unix-only assumptions in core paths.
- Router decisions are a pure, deterministic function (no I/O) and respond in < 20 ms without a
  local LLM.
- Subscription limits are respected; Codex is used through the official `codex` login and
  `codex app-server`. No credential reading/copying, no limit evasion.
- Model ids are runtime data from providers; routing is over tiers and capabilities.
- Local persistence: SQLite (WAL + FTS5), append-only migrations, files under the data dir.
- Secrets only in the OS credential store; loopback API requires a token and Origin check.

## 2. Crate map

```
crates/protocol   Wire types, version + capability negotiation, schema/TS export.
crates/router     Pure routing policy, limit pressure, fallback chain, bandit, explain trace.
crates/classifier Rule classifier, local-LLM classifier (timeout + JSON validation), eval set.
crates/providers  Provider trait, Codex App Server, OpenCode/Claude Code/ACP agents,
                  OpenAI-compatible/local endpoints, auto-discovery, circuit breaker.
crates/security   Command/network policies, path containment, secret scanner, prompt trust,
                  approval risk classification, hash-chained audit log.
crates/repo-index Instruction loading, project memory, mentions parser, light repo map.
crates/core       SQLite + migrations + repositories, config, swarm engine (DAG, claims,
                  blackboard, merge queue), verification/anti-regression, fallback/handoff,
                  queue scheduler, attachments, replay, stats, hooks, MCP registry, loopback API.
crates/cli        `hive` binary: subcommands, --json, --ci, interactive workspace (`hive`,
                  OpenCode-style chat/commands) and legacy dashboard TUI (ratatui).
tools/fake-codex-server  Scripted stdio JSON-RPC server for deterministic tests/demos.
apps/desktop      Tauri 2 shell + Svelte 5/Vite UI (en/ru, dark/light/system).
```

Dependency direction is acyclic:

```
protocol ──┐
router ────┼──> core ──> cli
classifier─┤      ▲
providers ─┤      │
security ──┤      │
repo-index─┘      │
tools/fake-codex-server (binary only, used by tests)
```

`router`, `classifier` (rule part) and `security` contain pure logic and are independently
fuzz/property/mutation-testable. `core` owns all I/O, processes and threads.

## 3. Runtime model

v0.1.0 core uses a synchronous, thread-based runtime (no Tokio in the library) for predictable
memory, fast CLI startup and simple cancellation:

- Provider calls run on caller threads with explicit timeouts. The Codex provider owns a reader
  thread for the App Server stdout and a writer mutex for stdin; events arrive through a bounded
  channel. A process-tree guard (Windows Job Object, Unix process group) kills children on drop.
- The swarm engine runs a bounded worker pool (`concurrency`, default 3, conservative 1-2 for
  subscription-backed providers). Each running task owns a git worktree/branch, a provider
  session and an event sink that persists events to SQLite.
- A single writer connection (WAL) serializes DB writes; readers use separate connections. Every
  state transition is transactional, with `fsync` (SQLite `synchronous=FULL` for state commits).
- Idle behaviour: no timers in UI; limits are refreshed after each turn and at most once per
  configured interval with exponential backoff. Queue wakeups are computed from `resets_at`.
- **Loopback protocol**: `crates/core/src/loopback.rs` implements the authenticated WebSocket
  endpoint (bearer token in constant time, Origin allowlist, version/capability negotiation,
  ping, cancel and approval acks). It is exercised by loopback tests and is the transport for a
  future `hive daemon`; v0.1.0 ships no long-running daemon subcommand, and task submission /
  plan requests are answered by the CLI and desktop `hive_cli` bridge. CLI/TUI commands open
  SQLite directly for fast startup.

## 4. Provider abstraction

`Provider` is the single integration boundary (see `crates/providers/src/lib.rs` for the final
signatures and `docs/ADD_PROVIDER.md` for a walkthrough):

- `detect() -> Detection` (installed, path, version, WSL, notes)
- `auth_state() -> AuthState` (logged in / not / unknown; never exposes tokens)
- `capabilities() -> ProviderCapabilities` (streaming, tools, vision, approvals, local,
  subscription, max context, measured speed)
- `list_models() -> Vec<ModelInfo>` (runtime ids, tier strength, context, vision, tool support,
  cost class, health)
- `start_session(SessionRequest) -> SessionId`, `send_turn(TurnRequest) -> TurnId`,
  `stream_events(TurnId) -> Vec<ProviderEvent>`, `respond_approval(id, decision)`,
  `usage() -> UsageSnapshot`, `abort(TurnId)`.

`stream_events` yields a turn's events and returns early when an approval is required; the
caller resolves it through policy and `respond_approval`, then calls `stream_events` again.
This keeps approvals explicit and testable while remaining single-threaded at the call site.

### Codex App Server

- Spawn `codex app-server` over stdio with newline-delimited JSON-RPC 2.0.
- Handshake: `initialize` → `initialized` notification; then `model/list`, `account/read`,
  `account/rateLimits/read`.
- Turn: `thread/start` or `thread/resume`, then `turn/start` with explicit `model`, `effort`,
  `cwd`, sandbox and approval policy **on every turn** (App Server sticky overrides otherwise).
- Server requests `item/commandExecution/requestApproval`, `item/fileChange/requestApproval`,
  `item/permissions/requestApproval` are mapped to `ApprovalRequested` with a risk level; the
  response is decided by the security policy + user.
- Limits: `account/rateLimits/read`; windows identified by `windowDurationMins` (300 = 5h,
  10080 = weekly). Missing windows are valid. `429`/rate-limit errors trigger fallback.
- Schemas are snapshotted from the installed CLI under `fixtures/schemas/<version>/`; unknown
  versions degrade with a clear message rather than crashing.

### Other providers

- **OpenCode** (`cli_agents.rs`): `opencode models` for the runtime catalog and
  `opencode run --format json` for streaming turns; session id is captured from events and
  reused with `--session`. Effort is sent as the model variant suffix `#<effort>` when the
  model has none.
- **Claude Code** (`cli_agents.rs`): `claude -p --output-format stream-json --verbose --model
  <id> --effort <low|medium|high>`, parsing `system/init`, `assistant` text and `result`;
  `--resume <session_id>` on subsequent turns. Catalog comes from `HIVE_CLAUDE_MODELS` (the CLI
  has no model-list command).
- **ACP** (`acp.rs`): newline-delimited JSON-RPC over stdio (`initialize`, `session/new`,
  `session/prompt`, `session/update` text chunks, `session/request_permission` mapped to
  `ApprovalRequested`, `session/cancel` on abort). Catalog comes from `HIVE_ACP_MODELS`.
  `session/load`/`list`/`close` and client fs/terminal capabilities are not implemented yet.
- **Antigravity** (`antigravity.rs`): `agy -p <prompt> --output-format json --model <id>
  --effort <level>` headless completion; `--conversation <id>` resume; catalog from
  `agy models` / `HIVE_ANTIGRAVITY_MODELS`. Process-tree guard + timeout.
- **Anthropic API** (`anthropic.rs`): Messages API `/v1/models` + `/v1/messages` streaming SSE
  with explicit model and `x-api-key` from the OS credential store (Claude API-key mode;
  plain chat backend, no tool loop).
- **Provider catalog** (`crates/cli/src/provider_catalog.rs`): static list + live status for
  CLI (Codex, Claude Code, OpenCode, Antigravity, Grok Build ACP) and API modes (OpenCode
  Inference, Anthropic, Gemini OpenAI-compatible, OpenAI, OpenRouter), plus guided entries
  (Kiro, Pi, Muse Code, fx, ACP Registry) and local endpoints. API keys are stored under
  `provider.<id>.api_key` in the OS credential store and never returned by the catalog.
- **OpenAI-compatible / local** (`openai_compat.rs`): `/models` + `/chat/completions` streaming
  SSE, 429/401/402/5xx mapping, optional vision content parts, loopback probing of Ollama
  (11434), LM Studio (1234) and llama.cpp (8080), API key lookup by credential-store key name.
  **v0.1.0 gap:** tool-call deltas are not assembled or executed—this is a plain chat backend,
  not a full agent loop. Paid APIs are metered and auto-routed only when `allow_paid_api` is on.
- **Health**: circuit breaker per provider in `core::registry` (closed → open after repeated
  errors, open breakers excluded from routing). Provider `detect()` uses PATH + standard install
  locations + WSL scans; `HIVE_*_BIN` overrides exist for tests/development.
- **CLI agent limits**: OpenCode/Claude/ACP report `usage().available = false` (no limit
  windows); only Codex reports subscription windows that drive limit pressure.
- **Model pool preferences**: `hive providers models [--provider <id>] [--json]` lists each
  provider's runtime models with metadata and enabled state; `hive providers model <provider>
  <model> enable|disable [--json]` persists a preference (migration 0004,
  `provider_model_prefs`). `core::run` filters disabled models out of provider snapshots before
  building candidates, so they cannot be auto-routed, pinned or used in the fallback chain; the
  workspace `/model` picker omits them as well.

Capabilities are negotiated per provider and per model. The router never assigns a task with
image attachments to a non-vision model; options are switching to a vision model or using a
local OCR/description fallback if configured.

## 5. Router (pure policy)

Inputs: prompt/eval features, task type, context size, complexity 1–5, deep-reasoning flag,
vision requirement, mode (`cost`/`balanced`/`quality`), budget, pin/override, limit windows,
candidate models with tiers/capabilities/health/history/price, current thread provider/model
for prompt-cache state, escalation level, history, seed, policy thresholds.

Outputs: `provider`, `model`, `effort`, `tier`, `reason`, `confidence`, `alternatives`,
`est_cost` (low/expected/high in percent of the weekly limit), and a structured `trace` of
every rule/weight/threshold that fired. `fallback_chain` is computed when limits are critical.

Key rules (full detail in `docs/ROUTER_POLICY.md`):

1. Pins are absolute (manual task role/provider/model/effort).
2. Filter by capabilities (vision, context, tools, health, user-allowed paid API).
3. Required tier from complexity/task-type/context/deep-reasoning + escalation; mode adjusts.
4. Limit pressure (5h and weekly) pushes downward toward cheaper tiers; reserve blocks costly
   tiers without confirmation; critical remainder → fallback chain.
5. Score candidates at or above the required tier: quality match + observed success + cost
   penalty + limit pressure + cache-switch penalty (avoid losing prompt cache mid-task unless at
   a task boundary) + optional seeded bandit exploration (≤ exploration rate, default 5%).
6. Hysteresis: keep the current provider/model unless a challenger beats it by the configured
   margin; prevents thrash.
7. Determinism: same input + seed → identical decision. Monotonicity: lower remaining limit
   never selects a strictly more expensive option when a cheaper eligible option exists.

## 6. Persistence

SQLite at `<data_dir>/hiveroute.db` (default `%LOCALAPPDATA%\HiveRoute` on Windows,
`~/Library/Application Support/HiveRoute` on macOS, `~/.local/share/hiveroute` on Linux,
override with `HIVE_DATA_DIR`).

Core tables: `projects`, `threads`, `tasks`, `turns` (model, effort, tier, tokens, limit
before/after, duration, outcome, escalations, router decision JSON, trace), `verifications`,
`provider_events`, `settings`, `artifacts` (images/diffs, sha256 + path), `audit_log` (hash
chain), `feedback`, `usage_samples`, `router_feedback`, `swarm_runs`, `swarm_tasks`,
`swarm_claims`, `blackboard`, `merge_queue`, `queue_jobs`, `snapshots`, `mcp_servers`,
`project_memory`, `provider_model_prefs` (per-provider/model enable flags; absent = enabled).
FTS5 virtual tables index turns/events/artifacts for history search.
Migrations are append-only; tests upgrade a copy of the previous release fixture and verify no
data loss. Version 4 adds the provider model preferences that filter routing and model pickers.
Retention/wipe by project is supported.

Attachments: PNG/JPEG/WebP, magic-byte validated, compressed/downscaled to a token/size limit
on import, content-addressed under `<data_dir>/projects/<id>/attachments/<sha256>.<ext>`,
deduplicated, metadata in `artifacts`; cleanup by age/size. Secrets on screenshots can be
flagged before sending.

## 7. Swarm engine

- **DAG**: tasks with dependencies, roles (`planner`, `coder`, `reviewer`, `tester`,
  `explorer`, `integrator`, `doc-writer`), pins, budget, timeouts, max steps. Validation rejects
  cycles/missing dependencies. Topological readiness + critical-path highlight.
- **Isolation**: each task runs in its own git worktree/branch under the data dir (or a temp
  copy when the project is not a git repo). Worktrees are removed after merge/abort; Windows
  file locks are retried with backoff.
- **Claims**: before editing, an agent claims files; scheduler never runs two tasks whose
  claims intersect; conflicting claims are routed to the integrator with the blackboard facts.
- **Blackboard**: short facts (build/test commands, structure, decisions) appended with
  provenance and shared to later agents, reducing duplicate exploration.
- **Merge queue**: completed branches merge one at a time onto the integration branch; checks
  run on the merged state; failure aborts the merge and returns the task to the queue/retry
  path. Deterministic conflict detection and status persistence.
- **Verification & escalation**: after each turn run configured verification commands (auto
  detection: Cargo, npm/pnpm, pytest, go, dotnet, ruff/eslint, Blender script, Photoshop JSX,
  screenshot diff). A baseline is captured before edits; only regressions relative to baseline
  count as failures. Failure escalates to a higher tier (max N) or another model, with reason.
- **Safety**: snapshot refs before each task (`hive/undo/<run>/<task>`) enable rollback of a
  task or the whole swarm; writes outside the project are denied by policy.
- **Limits & fallback**: limits are read after each turn; percent deltas are recorded. When a
  provider reports limit exhausted/429, the current turn is closed safely, a fixed-size handoff
  packet (goal, done, diff summary, open questions, constraints) is built, and the next step in
  the fallback chain starts. Return to primary happens when the reset moment passes (or on
  demand). Low non-urgent tasks can be deferred until reset (`hive queue`).
- **Loop detection**: repeated identical tool calls/diffs/page state stop the task with a
  diagnostic and mark the attempt failed.
- **Resilience**: every state transition is persisted; `swarm resume` restores DAG state and
  resumes provider threads. Chaos tests inject provider crashes/429/corrupt JSON and assert
  convergence without duplicate effects.

## 8. Security model (summary; see SECURITY_MODEL.md)

- Untrusted data = file contents, web pages, issues, tool output. It is wrapped in delimited
  blocks with provenance. It can never alter policies, approvals, fallback chain, thresholds or
  grant permissions. Tests use malicious fixtures.
- Policy engine evaluates every command request: allow / ask / deny using ordered rules with
  project/path constraints. Default sandbox is `workspace-write`; network is off/allowlist by
  default; `full-access` only by explicit user opt-in. Approvals show risk level (read, write,
  network, outside-project).
- Secret scanner: regex + entropy checks on outbound prompts, diffs and outputs; masks secrets
  in logs/history; optionally blocks sending. Keys only in OS credential store.
- Audit log: append-only SQLite table with hash chain `h(prev_hash || entry)` including actor,
  task, action, decision, provenance; exportable; tamper-evident verification.
- Loopback API: token in env/argv, constant-time check, Origin allowlist, binds 127.0.0.1.
- Tauri: minimal capability permissions, CSP, no remote content; updater signatures verified.

## 9. UI architecture

- **Desktop**: Tauri 2 + Svelte 5. Views: Swarm Board (cards + DAG + list/timeline), composer
  with router preview (`medium · 2 files, tests present, weekly 61%, est ~3–5%`), right panel
  (Diff, Approvals, Terminal, Router notes, Context, Project memory, Artifacts), top limit bar,
  status bar (RAM/CPU, agents, Codex version, git, checks), history/search, statistics, router
  decisions, diagnostics, settings, 5-step onboarding, empty/error states. The **Providers**
  view manages connections and each provider's runtime model pool (enable/disable models used by
  routing and pickers), plus GitHub updates/suggestions. i18n en/ru, themes dark/light/system
  (**light by default**, larger type scale), reduced-motion, keyboard nav, command palette
  (Ctrl/Cmd+K).
- The **interactive workspace** (`hive` with no subcommand) runs a ratatui/crossterm event loop
  on the main thread and a worker thread that owns the provider registry and a WAL SQLite
  connection. `hive_core::run::run_task_with_observer` emits `Started`/`Routed`/`TextDelta`/
  `Warning` events through a `RunObserver` channel for live streaming, while `ApprovalHandler`
  bridges provider approval requests to a modal prompt and blocks until the user decides.
  Follow-up prompts reuse the stored thread id (`RunOptions.thread_id`). All slash commands
  (models, providers/catalog connections, sessions, routing mode, effort, limits, status,
  updates, suggestions, `AGENTS.md` init) execute inside the workspace; provider API keys are
  entered in a masked modal and written directly to the OS credential store. Without a TTY bare
  `hive` prints help. `hive tui` keeps the read-only swarm dashboard.
- **TUI**: ratatui panels for agents board, limits, approvals, stats; same core data.
- **Events**: batched 30–60 ms; lists virtualized; lazy panels; no idle timers.
- **Mockups**: clickable HTML in `docs/ux/index.html` covering all required screens/states;
  the implementation follows those tokens and layouts.

## 10. Testing strategy

| Layer | Tools | What it proves |
|---|---|---|
| Pure policy | unit, proptest, cargo-mutants | router determinism/monotonicity/no thrash, classifier JSON/timeout/fallback, fallback chain |
| Classifier eval | `hive eval` on ≥60 labeled tasks with traps | rule accuracy, local fallback behavior |
| Security | unit + malicious fixtures | deny bypass attempts, traversal, injection, secret leaks, loopback auth |
| Providers | contract suite + fake Codex + ACP/OpenAI fixtures | handshake, approvals, limits windows, 429, sticky overrides, malformed JSON, crash |
| Storage | temp DB + migration fixtures + crash/restart | schema, WAL integrity, FTS, export, retention, no data loss |
| Swarm | fake executor + chaos + git temp repos | DAG invariants, claims, merge queue rollback, resume, rollback |
| CLI | assert_cmd + insta snapshots + --json schemas | commands, exit codes, completions, --ci |
| Desktop | vitest + Playwright/Tauri driver + axe + screenshots | views, i18n, themes, accessibility, budgets |
| Fuzz | cargo-fuzz targets for JSON-RPC/ACP/SSE | parser panics/hangs |

Live tests against real Codex are tagged `live`, run manually, never in CI.
