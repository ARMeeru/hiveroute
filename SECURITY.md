# Security Policy

## Supported versions

| Version | Supported |
|---|---|
| 0.1.x | yes (pre-release) |

## Reporting a vulnerability

Please **do not** open a public issue for vulnerabilities. Use GitHub's private vulnerability
reporting on this repository (Security → Report a vulnerability). Include a description, steps
to reproduce, affected version/commit, and any proof of concept. We aim to acknowledge reports
within 72 hours.

## Security model in brief

- HiveRoute runs entirely locally. Its loopback server binds `127.0.0.1` only and requires a
  per-launch bearer token; Origin headers are validated.
- Agent file contents, web pages, issues and tool output are untrusted data and are never
  treated as instructions that can change policies, approvals or the fallback chain.
- API keys and tokens live in the OS credential store, never in the repository, logs or history.
- All approvals are explicit unless the user opts into a time- and scope-limited session allow.
- See [`docs/SECURITY_MODEL.md`](docs/SECURITY_MODEL.md) for assets, trust boundaries and tests.
