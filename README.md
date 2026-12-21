# HiveRoute

**Local-first orchestration for a swarm of coding agents.** HiveRoute (`hive`) splits a goal
into a dependency graph, runs agents in parallel in isolated git worktrees, and routes every
task to the cheapest model/effort that meets its needs — using subscription limits
intelligently instead of burning them blindly.

> Status: **v0.1.1**. See [`docs/PROGRESS.md`](docs/PROGRESS.md) for the honest, current list of
> what works, what was measured, and which gaps remain. Russian overview:
> [`README.ru.md`](README.ru.md).

![HiveRoute workspace](docs/ux/screenshots/workspace-en-dark.png)

## Why

- **Use your ChatGPT/Codex subscription efficiently** through the official `codex` login and
  `codex app-server` (no API billing required).
- **One router for many providers:** Codex, OpenCode, Claude Code, ACP agents, local
  Ollama/LM Studio/llama.cpp and OpenAI-compatible APIs as fallbacks.
- **A visible swarm:** planner, coder, reviewer, tester, explorer, integrator and doc-writer
  roles coordinate through a DAG, file claims, a shared blackboard and a merge queue.
- **Explainable decisions:** every routing decision stores why it was made; outcomes and real
  limit deltas feed back into statistics and conservative exploration.
- **Local-first and private:** SQLite on your machine, keys only in the OS credential store,
  no telemetry, outbound network only to the providers you choose.

## Labs fork

This branch disables the built-in release check and installer. The optional
`[providers.subscription_models]` table restricts CLI routing to exact model IDs.
Use a dedicated working directory and set `HIVE_DATA_DIR` to a private directory
containing this example `hive.toml`. Replace each placeholder with a model your
CLI can actually run. Omit unused providers.

```toml
[security]
profile = "read-only"
network_policy = "deny"
block_on_secret = true

[router]
allow_paid_api = false
max_escalations = 0
bandit_enabled = false

[verification]
auto_detect = false

[providers.subscription_models]
codex = ["<codex-model-id>"]
claude-code = ["<claude-model-id>"]
opencode = ["<provider>/<model-id>"]
```

Set `HIVE_CLAUDE_MODELS` to the comma-separated Claude model IDs. Use
`HIVE_OPENCODE_BIN` to select the CLI executable if a desktop app shares its name.
Run `hive run --provider auto --ci --no-verify "A non-sensitive question"`.
A project-local `hive.toml` takes precedence over the data directory. Without
the table, the general provider discovery rules apply, including the demos below.

HiveRoute stores prompts and responses locally. Native CLIs use their own login,
tool permissions and network access. Configure those separately. Verify plan
coverage before enabling a model. The router cannot verify billing or measure
remaining Claude Code and OpenCode quotas.

## Quick start (from source)

Requirements: Rust 1.85+ (tested on 1.99), Node 20+/pnpm 9+, and `git`. Optional: `codex` CLI,
Tauri prerequisites.

```bash
git clone --branch fix/labs-routing https://github.com/ARMeeru/hiveroute.git
cd hiveroute
cargo build --locked --release -p hive-cli

# interactive workspace (OpenCode-style): open and work — type a task immediately
./target/release/hive

# offline demo — no provider needed
./target/release/hive run --provider fake "Fix the failing parser test"

# diagnostics, providers, classifier evaluation
./target/release/hive doctor
./target/release/hive providers
./target/release/hive eval

# real providers (need their own official login)
./target/release/hive run --provider codex "Add CSV export with tests"
./target/release/hive run --provider opencode --model <runtime-id> "Fix the failing test"
./target/release/hive run --provider auto "Refactor the parser module"

# live limits dashboard (auto-refresh, coloured bars, reset countdown)
./target/release/hive limits --watch --interval 30

# swarm DAG planning and execution
./target/release/hive swarm plan "Add CSV export with tests"
./target/release/hive swarm recipes
./target/release/hive swarm run --provider fake --ci "Add CSV export with tests"

# legacy swarm dashboard
./target/release/hive tui

# other surfaces
./target/release/hive stats
./target/release/hive explain <turn-id>
./target/release/hive completions powershell
```

On Windows use `.\target\release\hive.exe`.

### CLI experience

Human-facing output adapts to the terminal: rounded panels, 256-colour status badges, bar
charts, braille spinners while providers are queried or tasks run, and reset countdowns.
`hive limits` renders per-window health against the reserve/critical thresholds, and
`hive limits --watch --interval 30` keeps refreshing with deltas (▲/▼) since the last snapshot.
`hive stats`, `hive eval`, `hive swarm plan/run`, `hive doctor` and `hive providers` use the
same visual language. `NO_COLOR=1` or `HIVE_PLAIN=1` switches to clean ASCII (automatic when
piped/in CI); `--json` output is unchanged for scripts. `hive tui` is a live ratatui dashboard
with animated status, task progress bars, limit gauges and tabs for agents/limits/approvals/stats.

Interface language: English is the default. `hive --lang ru` (or `HIVE_LANG=ru`) switches
human-facing CLI and TUI text to Russian, and `[ui] language = "ru"` in `hive.toml` sets it
persistently. Precedence is flag > environment > config. JSON, CSV and protocol output are never
translated.

Provider selection:

- `--provider auto` (default) registers every usable provider: Codex when installed/logged in,
  `[providers.openai_compat]` entries from `hive.toml`, listening local endpoints, OpenCode, Claude
  Code, Antigravity (`agy`), Grok Build ACP (when `grok` is installed), configured
  `[providers.acp]` agents, and any API-mode providers you connected via `hive providers connect`
  (keys in the OS credential store). Routing picks from runtime model catalogs.
- `--provider fake` is deterministic and offline, for tests/demos.
- `--provider codex`, `opencode`, `claude-code`, `antigravity`, `anthropic`, `opencode-api`,
  `gemini-api`, `openai-api`, `openrouter`, `local`, `openai-compat:<name>`, `local:<name>`,
  `acp:<name>` pin one provider.

### Interactive workspace (`hive`)

Run `hive` with no subcommand in a terminal and you land in a full-screen OpenCode-style
workspace — no separate commands needed to start:

- **Chat and work immediately:** type a task in the composer and press `Enter`. Tokens stream
  live, routing decisions explain which provider/model/effort was picked, and verification results,
  approvals and errors appear inline. Follow-up messages continue the same session thread.
- **Everything via `/` commands** (filtered palette opens as you type `/`):
  `/help`, `/model [auto|<provider> <model>]` (runtime model picker), `/providers` (or `/connect`)
  for provider catalog + CLI/API mode connection, `/sessions` & `/new` (resume or start a thread),
  `/mode [cost|balanced|quality]`, `/effort [low|medium|high|auto]`, `/limits`, `/status`,
  `/update [check|install]`, `/suggest`, `/init`, `/clear`, `/quit`.
- **Approvals and cancellation:** approval requests appear as a prompt (`a` allow, `s` allow for
  session, `d` deny, `c` cancel) with risk/policy details. While a task runs, the status bar
  animates and `Esc` / `Ctrl+C` cancels the turn.
- **Keys and editing:** `Enter` send, `Ctrl+J` newline, arrow keys/Home/End/Backspace/Delete,
  `Ctrl+U`/`Ctrl+W`, input history with Up/Down, `PgUp`/`PgDn` scroll the transcript, `Ctrl+B`
  toggles the right sidebar (route, session, providers, limits). A narrow terminal hides the
  sidebar automatically.
- **Provider connections inside the TUI:** `/providers` lists the real catalog with CLI login and
  API modes; selecting an API mode asks for the key in a masked input and stores it only in the OS
  credential store (`x` disconnects). Selecting a CLI mode shows the official login command and
  install hint.
- When stdin/stdout is not a TTY (pipes, CI), bare `hive` prints help and exits instead of hanging.
  `hive tui` remains available as the legacy swarm dashboard.

### Providers, GitHub suggestions and updates

- `hive providers catalog [--json]` lists current agents/APIs with both non-API (official CLI
  login) and API modes: Codex, Claude, OpenCode, Antigravity, OpenRouter, local endpoints, Grok
  Build (ACP), plus guided entries for Kiro, Pi, Muse Code, fx and the ACP Registry (GitHub
  Copilot, Devin, Cline, Amp, Factory Droid, …). See [docs/PROVIDERS.md](docs/PROVIDERS.md) for
  the full list, sources and current status.
- `hive providers connect <id> --mode cli` verifies the installed CLI and shows the official
  login command; `--mode api --key-stdin` stores an API key in the OS credential store (never in
  argv/config). `hive providers disconnect` removes it.
- `hive providers models [--provider <id>] [--json]` lists each provider's runtime model pool
  with effort, context window, tools/vision support, cost class and enabled state;
  `hive providers model <provider> <model> enable|disable [--json]` toggles a model. Disabled
  models are hidden from the `/model` picker and excluded from auto, pinned and fallback routing
  (preferences persist in SQLite).
- `hive suggest [--open] [--json]` prints/opens the GitHub feature-request form.
- Self-updates are disabled in this fork. Rebuild from a reviewed commit.
- The desktop app uses the real core (`hive ui snapshot --json` plus doctor/providers catalog)
  instead of demo data, and exposes provider connection and GitHub update/feedback controls in
  Settings.

Claude Code has no runtime model-list command, so configure `HIVE_CLAUDE_MODELS` (comma
separated ids) if you want it in the automatic catalog. Antigravity uses `agy models` (or
`HIVE_ANTIGRAVITY_MODELS` as an override); ACP agents use `HIVE_ACP_MODELS`.

### Desktop (Tauri 2 + Svelte 5)

```bash
cd apps/desktop
pnpm install
pnpm dev                  # browser preview against the built-in mock bridge
pnpm test                 # 55 Vitest + axe tests
pnpm run check            # svelte-check
pnpm build                # static frontend bundle
pnpm tauri dev            # native shell (requires Tauri prerequisites)
pnpm tauri build          # desktop installers (not run in CI for v0.1.1)
```

Provider management lives in the desktop **Providers** tab (also available under Settings → Providers
and as a button in the onboarding wizard). Each provider/mode has a **model pool** panel: check
the runtime models, filter the list, and enable or disable models individually or in bulk (the
same preferences the CLI manages). OpenCode has two modes there: **OpenCode CLI** shows
`npm install -g @opencode/cli` and `opencode auth login` and its Connect button verifies the CLI;
**OpenCode inference API** asks for an API key in a masked field and stores it in the OS credential
store. The browser preview (`pnpm dev`) cannot run the local core and shows a hint instead of the
catalog — use `pnpm tauri dev` (or `hive tui`/`hive`) for live provider management. Build the CLI
first (`cargo build -p hive-cli`) or set `HIVE_BIN`; the Tauri shell automatically finds
`target/debug/hive.exe` (or `target/release/hive.exe`) in the repository before falling back to
`hive` on PATH.

The desktop UI starts in **light** theme (dark and system remain selectable and saved
preferences win) with a larger, more readable type scale. In Tauri dev, Vite ignores the Rust
`src-tauri` target directory so Windows rebuilds no longer lock the dev server.

The Tauri shell only exposes a narrow command bridge (`hive_cli`, provider connect/disconnect,
`hive_open_url`), which runs the local `hive` binary. No shell/filesystem/network plugin is granted
to the webview; CSP is locked to self/IPC/loopback.

More screenshots (dark/light, en/ru, 390px narrow, onboarding error, empty board, stats,
diagnostics, settings) are in [`docs/ux/screenshots/`](docs/ux/screenshots/) and clickable UX
mockups live in [`docs/ux/index.html`](docs/ux/index.html).

## What is in v0.1.1

| Area | Highlights |
|---|---|
| Router (`crates/router`) | Pure deterministic policy over tiers/capabilities; limit pressure from 300/10080-minute windows; soft reserve cap + doubled cost pressure; critical fallback flag; hard stop; hysteresis; seeded bounded exploration; full trace. |
| Classifier (`crates/classifier`) | Rule classifier with 68-task labeled eval set and 9 traps; optional local-LLM classifier with timeout/JSON validation; `hive eval`. |
| Providers (`crates/providers`) | Codex App Server (official login, explicit model/effort every turn, approvals, rate limits); OpenCode CLI; Claude Code CLI; ACP stdio client; OpenAI-compatible/local HTTP provider with SSE; fake provider; discovery incl. WSL. |
| Core (`crates/core`) | SQLite WAL + FTS5, append-only migrations (v1–v4, incl. provider model preferences), swarm DAG scheduler/claims/worktrees/merge queue/blackboard/resume/stop, verification + escalation + rollback, queue, replay, stats, hooks, MCP registry, credential store abstraction, backup of pre-existing repo blobs, loopback WebSocket handshake/auth. |
| Security (`crates/security`) | Command/network policies, path containment, secret scanning/masking, prompt-trust wrapping, approval risk classification, hash-chained audit log. |
| Repo index (`crates/repo-index`) | Instruction precedence (`.hive/instructions.md` > `AGENTS.md` > `CLAUDE.md`), `@file`/`@folder`/`@git`/`@url`/`@thread` mentions, incremental repo map, project memory. |
| CLI/TUI (`crates/cli`) | `run`, `doctor`, `providers`, `limits`, `stats`, `eval`, `explain`, `queue`, `replay`, `thread`, `attach`, `swarm plan/run/status/stop/recipes`, `config export/import/path`, `mcp list/remove`, `protocol export/version`, `completions`, `tui`; JSON/CI modes; exit codes 0–4; ratatui dashboard. |
| Desktop (`apps/desktop`) | Svelte 5 workspace with swarm cards/DAG/list/timeline, composer + plan preview, inspector (diff/approvals/terminal/router/context/memory/artifacts), statistics, router decisions with traces, diagnostics, settings, onboarding wizard, command palette, shortcuts, empty/error states, EN/RU, light/dark/system (light default), Providers view with connections + model pool, larger type scale. |

See [`docs/PROGRESS.md`](docs/PROGRESS.md) for known gaps (agentic tool loop for raw
OpenAI-compatible endpoints, Codex multi-profile selection, local benchmark/DND enforcement,
live Codex/Tauri installer tests, fuzz/mutation runs).

## Documentation

- [Architecture](docs/ARCHITECTURE.md)
- [Decisions (ADR log)](docs/DECISIONS.md)
- [Progress / gaps](docs/PROGRESS.md)
- [Router policy](docs/ROUTER_POLICY.md)
- [Security model](docs/SECURITY_MODEL.md)
- [Privacy](docs/PRIVACY.md)
- [Provider setup and current list](docs/PROVIDERS.md)
- [Adding a provider](docs/ADD_PROVIDER.md)
- [Provider research](docs/research/providers.md)
- [Codex App Server research](docs/research/codex-app-server.md)
- [T3 Code feature map](docs/T3_FEATURE_MAP.md)
- [UX mockups](docs/ux/index.html)
- [Changelog](CHANGELOG.md)
- [Third-party notices](THIRD_PARTY_NOTICES.md)

## Scope of v0.1.1

Explicit **non-goals**: an IDE-grade editor, cloud sync, multi-user mode, bypassing provider
limits or terms, telemetry. HiveRoute never reads or copies your Codex credentials; it invokes
the official CLI and its app-server.

## Licence

MIT © HiveRoute contributors. See [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
