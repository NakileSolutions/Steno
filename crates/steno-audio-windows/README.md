# steno-audio for Windows

Sténo's audio sidecar on Windows 11 (build 20348 or later, for per-process capture): the same JSON lines protocol as the
macOS and Linux sidecars (`docs/contracts.md` §2, Windows section). **Preview**: written and
type-checked, not yet run on a real machine (issue #958 checks Teams capture there).

## What it does

- **The participants' sound**: WASAPI *process loopback* of each watched app's root processes,
  process tree included (`ms-teams.exe` and its helpers), converted to 16 kHz mono and mixed.
  Processes are scanned every second during a capture: an app started late is added, one that
  quit is dropped, a capture Windows ends is reopened after 5 s.
- **Silence fallback**: if an app's own capture stays silent while Windows' audio meters show
  the app playing (its audio session for 5 s, or only its output for 20 s when no session can be
  tied to it), the sidecar captures everything that output plays instead, for the rest of the
  session, and tells the user (recoverable `tap_failed`). Notifications and other apps are then
  captured too.
- **Microphone**: shared-mode WASAPI on the chosen endpoint (or the default one, followed when it
  changes), reopened when it is unplugged or `set_input` changes it.
- **Call detection**: every 2 s, the active audio sessions of the microphones give the processes
  that record one; each is tied to a watched app by its executable name or its parent chain. A
  call starts as soon as an app records, and ends after two scans in a row without it (the same
  rules as on Linux). WebView2 processes (`msedgewebview2.exe`, shared by Teams, Outlook and
  others) only belong to the app that started them.
- **Call title**: the visible windows of the app's processes (`EnumWindows`), read when the call
  starts and until a title is found, with the shared heuristics: Teams' meeting window, Slack's
  huddle, Zoom's meeting, a browser's active tab (Google Meet). Edge's "and N more pages" is
  removed. No permission needed; `null` when no window says it.
- **Devices**: `devices` is sent again on every device change (WASAPI notifications).
- **Permissions**: the microphone from the privacy settings in the registry;
  `request_permission` opens Settings › Privacy & security › Microphone.
- **Echo cancellation**: WebRTC AEC3 on the microphone, with the call apps' sound as reference,
  as on Linux: on with loudspeakers, off with a headset (`STENO_AEC=0|1` forces it). On Windows
  `steno-audio-common` runs it through `sonora`, a pure Rust port of WebRTC's audio processing
  (`aec` feature, on by default), because the C++ build of `webrtc-audio-processing` does not
  build with MSVC.
- **Transcription**: the shared pipeline of `steno-audio-common` (Silero VAD, Parakeet v3,
  Canary for retranscription, pyannote diarization), with sherpa-onnx linked statically.

## Not yet

- **Calendar** (`calendar_events` answers an empty list).
- **Call titles from UI Automation**: a browser's title is its active tab only, so a Meet tab
  behind another tab gives no title.

## Build

```sh
make sidecar      # Git Bash: builds and copies to app/src-tauri/binaries/steno-audio-<triple>.exe
```

By hand: `RUSTFLAGS="-C target-feature=+crt-static" cargo build --release -p steno-audio-windows
--target x86_64-pc-windows-msvc`. The static C runtime is required by sherpa-onnx's Windows
library; `--target` keeps the flag off build scripts and the rest of the workspace. On macOS and
Linux the crate builds a binary that only says it is for Windows, and its pure logic (sample
conversion, root processes, call detection and titles, silence fallback, endpoint types, privacy
values, messages) is
tested there too.

## Checking capture on a real machine

```sh
steno-audio --list-devices
steno-audio --list-audio-processes --apps teams,meet   # root processes, playing sessions and their peak
steno-audio --list-calls                  # processes recording a microphone, apps in a call, their windows and title
steno-audio --spike-record 30 C:\Temp\steno --apps teams   # me.wav and them.wav, levels every second
```

## Environment variables

| Variable | Effect |
|---|---|
| `STENO_TAP_MODE=global` | captures everything the default output plays, instead of the call apps |
| `STENO_AEC=0` / `STENO_AEC=1` | echo cancellation off / on whatever the output |
| `STENO_VAD=energy` | energy VAD instead of Silero |
| `STENO_MODELS_DIR=<dir>` | models folder |
| `STENO_PRELOAD_MODELS=1` | loads the transcription model at launch |
| `STENO_MODELS_OFFLINE=1` | never downloads a model (tests) |
| `STENO_AUDIO_DEBUG=1` | detailed logs on stderr |

## Layout

`controller.rs` (protocol loop), `session.rs` (streams of a capture, around
`steno_audio_common::session`), `stream.rs` (one WASAPI capture thread), `devices.rs` (endpoints,
notifications, meters), `processes.rs` (Toolhelp snapshot), `privacy_settings.rs` (registry),
`window_titles.rs` (top-level windows), `tools.rs` (command-line diagnostics); pure, tested
everywhere: `convert.rs`, `targets.rs`, `calls.rs`, `fallback.rs`, `endpoints.rs`, `privacy.rs`,
`messages.rs`.
