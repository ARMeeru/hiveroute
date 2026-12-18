# HiveRoute v0.1.0 Design

This project implements the full HiveRoute v0.1.0 specification (`HiveRoute_prompt_v2.md`)
autonomously, without waiting for interactive approval. The specification is the approved
design; decisions made where it was silent are recorded in `docs/DECISIONS.md`.

## Intent

Build a local-first orchestrator for a swarm of coding agents that (a) selects model/effort
per task based on complexity, limits and history with an explainable trace, (b) uses Codex
subscription limits efficiently through the official CLI, (c) runs parallel agents in isolated
worktrees with claims, a shared blackboard and a merge queue, and (d) ships CLI/TUI and a Tauri
desktop UI over one Rust core.

## Approaches considered

1. **Rust core + Tauri 2/Svelte desktop (chosen).** Single binary, low RAM, fast start, shared
   core for CLI/TUI/desktop, protocol enables future web/mobile clients. Cost: Rust UI shell
   needs toolchain and signing for installer.
2. **Electron + Node core.** Faster UI iteration, but idle RAM far above the 150 MB target and
   Node runtime for the daemon compromises the < 60 MB core idle goal.
3. **Tauri + SolidJS.** Comparable to Svelte; Svelte chosen for smaller ecosystem friction and
   simple runes/stores in Svelte 5; either satisfies constraints.

## Parts

- Rust workspace: `protocol`, `router`, `classifier`, `providers`, `security`, `repo-index`,
  `core`, `cli`; scripted fake Codex App Server; SQLite with FTS5 and append-only migrations.
- Router pure policy with tiers, limits windows by duration (300/10080), hysteresis, cache
  penalty, seeded bandits, fallback chain and handoff packet.
- Swarm engine with DAG, worktree isolation, claims, blackboard, merge queue, anti-regression
  verification and rollback refs; resume after restart.
- Security: command/network policies, path containment, secret scanner, untrusted-data wrapper,
  hash-chained audit log, loopback token + Origin checks.
- Desktop UI per `docs/ux/index.html` mockups; CLI/TUI; i18n en/ru; themes.
- Testing: unit/property/mutation, fake provider integration/chaos, migrations, security,
  CLI snapshots, frontend tests, CI matrix.

## Non-goals

IDE-grade editor, cloud sync, multi-user, limit/ToS evasion, telemetry.

## What is left to the builder

Everything in the phase plan; any open choices are resolved in `docs/DECISIONS.md`.
