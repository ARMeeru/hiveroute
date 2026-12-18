# T3 Code: research note

- Status: Phase 1 research, 2026-12-18. Companion map: [../T3_FEATURE_MAP.md](../T3_FEATURE_MAP.md).
- Subject: T3 Code, <https://github.com/pingdotgg/t3code>, commit
  `6c90181c71445a92277f5c0a53d556786f01c6c0` (2026-12-18), MIT (Copyright (c) 2026 T3 Tools Inc.).
- Method: `git clone --depth 1 https://github.com/pingdotgg/t3code "$env:TEMP\t3code-research"`,
  then read `README.md`, `LICENSE`, `TRADEMARK.md`, `t3.json`, `docs/user/`, `docs/internals/`,
  `packages/contracts`, and selected server/web/mobile sources. The app was not built or run.
  No credentials were read and nothing was copied into HiveRoute.
- Scope: product and architecture research for HiveRoute; see ADR-0006 for the licence policy.

## What T3 Code is

T3 Code calls itself "the open-source control plane for coding agents". It is not a harness: it
drives agents already installed and signed in on the user's machine (Claude Code, Codex, OpenCode,
Grok Build, Antigravity, Kiro, Pi, Muse Code, fx, or any ACP agent) and gives them one interface
across desktop, web and mobile. The user brings their own subscription or API keys; T3 does not
resell tokens. A server on the host owns execution; clients are remote controls.

## Stack and repository shape (verified)

- pnpm workspace, TypeScript monorepo (`package.json`: `@t3tools/monorepo`, private).
- `apps/server` (`t3`, version 0.1.16), `apps/web` (React/Vite), `apps/desktop`
  (Electron 44, `dist-electron/boot.cjs`), `apps/mobile` (Expo/React Native), `apps/marketing`,
  `apps/docs`, `apps/mobile-nitro`.
- ~30 `packages/`: `contracts`, `client-runtime`, `provider-core`, `provider-<name>` adapters,
  `effect-acp`, `effect-codex-app-server`, `source-control-*`, `shared`, `ssh`, `tailscale`,
  `terminal-ghostty`, and more.
- Server state is SQLite via `node:sqlite` (`@t3tools/shared/nodeSqliteClient`,
  `apps/server/src/persistence/Sqlite.ts`) with append-only migrations under
  `apps/server/src/persistence/Migrations`.
- Effects are modeled with Effect (`effect` is a server dependency); there is no Rust core in T3
  (only small native helpers under `native/`).

## Architecture facts worth reusing as principles

- **Server owns execution; clients never substitute their own filesystem, credentials or machine
  state.** `docs/internals/01_architecture.md`. Desktop bundles a server, but its renderer obeys
  the same boundary.
- **Typed wire boundary.** `packages/contracts` is shared by independently versioned clients and
  servers; subscriptions send only the state a client needs. Socket authentication does not
  authorize every method (`docs/internals/04_environment-auth.md`).
- **Durable intent, then side effects.** `apps/server/src/orchestration-v2/Orchestrator.ts`
  serializes commands and decides events without I/O; `EventSink.ts` commits events, projections,
  receipts and outbox effects in one database transaction; `EffectWorker.ts` performs side
  effects afterwards and feeds results back as commands. A command ack means intent committed,
  not that provider work finished. This is close to HiveRoute's queue/event design and validates
  keeping I/O out of decisions.
- **Bounded replay.** The event log retains only a replay window, so projections cannot be
  rebuilt from scratch; stored events must stay decodable across upgrades.
- **Settings ownership.** Client preferences live on the client; environment defaults and project
  overrides live on their server. An unavailable target never falls back to another environment.
- **Checkpoints are hidden Git refs**, taken after a turn ends as an outbox effect; a missing
  checkpoint reads as pending and blocks rollback/restore until captured.
- **Desktop isolation.** Native modules never load on the Electron main startup path; crashy
  capabilities run in child processes with deadlines.

## Providers and models

- Adapter boundary: `packages/provider-core/src/server/ProviderAdapter.ts`. Orchestration and
  clients read declared capabilities, never provider names (`docs/internals/03_providers.md`).
- Provider *instances* own credentials, catalogs and session state, so two accounts on one driver
  cannot share mutable state. Ambient credentials are stripped if the instance did not configure
  them.
- Capabilities are honest: fork, rollback, steering, subagent, model-switch-in-session and
  permission modes are turned off when the provider lacks them, and orchestration degrades.
  Missing permission modes are never emulated by auto-answering approvals.
- Model catalogs come from providers at runtime, plus a bundled `model-manifest.json`
  (`apps/server/src/provider/model-manifest.json`) for offline startup and remote updates.
  `"Default"` is a sentinel, never a model ID.
- Strict ACP compliance for non-first-party agents; dedicated adapters only for first-party
  drivers that need behavior outside ACP.

## Mechanisms studied

- **Model switch marker.** `OrchestrationV2ModelSwitch` (`packages/contracts/src/orchestrationV2.ts`)
  is attached to a user message, and the clients render only what changed
  (`apps/web/src/components/chat/V2LifecycleRow.tsx`,
  `apps/mobile/src/features/threads/thread-handoff-row.tsx`). Cross-provider switches become a
  handoff divider with budgeted history (`docs/user/portable-handoffs.md`).
- **Delegation.** `delegate_task` (`apps/server/src/mcp/OrchestratorMcpService.ts`) can target
  another provider/model, a worktree or a linked machine. `@model` in the composer is only a
  reference; it does not change the thread's model.
- **MCP.** One `mcpServers` map in `~/.t3/userdata/settings.json`, injected into supported agents;
  secret values are `${ENV}` references or stored in T3's secret store, with per-project
  overrides (`docs/user/tools.md`, `apps/server/src/mcp/AgentMcpServers.ts`,
  `apps/server/src/mcpServerSecrets.ts`). Agent configs are read for import but never edited.
- **Skills.** Provider-owned skill folders are discovered and surfaced under `$`; `:skill-name`
  expands instructions into the draft; `disabledSkills` hides them (`docs/user/composer.md`).
- **Project actions.** `t3.json` scripts support `runOnWorktreeCreate`, `async`, `stopOnSettle`,
  `runOnSettle`, preview URLs, worktree defaults and custom layout commands
  (`docs/user/t3-json.md`, `apps/server/src/project/ProjectSetupScriptRunner.ts`).
- **Worktrees.** A thread can get its own worktree and branch; multi-repo projects create one per
  repository; cleanup has explicit safety triggers (`docs/user/multi-repo-projects.md`,
  `docs/user/project-settings.md`).
- **Rewind.** "Edit from here" reverts the conversation and optionally files; the server refuses a
  file revert when the provider cannot rewind its conversation (`docs/user/composer.md`,
  `docs/internals/01_architecture.md`).
- **CLI.** `t3 thread start|send|show|configure|list` with `--wait`, `--json`, `--worktree`,
  `--provider`, `--model`, `--option` (`docs/user/cli.md`).
- **Automation.** Scheduled tasks and webhook automations have HMAC verification, filters,
  dedupe/coalescing, offline buffering and untrusted-placeholder wrapping
  (`docs/user/project-settings.md`, `apps/server/src/scheduledTasks/`). Durable workflows
  (`~/.t3/workflows/*.ts`, `skills/t3-workflows/SKILL.md`) are a Labs feature.

## UX / layout observations

- Three-region desktop shell: thread sidebar, conversation with composer, right panel
  (Diff / Pull requests / Subagents / terminal). Thread details is a small card, not a modal.
- Command palette (`Cmd/Ctrl+K`) plus pervasive keybindings; the palette searches threads by
  title, branch, PR, project and message text.
- The composer is the control center: model, effort, permissions, attachments, context chips
  (files, PRs, threads, models), queue/steer, prompt stash, `@`/`#`/`$`/`/` triggers.
- Onboarding is a Welcome page: optional account connect, per-agent install/sign-in cards,
  project and conversation import, phone pairing.
- Permission prompts are inline and mode-driven; subagent approvals bubble up to the parent.
- Appearance is light/dark/system, with the boot script following the OS preference by default;
  themes can be published by the environment. Mobile is a native app with adaptive columns and
  sheets, not a responsive web wrapper.
- HiveRoute should adopt the information architecture (sidebar, conversation, diff/details,
  palette, inline approvals) with its own layout, icons, naming and visual language.

## What HiveRoute should not copy

- T3's name, wordmark, logos, app icons, screenshots or trade dress. MIT covers source code only
  (`README.md` "Trademarks and forks", `TRADEMARK.md`).
- The Electron/React/Expo stack and the TypeScript/Effect package layout: HiveRoute is
  Rust + Tauri + Svelte with a pure `router` crate.
- Provider-specific workarounds in shared code; HiveRoute keeps capabilities at the adapter
  boundary instead.
- Workflow/voice/browser/marketing surfaces in v0.1.0.

## Uncertainties / to verify later

- T3's exact model-picker interaction and divider styling were read from components, not observed
  by running the app.
- The first-run appearance on desktop may differ from the web boot script (which follows the OS);
  only the web boot logic was verified.
- Provider skill/command inventories differ by installed agent version; treat them as runtime data.
- The commit is a moving `main` snapshot from 2026-12-18; T3's architecture is explicitly
  evolving, so re-check before relying on a detail.
