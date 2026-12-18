# Non-Codex providers: research notes

- Status: Phase 1 research, 2026-12-18, Windows 11 + PowerShell 7 + WSL.
- Scope: OpenCode CLI, Claude Code CLI, ACP, OpenAI-compatible servers (OpenRouter,
  Ollama, LM Studio, llama.cpp), Codex auto-discovery, credential storage, Windows/WSL.
- Method: local `--help`/`--version` of installed tools plus official documentation
  (fetched 2026-12-18). Nothing was logged in; no credential files were read.

## Verified local baseline

| Tool | Command | Output |
|---|---|---|
| OpenCode | `opencode --version` | `opencode v2.5.1` (npm `@opencode/cli`, shim `%APPDATA%\npm\opencode.ps1`) |
| Claude Code | `claude --version` | `2.1.332 (Claude Code)` (npm shim `%APPDATA%\npm\claude.ps1`) |
| Ollama | `ollama --version` | `ollama version is 0.40.21` (`%LOCALAPPDATA%\Programs\Ollama\ollama.exe`) |
| LM Studio CLI | `lms` | file version 1.3.3.0 (`~/.lmstudio/bin/lms.exe`) |
| Codex | `codex --version` | `codex-cli 0.174.0` (`%LOCALAPPDATA%\Programs\OpenAI\Codex\bin\codex.exe`) |

Parsing rule: never match an exact version string; extract the first dotted number and
treat unknown formats as "present, version unknown".

## 1. OpenCode CLI

Sources: <https://opencode.ai/docs/cli/>, <https://opencode.ai/docs/cli/commands/>,
<https://opencode.ai/docs/cli/acp/>, `opencode --help`, `opencode run --help`.

- Non-interactive run: `opencode run [flags] [<message...>]`.
  - Model: `--model, -m <provider/model#variant>` (for example `opencode-go/subq-savant-1.4-free#high`).
  - Agent: `--agent <name>`; files: `--file, -f <path>`; session: `--session <id>`,
    `--continue`, `--fork`; permissions: `--auto`; worktree: `--worktree`.
  - Output: `--format <default|json>`. The docs describe JSON as newline-delimited JSON
    ("Emit newline-delimited JSON for scripts"). The exact event schema is not published in
    the CLI docs: capture a fixture from a real run in Phase 2 and parse defensively
    (ignore unknown fields, one JSON object per line).
- Server/attach modes: `opencode serve [--hostname --port --cors --stdio]` starts the v2 API
  and web server; any command accepts `--server <url>` to attach or `--standalone` to use a
  private server instead of the shared background service. `opencode api <operation|method path>`
  calls the running server.
- ACP: `opencode acp [--login]` is an ACP agent over stdio (see section 3).
- Auth: OpenCode reuses its own provider credentials (`opencode auth login`). HiveRoute must
  never read `auth.json`; it should rely on the CLI already being authenticated, and surface
  `auth_required` as an onboarding action.
- Server event names (useful for mapping JSON output) are documented at
  <https://opencode.ai/docs/build/api/>: `session.text.delta`, `session.reasoning.delta`,
  `session.tool.called`, `session.tool.success`, `session.tool.failed`,
  `session.retry.scheduled`, `session.usage.updated`, `permission.asked`, `permission.replied`.

## 2. Claude Code CLI

Sources: <https://code.claude.com/docs/en/cli-reference>,
<https://code.claude.com/docs/en/headless>, `claude --help`.

- Print mode: `claude -p "<prompt>"` (or `--print`). Stdin is read when piped (10 MB cap).
- Output formats (`--output-format`, print mode only):
  - `text` (default), `json` (single result object), `stream-json` (NDJSON stream).
  - `--input-format text|stream-json`; `--include-partial-messages` and
    `--include-hook-events` require `--print --output-format stream-json`.
  - JSON result includes `result`, `is_error`, `session_id`, `subtype`, `total_cost_usd`;
    `--json-schema` adds `structured_output`. Always check `is_error` before using `result`.
  - `stream-json` begins with a `system/init` message (model, tools, MCP servers, plugins,
    optional `capabilities[]`); API retries appear as `system/api_retry` with `attempt`,
    `max_retries`, `retry_delay_ms`, `error_status`.
- Sessions: `--continue`, `--resume <id|name>`, `--fork-session`, `--session-id <uuid>`.
- Permission modes (`--permission-mode`): `manual` (alias of `default`), `acceptEdits`,
  `plan`, `auto`, `dontAsk`, `bypassPermissions`. Related: `--allowedTools`,
  `--disallowedTools`, `--tools`, `--permission-prompts host|none`,
  `--dangerously-skip-permissions`.
- Model/effort: `--model <alias|full-name>`, `--effort low|medium|high|xhigh|max`
  (`--help`); the docs also mention `ultracode` (xhigh + ultracode). Model aliases are
  runtime values, never hard-code them in routing policy.
- Windows note: `claude` here is an npm PowerShell shim; spawn via `cmd.exe /c claude.cmd`
  or `pwsh -File claude.ps1`, not by executing the `.ps1` directly from `CreateProcess`.

## 3. Agent Client Protocol (ACP)

Sources: <https://agentclientprotocol.com/protocol/overview>,
`/protocol/v1/initialization`, `/protocol/v1/session-setup`, `/protocol/v1/prompt-turn`,
`/protocol/v1/tool-calls`.

- Transport: JSON-RPC 2.0 over stdio, newline-delimited. Agents are subprocesses of the
  client. All paths absolute; line numbers 1-based; ACP keys camelCase, discriminated string
  values snake_case.
- `initialize` (client -> agent): `protocolVersion` (integer, currently `1`),
  `clientCapabilities` (`fs.readTextFile`, `fs.writeTextFile`, `terminal`, `auth.terminal`,
  `elicitation`, `plan`, `session.*`, `subagents`), `clientInfo{name,title?,version}`.
  Agent replies with `protocolVersion`, `agentCapabilities` (`loadSession`,
  `promptCapabilities{image,audio,embeddedContext}`, `mcpCapabilities{http,sse}`,
  `sessionCapabilities{list,resume,close,delete,...}`, `auth`), `agentInfo`, `authMethods`.
  Version negotiation: client sends its latest; agent echoes it or answers with its own
  latest; client should close on mismatch. Omitted capabilities mean unsupported.
- `session/new` `{cwd, mcpServers[]}` -> `{sessionId}`. Optional `session/load` (replays
  history), `session/resume`, `session/close`, `session/list`, `session/delete`.
- `session/prompt` `{sessionId, prompt: ContentBlock[]}` -> `{stopReason, usage?}` with
  `stopReason` in `end_turn|max_tokens|max_turn_requests|refusal|cancelled`.
- `session/update` notifications: `agent_message_chunk`, `agent_thought_chunk`, `tool_call`,
  `tool_call_update`, `plan`, `usage_update`, `available_commands_update`, etc.
- Permissions: agent calls `session/request_permission` with `toolCall` and `options[]`
  (`allow_once|allow_always|reject_once|reject_always`); client answers
  `{outcome:{outcome:"selected",optionId}}` or `{outcome:{outcome:"cancelled"}}`.
- Cancel: client sends `session/cancel` notification; agent aborts and must resolve the
  pending prompt with `stopReason: "cancelled"`. Client must answer pending permission
  requests with the cancelled outcome.
- Errors: `auth_required` when login is needed; `-32002` for unknown sessions
  (`session/close` should treat it as success).
- HiveRoute implication: an ACP client provider can wrap any ACP agent (OpenCode, Zed
  agents, future Claude/Codex adapters) and is the cheapest way to add many agents.

## 4. OpenAI-compatible HTTP APIs

Sources: <https://platform.openai.com/docs/api-reference/chat>,
<https://github.com/openai/openai-openapi>, <https://openrouter.ai/docs/quickstart>,
<https://openrouter.ai/docs/api-reference/list-available-models>,
<https://github.com/ollama/ollama/blob/main/docs/api.md>,
<https://lmstudio.ai/docs/developer/openai-compat>,
<https://lmstudio.ai/docs/developer/core/server>,
<https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md>.

- `GET /v1/models` -> `{"object":"list","data":[{"id","object":"model","created","owned_by"}]}`.
  Use it as the primary health probe and model catalog. OpenRouter's catalog is
  `GET https://openrouter.ai/api/v1/models` (auth optional; `/models/user` requires a key).
- `POST /v1/chat/completions` with `"stream": true` returns SSE: each event is
  `data: {ChatCompletionChunk}`; text is `choices[0].delta.content`; the terminator is
  `data: [DONE]`. `finish_reason` is `stop|length|tool_calls|content_filter`.
  Some local servers also implement `POST /v1/responses`.
- Tool calls stream as `delta.tool_calls[{index,id,type,function:{name,arguments}}]`
  (arguments arrive in fragments; concatenate by `index`); finish reason `tool_calls`.
- Vision content parts: `content: [{"type":"text","text":...},
  {"type":"image_url","image_url":{"url":"data:image/png;base64,..."}}]`.
- Base URLs:
  | Backend | Base URL | Notes |
  |---|---|---|
  | OpenRouter | `https://openrouter.ai/api/v1` | Bearer key; optional HTTP-Referer/X-OpenRouter-Title |
  | Ollama | `http://localhost:11434/v1` | native API also on `/api` (`/api/tags`, `/api/version`, `/api/ps`) |
  | LM Studio | `http://localhost:1234/v1` | `lms server start`; server default port 1234 |
  | llama.cpp | `http://localhost:8080/v1` (conventional) | current master `--port` default is **9931**; always pass `--port` explicitly |
- Health checks: `GET /v1/models` for all; Ollama `GET /api/version` or `/`; llama.cpp
  `GET /health` returns `{"status":"ok"}` (200) or 503 `{"error":{"code":503,"message":"Loading model"}}`
  while loading, plus `GET /props` and `GET /metrics`. LM Studio has no dedicated health
  route: `/v1/models` is the probe.
- 429 / retry: honour `Retry-After` (seconds or HTTP date, RFC 9110 §10.2.3) and
  `x-ratelimit-*` headers. Recommended policy: exponential backoff with full jitter
  (base 500 ms, factor 2, cap 60 s), max 5 attempts, retry only 408/409/425/429/5xx and
  transport errors; never retry 400/401/403/404/422. Per-provider circuit breaker
  (closed -> open after N consecutive failures -> half-open probe after cooldown) and a
  per-provider concurrency semaphore (local backends default 1). Record every attempt in
  SQLite for routing feedback.

## 5. Codex auto-discovery (Windows/macOS/Linux/WSL)

Sources: <https://developers.openai.com/codex/cli>, the official install scripts
(`install.ps1`, `install.sh`), local `where.exe codex`, `wsl.exe -d Ubuntu -e sh -c
"command -v codex"`.

- Windows standalone: `%LOCALAPPDATA%\Programs\OpenAI\Codex\bin\codex.exe` (a junction to
  `%USERPROFILE%\.codex\packages\standalone\current\bin`; verified). PATH is updated by the
  installer. npm global: `%APPDATA%\npm\codex.cmd` (not present on this machine).
- macOS/Linux standalone: installer default `$HOME/.local/bin/codex` (`CODEX_INSTALL_DIR`
  overrides); macOS Homebrew: `brew install --cask codex`.
- npm everywhere: `npm install -g @openai/codex`.
- winget: not documented by OpenAI as an official Codex channel in this research; do not
  assume it. Prefer PATH + known install dirs.
- WSL: `wsl.exe -l -q` lists distros (UTF-16LE output), `wsl.exe -d <distro> -e sh -lc
  "command -v codex"` detects a Linux binary. `wslpath -a 'C:\ProjectC\HiveRoute'` ->
  `/mnt/c/ProjectC/HiveRoute`; Linux files are reachable from Windows as
  `\\wsl.localhost\<distro>\...` (legacy alias `\\wsl$\<distro>\...` still works; both
  verified). This machine: distros `docker-desktop` (default) and `Ubuntu`; no `codex` in
  Ubuntu.
- Never read `~/.codex/auth.json` during discovery. Detection is binary name + `--version`
  only.

## 6. Credential storage

- Windows: Credential Manager (DPAPI-protected, user-scoped), target names like
  `hiveroute/<provider>`.
- macOS: Keychain (generic password item).
- Linux: Secret Service (GNOME Keyring / KWallet) over libsecret; headless boxes often have
  none, so fall back to an explicit `0600` file only with a warning, or environment variable.
- Rust: `keyring` 4.2.0 offers `v1` (simple cross-platform API) and `cli` feature modes;
  `keyring-core` plus per-platform store crates is the recommended app-level route.
  <https://docs.rs/keyring/latest/keyring/>.
- Caveats: OS stores protect against other users and casual disk theft, not against
  malware running as the same user; never log, serialize into SQLite, or pass secrets on
  the command line (argv is visible in process lists); zeroize buffers; redact in errors.

## 7. Windows / WSL implementation notes

- Spawn `.cmd`/`.ps1` shims through `cmd.exe /c` or `pwsh -File`; `CreateProcess` cannot run
  them directly. Quote paths with spaces.
- Always set a timeout and kill the process tree (Windows Job Objects); provider CLIs may
  leave children (browser, MCP servers).
- Set `CREATE_NO_WINDOW` for background children to avoid console flashes.
- Decode child output as UTF-8, tolerate CRLF, and never assume one line = one message
  unless the protocol says NDJSON. `wsl.exe -l -q` is UTF-16LE.
- Prefer native binaries over WSL; only fall back to WSL when the native probe fails.
  Avoid `/mnt/c` for heavy file I/O in WSL (slow); use the Linux filesystem.
- Path translation both ways: `wslpath -a -u|-w`; pass `cwd` to ACP as an absolute path in
  the target environment's format.

## Uncertainties / to verify in Phase 2

- Exact `opencode run --format json` event schema (not documented; capture a fixture).
- Claude `stream-json` message variants vary by version; pin a minimum and snapshot.
- ACP protocolVersion is currently 1 and may change; negotiate, never assume.
- llama.cpp default port changed over time (8080 -> 9931 in current master); always pass one.
- LM Studio/Ollama OpenAI-compat coverage differs per version (tools, vision, responses).
- Codex winget availability and future install paths; probe PATH + known dirs.
