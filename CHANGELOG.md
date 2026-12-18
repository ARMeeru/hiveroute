# Changelog

All notable changes to HiveRoute are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions use
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.1] - 2026-12-18

Patch release with the interactive workspace, provider/model-pool management, desktop polish and
GitHub update integration added since v0.1.0.

### Added

- **Interactive workspace for `hive`**: running `hive` with no subcommand opens a full-screen
  OpenCode-style TUI with a multiline composer, streaming assistant output, inline routing and
  verification metadata, approval prompts, session resume, and slash commands for models,
  providers (CLI login and masked API-key entry stored in the OS credential store), routing
  mode, effort, limits, status, GitHub updates/suggestions and `AGENTS.md` initialization. Bare
  `hive` without a TTY prints help instead of hanging; `hive tui` stays as the legacy dashboard.
- **Streaming run observer**: `hive_core::run::run_task_with_observer` and `RunObserver` emit
  started/routed/text-delta/warning events while keeping `run_task` unchanged.
- **Provider catalog and connections**: `hive providers catalog [--json]` lists current provider
  agents/APIs (Codex, Claude, OpenCode, Antigravity, OpenRouter, local endpoints, Grok Build ACP,
  and guided setup for Kiro, Pi, Muse Code, fx and ACP Registry) with CLI/official-login and API
  modes; `hive providers connect/disconnect` stores API keys in the OS credential store and
  verifies CLI installs. Added native Anthropic Messages API and Antigravity (`agy` headless
  JSON) providers, connected API-provider auto-registration, and desktop provider management.
- **Desktop uses real data**: removed demo tasks/stats/decisions/approvals/doctor fixtures from
  the production UI; the snapshot now comes from `hive ui snapshot --json` plus live
  doctor/providers catalog. Test fixtures moved to test-only modules. Added a dedicated
  **Providers** top-level desktop view with copyable CLI login/install commands on every mode
  (including OpenCode), a highlighted masked API-key flow, and browser-preview/empty-catalog
  hints; Settings keeps the panel and onboarding links to it.
- **GitHub integration**: `hive suggest [--open]` opens the feature-request form;
  `hive update --check/--install` checks GitHub Releases, verifies SHA-256 checksums, extracts the
  platform asset and replaces the binary. Desktop Settings exposes update check/install and
  suggestion buttons.
- **Provider model pool management**: `hive providers models [--provider <id>] [--json]` lists
  each provider's runtime models (effort, context, tools/vision, cost class, enabled state) and
  `hive providers model <provider> <model> enable|disable [--json]` toggles them. Preferences are
  stored in SQLite (append-only migration 0004, `provider_model_prefs`), disabled models are
  omitted from the interactive `/model` picker and excluded from auto, pinned and fallback
  routing, and the desktop Providers view gains a per-provider model pool with checkboxes,
  enable/disable all, filtering and inline errors.
- **GitHub updates in the desktop Providers view**: update check/install and feature-suggestion
  controls now sit directly in the Providers view as well as Settings.
- **Russian localization for the CLI/TUI**: `hive --lang ru` (or `HIVE_LANG=ru`, or
  `[ui] language = "ru"` in `hive.toml`) translates human-facing CLI and `hive tui` text to
  Russian. Precedence is flag > environment > config; English stays the default. JSON, CSV and
  protocol output are unchanged.

### Changed

- **Light theme by default**: the desktop UI and the Rust `UiConfig` default now start in light
  mode (saved dark/system preferences are still honored), and the desktop type scale is larger
  (body 13px → 15px, every font size bumped by roughly 2px).

- **CLI/TUI redesign**: human-facing CLI output now uses rounded panels, 256-colour status
  badges, progress bars, braille spinners during provider calls, reset countdowns and health
  indicators for limit windows. `hive limits --watch [--interval N]` refreshes live with deltas
  since the previous snapshot; `NO_COLOR`/`HIVE_PLAIN` disable colour/animations (automatic when
  piped or in CI) while `--json` output is unchanged. `hive tui` has a refreshed layout with
  animated status, task progress bars, limit gauges with thresholds, and `1-4`/`h`/`l` keys.

### Fixed

- **Desktop provider catalog discovery**: the Tauri shell now resolves the local CLI from
  `HIVE_BIN`, then workspace `target/debug/hive.exe` / `target/release/hive.exe`, then `hive` on
  PATH (previously only PATH worked, so `pnpm tauri dev` showed an empty provider catalog unless
  `HIVE_BIN` was set). Catalog load errors are surfaced in the Providers view instead of being
  swallowed.
- **Windows Tauri dev Vite EBUSY**: `apps/desktop/vite.config.ts` ignores `**/src-tauri/**` in the
  Vite watcher, so `pnpm tauri dev` no longer fails on locked `build_script_build.exe` files while
  the Rust shell rebuilds.
- **Desktop web release artifact version**: the release workflow now reads the version from
  `apps/desktop/package.json`, so the bundle is published as `hive-desktop-web-0.1.1.tar.gz`
  instead of a hardcoded `0.1.0` name.

## [0.1.0] - 2026-12-18

First public release. Local-first swarm orchestrator with explainable, limit-aware routing.

### Added

- **Protocol** (`hive-protocol`): versioned wire types, capability negotiation, schema and
  TypeScript export (`hive protocol export`), compatibility fixtures.
- **Router** (`hive-router`): pure deterministic routing over runtime model catalogs and tiers;
  limit pressure from 300/10080-minute windows; soft reserve cap (required tier ≤ low, doubled
  cost pressure); critical fallback flag; hard stop; hysteresis; seeded bounded exploration;
  structured trace; plan preview and fallback chain.
- **Classifier** (`hive-classifier`): rule classifier with 68-task labeled eval set (9 traps),
  optional local-LLM backend with timeout and strict JSON validation, `hive eval`.
- **Providers** (`hive-providers`):
  - Codex via official `codex app-server` (explicit model/effort every turn, approvals, limits,
    WSL/native discovery);
  - OpenCode CLI (`opencode run --format json`, runtime model catalog via `opencode models`);
  - Claude Code CLI (`claude -p --output-format stream-json`, runtime session resume);
  - ACP agent over stdio JSON-RPC (initialize, session/new, session/prompt, streaming updates,
    permission requests, cancel);
  - OpenAI-compatible HTTP and local Ollama/LM Studio/llama.cpp endpoints with SSE streaming,
    vision content parts when enabled, `/models` discovery and loopback probing;
  - deterministic offline fake provider; Windows Job Object / Unix process-group guards.
- **Core** (`hive-core`): SQLite WAL + FTS5 with append-only migrations (v1–v3); swarm DAG
  scheduler, file claims, git worktrees (non-git copy fallback), merge queue with rollback/retry,
  blackboard, persistent resumable runs, cooperative stop; verification commands, failure
  escalation, snapshots/rollback; deferred queue; replay; statistics and savings coverage;
  attachments; hooks; MCP registry; credential store abstraction (OS store + memory store for
  tests); backups of pre-existing untracked blobs; loopback WebSocket auth/Origin/protocol
  negotiation with circuit breakers.
- **Security** (`hive-security`): command/network policies, path containment, secret scanner and
  masking, untrusted-content wrapping, approval risk classification, hash-chained audit log.
- **Repo index** (`hive-repo-index`): instruction precedence, mentions parser/resolver,
  incremental repository map, project memory.
- **CLI/TUI** (`hive-cli`): `run`, `doctor`, `providers`, `limits`, `stats`, `eval`, `explain`,
  `queue`, `replay`, `thread`, `attach`, `swarm plan/run/status/stop/recipes`, `config
  export/import/path`, `mcp list/remove`, `protocol export/version`, `completions`, `tui`;
  JSON and CI modes; exit codes 0/1/2/3/4; ratatui dashboard.
- **Desktop** (`apps/desktop`): Tauri 2 shell with a single narrow `hive_cli` bridge and strict
  CSP; Svelte 5 + Vite UI covering workspace board (cards, DAG, list, timeline), composer with
  plan/cost preview, inspector (diff, approvals, terminal, router notes, context, memory,
  artifacts), statistics, router decisions with traces, diagnostics, settings, onboarding
  wizard, command palette, keyboard shortcuts, empty and error states; EN/RU, dark/light/system;
  unit and axe accessibility tests.
- **UX** (docs/ux): clickable mockups and captured screenshots across themes, languages and
  narrow viewport.
- **Tooling**: cross-platform CI (fmt, clippy, tests, frontend tests/check/build, Tauri check,
  cargo-deny, gitleaks, SBOM), release workflow with checksummed artifacts, Dependabot, issue
  and PR templates.

### Known gaps in 0.1.0

See [`docs/PROGRESS.md`](docs/PROGRESS.md). Notable: raw OpenAI-compatible endpoints are plain
chat completions (no agentic tool-execution loop), Codex `providers.codex_profiles` and local
benchmark/DND settings are not wired into execution, the loopback server is library-tested but
no `hive daemon` CLI command ships, and signed Tauri installers/live Codex tests were not run in
this environment.
