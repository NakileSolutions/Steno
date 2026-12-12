<p align="center"><img src="app/src-tauri/icons/128x128.png" width="96" alt=""></p>

> [!IMPORTANT]
> **Sténo has moved to [GetSteno/Steno](https://github.com/GetSteno/Steno).** This repository is
> archived at version 1.0.1, which moves installed apps to the new repository: issues, pull
> requests and new versions are over there.

# Sténo

*English · [Français](README.fr.md)*

**A meeting assistant that runs on your Mac or Linux computer (Debian, Ubuntu).** Sténo
transcribes your calls (Teams, Slack, Zoom, Webex, Discord, FaceTime, Google Meet…) and your
in-person meetings, writes the summary, and answers your spoken questions by searching your code,
Jira, Confluence or Datadog. It uses the AI agent you already have (Claude Code, Codex, Gemini
CLI, OpenCode…), with your own subscription, or a local model that works offline. Audio and
transcription never leave your computer, and **Sténo never publishes anything**: it reads, you
publish.

*One-minute tour:*

https://github.com/user-attachments/assets/9541ed06-d9bd-410f-96b4-951504dd28b7

![Meeting summary](docs/screenshots/en/meeting-summary-light.png)

## Where does my data go?

| What | Where |
|---|---|
| Audio capture and transcription | On your computer, always. |
| Meetings, summaries, search, backups | On your computer (SQLite). No Sténo server, no account, no telemetry. |
| Summary, spoken questions, links with your code and tools | The AI agent you choose: your agent CLI (Claude Code, Codex, Gemini CLI…), which sends text to its vendor under its terms, or the **local AI**, which sends nothing. Only text, never audio. |
| Confidential meetings and asides | Sténo never sends them to an AI that leaves your computer (agents that can read your disk: see [Privacy](#privacy)). |

Recording a meeting may require the participants' consent, depending on your country: Sténo
offers a message to paste into the call chat. Details in [Privacy](#privacy) and
[`SECURITY.md`](SECURITY.md).

## Features

- **Manual listening**: nothing is recorded without your action. When a call starts in a
  video-conferencing app, Sténo offers to listen; you start from the menu bar, ⌃⌥S (Ctrl+Alt+S
  on Linux) or the window. Stop with one click, the shortcut, or your voice ("*Hey Sténo, stop
  listening*"): listening ends at once. Sténo then offers to add context and documents, and to
  write the summary now or later; its window comes to the front when you stopped from elsewhere
  (menu bar, island, shortcut, voice). It can be turned off, and a confidential meeting does not
  show it. Stopped by mistake? "Resume listening", in that window or on the meeting's page, goes
  on with the same meeting, for 15 minutes after the stop and as long as no other one started.
- **Live transcription** on your computer, with your voice ("Me", microphone) kept apart from
  the others' (audio of the call app). Pause, mute the mic in Sténo, delete a sentence, filter
  out sentences hallucinated from noise. Your vocabulary fixes the spelling of service, team and
  product names, and spelled-out acronyms are written as such ("p d f" → "PDF", "plan b" → "plan B").
- **Island** (macOS): while listening, a small black island at the top centre of the screen,
  merged with the camera notch (a pill below the menu bar on screens without one), shows that
  Sténo is listening and for how long. On hover: the latest
  sentences (a click opens the live transcript), Stop and Ask Sténo. Hidden while the Sténo window is in front, never any text during
  an aside or a confidential meeting; it can be turned off in Settings → Audio.
- **In-person meetings**: everything goes through the computer's microphone; speakers are told
  apart at the end of the meeting.
- **End-of-meeting re-transcription** with a more accurate model and a fixed language (the
  interface language by default): no more French/English mix from the live pass.
- **Speakers**: identified at the end of the meeting ("Speaker 1, 2…"), and renamable.
- **Import a recording**: an audio or video file (WAV, MP3, M4A/AAC, MP4/MOV, OGG/Opus, FLAC…)
  becomes a meeting: "Import a recording…" in the Meetings window, or drop the file on it, or
  `steno import <file>`. Title, date, project, confidentiality and context are asked first;
  transcription runs on your computer in the project's language (otherwise the settings'), with
  speakers told apart, and can be cancelled. Not while a meeting is being listened to: import
  once listening has stopped. Starting to listen cancels an import in progress (a live meeting
  cannot be redone, an import can): Sténo says so, and you start it again after the meeting. The file is neither copied nor changed, and no summary is written
  until you ask. On Linux, Opus and a few other codecs need `ffmpeg` (`sudo apt install ffmpeg`;
  the package does not install it). On macOS, FLAC in Ogg and WebM/Matroska are not supported.
- **Play a meeting back** (optional, off by default): turn on "Keep the meeting audio" before or
  while listening (or for every new meeting in Settings → Privacy), then click a sentence of the
  transcript to hear it: play/pause, ±5 s, speed. One compact track (your mic and the call mixed,
  about 11 MB per hour), asides cut out, kept on this computer only: never in an export, a
  `.steno` file, the MCP server or a summary, and never for a confidential meeting. "Delete the
  audio" on the meeting's page; it also goes with the meeting and with the transcript retention.
  Sentences received in a merged `.steno` file have no audio. Tell the participants the meeting
  is recorded.
- **Voice commands**: "*Hey Sténo, search Datadog errors on ms-booking since yesterday*",
  recognized even mid-sentence, in French or English, or as an aside (hold ⌃⌥Space; on Linux,
  Ctrl+Alt+Space toggles). Short answer as a notification, full sourced answer in the app.
  With Claude Code, the agent can rely on **your skills** (Jira, Datadog, code…), always
  read-only.
- **Summary**: decisions, actions (who / what / when), open questions, technical points, your
  notes. Asides never appear in it.
- **Notepad during the meeting**: type notes on the Live screen while Sténo listens (or in the
  island on macOS). Each line is placed on the transcript's timeline and saved as you type;
  "Mark this moment" (⌘⇧M on the Live screen, ⌃⌥M anywhere) adds a line without typing. The
  summary follows your headings and lists, gives your notes more weight and quotes the passage
  each one relates to under "My notes". Notes typed during an aside stay out of it. They are
  in the Markdown and PDF exports, `.steno` files (with the transcript) and search.
- **Local AI for the summaries** (optional, supported in 1.0; the measurements are in
  [`docs/local-model.md`](docs/local-model.md)): a model that runs on your computer writes the
  summaries, offline and without a subscription. Settings → AI agent → Local AI lists
  a catalogue of models (fast, balanced, best quality) with their download size, the memory
  they need, their languages and license, and which ones this computer can run with an
  estimated time per meeting; download the one you want (nothing is downloaded at install
  time), delete it any time. It only writes summaries: as the default agent, questions,
  correlation, action checks, project status and meeting preparation are greyed out (choose an
  AI agent for "Searches" and "Notes" to keep them). It runs after the meeting, at a lower
  priority than transcription.
- **Context and documents**: free text and attached documents (PDF, Excel, CSV, Word,
  Markdown…; not encrypted PDFs) to steer the summary; an "⚠️ Important changes" section flags
  whatever contradicts the context. The summary is written when you ask for it. Settings →
  Summaries can write it on its own instead, immediately or after a delay that leaves time to
  add them.
- **Meeting preparation**: upcoming meetings (planned in Sténo or read from the calendar:
  macOS Calendar; on Linux, GNOME Calendar / Evolution, Google or Microsoft 365 online
  accounts, or `.ics` files and URLs), invited participants to name the speakers, and
  AI-guided preparation (a few questions, then a written context). Starting to listen at the
  planned time picks up the prepared meeting.
- **Projects**: group meetings by hand (a weekly committee, a client follow-up…) and find their
  meetings, summaries, pending actions and decisions in one place. Each project has a base
  context (text and reference documents) and a summary format used for each of its meetings;
  pick the project when you start listening (Sténo preselects the likely one; menu bar panel and
  ⌘K too) or later, and filter meetings and actions by project.
  Recurring meetings already in your history are suggested as projects, to review before anything
  is attached. A project can set its meetings' language (an English-speaking client, for
  example): transcription, re-transcription and summary. Each summary of a project starts with
  "Since last time": what happened to the actions and questions the previous meetings left open
  (an action restated in the meeting is not duplicated). Regenerating a summary keeps your
  progress on its actions: the ones ticked done (even reworded), the ones you noted while listening,
  and a due date a later meeting moved. A project can also narrow Sténo's
  settings for its meetings: readable folders and connectors, correlation, a shorter transcript
  retention, or make them all confidential. It can also use another agent, model or reasoning
  level per use (searches, summary, notes). A project can be exported as a TOML template and
  imported on another computer or by a teammate (no repositories, connectors or documents; the
  import never changes which agent is used), and a whole project can be exported as one Markdown document
  (context, status, actions, decisions and every summary). Two projects can be merged into one (a confidential one only into
  another confidential one), and Search can be limited to
  one project (the question to the AI too). While listening in a project's meeting, "*Hey Sténo,
  where are we on the slot lock action?*" answers from the project's open actions (with the
  agent's checks), standing decisions and status.
  The agent can check a project's pending actions, read-only, in its repositories and
  connectors: for each one it suggests a status with its evidence (a merged change, a closed
  ticket…), and you confirm or dismiss it. Sténo never closes an action by itself.
  On request, the agent also writes a project status (where it stands, points of attention,
  next steps), kept up to date after each new summary and forgotten when one of its meetings is
  made confidential, deleted or moved (until the next summary). That meeting's open actions and
  decisions are no longer sent either; what the saved summaries of other meetings already say stays
  in them unless you regenerate them, and a due date it gave to another meeting's action stays too. The agent may also suggest an update of the base
  context, which only applies if you accept it. When a meeting takes a decision that replaces an
  earlier one of the project, the summary says so and the old decision shows as replaced (you
  can say it still stands). A recurring calendar meeting's series can be linked to a project:
  its next occurrences join it on their own. A new project's base context can be prepared with
  a few questions
  (goal, people, deadlines, vocabulary, points of attention). Before a meeting, the project page
  and the preparation of a planned meeting show a brief: open actions (overdue first, with the
  agent's checks), what the last meeting decided and the questions it left open. When listening
  starts in a project's meeting, a notification reminds you of its overdue actions. The project
  page also takes questions to the AI about its meetings only ("what did we decide about the
  export?").
- **Output formats**: standard, daily, client meeting, workshop, decision meeting, summary
  email, Slack/Teams message, and your own formats saved on your computer, written by hand or
  derived from a summary you like. A recurring meeting reuses the format chosen last time.
- **Correlation** (off, on demand or automatic): the summary is cross-checked against your
  repositories and connectors.
- **AI quota used up**: when your plan's limit is reached, the summary (and correlation, project
  status, action check) is not lost: it waits, still "in preparation", and is tried again on its
  own at the reset time the agent gives (else after 15 min, 30 min, 1 h, then every 2 h), with a
  clear notification and "Try again now" on the meeting page. A question asked during a meeting
  fails at once with a clear message. The transcript stays on your computer, and nothing is sent to
  another agent behind your back: the meeting page offers "Use Codex for this summary" among your
  other installed agents (this time only), and Settings → AI agent → "Backup agent when the quota
  is used up" (off by default) hands such jobs to the agent you pick. Never for a confidential
  meeting or project, and always under the same read-only policy.
- **Exports**: formatted copy for Teams/Slack/email, Markdown, PDF, `.txt` transcript,
  `.srt` / `.vtt` subtitles, and a `.steno` file for another Sténo user (below).
- **Extracts**: keep just the important moment of a meeting. In the transcript, "Choose a
  passage" puts a checkbox on each sentence (Space ticks one, Shift+Space every sentence since the
  last one ticked, Escape leaves); type an optional title or comment and "Save as an extract". A
  marked moment of the notepad becomes one too (its button in the Notes tab: the sentences said
  30 s before and after it, its label as the title). Asides can never be chosen. Extracts are
  listed above the transcript and in the project's "Extracts" tab, and Search finds them by title.
  Each one can be copied or saved as text with its context line ("Weekly committee, 12 March 2026,
  10:42–10:44"), as Markdown, or as a `.steno` file (a short meeting holding only its sentences,
  optionally protected by a password; the recipient opens it like any meeting file), renamed or
  deleted. When the meeting's audio is kept on this computer, "Export the audio…" also saves the
  passage as a short audio file (`.m4a` on macOS, `.ogg` on Linux), only when you ask and where
  you choose: asides are never in it, and it is never put in the `.steno` file. An extract points
  at its sentences rather than copying them: a retranscribed sentence
  or a renamed speaker shows in it. Deleting a meeting or making it confidential deletes its
  extracts, and a confidential meeting has none. Nothing is sent anywhere: you pass the text or
  the file on yourself.
- **Share a meeting with another Sténo user**: in a meeting's export menu, "Share as a Sténo
  file…" asks whether the transcript goes in, then saves a `.steno` file (summary with its https
  links to code and tools, decisions, actions with their checks, participants' names and, when
  asked, the transcript without asides). Optionally, "Protect with a password" encrypts the file
  (8 characters at least; it cannot be recovered: give it to the recipient another way than the
  file). The recipient double-clicks it (macOS and Linux, also
  while Sténo is running) or uses Meetings → "Open a Sténo file…" (and types the password of a
  protected file): a window shows what it holds
  (title, date, sender's name as they typed it, counts, transcript or not) and offers a new meeting
  (project, confidential or not) or "Merge with an existing meeting": your meeting at the same time
  is preselected, or you pick one of your recent meetings (search by title). A merge puts both
  transcripts together in time order without the sentences heard on both sides (yours are kept),
  adds the decisions, actions and links you do not have yet, removes nothing, keeps your meeting's
  title, project and confidentiality, then writes a new summary as "Regenerate" does (only with the
  local AI for a confidential meeting). Nothing is written before "Import" or "Merge". A file already
  imported or merged opens its meeting; a newer export of it offers the update (for a merged file:
  only its new content is added). Same from the command line: `steno
  export <id> --format steno [--transcript] [--password-file <file>]`, `steno import <file>.steno
  [--update] [--merge-into <meeting id>] [--password-file <file>]` (the password on the file's first
  line, never on the command line). Never a confidential meeting; nothing is sent anywhere, you pass
  the file on yourself.
- **Share a whole project**: on a project's page, "Share the project (Sténo file)…" saves one
  `.steno` file with the project's template (base context, format, language, settings; no
  repositories, connectors or documents) and its meetings as above, transcripts included when
  asked, optionally protected by a password. Confidential meetings are left out and named before
  the file is written; a confidential project cannot be shared. The recipient opens it like a
  meeting file: a window shows the project, its meetings (those already there marked), the sender,
  and lets them create a new project (its template never widens their own settings) or add the
  meetings to an existing one, confidential or not. A meeting already there is not duplicated; a
  newer export of it is offered as an update; a second file of the same project goes to the
  project it went to the first time. A project file goes into a new or an existing project; its
  meetings are not merged one by one into existing meetings (only a meeting file is). Command line:
  `steno export-project <id> [--transcript] [--password-file <file>] [--out <dir>]`, and `steno
  import` for both kinds of file.
- **Select several meetings or projects to share or delete them at once**: a checkbox on each row
  of the Meetings and Projects lists, "Select all" for the rows shown (after search and filters),
  Escape to clear. "Share…" saves one `.steno` file per meeting (or per project, with its
  meetings), all in one `.zip`: you choose once whether the transcripts go in, and may set one
  password for all the files; confidential, planned or live meetings and confidential projects are
  left out and named before the archive is written. The recipient opens the `.zip` with Meetings →
  "Open a Sténo file…": one window lists every meeting or project it holds (those already there
  marked) and imports the new ones in one click, the meetings into one project of their choice or
  none, each project into a new one or the one it went to before. Merging stays a one-file action.
  Double-clicking a `.zip` opens your system's archive tool; each `.steno` file it holds also opens
  on its own. "Delete…": one confirmation says how many will be deleted and names, with the
  reason, those left out: a meeting being listened to or still to come; for projects, the same
  choice as for one (keep their meetings, without a project, or delete them too: you then type how
  many meetings will be deleted, as you type a project's name to delete it with its meetings), and
  a project with a meeting being listened to is left out when its meetings would be deleted. Same
  from the command line: `steno export-selection --meetings <id>… | --projects <id>… --out <dir>
  [--transcript] [--password-file <file>]`, `steno import <file>.zip`, `steno meetings delete <id>…
  [--yes]`.
- **History**: full-text search, decisions and actions, natural-language questions, and a
  read-only MCP server (`steno mcp`) for your agents, which also exposes projects (status, open
  actions with their checks, standing decisions) and your extracts, and filters every tool by
  project.
- **Sténo in your agent**: a skill and the MCP server installed in one click in Claude Code,
  Codex… ("*rewrite yesterday's summary as a client email*", "*what are my open actions?*",
  "*where does project Orion stand?*", "*stick to project Orion*").
- UI and summaries in **English or French** (follows the system automatically); light, dark or
  automatic appearance, in thirteen themes that colour the whole window, sidebar included
  (Sténo, Ocean, Lagoon, Forest, Olive, Sand, Terracotta, Peony, Dusk, Amethyst,
  Graphite, High contrast, Midnight), each in a light and a dark version checked to keep
  readable contrast (WCAG AA; AAA for High contrast). Thirteen app icons to choose from, or the
  one matching the theme (Settings → Profile): in the Dock on macOS while Sténo is open, on its
  windows on Linux (depending on the desktop; GNOME on Wayland keeps the original icon).

## Requirements

**Everywhere**
- At least one agent CLI installed and signed in: `claude`, `codex`, `gemini`, `opencode`…
  Using Claude or ChatGPT in a browser or their desktop app is not enough: see
  [Never used Claude Code or Codex?](#never-used-claude-code-or-codex).
  Claude Code and Codex are supported: checked end to end on a real install. Gemini CLI, OpenCode
  and Grok Build are marked "Experimental" in Settings, and their read-only behaviour is not
  guaranteed. Antigravity is experimental too and **can write files** on your computer despite
  Sténo's read-only settings: Sténo warns when you choose it
  ([`docs/adapters.md`](docs/adapters.md)).
- About 2 GB of disk space for the audio models.
- Optional local AI for the summaries: 2 to 8 GB more for the model you download, and 8 to
  18 GB of memory depending on the model. An Apple Silicon Mac writes a summary in a few
  minutes; on Linux it runs on the processor (one with AVX2, 2013 or later) and takes longer
  (`steno doctor` gives an estimate).

**macOS**: macOS 14.2 or later. The prebuilt release is for Apple Silicon; an Intel Mac builds
from source (untested).

**Linux** (Ubuntu 22.04+, Debian 12+): a desktop with PipeWire (and `pipewire-pulse`, present
by default on recent Ubuntu and Debian) or PulseAudio. A recent 4-core processor is enough:
transcription runs on the CPU (about ten times faster than real time). The prebuilt `.deb` is
for amd64 and runs on every version listed (glibc 2.35 or later); arm64 builds from source.

**Prebuilt release only**: `curl` and `ssh-keygen` (OpenSSH, to verify the download), both
present on macOS, Debian and Ubuntu; if `ssh-keygen` is missing: `sudo apt install openssh-client`.
No GitHub account needed.

**Building from source only**:
- macOS: the Xcode developer tools (`xcode-select --install`, Swift 5.10+);
- Linux: the build packages, installed by `make deps` (`build-essential`, `meson`, `clang`,
  `libwebkit2gtk-4.1-dev`, `libpulse-dev`…). Ubuntu 22.04's `meson` is too old (0.63 or later
  is needed): also run `pipx install meson`;
- both: stable Rust 1.94 or newer (`rustup`), Node 26.13.1 or newer (to build the interface)
  and CMake (it builds llama.cpp for the local AI; `brew install cmake` on macOS, in
  `make deps` on Linux).

## Installation

### Never used Claude Code or Codex?

Sténo needs the **command-line** version of your AI agent, installed and signed in on your
computer. If you only know Claude or ChatGPT from the browser or their desktop app, let that app
walk you through it: paste this message into it.

```text
Help me install Sténo on my computer. Read this guide and follow it step by step:
https://raw.githubusercontent.com/NakileSolutions/Steno/main/docs/install-with-an-ai-assistant.md
```

The guide ([docs/install-with-an-ai-assistant.md](docs/install-with-an-ai-assistant.md)) tells
the assistant how to check your computer, install and sign in to the agent's CLI (Claude Code,
Codex or Gemini CLI), install Sténo and go through its first launch, one step at a time.

### Prebuilt release (Apple Silicon Mac, Debian / Ubuntu amd64)

No Rust, Node or Xcode needed: the install script downloads the latest release and checks its
signature: the package's SHA-256 must be listed in the release's `SHA256SUMS`, signed with the
release key (`ssh-keygen`). The maintainer signs each release on their own computer, after
checking that every package was built by this repository's Release workflow from the matching
tag (GitHub artifact attestation). It then installs it:
- on macOS, it signs the app on your Mac with the local "Steno Local Signing 2" identity, so
  permissions are kept across updates (macOS asks to let `codesign` use the key: choose
  "Allow", not "Always Allow");
- on Linux, it installs the `.deb` with `apt`.

```bash
curl -fsSL https://getsteno.app/install -o install.sh && sh install.sh
```

`https://getsteno.app/install` redirects to the `install.sh` attached to the latest release
(<https://github.com/NakileSolutions/Steno/releases/latest/download/install.sh>, which you can use directly).
It is [`scripts/install.sh`](scripts/install.sh) as in the release's signed tag, listed in its
signed `SHA256SUMS`: read it before running it if you like. A given version:
`sh install.sh 0.4.1`.

What it installs: on macOS, `/Applications/Steno.app` (`APP_DIR=…` to change it) and the CLI
`~/.local/bin/steno` (`BIN_DIR=…`), then the speech models; on Linux, the `steno` package
(app, CLI, desktop entry), then the speech models (about 700 MB, once). Then launch Sténo and
run `steno doctor`. With the `.deb` alone (`apt install`), the models are downloaded at the first
meeting, which says so and transcribes once they are ready; `steno-audio --prefetch-models`
downloads them beforehand.

To build from source instead (contributors, Intel Macs, other Linux systems), follow the
sections below.

### Step by step, for scripts and AI agents

Exact commands, with a check after each step. Every failure message says what is missing and
how to install it.

1. **Prerequisites** (prebuilt release):
   ```bash
   uname -sm                  # expected: "Darwin arm64" or "Linux x86_64"
   sw_vers -productVersion    # macOS only: 14.2 or later
   command -v curl ssh-keygen # both must be found
   ```
   Missing `ssh-keygen` (Debian / Ubuntu): `sudo apt install openssh-client`.
2. **Install** (non-interactive except for `sudo` on Linux):
   ```bash
   curl -fsSL https://getsteno.app/install -o install.sh && sh install.sh
   ```
   Success ends with `✅ Sténo X.Y.Z is installed`. A failed signature check installs nothing.
   On macOS, an ending with `⚠️  Sténo X.Y.Z is installed, but its audio component (steno-audio) could not start` means recording will not work: run `~/.local/bin/steno doctor`.
3. **Check**:
   ```bash
   ~/.local/bin/steno --version   # macOS (Linux: steno --version)
   ~/.local/bin/steno doctor      # what is still missing (agent, permissions, models…)
   ```
   If `steno` is not found on macOS, add `~/.local/bin` to `PATH`.
4. **First launch**: open Sténo (macOS: `open /Applications/Steno.app`). The setup assistant
   asks for the macOS permissions (microphone, system audio): only the user can grant them,
   in the dialogs macOS shows.

If the machine has no prebuilt package (Intel Mac, arm64 Linux, another distribution), build
from source instead: `git clone https://github.com/NakileSolutions/Steno.git steno && cd steno`,
then `make deps` (Linux only) and `make install`. `make install` checks its prerequisites first
and says how to install any that are missing.

| Message | Fix |
|---|---|
| `ssh-keygen is needed` | `sudo apt install openssh-client`, then run again |
| `predates signed releases` | a version released before signed checksums: install a recent one, or `brew install gh` / `sudo apt install gh` |
| `verification failed` | nothing was installed; try again later, report it if it persists |
| `prebuilt packages are for Apple Silicon Macs only` / `for amd64 only` | build from source |
| `The Xcode developer tools are missing` | `xcode-select --install`, then run again |
| `Node.js … is too old` / `Node.js 26 is missing` | `brew install node@26` / `nvm install 26` |
| `Rust is missing` | `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \| sh`, new terminal |
| `Missing: … Install the build packages: make deps` | `make deps` |

### macOS

```bash
git clone https://github.com/NakileSolutions/Steno.git steno && cd steno
make install     # builds the audio sidecar, the UI and the app, signs locally,
                 # installs /Applications/Steno.app and the CLI ~/.local/bin/steno,
                 # downloads the audio models
open /Applications/Steno.app
```

The app is built on your Mac, without an Apple developer account: macOS does not block it
since it was not downloaded. It is signed with a local certificate created once in your
keychain ("Steno Local Signing 2"), so that macOS permissions (microphone, system audio…) are
kept from one update to the next. At each install, macOS asks to let `codesign` use that key:
choose "Allow", not "Always Allow" (see `SECURITY.md`). To install it elsewhere:
`make install APP_DIR=~/Applications`.

On first launch, the assistant walks you through: macOS permissions (microphone, system audio,
optional accessibility) or, on Linux, a sound and shortcut check; choosing and testing the
agent; readable repositories; connectors; wake word and voice test. Command-line equivalent:
`steno init`. Diagnostics at any time: `steno doctor`.

### Linux (Debian, Ubuntu)

```bash
git clone https://github.com/NakileSolutions/Steno.git steno && cd steno
make deps        # build packages (once, asks for sudo)
make install     # builds the audio sidecar, the UI and the app, installs into ~/.local
                 # (app, "Sténo" desktop entry, CLI ~/.local/bin/steno),
                 # downloads the audio models (≈ 700 MB)
```

Launch "Sténo" from your applications. Nothing is installed outside your home folder
(`~/.local/lib/steno`, `~/.local/share/applications`, `~/.local/bin`); data goes to
`~/.local/share/Steno` and models to `~/.local/share/Steno/models`. There is no system
permission to grant: the microphone and the audio of video-conferencing apps go through your
session's sound server.

Debian package instead: `make deb` produces `target/release/bundle/deb/Steno_<version>_*.deb`
(`sudo apt install ./target/release/bundle/deb/*.deb`); the models are then downloaded on
first launch. Use one or the other: `make install` stops when the `steno` package is installed
(two "Sténo" entries in the menu, and `~/.local/bin/steno` would hide the packaged CLI). Remove
the package first (`sudo apt remove steno`; your data in `~/.local/share/Steno` is kept), or run
`make install FORCE=1`. Installing the package with `scripts/install.sh` removes a previous
build from source.

Linux specifics:
- **Video-conferencing apps**: the unofficial Teams client (Teams for Linux), Slack, Zoom,
  Webex, Discord (.deb, Snap or Flatpak packages); Teams and Meet in a browser through the
  "Browser" entry. Sténo captures the audio of the call app only, not other apps.
- **Global shortcuts**: they work under X11. Under Wayland (Ubuntu's default session), create
  them in Settings › Keyboard › Custom Shortcuts with the commands Sténo shows
  (`steno-app --toggle`, `--aside`, `--note`, `--mark`). The tray icon menu and the desktop entry also
  offer these actions.
- **Status bar**: under GNOME, Sténo's icon needs the "AppIndicator" extension (installed by
  default on Ubuntu). The icon, white on a dark outline, reads on dark and light panels (KDE
  Plasma, Xfce, MATE…); a red dot on it shows that Sténo is listening.
- **Call title**: read from X11 windows (Electron apps often go through XWayland); otherwise
  the meeting takes the calendar title or a dated title.
- **Calendar**: GNOME Calendar / Evolution (online accounts included) is read automatically.
  Other calendars: one `.ics` URL or file per line in `~/.local/share/Steno/calendars.txt`
  (for example a Google calendar's "secret address in iCal format", or a published Outlook
  calendar). Addresses must start with `https://` (or `webcal://`): a plain `http://` address
  would send the secret link unencrypted, so it is ignored, with a warning in the log; an
  `https://` address that redirects to `http://` is refused the same way. Sténo
  reads the first 100 entries, and leaves out a calendar over 64 MB. Addresses are fetched
  in the background: one that does not answer keeps its last copy and never delays the others.
- **Languages**: the end-of-meeting re-transcription (Canary 180M Flash on Linux) works in
  French, English, Spanish and German. In another language, chosen in Settings or by a project,
  the meeting keeps its live transcript; the summary still follows the project's language.
- **Speakers**: echo cancellation (WebRTC) removes the participants' voices from your mic when
  sound plays through speakers; it turns itself off with a headset.
- **Old Word `.doc` files** (context documents) need `antiword` or `catdoc`. The `.deb`
  recommends `catdoc`, which `apt` installs by default; otherwise run `sudo apt install catdoc`.
  `.docx`, `.odt`, PDF and spreadsheets work out of the box.

### After installation

**Updates**: Sténo checks GitHub for a new published version and shows it in the sidebar.
"Install" (Settings → Updates) then works in one of two ways, and you only need to restart:
- if you built Sténo from source, it moves your sources to the published version and runs
  `make install` again, at low priority (`nice`, and the idle disk class on Linux) so that a
  meeting starting during the build is not slowed down;
- if you installed the prebuilt release, it downloads the new one, verifies its signature
  and installs it. On a Mac the app is signed again with your local
  identity; on Linux, `pkexec` asks for your password.

Installation can be automatic (outside meetings). By hand: `git pull && make install`,
`sh install.sh`, or `steno update --install`.

**Switching from a build from source to the prebuilt release**: when your sources cannot be
updated (local changes, another branch, a missing build tool), Settings → Updates offers to
install the prebuilt version instead, after you confirm (`steno update --install --prebuilt`
from the command line). You can also run the install command above at any time. Later updates
then use the prebuilt release. Your meetings and settings are kept; on a Mac the app keeps the
same signing identity, so its permissions too. On Linux, the install script removes the old
build from `~/.local` (`lib/steno`, `bin/steno`, `bin/steno-app`, the desktop entry), so the
menu does not show Sténo twice.

**Starting at login**: the first-launch assistant asks whether Sténo opens at login (ticked by
default); change it at any time in Settings → Profile → At login. Sténo then starts in the menu
bar (status bar on Linux), without a window, and does not listen until you start listening. The
system entry is `~/Library/LaunchAgents/Steno.plist` on macOS and
`~/.config/autostart/Steno.desktop` on Linux.

**Uninstalling**: first untick Settings → Profile → At login, which removes that entry (removing
the app leaves it behind). If you added Sténo to your agent (`steno skill install`, or Settings),
run `steno skill uninstall`: it removes the skill from `~/.claude/skills/steno` and
`~/.agents/skills/steno`, and the `steno` MCP server from Claude Code, Codex and Gemini CLI,
which would otherwise keep starting a server that is gone (OpenCode: remove it from its
configuration by hand). Then quit Sténo and remove it: on macOS, `/Applications/Steno.app` and
`~/.local/bin/steno`; on Linux, `sudo apt remove steno` for the prebuilt package, or for a build
from source `~/.local/lib/steno`, `~/.local/bin/steno`, `~/.local/bin/steno-app`,
`~/.local/share/applications/steno.desktop`, `~/.local/share/mime/packages/steno.xml` and the
`steno.png` icons in `~/.local/share/icons/hicolor/*/apps/`. From a clone of the sources,
`make uninstall` does both steps (the skill, then those files). If the app is already gone,
delete the login entry by hand: `rm ~/Library/LaunchAgents/Steno.plist` (macOS) or
`rm ~/.config/autostart/Steno.desktop` (Linux). Your meetings, settings and speech models stay in
`~/Library/Application Support/Steno/` and `~/.local/share/Steno/` (macOS) or
`~/.local/share/Steno/` (Linux): delete them too to erase everything, with the cache
(`~/Library/Caches/Steno` on macOS, `~/.cache/Steno` on Linux). On macOS, the "Steno Local
Signing 2" identity stays in the login keychain (Keychain Access: delete it), and the permissions
you granted stay listed until `tccutil reset All app.getsteno.steno`.

**If Sténo cannot start** (its database cannot be opened: disk full, or a database written by a
newer version after going back to an older one), it says why in a message, then quits. In the
latter case your data is intact: install the newer version again rather than deleting `steno.db`. The
details are in `steno.log`, in `~/Library/Application Support/Steno/logs/` on macOS and
`~/.local/share/Steno/logs/` on Linux.

**Logs**: `steno.log` (the app) and `update.log` (updates) are in that `logs/` folder. They stay
bounded: when a file is over 10 MB, it is renamed to `steno.log.1` (or `update.log.1`), replacing
the previous one, at the next start of Sténo (at the next update for `update.log`). More detail
in the log (`RUST_LOG=debug`) and every other environment variable Sténo reads:
[`docs/environment-variables.md`](docs/environment-variables.md).

## Usage

| Where | What |
|---|---|
| Menu bar (status bar on Linux) | Start / stop listening, in-person meeting, pause, mute mic, latest answers, open Sténo |
| Window | Meetings (summary, transcript, requests, notes, context), Projects, Live, Search, Decisions & actions, Settings · zoom ⌘+ / ⌘− / ⌘0 (Linux: Ctrl) |
| Voice | "*Hey Sténo, search / check / take a note / summarize / cancel…*", "*Hey Sténo, stop listening*" (French or English; wake word and verbs are configurable) |
| Shortcuts | ⌃⌥S start/stop · ⌃⌥Space aside (hold) · ⌃⌥N quick note · ⌃⌥M mark this moment in the notes (Linux: Ctrl+Alt+…, or `steno-app --toggle / --aside / --note / --mark` bound in the desktop settings). A shortcut that cannot be registered (taken by another app, misspelled) is reported once by a notification and no longer shown in the menu |
| CLI | `steno ask "what did we decide about the export?"` · `steno export <id> [--format txt|srt|vtt]` · `steno export <id> --format steno [--transcript] [--password-file <file>] [--out <dir>]` · `steno export-project <id> [--transcript] [--password-file <file>] [--out <dir>]` · `steno import <file>.steno [--project <id>] [--confidential] [--update] [--password-file <file>]` · `steno import <file>.steno --merge-into <meeting id>` · `steno export-selection --meetings <id>… | --projects <id>… --out <dir> [--transcript] [--password-file <file>]` · `steno import <file>.zip [--project <id>] [--confidential] [--update] [--password-file <file>]` · `steno import <recording> [--title <title>] [--date <date>] [--project <id or name>] [--confidential] [--context <text>]` · `steno meetings delete <id>… [--yes]` · `steno doctor` · `steno mcp` · `steno skill install` · every command: [`docs/cli.md`](docs/cli.md) |

`steno ask` exits with 0 only when it printed an answer: 1 when there is none (agent failure,
request cancelled, timed out), 3 when the request is refused by design (confidential meeting or
project, local AI only, publishing outside), so `steno ask "…" > answer.md && …` stops there.

Give your agent read-only access to your meetings: `steno skill install` (or Settings →
Agent → "Sténo in your agent"). The skill is copied to `~/.claude/skills` and
`~/.agents/skills`, and the `steno` MCP server is registered in Claude Code, Codex and Gemini CLI;
running it again repairs a registration that still points to a former `steno` (after moving from
`make install` to the `.deb`, for instance). For OpenCode, add a local MCP server that runs
`steno mcp` to its configuration by hand ([docs/adapters.md](docs/adapters.md)).
`steno skill uninstall` removes the skill and the server again.

### Team settings

A team can share a starter configuration: transcription vocabulary, voice verbs, words that
keep a meeting out of correlation, excluded meeting titles, shorter retention. Start from
[`docs/team-settings.example.toml`](docs/team-settings.example.toml) (made-up values), or
export your own: Settings → Import / export → "Generate TOML", or
`steno settings export team-settings.toml`. Each member imports it from the same screen (choose
the file or paste it) or with `steno settings import team-settings.toml`; `steno settings show`
prints the result.

The file holds no path and no personal data. An import never changes your name, role, appearance, theme, app icon,
devices, shortcuts, export folder, custom agent command or chosen agents, nor your API key,
automatic update and consent reminder choices. Vocabulary, correlation exclusions and excluded
titles are added to yours, never removed; retention can only get shorter and tool-call budgets
only smaller; automatic correlation is never turned on; a call app the file adds comes disabled.
The interface language and the consent message are shared when the file has them. Full rules:
[`docs/contracts.md`](docs/contracts.md) §4.

## Privacy

- **Audio never leaves your computer.** Transcription runs locally. Temporary audio files are
  deleted once the meeting is processed: after the summary, written or failed, or as soon as a
  confidential meeting without a local summary ends (configurable retention, 0 days by default).
  The only audio kept longer is the one you asked to keep to play a meeting back (off by default,
  per meeting): one compact file per meeting in the `audio/` folder next to the database (mode
  600), without the asides, never for a confidential meeting (marking a meeting confidential
  deletes it), deleted with the meeting, by the transcript retention or with "Delete the audio".
  It is in no export, `.steno` file, MCP tool or prompt ([`docs/decisions.md`](docs/decisions.md), D-004).
- **Everything is stored locally**: database `~/Library/Application Support/Steno/steno.db` on
  macOS, `~/.local/share/Steno/steno.db` on Linux (mode 600). No Sténo server, no telemetry,
  no account. Every file and folder Sténo keeps, and the ones you can add to customise it:
  [`docs/files.md`](docs/files.md).
- **Delete everything** (Settings → Privacy) erases meetings, projects, saved repositories and
  connectors, backups and logs, and rewrites the database so no deleted text is left in it.
  Settings are kept; Claude Code and Codex sessions are cleaned, not the history of other agent
  CLIs (exact scope in [`SECURITY.md`](SECURITY.md)).
- **Backups** (full copies of the database, mode 600) sit in the `backups/` folder next to it:
  one per day of use, kept 7 days at most (less with a shorter transcript retention), and the
  last two taken before a database update. When you delete a meeting, or the retention deletes
  transcripts, Sténo replaces them within a minute with a fresh copy that no longer holds them.
  A backup that fails (full disk…) never stops the retention or the deletion of old audio; you
  get a notification (once a day) and `steno doctor` shows the cause.
- **Deleting a meeting** also removes the sessions Claude Code and Codex kept of it in their own
  history (`~/.claude/projects/`, `~/.codex/sessions/`); the other agents' history is not cleaned
  (see `SECURITY.md`).
- **Only text is sent, and only to the AI agent you chose**: when you ask, at the end of the
  meeting for the summary, and for correlation if you enable it. It is processed under that
  agent vendor's terms. With the **local AI**, the summary is written on your computer: nothing
  is sent at all. Its model is downloaded from Hugging Face only when you ask for it (checksum
  verified); it has no tool, no network access and runs in a separate process.
- **Confidential meeting** (or project): no AI call that leaves the computer, and it is left out
  of questions about past meetings and of `steno mcp`. With a local model downloaded, its summary
  is written on your computer by the local AI only (Settings → Privacy, « Local summary for
  confidential meetings », on by default; turn it off to keep no summary at all); never
  correlation, questions or automatic export. Meetings whose title contains "1:1", "RH", "entretien" or
  "perso" are never correlated (configurable). This covers what Sténo sends, not what an agent
  can read by itself: during a run for **another** meeting, Codex, OpenCode, Grok Build,
  Antigravity or a custom command can read Sténo's database on your disk, and text planted in
  that meeting could lead it to. If that matters, use Claude Code (and the local AI for
  summaries): see [`SECURITY.md`](SECURITY.md). Sténo shows a warning when you choose one of these
  agents, or Gemini CLI, whose reads it does not limit either; it never blocks the choice. Antigravity
  can also write files on your computer, whatever Sténo's read-only settings: Sténo warns when you
  choose it.
- **Excluded meetings** (Settings → Privacy): a meeting whose title contains one of these words
  is still transcribed, but made confidential, never sent to an AI that leaves the computer. The title is checked when
  the meeting starts and whenever it changes (call window, calendar event, rename); such a call
  also gets no "call detected" notification.
- **Automatic export** (Settings → Privacy, off by default): one Markdown file per summarized
  meeting, `<folder>/<meeting id>.md`. A meeting made confidential (directly or through its
  project) or deleted loses that file; other files in the folder are never touched.
  **Note vault format** (Obsidian and similar, off by default, in the same place): readable names
  that keep a short id, `2026-12-04 Weekly committee [a1b2c3].md`; a YAML header (`date`,
  `project`, `participants`, `tags`, `duration` in minutes, `steno_id`); optional `[[wikilinks]]`
  to the project and the participants; actions as tasks (`- [ ] who: what (due)`, `- [x]` once
  done); a decision that replaces an earlier one says so. Renaming a meeting or its project
  rewrites the file under its new name; a confidential or deleted meeting loses its file, found by
  the short id in its name (never a file whose header names another meeting). Switching the
  format rewrites the files already written. Headings follow the interface language.
- **Asides** (held shortcut) are excluded from the summary, the export, search, `steno mcp` and
  notifications.
- **The agent only reads** and does not receive the environment's API keys that would switch it
  from your subscription to API billing, unless explicitly enabled. Limiting its reads to the
  ticked repositories and the tool-call budget are enforced with Claude Code only (per-agent
  table in [`SECURITY.md`](SECURITY.md#the-agent-only-reads)).
- **Tell participants** the meeting is being transcribed: Sténo offers a message ready to paste
  into the call chat (in the interface language until you edit it). Depending on your country and context, their consent may be required
  (GDPR in Europe). The reminder shows on the Live screen and in the menu bar panel; hiding it in
  one hides it in the other for that meeting. A longer notice for invitations: [Telling participants](#telling-participants).

Details and vulnerability reporting: [`SECURITY.md`](SECURITY.md).

### Telling participants

Depending on your country and workplace, the people you transcribe may have to be told first
(GDPR in Europe). Two texts help, both in French and English:

- the **short message** for the call chat (Settings → Privacy → "Notify participants",
  editable), which the reminder copies at the start of each listening;
- the **detailed notice** below, for a meeting invitation: Settings → Privacy → "Copy the notice
  in French" / "Copy the notice in English" copies it with your own retention settings (the
  texts below use the defaults: temporary audio deleted after processing, transcripts kept until
  you delete them).

Adapt them to your situation (for example a contact address, or what happens with a confidential
meeting). They inform participants; they are not legal advice and do not replace your
organisation's rules.

```text
Notice: this meeting is transcribed

I use Sténo, a meeting assistant, to transcribe this meeting and prepare its minutes.

- Transcription runs on my computer: the audio never leaves it.
- Only text is sent, and only to the AI assistant I chose, to write the minutes.
- The temporary audio recording is deleted as soon as the meeting is processed. I keep a meeting’s audio only if I choose to be able to play it back; it then stays on my computer.
- The transcript and the minutes stay on my computer until I delete them.
- You can ask me not to transcribe you, or to delete this meeting’s transcript, minutes and audio: just tell me or write to me.
```

```text
Information : transcription de cette réunion

J’utilise Sténo, un assistant de réunion, pour transcrire cette réunion et en préparer le compte rendu.

- La transcription se fait sur mon ordinateur : l’audio ne le quitte jamais.
- Seul le texte est envoyé, et uniquement à l’assistant IA que j’ai choisi, pour rédiger le compte rendu.
- L’enregistrement audio temporaire est supprimé dès que la réunion est traitée. Je ne garde l’audio d’une réunion que si je choisis de pouvoir la réécouter ; il reste alors sur mon ordinateur.
- La transcription et le compte rendu restent sur mon ordinateur jusqu’à ce que je les supprime.
- Vous pouvez me demander de ne pas vous transcrire, ou de supprimer la transcription, le compte rendu et l’audio de cette réunion : il suffit de me le dire ou de m’écrire.
```

## Architecture

```
audio/StenoAudio/   Swift sidecar: Core Audio capture (process tap of the call app,
                     HAL microphone), Silero VAD, Parakeet v3 and Canary ASR (FluidAudio),
                     diarization → JSON lines
crates/steno-audio-linux/
                     Rust sidecar for Linux, same protocol: PulseAudio / PipeWire capture
                     (call app streams, microphone), WebRTC echo cancellation, Silero VAD,
                     Parakeet v3 and Canary ASR (sherpa-onnx), diarization, EDS calendar
crates/steno-audio-windows/
                     Rust sidecar for Windows (preview, not run on a real machine yet):
                     WASAPI capture (call app process trees, microphone), same pipeline
crates/steno-audio-common/
                     Rust: the system-independent part of these sidecars (protocol, models,
                     pipeline, filters, echo cancellation, WAV, recording import)
crates/steno-core/  Rust: SQLite (WAL + FTS5), job queue, wake word, echo filter,
                     agent adapters, read-only policy, summary, context
crates/steno-protocol/
                     Rust: wire types of the sidecar protocol, shared by the core and the
                     Linux sidecar
crates/steno-llm/   local AI helper (`steno-llm`, llama.cpp): writes summaries offline,
                     the JSON block constrained to its schema
crates/steno-cli/   `steno` CLI: ask, doctor, init, export, mcp, serve, replay, simulate
app/src-tauri/       Tauri 2 app (menu bar, notifications, global shortcuts)
app/ui/              Svelte 5 + Vite UI
agent/               the agent's instructions, playbooks and skill, read-only policy
fixtures/            45-minute synthetic meeting, fake agent CLIs and sidecar protocol golden files for tests
docs/                component contracts, agent adapters, spikes, handoff
```

## Development

```bash
make test        # Rust (unit, acceptance, perf), Swift (macOS), Vitest, Playwright
make serve       # UI + real core in the browser: the address it prints (http://127.0.0.1:4180/?backend=http&token=…)
make simulate    # replays the sample meeting through the whole pipeline (fake agent, .dev-home folder)
make dev         # app with hot reload, simulated sidecar, fake agent
cd app/ui && npm run dev   # the UI alone, with sample data
```

Component interfaces are described in [`docs/contracts.md`](docs/contracts.md), agent CLIs in
[`docs/adapters.md`](docs/adapters.md), the original plan in [`PLAN.md`](PLAN.md), the project
status in [`docs/HANDOFF.md`](docs/HANDOFF.md).

What Sténo 1.x keeps stable for your scripts and tools (`.steno` files, the MCP server's tools,
the `steno` CLI, team settings, exports) and what stays internal (the HTTP backend, the sidecar
protocol, the database schema): [`docs/contracts.md`, Compatibility](docs/contracts.md#compatibility).

## FAQ

**Why does the installer sign the app on my Mac?** Sténo has no Apple developer account, so the
app is not notarized and macOS would block a downloaded copy. The installer first checks the
package (its SHA-256 must be in the release's `SHA256SUMS`, signed with the release key once the
maintainer checked the package's GitHub artifact attestation), then signs it on your Mac with a
certificate created once in your keychain ("Steno Local Signing 2"), so macOS keeps the
microphone and system audio permissions across updates (if that certificate cannot be used, it
signs ad hoc and macOS asks for the permissions again after each update). See [Installation](#installation) and
[`SECURITY.md`](SECURITY.md).

**Does it join the call as a bot?** No. It listens to your computer: your microphone and the
call app's audio. Nobody in the call sees it, which is why Sténo offers a message to tell the
participants. It captures audio only, never the screen or video.

**Which speech models does it use?** Parakeet v3 and Canary, run on your computer (FluidAudio,
with Silero voice detection, on macOS; sherpa-onnx on Linux). They are downloaded once, at
installation.

**What does it cost?** Sténo is free (MIT). Summaries and questions use the subscription of the
agent CLI you already have, or the local AI, which costs nothing. Sténo does not pass the
environment's API keys to the agent, so it never switches it to API billing unless you allow it.

**Windows?** Not supported yet: the port is in progress. A Windows audio sidecar exists
(`crates/steno-audio-windows`: WASAPI capture of the call app and the microphone, the same speech
models, call detection and call titles, echo cancellation) but has not been run on a real
machine yet. What the port takes, with measurements of the speech models on Windows, is in
[`docs/spikes.md`, S6](docs/spikes.md#s6--windows-issue-946).

## Contributing

Contributions are welcome: open an issue to discuss before a large change, and run
`make test` before opening a pull request. The `main` branch only accepts pull requests with
green CI and **signed** commits (GPG or SSH). Code, commits, pull requests and technical docs
are in **English** (some older docs and comments are still being migrated from French).

How to contribute: [`CONTRIBUTING.md`](CONTRIBUTING.md). Project rules, including for coding
agents (Claude Code, Codex…): [`AGENTS.md`](AGENTS.md).
Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md).
Releasing a version: [`RELEASING.md`](RELEASING.md).

## Contributors

<a href="https://github.com/NakileSolutions/Steno/graphs/contributors">
  <img src="https://raw.githubusercontent.com/NakileSolutions/Steno/assets/contributors.svg" alt="Sténo contributors" />
</a>

## License

[MIT](LICENSE) © 2026 The Sténo contributors. Audio models and third-party libraries have their own
licenses: see [`NOTICE.md`](NOTICE.md).

---

<sub>Website: <a href="https://getsteno.app">getsteno.app</a></sub>
