# Privacy

HiveRoute is local-first and has **no telemetry**. The default network activity of HiveRoute
itself is zero beyond the provider you explicitly configure or invoke.

## Data stored locally

| Data | Location | Notes |
|---|---|---|
| SQLite database (projects, threads, tasks, turns, events, verifications, router decisions, audit chain, stats) | `<data_dir>/hiveroute.db` | WAL files alongside; FTS index inside the DB |
| Attachments (screenshots, images) | `<data_dir>/projects/<id>/attachments/<sha256>.<ext>` | content-addressed; cleanup by retention/size |
| Artifacts (diffs, reports) | `<data_dir>/projects/<id>/artifacts/` | retention policy applies |
| Worktrees / snapshots | configured workspace temp / git refs | removed after merge/abort |
| Config | `hive.toml` in project or data dir | no secrets; only credential-store key names |
| Logs | stderr or `<data_dir>/logs/` | secrets masked by scanner |

Default data dir: Windows `%LOCALAPPDATA%\HiveRoute`, macOS
`~/Library/Application Support/HiveRoute`, Linux `~/.local/share/hiveroute`. Override with
`HIVE_DATA_DIR`. `hive config export` exports non-secret settings; "erase project data" removes
DB rows and artifacts for a project.

## Outgoing connections (exhaustive)

| Destination | When | Data sent |
|---|---|---|
| `codex app-server` child process (local stdio) → OpenAI Codex backend | User runs a Codex-backed task | Task prompt, selected context, attachments (vision models only), tool results as handled by official Codex |
| OpenCode / Claude Code child processes | User selects those providers | Task prompt/context through the installed agent CLI and its own configured provider |
| Configured ACP agent command (local stdio) | User selects an ACP provider | Prompt/context via ACP |
| Local OpenAI-compatible endpoint (default `127.0.0.1:11434` Ollama, `127.0.0.1:1234` LM Studio, `127.0.0.1:8080` llama.cpp) | Local provider selected/discovered | Prompts/attachments; never leaves the machine unless user points base URL elsewhere |
| User-configured OpenAI-compatible API base URL (e.g. OpenRouter, DeepSeek) | Only if user configures it and allows paid API use (fallback by default) | Prompts/attachments per OpenAI API |
| `@url` mention | User explicitly adds a URL to the composer | A GET request to that URL; page text wrapped as untrusted and scanned |
| GitHub via `gh` (optional) | User invokes PR/issue features | Only through the user's authenticated `gh` CLI |
| Tauri updater endpoint (optional) | Update check requested or scheduled per user setting | Version/platform; signed update metadata |

No analytics, crash reporting, remote logging or implicit model-list calls to unconfigured
hosts. Provider `model/list` is called only for the configured/selected provider. `hive doctor`
performs only local checks unless the user passes an explicit online flag.

## Secrets

- API keys/tokens are stored exclusively in the OS credential store (Credential Manager /
  Keychain / libsecret). They are never written to SQLite, config, logs or history.
- The secret scanner masks detected credentials before storage/logging; `block_on_secret`
  can block sending entirely.
- Screenshot attachments trigger a secret warning (key patterns/entropy metadata); images are
  only sent to the selected vision-capable model after confirmation.
- Deleting a project/credential is explicit; retention clean-up removes expired artifacts.

## Enforcement tests

`privacy_outgoing_connection_allowlist` asserts that the HTTP client wrapper only permits
base URLs from configured providers or an explicit `@url` fetch. Source lint/CI checks for
telemetry SDKs. `docs/PRIVACY.md` is referenced by a test that verifies every network-capable
provider declares its destination in configuration. Updates never download without signature
verification.
