# Handover — Sténo project status and remaining work

> Document for the person (or agent) taking over the project. Read it alongside `PLAN.md`
> (the requirements), `docs/contracts.md` (the interfaces), `docs/adapters.md` (the agent CLIs),
> `docs/spikes.md` (what must be validated on a Mac).

## 1. Summary

All the software described in `PLAN.md` is **written**. Everything that does not depend on macOS
has been **run and tested on Linux**: Rust core, CLI, UI, and the Tauri app launched on a virtual
display, with a simulated audio sidecar and a fake agent CLI.

When this document was first written, three things had **never run**: the Swift audio
sidecar (`audio/StenoAudio`), the real agent CLIs with a real subscription, and Teams capture.
That was the purpose of phase 0 (`docs/spikes.md`).

Update (November 2026): the Swift sidecar now builds on a Mac and `swift test` passes. CI's
`macos` job runs `swift build` and `swift test` and builds the app when a change touches macOS
code (or when started by hand); real capture is still only tried on a Mac. The other spike results
(real calls, real agent CLIs) are tracked in `docs/spikes.md`.

Product rules added after the initial plan (applied everywhere):
0. **Multi-app**: call detection covers a configurable list of apps (`audio.call_apps`:
   Teams, Slack, Zoom, Webex, Discord, FaceTime; a browser for Google Meet, disabled by
   default). The core sends the list to the sidecar (`watch`), the sidecar emits `call` per app, and
   `start.apps` names the app whose audio is captured. The meeting keeps `call_app`.
1. **Listening never starts automatically.**
   - A detected Teams call produces at most a notification « Appel Teams détecté — démarrer l'écoute ? » ("Teams call detected — start listening?").
   - Listening is started from the macOS status bar icon (native menu), the ⌃⌥S shortcut, or the app.
2. **Listening never stops automatically.**
   - The end of the Teams call does not stop it.
   - It is stopped from the menu, the shortcut, the app, or **by voice**: « Sténo, arrête l'écoute » ("Sténo, stop listening"; intent `stop`).
3. Design: clean, navy-blue sidebar, the user's logo (`assets/logo.jpg`, recreated as SVG in the UI, icons generated in `app/src-tauri/icons/`).

## 2. Repository layout

| Folder | Contents |
|---|---|
| `crates/steno-core` | Rust lib: SQLite database, settings, job queue, live session, wake word, echo suppression, agent adapters, read-only policy, report, correlation, diagnostics, API dispatcher |
| `crates/steno-protocol` | Rust lib: wire types of the sidecar protocol, shared by `steno-core` and `steno-audio-linux` |
| `crates/steno-cli` | `steno` bin: ask, doctor, init, update, export, export-project, export-selection, import, mcp, skill, meetings, settings, jobs, replay, simulate, daemon, serve, policy-hook (`docs/cli.md`) |
| `app/src-tauri` | Tauri 2 app: status bar, windows, global shortcuts, notifications, every API command |
| `app/ui` | Svelte 5 + Vite + TS, fake backend, HTTP backend, Vitest and Playwright tests |
| `audio/StenoAudio` | Swift sidecar: Teams process tap, microphone with echo cancellation, FluidAudio, diarization, spikes |
| `crates/steno-audio-linux` | Rust sidecar for Linux, same protocol: PulseAudio / PipeWire capture and devices, `/proc`, X11 window titles, EDS / .ics calendar sources, the protocol controller |
| `crates/steno-audio-common` | Rust lib: the system-independent code of the audio sidecars (protocol handling, sherpa-onnx models (Parakeet, Canary, Silero, pyannote), live pipeline, filters, WebRTC AEC, WAV, recording import, iCalendar expansion, call and title heuristics), used by `steno-audio-linux` and `steno-audio-windows` |
| `crates/steno-llm` | Rust bin `steno-llm` (Cargo: `steno-llm-runner`): local AI helper, llama.cpp via `llama-cpp-2`, summaries only, JSON block constrained by a grammar |
| `agent/` | `INSTRUCTIONS.md`, playbooks (`playbooks/`), `policy.toml`, the `steno` skill installed in the user's agent (`skills/steno/`), local model catalogue `local-models.json` |
| `fixtures/` | synthetic 45-min daily, expected results, fake agent CLIs and local AI helper (`fake-bin/`: `agy`, `claude`, `codex`, `grok`, `steno-llm`) |
| `docs/` | contracts, adapters, CLI, files, local model, decisions, spikes, screenshots, this document |

Sizes are not listed here because they drift with every merge. To measure a folder, count its
tracked source lines, for example:

```bash
git ls-files 'crates/steno-core/*.rs' | xargs cat | wc -l
git ls-files 'app/ui/src/*.ts' 'app/ui/src/*.svelte' 'app/ui/src/*.css' | xargs cat | wc -l
git ls-files 'audio/StenoAudio/*.swift' | xargs cat | wc -l
```

## 3. Architecture at a glance

```
Steno.app (Tauri) ──┬─ UI Svelte (WKWebView) ── invoke / events ──────┐
                     └─ steno-core (Rust, same process) ◄──────────────┘
                          │  JSON lines (stdin/stdout)          │ runs claude/codex… (-p, read-only)
                          ▼                                     ▼
                     steno-audio (Swift)                  agent CLI + "policy-hook" hook
                     Teams tap + mic → VAD → ASR            (the Sténo binary itself)
CLI `steno`: same core; `steno serve` = same API over HTTP + SSE (e2e tests, browser dev)
```

Key points:
- **A single source of truth for the API**: `docs/contracts.md` §5. The Tauri app
  (`app/src-tauri/src/commands/`, one file per domain) and `steno serve` (`steno_core::api::dispatch`) expose
  exactly the same commands (110 in November 2026). Three tests check this:
  - `api::tests::contract_table_lists_exactly_the_commands` (the §5 table lists exactly `COMMANDS`);
  - `api::tests::toutes_les_commandes_du_contrat_sont_connues`;
  - `tests::commandes_tauri_conformes_au_contrat`.
- **Agent security** (`crates/steno-core/src/policy/`, `agents/claude_code.rs`). With Claude Code:
  - `dontAsk` mode and a tool allowlist;
  - explicit denials of write tools;
  - a `PreToolUse` hook → `<Sténo executable> policy-hook <policy.json>`, which denies MCP tools not named as reads (and write patterns and keywords) and servers that are not checked (exact name), shell commands not on the list, shell expansions and redirections, options that run a program, write a file or follow symbolic links, reads outside the checked repositories (symbolic links resolved) and excluded repository files read directly, and enforces the call budget. Any hook error denies, and Claude Code is not started without the hook.

  Agents without an MCP deny list (Codex, Gemini, OpenCode, custom) have their connectors greyed out and disabled.
- **The core is the only writer** to the database: every write goes through `steno-core`, no other code writes SQL. The `steno` CLI embeds the same core (opened read-write, migrations included):
  - `ask` creates a request and queues its job, then runs the job itself only if the app is not running (heartbeat `runtime.app_heartbeat`); `jobs --run` runs the queue only then too;
  - `init` (settings, repositories, connectors), `settings import`, `import` (meetings, projects, archives) and `meetings delete` write through the core's methods whether the app runs or not; the app picks up imported settings through `settings_rev`;
  - `serve`, `daemon` and `simulate` run a whole core, like the app;
  - `steno mcp` opens the database read-only (no migration, no write).
- **Meeting lifecycle**:
  1. `start_meeting` (manual) → `Start` to the sidecar → segments → echo suppression → wake word (`me` channel only) → requests;
  2. `stop_meeting` (manual or « arrête l'écoute », "stop listening") → `diarize` job (if audio) then `report`;
  3. then `correlate` if the mode is `auto` and the meeting is not excluded;
  4. audio is deleted according to the retention policy; when the meeting keeps its audio (D-004), the two recordings are first mixed, asides cut, into one compact file in `audio/` (`meeting_audio.rs`).

## 4. What is done and verified

**Import of a recording (#945)**: an audio or video file becomes a meeting (import window in the
Meetings window, drag and drop, `steno import <file>`). A dedicated sidecar process per import
(`transcribe_file` / `cancel_file`, `file_progress` / `file_segment` / `file_done`): macOS decodes
with AVFoundation, Linux with symphonia (Opus and ALAC-in-MOV through an installed `ffmpeg`), both
to a temporary 16 kHz WAV read in 30 s excerpts, then final model and diarization; the core
writes the meeting in one transaction. Refused while a meeting is being listened to (app or CLI);
starting to listen cancels the import running (#954: at once in the same process, within 2 s for a
CLI import next to the app, which polls as its own guard does), with a notification and a
dedicated state in the import window.
Temporary folders of imports whose process died are swept at start-up. Tests: `recording_import::tests`, `db::recordings`,
`inbound::recording`, Linux `media::` / `filejob::`, Swift `FileTranscriberTests` /
`ControllerFileTests`, CLI `a_recording_is_imported_as_a_meeting`, Vitest `recording-import`,
Playwright `importer un enregistrement`. **To check on a Mac**: a real import from the app (second
sidecar process while listening is off, Canary on the GPU, a long video), the drag and drop, TCC
untouched (no microphone access is asked). Linux diarization loads the whole decoded WAV into memory
(about 230 MB per hour).

**Linux port (Debian / Ubuntu)**: sidecar `crates/steno-audio-linux` (see its README for
the tests performed: simulated call on PulseAudio, echo cancellation, microphone unplugged,
sound server restart, full chain with `steno serve`), core and app adapted
(per-platform `call_apps`, document extraction without `textutil`, diagnostics,
`steno-app --toggle/--aside/--note/--mark/--show` actions for shortcuts under Wayland, full status bar
menu), `make deps`, `make install` (into `~/.local`), `make deb`. Still to validate on
a real desktop: real Teams for Linux / Slack / Zoom clients, native PipeWire, GNOME
AppIndicator icon, clicking on notifications.

**Windows port (in progress, issue #946, `docs/spikes.md` S6)**: only type-checked and linted for
`x86_64-pc-windows-msvc` so far, not run on a Windows machine.
- **Audio sidecar** (`crates/steno-audio-windows`, #961, `docs/contracts.md` §2): written, not
  run yet. WASAPI process loopback of each watched app's root processes (process tree included),
  shared-mode microphone, device lists and change notifications, microphone privacy setting, the
  shared transcription pipeline. Falls back to the whole output when an app's own capture stays
  silent while it plays (`STENO_TAP_MODE=global` forces it). Echo cancellation: WebRTC AEC3
  through `sonora`, a pure Rust port (the C++ build does not build with MSVC), off with a
  headset as on Linux. Call detection (the microphones' audio sessions → process → parent chain
  → watched app) and call titles (top-level windows, the shared heuristics) since #962, not run
  on a real machine either. `make sidecar` under Git Bash builds it with `+crt-static`;
  `steno-audio --spike-record 30 <folder>`, `--list-audio-processes`, `--list-calls` and `--list-devices` check
  capture on a real machine (#958).
- **App build** (#968): `make sidecar-placeholder` writes `binaries/steno-audio-<triple>.exe` and
  `steno-llm-<triple>.exe` under Git Bash (or create two empty files with those names): tauri-build
  only copies them, Windows will not start them. Run the app with `STENO_SIDECAR` set to the fake
  sidecar (`steno replay fixtures/daily-45min.jsonl --speed 20`), as `make dev` does. The fake
  agents of `fixtures/fake-bin` are Python scripts that Windows does not start by themselves:
  the CLI's tests start them through copies of a small launcher named `claude.exe`, `agy.exe`…
  (`crates/steno-cli/tests/support/`), so the acceptance tests run in CI's `windows` job;
  `make dev` and Playwright do not use it yet.
- **Opening a `.steno` file from Explorer**: the installer's file association (`fileAssociations`
  in `tauri.conf.json`) runs `steno-app.exe "%1"`. `opened.rs` reads a drive path (`C:\…`) as a
  path: `Url::parse` takes it for a URL of scheme `c`, which dropped every file opened this way.
  Not tried on a real machine yet.
- **Windows** (`app/src-tauri/tauri.windows.conf.json`, merged over `tauri.conf.json`; Tauri
  replaces the whole `app.windows` list): the main window is opaque with the system title bar (the
  macOS transparency, `sidebar` effect and overlay title bar are gone; the interface paints its own
  background, as on Linux); the quick panel stays undecorated and transparent, without the
  `popover` effect, and without the window shadow (on an undecorated window Windows draws a 1 px
  border around the transparent area). The island is macOS only.
- **Interface** (#998): `platform.ts` detects Windows from the user agent (`Windows NT`, WebView2);
  screens branch on `isLinux` and `isWindows`, so a browser on another system (`other`) keeps the
  macOS texts. On Windows, Settings → "Micro et son" shows the microphone's privacy setting and the
  apps' audio, whose buttons open `ms-settings:privacy-microphone` and `ms-settings:sound`; the
  calendar button is hidden (no calendar source yet); call apps are programs (`zoom.exe`); the
  end-of-meeting retranscription offers the Canary languages, as on Linux. `?platform=windows`
  shows it in the mock (Playwright sets a macOS user agent so the other tests keep the Mac texts).
- **Installer and updates** (#971, not published yet): a per-user NSIS installer
  (`tauri.windows.conf.json`: no administrator prompt, WebView2 download bootstrapper, downgrades
  refused), without an Authenticode signature (`docs/decisions.md`,
  D-005). The programs go to `%LOCALAPPDATA%\Programs\Steno`, never into the data folder
  `%LOCALAPPDATA%\Steno`: Tauri's per-user default is the data folder itself, so an installer hook
  (`app/src-tauri/windows/installer-hooks.nsh`) moves them before anything is written. Tauri's
  uninstaller deletes only the files it installed and removes `$INSTDIR` only when empty; its
  "delete app data" box removes `%APPDATA%` and `%LOCALAPPDATA%\app.getsteno.steno` (the WebView
  data), not the data folder. The in-app update downloads `Steno-X.Y.Z-windows-x64-setup.exe` with `SHA256SUMS` and
  `SHA256SUMS.sig`, checks the signature in Rust (`updates/sshsig.rs`), then the line and the
  hash (`updates/windows.rs`), keeps the installer in the data folder, and runs it silently
  (`/S`, plus `/R` to start the new version) when the user quits or restarts Sténo; the hash is
  checked again just before. `steno update --install` points to the app instead. First install:
  `scripts/install.ps1` (Windows PowerShell 5.1), which checks the signature with `ssh-keygen`
  (Windows' OpenSSH Client or Git for Windows; a tool must also refuse altered data, or it is not
  trusted) and refuses without one. The Release workflow's `windows` job is off until the
  repository variable `WINDOWS_RELEASE` is turned on (`RELEASING.md`). Untested on a real machine:
  the silent update replacing a running app and its sidecars.
- **Notifications**: toasts need an AppUserModelID registered by a Start menu shortcut, which the
  NSIS installer creates with the bundle identifier (`app.getsteno.steno`, #971);
  `tauri-plugin-notification` gives toasts that id when the app does not run from `target\debug`
  or `target\release`. Under `tauri dev` or `cargo run` it gives none, so toasts show under
  Windows PowerShell's name at best: check notifications (and clicking them) from an installed
  build only.
- **Kept audio and extract audio**: kept as the mixed 16 kHz mono WAV (about 115 MB an hour),
  which WebView2 plays and an extract cuts without any tool; AAC through Media Foundation would be
  ten times smaller and is left for later (needs a Windows machine to check). The app plays no
  feedback sound of its own yet. Opus recordings are imported only with `ffmpeg` installed, as on
  Linux.
- **Local AI helper** (`steno-llm`): builds with MSVC (Visual Studio Build Tools with the C++
  workload, CMake, LLVM for libclang: `LIBCLANG_PATH`), and `make llm` under Git Bash passes the
  same `GGML_AVX2=ON …` variables, which llama-cpp-sys-2 hands to CMake and ggml turns into
  `/arch:AVX2`. Without make: `GGML_AVX=ON GGML_AVX2=ON GGML_FMA=ON GGML_F16C=ON GGML_BMI2=ON
  GGML_SSE42=ON cargo build --release -p steno-llm --locked`, then copy
  `target\release\steno-llm-runner.exe` to `app\src-tauri\binaries\steno-llm-<triple>.exe`.


| Area | Status | Evidence |
|---|---|---|
| SQLite schema, FTS5, migrations, backup, retention | ✅ | tests `db::*`, `maintenance` |
| Kept meeting audio (D-004, opt-in): one compact mixed track per meeting, asides cut, played from a transcript sentence; never for a confidential meeting, never exported | ✅ code, ⏳ real Mac / Linux playback to validate | `meeting_audio::tests`, `live::tests::*keeps_its_audio*`, `serve::tests::the_audio_stream_needs_the_token`, `mcp::tests::kept_audio_is_absent_from_every_tool`, `meeting-audio.test.ts` |
| Typed settings, team TOML import/export | ✅ | tests `settings::*`, `cli::reglages_d_equipe_sans_donnees_perso` |
| Wake word: detection, strict mode, variants, forbidden words, checks (syllables, history, first names), aside, voice stop | ✅ | tests `wake::*`, acceptance §6.5 (≥ 18/20, 0 false triggers) |
| Echo suppression | ✅ | tests `echo::*`, daily replay |
| `claude-code` adapter | ✅ on fake CLI | acceptance §5.6 (sources, session resume, refusal) |
| `codex` adapter (supported in 1.0, D-007; off on Windows) | ✅ arguments checked against `codex` 0.175.0 (#1015), live run validated by the maintainer (2026-12-11) | acceptance §5.6 on fake CLI (`codex_agent_runs_read_only_with_its_model_and_effort`: answer, `exec resume` follow-up, refusal, summary) |
| `gemini`, `opencode`, `custom` adapters | 🟡 written, output parsing tested, never actually run | parser unit tests |
| `antigravity` adapter (experimental; **can write files**, D-008: a warning where it is chosen, in Settings, `steno doctor` and `steno init`) | 🟡 options and JSON output checked against `agy` 1.5.29; not read-only | `agents::antigravity::tests`, `only_antigravity_may_write_files`, `an_agent_that_may_write_files_is_reported`, Vitest `disk-read-warning.svelte.test.ts` |
| Read-only policy + hook | ✅ | tests `policy::*`, `cli::crochet_de_politique`, `doctor --live` on fake CLI |
| Report, decisions, action items, suggested speakers, drafts | ✅ on fake CLI | acceptance §7.3 |
| Correlation (off / on demand / auto, exclusions, versions) | ✅ on fake CLI | acceptance §7.3 + `exclusions_et_confidentialite` |
| Agent quota exhausted (issue #506): recognised per CLI with its reset time; background jobs wait (`not_before`) instead of failing, requests fail with a clear message, "Try again now"; another agent only when the user picks it for one summary (`retry_with_agent`) or turns on `agent.quota_backup` | ✅ on made-up CLI output (real wording not yet seen for Antigravity, OpenCode, Grok Build) | `agents::*::tests::*quota*`, `jobs::tests::*quota*`, `jobs::tests::*backup_agent*`, `jobs::tests::user_hands_a_waiting_summary_to_another_agent`, Playwright `quota de l’agent épuisé` |
| Stop, then ask (D-003): a stop ends the meeting at once; the context window comes after it (also after a stop from the menu bar, island, shortcut or voice: `steno://stop-prompt`, `take_stop_prompt`); summaries written on request by default (`report.auto_summary`), former saved delays upgraded once | 🟡 not tried in the built app (bringing the window forward) | `live::stop_tests::*`, `settings::tests::*delay*`, `jobs::tests::*summary*`, Vitest `stop-review.test.ts`, Playwright `window after a stop` |
| Resume a meeting stopped by mistake: `resume_stopped_meeting`, the last stopped meeting for 15 minutes and until another starts; same meeting, recording appended, post-meeting jobs withdrawn and run again at the next stop | 🟡 not tried in the built app (appending real audio) | `live::resume_tests::*`, Vitest `stop-review.test.ts`, Playwright `stopped by mistake` (fake backend), `appel-slack` (real core) |
| Notepad during the meeting (issue #944): notes typed on the Live screen (`LiveNotepad.svelte`) or the island's quick-add line, saved at every change, placed on the transcript timeline (`notes.at_s`, migration 022, `Database::timeline_at`); "mark this moment" (`mark_moment`, shortcut `audio.shortcuts.mark`, `steno-app --mark`, ⌘⇧M on the Live screen) adds a `kind = 'mark'` line; notes typed during an aside are `private` and never reach the summary, exports, `.steno` files, search or MCP. Summary prompt: notes weigh more, outline followed, "Mes notes" with the related passage, contradictions flagged; Markdown/PDF export section with passages; `.steno` `notes` (with transcript only); `notes_fts` search | 🟡 not tried in the built app (island line, global ⌃⌥M) | `core::notepad_tests::*`, `live::tests::crashed_meeting_keeps_its_notes`, `settings::tests::shortcuts_saved_without_mark_get_its_default`, Vitest `live-notepad.test.ts`, `island.test.ts`, Playwright `notepad during the meeting, by keyboard only` (fake backend) |
| Extracts of a meeting (issue #947): "Choose a passage" in the transcript (checkboxes, Shift+Space for a range, never an aside) or a marked moment (Notes tab) → "Save as an extract" with an optional title; listed above the transcript and in the project's "Extracts" tab; found by Search (`extracts_fts`, `extract` hits, user's search only); copy or save as text with its context line, Markdown, or a `.steno` meeting file of its own (password option, never a confidential meeting); rename, delete. Pointers to sentence ids (`extract_segments`, migration 024) plus the time range, remapped by time when a newer `.steno` import rewrites the transcript; deleted with the meeting or when it becomes confidential. `steno mcp` `list_extracts` (read-only, project filter). "Export the audio…" when the meeting's audio is kept (D-004): the extract's range cut from the kept file (asides already cut, sentences without audio cut out; `avconvert`/`afconvert` on macOS, `ffmpeg`/GStreamer/`opusdec` then the Opus encoder on Linux), never in the `.steno` file nor the API | 🟡 not tried in the built app ("Save as…" windows) | `core::extracts_tests::*`, `meeting_audio::extract::tests::*`, `extract-audio.test.ts`, `mcp::tests::extracts_with_project_filter`, `cli::serveur_mcp_lecture_seule`, Playwright `save, rename, find and delete an extract, by keyboard only` (fake backend) |
| Manual listening only; end of Teams call has no effect; voice stop | ✅ | `appel_teams_propose_sans_demarrer_et_arret_a_la_voix`, `daily_complete…` |
| CLI (ask, export, mcp, settings, policy-hook, serve, simulate) | ✅ | `crates/steno-cli/tests/cli.rs` (binary as a subprocess) |
| Read-only MCP server | ✅ | `cli::serveur_mcp_lecture_seule` |
| `.steno` files, step 1 (issue #539): one meeting exported to a file and imported on another install (already imported recognised, newer export updates it), API, CLI (`steno export --format steno`, `steno import`) | ✅ | `share::tests::*`, `db::tests::shared_meetings_migration`, `cli::steno_file_to_another_install` |
| `.steno` files, step 2 (issue #539): in the app, "Share as a Sténo file…" (transcript or not, save window), "Open a Sténo file…" (meeting list, ⌘K), confirmation window (project, confidential), imported meeting line, "Update" banner for a newer export; double-click on a file (macOS UTI `app.getsteno.steno.meeting`, Linux MIME type `application/x-steno`), also while Sténo runs | 🟡 tested without a real double-click in the Finder or a file manager, nor a real `.deb` install | `share::tests::*` (saving, reading from a path, `api_open_from_a_path`), `opened::tests::*` (app), Vitest `steno-files.test.ts`, Playwright `fichiers .steno` |
| Selection and bulk delete, step 1 (issue #552): checkboxes, "Select all" on the rows shown, Escape, action bar in the Meetings and Projects lists; one confirmation from the core's preview naming what is left out (live or planned meeting, unknown id; project with a live meeting when its meetings would be deleted), detach or delete the projects' meetings (deleting them asks to type how many, in the same window); API (`delete_meetings`, `delete_projects` and their previews), CLI `steno meetings delete <id>… [--yes]` (the CLI has no projects command) | ✅ | `core::bulk::tests::*`, `api::tests::bulk_deletion_reads_bounded_ids`, `inbound::list::tests::ids_are_bounded_checked_and_kept_once_in_order`, `cli::meetings_delete_asks_for_yes_then_deletes`, Vitest `bulk-delete.test.ts`, Playwright `sélectionner deux réunions et les supprimer` (mock) |
| `.steno` files, step 3 (issue #539): optional password. Container `STENOENC` v1 (`share/crypt.rs`): XChaCha20-Poly1305 of the whole zip, header (Argon2id costs, salt, nonce) as associated data, Argon2id 64 MiB / 3 iterations / 1 lane, costs bounded before any derivation; typed `PasswordRequired` error (code `password_required`: HTTP 422, Tauri `{message, code}`); share window checkbox with password and confirmation, password window when opening (retry, cancel); CLI `--password-file` | 🟡 not tried in the built app (save window, double-click on a protected file) | `share::tests::*` (protected files, `api_protected_file_with_the_export_costs` with the real costs), `serve::tests::a_protected_file_without_its_password_answers_its_code`, `cli::protected_steno_file_to_another_install`, Vitest `steno-files.test.ts`, `http-backend.test.ts`, Playwright `fichiers .steno` (fake backend) |
| `.steno` files, step 4 (issue #539): project files. `kind: "project"` (same container and version), `project.json` (share id and the `export_project` template), up to 2,000 meetings (zip entries raised to 2,100), `project_shares` (migration 018); export leaves out confidential and live meetings, named before writing (`preview_project_file`), refuses a confidential project; import into a new project (template narrowed as `import_project`) or an existing one, meetings already there not duplicated, newer exports updated on request, a later file of the same project recognised; API `preview_project_file`, `export_project_file`, `save_project_file`, `import_project_file` (inspection and opening through `inspect_meeting_file` / `open_meeting_file`, either kind); CLI `steno export-project`, `steno import` for both kinds; app: "Share the project (Sténo file)…" on the project page, "Import a project" confirmation window | 🟡 not tried in the built app (save window, double-click on a project file) | `share::project_tests::*`, `db::tests::shared_projects_migration`, `cli::project_steno_file_to_another_install`, Vitest `project-files.test.ts`, Playwright `partager un projet, puis importer un projet reçu` (fake backend) |
| `.steno` files, step 5 (issue #539): merge a received meeting into an existing one. `merge_meeting_file` (`share/merge.rs` rules, `db/merges.rs`, migration 019 `meeting_merges` and `merged_from` on decisions, actions and references): both transcripts in wall-clock order without the sentences on both sides (the echo filter's rules within 10 s, the recipient's kept), the file's labels never mixed with the recipient's, its sentences placed on the recipient's recording clock; decisions and actions without duplicates (normalized equality, or 60 % of a text's 4-grams in one of the meeting's), links by URL, kept when the summary or correlation is written again; nothing of the meeting removed; target neither live nor planned nor with a summary being written, keeps its id, title, project and confidentiality, a file with an excluded title word only into a confidential meeting; the file's share id recorded (opened again it opens the merged meeting, a newer export merges only what the meeting does not have, also through `import_meeting_file` with `update` and project files); then the summary queued as `regenerate_report` (local AI only for a confidential meeting); `SharePreview.merge_candidates` (overlap in time, best first). CLI `steno import <file> --merge-into <id>`; app: « Nouvelle réunion » / « Fusionner avec une réunion existante » in the import window (meeting at the same time preselected, recent meetings searchable by title), result message, update banner of a merged file. Project files are not merged meeting by meeting | 🟡 not tried in the built app | `share::merge::tests::*`, `share::merge_tests::*`, `db::tests::meeting_merges_migration`, `cli::steno_file_merged_into_a_meeting_of_another_install`, Vitest `steno-files.test.ts` (merging a received meeting), Playwright `fusionner une réunion reçue avec celle du même moment` (fake backend) |
| Selection, step 2 (issue #552): share the meetings or projects checked as one `.zip` of `.steno` files (`share/archive.rs`, `core/share_selection.rs`): one file per meeting (or per project, with its meetings) written exactly as alone, stored, names made unique; transcripts chosen once, one optional password protecting each file on its own; confidential, planned or live meetings, confidential projects and unknown ids left out and named before writing (`preview_share_selection`), so are the meetings left out of each project's file; at most 500 files and 32 MB. Reading: 32 MB, 1,100 entries, only `*.steno` entries read (folders, notes, `__MACOSX` copies ignored), an inner `*.zip` refuses the archive, 64 MB decompressed from the entries and 512 MB from their contents in all, each file checked as one received alone, an unreadable file listed with its reason; the password must open the first protected file. Import one transaction per file: the meetings into one project or none, each project into a new one or the one already imported from it, already there not duplicated, never merged. API `preview_share_selection`, `export_selection_archive`, `save_selection_archive`, `inspect_archive`, `import_archive`; CLI `steno export-selection`, `steno import <file>.zip`; app: « Partager… » in the selection bar, the share window listing what is left out, « Ouvrir un fichier Sténo… » taking a `.zip`, « Importer une archive » confirmation window. `.zip` is not registered with the OS | 🟡 not tried in the built app (save window, a `.zip` made by the Finder or a file manager) | `share::archive_tests::*`, `inbound::zip::tests::entries_are_listed_by_index_and_failed_reads_are_counted`, `cli::selection_archive_to_another_install`, Vitest `selection-share.test.ts`, Playwright `partager deux réunions en une archive, puis l’ouvrir` (fake backend) |
| Search performance (500 meetings, 150,000 sentences) | ✅ 16 to 75 ms | `cargo test -p steno-core --release --test perf -- --ignored` |
| Tauri app (commands, events, status bar, shortcuts) | 🟡 compiled and launched on Linux; native macOS menu never seen | command conformance test; manual run under Xvfb |
| UI (every screen in the plan) | ✅ | Vitest + Playwright (mock and real), screenshots `docs/screenshots/` |
| Swift sidecar | 🟡 builds on a Mac, unit tests green, also in CI's `macos` job; real capture tried by hand only | `cd audio/StenoAudio && swift test` |
| Projects, step 1 (issue #116): grouping by hand, Projects tab, base context and format, filters, project at start | ✅ | tests `db::tests::projects_*`, `core::projects::tests`, `prompts::tests::report_with_project_context`, Playwright `projets` (mock and real) |
| Projects: privacy of what is derived from meetings (status, carried actions, runs in flight), atomic transitions and merges, policy reads that fail closed (issue #151) | ✅ | `core::privacy_tests`, `core::run_scope::tests`, `db::tests::no_swallowed_database_read`, `mcp::tests::confidential_replacements_and_counters_left_out` |
| Projects, step 21: calendar series linked to a project (sidecars give `series`; occurrences join the project when planned or linked at the start of listening) | ✅ | `core::projects::tests::calendar_series_join_their_project`, sidecar tests (`calendar::tests::mise_en_forme`, `ical`, Swift `CalendarTests`), Playwright `rattacher la série du calendrier` (mock) |
| Projects, step 20 (wave 4): voice and typed requests while listening in a project's meeting get the project's open actions (with checks), standing decisions and status, answered from them first | ✅ | `core::projects::tests::live_request_knows_the_project` |
| Projects, step 19 (wave 4): `steno mcp` exposes projects (`list_projects`, `get_project` with status, checked actions and standing decisions) and a `project` filter (id or name) on `search_meetings`, `list_decisions`, `list_actions`; confidential projects read as missing. The Sténo skill can stick to one project | ✅ | `mcp::tests::projects_and_project_filter`, `cli::serveur_mcp_lecture_seule` |
| Projects, step 18: Search page filtered by project (full-text search and question to the AI) | ✅ | `core::projects::tests::questions_about_one_project`, Playwright `recherche limitée à un projet` (mock) |
| Projects, step 17: merge two projects (meetings, actions, decisions, documents, questions and base context follow; the target keeps its settings) | ✅ | `core::projects::tests::merge_two_projects`, Playwright `fusionner un projet dans un autre` (mock), `projets` (real) |
| Projects, step 16 (wave 4): whole project exported as one Markdown document (context, status, actions with checks, decisions, every summary) | ✅ | `core::projects::tests::project_exported_as_markdown`, Playwright `exporter tout un projet en Markdown` (mock), `projets` (real) |
| Note-vault automatic export (issue #942): opt-in `privacy.auto_export_vault`, readable name `<date> <title> [<short id>].md` safe on every system, YAML header, optional `[[wikilinks]]`, actions as tasks, replaced decisions said in the text; removal by short id (header naming another meeting kept); rename of a meeting or project rewrites the file; name collisions; format switch rewrites existing files | 🟡 not tried in a real Obsidian vault | `export::vault::tests::*` |
| Projects, step 15 (wave 4): questions to the AI about one project's meetings (search scoped to the project, its context and status added, its agent) | ✅ | `core::projects::tests::questions_about_one_project`, Playwright `question à l’IA sur les réunions d’un projet` (mock), `projets` (real) |
| Projects, step 14 (wave 4): overdue actions reminded by a notification when listening starts in a project's meeting (or one being listened to is attached to a project) | ✅ | `core::projects::tests::overdue_actions_reminded_when_listening_starts` |
| Projects, step 13 (wave 4): brief before a meeting (open actions with checks, overdue first; last meeting's standing decisions and open questions), on the project page and in a planned meeting's preparation, without AI | ✅ | `core::projects::tests::brief_before_a_meeting`, Playwright `brief avant la prochaine réunion` (mock), `projets` (real) |
| Projects, step 12 (wave 3): guided preparation of the base context (a few questions whose answers are added to it), shown for a project without context and on demand | ✅ | Playwright `préparer le contexte de base` (mock), `projets` (real) |
| Projects, step 11 (wave 3): decisions replaced or contradicted by a later meeting of the project, marked from the summary, undoable | ✅ | `core::projects::tests::replaced_decisions`, `report::tests::replaced_decisions_only_from_the_listed_ones`, `prompts::tests::report_with_carried_items`, Playwright `décision remplacée` (mock) |
| Projects, step 10 (wave 3): project status written by the agent, kept up to date after each new summary, with a base context update the user accepts or dismisses | ✅ | `core::projects::tests::project_status_rules`, `project_status::tests`, Playwright `état du projet` (mock), scenario (real, fake agent) |
| Projects, step 9 (wave 3): open actions checked by the agent, read-only, with evidence the user confirms or dismisses | ✅ | `core::projects::tests::action_check_rules`, `action_check::tests`, `db::tests::action_checks_migration_and_round_trip`, Playwright `vérifier les actions` (mock), scenario (real, fake agent) |
| Projects, step 8: project templates exported and imported as TOML (no repositories, connectors, documents), an import never widening the user's choices | ✅ | `core::projects::tests::project_template_round_trip`, Playwright `modèles de projet`, `projets` (real) |
| Projects, step 7: agent, model and reasoning effort per use for a project's meetings | ✅ | `core::projects::tests::project_agent_per_use`, Playwright `réglages d’un projet`, `projets` (real) |
| Projects, step 6: per-project settings that narrow the global ones (readable repositories, connectors, correlation, confidential, transcript retention) | ✅ | `core::projects::tests::project_narrows_repositories_and_connectors`, `confidential_project`, `correlation_and_retention_of_a_project`, Playwright `réglages d’un projet` |
| Projects, step 5: carry-over of open actions and questions into the next report ("Since last time"), restated actions not duplicated (`continues`) | ✅ | `core::projects::tests::open_items_carried_to_the_next_report`, `prompts::tests::report_with_carried_items`, `report::tests::restated_actions_are_not_created_again` |
| Projects, step 4: likely project preselected before starting and offered while listening; project picker in the menu bar panel; ⌘K "start listening in a project" | ✅ | `core::projects::tests::project_suggested_at_start`, Playwright `projet au démarrage`, `panneau de barre de menu : projet` |
| Projects, step 3: language per project (live transcription, retranscription, summary, consent message) | ✅ | `core::projects::tests::project_language_reaches_the_report`, acceptance `project_language_sent_to_the_sidecar`, Playwright `projets` |
| Projects, step 2: projects suggested from recurring titles in the history, reviewed then attached in bulk | ✅ | `core::projects::tests::suggestions_from_the_history`, `text::tests::series_name_*`, Playwright `projets suggérés` |

## 5. Tests

Everything below must stay green. The test counts grew a lot after the handover: run
the commands rather than relying on numbers here.

| Command | Contents |
|---|---|
| `cargo test --workspace` | Rust: unit (core, app), functional (CLI as a subprocess), acceptance (full pipeline with the fake agent), command conformance |
| `cargo test -p steno-core --release --test perf -- --ignored` | search performance |
| `cd app/ui && npm run test:unit` | Vitest: formatting, markdown sanitizing, router, pure logic |
| `cd app/ui && npm run test:e2e` | Playwright: `maquette` project (UI + fake backend) and `reel` project (UI → `steno serve` → core → fake `claude` → SQLite) |
| `make test` | all of the above |
| `swift test` (in `audio/StenoAudio`) | protocol, vocabulary correction, spelled-out letters, segmenter, hallucination filter, calendar, utilities (macOS only; CI's `macos` job, when macOS code changes) |

Test tools:
- `fixtures/daily-45min.jsonl` (regenerable with `fixtures/generate.py`) with `fixtures/expected.json`;
- `fixtures/fake-bin/claude`, which mimics `claude -p --output-format stream-json`, `--version` and `mcp list`, and **actually** calls the hook declared in `--settings`;
- `fixtures/fake-bin/codex`, which mimics `codex exec --json` (prompt on stdin, last message written to `--output-last-message`), `--version` and `mcp list`, resumes a thread with `exec … resume <thread>` (refusing `--sandbox` and `-C` after `resume`, like the real CLI), and refuses to run without `--sandbox read-only`, `--disable apps` and `-c mcp_servers={}`; tests point `CODEX_HOME` at a temporary folder so models come from a made-up `config.toml`;
- `steno replay <fichier> --speed N`, the sidecar simulator: it announces the Teams call then waits for `start`.

On a Mac, for the e2e tests: `cd app/ui && npx playwright install chromium` once.

## 6. Remaining work (by priority)

### P0 — Phase 0 on a Mac (details in `docs/spikes.md`)

Status on 30 November 2026, from the maintainer's runs on a Mac: S1 passes with Teams and Slack
(Zoom still to do), S3 with Claude Code (Codex validated live later, D-007), S4 passes, S2 is mostly fine
(latency and French/English mixing are not right yet). S5 was measured on 4 December 2026: 35 MB
at idle once windows are created on demand and destroyed when left hidden (174 MB before, 939 MB
after a day of meetings). The list below keeps what each spike covers.

1. ~~**Compile the sidecar**~~: done, `swift build -c release && swift test` pass on a Mac
   (FluidAudio is pinned to 0.18.x in `Package.swift`). Points still marked `À VÉRIFIER`
   (to verify) in `audio/StenoAudio/README.md` need a real call to confirm.
2. **S4** (work Mac, MDM): if system audio is blocked, stop and report it.
3. **S1**: Teams capture, then **Slack (huddle) and Zoom**, **launched from Steno.app**, to check that the permission covers the sidecar. Plan B: capture in Rust in the main process (`objc2-core-audio`), with the same protocol.
4. **S2**: French transcription quality and latency (< 1 s per sentence).
5. **S3**: `steno doctor --live` with the real Claude Code then Codex:
   - are the account's connectors available in `-p`?
   - are the Codex options (`-c mcp_servers={}`, `exec resume`) valid? Answered by the maintainer's live run on 2026-12-11: Codex is supported (D-007, `Codex::support`).
6. ~~**S5**~~: idle RAM < 120 MB, passed (35 MB). Models are loaded on `start` and released on `stop`; `STENO_PRELOAD_MODELS=1` preloads them. Still to look at: webview growth over a day, memory the sidecar and the core keep after a meeting (`docs/spikes.md`).

### P1 — App checks on macOS
- `make install`, then the first-run wizard end to end.
- **Status bar**: clicking opens the native menu, labels follow the state (« ● Écoute en cours — … » "Listening —", « Appel Teams détecté : … » "Teams call detected:"), the « ● » appears next to the icon (« ‖ » and « ⏸ En pause — … » "Paused —" while paused), the « Réunion confidentielle » ("Confidential meeting") checkbox works.
- Global shortcuts: ⌃⌥S, ⌃⌥Space held (aside, with press and release events), ⌃⌥N.
- macOS notifications. Clicking a notification that carries a route (answer ready, report…) opens Sténo on it (`app/src-tauri/src/notify.rs`: on macOS, one `NSUserNotificationCenter` delegate for every notification, so an ignored notification keeps no thread or timer; D-Bus on Linux).
- Dock: the icon appears when the window is open and disappears when it closes (`ActivationPolicy`).
- Signing: `make install` signs with the local identity "Steno Local Signing 2" (scripts/local-signing.sh); the signing requirement (identifier + certificate) is stable, so TCC permissions survive from one build to the next. When signed ad hoc, the app lost them on every build. The key is imported without pre-authorizing `codesign` (macOS asks at each signing: any app signed with it would get Sténo's permissions); the older "Steno Local Signing" identity, which `codesign` could use silently, is deleted at the next install along with its TCC grants (`tccutil reset All app.getsteno.steno`). Not tested on a Mac yet.
- Audio feedback when a command is detected (`afplay`): must never be injected into the Teams audio.

**Local AI for the summaries (#507, supported in 1.0 by D-007)**: `local` adapter and `steno-llm` helper
(llama.cpp), catalogue of downloadable models (`agent/local-models.json`, checksum verified),
capability gating (`agent_capabilities`: greyed-out buttons with their reason, API refusal
`Unavailable` / HTTP 409, voice commands refused, native menu), doctor estimate. Verified on
Linux x86-64 (CPU) and on an Apple M4 Max (Metal, #1007): `make llm` / `make app` build the
helper with Metal (system frameworks only), the helper of the installed app runs under the
hardened runtime with `Steno.entitlements` as it is, the 3B model downloads from the catalogue
with its checksum checked, and the 45-min daily is summarized in 0.8 min (about 1,140 tokens/s
read, 69 written, 1.9 GB peak `footprint`, little CPU): `docs/local-model.md`, "Apple Silicon".
The helper no longer writes llama.cpp's Metal start-up log (about 50 lines) to stderr, which the
core keeps in its errors. Not measured yet (they do not change the 1.0 level): app responsiveness
while a summary runs, a base M1 / M2, and the 8B default model.
Confidential meetings and projects (D-001): summary by the local AI only, setting
`privacy.confidential_local_summary` (on by default), local-only runs checked on the resolved
adapter right before they start (`confidential_meeting_summary_is_local_only`,
`core::capabilities::tests::confidential_runs_reach_the_local_ai_only`).

### P2 — Features to refine
- Wake word: tune the verbs and variants on real Parakeet transcripts, and run through the voice test on the Voice screen on a Mac.
- Diarization: matching speaker turns to `them` segments, suggested renaming (« Marie ? ») to validate in the UI.
- Prompts (`crates/steno-core/src/prompts.rs`, `agent/playbooks/`): to adjust on real answers (`TL;DR` format, final JSON block of the report and of the correlation).
- `gemini`, `opencode`, `grok`, `antigravity` (experimental, D-007 and D-008): check the options on the installed versions, then update `docs/adapters.md`. If a CLI can block MCP tools by pattern, set `tool_deny_list: true` and translate the policy.
- ~~Pause / resume listening~~: done (`pause_meeting` / `resume_meeting`, `LiveState.state = "paused"`).
- ~~Clicking a notification → open the answer; "last 5 answers" in the native menu~~: done (`notify.rs`, `tray.rs`).

### Notes left by the UI work (non-blocking)
- ~~`get_settings` still returns `audio.end_grace_s` (obsolete, ignored)~~: removed (older saved settings still load).
- `steno://navigate` is not emitted by `steno serve` (only by the Tauri app). The UI subscribes to it without depending on it.
- In simulation, there is only one speaker « Eux » ("Them"): no diarization without audio. The duration is 0 min because of the accelerated replay.
- In HTTP mode, `openMain(route)` changes the route within the page and `openExternal` opens a tab.

### Agents, models, devices: to verify on a Mac
- **Antigravity** (`agy`) and **Grok Build** (`grok`):
  - options written from the official docs, never run (see `docs/adapters.md`);
  - to verify: `agy -p … --output-format json`, the actual shape of `grok`'s JSON output, the `--disallowed-tools` syntax, and `--effort` depending on the model.
- **Claude Code**: verify `--effort` on the installed version.
- **Codex**: verify that `-c model_reasoning_effort=…` is accepted by `codex exec`.
- **Devices**:
  - microphone selected with echo cancellation (`kAudioOutputUnitProperty_CurrentDevice` on `inputNode`);
  - switching microphone while listening;
  - AirPods connected then disconnected (`device_missing` fallback);
  - signal played on the selected output;
  - `steno-audio --list-devices`.
  - Full list in `audio/StenoAudio/README.md`, items 16 to 20.

### Design v2: to verify on a Mac
- Native translucency: the sidebar at ~60% opacity over the "sidebar" material, legibility depending on the wallpaper, active or inactive window, and the transparent `#/tray` panel over the "popover" material (`tauri.conf.json`: `transparent`, `windowEffects`, `macOSPrivateApi`).
- Arc-style sidebar:
  - position of the floating button next to the window buttons (`--tb-left: 78px`, `--tb-top: 2px` in `Shell.svelte`);
  - window drag area in collapsed mode;
  - ⌘\ on an AZERTY keyboard.
- View Transitions in macOS 14.2+ WebKit.
- App icon (Settings → Profile, `app_icon.rs`): the Dock shows the chosen icon as soon as it is
  saved and after a restart (it is applied at start), including after the Dock icon goes away and
  comes back with the main window (`ActivationPolicy`); "Sténo" (or "Match theme" with the Sténo
  theme) restores the bundle's icon. Only type-checked for `aarch64-apple-darwin` so far.
- Colour themes (Settings → Profile → Theme) with the translucent sidebar (`native-vibrancy`): the
  sidebar keeps the theme's tint over the desktop, in light and dark.
- Playwright test of the ⌘K palette (`maquette.spec.ts`, ↑↓ navigation): an isolated failure was seen once, then it passed more than 30 times. If the failure comes back, look for what closes the palette right after a navigation (focus loss, view transition).

### P3 — Team and polish
- ~~Team configuration: write a starter TOML (service vocabulary, verbs, exclusions).~~ Done: `docs/team-settings.example.toml`, checked by `settings::tests::team_settings_example_imports`; README → "Team settings".
- ~~GDPR consent: information notice for participants.~~ Done (#1009): detailed notice in French and English, copied from Settings → Privacy with the user's retention settings (`app/ui/src/lib/participantNotice.ts`); README → "Telling participants".

## 7. Useful commands

```bash
make test                     # all tests
make serve                    # UI + real core in the browser: the address it prints (http://127.0.0.1:4180/?backend=http&token=…)
make simulate                 # sample daily through the whole pipeline, text output
make dev                      # Tauri app in development (simulated sidecar, fake agent)
make install                  # on a Mac: build, sign, install Steno.app + CLI + models
steno doctor [--live]        # diagnostic
STENO_HOME=/tmp/x steno …   # isolated data folder
RUST_LOG=debug                # verbose logs (app: ~/Library/Application Support/Steno/logs/)
                              # every variable: docs/environment-variables.md
```

## 8. Known pitfalls

- `tauri-build` requires `app/src-tauri/binaries/steno-audio-<triplet>`. On Linux,
  `make sidecar-placeholder` creates a placeholder; on a Mac, `make sidecar` copies the Swift binary.
- In debug, the app loads the UI from Vite (`http://localhost:5173`): run `npm run dev` in
  `app/ui`, or use `make dev`.
- UI dates tolerate non-ISO values: due dates come from the AI (« vendredi », "Friday").
- The policy hook is the current executable (`current_exe()`): if the app is moved
  during an agent run, the request fails cleanly (tool denied).
- A child process started by a test must have stdout/stderr set to `null`, otherwise the
  `cargo test` pipe stays open after a failure.
