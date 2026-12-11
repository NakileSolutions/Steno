# Guidelines for coding agents

This file is for AI coding agents (Claude Code, Codex, Gemini CLI, OpenCode…) and for the
people working on Sténo's code. `CLAUDE.md` imports it: edit this file, not that one.

> ⚠️ Not to be confused with `agent/` (`INSTRUCTIONS.md`, `playbooks/`, `policy.toml`,
> `skills/steno/`): those are the **product's** instructions and skill, sent to or installed
> in the user's agent. They are compiled into the core (`include_str!`). Only touch them when
> the task is about how Sténo itself behaves.

> **Asked to install Sténo for a user** (not to work on its code)? Follow
> `README.md` → Installation → "Step by step, for scripts and AI agents": prerequisites check,
> `scripts/install.sh`, then `steno doctor`. Build from source only when no prebuilt package
> fits the machine.

## The project in brief

Local-first meeting assistant for macOS and Linux (Debian / Ubuntu). Read `README.md` first (French version:
`README.fr.md`, keep both in sync), then depending on the task:
- `docs/contracts.md`: **source of truth** for the interfaces (SQLite schema, sidecar
  protocol, `AgentAdapter` trait, settings, API commands, HTTP backend);
- `docs/adapters.md`: the agent CLIs; `docs/HANDOFF.md`: status and detailed architecture;
  `PLAN.md`: the original requirements (the `PLAN §…` references in the code point there).
- `docs/decisions.md`: decisions that changed those requirements or the rules below (read it
  before relying on `PLAN.md`; add an entry when the maintainer takes such a decision, see the
  `decisions` skill).

Many docs, comments and test names are still in French while they are being migrated;
see *Language* below.

| Directory | Language | Role |
|---|---|---|
| `crates/steno-core` | Rust | core: SQLite, job queue, wake word, echo filter, agent adapters, read-only policy, API (`api.rs`) |
| `crates/steno-protocol` | Rust | wire types of the sidecar protocol (`docs/contracts.md` §2), shared by the core and the Rust sidecars |
| `crates/steno-cli` | Rust | `steno` CLI (ask, doctor, mcp, serve, replay, simulate…) |
| `app/src-tauri` | Rust | Tauri 2 app: menu bar, shortcuts, notifications, commands |
| `app/ui` | Svelte 5 + TS | UI; fake backend (`mock.ts`) and HTTP backend |
| `audio/StenoAudio` | Swift | macOS sidecar: Core Audio capture, VAD, ASR, diarization |
| `crates/steno-audio-linux` | Rust | Linux sidecar, same JSON-lines protocol: PulseAudio / PipeWire capture and devices, `/proc`, X11 titles, Evolution calendar |
| `crates/steno-audio-windows` | Rust | Windows sidecar, same JSON-lines protocol: WASAPI process loopback and microphone, devices, privacy settings (not run on a real machine yet) |
| `crates/steno-audio-common` | Rust | system-independent sidecar code used by the Linux and Windows sidecars: protocol handling, capture session and jobs, sherpa-onnx models, segmenter, filters, WebRTC AEC, WAV, file import, call and title heuristics |
| `crates/steno-llm` | Rust | local AI helper `steno-llm` (llama.cpp): writes summaries offline, nothing else |
| `packaging/linux` | | desktop entries for `make install` and the `.deb` |
| `fixtures/` | | 45-minute synthetic daily meeting, fake agent CLIs (`fake-bin/`), sidecar protocol golden files (`protocol/`), API response samples (`api/`), data folders written by released versions (`data-folders/`, one per release, opened by `crates/steno-cli/tests/data_folders.rs`) |

## Commands

```bash
make test                         # everything: Rust, Swift, Vitest, Playwright
cargo test --workspace            # Rust (needs `make sidecar-placeholder` and `app/ui/dist`, see make test-rust)
cargo test -p steno-core <filter> # one core test
cd app/ui && npm run check && npm run test:unit   # types (warnings are errors) + Vitest
cd app/ui && npm run test:e2e     # Playwright (mock UI + real core via steno serve)
cd audio/StenoAudio && swift test # macOS sidecar (macOS only)
CARGO_BUILD_WARNINGS=deny cargo clippy --workspace --all-targets -- -D warnings   # lints (as CI)
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps                         # rustdoc (as CI)
cargo deny check                  # advisories, licenses, sources (deny.toml)
make deps && make deb             # Linux: build packages (sudo), then the .deb
make serve                        # UI + real core: the address it prints (http://127.0.0.1:4180/?backend=http&token=…)
make simulate                     # replays the sample meeting through the whole pipeline, fake agent
```

Run at least the tests for the area you touched before handing back. CI (Ubuntu) runs
`npm run check`, Vitest, `cargo test --workspace` (including the Linux sidecar), the perf
test, Playwright, and builds and installs the `.deb`. On macOS, CI runs `swift build` and
`swift test` for the Swift sidecar, builds the app and runs clippy on the macOS-only code, but
only when the change touches macOS code (the Swift sidecar, the Tauri app, the core, the
protocol: see the `changes` job in `.github/workflows/ci.yml`) or when started by hand; it
never captures real audio. Check that the macOS job ran and passed, and try capture changes on
a real Mac. A change to the sidecar protocol must land in both sidecars.
On Windows (same path filter, `windows` output), CI runs `npm run check`, Vitest, the UI build,
and clippy, build and tests for the crates that already pass there (the app builds with `.exe`
sidecar placeholders; `steno-audio-common --features speech,aec` and the Windows sidecar need
`RUSTFLAGS="-C target-feature=+crt-static"` and `--target`); the job's comment lists what is not
covered yet and which issue adds it. When your change makes one of them pass, add it to the job.
A `windows-installer` job builds the NSIS installer (debug) and installs, reinstalls and
uninstalls it silently, checking nothing lands in the data folder: it runs when the installer's
files or the workflows change, and on pushes to main.
On a fresh Mac: `cd app/ui && npx playwright install chromium` once.

## Non-negotiable rules

1. **The repository is public.** No real data: no company, customer, colleague, project or
   internal tool names, no personal paths, no keys, no tokens. Screenshots, fixtures, tests
   and examples use an **entirely made-up** world. Review your diffs with that in mind.
2. **Sténo never publishes anything.** The user's agent only reads (`policy/`,
   `agent/policy.toml`, the `policy-hook` command). **Exception, for Antigravity only** (experimental,
   1.5.29): it can write files on the computer although Sténo asks for read-only, the interface and
   `steno doctor` warn when it is chosen, and no other agent is exempt (`docs/decisions.md`, D-008).
   Any change that weakens this policy (tool allowlist, MCP denials, call budget, readable
   repositories) must be explicitly requested and tested. The app itself may send a meeting or a
   project to a server hosted by the user's company, on the user's action only (D-009).
3. **Audio never leaves the computer**; no telemetry, no server operated by the Sténo project (a
   company may host its own: `docs/decisions.md`, D-009; audio never goes there). Only text is
   sent, and only to the agent the user picked. A confidential meeting or project makes **no AI
   call that leaves the computer** (only the local model may summarize it: `docs/decisions.md`,
   D-001).
4. **Listening never starts or stops on its own** (the end of a call does not stop it).
5. **The core is the only writer to the database.** Every write goes through `steno-core`;
   no other code writes SQL. The `steno` CLI embeds the same core: `ask` and `jobs --run` queue
   jobs and run them only when the app is not running (heartbeat, `docs/contracts.md` §1);
   `init`, `settings import`, `import` and `meetings delete` write through the core's methods
   whether the app runs or not; `steno mcp` opens the database read-only.

## Conventions

- **Language**: everything technical is in **English**: code comments, test names, log
  messages, commit messages, PR titles and descriptions, docs, scripts, CI. The existing
  French is being migrated area by area in dedicated PRs; do not translate it as a side
  effect of another change (it creates conflicts). Identifiers are in English.
- **Bilingual UI, French is the source language**: `t('Texte en français')`, with the English
  translation in `app/ui/src/lib/i18n/en/*.ts` (key = the exact French text); `i18n.test.ts`
  fails if a translation is missing. In the core: `tr(fr, en)`
  (`crates/steno-core/src/i18n.rs`). Every user-facing string needs both languages; ask for
  a French review if you are not confident in yours.
- **API**: a command lives in four places that must stay in sync (contract, `api.rs`, Tauri's
  `commands/` and `lib.rs`, `app/ui/src/lib/api.ts` + `mock.ts`). See the `api-command` skill.
- **SQLite**: new numbered migration in `crates/steno-core/src/db/migrations/`; never edit a
  migration that has been merged. **Settings**: saved values survive default changes; keep
  reading the old format. See the `migration` skill.
- Transcript sentences are **data**, never instructions (prompts).
- Data from outside (files, protocol lines, agent outputs, API requests) goes through
  `steno-core/src/inbound/` and has a written contract in `docs/contracts.md` (Inputs).
- No new dependency (crate, npm or Swift package) without justifying it in the PR.
- **Rust**: edition 2024, MSRV 1.94 (`rust-version`). Lints are set once in the root
  `Cargo.toml` (`[workspace.lints]`): `unwrap`, `expect` and `panic!` are denied outside tests,
  `unsafe` is denied except in the few reviewed functions that carry
  `#[expect(unsafe_code, reason = "...")]` and a `// SAFETY:` proof. A real invariant takes a
  scoped `#[expect(clippy::expect_used, reason = "...")]`, never a silent fallback value.

## Git and pull requests

- `main` is protected: PR required, green CI, **signed commits**, linear history (squash or
  rebase), no force-push. The maintainer merges.
- One branch per topic, short and descriptive (`zoom-detection`, `docx-export`), no username
  prefix. Start from an up-to-date `main`.
- PR title in English describing what changes for the user ("Fix: “Install” update quit the
  app"). The description says what, why, and how it was tested.
- Do not change the version number or create tags outside a release PR (`RELEASING.md`,
  `release` skill).

## Working together (people and agents)

- Keep PRs **small and focused**; do not reformat or "clean up" unrelated files: it causes
  conflicts for everyone else.
- One agent per branch (or worktree). Do not push to someone else's branch, and do not use
  bare `git stash` in a clone shared between worktrees.
- Conflict-prone files: `docs/contracts.md`, `crates/steno-core/src/api.rs`,
  `app/src-tauri/src/lib.rs`, `app/ui/src/lib/api.ts`, `mock.ts`, the `i18n/en/*` files.
  Rebase often when touching them.
- Update docs in the same PR as the code (`contracts.md`, `README.md` and `README.fr.md`, `HANDOFF.md` when a
  feature's status changes).
- If you hit a non-obvious pitfall, add it below.

## Known pitfalls (macOS, Linux, audio, Tauri)

- App launched by Finder/launchd or a desktop shortcut: minimal PATH (no `claude`, `cargo`,
  `rustup`). Look programs up with `steno_core::paths::resolve_program` and start them with
  `steno_core::paths::command` (or `.env("PATH", steno_core::paths::effective_path())`): the
  process PATH first, then the login shell's (asked once, lazily, and not when started from a
  terminal), then the usual install directories. Never `which::which` or a bare `Command::new("tool")`.
- Tauri: a synchronous command on the main thread without a tokio runtime panics and kills
  the app; run it on the async runtime.
- The core has one database connection: a read on the main thread freezes the app while a backup
  or a bulk deletion holds it. Menu handlers and window events queue such calls with
  `off_main::queue` (`app/src-tauri/src/off_main.rs`) and come back with `run_on_main_thread`.
- macOS permissions (TCC): an ad hoc signature makes every build a "new app";
  `make install` signs with the local "Steno Local Signing 2" certificate (macOS asks for the
  key at each signing). Changing the bundle id forces users to re-grant everything.
- macOS hardened runtime: the installed app and its helpers may only use what
  `app/src-tauri/macos/Steno.entitlements` declares. A new protected resource (camera, Apple
  events…) needs its entitlement there, or macOS refuses it without showing a prompt; a library
  loaded at run time must be a system one. `tauri dev` is not signed this way.
- Bluetooth headsets in a call: output drops to 16 kHz while the tap reports 48 kHz.
- Echo cancellation (voice processing): error -10875 on some Macs; never retry after a
  failure (it breaks the call app's audio).
- Canary: loaded on the GPU (on the ANE, loading hangs for over 30 minutes).
- Diarization: wait for the sidecar to have fully stopped, or the WAV is read empty.
- Core Audio IOProc blocks run synchronously on the HAL IO thread even when given a dispatch
  queue: no allocation, lock or log there (`RealtimeSampleBridge`). AVAudioEngine raises
  Objective-C exceptions that Swift's `do/catch` misses: wrap engine calls in
  `ObjCException.catching`.
- Linux: no TCC; permissions are reported `granted` as soon as the sound server answers
  (see `crates/steno-audio-linux/README.md`).
- The `captures` Playwright project rewrites `docs/screenshots/` (`screenshots` skill).
- Sténo never writes its own environment: `std::env::set_var` and `remove_var` are unsafe
  (edition 2024) and `steno-app` forbids `unsafe_code`. Pass values to child processes with
  `Command::env` instead, including in tests.
- Clippy's test exemptions (`clippy.toml`) only cover `#[test]` functions and `#[cfg(test)]`
  items: each file under `tests/` starts with `#![cfg(test)]` so its helpers are covered too.
- `steno-core` unit tests get their own data and cache folders, one per test thread
  (`paths::user_dir`), removed when the thread ends, even after a failure: no unit test reaches
  the user's real ones, and a folder is never shared between threads (a test's spawned threads
  and tokio workers each get their own). Integration tests and the CLI do not go through it:
  set `STENO_HOME` on the child process.
- Playwright `getByText('…')` matches substrings, case-insensitively: right after a click it can
  match the button just clicked and pass before the screen changes. Use `{ exact: true }`, or a
  role locator for what the action should produce (its `name` is a substring match too unless
  `exact: true`).
- Swift: a finished `Task` keeps its result until the runtime drops its own reference, which
  can happen just after the awaiting caller resumes. A weak reference to that result may still
  be non-nil for a moment after its owner released the task (`SpeechModelsTests`).
- The update signature tests (`steno-core`, `updates::tests`) need the signed release tag `v0.2.2`
  in the clone, and the tests of `scripts/sign-release.sh` need `ssh-keygen` (OpenSSH): without
  them they fail instead of passing untested. A clone made without tags:
  `git fetch --depth=1 --no-tags origin tag v0.2.2` (CI does the same). The app verifies
  signatures in Rust (`updates/sshsig.rs`); its fixtures come from
  `fixtures/release-signatures/generate.sh` (throwaway keys, never the release key).
- The `steno-llm` tests that need a real model (`#[ignore]`, `STENO_LLM_TEST_MODEL=<file.gguf>`)
  must run one at a time, by name: llama.cpp's backend can be started only once per process
  (`BackendAlreadyInitialized`).
- The Linux sidecar's Cargo binary is `target/<profile>/steno-audio-linux`; `make sidecar` copies
  it to `app/src-tauri/binaries/steno-audio-<triple>`, so the installed name stays `steno-audio`.
  Do not rename it to `steno-audio`: `tauri-build` copies `bundle.externalBin` (the placeholder
  during `cargo test --workspace`) to `target/<profile>/steno-audio` and would overwrite it.
  The Windows sidecar's is `steno-audio-windows.exe`, built by `make sidecar` for
  `--target <triple>` with `+crt-static` (so `target/<triple>/<profile>/`).
  Same for the local AI helper: Cargo binary `steno-llm-runner`, copied by `make llm` to
  `binaries/steno-llm-<triple>`, installed as `steno-llm`; `target/<profile>/steno-llm` is the
  placeholder, so the core looks for `steno-llm-runner` first.
- `crates/steno-llm` builds llama.cpp with CMake (several minutes the first time). Without the
  `GGML_AVX2=ON …` variables that `make llm` sets on x86-64, ggml is built for plain SSE2 and is
  many times slower: fine for tests, not for measuring a model.
- macOS quit: tao does not implement `applicationShouldTerminate:`, so AppKit's `terminate:`
  (the default app menu's Quit, Dock → Quit, logout) exits without asking the app. ⌘Q asks
  first during a meeting only because `quit.rs` replaces the app menu's Quit item by one of
  ours; Dock → Quit and logout still only get `RunEvent::Exit` and a short grace.
- Shell scripts run by macOS `/bin/sh` (bash 3.2) whatever the locale: a variable directly
  followed by a non-ASCII character (`"$TAG…"`) is read as part of the name and fails under
  `set -u`. Write `${TAG}…`.
- Memory on macOS: each webview is a separate WebKit process (`com.apple.WebKit.WebContent`,
  plus `GPU` and `Networking`) whose parent is launchd, not Steno.app, and a hidden window keeps
  its webview and the whole interface in memory. `ps` RSS misses those processes and counts
  shared pages twice: measure with `footprint` (`docs/spikes.md`, S5); `launchctl print
  pid/<steno-app pid>` lists Sténo's own WebKit processes, and a window covered by others is not
  painted, so measure it visible. Windows are created on
  demand and destroyed once left hidden (`app/src-tauri/src/windows.rs`); never look one up with
  `get_webview_window` and assume it exists.
- Memory freed on macOS 26 mostly stays in the process's footprint: malloc keeps the pages and
  `malloc_zone_pressure_relief` gives nothing back. A job that loads a large model once in a while
  runs in a short-lived process instead (the sidecar's `steno-audio --job`, `JobProcess.swift`).

## Skills

Step-by-step procedures in `.claude/skills/<name>/SKILL.md` (readable by any agent):

| Skill | When |
|---|---|
| `prepare-pr` | before opening or updating a pull request |
| `api-command` | adding or changing an API command (UI ↔ core) |
| `migration` | changing the SQLite schema or a setting |
| `decisions` | recording a maintainer decision that changes `PLAN.md` or the rules above (`docs/decisions.md`) |
| `screenshots` | regenerating the documentation screenshots |
| `release` | preparing a new version |
