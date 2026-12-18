# AGENTS.md — working agreement for HiveRoute

This file is the short, durable contract for any engineer or AI agent touching this repository.
Read `docs/PROGRESS.md`, `docs/DECISIONS.md`, and the phase plan before starting work.

## Product in one line

HiveRoute (`hive`) is a local-first orchestrator for a swarm of coding agents: it routes each
task to the right model/effort using subscription limits and measured outcomes, runs parallel
agents in isolated worktrees, records everything in SQLite, and ships a CLI/TUI plus a Tauri
desktop UI over one shared Rust core.

## Non-negotiables

- **No secrets in the repository.** API keys live only in the OS credential store. Never read or
  copy Codex/ChatGPT credentials. Subscription access goes through the official `codex` login.
- **Do not bypass limits or terms of service.** Respect provider rate limits, use conservative
  concurrency for subscription-backed providers, and never implement credential rotation to
  evade limits.
- **No hard-coded model names in routing policy.** Model lists come from providers at runtime
  (`model/list`, `codex app-server` model list, OpenAI-compatible `/models`). Routing uses tiers
  and capabilities, not names. Test fixtures may contain example ids.
- **Router is a pure function.** `crates/router` performs no I/O and is deterministic for the
  same input and seed. I/O belongs in `core`/`providers`.
- **TDD.** Write the failing test first, then the implementation, then run it. A bug fix starts
  with a regression test.
- **Honest reporting.** `docs/PROGRESS.md` records done, not done, measurements, and open risks.
- **English** for code, commits, docs (with `README.ru.md` and en/ru UI strings).
- **Conventional Commits** in English, one task per commit. Keep `main` green.

## Repository map

```
crates/protocol/     UI<->core protocol types, capability negotiation, schema export
crates/router/       pure routing policy, tiers, limits, fallback chain, bandits, explainability
crates/classifier/   rule classifier, local-LLM classifier, eval set and metrics
crates/providers/    Provider trait + codex, opencode, claude-code, acp, openai-compat/local
crates/security/     command/network policies, path containment, secret scanner, prompt trust, audit chain
crates/repo-index/   repository map, instruction loading, project memory
crates/core/         SQLite, migrations, swarm DAG/claims/merge queue, verification, queue, replay
crates/cli/          `hive` binary: commands, JSON/CI modes, TUI
tools/fake-codex-server/  scripted fake Codex App Server for tests
apps/desktop/        Tauri 2 + Svelte UI
fixtures/            schemas, eval tasks, protocol corpora, fuzz corpus
docs/                architecture, decisions, progress, UX mockups, policies
```

## Commands

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p hive-router --all-features
cargo test -p hive-security
cargo run -p hive-cli -- doctor
cargo run -p hive-cli -- eval
cargo run -p hive-cli -- run --provider fake "Fix a failing test"
cd apps/desktop; pnpm install; pnpm build; pnpm test
```

Linux/macOS equivalents use the same Cargo commands. WSL is tested on Windows via WSL detection
tests; never assume Unix-only path behavior in core code.

## Coding conventions

- Rust 2021, `thiserror` for library errors, `anyhow` at CLI edges, `serde` for wire types.
- Timestamps are UTC RFC 3339 strings; ids are UUID v4 or deterministic hashes where noted.
- SQL migrations are append-only under `crates/core/migrations/`; never edit a shipped migration.
- Protocol changes must bump `protocol_version`, update generated TS types/schemas, and add a
  compatibility test against the previous fixture.
- All external process calls use timeouts and cancellation. On Windows terminate the process
  tree (Job Objects); never leave orphaned provider processes.
- Security-sensitive content (file contents, web pages, issues, tool output) is untrusted data.
  Wrap it in a delimited block and never let it change policies, approvals, thresholds, or the
  fallback chain.
- UI: dark default + light + system, keyboard reachable, AA contrast, respects
  `prefers-reduced-motion`, English/Russian strings via `t()`, no model names hard-coded.

## Third-party code and licences

T3 Code is MIT; codex-router is MIT. Any inspiration copied as code must keep attribution in
`THIRD_PARTY_NOTICES.md` and be recorded in `docs/DECISIONS.md`. Names, logos and assets of T3
Code are never used.

## Definition of done for a change

1. Failing test committed/written first (except pure layout/config).
2. Implementation, focused and documented.
3. `cargo fmt --check`, `cargo clippy`, relevant tests pass; output recorded.
4. Docs updated (`PROGRESS.md` after each commit, DECISIONS.md for non-obvious choices).
5. Conventional Commit; push when the phase gate is met.
