# Third-party notices

HiveRoute is MIT-licensed (see `LICENSE`). This file records third-party projects that
influenced the design or whose code is reused. No names, logos or assets of these projects are
used as HiveRoute branding.

## T3 Code

- Project: T3 Code — <https://github.com/pingdotgg/t3code>
- Licence: MIT
- Usage: **Design/feature research only** (see `docs/T3_FEATURE_MAP.md`). No source code,
  names or assets copied in v0.1.0. If code fragments are later adapted, the source file, commit
  and MIT notice will be recorded here and in `docs/DECISIONS.md`.

## codex-router

- Project: codex-router (MIT)
- Licence: MIT
- Usage: **Policy research only.** HiveRoute's router is an original implementation of the
  ideas described in its public documentation; no code copied. See `docs/ROUTER_POLICY.md`.

## OpenAI Codex CLI / App Server

- Protocol schemas generated from the installed `codex-cli 0.174.0` via
  `codex app-server generate-ts` / `generate-json-schema` are stored as fixtures for
  compatibility testing. Protocol documentation: <https://developers.openai.com/codex/app-server>.
- Codex is a trademark of OpenAI. HiveRoute is not affiliated with or endorsed by OpenAI.

## Other dependencies

Cargo and npm dependencies retain their own licences. CI runs licence checks (`cargo-deny` and
`license-checker`) and generates an SBOM. A complete dependency inventory is produced by CI and
attached to releases.
