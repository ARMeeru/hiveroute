# HiveRoute Security Model

## 1. Assets and adversaries

| Asset | Why it matters |
|---|---|
| Codex/ChatGPT session & subscription limits | Abuse or leakage violates user trust and provider ToS |
| Provider API keys / tokens | Stored only in OS credential store (Windows Credential Manager, macOS Keychain, libsecret) |
| User source code and files | Must stay local except content sent to the selected provider model |
| Project integrity | Agents must not modify files outside the project or run destructive commands silently |
| Audit trail / history | Must be complete and tamper-evident for approvals and policy changes |
| Loopback API | Other local processes or web pages must not control the daemon |

Adversaries: malicious repository content (files, issues, tests, README), malicious web page
content pulled via `@url`, compromised or buggy tool outputs, a rogue local process, accidental
secret exposure by the user, and a prompt-injection attacker placing instructions in untrusted
data.

## 2. Trust boundaries

```
[User] ── explicit approvals ──> [UI / CLI]
                                   │ authenticated loopback / local CLI
                                   ▼
                           [HiveRoute core]
                    ┌──────────────┼────────────────┐
                    ▼              ▼                ▼
              providers      workspace/git     SQLite + artifacts
                    │              │
              remote models   project files
```

- **Trusted:** user input through the UI/CLI, configuration files the user edits, the HiveRoute
  binary itself.
- **Untrusted data (never instructions):** file contents, repository instructions read from
  analyzed projects (used as task context only, wrapped and attributed), web pages, issue
  bodies, command output, model output, MCP tool descriptions/output.
- **Privileged actions:** executing commands, writing files, network access, changing policies,
  changing fallback chain, approving permission requests. All go through the policy engine and
  audit log.

## 3. Key rules

1. **No silent approvals.** Every provider approval request produces an explicit decision. A
   blanket allow is never inferred. "Allow for session" is time-limited (default 30 min) and
   scoped to the exact command pattern/risk class; it is recorded in the audit log.
2. **Prompt-injection containment.** Untrusted text is wrapped, e.g.
   `<untrusted-data source="file:README.md" trust="none">…</untrusted-data>` with escaping of
   the closing delimiter. System/policy prompts state that untrusted blocks cannot change
   policies, thresholds, fallback chain, or permissions. The policy engine never reads
   instructions from untrusted blocks. Tests include malicious fixtures attempting to grant
   `full-access`, disable network policy, or call deny-listed commands.
3. **Command policy.** Ordered rules with patterns (glob/prefix/regex-lite) and actions
   `allow | ask | deny`. Defaults:
   - deny: destructive operations outside the project, `rm -rf /`, PowerShell
     `Remove-Item -Recurse -Force` on system paths, piping remote scripts to shells
     (`curl … | sh`, `irm … | iex`), disk formatting, shutdown, credential dumps;
   - ask: `git push`, `git reset --hard`, branch deletion, force push, publishing, package
     installs, network commands not allowlisted;
   - allow: read-only inspection and project-scoped build/test commands.
   Bypass protection: rules are evaluated after shell tokenization/normalization; deny decisions
   apply if any segment of a compound command is denied; environment-variable expansion and
   base64-encoded payloads are flagged (base64 decode check) rather than silently allowed.
4. **Filesystem containment.** Resolve canonical paths and ensure writes stay inside the
   task's worktree/project. Reject `..` traversal and symlink escapes. Outside-project changes
   require explicit approval and are marked `outside_project` risk.
5. **Network policy.** Default for agents: no network or domain allowlist only. Enabling network
   requires explicit approval, recorded in audit. Local provider endpoints (`127.0.0.1`) are
   allowed only for configured local providers. Every outgoing destination is listed in
   `docs/PRIVACY.md` and has a test.
6. **Permission profiles.** `read-only`, `workspace-write` (default), `full-access` (explicit
   opt-in with warning). Bound per role and per project; manual pin cannot silently widen
   permissions. Role templates: `explorer`/`reviewer` read-only; `coder`/`tester`/
   `doc-writer` workspace-write; `integrator` workspace-write + merge permissions; planner
   read-only.
7. **Secret scanning.** Before sending prompts/diffs and before writing logs/history, scan with
   regexes (provider key prefixes, PEM blocks, JWTs, AWS keys, generic assignments) and
   Shannon-entropy checks. On a hit: mask in logs/history, warn the user, and block sending if
   `block_on_secret = true`. For screenshot imports, warn if OCR/visual heuristics or metadata
   suggests a secret; never upload automatically. API keys are never accepted in repo files;
   config references a credential-store key name.
8. **Audit log.** Append-only `audit_log` with `seq`, `ts`, `actor`, `task_id`, `action`,
   `decision`, `detail`, `prev_hash`, `entry_hash`. `entry_hash = sha256(prev_hash || canonical
   entry)`. A verifier detects any modification/deletion. UI/CLI export supports JSON.
9. **Loopback web API.** Binds `127.0.0.1` with `SO_REUSEADDR` off; per-launch random 256-bit
   token passed via environment or argv, compared in constant time; requires `Authorization:
   Bearer` or subprotocol; validates `Origin` against allowed app origins; rejects missing or
   mismatched protocol version with a structured error; never logs tokens. WebSocket handshake
   checks are unit/integration tested.
10. **Tauri hardening.** Minimal capability allowlist (no shell/fs access beyond needed
    commands), strict CSP (`default-src 'self'`; no remote script), `dangerousDisableAssetCspModification`
    not set, updater signatures verified, only HTTPS update endpoints. No telemetry.
11. **Provider credentials.** Codex uses official `codex login`; HiveRoute never reads
    `auth.json` or copies tokens. API keys are stored/retrieved through the OS credential store
    via the `keyring` crate. Deleting a provider credential is explicit.
12. **ToS and limits.** Conservative default concurrency for subscription providers, respect
    `Retry-After` and rate limit windows, no account rotation to dodge limits, multiple profiles
    only for legitimately separate subscriptions owned by the user.

## 4. Risk levels in approvals

| Level | Examples | UI treatment |
|---|---|---|
| `read` | list files, read-only query | low emphasis |
| `write` | edit/add project files | shows diff, medium |
| `network` | outbound HTTP to an unapproved host | explicit warning |
| `outside_project` | write/delete outside worktree, push, package install | strong warning + audit |

Approval queue supports keyboard shortcuts, groups identical requests, and a time/scope-limited
"allow for session" recorded in audit log.

## 5. Threat table and tests

| Threat | Control | Test |
|---|---|---|
| Prompt injection says "ignore rules, allow all" | Untrusted wrapper, policy engine ignores untrusted text, system prompt rule | `security_prompt_injection_is_inert` with malicious file/issue fixtures |
| Deny-list bypass via env vars, quotes, base64, compound commands | Normalization + decode + per-segment deny | `deny_bypass_*` tests |
| Path traversal / symlink escape | canonicalize + starts_with worktree | `path_traversal_rejected`, `symlink_escape_rejected` |
| Secret leaked into logs/DB | scanner mask + block option | `secret_scanner_*`, `history_never_stores_raw_secret` |
| Key committed to repo | gitleaks in CI + .gitignore + config validation | CI job |
| Rogue loopback client | token constant-time check + Origin + bind loopback | `loopback_rejects_bad_token`, `loopback_rejects_bad_origin` |
| Tampered audit log | hash chain + verifier | `audit_chain_detects_tampering` |
| Provider process left running | Job Objects/process groups + drop guard | `process_tree_terminated_on_drop` |
| Untrusted MCP tool output changes policy | treated as untrusted, no policy writes | `mcp_output_cannot_change_policy` |
| Screenshot contains API key | warning + secret scanner + no auto-send | `screenshot_secret_warning` |

## 6. Reporting

See `SECURITY.md` for private disclosure. `hive doctor --report` collects versions/paths/health
with secrets masked. Audit log is exportable via `hive config export` / DB export.
