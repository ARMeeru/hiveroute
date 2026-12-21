# Architecture Decisions (ADR log)

Format: Context → Decision → Consequences. Every non-obvious choice and every borrowing from
third-party code is recorded here. Status values: Accepted, Superseded, Proposed.

## ADR-0001: Product name and repository

- **Context:** Working name is HiveRoute, CLI `hive`, repository `hiveroute`. A name conflict on
  npm/GitHub would require an alternative.
- **Decision:** Keep **HiveRoute** (`endeprys/hiveroute`, CLI `hive`, Rust crates prefixed
  `hive-`). No conflicting public package was found in the `endeprys` namespace at bootstrap.
- **Consequences:** All docs, binary and namespace use HiveRoute. If a conflict appears later,
  rename only user-facing branding and record an ADR; wire protocol and DB stay stable.

## ADR-0002: Core in Rust, single binary, SQLite

- **Context:** Priorities are low RAM/CPU, predictable behaviour, testability, Windows-first
  with macOS/Linux support. The core must run headless for CLI, TUI, desktop and future
  web/mobile clients.
- **Decision:** Rust workspace. One `hive` binary contains subcommands over shared library
  crates. Persistence is SQLite (WAL + FTS5), append-only migrations. Pure policy crates
  (`hive-router`, rule classifier, most of `hive-security`) perform no I/O. The core uses a
  synchronous, thread-based runtime (no Tokio): provider reader threads, bounded channels,
  explicit timeouts, and OS process-tree guards for cancellation.
- **Consequences:** Fast cold start, single distributable, memory-safe parsing, predictable
  cancellation. Avoiding Tokio keeps the dependency tree and binary smaller; concurrency is
  explicit through threads and SQLite WAL. UI is decoupled through a versioned protocol; Tauri
  uses the same core. Build matrix covers Windows, macOS and Linux.

## ADR-0003: Desktop stack — Tauri 2 + Svelte + Vite

- **Context:** Target cold start < 1.5 s, idle UI < 150 MB; avoid Electron and heavy UI kits.
  T3 Code's UI is an inspiration only, no assets or names are reused.
- **Decision:** Tauri 2 shell with a Svelte 5 + Vite frontend. No component library; design
  tokens in plain CSS. CodeMirror/xterm are lazy-loaded only when those panels open (phase 8+).
- **Consequences:** Small binary and low RAM; Rust toolchain needed for shell builds. The
  frontend also builds as a static web app against a mock bridge for mockups/tests.

## ADR-0004: Loopback protocol and capability negotiation

- **Context:** UI and core are separate processes in dev and can be separate machines later;
  protocol must be typed from a single source and tolerate version skew.
- **Decision:** JSON messages over loopback WebSocket (`ws://127.0.0.1:<port>/ws`) with a
  per-launch bearer token passed via environment/argv (never logs) and Origin checks. Every
  client hello negotiates `protocol_version` and capability set; unknown fields are ignored.
  Rust types in `crates/protocol` are the source of truth; TypeScript bindings and JSON Schema
  are generated and checked in CI. Core also exposes CLI `--json` for scripting.
- **Consequences:** Future web/mobile clients reuse the protocol. Tests include version skew,
  bad tokens and unknown capabilities.

## ADR-0005: Codex integration via official `codex app-server`

- **Context:** Subscription limits should be used through official Codex login. App Server is
  experimental and changes between releases.
- **Decision:** Spawn `codex app-server` with stdio JSON-RPC (line-delimited JSON). Pin a
  minimum tested Codex version and snapshot generated schemas under
  `fixtures/schemas/<version>/`. Runtime reads `model/list` and `account/rateLimits/read`; model
  names are never hard-coded in policy. Explicitly set `model` and `effort` on every
  `turn/start` because App Server sticky overrides survive across turns. Rate-limit windows are
  identified by `windowDurationMins` (300 = 5h, 10080 = weekly), not by `primary`/`secondary`
  ordering, and a missing window is normal. Approval server-requests are answered explicitly;
  never auto-accept without policy. See `docs/research/codex-app-server.md`.
- **Consequences:** Tests run mainly against a scripted fake App Server; live tests are manual
  (`live` tag). Unknown protocol versions degrade with a clear `hive doctor` message.

## ADR-0006: Third-party research and licence policy

- **Context:** T3 Code (`github.com/pingdotgg/t3code`, MIT) and codex-router (MIT) are useful
  references.
- **Decision:** Study features and public protocol documentation; reimplement in our own
  architecture. Do not copy T3 names, logos or assets. If any code fragment is reused, record
  file/commit and keep the MIT notice in `THIRD_PARTY_NOTICES.md`. Feature mapping lives in
  `docs/T3_FEATURE_MAP.md`.
- **Consequences:** Clean licensing, no brand confusion; attribution file is maintained.

## ADR-0007: Free model pool for building this repository

- **Context:** The user requested SubQ Savant agents from the free model pool, chosen per task.
- **Decision:** Delegate research, fixture generation, security tests and review to
  `opencode-go/subq-savant-1.4-free` (or `opencode/subq-savant-1.4-free` fallback) with
  variant chosen by task: `low` for mechanical/format work, `high` for implementation, `max`
  for architecture, protocol research and review. The lead integrates and verifies all work.
- **Consequences:** No paid model spend for delegated work; all delegated artifacts are
  reviewed and tested locally before commit.

## ADR-0008: Local models are optional lower-tier executors

- **Context:** Local models provide zero-limit fallback but vary in tool calling and context.
- **Decision:** Provider probes capabilities and exposes runtime catalog data; the router only
  assigns tasks whose required capabilities are satisfied. Local endpoints are discovered on
  standard loopback ports and modeled as zero-cost candidates. Local concurrency/benchmark/DND
  knobs exist in config.
- **Consequences:** No hard dependency on Ollama/LM Studio; tests use local fake HTTP servers.
  **v0.1.0 gap:** automatic connect benchmark, strength downgrade after poor benchmark and
  enforcing local concurrency/DND pauses are not implemented yet; they are tracked in
  `docs/PROGRESS.md`.

## ADR-0009: Provider adapters over existing CLIs and plain HTTP endpoints

- **Context:** Only Codex has a documented bidirectional agent protocol (App Server). OpenCode,
  Claude Code and arbitrary ACP agents already manage auth, tools and model access; raw
  OpenAI-compatible endpoints expose chat completions only.
- **Decision:** Wrap OpenCode and Claude Code as child processes with their documented
  non-interactive JSON streaming modes and explicit model/effort arguments, never reading their
  credential files. Implement a focused ACP JSON-RPC stdio client (initialize, session/new,
  session/prompt, streaming updates, permission requests, cancel). Implement a plain
  OpenAI-compatible/local HTTP provider with `/models`, SSE streaming and vision parts for local
  and paid-API fallback plus classifier use. Keys are resolved by name from the OS credential
  store and held only in memory.
- **Consequences:** Deterministic contract tests use fake Node scripts and loopback HTTP servers.
  OpenCode exposes a runtime model list (`opencode models`); Claude Code and ACP have no
  standard list call, so their catalogs are supplied through `HIVE_CLAUDE_MODELS` /
  `HIVE_ACP_MODELS`. The raw HTTP provider does not implement an agentic tool-execution loop in
  v0.1.0 and is documented as a gap for coding fallback.

## ADR-0010: Reserve policy is a soft cap with doubled cost pressure

- **Context:** An earlier draft hard-blocked medium/high tiers whenever weekly remaining fell
  below `reserve_pct`. That can prevent urgent-complexity work from reaching a capable model and
  makes the policy discontinuous at the threshold.
- **Decision:** When weekly remaining < `reserve_pct` (default 15%) for a non-urgent task, cap
  the *required* tier at `low` and double the cost penalty for every candidate. Higher tiers
  remain eligible and win only when their capability/quality advantage outweighs the extra cost.
  At/below `critical_limit_pct` the router still chooses the best available candidate but sets
  `fallback_required = true`; at/below `hard_stop_pct` subscription candidates are excluded.
  Every branch is recorded in the trace (`reserve_downgrade`, `critical_limit`, `hard_stop`).
- **Consequences:** Expected cost is monotonic and continuous around the reserve boundary, and
  the trace explains downgrades. `docs/ROUTER_POLICY.md`, router tests and this ADR are the source
  of truth; earlier hard-block wording is superseded.

## ADR-0011 — Optional CLI subscription pool for labs

The labs profile lists exact model IDs for each permitted native CLI. Provider
discovery can include other accounts and API endpoints. With this table present,
CLI auto mode only registers listed CLIs. Core routing then intersects each
runtime catalog with the configured IDs and removes disabled models before
selection, including pins and fallback. An empty table fails validation.
Newly discovered models need an explicit opt-in. An omitted table preserves
existing behavior. This limits routing choices but cannot confirm billing
terms or enforce the external CLIs' tool policies.
