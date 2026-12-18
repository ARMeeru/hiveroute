# HiveRoute providers (December 2026)

This page lists the agents and model APIs that current coding-agent harnesses support, what
HiveRoute can connect to natively today, and what stays guided/manual. The list was refreshed on
2026-12-18 from the T3 Code provider docs (`t3.codes/docs/install#providers` and the per-provider
guides), the OpenCode inference API docs, Google Antigravity CLI docs, and each vendor's CLI docs.
Do not hard-code model IDs in code: model catalogs always come from runtime discovery
(`opencode models`, `agy models`, `codex app-server model/list`, `/models`, etc.).

## Modes

- **CLI/subscription (non-API)** — drive the agent's own CLI and its official login (for example
  `codex login`, `opencode auth login`, `claude auth login`, `agy login`, `grok login`). HiveRoute
  never reads or copies those credentials; the CLI keeps its own session.
- **API** — the user supplies an API key. HiveRoute stores it only in the OS credential store
  (service `HiveRoute`, key `provider.<provider>.api_key`) and resolves it by name at runtime.
  Connected API providers are metered (`paidApi = true`): automatic routing uses them only when
  `[router] allow_paid_api = true`; an explicit `--provider <id>` pin can still select them.

## Catalog

| Provider | Non-API mode | API mode | HiveRoute status |
|---|---|---|---|
| **Codex** (OpenAI) | Official `codex app-server` + `codex login` (ChatGPT subscription) | OpenAI API key via OpenAI-compatible `https://api.openai.com/v1` | Native CLI + API adapter |
| **Claude** (Claude Code) | `claude auth login`/`claude` CLI (`claude-code` provider) | Anthropic Messages API (`anthropic` provider, `https://api.anthropic.com/v1`) | Native CLI + API adapter |
| **OpenCode** | `opencode auth login`, `opencode models`, `opencode run --format json` | OpenCode Inference API (OpenAI-compatible `https://opencode.ai/inference/openai/v1`, key from opencode.ai auth) | Native CLI + API adapter |
| **Antigravity** (Google) | `agy` CLI: `agy login`, `agy models`, headless `agy -p "..." --output-format json` (ACP is used by T3 Code; HiveRoute uses headless JSON mode) | Gemini API via OpenAI-compatible `https://generativelanguage.googleapis.com/v1beta/openai` | Native CLI + API adapter |
| **OpenRouter** | — | OpenAI-compatible `https://openrouter.ai/api/v1` | Native API adapter |
| **Ollama / LM Studio / llama.cpp** | Local OpenAI-compatible endpoints on `127.0.0.1:11434`, `:1234`, `:8080` | — | Auto-discovered when running |
| **Grok Build** (Cursor) | Current official `grok` CLI supports ACP (`grok agent stdio`) after `grok login`; T3 Code uses the Cursor SDK/browser sign-in or `CURSOR_API_KEY` | `CURSOR_API_KEY` / xAI API (not wired as a native adapter yet) | Catalog entry with ACP command (`grok agent stdio`); model catalog via `HIVE_ACP_MODELS` |
| **Kiro** | `kiro-cli login` (Kiro CLI V3) | `KIRO_API_KEY` / ACP | Guided setup in catalog; configure `[providers.acp]` for ACP agents |
| **Pi** | `pi` then `/login` (Node 22.19+) | Provider keys via Pi environment | Guided setup in catalog; not a native adapter yet |
| **Muse Code** (Meta) | `muse login` | `META_API_KEY` | Guided setup in catalog; not a native adapter yet |
| **fx** | `fx login` (`fx.sh`) | Backend provider keys / endpoints | Guided setup in catalog; not a native adapter yet |
| **ACP Registry** | GitHub Copilot, Devin, Cline, Amp, Factory Droid and more via Agent Client Protocol | — | Generic `[providers.acp]` / `acp:<name>` provider; guided setup in catalog |

Notes:
- T3 Code's list as of December 2026: Codex, Claude, Grok Build (Cursor), Antigravity, OpenCode,
  Kiro, Pi, Muse Code, fx, and the ACP Registry (GitHub Copilot, Devin, Cline, Amp, Factory Droid,
  GLM Agent, etc.). Kiro/Pi/fx/Muse/ACP Registry are **guided** in HiveRoute v0.1.x: the catalog
  shows install/login commands and docs; the local command can be added under `[providers.acp]`
  if it speaks ACP.
- HiveRoute's OpenAI-compatible/local provider is a plain chat-completions backend (no agentic
  tool-execution loop); use CLI/ACP providers when you need an agent to edit files itself.
- `fake` is a deterministic offline provider for tests/demos only and is intentionally not shown
  as connectable in the desktop provider catalog.

## CLI

```powershell
hive providers                          # availability + runtime model catalogs (legacy view)
hive providers catalog                  # full catalog with modes, status and commands
hive providers catalog --json           # machine-readable catalog consumed by the desktop
hive providers connect opencode --mode cli        # verify CLI install; prints login guidance
hive providers connect opencode --mode api --key-stdin --json
hive providers connect claude --mode api --key-stdin --json
hive providers connect antigravity --mode cli
hive providers disconnect opencode --mode api --json
```

## GitHub suggestions and updates

- `hive suggest [--open] [--json]` prints or opens the GitHub feature-request form.
- `hive update --check [--json]` checks the latest GitHub Release for `endeprys/hiveroute` and
  reports current vs latest version, release notes, matched platform asset and checksum URL.
- `hive update --install [--json]` downloads the matching release archive plus `SHA256SUMS.txt`,
  verifies SHA-256, extracts it and replaces the current `hive` binary (on Windows the swap is
  handed to a detached helper after the running process exits).
- Desktop: **Settings → Providers** shows the live catalog; **Settings → GitHub & updates**
  checks for updates and opens the feature-request form. Release assets are built by
  `.github/workflows/release.yml` (`hive-windows-x86_64.zip`, `hive-linux-x86_64.tar.gz`,
  `hive-macos-aarch64.tar.gz`, `SHA256SUMS.txt`).

## Sources checked (2026-12-18)

- T3 Code docs: <https://t3.codes/docs/install#providers>, provider pages for
  `codex`, `claude`, `grok`, `antigravity`, `opencode`, `kiro`, `pi`, `muse`, `fx`, `acp`.
- OpenCode Inference API docs: <https://opencode.ai/docs/console/api/inference> (base URL
  `https://opencode.ai/inference/openai/v1`, model list `https://opencode.ai/inference/v1/models`).
- Google Antigravity CLI docs: <https://antigravity.google/docs/cli/overview>,
  `headless` (`agy -p ... --output-format json`), `reference` and `getting-started` (binary `agy`,
  `agy login` since 1.5.28, `agy models`).
- Official CLI docs for Kiro (`kiro.dev/docs/cli`), Pi (`pi.dev`), Muse Code
  (`dev.meta.ai/docs/muse-code`), fx (`fx.sh`), Grok CLI (`docs.x.ai/build/overview`).
