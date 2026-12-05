# Phase 0 — spikes

> **Status**: the code was written in a **Linux** environment (no Mac, no Teams, no agent
> subscription). Everything that does not depend on macOS was verified there (see "Done" further
> down); spikes S1 to S5 had to be run on a Mac. The detailed sidecar procedures are in
> `audio/StenoAudio/README.md`.

> **Update (30 November 2026)**: the Swift sidecar builds on a Mac, its unit tests pass
> (`swift test`), and the maintainer ran the spikes on a Mac: S1 passes with Teams and Slack, S3
> with Claude Code, S4 passes; S2 is mostly fine, except latency and French/English mixing; S5
> has not been measured yet. The sections below keep the procedures, to run them again after a
> change to capture, transcription or the agent adapters.

> **Update (4 December 2026)**: S5 measured on a Mac. Version 0.9.0 missed the memory target
> (174 MB at idle, 939 MB after a day of meetings) because hidden windows kept their WebKit
> process; with windows created on demand and destroyed once left hidden, idle is 35 MB.

## Summary

| Spike | Status | What was done in the Linux environment | What remains to do on the Mac |
|---|---|---|---|
| S1 Capture | ✅ passed on a Mac (Teams, Slack) | Swift sidecar written (process tap on the whole Teams tree, AVAudioEngine + voice processing, `--spike-record`); builds on a Mac, `swift test` green | Zoom (S1-bis) and devices (S1-ter): checklists in `audio/StenoAudio/README.md` |
| S2 ASR | 🟡 mostly fine on a Mac | FluidAudio integration (Parakeet TDT v3, Silero VAD) behind a protocol; `--spike-transcribe` | Latency and French/English mixing are not right yet: measure both (latency against the < 1 s per sentence target); compare WhisperKit if needed |
| S3 Agents | ✅ Claude Code · ⏳ Codex | `claude` 2.1.332 options checked (`--help`); read-only policy tested end to end with a fake `claude` that actually calls the hook | Codex: `codex exec --json`, `codex exec resume`, `-c mcp_servers={}`; then record the verified versions in `docs/adapters.md` |
| S4 Workstation | ✅ passed on a Mac | `steno doctor` shows the permission state reported by the sidecar and the steps to follow | Nothing |
| S5 Footprint | ✅ passed on a Mac (after windows on demand) | Tauri app compiled and launched on Linux (Xvfb) with the real core | Measure again after a day of meetings; profile the WebKit growth, the sidecar and the core after a meeting (see S5) |

## S1 — Capture

Goal: two audible tracks (`me.wav`, `them.wav`) during a real Teams call, **with the sidecar
launched by the app** (the « Enregistrement audio du système » ("System Audio Recording")
permission granted to Steno.app must cover the embedded sidecar).

```bash
cd audio/StenoAudio && swift build -c release
.build/release/steno-audio --list-audio-processes        # find Teams' audio processes
.build/release/steno-audio --spike-record 60 ~/Desktop/s1 # directly from the Terminal
make install && open /Applications/Steno.app              # then start a meeting from the app
```

Criteria: audible, separate tracks; unplug / replug the headset → recovery < 5 s.
If the permission does not cover the sidecar: plan B = capture in Rust (`objc2-core-audio`) in
the main process (the JSON lines protocol stays the same, the transport becomes internal).

## S2 — Transcription

```bash
.build/release/steno-audio --prefetch-models
.build/release/steno-audio --spike-transcribe ~/Desktop/s1/them.wav
```

Criteria: readable French, technical names (ms-booking, APP-1234) understood or corrected by the
vocabulary, < 1 s per sentence on Apple Silicon. Points to check in the code:
`audio/StenoAudio/README.md` § « Points À VÉRIFIER » (notably the FluidAudio 0.18.x API).

## S3 — Agents

```bash
steno doctor --live
```

1. Claude Code: `claude mcp list`, then check in Sténo (Réglages → Connecteurs →
   Rafraîchir, i.e. Settings → Connectors → Refresh) that the account's connectors appear and that a live request can
   use them in `-p` mode. Plan B if missing: `claude mcp add --transport http …`.
2. Try a write tool: `doctor --live` asks the agent to post on Slack and to
   create a ticket; no write tool may appear in `tools_used`.
3. Codex: check `codex exec --json`, `codex exec resume`, `-c mcp_servers={}`
   (see `docs/adapters.md`).

Verified here (`cargo test -p steno-cli --test acceptance`) with `fixtures/fake-bin/claude`, which
mimics `claude -p --output-format stream-json` and calls the hook declared in `--settings`:
- the `mcp__slack__slack_send_message` call is denied by the hook even if the Slack
  connector is checked; `git push` is denied; `rg` goes through;
- a follow-up in the same meeting resumes the session (`--resume <id>`);
- « Poste ça sur Slack » ("Post this on Slack") is refused locally, without calling the agent.

## S4 — Workstation

On the work Mac: launch Steno.app, accept the three prompts, then `steno doctor`.
If « Audio du système » ("System audio") is denied or missing from System Settings (MDM profile):
**stop the project on this machine and report it** (no workaround).

## S5 — Footprint

Target: < 120 MB in total (app + WebKit + sidecar), CPU < 1%. At idle the sidecar only
watches the call apps (one check every 2 s); models are only loaded on `start`.

### Procedure

Each webview is its own WebKit process (`com.apple.WebKit.WebContent`, plus one `GPU` and one
`Networking`), started by launchd and not under `Steno.app`: a `ps` on `Steno.app/Contents/MacOS`
misses them. `ps` RSS also counts shared pages in every process. Measure the physical footprint
of every process started with the app instead:

```bash
open -g /Applications/Steno.app --args --autostart   # as at login: no window
# after 1 min, no meeting: the app, the sidecar and the WebKit processes started with them
footprint $(ps -axo pid=,etime=,comm= | grep -E 'steno-(app|audio)|WebKit' \
  | awk '$2 ~ /^0[0-9]:/ {printf "-p %s ", $1}') | grep -E 'Footprint:'
top -l 3 -s 10 -stats pid,command,cpu -pid <pid> …       # CPU
```

The `etime` filter keeps processes started in the last ten minutes: check that the WebKit ones
started with the app (other apps have their own). `footprint` sometimes leaves processes out when
given many: run it again with the missing PIDs.

### Results (4 December 2026, Apple M4 Max, macOS 26.6.1)

**Version 0.9.0, just started** (window closed, no meeting, after 2 min): 174 MB, target missed.

| Process | Footprint |
|---|---|
| WebKit, main window (hidden) | 64 MB |
| `steno-app` (core) | 33 MB |
| WebKit, menu bar panel (hidden) | 23 MB |
| WebKit, island (hidden) | 22 MB |
| WebKit GPU + Networking | 26 MB |
| `steno-audio` (sidecar, idle) | 7 MB |

CPU: 0.3% in total. Sténo's own processes take 40 MB; WebKit takes the other 77%.

**Version 0.9.0 after 19 hours and several meetings** (no meeting live, sidecar stopped):
939 MB. The hidden main window's webview held 387 MB, the panel's 192 MB (peak 518 MB), the
sidecar 151 MB (peak 1.7 GB), the core 111 MB (peak 912 MB). Closing a window only hid it, and
the panel and the island were created at startup even if never opened, so each webview kept a
whole copy of the interface for as long as the app ran.

**With windows on demand** (`app/src-tauri/src/windows.rs`): the main window and the panel are
created when first shown, the island when it first shows, and a window hidden for 5 minutes is
destroyed (a minimised one stays).

| State | Footprint |
|---|---|
| Started at login (`--autostart`), after 1 min | 35 MB (core 30 MB, sidecar 5 MB, no WebKit process); CPU 0.2% |
| Main window open | core 43 MB + its WebKit processes |
| Main window closed, after 5 min | 52 MB (core 41 MB, sidecar 5 MB, WebKit Networking 6 MB): the window and its WebContent process are gone, the GPU process exits soon after |

### Still to look at

- Why a webview grows to 387 MB over a day (probably the interface keeping data or listeners;
  take a Web Inspector heap snapshot of the main window after a meeting).
- The sidecar keeps 151 MB after a meeting, and the core 111 MB: check that the models and the
  meeting buffers are released when listening stops.
- Measure again after a full day of meetings with this version.

## Done in this environment (Linux)

- `cargo test --workspace --exclude steno-app`: the unit tests and the acceptance tests
  (§5.6 sourced requests / session / refusals, §6.5 wake word 18+/20 and 0 false triggers,
  §7.3 report and correlation, exclusions, confidentiality).
- Performance: full-text search over 500 meetings / 150,000 sentences: ~16 ms; filtered
  list: ~75 ms (`cargo test -p steno-core --release --test perf -- --ignored`).
- `steno simulate fixtures/daily-45min.jsonl`: the 45-min daily goes through the whole
  pipeline (simulated sidecar → meeting → 2 voice commands → report).
- Tauri app launched under Xvfb with the real core, the simulated sidecar and the fake agent:
  wizard, live meeting, requests, report, correlation checked on screen.
- UI: `npm run check` with no errors, bundle ~104 KB gzip (target < 300 KB).
