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
| S3 Agents | ✅ Claude Code · ✅ Codex (live run validated by the maintainer, 2026-12-11, D-007) | `claude` 2.1.345: options and `--effort` checked, `steno doctor --live` passes; read-only policy tested end to end with a fake `claude` that actually calls the hook. `codex` 0.175.0: arguments accepted (resume argument order fixed, `--disable apps` added). `agy` 1.5.29: can write files (`docs/adapters.md`, D-008) | Codex: plugins that bring their own MCP servers, with `--disable apps` and `-c mcp_servers={}` |
| S4 Workstation | ✅ passed on a Mac | `steno doctor` shows the permission state reported by the sidecar and the steps to follow | Nothing |
| S5 Footprint | ✅ passed on a Mac (after windows on demand) | Tauri app compiled and launched on Linux (Xvfb) with the real core | Measure again after a day of meetings; profile the WebKit growth and the core's peak; the sidecar's post-meeting jobs now run in a child process (see S5) |
| S6 Windows (issue #946) | 🟡 conditional go: desk study + speech models measured on GitHub Windows runners | Nothing run on a Windows laptop | Teams desktop capture on a real Windows 11 machine, code-signing identity (see S6) |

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

Sténo's own WebKit processes, whatever their age, are the ones in its XPC domain:

```bash
P=$(pgrep -x steno-app)                     # the installed app
for pid in $(launchctl print pid/$P | awk '/com.apple.WebKit\.[A-Za-z]+\.[0-9A-F-]+$/ && $1 > 0 {print $1}'); do
  footprint -p $pid | grep -E 'Footprint:|phys_footprint_peak'
done
```

`footprint -p <pid>` without `grep` also gives the breakdown: `WebKit malloc` (JavaScript and
DOM), `Owned physical footprint (unmapped) (graphics)` (layer and tile surfaces).

A webview that is entirely covered by other windows is not painted, so its footprint says
nothing about what it costs on screen: keep the window visible while measuring.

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

### Core and sidecar after meetings (11 December 2026, issue #1002)

Version 0.11.1 after 2 days and 3 meetings, idle: core 79 MB (peak 1224 MB), sidecar 72 MB (peak
1662 MB). `heap` on both processes:

- **Sidecar**: 27 MB of live data for 50 MB of dirty `MALLOC_SMALL` and 8 MB of `MALLOC_LARGE`.
  The models are released (no Core ML or Canary object left), but **macOS's allocator keeps the
  freed pages**. Replayed by hand (`retranscribe` of 60 sentences, `diarize`, `transcribe_file` of
  a 6-minute made-up recording, three times, release build), the idle sidecar went from 5 MB to
  **669 MB**, with 4 to 7 MB of live data. A retranscription alone left 675 MB until the next job
  happened to reuse it; the kernel takes some back slowly (647 → 508 MB in 3 minutes).
  `malloc_zone_pressure_relief` returns nothing on macOS 26 (checked with a small C program:
  600 MB freed in 2 MB blocks stay in the footprint).
  **Fix**: these three jobs run in a short-lived child, `steno-audio --job`
  (`audio/StenoAudio/README.md`), whose memory goes back to the system when it exits. Same
  replay: the sidecar stays at **6 MB** (5.3 MB at start), the jobs take as long as before (Canary
  loads in about 1 s), and their peak is now in the child.
- **Sidecar, devices**: Core Audio keeps about 14 small objects in the process each time an audio
  device appears or disappears (`HALC_ShellPlugIn::_ReconcileDeviceList`, Apple's code). On the
  Mac measured, an output device came and went every 11 s: 21,700 `devices` changes in 2 days,
  about 300,000 small blocks (7 MB). Not fixed: it is inside Core Audio.
- **Core**: the peak did not come back with `make simulate` (peak 8 MB), and the memory is
  returned: 47 MB of live data for 51 MB of dirty `MALLOC_SMALL`. Of those 47 MB, 27 MB are 78
  blocks of exactly 352 KB, mostly swapped out (rarely touched), of unknown origin: the signed app
  cannot be attached to, so this needs a development build run with `MallocStackLogging=1` and
  `malloc_history` after a few real meetings.

### Main window's webview during and after meetings (11 December 2026, issue #1001)

Reported: version 0.11.1 after 2 days and 3 meetings (about 1 h 30 of listening), main window open,
no meeting live: WebContent 147 MB (peak 628 MB), GPU 55 MB (peak 379 MB).

Reproduced with a development build (own bundle identifier and `STENO_HOME`, made-up data), the
sample daily replayed at 20× by `steno replay`, a wrapper adding a `level` line every 250 ms as the
real sidecar does, and meetings started and stopped with `steno-app --toggle`:

| Main window, Live screen | WebContent | GPU |
|---|---|---|
| Open, no meeting | 73 MB | 19 MB |
| Meeting, window visible, after 30 s | 189 MB (peak 374 MB) | 245 MB |
| Same meeting, after 5 min | 181 MB | 255 MB |
| 1 min after the stop | 158 MB | 30 MB |
| Meeting, window covered by other windows | 52 to 66 MB | 218 MB |

During the visible meeting, WebContent held 97 MB of `WebKit malloc` and 76 MB of graphics in 531
regions (layer and tile surfaces). What was found:

- **The cost is painting the Live screen, not data.** The same meeting with the window covered
  stays at 52 to 66 MB: the sound levels (4 `steno://live` events a second) and the sentences reach
  the page but nothing is painted.
- **No JavaScript leak.** In Chromium against the real core (`steno serve`), after a forced
  garbage collection the heap stays at 7.5 MB and the page at 11,900 DOM nodes and 65 listeners
  once the sentences stop; both drop after the stop. In headless WebKit, 60 rounds of meetings
  list → report → transcript → Live stay at about 130 MB, and fall to 66 MB after 30 s idle.
- **GPU process**: about 300 MB (243 MB of graphics) as soon as anything on the page repaints
  continuously (the clock ticks every second in the sidebar and on the Live screen), with or
  without the waveform or any CSS animation, and back to about 30 MB after the meeting. This
  looks like WebKit's pool of reusable surfaces (up to 256 MB) rather than a leak.
- Ruled out by measurement: `will-change` on the waveform's bars, `animation-fill-mode: both` on
  sentences and list rows, the level events (ignored by the page, or not listened to at all).
- Headless WebKit (Playwright) against `steno serve` grows about 4 MB a minute during a meeting
  even when the page does not listen to the events: this comes from its event stream
  (`EventSource`), which the app does not use (Tauri evaluates each event as a script), so it says
  nothing about the app.

Bisection with the window visible (1200×780, in front on the built-in display, same setup, one
`footprint` sample every 15 s; the replay's last sentence and the end of the call arrive about
135 s after the start):

| Main window's WebContent, Live screen | Total | Graphics | `WebKit malloc` |
|---|---|---|---|
| Open, no meeting | 46 MB | 15 MB, 33 regions | 23 MB |
| Meeting, first 2 min (sentences arriving, call on) | 188 to 212 MB | 130 to 151 MB, 377 to 605 regions | 42 to 65 MB |
| Same meeting after 135 s (levels only, no call) | 169 to 176 MB | 75 MB, 492 to 499 regions | 78 to 85 MB |
| 2 min after the stop | 134 MB | 50 MB, 165 regions | 69 MB |

- **About 55 MB of surfaces go when sentences stop coming in and the call ends**, with nothing
  hidden. So the rise is tied to new sentences (or to the call's controls), not to the elapsed
  time.
- Hiding parts of the page every 60 s (`display: none`, cumulative) after that point: the meters
  row (`.ctl`) about 25 MB of surfaces, the transcript (`.tx`) about 12 MB, the sidebar about 5 MB.
  The waveform, the language bar and the right panel make no difference. The first bisection run
  put about 80 MB on the meters, but its meters were hidden at 2 min, when the drop above happens
  anyway.
- Tried and **ruled out**: meter bars growing with `height` instead of a `transform: scaleY`
  transition (restarted with each level, 4 a second). Same run with this change: 176 to 204 MB
  over the first 2 min (124 to 140 MB of graphics), 160 to 168 MB afterwards (82 MB), 130 MB after
  the stop.
- After the stop, the 130 MB that stay are about 50 MB of surfaces and 66 to 69 MB of `WebKit
  malloc` (one meeting per run: growth over several meetings was not measured).

Not fixed. Next step: replay at a slower speed (`--speed 2`) so sentences keep coming for the whole
run, then hide the transcript's parts one at a time: its rows' `seg-in` animation (opacity and
`translateY`), the smooth scroll to the bottom on each sentence (`scrollBottom`), and the call's
controls.

### Still to look at

- What in the arrival of new sentences (or the call's controls) adds about 55 MB of surfaces to the
  main window's WebContent process while a meeting is shown, and what keeps about 130 MB after it
  (see #1001 above).
- The core's 1.2 GB peak and its 78 blocks of 352 KB (see above).
- The memory the live capture (Parakeet, VAD) leaves in the sidecar after `stop`: not measured
  (no capture from a terminal); measure the sidecar's footprint after a real meeting.
- Measure again after a full day of meetings with this version.

## S6 — Windows (issue #946)

Question: what would a Windows version cost, and is anything blocking it? This is a desk study
plus one measurement on GitHub-hosted Windows runners (10 December 2026). **Nothing has run on a
Windows laptop, and no call has been captured on Windows.** It does not change the product.

### Verdict: conditional go

None of the five areas makes the port impossible, and the speech models are measured and fine.
Two points must be settled **before** step 2 starts, because each one can stop it:

1. **Capturing the new Teams desktop app.** Per-process capture (WASAPI process loopback) is
   reported to return **silence** for the new Teams app (`ms-teams.exe`), in both include and
   exclude mode, while Slack, Zoom and Teams in a browser work
   ([Windows-classic-samples #414](https://github.com/microsoft/Windows-classic-samples/issues/414),
   open, no answer from Microsoft). The likely cause is that Windows does not hand
   "Communications" streams to process loopback. The fallback is capturing the whole output
   device, which also records every other app's sound (notifications, music) into the "them"
   channel. Check on a real Windows 11 machine during a Teams call: if the fallback is the only
   way, decide whether that is acceptable for Teams, Sténo's main call app.
2. **A code-signing identity** (decided on 10 December 2026, `docs/decisions.md` D-005: the
   Windows version is first published as an unsigned preview). An unsigned installer is warned
   about or blocked (SmartScreen, Defender, Smart App Control). Azure Artifact Signing (about $10 a month)
   accepts organisations in the EU, but individuals only in the US and Canada; a commercial OV
   certificate costs about $200–400 a year plus a hardware or cloud key; SignPath Foundation is
   free for open-source projects but signs in its own name. Validation takes days to weeks.

Rough total for step 2: **about 3½ to 5 months of one developer**, plus the signing calendar time.

### Measurements: speech models (sherpa-onnx)

Standalone bench built from the Linux sidecar's model code (same files, SHA-256 pins and
settings: CPU, `threads = min(4, ncpu)`), run on GitHub runners
([run](https://github.com/NakileSolutions/Steno/actions/runs/48521420223); the bench lived on a
throwaway branch, since deleted). Input: 241.5 s of French synthetic speech (two voices) read from
the made-up `fixtures/daily-45min.jsonl`, 85 utterances. Real-time factor (RTF) = processing time
/ audio duration; lower is faster. One run per figure; WER is a rough normalised word error rate
against the script.

| Runner (4 vCPU, 16 GB) | Model | Load | RTF, 4 threads (2 threads) | Peak memory | WER |
|---|---|---|---|---|---|
| Windows x64, Xeon 8370C | Parakeet (live) | 2.6 s | 0.163 (0.115) | 849 MB | 0.085 |
| | Canary (end of meeting) | 1.4 s | 0.183 | 406 MB | 0.182 |
| | Diarization | 0.4 s | 0.244 | 357 MB | 2 speakers found |
| | Silero VAD | 0.05 s | 0.006 | 75 MB | |
| Windows x64, EPYC 9V45 | Parakeet | 1.5 s | 0.080 (0.047) | 848 MB | 0.085 |
| | Canary | 0.8 s | 0.095 | 406 MB | 0.182 |
| | Diarization | 0.2 s | 0.117 | 356 MB | 2 speakers found |
| Windows ARM64, Cobalt 100 | Parakeet | 2.0 s | 0.069 (0.080) | 844 MB | 0.082 |
| | Canary | 1.3 s | 0.091 | 400 MB | 0.172 |
| | Diarization | 0.2 s | 0.259 | 316 MB | 2 speakers found |
| Linux x64 (baseline), EPYC 7763 | Parakeet | 2.0 s | 0.126 (0.083) | 1,074 MB | 0.083 |
| | Canary | 1.0 s | 0.129 | 463 MB | 0.166 |
| | Diarization | 0.3 s | 0.232 | 376 MB | 2 speakers found |

- Live transcription runs 6 to 20 times faster than real time; the slowest utterance (about 4 s
  of speech) took 0.2–0.8 s. Transcripts are the same on every system.
- Memory: peak working set on Windows, VmHWM on Linux. Windows gave the memory back once the
  models were dropped (59 MB left); Linux kept about 700 MB resident.
- Build: `sherpa-onnx` 2.0.3 downloads prebuilt static libraries for Windows x64 and ARM64 (127
  MB compressed, no CMake needed). They use the static C runtime: the sidecar must be built with
  `-C target-feature=+crt-static` (otherwise `LNK4098`, an unsupported runtime mix). No Windows GPU
  build is published; the CPU is enough.
- On these hyperthreaded runners 2 threads beat 4 for Parakeet: base the thread count on physical
  cores.
- A runner is not a laptop. Still to measure on a typical 4–8 core laptop (x64 and ARM64): on
  battery and in power-saver mode, with a call and a browser open, two channels at once, cold load
  after a reboot, an 8 GB machine, a real-voice recording.

### Capture and call detection

- **Call app**: WASAPI process loopback (`ActivateAudioInterfaceAsync` on
  `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK`), one capture per watched app's root process, including
  its process tree, mixed and resampled to 16 kHz mono. No permission prompt for a desktop app.
  Microsoft documents build 20348 as the minimum: target Windows 11, Windows 10 22H2 at best
  effort. The [`wasapi`](https://github.com/HEnquist/wasapi-rs) crate (MIT) wraps it in safe Rust;
  `cpal` only captures a whole device. For a browser the tree includes every other tab.
- **Microphone**: shared-mode WASAPI, a separate channel. Echo cancellation: reuse the Linux
  sidecar's WebRTC AEC3 (`aec.rs`) with the call app's sound as reference. Windows' own AEC
  depends on the driver and only takes a whole output device as reference. Risk: the
  `webrtc-audio-processing` crate does not build its bundled copy with MSVC yet (fix open, not
  merged). Outcome: on Windows `aec.rs` uses `sonora`, a pure Rust port of the same WebRTC code.
- **Call detection**: active capture sessions (`IAudioSessionManager2`) → process ids → parent
  chain → watched app, replacing `/proc` and PulseAudio. **Titles**: `EnumWindows` +
  `GetWindowTextW`, no permission needed; the new Teams title format and its
  `ms-teams_modulehost.exe` call process are not verified; WebView2 processes are shared between
  apps.
- **Protocol** (`docs/contracts.md` §2): no new command or event. To generalise: `WatchApp.bundles`
  holds executable names (a `windows_call_apps()` catalogue; today Windows would get the macOS
  bundle ids), `devices.id` is a Windows endpoint id, `permissions.microphone` comes from the
  privacy settings (`request_permission` opens `ms-settings:privacy-microphone`), and a
  whole-device capture mode like Linux's `STENO_TAP_MODE=global` becomes the Teams fallback.
- `unsafe` is unavoidable in 3–5 functions (window enumeration, device-change listener), each
  reviewed as for `pulse.rs`.

### Rest of the desktop (core, CLI, app)

The core, protocol and CLI probably compile already (almost every `cfg(unix)` has a fallback),
so most gaps would be **silent wrong behaviour**, not build errors. Not checked with
`cargo check --target x86_64-pc-windows-msvc` (the target is not installed on the machine used).

- **Must fix first**: `paths.rs` merges `PATH` with `:` and drops every entry containing `:`, so
  every `C:\…` entry is lost and no program is found. Use `std::env::join_paths`.
- **Agent processes**: timeout and cancel only kill the direct child (`process_group`/`killpg` are
  Unix): use a Job Object. npm-installed CLIs are `.cmd` shims, and since Rust 1.77.2 arguments
  that cannot be safely escaped for `cmd.exe` are refused: prefer the native `.exe`, keep prompts
  on stdin.
- **Small items**: `.exe` suffix where binaries are looked up (sidecar, `steno-llm`, `steno`),
  `%LOCALAPPDATA%` instead of the roaming `%APPDATA%` for the database, audio and about 700 MB of
  models, owner-only ACLs instead of 0600/0700, `O_NOFOLLOW` equivalent, heartbeat process check,
  CLI close signals, process priority (`BELOW_NORMAL_PRIORITY_CLASS` instead of `nice`), RAM and
  disk probes, locale, a `"windows"` platform value, `steno doctor` checks (Windows build,
  WebView2, call apps), custom agent command (`sh -c`).
- **Calendar**: reading `.ics` files and URLs ports easily; classic Outlook through COM is fragile,
  the new Outlook has no local API, and Microsoft Graph is not local-first.
- **Tauri**: tray, global shortcuts, autostart and single instance should work as they are. The
  windows use macOS-only transparency effects: a Windows config needs Mica or an opaque
  background. Toasts need an AppUserModelID, so only an installed build shows them. Done in #968:
  `tauri.windows.conf.json` (opaque main window), see `docs/HANDOFF.md`, Windows port.
- **Kept audio and imports**: the encoders and converters used today (`ffmpeg`, GStreamer,
  `opusenc`, `antiword`) are not on Windows: Media Foundation or a Rust encoder. For now (#968) the
  kept audio stays a WAV file on Windows; AAC through Media Foundation is left for later.
- **Local AI** (`steno-llm`): llama.cpp builds with MSVC (Build Tools, CMake, libclang), with the
  same AVX2 flags as `make llm` (the `GGML_*` variables reach CMake as they are).

### Agents and the read-only policy

Rule 2 can be kept on Windows; the policy does not block the port, but not every CLI qualifies.

| CLI | On native Windows | Read-only policy |
|---|---|---|
| Claude Code | native `claude.exe` (installer, winget, npm) | **holds fully** once the hook is ported: launch it in exec form (no shell between Claude Code and `steno policy-hook`; in PowerShell 5.1 `\|\| exit 2` does not parse) and set `CLAUDE_CODE_USE_POWERSHELL_TOOL=0` (a PowerShell tool outside the allowlist is refused anyway, so this fails closed). Its own OS sandbox is WSL-only, but Sténo does not use it |
| Codex | native, with Windows sandbox modes | **only** with the MXC or elevated sandbox: in the unelevated mode OpenAI calls network blocking "advisory", so a shell could reach the network with the user's credentials. Disabled on Windows until Sténo can check the mode |
| Gemini CLI | npm | same CLI-level layers as on macOS and Linux |
| OpenCode | native, WSL recommended | same CLI-level layers; experimental until a live refusal test |
| Custom command | `sh -c` | disabled on Windows |

The hook's path checks (`policy/paths.rs`, `shell.rs`) are POSIX-only. Most mismatches are
refused (fail closed), with one real hole to close before shipping: an NTFS alternate data stream
(`key.pem::$DATA`) would slip past an exclusion such as `*.pem`. The Windows path layer (drive
letters, `\\?\` and MSYS paths, UNC and device names, case-insensitive roots, `:` refused after the
drive) is the biggest item of this area. Done in #966: `policy/winpath.rs` and `docs/adapters.md`; its
tests still have to run on a Windows CI job. Done in #967: the hook in exec form on Windows (Claude
Code 2.1.295 or later required), `CLAUDE_CODE_USE_POWERSHELL_TOOL=0`, the Git Bash check in
`steno doctor`, and Codex off on Windows (`docs/adapters.md` gives each CLI's Windows status).
Still to do: Windows fake CLIs so the acceptance tests run on Windows, and `steno doctor --live` on a
real Windows machine for each CLI.

### Installer, signing and updates

- **Installer**: Tauri NSIS, per user (`%LOCALAPPDATA%`, no admin prompt, silent update with
  `/S`), WebView2 bootstrapper, in a `tauri.windows.conf.json`. MSI only if companies ask for
  managed rollout. Then a winget manifest.
- **Update verification**: `install.sh`, `/bin/sh` and `ssh-keygen` are not there (OpenSSH Client
  is an optional Windows feature). Replace `ssh-keygen -Y verify` with a Rust verifier (done for
  version tags on every system, #969: `crates/steno-core/src/updates/sshsig.rs`, ready for
  `SHA256SUMS.sig`), then download, check `SHA256SUMS.sig`, the hash and the Authenticode
  signature, and run the installer. A PowerShell script for the first install.
- **Signing**: see point 2 of the verdict. The Authenticode key would live in a cloud service
  called from CI; the release key that signs `SHA256SUMS` stays off GitHub.
- **CI**: a `windows-latest` job (checks, tests, clippy for `cfg(windows)` code, NSIS bundle,
  silent install), about 45–60 min cold; `release.yml` gets a fifth file; `deny.toml` gets the
  Windows target.

### Step 2 work items

Sizes: S ≤ 3 days, M ≤ 2 weeks, L > 2 weeks.

| Area | Item | Size |
|---|---|---|
| Gate | Teams desktop capture on a real Windows 11 machine (per process, then the fallback) | S |
| Gate | Code-signing identity (Artifact Signing or SignPath) | L (calendar) |
| Capture | Move the system-independent modules out of `steno-audio-linux` into a shared crate (done; the capture session and jobs in #961) | M |
| Capture | `steno-audio-windows`: per-process capture, mixing, Teams fallback (written, issue #961; not run on a real machine) | L |
| Capture | Microphone, device changes, WebRTC AEC on MSVC, headset detection (written in #961; AEC through `sonora`, a pure Rust port, in #989, on by default in the sidecar) | M |
| Capture | Call detection and titles | M |
| Capture | Permissions, call-app catalogue, contract and docs (done in #961) | S |
| Models | Un-gate sherpa-onnx, `+crt-static`, local model folder, stale-download check, ACLs on recordings, thread count (done in `steno-audio-common`, issue #963; the sidecar still has to set `+crt-static`) | M |
| Models | Laptop benchmark campaign (x64, ARM64, battery, two channels in a call) | M |
| Desktop | `PATH`, `.exe` names, data folders, ACLs, heartbeat, priority, locale, platform, doctor | M |
| Desktop | Job Objects for agent processes, `.cmd` shims | M |
| Desktop | Tauri Windows config (window look, toasts), kept-audio encoding | M |
| Desktop | `steno-llm` on MSVC | M |
| Policy | Windows path layer in the hook, with its tests run on Windows | L |
| Policy | Hook in exec form, Codex sandbox check, custom command off, Windows fake CLIs in CI | M |
| Release | NSIS config, Rust signature verifier, Windows updater, `install.ps1`, CI and release jobs, winget | L |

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
