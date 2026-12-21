# HiveRoute progress

> Last updated: 2026-12-18 · Branch: `main` · Version: **v0.1.1**

## Status

HiveRoute v0.1.1 is implemented across the Rust workspace, CLI/TUI and desktop UI, with
cross-platform CI, release packaging workflows and documentation. This file records what is
done, what was actually measured, and what is deliberately / honestly not done.

## Verification (2026-12-18, Windows 11, Rust 1.99.1, Node 24.16, pnpm 9.15.9)

| Check | Result |
|---|---|
| `cargo test --workspace` | **pass** — **351** tests passed, 0 failed (38 test binaries; includes fake Codex App Server contract tests, fake OpenAI-compatible HTTP server tests, Anthropic Messages API mock tests, fake Antigravity/OpenCode/Claude/ACP scripts, swarm chaos/property tests, security, repo-index, provider catalog/connect, provider model preferences, interactive workspace tests and core streaming run-observer/localization suites) |
| `cargo clippy --workspace --all-targets -- -D warnings` | **pass** — 0 warnings |
| `cargo fmt --all -- --check` | **pass** — 0 diffs |
| `cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml` | **pass** (Tauri 2.13 shell compiles; full bundle/installer not built) |
| `cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml -- --check` | **pass** — 0 diffs (Tauri shell Rust) |
| `pnpm test` (apps/desktop) | **pass** — **55** tests in 5 files (format, theme/i18n, bridge incl. model-pool calls, App integration incl. dedicated Providers view + model pool, 4 axe accessibility tests) |
| `pnpm run check` (apps/desktop) | **pass** — svelte-check 0 errors, 0 warnings |
| `pnpm build` (apps/desktop) | **pass** — 128 modules, JS 267.13 kB (gzip 83.34 kB), CSS 25.82 kB (gzip 5.60 kB), plus a 2.70 kB core chunk (gzip 1.11 kB) |
| `hive eval` | 68/68 labeled tasks classified; see `hive eval --json` for per-trap metrics |
| `hive update --check --json` (live GitHub) | **pass** — current `0.1.1`, latest `0.1.1`, `updateAvailable: false`, release `v0.1.1` (published 2026-12-18T20:29:10Z), asset `hive-windows-x86_64.zip`, `error: null` |
| GitHub release `v0.1.1` assets | **pass** — 5 assets (`hive-windows-x86_64.zip`, `hive-linux-x86_64.tar.gz`, `hive-macos-aarch64.tar.gz`, `hive-desktop-web-0.1.1.tar.gz`, `SHA256SUMS.txt`); every SHA-256 checksum verified; the shipped Windows `hive.exe --version` reports `hive 0.1.1` |
| UX screenshots | 10 PNGs captured from the built frontend via headless Chrome (dark/light, EN/RU, 390px, errors, stats, diagnostics, settings) |
| Real provider live calls | OpenCode CLI smoke-checked manually (`opencode models`, one low-effort free-pool call) during research; **not** part of CI. Codex live mode not exercised in tests (fake App Server only). |
| Tauri installer / signing | **not done** — no `pnpm tauri build` installer or code-signing certificate; shell was only `cargo check`ed. |

## Phase gates

| Phase | Status | Evidence / notes |
|---|---|---|
| 0 Environment + skeleton | done | Repo, workspace, docs, CI templates. |
| 1 Research, architecture, decisions, mockups, plan | done | `docs/research/*`, `docs/ARCHITECTURE.md`, `docs/DECISIONS.md`, `docs/ux/*`, phase plan. |
| 2 Protocol + fake Codex + Codex provider + `hive run` | done | `crates/protocol` + generated TS/JSON schema; `crates/providers/src/codex.rs`; `tools/fake-codex-server`; `hive run`. |
| 3 Router + classifier + eval + explain | done | Pure `hive-router` with reserve/critical/hysteresis/bandit + trace; `hive-classifier` 68-task eval; `hive eval`, `hive explain`. |
| 4 SQLite, history, stats, escalation, verification, rollback | done | Migrations 0001–0003; store/replay/stats/verify/snapshot/rollback; queue. |
| 5 Swarm: DAG, worktrees, claims, merge queue, fallback, queue | done | `crates/core/src/swarm/*`, recipes, persistent resumable engine, tests incl. merge rollback/conflicts. |
| 6 Security policies, secrets, audit, injection defense | done | `crates/security` (75 tests), audit chain, secret masking, trust wrapper, approval risk. |
| 7 CLI/TUI + snapshots | done (except daemon CLI) | `crates/cli` commands, JSON/CI modes, exit codes, insta snapshot, styled panels/spinners/limit bars, `limits --watch`, human output EN/RU (`--lang ru`, `HIVE_LANG=ru`, `[ui] language`). Bare `hive` opens the interactive OpenCode-style workspace (`workspace.rs`: streaming chat, composer/editor, slash-command palette, runtime model picker that omits models disabled in provider model preferences, provider manager with CLI/API modes, session resume with history context, approvals/cancel, sidebar, updates/suggestions/init); non-TTY bare `hive` prints help. `hive tui` remains the legacy swarm dashboard (ratatui). Loopback WebSocket server is library-level and tested; **no `hive daemon` subcommand** ships in v0.1.1. |
| 8 Desktop UI (Tauri + Svelte) | done (shell checked) | Full Svelte UI fed from the real CLI snapshot (`hive ui snapshot --json` + doctor/providers catalog) through `TauriBridge`, empty production defaults (demo data only in `src/test/fixtures.ts`), dedicated **Providers** top-level view + Settings panel (CLI/API modes, copyable login/install commands, masked API-key connect/disconnect, browser-preview hint), per-provider **model pool** management (list, filter, per-model enable/disable, enable/disable all, inline errors/retry), GitHub update/suggestion controls in the same view, light theme by default with a larger type scale; Tauri 2 shell resolves workspace `target/debug|release/hive` before PATH and surfaces catalog errors; `cargo check`/`cargo fmt` pass. Installer/signing gap. |
| 9 Other providers, discovery, onboarding, local models, MCP/hooks | done with gaps (see below) | Codex, OpenCode CLI, Claude Code CLI, Antigravity CLI (`agy`), Anthropic Messages API, OpenAI-compatible/local HTTP, ACP, plus catalog/connect for API modes (OpenCode Inference, Gemini API, OpenAI, OpenRouter) and guided entries for Grok Build ACP, Kiro, Pi, Muse Code, fx and ACP Registry (`docs/PROVIDERS.md`); discovery; MCP registry; hooks; repo-index. Gaps listed below. |
| 10 Packaging, CI, docs, release | done | CI/release workflows, deny/gitleaks configs, Dependabot, READMEs, CHANGELOG, PROGRESS; GitHub feature suggestions (`hive suggest`) and release update checker/self-updater (`hive update --check/--install`); tag/release cut at v0.1.0, follow-up changes on `main`, and the v0.1.1 release. |

## Interactive workspace (`hive`)

- **Entry and lifecycle:** `hive` with no subcommand opens the full-screen ratatui/crossterm
  workspace; stdin/stdout must be a TTY (pipes/CI print help and exit 0). Terminal raw mode,
  alternate screen and bracketed paste are restored through an RAII guard. `hive tui` remains the
  legacy swarm dashboard.
- **Chat:** prompts run on a worker thread (own WAL SQLite connection + provider registry) and
  stream via `hive_core::run::run_task_with_observer` (`Started`/`Routed`/`TextDelta`/`Warning`).
  Responses render markdown-ish (headings, bullets, inline/fenced code), route metadata, cost,
  verification results and provider switches. Follow-up prompts reuse the active thread and
  `RunOptions.prompt_context` supplies compact history of completed turns to the provider without
  changing the routed goal, task title or stored turn prompt. `Esc`/`Ctrl+C` cancels; approvals
  render a risk/policy prompt answered with `a`/`s`/`d`/`c`.
- **Commands in the TUI:** `/help`, `/model [auto|<provider> <model>|<provider>/<model>]` (runtime
  model picker), `/providers` (catalog, CLI login/install hints, masked API-key entry via the OS
  credential store, `x` disconnect, `r` refresh), `/mode`, `/effort`, `/sessions`, `/new`,
  `/clear`, `/status`, `/limits`, `/update [check|install]` (confirm modal), `/suggest`, `/init`
  (`AGENTS.md` only if missing), `/quit`.
- **Honest gaps:** official CLI logins are displayed as copyable commands and still run in the
  user's shell (only API keys are stored from the TUI); tests cover state/renderings/modals with
  constructors and do not write to the real OS credential store or hit live GitHub; streaming
  applies to providers that emit deltas (Fake/OpenCode/Claude/Anthropic/OpenAI-compatible/Codex
  event stream), while Antigravity's JSON envelope returns at completion.

## Provider model pool, theme and desktop polish (2026-12-18)

- **Runtime model pool:** `hive providers models [--provider <id>] [--json]` lists each
  registered provider's runtime catalog (`id`, `displayName`, `defaultEffort`,
  `supportedEfforts`, `contextWindow`, `supportsTools`, `supportsVision`, `costClass`
  free/subscription/metered and `enabled`). Listing failures are soft: each provider carries an
  `error` field and the command still exits 0. `hive providers model <provider> <model>
  enable|disable [--json]` upserts one preference.
- **Persistence:** append-only migration `0004_provider_model_prefs.sql` adds
  `provider_model_prefs(provider, model, enabled, updated_at, PRIMARY KEY(provider, model))`;
  `Store::set_model_enabled` / `Store::list_disabled_models` back it. Absent rows mean enabled.
- **Enforcement:** `core::run` removes disabled models from provider snapshots before candidates
  are built, so they are excluded from auto-routing, explicit pins and fallback steps; when every
  model of a provider is disabled the snapshot error says so. The interactive workspace `/model`
  picker also omits disabled models.
- **Desktop Providers view:** per-provider/mode model pool with "Check model pool" (calls
  `hive providers models --provider <id> --json`), model metadata, per-model enabled checkbox
  (calls `hive providers model ... enable|disable --json`), Enable all/Disable all, a filter when
  more than 8 models are listed, and inline errors with retry. The same view now hosts the GitHub
  update check/install and suggestion controls directly.
- **Theme and typography:** the Rust `UiConfig` default theme and the Svelte theme default are
  now **light** (`hive ui snapshot --json` reports `"theme": "light"`; saved preferences are
  still honored and `index.html` starts with `data-theme="light"`). `app.css` has a larger type
  scale: body 13px → 15px and all 69 `font-size` declarations bumped by roughly 2px.
- **Windows Tauri dev fix:** `apps/desktop/vite.config.ts` now sets
  `server.watch.ignored: ['**/src-tauri/**']`, so Vite no longer watches the Rust target dir and
  `pnpm tauri dev` stops hitting EBUSY locks on `build_script_build.exe`.
- **Honest caveats:** model-pool listing spawns installed vendor CLIs, so it can be slow or show
  provider errors (on this machine `agy models` rejected `-output-format`, the `opencode` shim
  failed with Win32 error 193, and llama.cpp reported an unsupported operation). Desktop tests
  mock the bridge; no live Tauri GUI smoke test was run here (shell `cargo check`/`fmt` and the
  Vite build only). Toggle persistence was verified through the CLI against a temporary
  `HIVE_DATA_DIR` (the real user database was not modified). The live GitHub release check
  reports current = latest = `0.1.1`, `updateAvailable: false`.

## Phase 9 details and known gaps

- **OpenCode** (`cli_agents.rs`): runtime catalog via `opencode models`; `opencode run --format json`
  streaming (text/tokens/session resume); timeouts, cancellation and process-tree cleanup.
  Auth is delegated to OpenCode's own login; HiveRoute never reads its credential files.
  Approval requests inside OpenCode are not surfaced (print mode does not expose ACP approvals).
- **Claude Code** (`cli_agents.rs`): `claude -p --output-format stream-json --verbose` with
  explicit `--model` and `--effort`; parses init/assistant/result events, resumes sessions,
  handles errors/timeouts. Model catalog has no CLI query, so it is configured through
  `HIVE_CLAUDE_MODELS`; if unset the catalog is empty and auto-routing will not choose it.
- **ACP** (`acp.rs`): JSON-RPC over stdio implementing `initialize`, `session/new`,
  `session/prompt`, `session/update` text streaming, `session/request_permission` round-trips
  (allow/deny/session/cancel mapped to ACP option kinds) and `session/cancel`. Not implemented:
  `session/load`/`resume`/`list`/`close`/`delete`, client-side fs/terminal capabilities, MCP
  servers over ACP. Catalog is `HIVE_ACP_MODELS` (empty by default).
- **Antigravity CLI** (`antigravity.rs`): `agy -p ... --output-format json` headless
  completion (single JSON envelope), explicit `--model`/`--effort`, `--conversation` resume,
  `agy models` runtime catalog (or `HIVE_ANTIGRAVITY_MODELS`), process-tree guard + timeout.
  T3 Code runs Antigravity through ACP; HiveRoute uses the documented headless CLI mode.
- **Anthropic Messages API** (`anthropic.rs`): `/models` + `/messages` SSE streaming, explicit
  model, image content blocks, typed 429/401/402/5xx and stream error mapping, abort flag.
  **Gap:** like the OpenAI-compatible backend it is a plain chat backend without an agentic
  tool-execution loop (use Claude Code CLI for agentic runs).
- **Provider catalog and connections** (`provider_catalog.rs`): `hive providers catalog [--json]`
  and `hive providers connect/disconnect` manage CLI (official login) and API modes; API keys
  live only in the OS credential store under `provider.<id>.api_key`. Connected API providers
  are registered automatically: Anthropic (`anthropic`), OpenCode Inference (`opencode-api`),
  Gemini OpenAI-compatible (`gemini-api`), OpenAI (`openai-api`), OpenRouter (`openrouter`).
  Auto-routing respects `[router] allow_paid_api`; an explicit `--provider <id>` pin can select
  an API provider while keys are present. Guided-only entries (Kiro, Pi, Muse Code, fx, ACP
  Registry) show install/login commands and docs; Grok Build is wired through generic ACP
  (`grok agent stdio`) when the binary is installed.
- **GitHub suggestions and updates** (`suggest.rs`, `update.rs`): `hive suggest [--open]`
  opens the feature-request form; `hive update --check` reads the latest GitHub Release for
  `endeprys/hiveroute`; `hive update --install` downloads the matched archive, verifies
  `SHA256SUMS.txt` and replaces the binary (Windows deferred helper after process exit).
  Tested against a live GitHub check and a local end-to-end release mock; signed updates/
  code-signature verification are not implemented (HTTPS + SHA-256 only).
- **OpenAI-compatible / local** (`openai_compat.rs`): `/models` parsing, SSE chat completions
  with explicit model, vision image parts when enabled, 429/401/402/5xx error mapping, loopback
  validation, abort, local port discovery, key lookup from the OS credential store via
  `credential_key`. **Gap:** it is a plain chat-completion backend; it does not execute tool
  calls itself, so using it as a coding fallback relies on text/verification rather than an
  agentic edit loop. Tool call deltas are not assembled/executed. Circuit breaker lives in
  `core::registry`/`health` and is applied to all registered providers; there is no separate
  local-model benchmark or automatic strength downgrade yet.
- **Codex multi-profile / WSL**: `providers.codex_profiles` config is parsed/validated but not
  wired into per-profile provider creation in the CLI. Native `detect_codex` and WSL scans exist
  and are tested; `\\wsl$` path translation helpers are not implemented. Only one Codex provider
  is registered per run.
- **Local concurrency / DND**: `providers.local_concurrency`, `local_idle_unload_secs`,
  `local_benchmark_on_connect`, `dnd_on_battery`, `dnd_fullscreen` and `resources.local_concurrency`
  are configuration fields; execution does not yet enforce a separate local concurrency limit,
  idle unload, battery/fullscreen pause or benchmark-on-connect.
- **MCP**: config parsing, SQLite registry persistence, CRUD/sync (`hive mcp list/remove`) and
  health summary exist. HiveRoute does not yet act as an MCP client proxy for agents; configured
  agents/CLIs own their MCP connections.
- **Hooks**: all five events (`pre_task`, `post_turn`, `on_failure`, `on_limit`, `on_switch`) run
  with timeout, secret masking and audit logging.
- **Desktop native shell**: `hive_cli` command executes the local binary with argument/length
  validation and returns stdout/stderr; no shell/fs/network plugins. Tauri bundle icons and
  `gen/schemas` are present. Signed installers and WebDriver e2e are not done.

## Other known gaps / follow-ups

- `hive daemon`: loopback WebSocket server supports auth, Origin allowlist, version negotiation
  and basic control messages (ping/cancel/approval ack); task submission/plan requests are
  intentionally answered by the CLI/desktop bridge in v0.1.1. No long-running daemon command.
- Live provider tests (`live` tag, real Codex calls) were not added to CI; tests are
  deterministic against fake servers/scripts.
- `cargo-fuzz` targets and `cargo-mutants` were not run; guarded parser unit tests and property
  tests exist (`router` proptest, scheduler properties). Record as gap.
- Supply chain: `cargo-deny` ignores the `chrono` unmaintained advisory (`RUSTSEC-2026-0543`)
  because `chrono` is used only for UTC timestamps/formatting; replacing it is a v0.2 item.
  SQLite was upgraded to `rusqlite 0.44` / `libsqlite3-sys 0.41` to clear
  `RUSTSEC-2026-0459`.
- TUI is a live dashboard (animated status, agents/limits/approvals/stats tabs, `1-4`/`h`/`l`
  navigation, auto-refresh) but not a full editing UI; no TUI golden screenshot snapshot beyond
  the rendering tests and the CLI eval text snapshot.
- Desktop static frontend uses `MockBridge` when not inside Tauri; the native `TauriBridge`
  wires the real snapshot, doctor, provider catalog connect/disconnect, update check/install and
  GitHub suggestion actions. Swarm controls, settings persistence and approval interactions
  remain browser-preview-only in v0.1.1; the Rust `hive_cli` bridge is generic, so wiring the
  remaining actions is incremental work.
- GitHub Actions CI (`ci.yml`) passed on Windows, macOS and Linux (fmt, clippy, tests,
  frontend test/check/build, Tauri check, cargo-deny, gitleaks, SBOM). Branch protection on
  `main` requires those five checks. Release `v0.1.1` is published with CLI archives for
  Linux x86_64, Windows x86_64 and macOS aarch64, desktop web bundle and `SHA256SUMS.txt`
  (v0.1.0 remains available).
- Windows `.cmd`/`.ps1` shims: batch shims are wrapped with `cmd.exe /c`; `.ps1` shims are not
  executed directly (discovery resolves `.cmd` first; users can set `HIVE_*_BIN` to an `.exe`).

## Measured numbers

- Rust tests: 351 passing across 38 test binaries.
- Frontend tests: 55 passing (5 files, including axe checks with contrast disabled in jsdom);
  build output as above.
- `hive eval`: classifier eval set 68 tasks / 9 traps (see `hive eval --json` for exact
  precision/recall and trap counts at runtime).
- Desktop bundle (Vite, minified): JS 267.13 kB / 83.34 kB gzip; CSS 25.82 kB / 5.60 kB gzip.

## Next step

See the phase plan `docs/superpowers/plans/2026-12-18-hiveroute-v0.1.0.md` for v0.2 candidates:
agentic tool loop for OpenAI-compatible endpoints, multi-profile Codex, local benchmark/DND,
daemon command with full protocol dispatch, Tauri signed builds + e2e, live provider tests,
fuzzing/mutation testing, and broader TauriBridge wiring.

## Labs fork, 2026-12-21

- Based on upstream 8e321ba. Removed the upstream release check, download and
  executable replacement. Existing clients receive an offline disabled response.
- Locked, offline Rust workspace build and Clippy passed on Linux arm64.
  All 342 tests passed with Node available for the simulated CLI contracts.
  The new CLI update test first failed against the original updater.

### Labs verification, 2026-12-22

- Added an opt-in CLI subscription pool. A fake CLI reproduced a short polling
  timeout and a wait for stdin. The one-shot adapters now use the remaining
  turn deadline and receive EOF. Interactive protocols keep their input pipe.
- Linux arm64, locked offline build. All 345 workspace tests passed. Formatting,
  strict Clippy, 27 all-feature router tests and 74 security tests passed.
  Synthetic checks denied an approval, blocked a secret-shaped value before
  recording history and left the sample directory unchanged.
- All 55 web tests, Svelte checks and the frontend build passed.
- Each of Codex, Claude Code and OpenCode returned the requested one-word
  response from a dedicated directory. Auto mode considered exactly the
  three configured models and chose Claude Code. Other OpenCode models
  were excluded after an access denial and an inconclusive timeout.
- No native desktop build, long-running evaluation, billing verification or
  private project run. The CLI checks cover short prompts only.
