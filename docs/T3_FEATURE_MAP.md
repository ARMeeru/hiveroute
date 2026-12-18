# T3 Code feature map for HiveRoute

- Status: Phase 1 research, 2026-12-18. Companion note: [research/t3-code.md](research/t3-code.md).
- Reference: T3 Code <https://github.com/pingdotgg/t3code>, commit
  `6c90181c71445a92277f5c0a53d556786f01c6c0` (2026-12-18), MIT (Copyright (c) 2026 T3 Tools Inc.).
- Method: shallow clone into `%TEMP%\t3code-research`, then read README, `docs/user/`,
  `docs/internals/`, `packages/contracts`, and server/web/mobile sources. The app was not run;
  UI claims come from its docs and components at that commit.
- Decisions: **Take** (same capability, own design), **Rewrite** (keep the idea, change the
  model), **Later** (roadmap), **Not needed**. ADR-0006 applies: no T3 names, logos, assets or
  copied code. Any future code reuse needs a `THIRD_PARTY_NOTICES.md` entry.
- Phase tags refer to the gates in `docs/PROGRESS.md`.

## 1. Mid-thread model / provider / effort switching with a timeline marker

- **What T3 does:** the composer model picker changes provider, model and reasoning effort inside
  an existing thread. A same-harness change is stored as `OrchestrationV2ModelSwitch { from, to }`
  on the next user message and rendered as a compact divider showing only what changed (model
  name and/or effort, e.g. `Sonnet → Opus high`). A cross-provider switch records a context
  handoff instead: a budgeted history transfer to the new provider session.
- **Evidence:** `docs/user/README.md` ("switch providers or models mid-thread");
  `docs/user/portable-handoffs.md`; `packages/contracts/src/orchestrationV2.ts:2013`;
  `apps/web/src/components/chat/V2LifecycleRow.tsx:803`;
  `apps/mobile/src/features/threads/thread-handoff-row.tsx:113`;
  `packages/client-runtime/src/handoff.ts:122`;
  `apps/server/src/orchestration-v2/ProviderSwitchService.ts`;
  `packages/provider-core/src/server/selectionTransition.ts:24` (`supportsModelSwitchInSession`).
- **Decision:** Take, rewritten.
- **Reason:** routing changes are the heart of HiveRoute; hiding them would make stats, replay
  and "why this model" answers lie. Whether a switch can happen in-session is a provider
  capability, never an assumption.
- **HiveRoute task idea:** P2 protocol items `model_switch` and `handoff`; P4 persist them in
  thread history; P7 TUI divider, P8 desktop divider; providers declare `switch_in_session`
  and `rewind` capabilities in `crates/providers`.
- **Licence:** MIT; concept and field shape only, reimplemented in Rust and our own UI.

## 2. `@model` delegation without switching the thread model

- **What T3 does:** typing `@` plus a model or provider name (`@opus`, `@opus:opencode`) inserts a
  model reference into the prompt for delegation. The thread keeps its own model; the agent can
  call `delegate_task` with another provider/model, an isolated worktree, or a linked machine.
  Provider-native subagents are read-only and report through the parent.
- **Evidence:** `docs/user/composer.md` ("Models (`@`)"); `docs/user/subagents.md`;
  `apps/server/src/mcp/OrchestratorMcpService.ts` (`delegate_task`).
- **Decision:** Take.
- **Reason:** it matches HiveRoute's premise (route each task to the best model) without lying
  about which model owns the thread. The child's model must be recorded for outcome scoring.
- **HiveRoute task idea:** P5 swarm `delegate` command with a model override; parse `@model`
  mentions in CLI/TUI; store parent/child task ids and the child's model in SQLite; P8 render a
  model chip and the child task in the DAG view.
- **Licence:** MIT; feature concept only.

## 3. Unified MCP server settings across providers

- **What T3 does:** one `mcpServers` list in `<t3-home>/userdata/settings.json` is injected into
  Claude, Codex, Grok Build, OpenCode and ACP agent sessions. Secrets are `${ENV}` references or
  entries in T3's secret store, never plain settings values. Per-project overrides live under
  `projectSettingsOverrides`. "Found in your agents" imports servers from each agent's own config
  without editing those files. A built-in T3 MCP server exposes orchestration tools to agents.
- **Evidence:** `docs/user/tools.md`; `apps/server/src/mcp/AgentMcpServers.ts`;
  `apps/server/src/mcpServerSecrets.ts`; `apps/server/src/mcp/OrchestratorMcpService.ts`.
- **Decision:** Take, rewritten.
- **Reason:** HiveRoute must never read provider credential files. One environment-level list
  with secret references is compatible with ADR-0005 and the `hive-security` secret scanner.
- **HiveRoute task idea:** P9 `hive mcp add|list|remove` plus a settings table; fan out to each
  provider adapter at session start; project overrides; redact secrets in logs and `--json`;
  expose HiveRoute's own orchestration tools over the same mechanism.
- **Licence:** MIT; config shape only. Do not copy T3's server names or default tools.

## 4. Skills via `$`

- **What T3 does:** `$` opens the skill menu of the selected environment/provider; `:skill-name`
  expands a skill's instructions into the draft (YAML metadata stripped); skills also appear in
  `/` unless disabled; `disabledSkills` hides them per environment or project. Skill discovery is
  the provider's job (`~/.claude/skills`, project `.claude/skills`, plugins, `.agents/skills`, …).
- **Evidence:** `docs/user/composer.md:166-176`; `docs/user/tools.md:83`;
  `docs/user/providers-claude.md:47-49`; `apps/server/src/provider/ProviderRegistry.ts`.
- **Decision:** Take, rewritten.
- **Reason:** skills belong to the underlying agent, so HiveRoute should index and surface them,
  not reimplement or copy them. Explicit invocation is safer than silent prompt injection.
- **HiveRoute task idea:** P9 discover skills per provider; `hive skills list`; TUI `$` picker;
  a project `disabled_skills` setting; enforce allowed roots and never read outside them.
- **Licence:** MIT; discovery concept only. Skill files belong to their agents.

## 5. Project actions and lifecycle hooks (`t3.json`)

- **What T3 does:** a checked-in `t3.json` declares up to 50 project actions with icons and
  lifecycle flags: `runOnWorktreeCreate`, `async`, `stopOnSettle`, `runOnSettle`, `previewUrl`,
  `autoOpenPreview`. It also sets worktree defaults (`defaultThreadEnvMode`, submodules, sparse
  patterns), multi-repo ignores, and custom `worktreeLayout` create/remove commands with
  `T3_WORKTREE_*` environment variables. Precedence is project > environment > `t3.json` >
  built-in default.
- **Evidence:** `docs/user/t3-json.md`; root `t3.json`;
  `apps/server/src/project/ProjectSetupScriptRunner.ts`; `docs/user/thread-sidebar.md`
  (worktree cleanup on settle).
- **Decision:** Take, rewritten as `hive.json`.
- **Reason:** parallel agents need deterministic worktree setup and cleanup. Hooks are also a
  security surface: they must be explicit, permission-gated, time-limited and audited.
- **HiveRoute task idea:** P5 `hive.json` schema plus setup/settle hooks in the worktree manager;
  P6 approval policy and process-tree kill; P8 "Actions" menu and a run log.
- **Licence:** MIT; schema idea only. Use our own field names where T3's are brand-specific.

## 6. Diffs, review, branches and worktrees

- **What T3 does:** each thread can run in its own Git worktree and branch. The Diff pane offers
  turn changes, uncommitted changes, full branch comparison and the newest 100 commits. Inline
  review comments become composer context chips. Git actions commit, push and open PRs; PRs can
  be reviewed, stacked, merged and watched. Multi-repo projects give each repository its own
  worktree on the thread branch.
- **Evidence:** `docs/user/diffs.md`; `docs/user/source-control.md`;
  `docs/user/thread-sidebar.md:3`; `docs/user/multi-repo-projects.md`;
  `apps/server/src/checkpointing/CheckpointStore.ts`; `apps/server/src/review`;
  `apps/server/src/pullRequest`.
- **Decision:** Take (already core to HiveRoute's plan).
- **Reason:** the merge queue and swarm claims need turn-scoped diffs, per-task branches and a
  review loop that feeds comments back to the agent.
- **HiveRoute task idea:** P5 worktree and branch per task; P4 checkpoint-based turn diffs;
  P8 diff pane with inline comments; P9 PR link/watch through `gh`.
- **Licence:** MIT; workflow concept only.

## 7. CLI thread management

- **What T3 does:** `t3 thread start|send|show|configure|list` scripts threads with `--wait`,
  `--json`, `--worktree <base>`, `--provider`, `--model`, `--option id=value` (for example
  `reasoningEffort=high` for Codex or `effort=high` for Claude), and `-` for a stdin prompt.
  `t3 thread configure` changes the next turn's model; a running turn keeps its own. `t3 workflow`
  and `t3 project` manage durable workflows and projects.
- **Evidence:** `docs/user/cli.md`; `docs/user/outside-agents.md` ("Host scripts (`t3 thread`)").
- **Decision:** Take, rewritten as `hive thread`.
- **Reason:** HiveRoute is CLI-first, and a scriptable thread client is also the best end-to-end
  test of the protocol.
- **HiveRoute task idea:** P7 `hive thread start|send|show|configure|list` over the same core API
  with `--json`; P2 minimal `hive run`; documented exit codes for needs-input and failure.
- **Licence:** MIT; command concept only.

## 8. Auto-discovery of installed agents

- **What T3 does:** the server probes provider CLIs on the host. The Welcome page lists agents that
  are installed/ready (Claude, Codex and Antigravity first), with the ACP Registry for everything
  else. A provider can have a binary path override, a compatibility check and an updater. Provider
  probes are deliberately passive: they must not start MCP servers, run hooks or open a login.
- **Evidence:** `docs/user/welcome-page.md`; `docs/user/install.md` ("Providers");
  `apps/server/src/provider/ProviderRegistry.ts`;
  `apps/server/src/provider/localBinaryProbe.ts`; `docs/user/providers-acp.md`.
- **Decision:** Take.
- **Reason:** HiveRoute has the same discovery problem, and the passive-probe rule is a security
  requirement (never read credentials, never start an agent just to check it).
- **HiveRoute task idea:** P9 discovery for `hive doctor` and onboarding: PATH plus known install
  dirs, `--version` only, WSL probe, ACP registry; persist `installed|ready|needs_auth` with no
  secrets and no agent session.
- **Licence:** MIT; concept only.

## 9. Rewind / rollback

- **What T3 does:** "Edit from here" on a sent message rewinds the conversation to before it and
  returns it to the composer, with two choices: revert the conversation only, or revert workspace
  files too (worktree threads only, and only when no other thread or session shares the folder).
  Turn-end checkpoints are hidden Git refs, so snapshots never add commits to the user's branch.
  If the provider cannot roll back its conversation, the revert is rejected before the filesystem
  is touched. ACP agents restart a fresh session with the kept history.
- **Evidence:** `docs/user/composer.md:96-101`; `docs/internals/01_architecture.md:50-63`;
  `apps/server/src/checkpointing/CheckpointStore.ts`; `docs/user/providers-acp.md:45`.
- **Decision:** Take.
- **Reason:** Phase 4 already includes rollback. The ordering rule is a correctness invariant
  worth adopting as a rule: prove the conversation can rewind before changing files.
- **HiveRoute task idea:** P4 checkpoint store on hidden refs plus
  `hive rollback --files|--conversation`; provider `rewind` capability; a regression test that a
  failed provider rewind leaves the workspace byte-identical.
- **Licence:** MIT; invariant and concept only.

## 10. [LATER] Schedules, webhooks, mobile/web client

- **What T3 does:** scheduled tasks (recurring, once, or on webhook) can start a new thread or
  continue one; durable TypeScript workflows (Labs) chain agents, code, schedules, webhooks,
  issue/PR triggers and human approvals with checkpointed steps; MCP events are delivered over
  HTTPS webhooks; the same server serves web, desktop and native mobile clients.
- **Evidence:** `docs/user/project-settings.md:53-72`; `docs/user/workflows.md`;
  `docs/user/outside-agents.md` (MCP events); `apps/server/src/scheduledTasks/*`;
  `apps/server/src/workflows`; `apps/mobile`; `docs/internals/11_mobile-layout.md`.
- **Decision:** Later.
- **Reason:** the protocol already targets web/mobile clients later, but durable workflows are a
  large surface that should wait for the swarm core. v0.1.0 needs neither.
- **HiveRoute task idea:** post-v0.1.0: `hive schedule` plus a tasks table; webhook HMAC,
  dedupe and coalescing; a mobile/web client over the loopback protocol. Do not ship workflows
  in v0.1.0.
- **Licence:** MIT; concept only.

## 11. UX / layout observations (what to learn, not copy)

- **Shell:** left thread sidebar (Pinned / Active / Working / Settled / Snoozed, groups,
  drag-to-settle), center conversation plus composer, right panel with Diff, Pull requests,
  Subagents tabs and a terminal drawer, plus a thread-details card.
- **Command palette:** `Cmd/Ctrl+K` is the main action surface; nearly every action has a
  keybinding and a palette entry.
- **Composer:** model picker, permission picker, attachments, queue-vs-steer behavior, and
  context chips for files, PRs and threads. It is the control center, not just a text box.
- **Onboarding:** the Welcome page offers optional account connect, agent setup cards
  (install → sign in → paste code), project/conversation import and a phone QR.
- **Permission prompts:** four modes (Supervised, Auto-accept edits, Auto, Full access) with
  documented per-provider differences; approvals appear inline; subagent approvals surface in the
  parent.
- **Appearance:** light/dark/system; the web boot script follows the system preference by default
  (`apps/web/index.html`), with built-in dark and light palettes, custom themes and
  environment-published themes.
- **Mobile:** a native Expo/React Native app with adaptive columns and sheets, not a web wrapper.
- **HiveRoute take:** a three-pane desktop (threads / conversation / diff+details), a command
  palette, the same permission vocabulary and inline approvals. Use our own icons, names,
  spacing and colors; no T3 layout, brand assets or screenshots.

## Not mapped / out of scope

- Voice input, read-aloud, browser automation, marketing site, T3 Connect relay, and the full
  workflow engine: interesting, but they do not change HiveRoute's v0.1.0 architecture.
- Anything not readable at the pinned commit is marked unverified in the research note.
