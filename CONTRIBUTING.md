# Contributing to HiveRoute

Thanks for helping! Please read `AGENTS.md` first; it is the engineering contract.

1. Open or pick an issue, comment that you are taking it.
2. Fork, branch from `main` (e.g. `feat/router-hysteresis`).
3. **TDD**: add a failing test, implement, make it pass.
4. Run locally:
   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
5. Use Conventional Commits in English (`feat(router): ...`).
6. Update docs (`PROGRESS.md` in this repo is maintainer-managed; external PRs may skip it).
7. Open a PR using the template and describe what is tested vs not tested.

Never commit secrets, local databases, `.env` files or user credentials. Report security issues
privately per `SECURITY.md`.
