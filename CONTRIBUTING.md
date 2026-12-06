# Contributing to Sténo

Thanks for helping. Sténo is a public repository and a privacy-sensitive tool, so a few rules
are strict. The full project rules, also for coding agents, are in [`AGENTS.md`](AGENTS.md).

Everyone taking part in the project follows the [code of conduct](CODE_OF_CONDUCT.md).

## Before you start

- For anything larger than a small fix, **open an issue first** to agree on the approach.
- Read [`docs/contracts.md`](docs/contracts.md) if you touch an interface: database schema,
  sidecar protocol, agent adapters, settings or the app API.

## Non-negotiable rules

1. **Made-up data only.** No real company, customer, colleague, project or internal tool names,
   no personal paths, no keys or tokens: not in code, tests, fixtures, screenshots or examples.
2. **Sténo never publishes anything.** The agent only reads. Do not weaken the read-only policy
   (`crates/steno-core/src/policy/`, `agent/policy.toml`) unless an issue explicitly asks for
   it, with tests.
3. **Audio never leaves the computer.** No telemetry, no Sténo server.
4. **Listening never starts or stops on its own.**

## Conventions

- **English** for everything technical: code comments, test names, logs, commits, pull
  requests, docs. Some older French text is being migrated area by area; do not translate it as
  a side effect of an unrelated change.
- **Bilingual UI, French first**: `t('Texte en français')` with the English translation in
  `app/ui/src/lib/i18n/en/`, and `tr(fr, en)` in the core. Every user-facing string needs both.
- **API commands** live in four places that must stay in sync (contract, `api.rs`, Tauri
  commands, UI): see `.claude/skills/api-command/SKILL.md`.
- **Database changes** go through a new numbered migration; never edit a merged one.
- **Docs in the same pull request** as the change (README, `docs/contracts.md`).
- **Sidecar protocol** changes land in both sidecars (Swift and Linux) and in
  `docs/contracts.md` §2.

## Tests

```bash
make test                          # everything that runs on your platform
cargo test --workspace             # Rust (needs `make sidecar-placeholder` and the UI built)
cd app/ui && npm run check && npm run test:unit
cd app/ui && npm run test:e2e      # Playwright (first time: npx playwright install chromium)
cd audio/StenoAudio && swift test  # macOS sidecar, macOS only
```

Run at least the tests for the area you touched. Never disable a test to get green CI.

## Rust version

CI and the release packages build with one exact Rust version (the `toolchain:` inputs in
`.github/workflows/ci.yml` and `release.yml`), not with whatever "stable" is that day: each Rust
release adds warn-by-default lints, and warnings are errors in CI. The MSRV job checks the oldest
Rust that `rust-version` in `Cargo.toml` accepts (1.94). A unit test
(`ci_and_releases_build_with_one_pinned_rust`) fails if the jobs disagree.

Any Rust from 1.94 on builds Sténo locally. To reproduce CI's lints exactly:
`rustup toolchain install <version> --component clippy,rustfmt`, then
`cargo +<version> clippy --workspace --all-targets -- -D warnings`.

**Bumping it** (a few days after a Rust release, not on a timer; Dependabot does not do it):
in a dedicated pull request, replace the version on every pinned `toolchain:` line of both
workflows, then fix what the new compiler, Clippy, rustfmt and rustdoc report. Raising the MSRV
is a separate decision (`rust-version` and the MSRV job together).

## Pull requests

- Branch from `main`; keep each pull request to one topic.
- Title in English, saying what changes for the user. Description: **What**, **Why**,
  **How it was tested** (commands you ran, manual checks on macOS or Linux); the pull request
  template pre-fills these sections. Issues have bug report and feature request forms.
- **Signed commits are required** (GPG or SSH): the `main` ruleset rejects unsigned commits.
  See [GitHub's guide to signing commits](https://docs.github.com/authentication/managing-commit-signature-verification/signing-commits).
- `main` requires the `CI` check, which passes only when every CI job passed or was skipped
  by its path filter. The branch does not have to be up to date with `main` to merge; merge
  or rebase on `main` when your pull request conflicts with it.
- The maintainer reviews and merges.

## Security

Please report vulnerabilities privately, as described in [`SECURITY.md`](SECURITY.md), not in
a public issue.
