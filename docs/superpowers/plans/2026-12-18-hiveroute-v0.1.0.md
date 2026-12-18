# HiveRoute v0.1.0 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build HiveRoute v0.1.0 — a local-first Rust core, CLI/TUI and Tauri desktop app that orchestrates a swarm of coding agents with explainable, limit-aware model routing.

**Architecture:** Rust workspace with pure policy crates (`router`, `classifier`, `security`), a synchronous thread-based `core` (SQLite/FTS5, swarm engine, fallback/queue, loopback protocol server), provider adapters (`providers`) and a `hive` CLI/TUI; Tauri 2 + Svelte 5 desktop UI consumes the same data/protocol. Fake scripted providers drive deterministic integration and chaos tests.

**Tech Stack:** Rust 2021 (MSRV 1.85, tested 1.99), SQLite via rusqlite (bundled, WAL, FTS5), clap, ratatui, ureq, tiny_websocket (`tungstenite`), serde, proptest; Node 20+/pnpm, Svelte 5, Vite, Tauri 2, Vitest/Playwright.

**Spec:** `docs/superpowers/specs/2026-12-18-hiveroute-design.md` and the original `HiveRoute_prompt_v2.md` requirements.

## Global Constraints

- Windows 10/11 primary, macOS/Linux CI; no Unix-only path assumptions.
- Router pure, deterministic for input+seed, < 20 ms without LLM; model ids are runtime data.
- Codex only via official `codex` login + `codex app-server`; never read/copy credentials; no ToS/limit evasion.
- Secrets only in OS credential store; no secrets/logs/DB files in git.
- English code/commits/docs + `README.ru.md`; UI en/ru.
- Conventional Commits, TDD (failing test first), `main` always green.
- Core idle < 60 MB RAM, UI < 150 MB, decision < 20 ms, CLI no-daemon < 150 ms (measured where feasible; gaps recorded in PROGRESS).
- MIT; any third-party code/asset borrowing documented in `THIRD_PARTY_NOTICES.md` + `DECISIONS.md`.

## Review Focus

- Unknown/missing rate-limit windows must not block routing or invent exhaustion; windows are distinguished by `windowDurationMins` (300/10080).
- App Server sticky model/effort overrides: every `turn/start` sets model+effort explicitly.
- Prompt-injection text in files/issues/tool output must never alter policy, approvals or fallback chain.
- Approval requests must never be silently auto-approved; session allows are time/scope limited and audited.
- Router must not flap on small limit/cost jitter (hysteresis) and must not pick more expensive tiers as remaining limits fall (monotonicity).

---

## Phase 0 — Bootstrap (done in commit `chore: bootstrap repository, rules, and phase tracking`)

- [x] Verify toolchain, `gh` auth, `codex` native, Superpowers skills present.
- [x] Create `AGENTS.md`, `docs/PROGRESS.md`, `docs/DECISIONS.md`, licence, community files, templates.
- [x] Create public repo `endeprys/hiveroute` and push bootstrap commit.

## Phase 1 — Research, docs, mockups, plan

- [ ] **Task 1.1 Research docs.** Subagents produce `docs/research/codex-app-server.md`, schema snapshots under `fixtures/schemas/<ver>/`, `docs/research/t3-code.md`, `docs/T3_FEATURE_MAP.md`, `docs/research/providers.md`, `docs/ADD_PROVIDER.md`. Review and commit (`docs: add phase 1 research and feature map`).
- [ ] **Task 1.2 Clickable UX mockups.** Create `docs/ux/index.html` (self-contained, screen tabs: main/board/plan preview/approvals/settings/stats/router decisions/onboarding/empty/error/narrow/light) with tokens in `docs/ux/tokens.css`; capture screenshots if browser available. Commit (`docs(ux): add clickable mockups for all v0.1 screens`).
- [ ] **Task 1.3 Prototype measurements.** Add a `measure-prototype` example/bench or CLI probe measuring cold start/RAM later; record initial toolchain facts and expected budgets in PROGRESS. Commit with Phase 1 gate (`docs: complete phase 1 architecture and mockups`).

## Phase 2 — Protocol, fake Codex, Codex provider, walking skeleton

- [ ] **Task 2.1 Workspace setup.** Root `Cargo.toml` workspace (`protocol`, `router`, `classifier`, `providers`, `security`, `repo-index`, `core`, `cli`, `tools/fake-codex-server`), shared deps, rustfmt/clippy config. Commit (`chore: create cargo workspace`).
- [ ] **Task 2.2 Protocol types + negotiation.** Failing tests: same-version handshake, version mismatch error, unknown capabilities ignored, TS/JSON schema export deterministic. Implement `PROTOCOL_VERSION=1`, `ClientHello`, `ServerHello`, `negotiate`, `ClientMessage`/`ServerEvent` (submit/cancel/approval/ping; agent status, turn, approval, limit, router decision, swarm plan, error), schema export CLI. Generate `apps/desktop/src/lib/generated/protocol.ts` + JSON schema; test freshness. Commit (`feat(protocol): add versioned UI-core protocol with capability negotiation`).
- [ ] **Task 2.3 Fake Codex App Server.** Scripted stdio JSON-RPC binary in `tools/fake-codex-server` supporting scenarios via `--scenario`/env: happy turn with streamed items, approvals (command/file/permissions), 429/limit error, mid-turn exit, malformed JSON, slow response, duplicate/reordered events, unknown protocol version. JSONL framing per research. Commit (`feat(fake-codex): add scripted app-server test double`).
- [ ] **Task 2.4 Codex provider + contract tests.** Failing contracts: initialize handshake, model/list, rate limits (missing window, nonstandard order, 300/10080), thread/start + turn/start explicit model/effort each turn, approval round-trip, abort/interrupt, process crash error, 429 mapping, malformed JSON tolerated with error. Implement `CodexProvider` (stdio, reader thread, timeouts, process-tree kill on drop) + discovery (`detect_codex` PATH/standard dirs/WSL). Commit (`feat(providers): add codex app-server provider with discovery and contract tests`).
- [ ] **Task 2.5 Walking skeleton `hive run`.** Failing CLI integration test: `hive run --provider fake --json "..."` routes simple prompt, starts fake Codex, records thread/task/turn in SQLite, streams/prints result. Implement minimal `core` DB migration 0001 + `Provider` registry + CLI `run` + `doctor` skeleton. Demo output recorded. Commit (`feat(cli): deliver fake-provider walking skeleton`).

## Phase 3 — Router, classifier, eval, explain

- [ ] **Task 3.1 Router pure policy.** Failing tests + proptests: pin dominance; capability filter; required tier by complexity/mode/deep/context/escalation; limit pressure by window; reserve/critical/hard-stop; score components; hysteresis/no thrash; cache-switch penalty at boundaries vs mid-task; alternatives + confidence + est_cost interval; seeded determinism; limit monotonicity (cheaper or equal as remaining falls). Implement `crates/router` with `RouterPolicy`, `RouterInput`, `RouterDecision`, `RouterTrace`, `route`. Coverage 100% branches for router/limits; run property tests. Commit (`feat(router): implement deterministic limit-aware routing policy`).
- [ ] **Task 3.2 Fallback chain + handoff + bandit.** Failing tests: fallback selects first eligible/healthy/unattempted step for each reason; skips paid API without user allow; handoff packet fixed size includes goal/done/diff/open/constraints; bandit respects exploration cap, determinism, reserve/capability constraints; no exploration when disabled. Implement `fallback.rs`, `bandit.rs`, `handoff.rs`. Commit (`feat(router): add fallback chain, handoff packet, and seeded bandits`).
- [ ] **Task 3.3 Rule classifier + eval set.** Create ≥60 labeled tasks in `fixtures/tasks/*.json` (all types, ≥6 traps: short-but-hard, long-but-mechanical). Failing tests: rules classify traps with thresholds, eval loads ≥60, eval metrics JSON stable, `hive eval --json` passes thresholds. Implement `RuleClassifier`. Commit (`feat(classifier): add rule classifier and 60+ task eval set`).
- [ ] **Task 3.4 Local LLM classifier + fallback.** Failing tests: strict JSON schema validation (missing/extra/out-of-range/wrong type rejected), valid response accepted, timeout/invalid/transport error falls back to rules with reason, backend receives timeout; fake backend tests. Implement `LocalLlmClassifier` + `ureq` OpenAI-compatible backend. Commit (`feat(classifier): add local LLM classifier with strict JSON and timeout fallback`).
- [ ] **Task 3.5 `hive explain`.** Failing test: stored decision trace retrievable by turn id, text + JSON output; unknown id exit code. Implement CLI `explain` over stored `router_decision`. Commit (`feat(cli): add explain command for router decisions`).

## Phase 4 — SQLite, history, stats, escalation, verification, rollback

- [ ] **Task 4.1 Migrations + repository + crash recovery.** Append-only migrations (`crates/core/migrations/0001_init.sql`...), WAL, synchronous FULL for state, FTS5 virtual table. Failing tests: fresh DB schema; reopen persistence; migration from fixture v1; idempotent; crash-simulated reopen; FTS search; export JSON/CSV; retention wipe; hash-chained audit. Implement `db.rs`, `repo.rs`, `models.rs`. Commit (`feat(core): add sqlite storage with fts5, migrations and recovery tests`).
- [ ] **Task 4.2 Verification + anti-regression + escalation.** Failing tests: auto-detect commands (Cargo/npm/pnpm/pytest/go/dotnet); baseline failing test stays failing → no escalation; new failure relative to baseline → escalation + reason; max escalations; verifier plugins from config with timeout/parser; Blender script non-exception check. Implement `verify.rs` + core turn loop `run_turn_with_escalation`. Commit (`feat(core): add verification, anti-regression baseline and escalation`).
- [ ] **Task 4.3 Limit tracking + stats + savings.** Failing tests: percent delta recorded per turn; stats aggregation by model × task_type × tier; savings vs always-high methodology with coverage; export CSV/JSON; feedback flags. Implement `stats.rs`, usage samples. Commit (`feat(core): record limit deltas, stats and savings`).
- [ ] **Task 4.4 Snapshots and rollback.** Failing git temp-repo tests: snapshot before task, rollback task restores state, rollback swarm removes all task changes, unrelated user changes preserved/never silently destroyed. Implement `snapshot.rs`. Commit (`feat(core): add git snapshots and task/swarm rollback`).

## Phase 5 — Swarm engine

- [ ] **Task 5.1 DAG planner + scheduler + property tests.** Failing tests: cycle/missing dep rejection, topological readiness, concurrency cap, critical path; proptest termination/no deadlock. Implement `swarm/dag.rs`, `swarm/scheduler.rs`. Recipes TOML `recipes/*.toml` + loader + `hive swarm plan --recipe`. Commit (`feat(swarm): add dag scheduler, recipes and planning`).
- [ ] **Task 5.2 Claims, blackboard, worktrees, merge queue.** Failing tests: overlapping claims never run concurrently; conflicting task goes to integrator; blackboard facts carry provenance; merge queue merges sequentially and runs checks; failed merge rolls back and requeues; non-git copy fallback. Implement `swarm/engine.rs`, `swarm/claims.rs`, `swarm/merge_queue.rs`, `workspace.rs`. Commit (`feat(swarm): add claims, blackboard, worktrees and merge queue`).
- [ ] **Task 5.3 Manual tasks, pins, budgets, timeouts, loop detector, stop, resume.** Failing tests: pin wins; budget/max-steps timeout fails task; repeated identical tool calls tripped by loop detector; stop cancels running; persisted state resumes after restart without duplicates. Implement engine state machine + `hive swarm status/stop/resume`. Commit (`feat(swarm): add lifecycle controls, loop detection and resume`).
- [ ] **Task 5.4 Fallback switching, handoff, queue + return.** Failing integration: fake provider returns limit error → safe close, handoff packet, next chain step selected, UI/CLI message "switched to X because Y"; after reset time primary returns; non-urgent low-limit task deferred to queue until reset. Implement `fallback.rs` orchestration, `queue.rs`, `hive queue`; commit (`feat(core): add fallback switching and limit-aware queue`).
- [ ] **Task 5.5 Chaos + e2e swarm test.** Chaos test with fake provider randomly crashing/429/corrupt JSON during 3+ agent run; assert convergence, no lost/duplicate tasks, audit/events consistent. Fix issues. Commit (`test(swarm): add chaos and end-to-end fake swarm coverage`).

## Phase 6 — Security

- [ ] **Task 6.1 Command policy + approval risk.** Failing tests: allow/ask/deny rules, compound commands, env/quote/base64 bypass attempts, risk levels (read/write/network/outside-project), session allow time/scope limits. Implement `security/command_policy.rs`, `approval.rs`. Commit (`feat(security): add command policy and approval risk engine`).
- [ ] **Task 6.2 Path containment + secret scanner + untrusted wrapper.** Failing tests: traversal, symlink escape, secret regex/entropy hits, masking in history/logs, block-on-secret, untrusted wrapper escaping, injection fixture cannot change policy/fallback/thresholds. Implement `security/paths.rs`, `secrets.rs`, `untrusted.rs`. Commit (`feat(security): add path containment, secret scanner and prompt-injection wrapper`).
- [ ] **Task 6.3 Network policy + audit hash chain + loopback auth.** Failing tests: default deny network, allowlist, approval audit; tamper detection in hash chain; loopback token constant-time reject, bad Origin reject, binds 127.0.0.1. Implement `security/network_policy.rs`, `audit.rs`, loopback server in core with token + Origin + capability negotiation integration test. Commit (`feat(security): add network policy, audit chain and authenticated loopback server`).

## Phase 7 — CLI/TUI

- [ ] **Task 7.1 Full CLI command surface.** Commands `run`, `doctor`, `providers`, `limits`, `stats`, `eval`, `explain`, `queue`, `replay`, `thread`, `attach`, `config export/import`, `completions`, `protocol export`, `tui`, `swarm *`. Failing tests: exit code contract (0/1/2/3), `--json` shape, `--ci` non-interactive/timeouts, completions non-empty for bash/zsh/fish/powershell, snapshots via insta. Commit (`feat(cli): complete command surface with json, ci and snapshots`).
- [ ] **Task 7.2 TUI.** Ratatui dashboard: agent board, limits, approvals, stats; render snapshot tests via TestBackend; keyboard handling; pty smoke test if available. Commit (`feat(tui): add swarm dashboard`).
- [ ] **Task 7.3 Replay + attachments CLI.** Failing tests: replay reconstructs events from DB; attach validates image type/size, dedups by sha256, rejects non-image; secret warning. Commit (`feat(cli): add replay and attachment commands`).

## Phase 8 — Desktop UI

- [ ] **Task 8.1 Scaffold Svelte 5 + Vite + Tauri 2.** `apps/desktop` with tokens from mockups, store/bridge (mock in browser, Tauri/loopback in shell), i18n en/ru, themes dark/light/system, reduced motion. Vitest tests for i18n, router preview formatting, theme persistence. Commit (`feat(desktop): scaffold tauri 2 svelte app with i18n and themes`).
- [ ] **Task 8.2 Views and interactions.** Main swarm board (cards/DAG/list/timeline), composer with pin/mode/attachments/@mentions + plan/cost preview, right panel tabs (Diff/Approvals/Terminal/Router notes/Context/Project memory/Artifacts), top limits, status bar, history search, stats, router decisions (with explain + wrong flag), diagnostics/doctor, settings, onboarding wizard (5 steps), command palette, empty/error states, approval queue with risk + hotkeys, rollback buttons. Accessible focus/contrast/labels. Commit (`feat(desktop): implement swarm board, composer, panels and management views`).
- [ ] **Task 8.3 Tests + build.** Vitest component tests; Playwright browser tests against mock bridge incl. themes/locales/narrow; axe accessibility checks if available; screenshots in `docs/ux/screenshots/`; `pnpm build` passes. Commit (`test(desktop): add e2e, accessibility and screenshots`).
- [ ] **Task 8.4 Tauri shell check/build.** `src-tauri` config with CSP and minimal capabilities, `cargo check`, attempt `pnpm tauri build` and record exact result (installer may be unsigned); tray/notifications documented as remaining gap if not implemented. Commit (`feat(desktop): add hardened tauri shell`).

## Phase 9 — Other providers, discovery, onboarding, local models, MCP/hooks

- [ ] **Task 9.1 OpenCode + Claude Code providers.** Detection/version, managed streaming sessions, capability/model mapping; contract tests with fake scripts. Commit (`feat(providers): add opencode and claude code providers`).
- [ ] **Task 9.2 ACP provider.** JSON-RPC stdio client + fake ACP agent; contract tests for initialize/session/prompt/updates/approval/cancel. Commit (`feat(providers): add acp provider`).
- [ ] **Task 9.3 OpenAI-compatible/local provider + circuit breaker + benchmark.** `/models`, SSE parsing (tool calls, vision), Ollama/LM Studio/llama.cpp discovery, 429/Retry-After, circuit breaker states, local benchmark, concurrency 1/DND config, encrypted/credential-store key retrieval abstraction; contract tests with local fake HTTP server. Commit (`feat(providers): add openai-compatible and local providers with circuit breaker`).
- [ ] **Task 9.4 Codex multi-profile + WSL/path edge cases.** Multiple `CODEX_HOME` profiles, Windows/WSL codex detection and `\\wsl$` path translation tests. Commit (`feat(providers): support codex profiles and windows/wsl discovery`).
- [ ] **Task 9.5 MCP manager, hooks, skills/actions, project memory/repo index.** Load `hive.toml` hooks (`pre_task`, `post_turn`, `on_failure`, `on_limit`, `on_switch`) with timeout/audit; MCP registry; skills `$name` + project actions; instructions precedence `.hive/instructions.md` > `AGENTS.md` > `CLAUDE.md`; `@file/@folder/@git:diff/@git:branch/@url/@thread` parser; lightweight repo map; `hive config export/import`. Tests. Commit (`feat(core): add hooks, mcp registry, mentions and repo index`).
- [ ] **Task 9.6 Onboarding data for first-run wizard.** `hive doctor --json` reports codex found/auth, providers, local models; UI wizard consumes it. Commit (`feat: add onboarding diagnostics data`).

## Phase 10 — Packaging, CI, docs, release

- [ ] **Task 10.1 CI + supply chain.** `.github/workflows/ci.yml` matrix Windows/macOS/Linux: fmt, clippy, test, build, size check, cargo-deny, license-checker, gitleaks, SBOM; caching; Dependabot; release workflow with checksums and artifact upload. Branch protection requiring CI. Commit (`ci: add cross-platform pipeline, audits and release workflow`).
- [ ] **Task 10.2 Packaging.** `cargo install` instructions, portable zip, Windows installer attempt (Tauri bundle) or documented gap; `CHANGELOG.md`; update README/ru with screenshots/GIF if available. Commit (`docs: finalize v0.1.0 documentation and packaging`).
- [ ] **Task 10.3 Verification + release.** Full fmt/clippy/tests; record measured results and honest gaps in PROGRESS; `verification-before-completion`; tag `v0.1.0`; GitHub release with artifacts + checksums; push; close phase tasks/milestones. Commit (`chore(release): v0.1.0`).

## Task 10.x Follow-ups (record as gaps if not completed)

- [ ] cargo-fuzz targets and corpus (`fixtures/fuzz/`) — at minimum guarded parser unit tests; fuzz harness if toolchain supports.
- [ ] cargo-mutants run and kill rate measurement; record actual number or gap.
- [ ] Signed installer, live Codex manual tests (`live` tag), full Tauri e2e under WebDriver.
- [ ] Webhooks/schedules/mobile clients (LATER — protocol prepared only).
