# HiveRoute progress

> Continuously updated after every commit. New context windows start here.

## Status

- Current phase: **0 — bootstrap / environment verification**
- Last updated: 2026-12-18
- Branch: `main`

## Phase gates

| Phase | Status | Evidence |
|---|---|---|
| 0 Environment + superpowers + skeleton | in progress | this commit |
| 1 Research, architecture, decisions, mockups, plan | not started | |
| 2 Protocol + fake Codex + Codex provider + `hive run` slice | not started | |
| 3 Router + classifier + eval + explain | not started | |
| 4 SQLite, history, stats, escalation, verification, rollback | not started | |
| 5 Swarm: DAG, worktrees, claims, merge queue, fallback, queue | not started | |
| 6 Security policies, secrets, audit, injection defense | not started | |
| 7 CLI/TUI + snapshots | not started | |
| 8 Desktop UI (Tauri + Svelte) | not started | |
| 9 Other providers, auto-discovery, onboarding, local models, MCP/hooks | not started | |
| 10 Packaging, updater docs, release v0.1.0 | not started | |

## Environment verified (2026-12-18)

- Rust `rustc 1.99.1`, Cargo `1.99.1`
- Node `v24.16.0`, pnpm `9.15.9`, bun `1.4.4`
- Git `2.54.0.windows.1`, `gh` authenticated as `endeprys`
- `codex-cli 0.174.0` present natively; WSL installed (default distro `docker-desktop`, no Linux codex expected)
- Superpowers skill set present at `C:\Users\aleksey.sazonov\.agents\skills` (brainstorming, writing-plans, TDD, subagent-driven-development, dispatching-parallel-agents, requesting-code-review, verification-before-completion, etc.)
- Free model pool available via OpenCode: SubQ Savant 1.4 Free (`opencode-go/subq-savant-1.4-free`, `opencode/subq-savant-1.4-free`), plus other free models. Subagents use SubQ Savant; variant chosen per task (low = mechanical, high = implementation, max = architecture/review).
- GitHub repository: created/public pending.

## Known issues / risks

- Full Tauri desktop compile and signed installer may be constrained by local Windows toolchain/signing cert; will record exact status.
- Codex schemas need snapshotting from installed `codex app-server`.

## Next step

Finish Phase 0 commit, launch Phase 1 research subagents, then write architecture and plan.
