# Where Sténo keeps its files

Everything Sténo writes stays on your computer, in two folders of your own: the **data folder**
and the **cache folder**. `STENO_HOME` moves both (the cache becomes `$STENO_HOME/cache`).

| | macOS | Linux | Windows (not supported yet, #946) |
|---|---|---|---|
| Data folder | `~/Library/Application Support/Steno/` | `~/.local/share/Steno/` | `%LOCALAPPDATA%\Steno\` |
| Cache folder | `~/Library/Caches/Steno/` | `~/.cache/Steno/` | `%LOCALAPPDATA%\Steno\cache\` |

The data folder, the cache folder and their `runs/`, `backups/` and `logs/` folders are readable
by your account only (mode 700). On Windows they get an access list of their own, which every
file inside inherits: your account, `SYSTEM` and the administrators, as your profile folder gives,
even when `STENO_HOME` points elsewhere. A folder whose access list you already protected yourself
is left as it is. They stay out of the roaming `%APPDATA%`.

## Data folder

| Path | What | Can I delete it? |
|---|---|---|
| `steno.db` (and `steno.db-wal`, `steno.db-shm` while Sténo runs) | The database: meetings, transcripts, summaries, projects, settings. | Only to erase everything, Sténo closed. Settings → Privacy → "Delete all data" is the safe way. |
| `backups/` | Full copies of the database: `steno-<date>.db`, one per day of use, kept 7 days at most (less with a shorter transcript retention), and `avant-migration-v<N>-<time>.db`, the last two taken before a database update. | Yes, Sténo closed. |
| `logs/steno.log`, `logs/update.log` | The app's log and the update log. Each is renamed to `.1` (replacing the previous one) when it is over 10 MB, at the next start (next update for `update.log`). More detail with `RUST_LOG=debug`. | Yes. |
| `runs/<meeting id>/`, `runs/_global/` | One folder per meeting for the agent (and one for questions about past meetings): its instructions in the CLI's format (`CLAUDE.md`, `AGENTS.md`, `GEMINI.md`, `INSTRUCTIONS.md`) and, in `.steno/`, the files of each run (Claude Code settings, read-only policy, prompt file for the CLIs that read it from a file). Kept so that the agent can resume its session. | Yes, with Sténo closed: it is written again at the next request. Deleting a meeting removes its folder. |
| `audio/<meeting id>.m4a` (macOS), `audio/<meeting id>.ogg` (Linux), `audio/<meeting id>.wav` (Windows, not compressed) | A meeting's audio, kept only when you asked for it to play the meeting back (D-004, off by default): your mic and the call mixed, asides cut out. Never for a confidential meeting. | Use "Delete the audio" on the meeting's page; deleting the meeting or the transcript retention removes it too. |
| `models/llm/` | Models of the local AI, downloaded from Settings → AI agent → Local AI. | Delete them from Settings. |
| `models/` (Linux, Windows) | Speech models of the Linux audio sidecar, and of the future Windows one (`STENO_MODELS_DIR` to move them). | Yes; they are downloaded again at the next meeting (about 700 MB). |
| `calendars.txt` (Linux) | Your `.ics` calendar files and addresses, one per line (README, Linux specifics). | Yes. |

On macOS the speech models are kept by the audio sidecar in FluidAudio's own model cache, not in
Sténo's folders, unless `STENO_MODELS_DIR` names a folder.

## Files you can add to customise Sténo

These files do not exist until you create them in the data folder. Remove one to get the built-in
behaviour back.

| Path | Replaces | Template |
|---|---|---|
| `policy.toml` | Keys of the agent's read-only policy (allowed commands, denied tools…). A key it leaves out keeps the built-in value. It can only add MCP denials, never remove the built-in ones. A file that cannot be read, is over the limits or has an unknown key is ignored as a whole: the built-in policy applies and `steno.log` says why. Rules and limits: [`docs/adapters.md`](adapters.md) and [contracts §9](contracts.md#policy-file). | [`agent/policy.toml`](../agent/policy.toml) |
| `agent/INSTRUCTIONS.md` | The instructions given to the agent at every run. | [`agent/INSTRUCTIONS.md`](../agent/INSTRUCTIONS.md) |
| `agent/playbooks/<name>.md` | One procedure: `recherche-croisee`, `note`, `compte-rendu`, `correlation`, `verification-actions`, `etat-projet`. | [`agent/playbooks/`](../agent/playbooks/) |
| `agent/local-models.json` | The catalogue of local AI models offered in Settings (used only when it reads as a valid catalogue). | [`agent/local-models.json`](../agent/local-models.json) |

An instruction or procedure file replaces the built-in one entirely: copy the template of your
version and edit it, rather than starting from an empty file.

## Cache folder

| Path | What |
|---|---|
| `<meeting id>/me.wav`, `<meeting id>/them.wav` | The meeting's audio, your microphone and the others, recorded while listening for speaker identification and the end-of-meeting re-transcription. Deleted once the meeting is processed (after its summary, written or failed, or when a confidential meeting without a local summary ends), or later if you set an audio retention (0 days by default). Deleting the meeting deletes it too. When you asked to keep the meeting's audio, it stays until the compact copy in `audio/` is written. |

## Outside these folders

- The app and the CLI: see README → Installation.
- Starting at login: `~/Library/LaunchAgents/Steno.plist` (macOS), `~/.config/autostart/Steno.desktop` (Linux).
- `steno skill install` copies the skill to `~/.claude/skills/steno` and `~/.agents/skills/steno`, and registers the MCP server in your agent CLIs' own configuration ([`docs/adapters.md`](adapters.md#sténo-in-the-users-agent-steno-skill-install)).
- The automatic export, when turned on, writes `<meeting id>.md` files to the folder you chose.
- Your agent CLIs keep their own session history (for Claude Code `~/.claude/projects/`, for Codex `~/.codex/sessions/`); Sténo removes a deleted meeting's sessions there for these two only.
