# HiveRoute v0.1.0 · UX mockups

Clickable, self-contained HTML mockups for the HiveRoute desktop experience. This folder is
design-only: it does not touch the Rust workspace and contains no real credentials or network
calls.

## Open it

- Double-click `index.html`, or open it in a browser (`file:///.../docs/ux/index.html`).
- No server, build step, package install or CDN. Everything is local: one HTML file, one
  stylesheet, one classic script (no ES modules, so `file://` works).
- Designed for **1440×900** and **390×844**. Use the phone/desktop toggle in the reviewer bar to
  preview the narrow layout without resizing the window.
- Tested in Edge/Chrome. Requires JavaScript and modern CSS (container queries).

## Reviewer bar

The slim bar at the top is mockup chrome, not product UI:

- **Screens** (or `Ctrl/Cmd K`) opens the gallery of every screen and state.
- **Desktop / phone** switches between the 1440-wide layout and a 390×844 device frame.
- **Moon / sun / monitor** switches Dark, Light and System themes.
- **EN / RU** switches the translated chrome. Russian covers navigation, screen names, headings
  and key empty/error copy; long-form mock content stays English.

### Deep links

Every screen is hash-addressable, and the reviewer options are query parameters:

```text
index.html#workspace
index.html#onboarding
index.html#approvals
index.html?theme=light&lang=ru#workspace
index.html?viewport=narrow#workspace
index.html?view=dag#workspace
index.html?step=4#onboarding
```

| Parameter | Values |
|---|---|
| `theme` | `dark` (default), `light`, `system` |
| `lang` | `en` (default), `ru` |
| `viewport` | `wide` (default), `narrow` |
| `view` | `list` (default), `dag`, `timeline` |
| `step` | `1`–`5` for onboarding |

## Screens

| Hash | What it shows |
|---|---|
| `#workspace` | Main workspace: collapsible project/thread sidebar, Swarm Board, composer, right panel, limit-aware top bar, status bar. |
| `#onboarding` | Five-step first-run wizard: find Codex, sign in, providers, classifier benchmark, security policy. |
| `#plan` | Plan & cost preview modal over the workspace: DAG tasks, provider/model/tier, estimate range, warnings. |
| `#ws-empty-projects` | First-run empty state: no projects, add project or open onboarding. |
| `#ws-empty-tasks` | Empty thread: draft thread in the sidebar, empty board, cleared composer. |
| `#ws-codex` | Error state: Codex not logged in; provider pill and limit bars show “sign in”. |
| `#ws-limit` | Provider limit exhausted: weekly bar at 100%, automatic switch to the OpenCode fallback, reserve untouched. |
| `#approvals` | Approval queue with read/write/network/outside-project risk badges, diff previews, grouping and A/D/S hotkeys. |
| `#router` | Router decisions table with expandable “Why?” traces, alternatives, thresholds and “mark as wrong”. |
| `#stats` | Statistics: KPI cards, limit spend trend, savings vs always-high with coverage note, model × task table, CSV export. |
| `#settings` | Fourteen settings sections: providers, roles, thresholds, fallback, budget, verification, policies, MCP, hooks, i18n, theme, hotkeys, notifications, storage. |
| `#diagnostics` | Doctor checks, versions/paths, provider health, metrics and “copy report (no secrets)”. |

## Interactions worth trying

- **Swarm simulation** – agents advance every ~1.6 s. Pause/resume, stop, switch model, retry on
  another model, pin. Run (or `Ctrl+Enter` in the composer) resumes paused agents.
- **Board views** – List (cards), DAG (dependency graph, nodes clickable), Timeline (lanes).
- **Composer** – model pin menu, effort, routing mode, attach files, `@` mention, preview plan,
  run. The router one-liner updates with the selected effort/mode.
- **Right panel** – Diff, Approvals, Terminal, Router notes, Context, Project memory, Artifacts.
  Terminal copy and artifact downloads work.
- **Sidebar** – search and status filters, project folding, thread switching. Collapse on
  desktop; it becomes a drawer under 820 px.
- **Approvals** – risk filters, Allow / Deny / Allow for session, undo, refresh, `A`/`D`/`S`
  hotkeys.
- **Router decisions** – expand a trace, mark a decision wrong, filter erroneous/escalated/fallback.
- **Settings** – section navigation, switches, save, MCP/verification rows, database vacuum,
  JSON export, import picker.
- **Statistics** – range filters and a real CSV download of the table.
- **Diagnostics** – run doctor, copy the report or the paths.
- **Onboarding** – stepper navigation, scan, mock Codex sign-in, benchmark, policy presets.

## Design tokens

`tokens.css` is the single stylesheet and the token source.

- **Colour roles** – `--bg`, `--bg-soft`, `--surface`, `--surface-2/3`, `--line`, `--text`,
  `--text-2/3/4`, `--accent` (honey), `--ok`, `--warn`, `--err`, `--info`, `--violet`, `--focus`.
  Dark is the default; `[data-theme="light"]` overrides the palette and `[data-theme="system"]`
  follows `prefers-color-scheme`.
- **Typography** – system UI stack for prose, `ui-monospace` for technical data (models, paths,
  costs, timers, tables). Scale from 10 px micro-labels to 34 px headline numbers.
- **Space & shape** – a 4 px spacing scale, radii 4/6/8/12/16/full, hairline borders instead of
  heavy shadows.
- **Layout** – 48 px reviewer bar, 50 px product top bar, 26 px status bar, 264 px sidebar,
  380 px right panel. All are custom properties.
- **States** – status dots for running/waiting/error/done/deferred, risk badges for
  read/write/network/outside-project, tier badges L/M/S, success/warning/error outcomes.
- **Accessibility** – AA-targeted text contrast, visible `:focus-visible` rings, semantic
  buttons/links, `aria-live` toasts, keyboard hotkeys, and a global
  `prefers-reduced-motion` rule. Transitions are ≤180 ms; no heavy animation.

## Layout & responsive

The desktop shell is three columns: sidebar · center · right panel. Responsive behaviour is
driven by **container queries** on the app frame, so the narrow preview toggle behaves exactly
like a narrow window:

- ≤1180 px: narrower sidebar and right panel, secondary top-bar details hidden.
- ≤980 px: the right panel becomes an overlay drawer (Panel button).
- ≤820 px: the sidebar becomes an overlay drawer (hamburger), the composer compacts.
- ≤560 px: board controls collapse to icons, top-bar details drop, the composer stays usable.

A 390×844 emulation was checked for zero horizontal overflow on the workspace, approvals,
statistics and onboarding screens.

## Implementation mapping

These mockups map onto the real product surface without adding code to it:

- **Desktop UI** (Tauri 2 + Svelte) would implement these views over the shared protocol types
  in `crates/protocol`. The CLI/TUI reuses the same concepts with a text-first presentation.
- **Swarm Board** → swarm DAG, claims, worktrees and merge queue in `crates/core`.
- **Router notes / Router decisions** → the pure decision trace from `crates/router` (rules,
  weights, thresholds, alternatives, estimated cost). The mockup's model labels
  (`codex-large`, `codex-small`, `local-fast`, `fallback-1`) are capability placeholders, not a
  routing policy or a hard-coded model list.
- **Approvals** → command/network/path/secret decisions from `crates/security`.
- **Statistics** → history stored in SQLite by `crates/core`.
- **Diagnostics** → the `hive doctor` checks, versions, provider health and a secret-free report.
- **Settings** → local configuration; keys belong to the OS credential store, as the copy says.
- **Project memory / Context** → `crates/repo-index` and the loaded instruction files.
- **i18n** → `data-i18n` attributes plus an English/Russian dictionary in `app.js`; the product
  would keep en/ru resource files instead.
- **Theme** → one token layer for dark, light and system, matching the desktop app's three
  theme options.

Visual inspiration is T3 Code's dark, dense, calm feel, but no T3 names, logos or assets are used.

## Files

```text
docs/ux/
  index.html   all screens, modal, icon sprite
  tokens.css   tokens, themes, components, responsive rules
  app.js       routing, i18n, theme, swarm simulation, interactions
  README.md    this file
```

## Known limitations

- The swarm, approvals and benchmark are client-side simulations; nothing talks to a backend.
- Russian translation is illustrative chrome coverage, not a full content localization pass.
- Charts are hand-authored SVG with illustrative numbers.
- Buttons that depend on OS dialogs (import, notifications) only demonstrate their flow.
