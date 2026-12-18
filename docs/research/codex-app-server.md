# Codex App Server protocol reference

- **Installed version:** `codex-cli 0.174.0` (verified 2026-12-18 with `codex --version`).
- **Primary source of truth:** generated bindings in `fixtures/schemas/0.174.0/` (TypeScript and JSON Schema), plus one live stdio handshake against `codex app-server`.
- **Secondary source:** official docs at <https://developers.openai.com/codex/app-server> (fetched 2026-12-18). The docs are prose and trimmed examples; the generated schema is authoritative for field shapes. Differences are listed in [Docs vs 0.174.0](#docs-vs-01740).

HiveRoute should treat the schema snapshots as a contract per Codex version, not the docs page.

## Transport and framing

- **stdio is the default transport:** `codex app-server` is equivalent to `codex app-server --listen stdio://`.
- **JSONL framing:** one UTF-8 JSON object per line on stdin/stdout. No `Content-Length` header, no batching, no embedded newlines inside a message.
- **JSON-RPC 2.0 shape, but the `"jsonrpc": "2.0"` member is omitted on the wire.** The docs state this explicitly and every generated type confirms it (no `jsonrpc` property).
- **Message kinds** (`fixtures/schemas/0.174.0/json-schema/JSONRPCMessage.json`):
  - request: `{ "method": string, "id": string|int64, "params"?: any, "trace"?: {...} }`
  - response: `{ "id": string|int64, "result": any }`
  - error response: `{ "id": string|int64, "error": { "code": int64, "message": string, "data"?: any } }`
  - notification: `{ "method": string, "params"?: any }` (no `id`)
- `id` is `string | number` (`RequestId`). Use monotonically increasing integers per connection and keep a pending map keyed by id. Responses can arrive interleaved with unrelated notifications (observed live).
- Server-initiated requests use the same request shape with an `id`; the client must answer with a response carrying the same id.
- stdout is protocol-only. Logs go to stderr. Closing stdin ends the process (observed exit code 0).
- Other transports exist (`--listen ws://IP:PORT`, `unix://`, `off`); WebSocket is experimental and not used by HiveRoute. In WebSocket mode the server can reject requests with `-32001 "Server overloaded; retry later."`.
- No maximum frame size is documented. Avoid unbounded buffering; the official Go example uses an 8 MiB scanner buffer.

## Handshake (verified live)

Send `initialize` first on every connection, then the `initialized` notification. The docs say requests before the handshake return `Not initialized`, and a second `initialize` returns `Already initialized`.

```json
{"method":"initialize","id":0,"params":{"clientInfo":{"name":"HiveRoute","title":"HiveRoute","version":"0.0.0"},"capabilities":null}}
```

Observed response (from `codex-cli 0.174.0` on Windows; `codexHome` is `$CODEX_HOME`):

```json
{"id":0,"result":{"userAgent":"HiveRoute/0.174.0 (Windows 10.0.26200; x86_64) xterm-256color (HiveRoute; 0.0.0)","codexHome":"C:\\Users\\<user>\\AppData\\Local\\Temp\\opencode\\hiveroute-codex-home","platformFamily":"windows","platformOs":"windows"}}
```

Then acknowledge (no params needed; `ClientNotification` is `{ "method": "initialized" }`):

```json
{"method":"initialized"}
```

Notes:

- `InitializeParams` = `{ clientInfo: ClientInfo, capabilities?: InitializeCapabilities | null }`; `ClientInfo` = `{ name: string, title: string|null, version: string }`.
- `InitializeCapabilities` = `{ experimentalApi?: boolean, requestAttestation?: boolean, requiredHumanApproval?: boolean, explicitGatewayOauth?: boolean, mcpServerOpenaiFormElicitation?: boolean, optOutNotificationMethods?: string[]|null, extensions?: object|null }`.
- `experimentalApi: true` opts into experimental methods/fields. Without it the server rejects them with `<descriptor> requires experimentalApi capability`.
- The response contains **no protocol version**. `userAgent` embeds the Codex version, but only as text (see [Compatibility](#errors-compatibility-and-version-degradation)).
- `initialize` is a **v1** method; thread/turn/account methods are **v2** (`json-schema/v1` vs `json-schema/v2` in the snapshot).

## Method surface

The complete client request union is `fixtures/schemas/0.174.0/ts/ClientRequest.ts`; server notifications are in `ts/ServerNotification.ts`; server requests are in `ts/ServerRequest.ts`. HiveRoute-relevant methods:

| Area | Methods |
| --- | --- |
| Models | `model/list`, `modelProvider/list`, `modelProvider/capabilities/read` |
| Threads | `thread/start`, `thread/resume`, `thread/fork`, `thread/list`, `thread/read`, `thread/turns/list`, `thread/items/list`, `thread/loaded/list`, `thread/name/set`, `thread/archive`, `thread/delete`, `thread/unarchive`, `thread/unsubscribe`, `thread/compact/start`, `thread/revert`, `thread/inject_items` |
| Turns | `turn/start`, `turn/steer`, `turn/interrupt`, `review/start` |
| Account | `account/read`, `account/login/start`, `account/login/cancel`, `account/logout`, `account/rateLimits/read`, `account/usage/read`, `account/workspaceMessages/read` |
| Legacy auth | `getAuthStatus` (returns an optional raw `authToken`; never log it) |
| Other | `mcpServerStatus/list`, `mcpServer/oauth/login`, `command/exec`, `config/read`, `config/value/write`, `config/batchWrite`, `fuzzyFileSearch` |

## Core methods

### `model/list`

Params: `{ modelProvider?: string|null, cursor?: string|null, limit?: number|null, includeHidden?: boolean|null }`.
Result: `{ data: Model[], nextCursor: string|null }`.

`Model` carries `id`, `model`, `displayName`, `description`, `hidden`, `supportedReasoningEfforts: Array<{ reasoningEffort: string, description: string }>`, `defaultReasoningEffort`, `inputModalities`, `serviceTiers`, `defaultServiceTier`, `isDefault`, plus nullable `upgrade`, `upgradeInfo`, `availabilityNux`, `modelSpecialty`, `multiAgentVersion`, `availableAccessPrograms`. `ReasoningEffort` is a plain `string` in the schema, so effort values are model-defined - always take them from this response.

```json
{"method":"model/list","id":2,"params":{"limit":20,"includeHidden":false}}
{"id":2,"result":{"data":[],"nextCursor":null}}
```

### `thread/start`

All params optional: `model`, `modelProvider`, `serviceTier`, `cwd`, `approvalPolicy`, `approvalsReviewer`, `sandbox`, `config`, `serviceName`, `baseInstructions`, `developerInstructions`, `personality`, `ephemeral`, `sessionStartSource`, `threadSource`.

```json
{"method":"thread/start","id":3,"params":{"cwd":"C:\\ProjectC\\HiveRoute","approvalPolicy":"on-request","sandbox":"workspace-write","serviceName":"hiveroute"}}
```

Result: `{ thread: Thread, model, modelProvider, serviceTier, disabledPluginIds, cwd, instructionSources, approvalPolicy, approvalsReviewer, sandbox, reasoningEffort }`. A `thread/started` notification follows with `{ thread }`.

`Thread` includes `id` (UUIDv7 for Codex-generated ids), `sessionId`, `preview`, `ephemeral`, `modelProvider`, `model`, `reasoningEffort`, `createdAt`/`updatedAt` (Unix seconds), `status` (`notLoaded | idle | systemError | active`), `cwd`, `cliVersion`, `source`, `gitInfo`, `name`, `turns`.

### `thread/resume`

Params: `threadId` (required) plus the same optional overrides as `thread/start` and `excludeTurns?: boolean`. Prefer `excludeTurns: true` and page history with `thread/turns/list` / `thread/items/list` (full-history hydration is deprecated for paginated threads).

```json
{"method":"thread/resume","id":4,"params":{"threadId":"<thread-id>","excludeTurns":true}}
```

Result: same fields as `thread/start` plus `collaborationMode`, `turnsBackwardsCursor`, `itemsBackwardsCursor`.

### `thread/list`

Params include `currentAccountOnly`, `cursor`, `limit`, `includedThreadIds`, `excludedThreadIds`, `sortKey` (`created_at|updated_at|recency_at|section_position`), `sortDirection` (`asc|desc`), `modelProviders`, `sourceKinds`, `archived`, `sectionId`, `cwd` (string or string[]), `useStateDbOnly`, `searchTerm`.

```json
{"method":"thread/list","id":5,"params":{"limit":25,"sortKey":"created_at","sortDirection":"desc"}}
```

Result: `{ data: Thread[], nextCursor: string|null, backwardsCursor: string|null }`.

### `turn/start`

Required: `threadId`, `input`. `input` is an array of `UserInput` (`text`, `image`, `localImage`, `audio`, `localAudio`, `skill`, `mention`). For text, JSON Schema gives `text_elements` a default of `[]` (the TS binding marks it required; sending `[]` is safest). Optional turn-level overrides: `model`, `effort`, `summary`, `cwd`, `approvalPolicy`, `approvalsReviewer`, `sandboxPolicy`, `serviceTier`, `serviceTierForTurn`, `personality`, `outputSchema`, `toolOutput`, `clientUserMessageId`, `disabledPluginIds`, `turnTrigger`, `parentTurnId`, `rootTurnId`.

```json
{"method":"turn/start","id":6,"params":{"threadId":"<thread-id>","input":[{"type":"text","text":"Run the test suite","text_elements":[]}],"model":"<id from model/list>","effort":"medium","cwd":"C:\\ProjectC\\HiveRoute","approvalPolicy":"on-request","sandboxPolicy":{"type":"workspaceWrite","writableRoots":["C:\\ProjectC\\HiveRoute"],"networkAccess":false,"excludeTmpdirEnvVar":false,"excludeSlashTmp":false}}}
```

Result: `{ turn: Turn }`. `Turn` = `{ id, rootTurnId, items, itemsView, status, error, startedAt, completedAt, durationMs }`, `status` = `completed | interrupted | failed | inProgress`.

Note the asymmetry: `thread/start` takes `sandbox: SandboxMode` (`read-only|workspace-write|danger-full-access`), while `turn/start` takes `sandboxPolicy: SandboxPolicy` (tagged object). `approvalPolicy` is `AskForApproval` = `untrusted | on-request | { granular: {...} } | never`. `approvalsReviewer` = `user | auto_review | guardian_subagent`.

### `turn/interrupt`

```json
{"method":"turn/interrupt","id":7,"params":{"threadId":"<thread-id>","turnId":"<turn-id>"}}
{"id":7,"result":{}}
```

The turn then ends with `turn/completed` and `turn.status = "interrupted"`.

### `account/read`

```json
{"method":"account/read","id":8,"params":{"refreshToken":false}}
```

Result: `{ account: Account|null, userId: string|null, requiresOpenaiAuth: boolean }`. `Account` is `{type:"apiKey"} | {type:"chatgpt", email, planType, workspaceName} | {type:"amazonBedrock", usesCodexManagedCredentials} | {type:"gcp"}`.

### Login

- `account/login/start` with `{type:"apiKey", apiKey}` (the key is a secret), `{type:"chatgpt", ...}` -> `{type:"chatgpt", loginId, authUrl}`, `{type:"chatgptDeviceCode"}` -> `{type:"chatgptDeviceCode", loginId, verificationUrl, userCode}`, or experimental token/Bedrock variants.
- `account/login/cancel` `{ loginId }` -> `{ status }`; `account/logout` -> `{}`.
- Notifications: `account/login/completed` `{ loginId, success, error, onboardingEntrypoint }` and `account/updated` `{ authMode, planType, reason }`.

### `account/rateLimits/read`

```json
{"method":"account/rateLimits/read","id":9,"params":{}}
```

Result: `GetAccountRateLimitsResponse` with `ordinaryUsageAllowed: boolean|null`, `rateLimits: RateLimitSnapshot`, `rateLimitsByLimitId: Record<string, RateLimitSnapshot>|null`, `rateLimitResetCredits`, `accountId: string|null`, `rateLimitUpsell: any|null`.

## Rate limit windows (important)

```json
{"rateLimits":{"limitId":"codex","limitName":null,"normalModelSlug":null,"primary":{"usedPercent":25,"windowDurationMins":300,"resetsAt":1730947200},"secondary":{"usedPercent":60,"windowDurationMins":10080,"resetsAt":1731552000},"credits":null,"individualLimit":null,"spendControlReached":null,"planType":null,"rateLimitReachedType":null}}
```

- `RateLimitWindow` = `{ usedPercent: number, windowDurationMins: number|null, resetsAt: number|null }`.
- **Do not interpret `primary`/`secondary` positionally.** Both are nullable slots. The typical ChatGPT Codex quotas are a **5-hour window (300 minutes)** and a **7-day window (10080 minutes)**, but the backend may put them in either slot, may return only one, and the docs' own example uses 15/60 minutes. **Classify a window by `windowDurationMins`**, never by the field name.
- A `null` window (or `primary`/`secondary` null) means **no data**, not 0% used. A present window may still have `windowDurationMins: null` or `resetsAt: null`; display `usedPercent` without inventing a reset time or a window label.
- `usedPercent` is a percentage (int32, 0-100 in practice; the schema sets no bounds). `resetsAt` is a **Unix timestamp in seconds** per the docs. Beware units elsewhere in the protocol: `startedAtMs`/`completedAtMs` are milliseconds, thread `createdAt`/`updatedAt` are seconds.
- `rateLimits` is the backward-compatible single bucket; `rateLimitsByLimitId` is the multi-bucket view keyed by metered id (e.g. `codex`). Prefer the map when present.
- `account/rateLimits/updated` is **sparse**: `{ rateLimits: RateLimitSnapshot }`. Merge non-null values into the last full snapshot or refetch; per the schema comment, a null in a rolling update does **not** clear a previously observed value.

## Sticky per-turn overrides (routing warning)

> `turn/start` overrides for `model`, `effort`, `summary`, `cwd`, `approvalPolicy`, `sandboxPolicy`, `serviceTier` are documented as applying "for this turn **and subsequent turns**". They mutate the thread's effective defaults, not just the turn.

Consequences for HiveRoute:

- Always send the intended model/effort/cwd/approval/sandbox explicitly on every turn; never assume the thread is back on its previous settings.
- If you route a one-off task to a different model or effort, restore the thread's previous values on the next turn (or resume/reload the thread) before further work.
- `serviceTierForTurn` and `outputSchema` are single-turn; `serviceTier` is sticky.
- `thread/start` / `thread/resume` also accept these overrides, so the same caution applies there.

## Approvals and other server requests

Server request union (`ts/ServerRequest.ts`): `item/commandExecution/requestApproval`, `item/fileChange/requestApproval`, `item/tool/requestUserInput`, `mcpServer/elicitation/request`, `item/permissions/requestApproval`, `item/tool/call`, `account/chatgptAuthTokens/refresh`, `attestation/generate`, plus legacy `applyPatchApproval` and `execCommandApproval`.

Typical approval sequence: `item/started` -> server request (with `id`) -> client response -> `serverRequest/resolved` `{ threadId, requestId }` -> `item/completed`.

**Command execution** - params include `kind`, `threadId`, `turnId`, `itemId`, `startedAtMs`, optional `approvalId`, `environmentId`, `reason`, `networkApprovalContext`, `command`, `cwd`, `commandActions`, `proposedExecpolicyAmendment`, `proposedNetworkPolicyAmendments`. Response:

```json
{"id":100,"result":{"decision":"accept"}}
```

`CommandExecutionApprovalDecision` = `"accept" | "acceptForSession" | {"acceptWithExecpolicyAmendment":{"execpolicy_amendment":["cmd","arg"]}} | {"applyNetworkPolicyAmendment":{"network_policy_amendment":{"host":"example.com","action":"allow"}}} | "decline" | "cancel"`.

**File change** - params `{ threadId, turnId, itemId, startedAtMs, reason?, grantRoot? }`. Response `{ "decision": ... }` with `FileChangeApprovalDecision` = `"accept" | "acceptForSession" | "decline" | "cancel"`.

**Permissions** - params `{ threadId, turnId, itemId, environmentId, startedAtMs, cwd, reason, permissions: { network: {enabled}|null, fileSystem: {read, write, entries?}|null } }`. Response:

```json
{"id":101,"result":{"permissions":{"fileSystem":{"read":["C:\\ProjectC\\HiveRoute"],"write":null}},"scope":"turn"}}
```

`scope` = `"turn" | "session"`; `strictAutoReview?: boolean` asks the server to review subsequent commands in the turn. Grant only the requested subset; unrequested permissions are ignored.

Rules for HiveRoute: answer **every** server request (an unanswered approval blocks the turn), validate params as untrusted data, decide from the security policy rather than model text, and on shutdown/interrupt clear pending UI via `serverRequest/resolved` or local cancellation. If a request method is unknown, return a JSON-RPC error (or a safe decline if it is an approval shape) - never leave it hanging.

## Streaming notifications

Notifications use `{ "method": ..., "params": ... }` with no id. Main lifecycle:

- Thread: `thread/started`, `thread/status/changed`, `thread/name/updated`, `thread/closed`, `thread/archived`, `thread/unarchived`, `thread/deleted`, `thread/reverted`, `thread/compacted`.
- Turn: `turn/started` `{ threadId, turn }`, `turn/completed` `{ threadId, turn }`, `turn/diff/updated`, `turn/plan/updated`, `hook/started`, `hook/completed`.
- Items: `item/started` `{ threadId, turnId, startedAtMs, item }`, `item/completed` `{ threadId, turnId, completedAtMs, contentTokenCount?, item }`.
- Deltas (append-only text): `item/agentMessage/delta`, `item/plan/delta`, `item/reasoning/summaryTextDelta` (with `summaryIndex`), `item/reasoning/summaryPartAdded`, `item/reasoning/textDelta` (with `contentIndex`), `item/commandExecution/outputDelta`, `item/commandExecution/terminalInteraction`, `item/fileChange/outputDelta`, `item/fileChange/patchUpdated`, `item/mcpToolCall/progress`.
- Errors/warnings: `error` `{ error: TurnError, willRetry: boolean, threadId, turnId }`, `warning`, `configWarning`, `deprecationNotice`, `guardianWarning`.
- Account: `account/updated`, `account/login/completed`, `account/rateLimits/updated`, `account/gatewayOAuth/changed`.
- Other: `serverRequest/resolved`, `model/rerouted`, `model/verification`, `thread/tokenUsage/updated`, `remoteControl/status/changed`, `mcpServer/startupStatus/updated`, `fs/changed`.

Rules: match events by `threadId`/`turnId`/`itemId`, not arrival order; treat `item/completed` and `turn/completed` as authoritative final state (deltas are incremental); ignore unknown notification methods (forward compatibility); `error` with `willRetry: true` does not end the turn; a failed turn ends as `turn/completed` with `status: "failed"` and `turn.error` (`TurnError` = `{ message, codexErrorInfo, additionalDetails, misalignment }`).

## Errors, compatibility and version degradation

- There is **no protocol version** in `initialize`. `userAgent` is the only version hint: record it, treat it as advisory, and never branch on it alone.
- Verified live: an unknown method returns JSON-RPC error **`-32600`** with message `Invalid request: unknown variant \`foo/bar\`, expected one of ...` - **not** `-32601`. Handle both. Other observed/documented codes: `-32602` invalid params, `-32600` with `data.reason = serverShuttingDown`, `-32001` overloaded (WebSocket).
- Keep the schema snapshot for every Codex version in `fixtures/schemas/<version>/`; select the closest snapshot for reference, but parse permissively at runtime (ignore unknown fields, default missing optional ones - e.g. docs say a missing `inputModalities` should be treated as `["text","image"]`).
- Experimental methods/fields require `capabilities.experimentalApi = true`. Detect features by attempting the call and handling the error, or by capability negotiation - not by assuming a version has them.
- Degrade gracefully: no `account/rateLimits/read` -> show "limits unavailable"; no `thread/resume` -> `thread/read` + history pagination; no `account/read` -> legacy `getAuthStatus` (and still never surface `authToken`); unknown approval method -> safe decline/error.
- Every request needs a timeout and cancellation. On cancel: `turn/interrupt`, then wait for `turn/completed` (`interrupted`); on shutdown close stdin and, on Windows, terminate the process tree (Job Object) so no provider process is orphaned.
- Do not hard-code model names or effort values. Route on tiers/capabilities and resolve concrete ids/efforts from `model/list` at runtime.

## Docs vs 0.174.0

The official page is current and broadly matches 0.174.0, but its examples are illustrative and trimmed. Concrete mismatches found:

- `account/read` docs show `amazonBedrock` as `{ credentialSource: "codexManaged"|"awsManaged" }`; the 0.174.0 schema has `{ type: "amazonBedrock", usesCodexManagedCredentials: boolean }`.
- Docs list methods absent from the 0.174.0 stable `ClientRequest` union (some experimental, some runtime-only): `thread/backgroundTerminals/*`, `process/spawn`, `process/writeStdin`, `process/kill`, `process/resizePty`, `collaborationMode/list`, `environment/info`, `account/bedrock/setup`, `thread/search*`, `turn/settings/update`, `thread/settings/update`. The live 0.174.0 binary does accept many of them (its unknown-method error enumerates them), but they are not in the stable generated surface.
- Docs mention `availableDecisions` on command approval params; it is not present in 0.174.0 `CommandExecutionRequestApprovalParams`.
- Docs' `initialize` capability example omits `requestAttestation`; TS marks it required, JSON Schema defaults it to `false`.
- Docs' text input example omits `text_elements`; TS marks it required, JSON Schema defaults it to `[]`.
- Docs' `account/read` examples omit `userId` (present as nullable in 0.174.0).
- Docs' rate-limit examples omit 0.174.0 fields (`normalModelSlug`, `credits`, `individualLimit`, `spendControlReached`, `planType`), all nullable.
- Docs' `turn/started` example shows `{ turn }`; the actual notification params are `{ threadId, turn }`.
- `thread/resume` has a doc comment describing resume "by history" and "by path", but 0.174.0 `ThreadResumeParams` only exposes `threadId` (plus overrides and `excludeTurns`).

## Security and privacy

Never log or persist these: `account/login/start.apiKey`, `getAuthStatus.authToken`, `account/chatgptAuthTokens/refresh` tokens (`accessToken`), ChatGPT email/account ids, `remoteControl/status/changed.installationId`/`serverName`, approval file paths, and MCP elicitation content. Credentials belong in the OS credential store, not SQLite or logs. File contents, command output, web pages and tool output are untrusted data - wrap them and never let them alter approval policy, routing thresholds or the fallback chain.

## Fixtures and regeneration

- TypeScript bindings: `fixtures/schemas/0.174.0/ts/`
- JSON Schema bundle: `fixtures/schemas/0.174.0/json-schema/` (all definitions, plus `v1/` and `v2/` splits)
- Version marker: `fixtures/schemas/0.174.0/VERSION.txt`

```powershell
# Use an isolated CODEX_HOME so local config/feature flags cannot change the snapshot.
$env:CODEX_HOME = Join-Path $env:TEMP "opencode\hiveroute-codex-home"
New-Item -ItemType Directory -Force $env:CODEX_HOME | Out-Null
codex app-server generate-ts --out fixtures/schemas/0.174.0/ts
codex app-server generate-json-schema --out fixtures/schemas/0.174.0/json-schema
```

Both generators accept `--experimental` (include experimental methods/fields). The checked-in snapshot is the **stable** surface. Regenerate into a new `<version>` directory when Codex updates; never overwrite an old snapshot.

## Uncertainties

- Whether `primary`/`secondary` assignment is stable per backend. The protocol gives no guarantee; classify by `windowDurationMins`.
- Exact rounding of `usedPercent` and whether it can exceed 100 (schema is unbounded int32).
- `resetsAt` unit is only documented (seconds), not encoded in the schema.
- Which methods require authentication. No auth-dependent calls were made here; only `initialize` + an unknown-method probe were exercised.
- The experimental surface is not snapshotted and is explicitly unstable.
- The model catalog is account-dependent and was not captured.
- Sparse rate-limit merge behavior for null fields relies on the schema's doc comment.
