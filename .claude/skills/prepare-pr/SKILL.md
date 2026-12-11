---
name: prepare-pr
description: Checks to run before opening or updating a pull request on Sténo — tests and lints (as CI) for the touched area, made-up data only, translations, API contract, docs. Use for "prepare the PR", "open a PR", "is this ready to push?".
---

# Prepare a pull request

1. **Up-to-date base**: `git fetch origin && git rebase origin/main`. Resolve conflicts without
   dropping other people's work (never `--force` on `main`).
2. **Scope**: `git diff origin/main --stat`. Remove anything off-topic (reformatting,
   generated files, `.dev-home/`, `app/ui/dist/`, unintended screenshots).
3. **Tests for the touched area** (see `git diff --name-only origin/main`):
   - `crates/` or `app/src-tauri/` → `make sidecar-placeholder && (cd app/ui && npm run build) && cargo test --workspace`;
     if search or the database changed: `cargo test -p steno-core --release --test perf -- --ignored`;
   - `app/ui/` → `cd app/ui && npm run check && npm run test:unit`, then `npm run test:e2e` if a screen or the API changed;
   - `audio/StenoAudio/` → `cd audio/StenoAudio && swift test` on a Mac if you have one (CI's macOS job runs
     `swift build` and `swift test` too; it never captures real audio, so say how capture changes were tried);
   - `crates/steno-audio-linux/` or `crates/steno-audio-common/` → covered by `cargo test --workspace`; for capture changes, also try it on a real Linux desktop (`make install`);
   - sidecar protocol changed → both sidecars and `docs/contracts.md` §2;
   - when in doubt: `make test`.
   If a test fails, fix it or report it explicitly; never disable a test to get green.
4. **Format, lints and supply chain** (CI's `lint` and `msrv` jobs), for any change under
   `crates/` or `app/src-tauri/`. Same commands as `.github/workflows/ci.yml`:
   ```sh
   cargo fmt --all --check
   make sidecar-placeholder && CARGO_BUILD_WARNINGS=deny cargo clippy --workspace --all-targets --locked -- -D warnings
   RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
   cargo deny check                       # when Cargo.toml or Cargo.lock changed
   ```
   - `crates/steno-audio-linux/` or `crates/steno-audio-common/` → also
     `CARGO_BUILD_WARNINGS=deny cargo clippy -p steno-audio-linux --no-default-features --all-targets --locked -- -D warnings`;
   - a standard-library or language feature that may be recent → `cargo +1.94 check --workspace --all-targets --locked`
     (the MSRV, `rust-version` in `Cargo.toml`);
   - CI lints with one exact Rust (the `toolchain:` inputs in `ci.yml`): if your stable is
     another version, run Clippy with `cargo +<that version>` (`CONTRIBUTING.md`, "Rust version").
   Fix formatting with `cargo fmt --all`.
5. **Public repository**: review the diff for real names (company, customers, colleagues,
   internal projects), personal paths (`/Users/…`), email addresses, tokens.
   `git diff origin/main | grep -nE '/Users/|@[a-z0-9-]+\.(com|fr)|token|secret|apikey'`.
6. **Consistency**:
   - new UI text → French source + English translation in `app/ui/src/lib/i18n/en/`;
   - API command added or changed → `api-command` skill;
   - schema or setting changed → `migration` skill;
   - stable interface changed (`docs/contracts.md`, Compatibility: `.steno` files, project
     templates, `steno mcp` tools, `steno` CLI commands, options, exit codes and JSON outputs,
     `steno-app` actions, team and saved settings, export file names and YAML header) → say so in
     the PR description, and keep compatibility: additions only, nothing renamed or removed (mark
     it deprecated instead), files and settings from earlier 1.x versions still read;
   - user-visible behavior changed → `README.md` and `README.fr.md`; interface changed → `docs/contracts.md`.
     Both READMEs keep the same `##` / `###` headings in the same order: compare
     `grep '^##' README.md` with `grep '^##' README.fr.md`.
7. **Signed commits**: `git log --show-signature origin/main..` (`main` rejects unsigned commits).
8. **PR**: `gh pr create` with an English, user-facing title and a description with
   *What*, *Why*, *How it was tested* (commands run, manual checks on macOS or Linux), and *Watch out
   for* (migration, macOS permissions, capture not tried on a real Mac…). Do not merge: the maintainer
   does.
