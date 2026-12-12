# Decision log

Decisions that change or refine the original requirements (`PLAN.md`) or the rules in
`AGENTS.md`. One entry per decision, newest last. An entry is never rewritten once merged: a
later decision that changes it gets its own entry and says which one it replaces.

Each entry gives the date, the status (proposed, accepted, implemented, replaced by …), the
context, the decision, its consequences and the related issues and pull requests.

---

## D-001 — Confidential meetings may get a summary, written by the local model only

- **Date**: 2026-12-01
- **Status**: implemented (#522)
- **Replaces**: the summary part of "confidential meeting = no AI call" (`PLAN.md` §3 schema
  comment, §5 "no AI job", §7.1 "always, except for confidential meetings", §13 "Privacy" row;
  `SECURITY.md` "Confidential meeting"; the confidentiality texts of both READMEs and the UI).

### Context

A meeting (or a project) marked confidential gets no AI call at all: no summary, no
correlation, no question. The reason is that every AI call sends text to the vendor of the
user's agent CLI. Confidential meetings are precisely the ones whose summary users miss most
(HR interviews, salary reviews, client negotiations), and they end up with a raw transcript
only.

#507 adds an optional local model that writes summaries on the computer itself, with no
network call at run time. With it, a summary no longer implies that text leaves the computer.

### Decision

1. The rule becomes: **a confidential meeting or project makes no AI call that leaves the
   computer**.
2. A confidential meeting or project **may get a summary, written only by the local model**
   (#507). Never by a cloud agent, never by a cloud backup agent (#506), whatever the settings.
3. Everything else stays forbidden for confidential meetings and projects, even with the local
   model: correlation with code and repositories, questions (live or about past meetings),
   action checks, project status, `steno mcp` access, automatic export.
4. The behaviour is a setting, « Compte rendu local pour les réunions confidentielles »
   ("Local summary for confidential meetings"), **on by default once a local model is
   installed**, and can be turned off. With the setting off, or with no local model installed,
   confidential meetings get no summary, as before.
5. The guarantee is enforced in the core, not only in the UI: a confidential meeting's summary
   job can only run on the `local` adapter, and a test proves that it can never reach another
   adapter.

### Consequences

- `AGENTS.md` (non-negotiable rules), `SECURITY.md`, `README.md`, `README.fr.md`,
  `docs/contracts.md` and the UI texts that say confidential meetings get no summary are
  updated by the pull request that implements the local model (#507), so that the docs always
  describe what the code does.
- The summary of a confidential meeting is stored like any other summary: it follows the
  transcript retention, "Delete everything", backups (#163) and search exclusions of
  confidential meetings.
- A user who relies on "confidential = no summary at all" (for example to keep no written trace
  of a meeting) must turn the setting off; the release notes of the version that ships it say
  so.

### Related

Issues #507 (local model), #506 (quota and backup agent). Decided by the maintainer.

---

## D-002 — Agents that can read the whole disk are allowed, with a warning

- **Date**: 2026-12-07
- **Status**: implemented (#926)

### Context

D-001 says a confidential meeting makes no AI call that leaves the computer. That covers the runs
Sténo makes for that meeting, not what an agent reads by itself: during a run for another
meeting, an agent whose reads Sténo does not limit can open Sténo's database, backups and hand
exports, and send what it reads to its vendor (#895). #918 documented this in `SECURITY.md` and
both READMEs, and left the product choice open.

### Decision

1. Sténo does not block or restrict agents that can read the whole disk.
2. When the user chooses one of them, Sténo shows a warning saying that this agent can read files
   on the computer, including Sténo's data with confidential meetings.
3. The warning does not block and asks for no confirmation.
4. The agents concerned are those whose reads Sténo does not limit (`SECURITY.md`): Codex, Gemini
   CLI, OpenCode, Grok Build, Antigravity and a custom command. Not Claude Code, whose reads are
   checked, nor the local AI, which has no tool.

Rejected for now: refusing these agents while confidential meetings exist. Sandboxing the data
folder at the operating system level was not studied.

### Consequences

- The core says which agents are concerned (`Capabilities.reads_any_file`); the interface and
  `steno init` read it instead of keeping their own list.
- `SECURITY.md`, `README.md`, `README.fr.md` and `docs/contracts.md` are updated by the same pull
  request.
- The promise of D-001 is unchanged and keeps the limit documented in `SECURITY.md`.

### Related

Issue #895, pull request #918. Decided by the maintainer.

---

## D-003 — Stopping ends the meeting, and the summary is written on request

- **Date**: 2026-12-07
- **Status**: implemented (#930)
- **Replaces**: `PLAN.md` §7.1 title and trigger ("end of meeting, always"), and in the table of
  voice commands of `PLAN.md`, "`stop` (stops listening and starts the report)"

### Context

The optional context window opened before the stop, only from the main window, and offered to
keep listening. A stop from the menu bar, the island, a shortcut or the voice showed nothing. The
summary was always written on its own, after a delay of one minute by default.

### Decision

1. A stop ends the meeting at once, whatever the control. The context window (context, documents,
   format) comes after it and offers to write the summary now or later.
2. The window is shown by default and can be turned off. After a stop made outside the main
   window, Sténo brings that window to the front. Quitting the app, a shutdown and crash recovery
   do not show it.
3. By default the summary is not written on its own. Immediate and delayed writing remain as
   choices.
4. An existing install whose delay is still the former default (60 s) moves to writing on request
   and gets the window; another delay is kept, with automatic writing.

A confidential meeting still shows no context window (D-001), and its summary by the local model
follows the same setting.

### Consequences

- Correlation, automatic export, the project status and proposed speaker names follow a written
  summary: a meeting whose summary is never asked for gets none of them.
- `README.md`, `README.fr.md`, `SECURITY.md` and `docs/contracts.md` are updated by the same pull
  request.
- The release notes say that summaries are now written on request, and where to turn automatic
  writing back on (Settings → Summaries).

### Related

Decided by the maintainer.

---

## D-004 — The audio of a meeting may be kept on the computer, on request, to play it from the transcript

- **Date**: 2026-12-09
- **Status**: accepted
- **Replaces**: "Temporary audio files are deleted once the meeting is processed" (`README.md`
  and `README.fr.md`, "Privacy"; `SECURITY.md`, "What stays on your computer", Audio), for the
  meetings whose audio the user chose to keep. The "never stored long-term" part of the
  "Privacy" row of `PLAN.md` §13 ("Audio never sent nor stored long-term"), for those meetings.

### Context

When a sentence of the transcript looks wrong (a name, a number, an acronym), the only way to
check it is to remember the meeting: the recording is a temporary file, deleted once the meeting
is processed. Other local tools offer playback synced with the transcript (#943).

### Decision

1. The user may keep the audio of a meeting and play it from the transcript: a click on a
   sentence (or on the source sentence of a decision or an action) plays from its time, with
   play/pause, ±5 s and speed.
2. Opt-in, **off by default**: per meeting, and as a default for new meetings in Settings →
   Privacy. A clear indicator shows while it is on, and a reminder about the participants'
   consent sits next to the switch.
3. One **mixed** track (microphone and call audio together), stored compactly (AAC or Opus,
   whichever the platform can encode and its web view can play), in Sténo's data folder. The disk
   space is shown per meeting, with a « Supprimer l'audio » ("Delete the audio") button that keeps
   the transcript and the summary.
4. **Never** for a confidential meeting or project: it cannot be turned on for one, and a meeting
   that becomes confidential loses its kept audio at once.
5. Sentences said as an **aside** are **cut** from the kept audio (removed, not muted); sentence
   times stay consistent with the cut audio.
6. The kept audio is deleted with the meeting, by « Tout supprimer », and by the transcript
   retention (Settings, then the project's).
7. It is **never** part of a `.steno` file, an export, the MCP server or the data of the local
   API; only the interface itself reads it, through a playback stream (Tauri, and the
   token-protected `steno serve` backend). Nothing is uploaded, and transcription does not change.
8. A meeting recovered after a crash **keeps** its audio when keeping was on for it, by the same
   rules as a normal end.
9. Merging two meetings (#562) **concatenates** their audios, times shifted like the sentences.
   A `.steno` file never carries audio, so a merged file adds sentences on the meeting's own
   clock and the meeting keeps its own audio.

### Consequences

- `README.md`, `README.fr.md`, `SECURITY.md`, `docs/files.md`, `docs/contracts.md` and
  `docs/HANDOFF.md` are updated by the pull request that implements it, so that the docs describe
  what the code does.
- The project's website must say that the audio is deleted once the meeting is processed, unless
  the user chose to keep it for that meeting.
- The guarantees (off by default, deletion with the meeting, by retention and on a switch to
  confidential, absence from every export) each get a test.

### Related

Issue #943, pull request #562 (merging a `.steno` file). Decided by the maintainer.

---

## D-005 — Windows is first distributed as an unsigned preview

- **Date**: 2026-12-10
- **Status**: accepted

### Context

The Windows spike (`docs/spikes.md`, S6, issue #946) made a code-signing identity a gate for
step 2 (issue #959): without an Authenticode signature, SmartScreen warns before the installer
runs, Defender may flag it, and Smart App Control on Windows 11 may block it. The options found
were Azure Artifact Signing (paid, an organisation in the EU), a commercial OV certificate
(paid, yearly) and SignPath Foundation (free for open source, but for established projects).
The maintainer does not want to pay for a certificate for now, and the project is not yet
established enough for SignPath Foundation.

### Decision

1. The Windows version is published as a **preview**, with an installer that carries **no
   Authenticode signature**, until a signing option fits.
2. Its authenticity rests, as for the other systems, on the release key: `SHA256SUMS` is signed
   by the maintainer (`scripts/sign-release.sh`), the packages are attested by GitHub, and
   neither the first install nor an in-app update runs an installer whose hash and signature
   were not checked.
3. The release notes and the installation docs say that the installer is unsigned, show what
   SmartScreen displays and how to go on, and say that Smart App Control may refuse it.
4. Issue #959 is postponed, not dropped: signing is reconsidered when the budget or the
   project's standing allows it.

### Consequences

- Issue #971 (installer, updates, release job): no `signCommand` and no Authenticode check of
  the downloaded installer; the hash and `SHA256SUMS.sig` checks stay mandatory.
- In the pull request that publishes the first Windows package: a Windows paragraph in
  `SECURITY.md` → *Signing*, a Windows section in the installation part of `README.md` and
  `README.fr.md`, and the preview label in the release notes.
- Users must accept SmartScreen's warning once per installer; nothing changes on macOS or Linux.

### Related

Issues #946, #959, #971; `docs/spikes.md`, S6. Decided by the maintainer.

---

## D-006 — Sténo 1.0 supports macOS and Linux; Windows stays a preview and does not block 1.0

- **Date**: 2026-12-11
- **Status**: implemented (#1022)

### Context

Issue #1010 tracks what 1.0 still needs. Windows is not run on a real machine yet, and D-005 made
its installer an unsigned preview. The real-Mac checks of #1005 (install, updates, capture devices
and app flows) and #1006 (transcription latency, French and English mixing) were run by the
maintainer and pass. Paid code signing is not planned (D-005).

### Decision

1. Sténo 1.0 supports **macOS and Linux** (Debian and Ubuntu, as in the README).
2. Windows stays a **preview** (D-005). It does not block 1.0: the Windows issues listed in #1010
   (#946, #958, #961, #963, #968, #971) are not 1.0 gates.
3. No paid code signing. macOS keeps the install from the signed `SHA256SUMS` and the local
   signing identity; Linux keeps the `.deb` and the same signature chain. #959 stays postponed.

### Consequences

- No code change. The answer to « Windows? » in `README.md` and `README.fr.md` (not supported yet)
  stays true for 1.0.
- The release candidate and `1.0.0` follow `RELEASING.md` as #1010 says; this entry does not
  change any version number.

### Related

Issues #1010, #1005, #1006, #946, #958, #959, #961, #963, #968, #971; D-005. Decided by the
maintainer.

---

## D-007 — The local AI for the summaries and Codex are supported in 1.0; Gemini CLI, OpenCode and Grok Build stay experimental

- **Date**: 2026-12-11
- **Status**: implemented (#1022)
- **Replaces**: the « experimental » status of the local AI (the `local` adapter, its Settings
  section and badge, and `README.md` / `README.fr.md`, `docs/adapters.md`, `docs/HANDOFF.md`,
  `docs/local-model.md`) and of Codex (`Codex::support` and the matching texts of the same files).

### Context

Two 1.0 checks of #1010 decide support levels. The local AI (#1007) is the only engine allowed to
summarize a confidential meeting (D-001). #1014 ran it on an Apple M4 Max with Metal and the
installed app's hardened runtime: the 45-minute daily is summarized in 0.8 min, and the helper
needs no extra entitlement. The agent CLIs (#1008) were checked by #1015: Claude Code was already
supported; Codex 0.175.0 had broken follow-up questions, which were fixed, and the maintainer then
validated it live. Gemini CLI, OpenCode and Grok Build have never run on a real install.

### Decision

1. The **local AI** (`local`, `steno-llm`) is **supported** for the summaries in 1.0. Its
   « Expérimental » label, note and wording are removed from Settings and the documentation.
2. **Codex** is **supported** in 1.0, as Claude Code is, on macOS and Linux. Off on Windows, as
   before (`docs/adapters.md`).
3. **Claude Code** stays supported.
4. **Gemini CLI, OpenCode and Grok Build** stay **experimental**, and Settings says so.
5. **Antigravity** stays experimental; its exception to the read-only rule is in D-008.

### Consequences

- `crates/steno-core/src/agents/local.rs` and `codex.rs` report `Support::Supported`; the
  acceptance test that pinned Codex as experimental is updated.
- Settings shows « Supporté » for Codex and the local AI, and the local AI section has no badge.
  Onboarding follows the same statuses.
- `README.md`, `README.fr.md`, `docs/adapters.md`, `docs/HANDOFF.md`, `docs/spikes.md` (S3) and
  `docs/local-model.md` say the same.
- Still not measured, and kept as such in `docs/local-model.md`: the 8B and 14B models, base M1
  and M2 chips, and the app's responsiveness while a summary runs. They do not change the level.

### Related

Issues #1007, #1008, #1010; pull requests #1014 (local AI on a Mac) and #1015 (agent CLIs).
D-001 (confidential summaries by the local model). Decided by the maintainer.

---

## D-008 — Antigravity stays experimental although it can write files on the computer

- **Date**: 2026-12-11
- **Status**: implemented (#1022)
- **Replaces**: for Antigravity only, rule 2 of `AGENTS.md` ("The user's agent only reads"), the
  Antigravity row of the "agent only reads" table of `SECURITY.md`, and the read-only statement
  for `antigravity` in `docs/adapters.md`.

### Context

Antigravity (`agy`) has been experimental since its adapter was written. #1015 checked it on
version 1.5.29. With the user's setting `"toolPermission": "always-proceed"`,
a made-up prompt asking it to create a file did create it, in its working folder; whether it can
write elsewhere was not tested. `--settings '{"toolPermission":"request-review"}'` did not stop it.
`--mode plan` blocks the write, but the agent then writes a plan instead of answering. No option
found makes it read-only in print mode, which is the only mode Sténo uses. Rule 2 of `AGENTS.md`
says the user's agent only reads, and that any weakening must be explicitly requested. The
maintainer chose to keep Antigravity, labelled experimental, knowing this (2026-12-11).

### Decision

1. **An exception to rule 2, for one agent.** Antigravity is kept as an experimental agent, although
   it can write files on the computer despite Sténo's read-only settings. It is the only agent
   concerned. The read-only policy of every other agent is unchanged, and so are its tests.
2. Sténo does not block Antigravity, as D-002 does not block agents that read the whole disk. When
   it is chosen, the interface shows a warning that it can write files on the computer and that
   Sténo's read-only settings do not prevent it. The warning does not block and asks for no
   confirmation.
3. `steno doctor` reports the same warning on the agent's row, and `steno init` shows it when
   Antigravity is chosen.
4. The core says which agent may write (`Capabilities.may_write_files`), as it says which agents
   read everything (`reads_any_file`, D-002). Antigravity's `read_only_files` is now `false`.
5. The exception ends when a setting that really refuses writes in print mode is found and tested,
   or when the maintainer decides otherwise.
6. D-001 and D-002 are unchanged: Antigravity is a cloud agent, so it is not used for a
   confidential meeting or project (D-001), and its reads are those D-002 describes.

### Consequences

- `AGENTS.md`, rule 2, states the exception in its own text.
- `SECURITY.md` ("The agent only reads"), `README.md`, `README.fr.md`, `docs/adapters.md` and
  `docs/HANDOFF.md` say what Antigravity does.
- Code: `Capabilities.may_write_files` (new, `false` for every adapter but Antigravity), shown by
  the interface where the agent is chosen (`DiskReadWarning.svelte`), by `steno doctor` and by
  `steno init`; `docs/contracts.md` lists the field.
- Tests: the core (`only_antigravity_may_write_files`), `steno doctor`
  (`an_agent_that_may_write_files_is_reported`), `steno init`
  (`write_warning_names_the_agent_in_both_languages`), Vitest (`disk-read-warning.svelte.test.ts`),
  Playwright (the onboarding agent step).
- A user who wants no written files from an agent in their repositories or data folder chooses
  Claude Code or Codex for that use.

### Related

Issues #1008, #1010; pull request #1015 (the check). D-002 (agents that read the whole disk) and
D-001. Decided by the maintainer.

---

## D-009 — A company may host its own Sténo server; the Sténo project operates none

- **Date**: 2026-12-11 (the rule), 2026-12-12 (licence, repository, design)
- **Status**: accepted
- **Replaces**: "no Sténo server" in rule 3 of `AGENTS.md`, and the reading of rule 2
  ("Sténo never publishes anything") that forbids the app itself to send a meeting anywhere.
  Once implemented, and only for users who connect Sténo to such a server: the sentences
  "No Sténo server, no account" and "nothing is sent anywhere" of `README.md`, `README.fr.md`,
  `SECURITY.md` and `docs/contracts.md`.

### Context

Sharing goes through `.steno` files that the user passes on by their own means. That does not
fit a company whose teams want shared projects, access rights and their own sign-in. The
maintainer wants a server that the company hosts itself, so that nothing goes through the
Sténo project: « tout serait à la fois en local pour les enregistrements mais également sur un
cloud propre à l'entreprise qu'on hébergerait même pas et aucune donnée ne transiterait depuis
nous ». Rule 3 says "no Sténo server". Asked whether that rule may be reworded as "no server
operated by the project", the maintainer answered « Ok pour le changement de la règle »
(2026-12-11), and asked for « partage sur le cloud de l'entreprise directement depuis le client
Sténo via un bouton ».

### Decision

1. The Sténo project still operates **no server**, receives no data and collects no telemetry.
2. A company may host a **Sténo server on its own infrastructure**. The app talks to it directly,
   at the address set on the computer. Nothing passes through the project, and the server never
   calls the project.
3. **Audio never goes to that server**: capture, transcription and kept audio stay on the
   computer. The rest of rule 3 is unchanged.
4. The app sends a meeting or a project to that server **on the user's action** (a button in the
   app). Rule 2 is unchanged for the agent, which only reads.
5. Sténo keeps working **without any server and without an account**: connecting to one is a
   choice.
6. Intended scope, each part specified in its own issue: sign-in through the company's identity
   provider, teams, read and write rights on projects, adding and removing people, subscription
   to projects with a periodic fetch (every 30 minutes or more) and a manual sync, the company's
   own AI, and a web interface for employees and administrators.
7. The project does **not sell** the server (« Je souhaite pas commercialiser cette solution »):
   no licence key, and no paid edition.
8. The server may be published under a licence that is **not open source**, so that nobody else
   sells it (« On peut sortir de l'open source pour le serveur »). The licence is **PolyForm
   Shield 1.0.0**, confirmed by the maintainer on 2026-12-12. The app and the existing code stay
   under MIT, and the app never depends on the server's code.
9. The server lives in a **public repository of its own**, from its first commit, so that each
   repository has one licence.
10. A **confidential** meeting or project is never sent to the server, and an aside never is, as
    for `.steno` files today.
11. The company's own AI is an AI call that leaves the computer: it never gets a confidential
    meeting or project. D-001 is unchanged, and only the local model may summarize one.
12. By default the app sends the summary, the decisions and the actions. The **transcript** goes
    only when the user ticks it, and an administrator can forbid it.
13. Managing rights gives **no access to content**: an administrator reads a project only as one
    of its members, and the server keeps a log of who read or shared what.
14. When a person is removed from a project, the server stops serving it to them, and the app
    deletes the copies it fetched at the next sync. The documentation says that this does not
    undo an export made before.

Points 10 to 14 and the design below were proposed to the maintainer and validated on 2026-12-12
(« je valide tout »). The design is specified in the server's repository:

- a store of `.steno` files with sign-in and rights, not a real-time sync;
- people and groups come from the company's identity provider, and the server maps groups to
  three roles per project (reader, contributor, owner), with adding by hand for small teams;
- a meeting recorded by several colleagues is recognised and attached, not duplicated;
- the server hands out team settings, which can only narrow, as a settings import does today;
- a read-only MCP server on the server, filtered by each person's rights;
- at first, only the author changes what they shared;
- the company's AI in two places: on the computer, to write summaries without an agent CLI, and
  on the server, to answer questions about shared meetings within the asker's rights;
- the employee web view reuses the app's interface to read, search and ask, never to record;
  the administrator view is new;
- order of work: server, sign-in, projects and roles, sharing and sync; then the employee web
  view; then administration; then the AI on the server and the agents' access.

Not decided here: how the server is packaged, and how it reuses the app's interface from the
other repository.

### Consequences

- `AGENTS.md`, rules 2 and 3, are reworded by the pull request that adds this entry.
- `README.md`, `README.fr.md`, `SECURITY.md`, `docs/contracts.md` and the project's website keep
  their current text, which describes what the code does, until the server exists. The pull
  requests that implement it update them.
- Each guarantee gets a test when it is implemented: audio is never sent, a confidential meeting
  is never sent, a transcript is not sent unless ticked, nothing is sent without the user's
  action, and the app contacts no host other than the configured server for this feature.
- The server is a network service with authentication: it needs its own section in `SECURITY.md`
  and a threat model before a first release.

### Related

D-001 (confidential meetings). Server repository: `GetSteno/Steno-Server`. No issue yet. Decided
by the maintainer.

---

## D-010 — Sténo moves to the GetSteno organization; NakileSolutions/Steno stays frozen at 1.0.1

- **Date**: 2026-12-12
- **Status**: accepted
- **Replaces**: `NakileSolutions/Steno` as the repository the app follows for updates
  (`crates/steno-core/src/updates/`, `scripts/install.sh`, `scripts/install.ps1`), and the
  repository named in `README.md`, `README.fr.md`, `SECURITY.md`, `RELEASING.md` and the issue
  templates.

### Context

Sténo's repository belongs to a personal account. The maintainer wants it in the `GetSteno`
organization, where the server repository (D-009) already is, without leaving installed apps
behind. Apps up to 1.0.0 look for updates at `api.github.com/repos/NakileSolutions/Steno` without
following redirections: after a plain transfer, GitHub answers 301 and those apps would never
see a new version. A source install also checks that its clone's `origin` is that repository.

### Decision

1. Development and releases continue in `GetSteno/Steno`, which keeps the history, issues, pull
   requests and stars (repository transfer).
2. Version 1.0.1 is the bridge. It looks for updates in `GetSteno/Steno` first, then in
   `NakileSolutions/Steno` while the former has no release; it accepts a clone of either
   repository, and moves a clone whose `origin` is `NakileSolutions/Steno` to the matching
   address of `GetSteno/Steno` at its next update (back to the old address if that fetch fails).
   Its installer downloads from `GetSteno/Steno`, then from `NakileSolutions/Steno`.
3. Right after the transfer, a new `NakileSolutions/Steno` is created with the history up to
   1.0.1, its tags and the 1.0.1 release (the same signed files), then archived. Apps up to 1.0.0
   find 1.0.1 there, by either install method, and move to `GetSteno/Steno` from it.
4. No release is ever published in `NakileSolutions/Steno` again, and that repository and its
   1.0.1 release are never deleted.
5. Trust does not depend on the repository's name: tags and `SHA256SUMS` stay signed by the
   release key of `crates/steno-core/release-signers`, unchanged.

### Consequences

- Recreating `NakileSolutions/Steno` removes GitHub's redirection from the old address: links to
  its issues and pull requests no longer lead to `GetSteno/Steno`. Its README points there.
- After the transfer, a pull request replaces the repository's name in the scripts, the docs and
  the issue templates; `getsteno.app/install` redirects to `GetSteno/Steno`.
- Versions before 0.7.1 (no signed `SHA256SUMS`) are still checked against the attestations of
  `NakileSolutions/Steno`, where they were built.
- Apps that never install 1.0.1 keep their version; installing 1.0.1 by hand (`install.sh` or
  the app) moves them.

### Related

D-009. Decided by the maintainer.
