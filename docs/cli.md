# `steno` command line

The `steno` CLI is installed with the app (`~/.local/bin/steno` on macOS and for a build from
source on Linux, in the `PATH` with the `.deb`). It works on the same database as the app, whether
the app is running or not. `steno --help` and `steno <command> --help` give the same list, with
each option's help.

Definitions: `crates/steno-cli/src/main.rs` (`enum Cmd`). Keep this page in step with it.

Results, the `steno init` wizard and error messages follow the interface language (Settings →
General, `profile.language`; the system language when it is "automatic" or before the first
launch). The `--help` texts are in English only, like this page. `steno mcp` answers the agent in
French whatever the language (tool descriptions and its errors).

## Questions and diagnostics

| Command | What it does |
|---|---|
| `steno ask "<question>"` | Answers a question about past meetings. Prints the full-text matches found in the history (on stderr), then the agent's answer (on stdout). |
| `steno ask "<question>" --no-ai` | The full-text matches only, no AI call. |
| `steno ask "<question>" --croisee [--meeting <id>]` | Cross search instead (code, Jira, Confluence, Datadog… through the agent's tools), optionally attached to a meeting. Not with `--no-ai`. |
| `steno ask … --timeout <seconds>` | How long to wait for the answer (300 by default). When the app is running, it answers the request and a timeout leaves it running there; otherwise the CLI runs it and cancels it on timeout. |
| `steno doctor [--live]` | Checks the installation: permissions, call apps, audio sidecar, agent, connectors, read-only policy, backups… and says how to fix each problem. `--live` really asks the agent to post outside, to check that it refuses (uses one agent call). |
| `steno init` | First-launch setup in the terminal, like the app's assistant. |
| `steno update [--install [--prebuilt]]` | Says whether a newer version is published. `--install` installs it (build from source: moves the sources to it and runs `make install`; prebuilt release: downloads and verifies it). `--prebuilt` replaces a build from source with the verified prebuilt release. Log: `logs/update.log` in the data folder. |

Exit status: `steno ask` exits with 0 only when it printed an answer, 1 when there is none (agent
failure, request cancelled, timed out), 3 when the request is refused by design (confidential
meeting or project, local AI only, publishing outside); `steno doctor` exits with 1 when a check
fails. A usage error exits with 2.

## Meetings

| Command | What it does |
|---|---|
| `steno meetings [--query <words>] [--limit <n>]` | Lists meetings, latest first (30 by default, 5,000 at most): start time, status, 🔒 for a confidential one, title, id. |
| `steno meetings delete <id>… [--yes]` | Deletes meetings (1,000 ids at most) with their transcript, summary, requests and notes. Prints what will be deleted and what is left out (a meeting being listened to or planned, an unknown id), then asks; `--yes` skips the question and is required without a terminal. |
| `steno export <id> [--format md\|txt\|srt\|vtt] [--out <dir>]` | Exports a meeting: the full summary in Markdown (`md`, the default, or `markdown`), or the transcript alone (`txt`, `srt` and `vtt` subtitles). On stdout, or as `<dir>/<id>.<ext>`. |
| `steno export --all --out <dir> [--format …]` | Exports every meeting into `<dir>`. |
| `steno export <id> --format steno [--transcript] [--password-file <file>] [--out <dir>]` | Saves `<id>.steno` (current folder by default) for another Sténo user. `--transcript` includes the transcript (never asides); `--password-file` encrypts the file with the password on the file's first line (8 to 1,024 characters), never typed on the command line. Never a confidential meeting. |
| `steno export-project <project id> [--transcript] [--password-file <file>] [--out <dir>]` | Saves a whole project as one `.steno` file: its template (no repositories, connectors or documents) and its meetings, confidential ones left out and named on stderr. |
| `steno export-selection --meetings <id>… \| --projects <id>… --out <dir> [--transcript] [--password-file <file>]` | Saves several meetings, or several projects, as one `.zip` of `.steno` files (500 ids at most). What cannot be shared (confidential, planned or live meetings, confidential projects) is left out and named on stderr. |
| `steno import <file>.steno [--project <id or name>] [--confidential] [--update] [--password-file <file>]` | Imports a meeting or project file. A meeting already there is left alone unless the file is a newer export of it and `--update` is given. A project file creates a new project, or adds its meetings to the one already imported from the same project, or to `--project`. |
| `steno import <file>.steno --merge-into <meeting id> [--password-file <file>]` | Merges a meeting file into one of your meetings: adds the sentences, decisions, actions and links it does not have yet, then queues a new summary. |
| `steno import <file>.zip [--project <id or name>] [--confidential] [--update] [--password-file <file>]` | Imports each file of a `.zip` made by `export-selection` the same way (never merged). |
| `steno import <recording> [--title <title>] [--date <RFC 3339>] [--project <id or name>] [--confidential] [--context <text>]` | Imports an audio or video recording (WAV, MP3, M4A/AAC, MP4/MOV, OGG/Opus, FLAC…) as a new meeting: transcribed on this computer by the audio sidecar, in excerpts, with speakers told apart, in the project's language (otherwise the settings'). Title from the file name and date from the file's creation date unless given. The original is never copied; the decoded audio is deleted at the end. Progress on stderr; Ctrl+C cancels and leaves nothing (exit code 130). An unsupported, damaged, protected (DRM) or silent file creates no meeting (exit code 1). No summary is written automatically. Refused while a meeting is being listened to (in the app too); when the app starts listening during the import, the import stops within 2 s, leaves nothing and exits with code 1: run it again after the meeting. On Linux, Opus and some codecs need `ffmpeg` installed (the `.deb` does not install it); on macOS, FLAC in Ogg and WebM/Matroska are not supported. |

## Settings and background work

| Command | What it does |
|---|---|
| `steno settings export [<file>]` | Writes the settings as TOML (team configuration), to the file or stdout. |
| `steno settings import <file>` | Applies a settings TOML file. |
| `steno settings show` | Prints the current settings (JSON). |
| `steno jobs [--run]` | Lists the pending jobs (summaries, diarization…). `--run` runs them when the app is not running; jobs that need the audio sidecar (diarization) are left for the app. |

## Your agent

| Command | What it does |
|---|---|
| `steno skill install` | Copies the Sténo skill to `~/.claude/skills` and `~/.agents/skills` and registers the `steno` MCP server in Claude Code, Codex and Gemini CLI (repairs a registration that runs another `steno`). |
| `steno skill status` | Shows where the skill and the MCP server are installed, and what is out of date. |
| `steno mcp` | Read-only MCP server on stdin / stdout, for your agents (meetings, summaries, decisions, actions, projects). Confidential meetings and asides are never served. |

## Development

| Command | What it does |
|---|---|
| `steno serve [--port <n>] [--ui <dir>]` | Serves the app's API over HTTP on `127.0.0.1` (port 4180 by default), and the built interface from `--ui` (`app/ui/dist`): used by `make serve` and the end-to-end tests ([contracts §7](contracts.md)). Audio sidecar: `STENO_SIDECAR`, none otherwise. |
| `steno daemon [--sidecar <arg>…]` | Runs the core without an interface (live session and job queue), logging events on stdout; one `--sidecar` per word of the sidecar command. |
| `steno replay <file.jsonl> [--speed <n>] [--exit]` | Simulated audio sidecar: replays a sample file in the sidecar protocol ([contracts §2](contracts.md)). `--exit` quits at the end of the file. |

Hidden commands: `steno simulate` (replays a sample meeting through the whole pipeline; refuses to
run without `STENO_HOME`, see `make simulate`) and `steno policy-hook` (the read-only check Claude
Code calls before each tool, [`docs/adapters.md`](adapters.md)).
