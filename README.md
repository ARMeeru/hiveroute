# HiveRoute

**Local-first orchestration for a swarm of coding agents.** HiveRoute (`hive`) splits a goal
into a dependency graph, runs agents in parallel in isolated git worktrees, and routes every
task to the cheapest model/effort that meets its needs — using subscription limits
intelligently instead of burning them blindly.

> Status: v0.1.0 under active construction. See [`docs/PROGRESS.md`](docs/PROGRESS.md) for an
> honest, always-current list of what works and what does not. Russian overview:
> [`README.ru.md`](README.ru.md).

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

## Quick start (from source)

Requirements: Rust 1.85+ (tested on 1.99), Node 20+/pnpm 9+, and `git`. Optional: `codex` CLI,
`gh`, installed Tauri prerequisites.

```bash
cargo build --release -p hive-cli
cargo run -p hive-cli -- doctor
cargo run -p hive-cli -- providers
cargo run -p hive-cli -- eval
cargo run -p hive-cli -- run --provider fake "Fix the failing parser test"
cargo run -p hive-cli -- swarm plan "Add CSV export with tests"
```

Desktop (phase 8+):

```bash
cd apps/desktop
pnpm install
pnpm dev          # browser preview against mock bridge
pnpm tauri dev    # native desktop shell
```

## Documentation

- [Architecture](docs/ARCHITECTURE.md)
- [Decisions (ADR log)](docs/DECISIONS.md)
- [Progress / gaps](docs/PROGRESS.md)
- [Router policy](docs/ROUTER_POLICY.md)
- [Security model](docs/SECURITY_MODEL.md)
- [Privacy](docs/PRIVACY.md)
- [T3 Code feature map](docs/T3_FEATURE_MAP.md)
- [Adding a provider](docs/ADD_PROVIDER.md)
- [UX mockups](docs/ux/index.html)
- [Third-party notices](THIRD_PARTY_NOTICES.md)

## Scope of v0.1.0

Must-haves and should-haves are tracked in the phase plan and `docs/PROGRESS.md`. Explicit
**non-goals**: an IDE-grade editor, cloud sync, multi-user mode, bypassing provider limits or
terms, telemetry. HiveRoute never reads or copies your Codex credentials; it invokes the
official CLI and its app-server.

## Licence

MIT © HiveRoute contributors. See [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
