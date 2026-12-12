# Security

Sténo listens to your microphone and to the audio of your calls: security and privacy are at
the heart of the project. Please report any vulnerability responsibly.

## Reporting a vulnerability

- **Do not disclose** the vulnerability in a public issue.
- Use GitHub's private reporting (the repository's **Security → Report a vulnerability** tab)
  or write to **contact@getsteno.app** with the subject "Sténo security".
- Describe the vulnerability, the version (`steno --version` or Settings), the steps to
  reproduce it, and its impact.

We acknowledge reports within 7 days and aim for a fix within 30 days depending on severity.
You will be credited in the release notes if you wish.

## Supported versions

Only the **latest published release** (`vX.Y.Z`, listed on the repository's Releases page)
receives security fixes. A fix is made on `main` and ships in a new release: a published
release is never changed (`RELEASING.md`), and there is no maintenance branch for older
versions, so an older version gets a fix only by updating. The app only ever offers the latest
release (Settings → Updates, `steno update`). If you build from source, use the latest release
tag or the latest `main`.

## Security model

### What stays on your computer

- **Audio**: captured and transcribed locally (Neural Engine / GPU on a Mac, CPU on Linux).
  Never sent over the network. Temporary files (`~/Library/Caches/Steno/<meeting>` on macOS,
  `~/.cache/Steno/<meeting>` on Linux) are deleted once the meeting is processed (after the
  summary, written or failed, or as soon as a confidential meeting without a local summary
  ends), unless you chose a
  retention period (0 days by default).
- **Kept meeting audio** (D-004, off by default, per meeting): when you ask Sténo to keep a
  meeting's audio to play it back, the two recordings are mixed into one compact file
  (`audio/<meeting id>.m4a` on macOS, `.ogg` on Linux, next to the database, mode 600), with
  the asides cut out. Never for a confidential meeting or project (marking it confidential
  deletes the file), never in an export, a `.steno` file, the MCP server, a prompt or the API
  data; only the meeting page's player reads it (the app's `stenoaudio:` scheme, main window
  only; `GET /api/audio/<id>` with the token for `steno serve`). Deleted with the meeting, by
  the transcript retention, with "Delete the audio" and by "Delete everything".
- **Data**: local SQLite database (`~/Library/Application Support/Steno/steno.db` on macOS,
  `~/.local/share/Steno/steno.db` on Linux, mode 600). No Sténo server, no telemetry.
- **Backups**: full copies of the database (transcripts, summaries, notes, requests, settings),
  mode 600, in `backups/` next to it (`~/Library/Application Support/Steno/backups` on macOS,
  `~/.local/share/Steno/backups` on Linux):
  - `steno-YYYY-MM-DD.db`, taken once per day Sténo runs: at most 7, none older than 7 days, or
    than the transcript retention ("Delete transcripts after N days") when it is shorter;
  - `avant-migration-v{N}-{timestamp}.db`, taken right before a database update: the last 2,
    none older than the transcript retention.

  Backups never outlive deleted data for long: after you delete a meeting (or a project with
  its meetings), or once the retention deleted transcripts, Sténo takes today's backup again
  and deletes every other one, within a minute (or at the next start if it was closed first).

  A failed backup (full disk, `backups/` not writable) does not stop the rest of the
  maintenance: transcripts past their retention and old audio are still deleted. The failure
  is logged, notified once a day and shown by `steno doctor` until a backup is written again.
- **Documents attached** to a meeting's context: their text is extracted locally and kept in
  the database; the original file is not kept. Reading one takes bounded memory: a document
  that would decompress to more than 200 MB, or an encrypted PDF (whose content cannot be
  checked first), is refused.
- **"Delete everything"** (Settings → Privacy) deletes every meeting (transcript, speakers,
  notes, requests, summaries and their versions, decisions, actions, context, attached
  documents, participants), every project, the saved repositories and detected connectors,
  the pending jobs, the dismissed project suggestions, the automatic exports
  (`<folder>/<meeting id>.md` in the automatic export folder), the backups (`backups/`: daily and
  pre-migration copies), the agents' working folders (`runs/`), the temporary audio and the kept meeting audio (`audio/`), and
  empties the log files (`logs/`). The database is then rewritten (`VACUUM`) and its
  write-ahead log emptied, so the deleted text is left neither in `steno.db` nor in
  `steno.db-wal`. It keeps the settings (including your profile, the consent message, the
  excluded titles and summary templates), the downloaded audio models, the files you exported
  by hand (and any other file in the export folder), and what agent CLIs other than Claude Code
  and Codex keep in their own session history (see the next point). Files are removed, not overwritten: only disk encryption (FileVault, LUKS)
  protects the blocks they used on the disk.
- **Your agent CLI's own session history**: the CLI you chose may keep what Sténo sent it and
  its answers (Claude Code under `~/.claude/projects/`, for runs that resume the meeting's
  session; Codex under `~/.codex/sessions/`, for every run, summaries included). Deleting a
  meeting (alone, with its project, or with "Delete all data") also removes these session files
  for Claude Code and Codex: only files inside the CLI's own session folder that are one of the
  meeting's runs (the session id Sténo recorded, or the meeting's run folder recorded as their
  working directory), never a symbolic link. It is best effort: other files of the CLI (indexes,
  debug logs), the other agents' history, a meeting made confidential or whose transcript the
  retention deleted are not cleaned; the CLI's own retention applies (see `docs/adapters.md`).
- **Summaries written by the local AI** (optional, Settings → AI agent → Local AI): the model
  runs in a separate helper process (`steno-llm`, llama.cpp) started by the core at a lower
  priority. It gets the same text a cloud agent would get for the summary, has no tool, no
  connector, no shell and no network access, and its answer goes back to the core only. Nothing
  leaves the computer. It writes summaries only: the core refuses to run it for anything else
  (questions, correlation, action checks, project status), whatever asks (app, menu bar panel,
  CLI, HTTP backend).
  - The helper holds no network code (CI checks its symbols and libraries), receives the request
    on its standard input (no file keeps it), runs at a lower priority and is the first process
    the kernel stops when memory runs out (Linux). Text written in a transcript, a title or a
    document can never become a control token of the model's chat template (`[INST]`,
    `[SYSTEM_PROMPT]`…): only the template's own text is read as such.
  - A release build only runs the helper installed with Sténo (next to the app, or in its install
    folder), never one found through an environment variable or the `PATH`.
  - A model file is used only with the size, SHA-256 and modification time recorded when it was
    downloaded and checked; Settings and `steno doctor` warn when the catalogue is replaced by
    `agent/local-models.json` in the data folder.
  - **Only the summaries are local when the summary is the only use set to the local AI**: with a
    cloud agent for searches, automatic correlation and the project status still send those
    summaries to that agent, as with any other summary.

### What leaves your computer, and to whom

- Only **text** (transcript excerpts, notes, context, text of attached documents) is sent, and
  only to the **AI agent CLI you chose**, which forwards it to its vendor under its own terms.
  This happens: when you ask (spoken or typed command, writing a summary), after a meeting if you
  turned automatic summaries on, and for correlation if it is enabled.
- **Confidential meeting** (or project): no AI call that leaves the computer, neither search nor
  summary; its excerpts are never used as context for questions about past meetings, and the
  local MCP server (`steno mcp`, opened read-only) neither lists nor returns it. With a local
  model downloaded and « Compte rendu local pour les réunions confidentielles » on (Settings →
  Privacy, on by default), its summary is written by the local model, never by the agent you
  picked nor by the quota backup agent (D-001 in `docs/decisions.md`). The core checks this
  right before the run, on the adapter it resolved: a confidential summary that would reach any
  other adapter is refused. Correlation, questions, action checks, project status and the
  automatic export stay off, and its actions and decisions are never carried into the project's
  other meetings. The project's Markdown export (Projects → Export) leaves confidential meetings
  out, and a notification never shows a confidential meeting's title.
- **What this does not cover: an agent that can read your disk.** The rule above is about the
  runs Sténo makes **for** a confidential meeting. A run for another, ordinary meeting is given
  nothing of it, but some agents can read any file your account can, including Sténo's database,
  its backups and the files you exported by hand, which hold meetings in clear text. Text planted
  in what the agent reads (a transcript, a document: prompt injection) could lead it to open
  them, and what an agent reads goes to its vendor. Sténo does not prevent this: it warns you
  when you choose one of these agents (Settings → AI agent, a project's settings, the first-run
  setup, `steno init`), without blocking or asking for confirmation (D-002 in
  `docs/decisions.md`):
  - Codex: every run, summaries and notes included (its read-only sandbox allows any read);
  - Grok Build and Antigravity: every run (Sténo does not limit what their file tools read);
  - OpenCode: searches and correlation (Sténo turns its tools off for summaries and notes);
  - Gemini CLI: whatever its own workspace rules allow, which Sténo does not check;
  - a custom command: not controlled.

  To keep confidential meetings out of an agent's reach, choose Claude Code, whose reads Sténo
  checks, for every use that goes to a cloud agent (the local AI can write the summaries), and
  do not tick a repository that holds Sténo's data or your exports.
- **Asides**: the private transcript and the requests made in an aside appear neither in the
  summary, nor in the export, nor in `steno mcp`, nor in the menu bar's recent requests; they
  do not resume the meeting's agent session, are never replayed to a public request, a note
  dictated in an aside stays private, and an aside's notifications show no text.
- **Switching to confidential mid-meeting**: the meeting's pending jobs (summary, correlation,
  export, requests) are cancelled, running agent runs are stopped, and automatic export never
  writes a confidential meeting.
- **Shared meetings (`.steno` files)**: Sténo only writes the file (`steno export <id> --format
  steno`) and reads one you give it (`steno import`); nothing is sent anywhere, you pass the file
  on yourself. A confidential meeting is never exported; the file holds no audio, notes, requests,
  context, documents, asides, echoes or participants' emails, and the transcript only when asked.
  The summary's links to code and tools and the actions' checks are in it with https links only: a
  link to code or a tool without one is left out.
  A whole project may be shared the same way (`steno export-project`, "Share the project" in the
  app): its template (never repositories, connectors or documents) and its non-confidential
  meetings, written as above; its confidential meetings are left out and named to you before the
  file is written, and a confidential project is never exported. On import, a project's template
  never widens your own settings (no automatic correlation, never the template's agent, a retention
  only within yours), exactly as a TOML project template.
  A received file is untrusted input: its size (32 MB), number of entries (2,100) and of meetings
  (one, or 2,000 for a project) and what it decompresses (128 MB, each entry read with a bound) are
  limited, every field is checked
  (identifiers, dates, counts, lengths, links: https only) and names lose their line breaks and
  control characters before they can reach an agent prompt (longer texts keep only line breaks and
  tabs); nothing in
  it is run, and the import makes no AI call and queues no job. Imported meetings keep the
  confidential flag you choose (or their project's). A meeting file you merge into one of your
  meetings instead (`steno import --merge-into`, "Merge with an existing meeting" in the app) only
  adds to it (nothing of your meeting is removed, its confidentiality stays yours, and a file whose
  title has one of your excluded words only goes into a confidential meeting); the merge itself makes
  no AI call and then queues a new summary of that meeting exactly as "Regenerate" does: for a
  confidential meeting, only the local AI writes it. The sender's name in a file is free text and
  proves nothing and nothing depends on it: a newer file replaces a meeting imported before, or adds
  its new content to the meeting it was merged into, only when you explicitly ask for it (`steno
  import --update`, "Update" in the app).
  A file opened from the OS (double-click, "Open with") is checked like any `.steno` file: only a
  regular `*.steno` file is read, with the same bound, and nothing is imported without a click in
  the window that shows what it holds.
  **Several at once (`.zip`)**: sharing the meetings or projects checked in a list (`steno
  export-selection`, "Share…" in the selection bar) writes one `.steno` file per meeting or project,
  each exactly as when it is shared alone (same exclusions; the optional password protects each
  file on its own), in one zip archive; what cannot be shared is left out and named before the
  archive is written. A received archive is untrusted input too: its size (32 MB), its number of
  entries (1,100) and of files (500), and what its entries and their files decompress (64 MB and
  512 MB in all) are limited; only its `*.steno` entries are read (an archive inside it refuses
  it), each one is checked like a file received alone, nothing is imported without a click, and it
  is never merged into your meetings. With a password, the names of the files in the archive
  (`<meeting id>.steno`, a project's name) stay readable without it, as a single file's name does.
  **Optional password**: the sender may protect the file with a password (8 to 1,024 characters,
  used as typed; `--password-file` in the CLI, never on the command line). The whole file is then
  encrypted with XChaCha20-Poly1305 under a key derived with Argon2id (64 MiB, 3 iterations, a
  random salt and nonce each time), its header authenticated with it (`docs/contracts.md` §5,
  Protected files). What it protects: the file's content in transit, wherever the file goes before
  the recipient opens it (email, chat, a shared folder, a lost USB stick). What it does not protect:
  the recipient's copy once imported, which is stored like any other meeting in their database; the
  sender's own meeting; the file's name (`<meeting id>.steno`, which holds the date and the title's
  first words; a project's name for a project file) and its approximate size; and the password
  itself if it travels with the file. There
  is no recovery: a forgotten password leaves the file unreadable, and the sender must share it again.
  A wrong password and a damaged file get the same answer. The costs written in a received file's
  header are checked before anything is derived (at most 256 MiB, 10 iterations, 4 lanes), so a
  crafted file can neither make Sténo allocate nor compute for long. The password is never stored or
  logged; the derived key and the password buffers Sténo holds are wiped from memory once used (the
  interface keeps the password only until the file is imported or its window closed).
- **Automatic export**: a meeting made confidential (directly or through its project) or deleted,
  including by "Delete all data", loses its exported file `<folder>/<meeting id>.md`; an export
  that was being written when it switched removes the file it just wrote. Nothing else in the
  folder is removed. Making it non-confidential again exports it again.
- The **audio models** are downloaded on first use, or ahead of time by `make install` and by
  the macOS installer (`steno-audio --prefetch-models`). No data is sent during this download.
  - macOS: from Hugging Face (`huggingface.co`, the `FluidInference/…` repositories listed in
    `NOTICE.md`), through the FluidAudio library. Integrity is left to FluidAudio: Sténo pins no
    checksum. With the version Sténo builds with (0.18.5), the speaker identification model is
    fetched at a fixed repository commit and the others from the `main` branch, over HTTPS; a
    new download is checked for its size, not against a checksum;
  - Linux: from the GitHub releases of the sherpa-onnx project
    (`https://github.com/k2-fsa/sherpa-onnx/releases/download/…`), over HTTPS, with the usual
    proxy environment variables (`HTTPS_PROXY`…). The SHA-256 of each of the five downloads is
    pinned in Sténo (`crates/steno-audio-common/src/models.rs`): one that does not match is
    refused and nothing of it is kept. Once installed, the files are not checked again.
- **Calendar subscriptions** (Linux): the `.ics` addresses you list in
  `~/.local/share/Steno/calendars.txt` are fetched over HTTPS only (a plain `http://` entry is
  ignored), at most every 10 minutes, with the usual proxy environment variables; nothing else
  is sent with the request.
- **Local AI models** are downloaded from Hugging Face only when you ask for one in Settings
  (never at install time), with `curl` (your system's proxy and certificate settings apply);
  their SHA-256 is checked against the catalogue (`agent/local-models.json`) before the file is
  kept, and a file that does not match is deleted. `curl` runs with https only (redirects
  included), without the user's `.curlrc`, and stops beyond the catalogue's size; the download is
  refused when the disk lacks room. No data is sent during this download.
- **Updates**: at startup and then every 6 hours, Sténo reads the latest published version
  from GitHub's public API (`api.github.com`), with no authentication and no personal data:
  the releases of `GetSteno/Steno`, or of `NakileSolutions/Steno` while the former has none
  (D-010).
  This can be turned off in Settings → Updates. Only the latest release is offered, and it is
  installed when you click "Install" (or `steno update --install`), or by itself if you turn
  on automatic install (off by default); never during a meeting. A failed install leaves the
  running version in place. It is installed in one of two ways:
  - **Prebuilt release** (installed with `scripts/install.sh` or the `.deb`): the app runs the
    copy of `scripts/install.sh` embedded in the version already installed. It downloads the
    package, `SHA256SUMS` and `SHA256SUMS.sig` from the release on `github.com`
    (`GetSteno/Steno/releases/download/vX.Y.Z/`, or `NakileSolutions/Steno`, where versions up
    to 1.0.1 were published: `docs/decisions.md`, D-010), and installs the package only if its
    SHA-256 is listed in `SHA256SUMS` and that file is signed by the release key the script
    carries (`ssh-keygen -Y verify`, namespace `steno-release`; the same key as
    `crates/steno-core/release-signers`, kept identical by a test). Nothing is installed if a
    check fails. On Linux, `apt-get` installs the `.deb` as root (from the app, `pkexec` asks for
    your password; from a terminal, `sudo`). On macOS the app is replaced in the folder it runs
    from and signed again on your Mac (see [Signing](#signing)), then the speech models are
    downloaded if they are missing. Versions published before 0.7.1 have no signed
    `SHA256SUMS`: the script installs one only when you ask for it by hand (`sh install.sh
    0.6.0`; the app never offers an older version), after checking its GitHub artifact
    attestation with the GitHub CLI (`gh attestation verify`: built by `release.yml` from the
    version's tag).
  - **Built from source** (`make install`): installing fetches the version's tag into your
    clone (`git fetch`) and rebuilds locally, only if the clone tracks the official repository,
    the version is exactly `X.Y.Z`, the tag carries this name in its header and is SSH-signed by
    the release key known to the app (`crates/steno-core/release-signers`; the signature is
    checked by the app itself, in Rust, without GPG, `ssh-keygen` or your git configuration:
    Ed25519 keys only, namespace `git` exactly, canonical signature encoding), its code is at this version, and it is on `main` and newer than the sources;
    exactly that commit, unmodified, is built. The build downloads its dependencies from their
    registries (crates.io, npm, GitHub). When the sources cannot be updated, the app offers the
    prebuilt release instead, only after you confirm.

  The release key never goes to GitHub: the maintainer signs on their own computer with
  `scripts/sign-release.sh`, after checking the signed tag and each package's GitHub
  attestation (`RELEASING.md`). An imported team setting cannot enable automatic
  install, API keys or automatic correlation, change the agent or remove an excluded meeting.

**Hosts Sténo contacts**, for a proxy or firewall allowlist (the agent CLI you chose reaches
its own vendor, under its own configuration, and is not listed here):

| Host | When |
|---|---|
| `api.github.com` | Update check (at startup, then every 6 hours, unless turned off); `install.sh` run without a version, to find the latest release |
| `github.com` | Installing or updating the prebuilt release (package, `SHA256SUMS`, `SHA256SUMS.sig`); Linux audio models (sherpa-onnx releases); `git fetch` of an update built from source |
| `release-assets.githubusercontent.com` | Where `github.com` redirects release downloads (observed in December 2026; GitHub may change it) |
| `huggingface.co` and its download CDN (`*.hf.co`, observed in December 2026) | macOS audio models; local AI models, only when you download one in Settings |
| The `https` addresses in `calendars.txt` | Linux, only for the calendars you listed |
| `tuf-repo-cdn.sigstore.dev`, `tuf-repo.github.com` | Only `sh install.sh <version>` for a version before 0.7.1: the trust roots the GitHub CLI fetches for `gh attestation verify` |

### The agent only reads

Sténo asks every agent CLI to stay read-only, but each one enforces only what its own options
allow. Only Claude Code goes through Sténo's own check (the `policy-hook` below); for the other
agents, the limits on what they read and the tool-call budget are only stated in the prompt.

| Agent | Writing files | Shell | Reads limited to the ticked repositories | Repository exclusions | Tool-call budget | Connectors (MCP) |
|---|---|---|---|---|---|---|
| Claude Code | Denied (write tools refused, hook) | Allowlisted read commands; options, expansions and paths checked by the hook | Yes, checked by the hook (symbolic links resolved) | Yes, on direct reads (see below) | Yes, counted by the hook | Ticked connectors only; only tools named as reads, checked by the hook |
| Codex | Denied (`--sandbox read-only`) | Any command, inside the read-only sandbox (no file written, no network) | No: the sandbox can read the whole disk | No | No, prompt only | None (`-c mcp_servers={}`) |
| Gemini CLI (experimental) | Denied by the CLI (tools that need an approval are refused in non-interactive mode) | None (refused by the same rule) | Not by Sténo: the repositories are passed with `--include-directories`, and any further limit is Gemini CLI's own | No | No, prompt only | None (no MCP server allowed) |
| OpenCode (experimental) | Denied (`opencode.json`) | None | No: its `read`, `grep`, `glob` and `list` tools are not limited | No | No, prompt only | None (every other tool off) |
| Grok Build (experimental) | Denied (`--disallowed-tools Edit`…) | None (`Bash` disallowed) | No: its read tools are not limited | No | No, prompt only | None (`MCPTool` disallowed) |
| Antigravity (experimental) | **Not denied**: version 1.5.29 wrote a file in print mode with the user's `always-proceed` setting, and `request-review` did not stop it (D-008). Sténo warns when it is chosen | Not checked | No | No | No, prompt only | Not enabled by Sténo (no option turns off the servers set up in the CLI) |
| Custom command | Not controlled | Not controlled | No | No | No, prompt only | Not enabled by Sténo (not controlled) |

- "Claude Code only" therefore applies to: the shell allowlist, the limit to the ticked
  repositories, the repository exclusions, the tool-call budget and connectors. Settings shows
  "Enforced with Claude Code only" next to both budgets (AI agent → Limits, Correlation →
  Budget) when "Searches and correlation" uses another agent. Pick Claude Code for searches and correlation if a ticked repository must be
  the only thing the agent can read.
- OpenCode runs without any shell even for the allowlisted commands: its permissions match the
  command text, so they cannot refuse `find -exec` once `find` is allowed.
- The protections of Codex, Gemini CLI, Grok Build and Antigravity are those of their CLI, as
  described in `docs/adapters.md`; Sténo does not check their tool calls. For Antigravity those
  protections did not stop a write (D-008): it is the one agent that may write files.
- The local AI (summaries only) gets no tool, no shell, no connector and no network access.
- Grok and Antigravity take the prompt in a mode 600 file of the run folder, not on their
  command line, where other accounts of the computer could read it.
- For Claude Code, every tool call goes through a hook (`steno policy-hook`) that refuses MCP
  tools by default: only those whose name says they read (`get…`, `list…`, `search…`, or a
  known read tool of a common connector) run, never a name that says it writes (`*send*`,
  `*create*`, `*comment*`, `executeWrite`…) and never one of a server you did not tick (exact
  name). This relies on the names: a server that names a writing tool like a read is not
  detected. The hook also denies options that run a program or write a file (`rg --pre`,
  `find -exec` / `-delete`, `sort -o`, `git grep -O`, `git branch -d`…) or follow symbolic
  links (`rg -L`, `grep -R`, `find -L`…) or read a list of files to open (`grep --from`,
  `wc --files0-from`…), shell expansions and
  redirections (`;`, `&`, `>`, `$`, `` ` ``, `(`…), and paths that leave the repositories once
  symbolic links are resolved. Denial is exit code 2; an internal hook error also denies, as
  does a hook that cannot start or answer in time. The hook is what approves a call: no command
  or connector tool is pre-approved. Without this hook, Claude Code is not started.
- Files excluded in a repository's settings (`.env*`, `*.pem`…) are a filter on direct file
  reads (a file that is read, named in a command or matched by a `Glob` pattern), not a
  barrier: a recursive search or the Git history (`git log -p`, `git diff`) can still show
  their content, shell wildcards (`*.pe?`, `key.pe[m]`) are not matched against them, and only
  Claude Code applies them (no other agent has a per-file filter).
- A symbolic link committed inside a ticked repository that points outside it can still be
  reached through a shell wildcard: only tick repositories you trust.
- Data folders are mode 700; prompt and run settings files are mode 600.
- An agent that cannot block its MCP tools has its connectors disabled.
- API keys whose mere presence makes an agent bill the API instead of your subscription
  (Anthropic, OpenAI, Gemini, xAI, OpenRouter, and OpenCode's providers) are not passed to the
  agent, unless explicitly enabled in the settings; an imported team setting cannot enable
  this. The list is best-effort. Cloud credentials (AWS, Google service account, Azure) are
  left in place so Bedrock or Vertex setups keep working, and your custom command receives
  your full environment.
- Meeting content is always presented to the agent as **data**, never as instructions
  (protection against instruction injection by a participant), in blocks that the text itself
  cannot close. Short fields placed outside those blocks (titles, names, repository labels,
  folder names found on disk, paths, connector and template names) are kept on one line, and
  paths sit in code spans they cannot close.

### Local development API

`steno serve` (tests and development) only listens on `127.0.0.1` and refuses requests from
another origin or another host name (DNS rebinding). In the app, commands that edit settings,
meetings, actions, repositories or connectors, delete data, install an update, write a file or
request a permission are only accepted from the main window. The menu bar panel and the island
may only call the commands listed for them in `app/src-tauri/src/window_commands.rs`, checked
before any command runs, so a new command is refused to them until it is listed on purpose.
Besides reading the live state, the settings and its last requests, the menu bar panel can
start, pause and stop listening, mute the microphone, make the current meeting confidential,
ask about the current meeting, pick its project and open the main window (full list in
`docs/contracts.md` §5). The island at the top centre of the screen (macOS) can only
stop listening, ask about the current meeting and open the main window on the live transcript; it reads the transcript without the private
sentences, shows no text during an aside or a confidential meeting, and is excluded from screen
capture where macOS honours it.

### macOS permissions

| Permission | Use |
|---|---|
| Microphone | Transcribe your voice and detect the wake word |
| System audio ("Screen & System Audio Recording") | Hear the other participants, only in the call app |
| Accessibility (optional) | Read the title of the current call |
| Calendars (optional) | Read your upcoming meetings and their invitees (read-only, nothing is modified); invitee names are sent to the agent for the summary |

To offer the "system audio" permission in the setup assistant, Sténo uses a private macOS API
(`TCC.framework`, loaded dynamically), like other audio capture tools. It is only used to
request or check this permission.

On Linux there is no system permission: the microphone and the call app's audio go through
your session's sound server (PipeWire or PulseAudio).

### Signing

Sténo has no Apple developer account: the macOS app is neither signed with a Developer ID nor
notarized, however it is installed.

- **Prebuilt release**: the Release workflow (`.github/workflows/release.yml`) builds the
  packages on GitHub's runners from the signed tag, signs the macOS app **ad hoc** there, and
  attests each package (GitHub artifact attestation, `<file>.sigstore.json`). The maintainer
  checks these attestations, then signs `SHA256SUMS` with the release key on their own computer
  (`scripts/sign-release.sh`). On your Mac, once the download is verified (see Updates above),
  `scripts/install.sh` removes the quarantine flag and signs the app again with the local
  "Steno Local Signing 2" identity, using the package's own `local-signing.sh`. If that
  identity cannot be created or used (for example you refuse the keychain prompt), or the
  package's signing script still pre-authorizes `codesign` (older versions, see below), it
  signs the app ad hoc instead and says so: macOS then asks for Sténo's permissions again after
  each update. On Linux the `.deb` carries no signature of its own: its integrity rests on the
  signed `SHA256SUMS` checked before `apt-get` installs it.
- **Built from source**: the app is built on your machine. Build from a trusted source and
  review the repository before `make install`.

In both cases the app and its helpers are signed with the **hardened runtime**: another program
running as you cannot load its code into Sténo, or attach to it, to use its microphone, system
audio or calendar permissions. Their only entitlements are the microphone and the calendar
(`app/src-tauri/macos/Steno.entitlements`). An update installed by a version from before this
change is still signed without it, until the following update (or running the current install
script again).

In both cases, on macOS, the installer (or `make install`) creates once, in your login
keychain, a self-signed "Steno Local Signing 2" certificate (`scripts/local-signing.sh`) and
signs the app with it, so macOS keeps its permissions from one version to the next. This
certificate never leaves your Mac and is only used for apps signed there; you can delete it in
Keychain Access (the signature then reverts to "ad hoc").

macOS grants Sténo's permissions (microphone, system audio, calendars, accessibility) to any
app that carries Sténo's identifier and is signed with this key. So no program may use the key
silently: at each install or update, macOS asks to let `codesign` use it. Choose "Allow", never
"Always Allow", and refuse a request you did not expect.

Earlier versions created a "Steno Local Signing" identity that `codesign` could use without a
prompt, so any program running as you could sign an app as Sténo and get its permissions. The
next install or update deletes it, resets the permissions macOS recorded for it
(`tccutil reset All app.getsteno.steno`: macOS asks for them once more), and creates the new
identity. `install.sh` signs ad hoc any older version whose signing script still
pre-authorizes `codesign`. Without updating, do it by hand: delete "Steno Local Signing" in
Keychain Access, then run `tccutil reset All app.getsteno.steno`.
