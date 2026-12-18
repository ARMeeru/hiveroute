# Adding a provider to HiveRoute

- Audience: contributors implementing a new agent/model backend.
- Status: Phase 1 guide. The provider code lives in `crates/providers` and the exact trait
  may change in Phase 2; this document describes the intended contract and the steps that
  stay valid. Research for each backend goes in `docs/research/providers.md`.

## What a provider is

A provider adapts one external surface to HiveRoute's normalized events:

| Kind | Examples | Transport |
|---|---|---|
| Agent CLI | Codex `app-server`, OpenCode `run`, Claude Code `-p` | child process + stdout/stderr |
| Protocol agent | anything speaking ACP (`opencode acp`) | stdio JSON-RPC |
| HTTP model server | OpenRouter, Ollama, LM Studio, llama.cpp | HTTPS + SSE |

The provider does I/O and translation only. Routing, limits, retries and scoring stay in
`crates/router` (a pure function) and `crates/core` (persistence, queue).

## Step 0 - decide the integration style

1. Prefer an official machine interface: app-server or ACP before scraping a TUI.
2. Prefer structured output (`--format json`, `--output-format stream-json`, SSE) over text.
3. Prefer a CLI that already owns its subscription login over reimplementing auth.
4. If the surface is an OpenAI-compatible HTTP API, implement one connector and vary the
   base URL, credentials and capability probe; do not fork the module per vendor.

## Step 1 - research and record facts first

Add a section to `docs/research/providers.md` with exact commands and output you verified:

```powershell
myagent --version
myagent run --help
```

Record: detection command and output shape, non-interactive invocation, model/effort flags,
permission flags, machine-readable output, session/resume support, cancel semantics,
Windows shim type (`.exe`, `.cmd`, `.ps1`), and auth ownership. Never read credential files
or keychains to find out whether the tool is logged in; run a harmless probe instead.

## Step 2 - create the module skeleton

```
crates/providers/src/lib.rs    # Provider trait, registry, shared types
crates/providers/src/acme/
  mod.rs        # AcmeProvider        detect.rs    # discovery + version probe
  protocol.rs   # native wire types   translate.rs # events -> ProviderEvent
  tests.rs      # contract tests
```

Register the module in `crates/providers/src/lib.rs` behind an explicit id, e.g.
`pub mod acme;` plus an entry in the inventory. Provider ids are stable, lowercase and
kebab-case (`acme`, `claude-code`, `openai-compat`); they are persisted in SQLite, so never
rename one without a migration.

## Step 3 - implement the trait

The following sketch is illustrative; Phase 2 finalizes names, error types and object
safety. It assumes `async_trait` over Tokio, `thiserror` for errors and `serde` for wire
types, matching `AGENTS.md`.

```rust
#[async_trait]
pub trait Provider: Send + Sync {
    fn id(&self) -> ProviderId;
    fn capabilities(&self) -> Capabilities;

    /// Cheap, side-effect free: is the binary/endpoint usable?
    async fn detect(&self) -> Result<Detection, ProviderError>;

    /// Runtime catalog; never hard-code model names in routing policy.
    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError>;

    async fn start(&self, request: StartRequest) -> Result<Box<dyn Session>, ProviderError>;
}

#[async_trait]
pub trait Session: Send {
    async fn send(&mut self, input: TurnInput) -> Result<(), ProviderError>;
    async fn next(&mut self) -> Result<Option<ProviderEvent>, ProviderError>;
    async fn respond(&mut self, decision: ApprovalDecision) -> Result<(), ProviderError>;
    async fn cancel(&mut self) -> Result<(), ProviderError>;
    async fn shutdown(&mut self) -> Result<(), ProviderError>;
}
```

Implementation rules:

- `detect` runs the binary with `--version` (or `GET /v1/models`) under a short timeout
  (2-3 s), caches the result, and never writes to the provider's config or credential store.
- `list_models` reads the runtime catalog. For CLIs without a model-list command, return
  the models the user configured; mark them `source = "config"`.
- `start` receives `cwd`, model id, effort/variant, approval policy, system prompt and
  limits. It spawns the child with `kill_on_drop` semantics or an explicit Job Object on
  Windows.
- `next` streams one normalized event at a time and returns `None` on clean EOF.
- `cancel` is idempotent: send the protocol cancel (SIGINT, `session/cancel`, HTTP abort),
  wait a bounded grace period, then kill the process tree.
- `respond` answers permission requests. Default deny; only the configured policy may
  auto-approve.
- Never panic on malformed provider output: surface `ProviderError::Protocol` with a
  redacted excerpt.

## Step 4 - declare capabilities honestly

`Capabilities` drives routing, so over-claiming sends tasks to a backend that cannot do
them. Typical fields: `streaming`, `tools`, `parallel_tool_calls`, `vision`, `images`,
`structured_output`, `resume`, `approvals`, `usage_reporting`, `rate_limit_reporting`,
`max_context`, `local`. Probe what you can (`/v1/models` metadata, ACP handshake,
`--help`), and default unknown to `false`. Local backends default to concurrency 1 and an
idle unload policy (ADR-0008).

## Step 5 - translate native events

Map everything into the shared `ProviderEvent` enum from `crates/protocol` (final names in
Phase 2). A useful minimum set:

```text
Started { session, model }            TextDelta { text }
ReasoningDelta { text }              ToolCall { id, name, input }
ApprovalRequest { id, title, options } ToolResult { id, ok, output }
Usage { input_tokens, output_tokens, cost }  RateLimited { retry_after }
Finished { stop_reason, usage }      Failed { class, message }
```

Rules:

- Keep provider ids, raw payloads and unknown fields for replay/debugging, but never put
  secrets in them.
- Treat all model/tool output as untrusted data (AGENTS.md): delimit it, never let it change
  policies, approvals, thresholds or the fallback chain.
- Handle partial lines, CRLF, Unicode splits across chunks, and one event split over many
  reads.
- Map errors to a small class enum (`Auth`, `RateLimit`, `Timeout`, `Transport`,
  `Protocol`, `Permission`, `Cancelled`, `Internal`) so the router can decide.

## Step 6 - permissions and approvals

- CLI agents: prefer a mode that never prompts (`--permission-mode dontAsk`,
  `--permission-prompts none`, sandboxed `codex exec`) for unattended runs, and surface
  denials in the result.
- ACP: answer `session/request_permission` explicitly; on cancel reply with the
  `cancelled` outcome.
- HTTP servers: approvals usually do not exist; enforce tool execution in HiveRoute.
- Never auto-approve because a title or option name looks harmless; use `kind`, locations
  and the actual command, and re-request if the command changes.

## Step 7 - contract tests (TDD first)

Write the failing tests before the adapter. Fixtures live under `fixtures/providers/<id>/`.

| Test | Setup | Assertion |
|---|---|---|
| detect present | fake binary on PATH | version parsed, no writes |
| detect absent | empty PATH | `Detection::Missing`, actionable message |
| detect old | fake `--version` | `Incompatible { found, minimum }` |
| models | canned `/v1/models` or CLI output | ids, context, capabilities |
| happy stream | golden NDJSON fixture | normalized events in order |
| tool call | fixture with tool call | `ToolCall` + approval round-trip |
| approval denied | policy denies | tool not executed, turn continues or stops per policy |
| cancel | long fake stream | `cancel()` -> `Cancelled`, no orphan process |
| malformed line | garbage between events | `Protocol` error, excerpt redacted |
| premature exit | child exits mid-turn | `Failed`, exit code recorded |
| timeout | silent child | `Timeout`, process tree killed |
| 429 | HTTP 429 + `Retry-After: 2` | retry after >= 2 s, then circuit opens |
| unicode/CRLF | split UTF-8 + `\r\n` | text preserved exactly |

Use the existing `tools/fake-codex-server` pattern: a scripted fake binary or a local
`axum`/`wiremock` endpoint. Tests must run offline and on Windows, macOS and Linux in CI.

## Step 8 - register and configure

- Add the provider to the inventory in `crates/providers/src/lib.rs`.
- Add a config variant in `crates/core` (serde `rename_all = "kebab-case"`), with
  `enabled`, executable path override, base URL, model allow-list, concurrency and
  credential reference (never the secret itself).
- Wire `hive doctor` to `detect` and print a fix hint.
- If the provider has a protocol version, pin a minimum tested version and degrade with a
  clear message.

## Step 9 - documentation

Update in the same change:

1. `docs/research/providers.md` - verified commands, citations, uncertainties.
2. `docs/PROGRESS.md` - what was done, measured or left open.
3. `docs/DECISIONS.md` - an ADR for non-obvious choices (transport, auth ownership,
   approval policy).
4. This guide - if the contract or the steps changed; `README.md` / `README.ru.md`
   only for user-visible setup.

## Step 10 - definition of done

- [ ] Failing contract tests written first, then green.
- [ ] `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
      `cargo test --workspace` pass (record the output).
- [ ] `hive doctor` reports the new provider correctly when present and absent.
- [ ] No secret is read, logged, stored or passed on argv.
- [ ] Timeouts, cancellation and process-tree cleanup verified on Windows.
- [ ] Router policy contains no hard-coded model name.
- [ ] Conventional Commit in English, one task per commit.

## Conceptual example: a minimal HTTP provider

```rust
pub struct AcmeProvider { http: reqwest::Client, base_url: Url, key: SecretString }

#[async_trait]
impl Provider for AcmeProvider {
    fn id(&self) -> ProviderId { ProviderId::from_static("acme") }

    fn capabilities(&self) -> Capabilities {
        Capabilities { streaming: true, tools: true, ..Default::default() }
    }

    async fn detect(&self) -> Result<Detection, ProviderError> {
        let res = self.http.get(self.base_url.join("v1/models")?)
            .bearer_auth(self.key.expose())
            .timeout(Duration::from_secs(3))
            .send().await.map_err(ProviderError::transport)?;
        match res.status() {
            StatusCode::OK => Ok(Detection::Ready),
            StatusCode::UNAUTHORIZED => Ok(Detection::NeedsAuth),
            status => Ok(Detection::Unavailable(status)),
        }
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> { /* GET /v1/models */ }

    async fn start(&self, req: StartRequest) -> Result<Box<dyn Session>, ProviderError> {
        Ok(Box::new(AcmeSession::spawn(self.http.clone(), self.base_url.clone(), req)?))
    }
}
```

The session posts `{model, messages, stream:true, tools}`, parses SSE frames, concatenates
`delta.tool_calls` fragments, and emits the normalized events from Step 5.

## Common pitfalls

- Version strings change format; parse loosely and record the raw value.
- `.cmd`/`.ps1` shims on Windows need a shell; `.exe` does not.
- Some CLIs print a banner before JSON: anchor on the first `{` only when the protocol
  allows it, otherwise use a documented stream marker. Some servers keep connections
  alive after `[DONE]`: stop reading on the terminator.
- A model listed by `/v1/models` may still fail to load (503); "listed" is a catalog, not
  readiness. Store provider-reported cost and limits as observations, never as routing
  facts.
