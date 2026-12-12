# Contracts between components

This document fixes the interfaces between the four areas (audio sidecar, Rust core,
post-processing/CLI, Tauri app). Any change goes through an update of this file.

Contents:
- [Compatibility](#compatibility): what 1.0 keeps stable, and what stays internal
1. SQLite schema
2. `steno-audio` sidecar protocol (JSON lines)
3. `AgentAdapter` trait
4. Settings (JSON in the database, TOML for import/export)
5. App API: Tauri commands and events
6. Sample files (`fixtures/`)
7. HTTP backend (`steno serve`): e2e tests and development without Tauri
8. Desktop app: command-line actions
9. Inputs: the data that reaches Sténo from outside, and their contracts

> **Product rule**: listening **never** starts automatically and **never** stops
> automatically. A detected call (Teams, Slack, Zoom…) gives at most a notification offering to
> start; stopping is done by the user (status bar menu, shortcut, app) or by voice
> (« Sténo, arrête l'écoute », "Sténo, stop listening", intent `stop`).

## Compatibility

What users, their scripts and other tools may rely on. From version 1.0 until 2.0, the
**stable** interfaces below keep working across every 1.x version; everything else is
**internal** and may change in any version, without notice.

**How a stable interface evolves within 1.x**: only by additions (a field, an option, a command,
a tool, a setting). Readers of Sténo's files ignore fields they do not know, so a file written
by a later 1.x still opens in an earlier one as long as its format version is the same; scripts
and tools reading Sténo's outputs should ignore unknown fields too. Nothing stable is renamed,
removed or given another meaning before 2.0: what is to go is first marked deprecated in this
document and in the release notes of a 1.x version, and keeps working until 2.0.

### Stable

| Interface | What stays stable | Where |
|---|---|---|
| `.steno` files (meetings, projects, `.zip` archives of them, protected or not) | `manifest.json` with `"format": "steno"`, `"version": 1`, and the fields of each entry. A file written by any 1.x opens in every later 1.x. A file whose `version` is higher than the reader knows is refused with « this file was made by a newer version of Sténo », never read in part. | [`.steno` files](#steno-files) |
| Project templates (TOML, `steno_format = 1`) | Keys and sections. A template from any 1.x imports in every later 1.x; a higher `steno_format` is refused with a message, nothing created. | [Project template import](#project-template-import) |
| MCP server (`steno mcp`) | Tool names, their parameters (names, types, defaults, limits only raised) and the fields of their results, including paging (`offset`, `limit`, `next_offset`). Not stable: the tools' descriptions and error texts. | [MCP requests](#mcp-requests), `crates/steno-cli/src/mcp.rs` |
| `steno` CLI | Commands, their options and arguments, exit codes, and machine-readable outputs: the JSON of `steno settings show`, the files `steno export` writes. Not stable: human-readable text on stdout and stderr (it follows the interface language and may be reworded), the `--help` texts. | [`docs/cli.md`](cli.md) |
| Desktop app actions (`steno-app --toggle`, `--aside`, `--note`, `--mark`, `--show`) | The options, used by desktop shortcuts. | [§8](#8-desktop-app-command-line-actions) |
| Team settings (TOML, [`docs/team-settings.example.toml`](team-settings.example.toml), `steno settings export` / `import`) and saved settings | Sections and keys: a file exported by any 1.x imports in every later 1.x, and settings saved by any 1.x load in every later one, a value whose default changed keeping the value the user saved. Unknown keys are ignored; a file with a higher `steno_format` is refused with a message, nothing changed. | [§4](#4-settings) |
| Data folder | An update never loses data: the database is updated in place by the core's migrations, after a backup (`backups/avant-migration-v<N>-<time>.db`). | [`docs/files.md`](files.md), [§1](#1-sqlite-schema) |
| Markdown and note-vault exports (`steno export`, automatic export) | File names (`<meeting id>.md`, `<YYYY-MM-DD> <title> [<short id>].md`) and the note-vault YAML header fields (`date`, `project`, `participants`, `tags`, `duration`, `steno_id`). Not stable: the body's headings and wording (they follow the interface language). | [§4](#4-settings), `privacy.auto_export_vault` |

**Downgrades are not supported.** A database written by a newer version is refused at start
(« schema version N, this version knows up to M ») and left unchanged: install the newer version
again to use it. Files from a newer format version are refused as above.

### Internal

These may change in any version, without notice or deprecation:

- the HTTP backend (`steno serve`, [§7](#7-http-backend-steno-serve)) and the app API
  ([§5](#5-app-api-tauri-2)): made for Sténo's own interface and tests;
- the sidecar protocol ([§2](#2-steno-audio-sidecar-protocol)): the sidecars ship with the core;
- the SQLite schema ([§1](#1-sqlite-schema)): only the core writes it (`steno mcp` reads it
  through the core); read your data through the MCP server, the CLI or the exports instead;
- the `AgentAdapter` trait ([§3](#3-agentadapter-trait)) and the Rust crates' APIs;
- the prompts, `agent/INSTRUCTIONS.md` and the playbooks, and the run files written for the agent
  (`runs/`). A copy of an instruction or playbook placed in the data folder
  ([`docs/files.md`](files.md)) replaces the built-in one as it is: after an update, copy the
  template of the new version again.

A pull request that changes a stable interface says so in its description and keeps
compatibility as above (`prepare-pr` skill).

---

## 1. SQLite schema

File: `~/Library/Application Support/Steno/steno.db` on macOS,
`~/.local/share/Steno/steno.db` on Linux, `%LOCALAPPDATA%\Steno\steno.db` on Windows (not
supported yet, #946) (environment variable `STENO_HOME` to change the folder, used by the tests).
Pragmas at every open: `journal_mode=WAL`, `foreign_keys=ON`, `busy_timeout=5000`.
File permissions: `0600` (on Windows, the owner-only access list of the data folder: the user, `SYSTEM` and the administrators, protected from the parent folder and inherited by every file inside). Migrations: `crates/steno-core/src/db/migrations/NNN_*.sql`,
applied by `rusqlite_migration` (`user_version`). A `VACUUM INTO` backup is made before any
migration of a non-empty database.
A database whose `user_version` is higher than the number of migrations this version knows
(written by a newer Sténo, then a downgrade) is neither migrated nor changed: `Db::open` refuses it
with a message saying so, that the data is intact and to install the newer version again. The app
shows it in its startup error dialog, the CLI prints it, both in the user's language.

Timestamps: ISO 8601 text with time zone offset (`2026-11-26T10:41:12+01:00`). Booleans: `INTEGER` 0/1.
A time keeps the offset of the moment it was written (travel, DST change), so two times may carry
different offsets: queries compare and sort meeting start times, summary dates and project status
dates as instants (`unixepoch(...)`), never as text.

The reference schema is the one in `PLAN.md` §3, with these **additions**:

```sql
-- History of the summary's versions (the current version stays in `reports`).
CREATE TABLE report_versions (
  meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
  version INTEGER NOT NULL,
  markdown TEXT NOT NULL, generated_at TEXT, provider TEXT, model TEXT,
  correlated INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (meeting_id, version));

-- Drafts produced by the AI (suggested Jira comment, message…), never published.
CREATE TABLE drafts (
  id INTEGER PRIMARY KEY, meeting_id TEXT REFERENCES meetings(id) ON DELETE CASCADE,
  kind TEXT, target TEXT, body TEXT, created_at TEXT);

-- Runtime state shared app <-> CLI (the app's heartbeat, etc.).
CREATE TABLE runtime (key TEXT PRIMARY KEY, value TEXT, updated_at TEXT);
```

- `ON DELETE CASCADE` foreign keys on every child table of `meetings`
  (`segments`, `speakers`, `notes`, `requests`, `reports`, `report_refs`, `decisions`,
  `actions`, `report_versions`, `drafts`). `jobs.meeting_id` has no foreign key.
- Indexes: `segments(meeting_id, seq)`, `requests(meeting_id, created_at)`,
  `jobs(status, id)`, `actions(status)`, `meetings(started_at)`.
- FTS5 `segments_fts` and `reports_fts` are external-content tables: they are kept up to date
  by `AFTER INSERT / UPDATE / DELETE` **triggers**.
- `jobs.status`: `pending | running | done | error | cancelled`. When the app starts,
  `running` jobs go back to `pending` (`attempts + 1`, abandoned after 3 attempts).
  A job abandoned after 3 interrupted attempts ends as a failed one does: in the same transaction,
  an abandoned `report` moves its meeting from `ended` or `processing` to `error` (`done` if it is
  confidential) unless another `report` or a `diarize` of it is still to come, and an abandoned
  `request` or `control` job moves its request to `error`; then the user is told as on a failure,
  an abandoned `diarize` still queues the `report`, and the recording goes once nothing needs it
  (0-day retention).
- `requests.status`: `queued | running | done | error | cancelled | refused`.
- `runtime` key `app_heartbeat`: updated every 5 s by the app. The CLI considers that the app
  is running if the heartbeat is less than 15 s old; otherwise it runs the job itself.
  A heartbeat whose process no longer exists is stale too, however recent (a crash).
  A heartbeat dated more than 5 s ahead of the clock (written while the clock was ahead) is
  stale.
  A single process owns the heartbeat: a core does not overwrite another process's fresh
  heartbeat (`steno serve` next to the app), takes it over once it is stale, and only
  marks it stopped on shutdown if it owns it. A core starting while another process's
  heartbeat is fresh leaves the meeting marked `live` alone (it belongs to that process);
  otherwise it closes it (crash recovery). A core that left it alone closes it later, once it
  owns the heartbeat and the other process is gone (never on a stale heartbeat alone: that
  process may only be stalled), and once it records no meeting itself.
  Only the heartbeat owner runs the job queue: a core starting while another process's
  heartbeat is fresh (`steno serve` or `steno daemon` next to the app) neither puts the
  `running` jobs back to `pending` nor claims jobs; the jobs it queues (UI requests,
  reports…) are run by the owner. Once it takes the heartbeat over, it recovers the
  `running` jobs left by the previous owner, then claims jobs; a core that loses the
  heartbeat stops claiming new jobs.
  The CLI drains the queue without taking the heartbeat (`ask`, `jobs --run`): its claims are
  `drain:<id>:<claim id>`, and while it lives it holds a lock on `drain-<id>.lock` next to the
  database. A core leaves those `running` jobs alone while the lock is held, and recovers them
  once it is free or the file is gone. The CLI claims no further job once another process owns
  a fresh heartbeat.
- `jobs.type = 'control'`: « arrête l'écoute » or « annule » asked from a process that does
  not own the heartbeat (`steno ask`) while another one does. The request stays `queued`
  and the owner runs it (live session, agents' cancellation tokens). Not an AI job: it
  never waits behind `agent.max_parallel`.
- `jobs.type = 'diarize'`: retranscription with the final model, then diarization, of a
  finished meeting. One runs at a time (both load large models in the audio sidecar and
  read the whole recording); the others stay `pending` until it ends. Not an AI job: it
  never waits behind `agent.max_parallel`. A core without a live session (`steno jobs --run`,
  `steno ask` while the app is not running) never claims it: it stays `pending` for the app,
  which alone reaches the sidecar (run without it, the summary would name nobody and delete the
  recording). `steno jobs` marks it as waiting for the app.
- `steno jobs` lists a pending job whose `not_before` is still to come with that time, in local
  time ("prévue à 10:47"), and a project job with its project (`projet 7`); `steno jobs --run`
  leaves such jobs for later and says how many and when the next one starts.
- `jobs.type = 'request'`: someone is waiting for its answer. Pending `request` jobs are claimed
  before any other job (oldest first among them, then the other jobs oldest first), and may use one
  slot beyond `agent.max_parallel`: background AI jobs (`report`, `correlate`, `check_actions`,
  `project_status`) only start while fewer than `agent.max_parallel` AI jobs run, so up to
  `max_parallel + 1` run when a question comes while they take every slot. A question is never
  queued behind summaries, correlations or project updates: it starts at once even when they take
  every slot, and the next one waits for the next free slot.
- `jobs.type = 'report'`: `regenerate_report` never queues a second one for a meeting. A `report`
  still `pending` (context delay, agent quota, local AI) starts at once, with the current settings
  (its `origin` goes); one `running` refuses the call (« un compte rendu est déjà en cours de
  rédaction »), and so does a `planned` or `live` meeting. While the meeting's `diarize` job is
  `pending` or `running`, the call marks it (payload `summary: true`) and the summary is queued as
  that job ends, however it ends.
- **When a summary is queued without being asked**: only with `report.auto_summary` (§4). After
  the end of a meeting (or after its `diarize` job), with `not_before` = end + `context_delay_s`;
  after a merge of a `.steno` file; when an ended meeting without a summary is made confidential
  and the local AI is ready. Without it, nothing writes a summary: an ended meeting is `done`
  (after its diarization, which still runs, `ended` meanwhile), the "meeting ended" notification
  offers to write one, and `report_now` or `regenerate_report` queue it. A summary already on its
  way (queued, or asked during the diarization) is kept when the meeting is made confidential, and
  written by the local AI. Everything that follows a summary (correlation, automatic export,
  project status, proposed speaker names) happens only once one is written.
- **Window after a stop** (`report.ask_context_on_stop`, §4): when the user stops listening
  (`stop_meeting` from any window, the shortcut, the voice command), never on a shutdown, a quit
  or the recovery of a crash, and never for a confidential meeting, the core keeps the meeting's
  id until `take_stop_prompt` and emits `steno://stop-prompt`. The desktop app then shows the main
  window (creating it if needed). A new meeting drops the request. With `auto_summary` and a
  delay of 0, the summary waits for `report_now` for 10 minutes at most, so that the window can
  be used.
- **Resuming a stopped meeting** (`resume_stopped_meeting`, only ever on the user's request): the
  last meeting that ended (`runtime.resumable_meeting`, removed when another meeting starts), for
  15 minutes after its `ended_at`. The same row goes back to `live` (`ended_at` cleared,
  `started_at` kept; the calendar event and participants are not looked up again; "confidential"
  ticked before listening applies). Its recording and sentence times go on where they stopped, and
  the speakers recognised live are numbered after the earlier ones. Its `report`, `correlate` and
  `diarize` jobs are removed, waiting or running, and nothing a running one produces is saved; they
  are queued again at the next stop, over the whole meeting. A summary already written stays, as
  does its version history. A `report`, `correlate` or `diarize` job never touches a `live`
  meeting, and `regenerate_report` and `correlate` are refused for one. When the
  recording was already deleted (audio retention), the new one holds silence up to the last
  sentence, noted in `recorded-from` (seconds) in the meeting's audio folder: sentences before it
  are not transcribed again.
- **Overdue actions reminder**: when listening starts in a meeting of a project (or a meeting
  being listened to is attached to one), a notification lists its overdue open actions (due date
  `YYYY-MM-DD` before today, not from confidential meetings; free-text due dates never count),
  linking to `/projects/<id>?tab=actions`. Only a reminder: nothing starts or changes.
- `jobs.type = 'check_actions'` (payload `{"project_id": n}`, no `meeting_id`): read-only check
  of a project's open actions by the agent (search use, the project's agent if it sets one),
  with the project's correlation sources and budget. Up to 30 open actions, most recent first,
  never those of a confidential meeting. Refused when the project is confidential or the
  correlation is off (settings or project), when there is no open action or no readable source,
  or while another check of the project is pending. The answer's `{"checks": [{id, status,
  evidence, url}]}` is kept only for the ids sent, with a known status (`unknown` otherwise) and
  an http(s) link, and only while the action is still the same (text, meeting) and may still be
  read; nothing else changes (an action is only closed by the user). Without a readable `checks`
  array the job fails. An AI job.
- `jobs.type = 'project_status'` (payload `{"project_id": n}`, no `meeting_id`): the agent (summary
  use, the project's agent if it sets one, no tool) rewrites the project status from its last 6
  summaries (without the correlation section), up to 30 open actions, 20 decisions and the
  previous status, never from a confidential meeting. Refused for a confidential project or a
  project without a summary. Queued by `refresh_project_status`, then after each new summary of
  a project that already has a status (not archived, not confidential). The answer's
  `{"context_proposal": "…" | null}` is kept only when it differs from the base context (8,000
  characters at most). The status is `stale` once a summary exists that it was not written from; one
  that ended while the status was being written queues another update. An AI job.
- **Withdrawn meetings and projects**: a meeting made confidential, deleted or moved out of its
  project, and a project made confidential, deleted or merged, change in one transaction with what
  depends on them. The status and base context proposal of the project the meeting leaves are
  forgotten (the status is written again after the next summary, as long as the user asked for one),
  and so are the agent sessions and the action checks of its meetings (`projects.source_rev` is
  raised, once per change). A meeting in which nothing was said, written or answered takes nothing
  away. Answers that may quote what was withdrawn stay, but are not sent to an agent again
  (`requests.context_project` / `context_rev`). Runs in flight that read what was withdrawn are
  stopped and their answer is dropped, even when it comes anyway (checked again in the transaction
  that saves it). A request ends `cancelled`. A `check_actions` or `project_status` job starts again
  from what it may still read, or not at all. In the same project, a `report` or a `correlate`
  starts again with what the settings say now. In another project (or none), a `report` only starts
  again with the same agent and model, and a `correlate` only where the correlation is automatic, with
  the same agent and model and no more repositories or connectors; otherwise the job ends in error with
  the usual notification (and the meeting in `error` for a summary): nothing is sent that the user did
  not ask for. A `correlate` whose meeting is now where the correlation is off ends `cancelled`, without
  a notification. The same holds
  for a `correlate` job, or a job queued again, whose meeting changes project while it waits (payload
  `origin`: project, agent, model, repositories and connectors it was queued with). Joining a first project
  that is not confidential withdraws nothing: what was already sent is answered; a request still being
  prepared is prepared again for the project; a `correlate` that waits runs if its agent and model are
  the same and it reads nothing more. Pending jobs and requests of a confidential or deleted
  meeting or project are cancelled, questions about a deleted project included (they never become
  questions about every meeting). What is already written in the saved summaries of **other**
  meetings is theirs: an action or a decision of the withdrawn meeting that they restate stays there,
  and is read with them, until they are written again; a due date that it gave to an action of another
  meeting stays with that action.
- **Policy reads fail closed**: a project, or its `repo_ids`, `connectors` or `agent`, that cannot be
  read is an error, never "no restriction"; an agent run is refused when its meeting or its project
  is confidential or missing.
- **Texts of another version**: `jobs.type` is one of `request | report | correlate | check_actions |
  project_status | diarize | control | export`; a job of any other type is neither run nor listed (it
  is still recovered at startup, and deleted with its meeting). A `correlation` (of a meeting, a project
  or the saved settings) other than `off | on_demand | auto` reads as `on_demand`, and is refused when it
  is saved or imported (a project template drops it). A `check_status` other than `done | in_progress |
  not_started | unknown` reads as `unknown`.
- `jobs.status`: a `request` job abandoned after 3 attempts also moves its request to
  `error`. A request is only set `running` from `queued` or `running` (never after a
  cancellation), and an end never replaces a cancellation, for a request or a job; a job's end is
  only recorded by the run that claimed it (`jobs.claim`). `requests.error` is written in the
  settings' language. Whatever language a row was written in (older versions wrote French), the
  `Request`s that `get_meeting`, `recent_requests` and `steno://request` return carry `error`, and
  the `summary` and `answer_md` of a `refused` or `cancelled` request, in the settings' language when
  the text is a known core message; the summary and answer of other requests are left as they are.
  Every failure
  after a request is `running` ends it. The payload of a question about a project also holds its
  `project_id`.
- **Agent out of quota** (`AgentError::QuotaExhausted`, see §3): a `report`, `correlate`,
  `check_actions` or `project_status` job does not fail. It goes back to `pending` with
  `not_before` set just after the reset time the CLI gave (one minute later), or, without one, after
  15 min, 30 min, 1 h, then every 2 h; its `attempts` start over, `error` keeps the cause, and its
  payload holds `quota: {agent, tries, since}`. Its meeting stays `processing`; the user is told once
  (« ⏳ Compte rendu en attente de quota »…, with the retry time), and `get_meeting_context`
  returns `quota`. `report_now` and `regenerate_report` start a waiting summary at once (and
  `report_now` a waiting correlation). A job still out of quota 8 days after the first deferral
  fails as usual. Another agent only takes such a job over when the user picks it
  (`retry_with_agent`) or turned on `agent.quota_backup` (§4). A `request` fails at once, with a translated message (« Quota de Codex épuisé.
  Réessayez plus tard ou choisissez un autre agent dans les réglages. ») instead of the CLI's text.
- `jobs.status`: a job whose task panics moves to `error` (« tâche interrompue par une erreur
  interne »), and so does its request when it is still `queued` or `running`; the job's
  concurrency slot is freed. As on an ordinary failure, a panicking `report` moves its meeting
  from `ended` or `processing` to `error` (`done` if it is confidential), and a panicking
  `diarize` still queues the `report`. `control` and `export` jobs run at most 4 at a time,
  outside the AI and `diarize` limits.
- `runtime` key `settings_rev`: new random value on every settings save. A running core
  checks it every 5 s and reloads the settings (`steno://settings`) when another process
  (`steno settings import`, `steno init`, `steno serve`) saved them. The app then applies them
  as after a save from its own windows: menu labels, global shortcuts (re-registered only when
  they changed) and the windows' theme.
- Backups, in `backups/` next to the database (mode `0600`): `steno-YYYY-MM-DD.db` taken by the
  maintenance task, at most 7, none older than 7 days or than `transcript_retention_days` if
  shorter; `avant-migration-v{N}-{YYYYmmdd-HHMMSS}.db`, the last 2 (none older than the
  retention either). `runtime` key `backups_outdated` (new random value): set when meetings
  are deleted (`delete_meeting`, `delete_project` with its meetings) or a retention purge
  deletes transcripts. Within a minute (or at the next start), the maintenance task takes
  today's backup again, deletes every other backup of both kinds, then clears the key if it
  still holds the value it read.
- Maintenance pass (20 s after start, then every 6 h): transcript retention (settings, then
  each project), backup refresh, backup pruning, today's backup, audio cleanup. Each step runs
  even when another one failed; each failure is logged with its cause. `runtime` key
  `backup_failure` (JSON `{since, error, notified}`): set when writing a backup fails (`since`:
  first failure in a row, `notified`: day of the last notification, at most one a day);
  deleted once a backup is written. `steno doctor` shows it as a "Sauvegardes" warning.
  Maintenance runs on a blocking thread, and a backup reads on its own read-only connection, so
  the transcript, the heartbeat and the API do not wait for it. `delete_all_data` waits for the
  backup being written.
- Write transactions use `BEGIN IMMEDIATE` (the app and the CLI share the database).

Migrations after `001_init.sql` (the schema above):

| Migration | Change |
|---|---|
| `002_call_app.sql` | `meetings.call_app TEXT`: call app of the meeting (`teams`, `slack`, `zoom`…). |
| `003_context.sql` | `meeting_context(meeting_id PK, text, template, updated_at)`: free-text context and report template of a meeting; `context_files(id, meeting_id, name, kind, size, text, truncated, added_at)`: attached documents (extracted text), index `context_files(meeting_id, id)`. |
| `004_job_not_before.sql` | `jobs.not_before TEXT` (UTC, RFC 3339): a job waits until that time (delay left after the meeting to add context before the report is written; next try of a job whose agent is out of quota). |
| `005_planning.sql` | `meeting_context.event_id TEXT`: link to the calendar event; `meeting_participants(id, meeting_id, name, email, source DEFAULT 'manual')`: invited participants, index `meeting_participants(meeting_id, id)`. Planned meetings use `meetings.status = 'planned'`, with `started_at` set to the scheduled time. |
| `006_projects.sql` | `projects(id, name, context DEFAULT '', template, archived DEFAULT 0, created_at, updated_at)`: meetings grouped by hand, with a base context (free text) and a report format; `project_files(id, project_id, name, kind, size, text, truncated, added_at)`: documents of the base context (`ON DELETE CASCADE` on `projects`), index `project_files(project_id, id)`; `meetings.project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL`: a meeting belongs to at most one project, deleting a project detaches its meetings; index `meetings(project_id, started_at)`. |
| `007_project_language.sql` | `projects.language TEXT`: spoken language of the project's meetings (ISO 639-1, one of the retranscription languages), `NULL` = the settings'. |
| `008_project_settings.sql` | `projects.repo_ids TEXT`, `projects.connectors TEXT` (JSON arrays, `NULL` = all those checked in Settings), `projects.correlation TEXT`, `projects.confidential INTEGER DEFAULT 0`, `projects.retention_days INTEGER`: settings that narrow the global ones for the project's meetings. |
| `009_project_agent.sql` | `projects.agent TEXT`: agent, model and reasoning effort per use (`search`, `summary`, `quick`, JSON like `agent.tiers`) for the project's meetings; blank fields and `NULL` = the settings'. |
| `010_action_checks.sql` | `actions.check_status TEXT` (`done`, `in_progress`, `not_started`, `unknown`), `actions.check_evidence TEXT`, `actions.check_url TEXT`, `actions.checked_at TEXT`: the agent's last check of an open action, a suggestion the user confirms or dismisses; `NULL` = never checked. A new version of a meeting's summary clears the check of each action it writes (see `020`). |
| `011_project_status.sql` | `project_status(project_id PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE, markdown, updated_at, context_proposal)`: the project status written by the agent and the base context update it suggests (`NULL` = none), applied only when the user accepts it. |
| `012_replaced_decisions.sql` | `decisions.replaced_in TEXT REFERENCES meetings(id) ON DELETE SET NULL`, `decisions.replaced_by TEXT`, `decisions.replaced_at TEXT`: a later meeting of the project took a decision that replaces or contradicts this one (`replaced_by`: its text). Deleting that meeting, or a new version of its summary that no longer says so, makes the decision stand again. A new version of the replaced decision's own summary keeps the mark as long as it takes the decision again with the same text once normalized (case, accents and punctuation aside): the row stays, with its id and date, and takes the new wording; a decision it no longer takes is deleted, a new one is a new row. |
| `013_request_project.sql` | `requests.project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL`: a history question about one project's meetings (`ask_history` with `projectId`); `NULL` = all meetings. |
| `014_calendar_series.sql` | `meeting_context.event_series TEXT`, `meeting_context.event_title TEXT`: series and title of the calendar event a meeting is linked to; `project_series(series PRIMARY KEY, project_id REFERENCES projects ON DELETE CASCADE, title, added_at)`: calendar series whose occurrences join a project, index `project_series(project_id)`. |
| `015_project_source_rev.sql` | `projects.source_rev INTEGER DEFAULT 0`: raised each time one of its meetings may no longer be read (made confidential, deleted, moved out), so that a run started before saves nothing; `project_status.inputs TEXT`: the summaries the status was written from (`<count>:<sum of versions>`, `NULL` = written before this column). `requests.context_project INTEGER`, `requests.context_rev INTEGER`: project whose meetings an answer may quote, and its revision then. `jobs.claim TEXT`: the run a job was claimed by. Indexes `actions(meeting_id)` and `jobs(meeting_id)`. Also makes confidential the meetings of confidential projects, and forgets what nothing tells the origin of, when there ever was a project: statuses and proposals, action checks, agent sessions, and the replay of earlier answers. |
| `016_repo_ids_never_reused.sql` | `repos.id INTEGER PRIMARY KEY AUTOINCREMENT` (table rebuilt, rows kept): the id of a removed repository is never given to another one, so a project allowlist can never come to name a repository the user did not choose for it. Also drops from `projects.repo_ids` the ids of repositories removed before (an allowlist left empty becomes `[]`: no repository). |
| `017_shared_meetings.sql` | `meeting_shares(meeting_id PRIMARY KEY REFERENCES meetings(id) ON DELETE CASCADE, share_id TEXT NOT NULL UNIQUE, imported_from, imported_at, exported_at)`: meetings shared as `.steno` files (§5, "`.steno` files"). `share_id`: a random UUID given to a meeting the first time it is exported, or the one of the file it was imported from. For an imported meeting: `imported_from` (sender's name, `NULL` when the file gives none), `imported_at` and `exported_at` (when the file was written: its revision); all three `NULL` for the user's own meeting. "Delete everything" empties it. |
| `018_shared_projects.sql` | `project_shares(project_id PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE, share_id TEXT NOT NULL UNIQUE, imported_from, imported_at, exported_at)`: projects shared as `.steno` files (§5, "`.steno` files", Project files), as `meeting_shares` for meetings. `share_id`: a random UUID given to a project the first time it is exported, or the one of the file that created it, or of the first file whose meetings it took in when it had none; a later file of the same project is then recognised. For a project that came from a file: `imported_from`, `imported_at`, `exported_at` as in `meeting_shares`; all three `NULL` for the user's own project. "Delete everything" empties it. |
| `019_meeting_merges.sql` | `meeting_merges(share_id PRIMARY KEY, meeting_id NOT NULL REFERENCES meetings(id) ON DELETE CASCADE, merged_from, merged_at NOT NULL, exported_at NOT NULL, labels NOT NULL DEFAULT '{}')`, index `meeting_merges(meeting_id)`: meeting files merged into one of the user's meetings (§5, "`.steno` files", Merge). `share_id`: the file's meeting, merged into one meeting at most; `merged_from` (sender's name, `NULL` when the file gives none) and `exported_at` are those of the newest file merged; `labels`: JSON object from the file's speaker labels to the labels their sentences took. `decisions.merged_from TEXT`, `actions.merged_from TEXT`, `report_refs.merged_from TEXT`: the share id of the file a merge added the row from (`NULL` for every other row); a summary or a correlation written again keeps those rows. "Delete everything" empties it. |
| `020_action_sources.sql` | `actions.source TEXT NOT NULL DEFAULT 'summary'`: `summary` (written by its meeting's summary) or `user` (noted by voice or typed while listening, `add_action`); an action saved before is `user` when a note of its meeting has the same text. `actions.due_restated INTEGER NOT NULL DEFAULT 0`: `1` when a later meeting's summary restated the action with a new due date (`continues`), `0` = the date its own summary gave. A new version of a meeting's summary merges its actions instead of replacing them (issue #188): each action it writes takes the row it matches best, each row once: owners that may be the same person (one missing, equal once normalized, or one starting with the other's words) and the same text once normalized, or at least 70 % of their significant words in common (normalized words of 3 characters or more, or holding a digit; Jaccard index) with the same words holding a digit. The row keeps its id, place and status (`done`), takes the new wording, owner (when one is given) and due date, except a due date set by a later meeting (`due_restated`), and loses its check. Other actions are new rows (`open`); the rows left over are deleted, except the user's. Rows a merged file added (`merged_from`) stay out of it, as before. |
| `021_meeting_indexes.sql` | Indexes `decisions(meeting_id)`, `decisions(replaced_in)`, `notes(meeting_id)`, `report_refs(meeting_id)`, `drafts(meeting_id)`: a meeting's rows (its page, its summary, a delete's `ON DELETE` actions) are looked up without scanning the table. No change to the data. |
| `022_meeting_notepad.sql` | Notepad during the meeting (#944): `notes.at_s REAL` (seconds on the transcript's timeline, the base of `segments.t0`, when the note was started while listening; `NULL` for a note added after the meeting), `notes.kind TEXT NOT NULL DEFAULT 'text'` (`text` or `mark`: "mark this moment", `at_s` is the point and the text an optional label), `notes.private INTEGER NOT NULL DEFAULT 0` (started during an aside: never in the summary, exports, `.steno` files, search results for the agent, the MCP server). `notes_fts` (FTS5 on `notes.text`, kept by triggers, filled from the existing notes). A note is addressed by its `id`, or by `(meeting_id, at_s)`: the passage it relates to is read again from the transcript at that time, so it survives re-transcription. |
| `023_meeting_audio.sql` | `meeting_audio(meeting_id PRIMARY KEY REFERENCES meetings(id) ON DELETE CASCADE, file, mime, bytes NOT NULL DEFAULT 0, duration_s NOT NULL DEFAULT 0, cuts NOT NULL DEFAULT '[]', error, updated_at NOT NULL)`: kept meeting audio (D-004, §5 "Kept meeting audio"). A row exists while keeping is on for the meeting, which is never confidential (making a meeting confidential deletes its row); `file` (a name in the data folder's `audio/`), `mime`, `bytes` and `duration_s` are set once the mixed track is encoded; `cuts`: JSON `[[t0, t1], …]`, the spans of the recording (sentence clock, seconds) cut from the file (asides); `error`: why it could not be kept. "Delete everything" empties it. `segments.merged_from TEXT`: the share id of the `.steno` file a merge added the sentence from (`NULL` for every other one): nobody recorded it on this computer, so the kept audio has nothing for it (`MeetingAudio.no_audio`). |
| `024_meeting_extracts.sql` | Extracts of a meeting (#947). `extracts(id INTEGER PRIMARY KEY, meeting_id NOT NULL REFERENCES meetings(id) ON DELETE CASCADE, t0 REAL, t1 REAL, title TEXT, share_id TEXT UNIQUE, created_at NOT NULL, updated_at NOT NULL)`, index `extracts(meeting_id)`: a passage of the transcript the user saved. `t0` / `t1`: its start and end on the transcript's timeline (the base of `segments.t0`; `NULL` when its sentences have no time); `title`: the user's one-line title or comment (`NULL`: none); `share_id`: the UUID of its own `.steno` file, given at its first export. `extract_segments(extract_id REFERENCES extracts(id) ON DELETE CASCADE, segment_id REFERENCES segments(id) ON DELETE CASCADE, PRIMARY KEY (extract_id, segment_id))`, index on `segment_id`: the sentences it points at (never copied: a retranscribed sentence or a renamed speaker shows in it). A sentence deleted from the transcript leaves the extract. When none of its sentences is left (a newer `.steno` file of an imported meeting rewrote the transcript with new ids), it shows the sentences of `[t0 - 1 s, t1 + 1 s]` (start not before, end not after), and the import that rewrote the transcript points it at them again, in the same transaction. Aside sentences and echoes are never in an extract, however its sentences are found. Making the meeting confidential deletes its extracts (`db/privacy.rs`), and an extract of a confidential meeting is refused. `extracts_fts` (FTS5 on `extracts.title`, kept by triggers): found by the user's search only. "Delete everything" empties both tables. |

The three tables of `003` and `005`, `meeting_shares` (`017`), `meeting_merges` (`019`), `meeting_audio` (`023`) and `extracts` (`024`) are children of `meetings` with `ON DELETE CASCADE` (`extract_segments` of `extracts` and of `segments`); `project_shares` (`018`) is a child of `projects` with `ON DELETE CASCADE`.

---

## 2. `steno-audio` sidecar protocol

Transport: the sidecar is started by the core; one JSON line per message on stdout
(sidecar → core) and stdin (core → sidecar), UTF-8, ended by `\n`. The sidecar's logs go to
**stderr** only. The core ignores unknown fields and unknown types (forward compatibility).

The Rust wire types (messages, payloads, codes, bounds) live in `crates/steno-protocol`, shared by
the core and the Linux and Windows sidecars; round-trip tests in `crates/steno-audio-common` (the
Rust sidecars' protocol handling) check every command and every message against both sides, and
every line of `fixtures/protocol/commands.jsonl` must parse there. The Swift
sidecar implements the protocol by hand; golden files bind it to the Rust types:
`fixtures/protocol/commands.jsonl` is written from `SidecarCommand`
(`crates/steno-protocol/tests/wire_fixtures.rs` fails when it is stale) and every line must parse in the Swift sidecar, and `fixtures/protocol/events.jsonl` is what the Swift encoder
writes (checked by `WireFixtureTests.swift`), every line parsed by `SidecarEvent` into the expected
event. A change to a command or a message updates these files, so `swift test` (macOS CI) checks
it. How the core reads the sidecar's lines and log
(limits, what is cleaned): [§9, Sidecar JSON lines](#sidecar-json-lines).

### Sidecar → core

```json
{"type":"ready","version":"0.1.0","asr":"parakeet-tdt-v3"}
{"type":"permissions","microphone":"granted","system_audio":"unknown","accessibility":"denied","calendar":"unknown"}
{"type":"call","active":true,"app":"slack","title":"Huddle dans #equipe-flotte"}
{"type":"teams_call","active":true,"title":"Daily ORION"}
{"type":"segment","ts":"2026-11-26T10:41:12+01:00","t0":668.2,"t1":672.9,"channel":"me","text":"Sténo, cherche…","private":false}
{"type":"level","me":-32.5,"them":-24.1}
{"type":"devices","inputs":[{"id":"BuiltInMicrophoneDevice","name":"Micro du MacBook Pro","default":true,"transport":"builtin"}],"outputs":[{"id":"AirPodsUID","name":"AirPods Pro","default":true,"transport":"bluetooth"}]}
{"type":"state","state":"listening"}
{"type":"wake_test","text":"steno cherche quelque chose"}
{"type":"diarization","meeting_id":"…","turns":[{"t0":12.0,"t1":18.5,"speaker":"S1"}]}
{"type":"retranscription","meeting_id":"…","items":[{"id":42,"text":"Ce deuxième sujet…"}]}
{"type":"calendar","events":[{"id":"…","title":"Revue Nova","start":"…","end":"…","all_day":false,"location":"Salle Héron","url":"https://visio.exemple.fr/nova","notes":"Ordre du jour…","calendar":"Travail","series":"…","attendees":[{"name":"Inès","email":"ines@exemple.fr","status":"accepted","organizer":false,"me":false}]}]}
{"type":"file_progress","request_id":"import-7f3a","stage":"transcribe","done":301.25,"total":612.5}
{"type":"file_segment","request_id":"import-7f3a","t0":1.25,"t1":4.5,"text":"On commence par le point sur Hublot."}
{"type":"file_done","request_id":"import-7f3a","duration":612.5,"turns":[{"t0":1.0,"t1":4.75,"speaker":"S1"}]}
{"type":"error","code":"tap_failed","message":"…","recoverable":true}
```

- `calendar`: `location`, `url`, `notes` (the event's description) and `calendar` (the name of
  the calendar it comes from) are optional, `null` when unknown; `attendees` may be empty.
  `series` (optional) is the id of the recurring series an occurrence belongs to, the
  same for all its occurrences (macOS: the event's identifier; Linux: its `UID`); absent for a
  one-off event, and from older sidecars.
- `state`: `listening | paused | stopped`.
- `permissions`: each value is `granted | denied | unknown`; sent after `ready` and in answer
  to `{"cmd":"permissions"}`.
  `calendar` is the optional calendar access (EventKit on macOS) used by `calendar_events`.
- `t0` / `t1`: seconds since `start` (clock of the capture session).
- `segment.private`: `true` during an aside (only for `channel = "me"`).
- `segment.speaker` (optional, `channel = "them"`, not sent today: speakers are identified at the end of the meeting only): recognized speaker (« S1 »…); the core would store it as « Eux-1 »…
- `call`: a call starts or ends in a watched app (see `watch`). `app` is the app's id
  (`teams`, `slack`, `zoom`…); `title` may be `null` (accessibility denied or title not found).
  One event per app: several calls may be active at the same time.
- `teams_call`: **former format**, still accepted by the core; same as
  `{"type":"call","app":"teams",…}`.
- `devices`: available microphones (`inputs`) and outputs (`outputs`). `id` = Core Audio UID
  (stable from one plug-in to the next), `default` = the system's default device,
  `transport` = `builtin | usb | bluetooth | virtual | aggregate | other`. Sent after `ready`,
  on every plug / unplug, and in answer to `{"cmd":"devices"}`.
- Code `device_missing` (recoverable): the requested microphone is missing; the sidecar uses
  the default microphone and says so in `message`.
- Code `recording_failed` (recoverable): with `start.keep_audio`, the meeting audio is not
  recorded: `me.wav` / `them.wav` cannot be created (or `audio_dir` is missing), or a write fails
  during the meeting (disk full, folder removed, 4 GiB WAV limit, about 37 hours). Sent at most
  once per capture session, as soon as it happens; capture and live transcription go on, and the
  end-of-meeting retranscription and diarization only cover what was written. The core shows a
  notification (« Audio de la réunion non enregistré ») that opens the live screen.
- Error codes: `mic_denied`, `system_audio_denied`, `tap_failed`, `device_changed`, `device_missing`,
  `recording_failed`, `asr_failed`, `model_missing`, `bad_command`, `diarize_failed`, `retranscribe_failed`,
  `wake_test_failed`, and for `transcribe_file` (see Recording import below) `file_unsupported`,
  `file_damaged`, `file_protected`, `file_empty`, `file_failed`, `file_cancelled`.
- The `error` event does not say which command it answers: a failed `diarize`, `retranscribe` or
  `wake_test` carries its own code (`diarize_failed`, `retranscribe_failed`, `wake_test_failed`,
  whatever the cause: audio file or model missing, unsupported language, microphone denied,
  processing error), and `message` gives the cause for the log. The core ends the matching request
  on that code, at once, whatever the message's language. These failures concern that request only:
  whatever `recoverable` says, the core never marks the audio capture as failed for them
  (`steno doctor`'s "Capture audio" line stays as it was). Sidecars older than these codes sent
  `asr_failed`, `model_missing`, `bad_command`, `mic_denied` or `device_changed` with a French
  message: for one release the core still recognises those by the words « retranscription »,
  « diarisation » and « test » in the message, and only under these codes.
- `model_missing` with `recoverable: true` during capture (Linux sidecar, right after
  `state: listening`): the live transcription model is not on disk yet and is being downloaded
  (first use, ≈ 490 MB), so no `segment` comes for a few minutes; `message` says so with the size.
  The core shows `message` in `LiveState.last_error` without the code, sends a notification, and
  clears it at the next `segment`. A failed download still ends with a non-recoverable
  `model_missing`. The macOS sidecar does not send it.
- The sidecar process ending during a meeting, or a `segment` that cannot be saved: the core sets
  `LiveState.last_error`, sends one notification opening the Live screen, and clears both marks at
  the next sentence saved (or when the meeting ends). It restarts the sidecar and never stops the
  meeting; while the sidecar is down, the menu says the capture is interrupted.

### Core → sidecar

```json
{"cmd":"watch","apps":[{"id":"teams","name":"Microsoft Teams","bundles":["com.microsoft.teams2","com.microsoft.teams"]},{"id":"slack","name":"Slack","bundles":["com.tinyspeck.slackmacgap"]}]}
{"cmd":"start","vocabulary":["Sténo","Atlas"],"silence_ms":1000,"keep_audio":false,"audio_dir":"/…/Caches/Steno/<meeting_id>","apps":["slack"],"input_device":null}
{"cmd":"start",…,"apps":[],"room":true}   // in person: microphone only, no tap and no voice processing
{"cmd":"start",…,"language":"en"}          // spoken language hint for live transcription (see below)
{"cmd":"set_input","device":"BuiltInMicrophoneDevice"}
{"cmd":"devices"}
{"cmd":"play","sound":"detect","device":null}
{"cmd":"stop"}
{"cmd":"aside","on":true}
{"cmd":"pause"}             // capture paused: silence on both channels (`state: paused`)
{"cmd":"resume"}            // resumed (`state: listening`)
{"cmd":"mute","on":true}     // microphone muted in Sténo: silence instead of the microphone
{"cmd":"wake_test","seconds":8,"language":"fr"}
{"cmd":"diarize","meeting_id":"…","audio_dir":"/…/Caches/Steno/<meeting_id>"}
{"cmd":"diarize","meeting_id":"…","audio_dir":"…","file":"me.wav"}   // in person: the microphone (default: them.wav)
{"cmd":"retranscribe","meeting_id":"…","audio_dir":"…","language":"fr","vocabulary":["Atlas"],
 "items":[{"id":42,"file":"them.wav","t0":12.0,"t1":18.5}]}
{"cmd":"transcribe_file","request_id":"import-7f3a","file":"/…/atelier nova.m4a","audio_dir":"/…/Caches/Steno/import-7f3a",
 "language":"fr","vocabulary":["Hublot"],"diarize":true}
{"cmd":"cancel_file","request_id":"import-7f3a"}
{"cmd":"calendar_events","from":"2026-11-27T08:00:00+01:00","to":"2026-12-04T08:00:00+01:00"}   // "calendar" permission (optional)
{"cmd":"permissions"}
{"cmd":"request_permission","kind":"microphone"}   // or "system_audio", "accessibility", "calendar"
{"cmd":"shutdown"}
```

- `watch`: list of the video-call apps to watch (id, name, bundle prefixes; a process whose
  bundle **starts with** a prefix belongs to the app, helper processes included). Sent by the
  core right after `ready`, then on every settings change. Before the first `watch`, the
  sidecar watches Teams only.
- `start.silence_ms`: silence, in milliseconds, that ends an utterance. Both sidecars clamp it
  to 300–3000 (`SILENCE_RANGE` in `steno-protocol`); the core sends `audio.silence_ms`, itself
  kept within 500–3000.
- `start.apps`: ids of the apps whose sound is captured (`them` channel) — the app of the
  current call if the core knows one, otherwise every watched app. Absent or empty = every
  watched app.
- `start.input_device` / `set_input.device`: UID of the microphone to use (`null` = the
  system's default microphone, following its changes). `set_input` changes the microphone
  during capture without interrupting it (at most a short gap, `t0/t1` clock kept).
- `start.language`: ISO code of the spoken language, hinted to the live recognizer. The core
  sends the language of the meeting's project when it sets one, else the end-of-meeting
  retranscription language (`audio.final_transcription`) when one is set (`auto`, the
  default, is the interface language), otherwise (`off`) the interface language. The macOS sidecar passes it to Parakeet (FluidAudio
  script filter; `fr` also blocks English function words, so an English meeting must not get
  it); absent = `fr`, as before. The Linux sidecar's Parakeet takes no hint. Both sidecars
  also give it, like `retranscribe.language`, to the spelled-letters rule, so that one-letter
  words of the language stay words (Portuguese « o projeto e o prazo » is not turned into
  « EO »): `a` and `y` in every language (and when absent), plus `e o u` in `es`, `e i o` in
  `it`, `e o` in `pt` and `u` in `nl`.
- `start` (macOS): when the user has not answered the microphone prompt yet, the sidecar does
  not wait for the answer: it sends `state: listening`, captures everything but the microphone,
  keeps handling every command (`stop`, `pause`, `aside`, `shutdown`…), and starts the microphone
  when the answer comes (`mic_denied` if refused), unless the capture has stopped meanwhile. The
  Linux sidecar has no prompt and starts the microphone at once.
- `play`: plays the discreet command-detected cue (`sound`: `detect`) on the output `device`
  (`null` = default output). Never injected into the call app's sound.
- `wake_test.seconds`: recording length, clamped to 1–30 s by both sidecars (default 8); the
  core never asks for more.
- `wake_test.language`: ISO code hinted to the recognizer for the test, so that it transcribes
  as live transcription would: the core sends the language a meeting without a project language
  gets (`audio.final_transcription` when set, otherwise the interface language); left out when
  empty. During a capture, the macOS sidecar uses `start.language` instead (absent from both =
  `fr`, as for `start`). The Linux sidecar ignores it (its Parakeet takes no hint).
- `calendar_events`: `from` and `to` are optional ISO 8601 instants; without `from` a sidecar
  starts now, without `to` it stops 7 days after the start. A sidecar answers each one with exactly one `calendar` event (an empty
  list when there is no calendar source). The answer carries no request id and may come from
  another thread, so the core sends the next `calendar_events` only once the previous one is
  answered, or after 10 s without an answer.
- `start.keep_audio`: if `true` (diarization or retention > 0), the sidecar writes
  `them.wav` (and `me.wav`) into `audio_dir`; otherwise no audio file is written.
  The core always sends `true`. The recordings are temporary: once the meeting is processed
  they are deleted (`privacy.audio_retention_days`). When the user keeps the meeting's audio
  (D-004), the core mixes them into one track first (§5, "Kept meeting audio").
- `diarize`: the sidecar reads `them.wav` and answers with `diarization` (or `error`).
  The core then gives `Eux-1`, `Eux-2`… to the `them` segments by overlap.
- `retranscribe` (end of meeting, before diarization, if `audio.final_transcription` ≠ `off`):
  each sentence is transcribed again from `me.wav` / `them.wav`, in a set language. The model is
  Canary 1B v2 on macOS and Canary 180M Flash (`fr`, `en`, `es`, `de`) on Linux.
  The language is the project's when it sets one, else `audio.final_transcription`, where
  `auto` means the interface language.
  `retranscription` only lists the sentences whose new text is usable (not empty, no
  repetition loop); the others keep the live text. The core replaces the text
  (`segments.text`, full-text index included) and sends `steno://segment` for each.
- Without `start`, the sidecar captures nothing but keeps watching the apps and sends `call`.
  The core **never** infers a start from it: it updates `LiveState.call` and, if
  `audio.auto_detect_calls`, sends a notification (« Appel Slack détecté… », "Slack call
  detected…").
- The end of the call (`call` with `active: false`) does not stop listening.

#### Recording import (`transcribe_file`)

An existing audio or video file becomes sentences and speaker turns, for `import_recording` (§5)
and `steno import <recording>`. The core starts a sidecar process for each import, never the live
session's, sends it `transcribe_file`, and stops it once the answer has come. An import and a
meeting being listened to never run together (a second sidecar would load the speech models again
and compete with live transcription, which cannot be redone): `import_recording` is refused while
listening, and starting to listen — whatever started it: window, menu bar, shortcut, voice, planned
meeting, resume, CLI — cancels the import running, as `cancel_recording_import` does, without
delaying the capture (§5).

- `file` (absolute path) is only read, never copied or changed. `audio_dir` (absolute path) is a
  private folder the core creates in its cache and removes when the import ends, whatever the
  outcome; the sidecar writes the decoded audio there, as a 16 kHz mono WAV named `decoded.wav`
  (`DECODED_FILE` in `steno-protocol`), and deletes it when the request ends.
- `language` (ISO code, required): the language of the recording, fixed. The core sends the
  project's language when it sets one, else `audio.final_transcription` (`auto` = the interface
  language), else the interface language. `vocabulary`: words to correct towards, as in `start`.
  `diarize`: tell the speakers apart (default `false`).
- Processing: the file's first audio track is decoded into `decoded.wav` (stage `decode`), then
  read 30 s at a time through voice detection and the segmenter, as live audio is, and each
  sentence is transcribed (stage `transcribe`): memory holds one excerpt and one sentence whatever
  the length of the file. Then, with `diarize`, the speakers are told apart on the whole decoded
  audio (stage `diarize`, the same diarization as after a meeting, which loads that audio).
- `file_progress`: `stage` is `decode`, `transcribe` or `diarize` (`FILE_STAGES`); `done` and
  `total` are seconds of the file (`total` is 0 while the length is unknown). At most about one per
  second and stage; each stage starts with `done: 0` and ends with `done: total`.
- `file_segment`: one sentence, `t0` / `t1` in seconds from the start of the file, `text` cleaned
  as a retranscription is (doubtful text dropped, vocabulary and spelled letters applied).
- `file_done`: the end, with `duration` (seconds of decoded audio) and the diarization `turns`
  (empty without `diarize`, when nobody spoke, or when diarization failed: the sentences are kept).
  A recording without speech ends with `file_done` and no `file_segment`.
- Errors (recoverable, then nothing more for that request): `file_unsupported` (format or codec
  the sidecar cannot decode), `file_damaged` (unreadable, cut or corrupt), `file_protected` (DRM),
  `file_empty` (no audio track, or less than half a second of sound), `file_failed` (anything else:
  file missing, model unavailable, disk full; also a `transcribe_file` while another one runs: one
  at a time), `file_cancelled` (after `cancel_file`, and as the answer to a `cancel_file` whose
  request is not running).
- `cancel_file`: stops the request at the next sentence or decoding block; the sidecar removes
  `decoded.wav` and answers `file_cancelled`. The core waits 10 s at most for it, then stops the
  process.
- macOS: AVFoundation decodes the file (WAV, AIFF, CAF, MP3, AAC/ALAC in M4A, MP4, MOV, FLAC,
  Ogg Opus or Vorbis; FLAC in Ogg and WebM/Matroska are `file_unsupported`); the sentences are
  transcribed by Canary 1B v2 at `language`, else by Parakeet with the language hint. Linux:
  Symphonia decodes WAV, AIFF, CAF, MP3, AAC and ALAC in MP4/M4A/MOV, FLAC, and Vorbis in Ogg or
  Matroska/WebM; anything else (Opus above all, other video codecs' audio) is handed to `ffmpeg`
  when the core found one, and is `file_unsupported` otherwise. The sidecar never looks `ffmpeg`
  up: the core resolves it (`paths::resolve_program`) and passes its absolute path in the
  environment variable `STENO_FFMPEG` (`FFMPEG_ENV`) of the import's sidecar. Canary 180M Flash
  transcribes `fr`, `en`, `es` and `de`; other languages use Parakeet.
- The core removes `audio_dir` when the import ends, and writes its pid in an `owner` file there:
  at the next start, and before each import, the folders of imports whose process is gone (the
  app or the CLI was killed) are removed.

#### Linux sidecar (`crates/steno-audio-linux`)

Same protocol; what differs:

- **`watch`**: each entry of `bundles` is a prefix (case-insensitive) compared with the name of
  the audio process's executable (`application.process.binary`, `/proc/<pid>/comm`, `exe`),
  with its Flatpak (`.flatpak-info`) or Snap (cgroup) id, then with the process's ancestors;
  as a last resort with the application name announced to the sound server (never for a
  browser).
- **Call**: an app is in a call when one of its processes records a real microphone (a stream
  that records an output's monitor does not count).
- **`them` capture**: monitor of each of the app's playback streams (sink inputs), mixed;
  streams that appear during capture are added at once.
- **Device ids**: PulseAudio node names (`alsa_input.usb-…`). `transport` from `device.bus` /
  `device.api` (`usb`, `bluetooth`), `builtin` for internal cards, `virtual` for null outputs,
  filters and echo cancellers, `aggregate` for a combined output, `other` (HDMI…).
- **`permissions`**: no system authorization. `microphone` and `system_audio` are `granted` as
  soon as the sound server answers (`unknown` otherwise); `accessibility` is `granted` if X11
  can be reached (window titles), `unknown` otherwise; `calendar` is `granted` if a calendar
  source exists (Evolution Data Server or `calendars.txt`), `unknown` otherwise.
  `request_permission` simply sends `permissions` again. `mic_denied` and
  `system_audio_denied` are never sent.
- **`calendar_events`**: Evolution Data Server's local cache
  (`~/.cache/evolution/calendar/*/cache.db`, `~/.local/share/evolution/calendar/*/calendar.ics`)
  and the `.ics` files or addresses listed in `<data folder>/calendars.txt`; recurrences,
  exceptions and cancellations expanded; `me` from GNOME's online accounts or `STENO_EMAIL`.
  Recurrence rules read `FREQ` (daily to yearly), `INTERVAL`, `COUNT`, `UNTIL`,
  `BYDAY`, `BYMONTHDAY`, `BYMONTH`, `BYSETPOS` and `WKST`; a rule with any other part
  (`BYWEEKNO`, `BYYEARDAY`, `BYHOUR`…) or a malformed value lists only its first occurrence (with
  a warning in the log for an unsupported part), never extra ones. Addresses are only fetched over
  HTTPS (`webcal://` is read as `https://`), redirects included (one to `http://` is refused
  before anything is sent, with a warning in the log); a plain `http://` entry is ignored, with a warning in
  the log that names only its host, and does not count as a calendar source for `permissions`.
- **`retranscribe`**: Canary 180M Flash, languages `fr`, `en`, `es`, `de`; another language →
  recoverable `retranscribe_failed` (the live text is kept).
- WebRTC echo cancellation on the microphone (except `room`), reference = the app's captured
  sound; active only when the default output is not a headset (`STENO_AEC=0|1` to force it).
- Transcription that falls behind the meeting (slow or busy CPU): above 30 s between the end of an
  utterance and its transcription, a recoverable `asr_failed` says so; at most 120 s of speech
  waits per channel, beyond which the oldest utterances are dropped and a recoverable `asr_failed`
  gives the seconds skipped (at most one of these two reports every 5 minutes per channel). After
  `stop`, transcription goes on for at most 4 s, then the speech still waiting is reported the same
  way, before `stopped`.
- `stopped` is sent at most 4.5 s after `stop` (the core waits 5 s). A session still draining then
  sends a recoverable `asr_failed` saying its last sentences may be missing, no `segment` after
  `stopped`, and goes on writing its audio; `diarize`, `retranscribe` and `shutdown` wait for it.
- A missing voice detection model (Silero) never delays recording: an energy-based detection is
  used until it is downloaded, with the transcription model.

#### Windows sidecar (`crates/steno-audio-windows`)

Same protocol and same shared code as the Linux sidecar (`steno-audio-common`: pipelines,
models, `retranscribe`, `diarize`, `transcribe_file`, the draining rules above); what differs:

- **`watch`**: each entry of `bundles` is a prefix (case-insensitive) compared with the
  executable name of the running processes (`ms-teams.exe`, `chrome.exe`). A process whose
  parent belongs to the same app is not a root: each app's root processes are captured with
  their whole process tree, so helpers (`ms-teams_modulehost.exe`, renderers) are included.
- **`call`**: every 2 s, the active audio sessions of every microphone (`IAudioSessionManager2`)
  give the processes recording one; each belongs to the watched app its executable name matches,
  or that of its first matching ancestor (Toolhelp parent chain, 16 levels). Sténo's own process
  is never an app's. Same rules as Linux: `active: true` as soon as an app records, `false` after
  two scans in a row without it, one state per app, a call in an app removed by `watch` ends at
  once. WebView2 processes (`msedgewebview2.exe`) never match a prefix by name: they belong to the
  app that started them only.
- **`call.title`**: the visible top-level windows (`EnumWindows`, `GetWindowTextW`) of the app's
  processes and their descendants, read at the start and until a title is found (then
  `call` is sent again with it, and the title is kept for the whole call), picked with the same
  heuristics as Linux (Teams' meeting window, Slack's huddle, Zoom's meeting window, the browser's
  active tab for Google Meet, else the foreground window). The app's main window is its back-most
  window without an owner. Zero-width characters and Edge's "and N more pages" are removed
  first. No permission needed; `null` when no window gives one.
- **`them` capture**: WASAPI process loopback of each root process of the apps of `start.apps`
  (all watched apps when empty), mixed; the processes are looked at every second, so an app
  started or restarted during the capture is added, and a capture that ends is opened again
  after 5 s. No app running at `start`: recoverable `tap_failed` (same message as on macOS),
  and the capture starts as soon as one appears. When an app's capture stays silent while
  Windows' own meters show the app playing (its audio session heard for 5 s, or only its
  output device for 20 s when no session can be tied to it), the sidecar captures everything
  that output plays instead, for the rest of the session, and sends a recoverable `tap_failed`
  that says so (other apps and notifications are then captured too).
  `STENO_TAP_MODE=global` does this from the start.
- **Microphone**: shared-mode WASAPI on the chosen endpoint, or the default one (followed when
  it changes). A missing chosen microphone: `device_missing` and the default one, back to the
  chosen one when it is plugged in again; a failure: recoverable `device_changed`, retried
  every 5 s.
- **Device ids**: Windows endpoint ids (`{0.0.1.00000000}.{…}`). `transport` from the endpoint's
  bus (`BTH…` → `bluetooth`, `USB`, software and remote endpoints → `virtual`, HDMI and S/PDIF
  → `other`, the rest `builtin`). `devices` is sent again when a device is added, removed,
  enabled or becomes the default (notifications, 300 ms debounce).
- **`permissions`**: `microphone` from the privacy settings (`CapabilityAccessManager`
  consent store, machine, user and desktop apps): `denied` when any of them is off, `granted`
  when they can be read, `unknown` otherwise. `system_audio` and `accessibility` are `granted`
  (nothing to grant); `calendar` is `unknown` (no calendar source yet: `calendar_events`
  answers an empty list, and the core shows the calendar as unavailable).
  `request_permission` with `microphone` opens Settings › Privacy & security › Microphone
  (`ms-settings:privacy-microphone`), then sends `permissions` again. `mic_denied` and
  `system_audio_denied` are never sent.
- **Echo cancellation**: WebRTC AEC3 on the microphone, through `sonora` (a pure Rust port of
  WebRTC's audio processing; `webrtc-audio-processing`'s C++ build does not build with MSVC).
  Same rule as Linux: on with loudspeakers, off with a headset, `STENO_AEC=0|1` forces it.
- **`play`**: the cue on the given output (`device` id, or the default one).
- No signal handling: the core stops the sidecar with `shutdown` or by closing stdin.

Simulator: `steno replay <fixture.jsonl> [--speed N] [--exit]` speaks exactly this protocol
(it replays a sample file). Like the real sidecar, it announces the call (Teams or another) at
once but only sends the sentences after `start`; `stop` pauses the replay. It lets the app and
the core be tested without a Mac.
A replayed line's `ts` is the time it is sent (local time with offset), not the file's: like a
real sidecar, which dates a sentence when it was heard, the file's spacing is kept, divided by
`--speed` (all at once at speed 0), so a voice request gets the sentences said just before it as
context whatever the day of the replay.
The file's `{"type":"calendar","events":[…]}` lines are the simulated calendar: they are not
replayed; `calendar_events` answers with their events that overlap `from`–`to`, and
`permissions.calendar` is then `granted` (`unknown` when the file has none).

---

## 3. `AgentAdapter` trait

Location: `crates/steno-core/src/agents/`. No other module knows the names of CLIs, models or
options.

```rust
#[async_trait]
pub trait AgentAdapter: Send + Sync {
    fn id(&self) -> &'static str;            // "claude-code" | "codex" | "antigravity" | "grok" | "gemini" | "opencode" | "custom" | "local"
    fn display_name(&self) -> &'static str;
    fn support(&self) -> Support;            // Supported | Experimental | Generic
    async fn detect(&self) -> Detection;     // { installed, version, path, error }; installed with an error:
                                             // found, but `--version` failed or hung (no version, not usable)
    fn checked_version(&self) -> Option<(u64, u64)> { None }   // (major, minor) checked with Sténo (Claude Code: 2.1);
                                             // `steno doctor` warns about another or unreadable version
    fn capabilities(&self) -> Capabilities;
    fn efforts(&self) -> Vec<&'static str> { vec![] }   // reasoning levels the CLI accepts (empty = not adjustable)
    fn lists_models(&self) -> bool { false }            // true: list_models asks the CLI; false: static suggestions
    async fn list_models(&self) -> Result<Vec<ModelInfo>> { Ok(vec![]) }   // suggested models; free input stays allowed
    async fn list_mcp(&self) -> Result<Vec<McpServer>>;
    async fn sync_instructions(&self, run_dir: &Path, instructions: &Instructions) -> Result<()>;
    async fn apply_policy(&self, policy: &ReadOnlyPolicy, run_dir: &Path) -> Result<()>;
    async fn run(&self, req: RunRequest, events: mpsc::Sender<AgentEvent>,
                 cancel: CancellationToken) -> Result<RunResult>;
    // What the agent's process gets of the environment's API keys: Removed(own keys) (stripped,
    // with SECRET_ENV, unless allow_api_key) | Passed (custom: whole environment) | Unused (local).
    // `run` strips from this value and `steno doctor` reports on the same one.
    fn api_keys(&self) -> ApiKeys;
    // Deleted meetings: removes what the CLI kept of these runs in its own session history
    // (best effort, never fails, returns how many sessions were removed). Default: nothing.
    fn forget_sessions(&self, runs: &[RunTrace]) -> usize { 0 }
}

pub struct RunTrace { pub run_dir: PathBuf,                      // runs/<meeting>, still on disk
                      pub session: Option<(String, String)> }    // (agent id, session id) Sténo recorded

pub struct Capabilities {
    pub resume_session: bool,   // resumes a session by id
    pub stream_json: bool,      // usable event output
    pub read_only_files: bool,  // the agent cannot write files (false: Antigravity, D-008)
    pub tool_deny_list: bool,   // can deny MCP tools by pattern -> connectors can be enabled
    pub extra_dirs: bool,       // can read folders outside the current folder
    pub reads_any_file: bool,   // Sténo does not limit what it reads, Sténo's own data included
                                // -> warning where it is chosen, never a refusal (D-002)
    pub may_write_files: bool,  // writes files although Sténo asks for read-only (Antigravity only)
                                // -> warning where it is chosen, never a refusal (D-008)
}

pub struct RunRequest {
    pub run_dir: PathBuf,            // stable per meeting (session resume)
    pub prompt: String,
    pub model: Option<String>,       // the tier's model, resolved by the core before the run
                                     // (`core/agent_run.rs`); None = CLI default
    pub effort: Option<String>,      // reasoning level ("low", "high"…), None = CLI default
                                     // both reach the command line only when valid (§4): an adapter
                                     // leaves out any other value instead of passing it to its CLI
    pub session: SessionMode,        // None | New(String) | Resume(String)
    pub repos: Vec<PathBuf>,         // repositories readable for this run
    pub exclude_globs: Vec<String>,  // patterns excluded from the repositories (Repo.exclude_globs): direct reads refused
    pub tools: ToolAccess,           // None | ReadOnly { connectors: Vec<String> }
    pub max_tool_calls: u32,
    pub timeout: Duration,
    pub allow_api_key: bool,         // allow API keys found in the environment (off by default)
    pub run_id: String,              // unique run id (temporary files)
    pub hook_exe: Option<PathBuf>,   // executable that answers `policy-hook <file>`
    pub skills: bool,                // let the agent use the user's skills (searches only)
    pub json_schema: Option<JsonOutput>, // { schema, only }: JSON expected (summaries): Markdown ending with a ```json
                                     // block, or JSON only; `local` constrains its decoding to the schema
}

pub struct ModelInfo { pub id: String, pub name: String, pub note: Option<String> }

pub enum AgentEvent { Started, ToolCall { name: String }, Text }   // progress only, no payload:
                                     // the core logs tool calls; the answer is in RunResult

pub struct RunResult { pub answer: String, pub session_id: Option<String>,
                       pub tools_used: Vec<String>,   // tools the agent used; a refused call is left out
                       pub model: Option<String> }
```

The run carries no tier: the core resolves the tier (`quick`, `search`, `summary`) into
`model`, `effort` and the agent before calling `run`. Refused tool calls are not reported
separately: an adapter that sees one (Claude Code's `tool_result` in error) drops it from
`tools_used`. The definitions live in `crates/steno-core/src/agents/mod.rs`; this block follows
them.

Adapter `local` (`agents/local.rs`): Sténo's own local model, for **summaries only**. It starts
the helper `steno-llm` (crate `crates/steno-llm`, llama.cpp, installed next to the app) as a
separate process at a lower priority (`nice`), with a JSON job file (instructions, request,
JSON schema, context size); the answer is its standard output. No tool, no connector, no
session, no network. The final ```` ```json ```` block is generated under a grammar built from
`RunRequest.json_schema`, so it always parses. Exit code 3: the request does not fit in the
model's context window. The core refuses any run of it for another tier than `summary`.

Failures callers tell apart (`agents/error.rs`, `AgentError`): `Cancelled`, `SessionNotFound`,
`NotFound`, `TimedOut`, `OutputTooLarge`, `Exited { agent, code, output }`, `Reported { message }`
and `QuotaExhausted { agent, resets_at: Option<Timestamp> }`. An adapter builds `Exited` and
`Reported` with `AgentError::exited` / `AgentError::reported(agent, message)`, which recognise a lost
session and a used-up quota (usage limit, rate limit, 429, `RESOURCE_EXHAUSTED`, credits) from the
CLI's text, in that one place, and read the reset time when the CLI gives one (Unix time, clock time,
or delay; none further than 8 days). The `custom` command's failures are never classified.

`forget_sessions` is called for every adapter (the agent may have changed since the runs) when
meetings are deleted: a meeting, a project with its meetings, "Delete all data" (every run folder,
`_global` included). An adapter only removes, inside its CLI's own session folder, regular files
that are unambiguously one of these runs: the session id Sténo recorded, or the run folder the
CLI recorded as its working directory. It never follows nor removes a symbolic link. Covered:
Claude Code and Codex (see `docs/adapters.md`).

Security rule: if `capabilities().tool_deny_list == false`, this adapter's connectors are
stored with `write_blockable = 0` and cannot be enabled; the core also refuses to pass them in
`ToolAccess::ReadOnly`.

---

## 4. Settings

Table `settings`: one row per section, `value` = JSON. Missing sections take their default
values.
A stored value that cannot be read (invalid JSON, a value of the wrong type) only
resets itself: an unreadable field takes its default (nested objects and maps are read field by
field), a section that is not valid JSON or not an object takes its defaults, and everything
else keeps its stored value. Each case is logged as a warning naming the section and the fields,
never their values. Saving leaves such a section's stored JSON untouched as long as the
settings saved still hold what was loaded for it; once the user changes that section, it is
written as shown to them.

**Settings file** (input contract, §9): the table `settings`, written by Sténo only
(`save_settings`, `import_settings`), one JSON object per section. It has no format version:
unknown fields are ignored, and a field it does not hold takes its default. Nothing stored is
refused when the settings are loaded; the limits of the texts and lists (below, « Texts and lists
of the settings ») apply when they are saved, so a value stored over a limit loads as it is and is
cut, or dropped for a list entry, at the next save.

Structure (default values):

```json
{
  "agent": {
    "provider": "claude-code",
    "tiers": {
      "search":  { "agent": "", "model": "", "effort": "" },
      "summary": { "agent": "", "model": "", "effort": "" },
      "quick":   { "agent": "", "model": "", "effort": "" }
    },
    "models": { "quick": "", "search": "", "summary": "" },
    "custom_command": "",          // `custom` agent's command template: {prompt_file}, {model}, {effort}, {run_dir} (docs/adapters.md)
    "allow_api_key": false,
    "max_parallel": 2,
    "timeouts_s": { "quick": 90, "search": 240, "summary": 300 },
    "live_tool_budget": 15,
    "live_context_seconds": 120,
    "quota_backup": "",
    "local_model": "",           // local model (catalogue id) used by the agent "local"; "" = the catalogue's default
    "use_skills": true           // let the agent use the user's skills during searches (Claude Code: `Skill` tool, still read-only)
  },
  "voice": {
    "wake_word": "Sténo",
    "strict": false,
    "prefixes": ["ok", "dis", "hey"],
    "variants": [],              // accepted forms of the wake word, whatever it is now: not tied to the word they were made for;
                                 // after a wake word change, the Voice screen flags those closer to the previous word and removes them in one click
    "verbs": {                   // French then English: both languages are recognized by default
      "search": ["cherche", "recherche", "regarde", "trouve", "search", "find", "look up", "look for"],
      "check": ["vérifie", "confirme", "check", "verify", "confirm"],
      "note": ["note", "ajoute une action", "retiens", "take a note", "add an action", "remember"],
      "recap": ["résume", "récap", "récapitule", "summarize", "summarise", "recap"],
      "cancel": ["annule", "cancel"],
      "stop": ["arrête l'écoute", "arrête d'écouter", "arrête la transcription", "termine la réunion", "fin de la réunion",
               "stop listening", "end the meeting"]
    },
    "feedback": "system",
    "feedback_device": null
  },
  "audio": {
    "auto_detect_calls": true,
    "input_device": null,
    "input_device_name": null,
    "call_apps": [
      { "id": "teams", "name": "Microsoft Teams", "bundles": ["com.microsoft.teams2", "com.microsoft.teams"], "enabled": true, "browser": false },
      { "id": "slack", "name": "Slack", "bundles": ["com.tinyspeck.slackmacgap"], "enabled": true, "browser": false },
      { "id": "zoom", "name": "Zoom", "bundles": ["us.zoom.xos", "us.zoom.CptHost"], "enabled": true, "browser": false },
      { "id": "webex", "name": "Webex", "bundles": ["Cisco-Systems.Spark", "com.cisco.webexmeetingsapp", "com.webex.meetingmanager"], "enabled": true, "browser": false },
      { "id": "discord", "name": "Discord", "bundles": ["com.hnc.Discord"], "enabled": true, "browser": false },
      { "id": "facetime", "name": "FaceTime", "bundles": ["com.apple.FaceTime"], "enabled": true, "browser": false },
      { "id": "browser", "name": "Navigateur (Google Meet…)", "bundles": ["com.google.Chrome", "com.apple.Safari", "company.thebrowser.Browser", "com.microsoft.edgemac", "org.mozilla.firefox", "com.brave.Browser"], "enabled": false, "browser": true }
    ],
    "silence_ms": 1000,
    "vocabulary": [],
    "shortcuts": { "toggle": "Ctrl+Alt+S", "aside": "Ctrl+Alt+Space", "quick_note": "Ctrl+Alt+N", "mark": "Ctrl+Alt+M" }, // mark: "mark this moment" in the meeting being listened to (absent from older files: the default)
    "final_transcription": "auto", // end-of-meeting retranscription language: "auto" (interface language), an ISO code ("fr"…) or "off"
    "island": true                // macOS: island at the top centre of the screen while listening
  },
  "correlation": { "mode": "on_demand", "budget": 30, "exclude_words": ["1:1", "RH", "entretien", "perso"] },
  "privacy": { "audio_retention_days": 0, "transcript_retention_days": null,
               "auto_export_dir": null,
               "auto_export_vault": false,    // note-vault format (Obsidian…) of the automatic export
               "auto_export_wikilinks": true, // note-vault format: [[wikilinks]] to the project and participants
               "excluded_titles": [],
               "confidential_local_summary": true,
               "keep_meeting_audio": false,   // new meetings keep their audio (D-004); off by default
               "consent_reminder": true,   // when listening starts, remind to tell the participants
               "consent_message": "Pour information : j'utilise Sténo pour transcrire cette réunion et en préparer un compte rendu. La transcription reste sur mon ordinateur ; un assistant IA s'en sert pour rédiger le compte rendu. Dites-le-moi si vous préférez que je ne transcrive pas." },  // to paste in the call's chat; empty = this default
  "profile": { "name": "", "role": "", "team": "", "jira_key_pattern": "[A-Z][A-Z0-9]+-\\d+",
               "theme": "auto",    // auto | light | dark (native theme of every window)
               "color_theme": "steno",     // steno | ocean | lagoon | forest | olive | sand | terracotta | peony | dusk | amethyst | graphite | contrast | midnight, each in light and dark (unknown = steno)
               "app_icon": "theme",        // Dock icon (macOS) or window icon (Linux): theme (the colour theme's) | classic | paper | ocean | lagoon | forest | olive | sand | terracotta | peony | dusk | amethyst | graphite | midnight
               "language": "auto",         // auto | fr | en: interface and summaries (auto = the system's language)
               "launch_at_login": true,    // desktop app: start at login (null until chosen)
               "slash_search": true },     // the "/" key alone jumps to the search field
  "report": { "default_template": "standard",   // format used when the meeting picks none
              "ask_context_on_stop": true,       // after a stop by the user: window with context, documents, format
              "auto_summary": false,             // write the summary on its own after the meeting
              "context_delay_s": 60,             // with auto_summary: delay before writing (0 = immediate)
              "templates": [ { "id": "perso-note-comex", "name": "Note COMEX", "instructions": "…" } ] },
  "updates": { "check": true,           // check for new versions (at start, then every 6 h)
               "auto_install": false }  // install automatically outside meetings (manual restart)
}
```

- `agent.provider`: default agent (`claude-code`, `codex`, `antigravity`, `grok`, `gemini`,
  `opencode`, `custom`, `local`).
- Local AI (`local`, #507): it only writes summaries. It may be chosen as `agent.provider` or as
  `agent.tiers.summary.agent`, never as `agent.tiers.search.agent` or `agent.tiers.quick.agent`
  (refused on save, also in a project's settings). When `search` or `quick` resolve to it (it is
  the default agent and they name no other), the local AI is the **main engine**
  (`AgentCapabilities.local_only`): questions, correlation, action checks, project status,
  format suggestions and meeting preparation are unavailable, and refused by the core (§5,
  `Unavailable`); voice commands during a meeting become a `refused` request. A project's
  agents do not lift this. With a cloud agent for `search` and `quick`, nothing is unavailable;
  the project status is then written by the `search` agent when the summaries are local.
  `agent.local_model`: id of an entry of the catalogue `agent/local-models.json` (`""` = its
  default; an id it no longer offers is reset on save). The catalogue is data (version 1: id,
  name, size class, file, https URL, SHA-256, size, license, author, languages, parameters,
  memory needed, context size, measured quality); an `agent/local-models.json` in the data
  folder replaces it. Models are downloaded on demand into `<data>/models/llm/`, never at install.
- `agent.tiers`: choice **per use**. `search` = live searches, history questions and
  correlation; `summary` = end-of-meeting summary; `quick` = notes, recaps, tests. For each:
  `agent` (empty = `provider`), `model` (empty = the CLI's default model; free text accepted) and
  `effort` (reasoning level, empty = the CLI's default; values offered by the agent, see
  `AgentInfo.efforts`). `agent.models` is the former format (model per tier for the default
  agent), still read if `tiers.*.model` is empty.
- Ranges applied on save (a value outside is brought back into it): `agent.max_parallel` 1 to 8,
  `audio.silence_ms` 500 to 3000, `report.context_delay_s` at most 600.
- `report.auto_summary` (default `false`): see "When a summary is queued without being asked"
  (§1). Settings saved before it existed are upgraded once, when the core opens the database:
  with `context_delay_s` at the former default (60, or absent), `auto_summary = false` and
  `ask_context_on_stop = true`; with any other delay, `auto_summary = true` and the rest is kept.
- `voice.feedback`: `none | system | headset`. `voice.feedback_device`: UID of the output where
  the cue plays (`null` = default output; `headset` with no device chosen = the default output if
  it is a headset, otherwise nothing).
- `audio.input_device`: UID of the chosen microphone (`null` = the system's default
  microphone); `audio.input_device_name`: its name when it was chosen (shown if it is unplugged).
- `audio.auto_detect_calls` (former name accepted: `auto_detect_teams`): offer (notification)
  to start listening when a call starts in a watched app.
- `audio.call_apps`: watched video-call apps. The user can add some (free lowercase id, name,
  bundle prefixes). Platform-specific defaults: on Linux, executable names and Flatpak ids
  (`teams-for-linux`, `slack`, `com.slack.Slack`, `zoom`, `us.zoom.Zoom`, `webex`, `discord`,
  `chrome`, `firefox`…), without FaceTime; settings imported from a Mac get these values on top
  of theirs. `browser: true` means **all** the browser's sound is captured (other tabs
  included): off by default, with a warning.
  `audio.end_grace_s` (obsolete) is no longer returned; a saved value or a team file that still
  has it is read without it.
- `audio.island` (macOS, default `true`, personal): while a meeting is listened to or paused, a
  small black island at the top centre of the screen with the menu bar. On a screen with a camera
  notch it merges with the notch (window above the menu bar, the notch widened by a side on
  each side of it); elsewhere it is a pill just below the menu bar. Collapsed: a small waveform
  and the elapsed time; on hover, the
  last three public sentences (a click opens the live transcript in the main window), Stop and,
  unless the AI is local only or the meeting confidential, a field to ask about the live meeting. No text during an aside or for a
  confidential meeting. Hidden while the main window is in the foreground. The window is
  excluded from screen capture where macOS honours it (`content_protected`).
- `profile.slash_search` (#271, personal, default `true`): the `/` key, pressed alone outside a
  text field, focuses the screen's search field, or opens Search when the screen has none. It
  can be turned off (WCAG 2.1.4: a single-character shortcut): `/` then does nothing, and the
  `/` hints of Meetings and Search are hidden.
- `profile.launch_at_login` (#406, personal): the desktop app starts at login, in the menu bar
  (status bar on Linux) without a window and without listening. The app applies it at start and
  after `save_settings` / `import_settings`: the system entry (`~/Library/LaunchAgents/Steno.plist`
  on macOS, `~/.config/autostart/Steno.desktop` on Linux, run with `--autostart`) is written
  (rewritten at start with the app's current path) or removed. `null` until chosen: the
  first-launch assistant asks on its first step (ticked by default), and its first save (Next or
  Skip) applies the answer;
  an install from before the setting keeps its entry as it is (present or removed by hand) and
  the app saves what it found. `steno serve` and the CLI never touch the entry.
- `correlation.mode`: `off | on_demand | auto`.
- `privacy.excluded_titles`: excluded meetings. A meeting whose title contains one of these words
  (case and accents ignored) is still listened to and transcribed, but **confidential**: nothing
  of it goes to the agent, and no "call detected" notification is shown for such a call. The
  title is checked when the meeting is planned, when it starts (planned or not), and whenever it
  gets a new one: call window title, linked calendar event, rename (`rename_meeting`, whatever
  the meeting's status). The switch cancels its pending jobs and runs, as
  `set_confidential(id, true)` does; a title without an excluded word never makes a meeting
  non-confidential again.
- `privacy.keep_meeting_audio` (D-004 in `docs/decisions.md`, default `false`): a meeting that
  starts while it is on keeps its audio once it ends (§5, "Kept meeting audio"), unless it is
  confidential; each meeting can still turn it on or off (`set_keep_audio`). A personal field: a
  team file neither exports nor imports it.
- `privacy.confidential_local_summary` (D-001 in `docs/decisions.md`, default `true`): a
  confidential meeting (or a meeting of a confidential project) makes no AI call that leaves the
  computer; with this on and a local model ready (helper installed, the chosen model downloaded
  and checked), its summary is written by the local AI, whatever `agent.provider`,
  `agent.tiers.summary`, the project's agents and `agent.quota_backup` say. The run is marked
  local-only: the core refuses it unless the adapter it resolved, checked right before the run,
  is `local`, without tools, for the summary only. Correlation, questions, action checks,
  project status, meeting preparation and the automatic export stay refused; its actions and
  decisions are never carried into the project's other meetings, and none of theirs into its
  summary. Off, or without a local model: no summary at all (`regenerate_report` refused), as
  before. Personal (not in team exports).
- `report.templates` (custom summary formats, saved or imported with team settings): at most 50
  (the next ones are dropped), a name on one line of at most 120 characters, instructions of at
  most 4,000 characters (cut beyond) without control characters other than line breaks and tabs.
  In the summary prompt, the chosen format's instructions sit in a data block, introduced as a
  description of the summary's form only. The name and instructions are cleaned by
  `crates/steno-core/src/inbound/` (`text`, §9).
- `privacy.auto_export_dir`: after each summary of a non-confidential meeting, an `export` job
  writes `<dir>/<meeting id>.md` (full Markdown export). A meeting made confidential (directly, live,
  or through its project) or deleted (`delete_meeting`, `delete_project` with its meetings,
  `delete_all_data`) loses exactly that file, nothing else in the folder; an `export` job that was
  running then removes the file it wrote, and a summary that ends just after the switch queues
  neither its export nor its correlation. `set_confidential(id, false)` on a meeting that was
  confidential and has a summary queues the export again.
- `privacy.auto_export_vault` (default `false`): the automatic export writes, instead of
  `<meeting id>.md`, a note-vault file (Obsidian and similar) named
  `<YYYY-MM-DD> <title> [<short id>].md`, where the short id is the first 6 hexadecimal digits of
  the SHA-256 of the meeting id; the title is cleaned so the name is safe everywhere (no `/ \ : *
  ? " < > | [ ] # ^` or control character, spaces collapsed, no leading or trailing dot or space, at
  most 120 bytes, never a Windows reserved name). When that name holds another meeting's file
  (or a folder), ` (2)`, ` (3)`… goes before the short id. The file starts with a YAML header:
  `date` (`YYYY-MM-DD`), `project` (if any), `participants` (people who spoke outside the asides:
  the names given to speakers, `profile.name` for « Moi »; the named speakers when the
  transcript is gone), `tags` (`steno` and the project's slug), `duration` (minutes, when the end
  is known) and `steno_id` (the meeting id). Actions are tasks, `- [ ] who: what (due)`, `- [x]`
  once done, in place of the summary's own Actions list; decisions say the earlier decision they
  replace, or that a later meeting replaced them (never quoting a confidential meeting). Headings
  and labels follow the interface language. With `privacy.auto_export_wikilinks` (default
  `true`), the project and the people are `[[wikilinks]]`.
  A note-vault file belongs to a meeting when its name ends with ` [<short id>].md`, it is a
  regular file and its header's `steno_id` does not name another meeting (a header edited away
  still counts). Confidentiality and deletion remove every such file of the meeting, plus
  `<meeting id>.md`; writing one format removes the meeting's file in the other, and its file
  under an earlier name. Renaming the meeting (`rename_meeting`), renaming its project
  (`update_project`), moving it to another project (`set_meeting_project`, `merge_projects`) or
  detaching it (`delete_project` without its meetings) queues its export again, so the file is
  rewritten under its new name. Switching `auto_export_vault` or `auto_export_wikilinks` (same
  folder) queues the export of every summarized, non-confidential meeting in the new format.
- TOML import/export: same sections, **without** `profile.name`, `privacy.auto_export_dir`,
  or repositories (no path, no personal data).
  The fields that belong to the user or to their computer are left out of the export and
  ignored on import (an older export that still has them never overwrites the importer's own
  values): `profile.name`, `profile.role`, `profile.theme`, `profile.color_theme`, `profile.app_icon`, `profile.launch_at_login`, `profile.slash_search`, `audio.input_device`,
  `audio.input_device_name`, `audio.shortcuts`, `audio.island`, `voice.feedback_device`,
  `privacy.auto_export_dir`, `privacy.auto_export_vault`, `privacy.auto_export_wikilinks`,
  `privacy.confidential_local_summary`, `privacy.keep_meeting_audio`, `agent.custom_command`,
  `agent.quota_backup` and `agent.local_model` (`PERSONAL_FIELDS` in
  `settings/team.rs`). Every other field is exported, `profile.team`, `profile.jira_key_pattern`,
  `profile.language` and `privacy.consent_message` included: a team shares its interface language
  and the wording of its consent message (write it without a personal name).
  A team file without `report.auto_summary` (an older export, or written by hand): with
  `report.context_delay_s = 60`, the former default, neither it nor
  `report.ask_context_on_stop` is applied; with another delay, `auto_summary` becomes `true`.
  Team import (`import_settings`) also keeps the user's own security choices:
  `agent.custom_command`, `agent.allow_api_key`, `updates.auto_install`, `agent.provider` and
  `agent.tiers.*.agent` (plus that usage's `model` and `effort` when the team uses another
  agent), and `privacy.consent_reminder`. `privacy.excluded_titles`,
  `correlation.exclude_words` and `audio.vocabulary` are merged (nothing is removed; vocabulary
  words are trimmed and compared case-insensitively, so a file with only
  `[audio] vocabulary = [...]` shares a team's jargon), `correlation.mode` never becomes
  `auto`, retention can only get shorter, and an app with `browser: true` is never enabled by
  an import. An import never widens the tool-call budgets either (`agent.live_tool_budget`,
  `correlation.budget`: only a smaller one applies, and `0`, which means no limit, counts as
  the largest), keeps `agent.use_skills` as the user set it, and leaves out a `model` that is
  not a valid identifier (the user's own stays). Imported `audio.call_apps`: an app the user
  already has (same `id`) keeps its name, bundles and `browser` flag, and can only be disabled;
  a new app always comes disabled, its `browser` flag is decided from the bundles (one that
  names a known browser, or is a prefix of one such as `com.google`, makes a browser app
  whatever the file says), and bundle prefixes that match every app (`com.`, `org`, fewer than
  three characters) are dropped.
- **Team settings import** (input contract, §9): a TOML text, from a file the user picks or pastes
  (Settings → Import, `import_settings`) or a file given to `steno settings import <file>`.
  Format version: the top-level key `steno_format`, which `export_settings` writes first
  (`steno_format = 1`); a file without it is version 1 (exports made before it existed). Versions
  of Sténo before it ignore the key like any key they do not know, so their import reads these
  files. The key is never kept in the settings. Refused, nothing changed: a text over 1 MB
  (1,048,576 bytes), checked before it is parsed (« settings too large (over 1 MB) »); invalid TOML
  or a value of the wrong type; a version above 1 (« this file was made by a newer version of
  Sténo: update Sténo »), or a `steno_format` that is not a whole number of at least 1 (« invalid
  format version (steno_format) »); a value the save refuses (see the checks below). Unknown keys
  and sections are ignored. Then the personal fields and the user's own choices above stay as
  they are, and the imported texts and lists are cleaned and cut as on every save (« Texts and
  lists of the settings »). In the merged lists (`privacy.excluded_titles`,
  `correlation.exclude_words`, `audio.vocabulary`), the file's entries are cleaned before they are
  compared with the user's, and are added after them: when the list reaches its limit, the
  file's last entries are the ones left out.
- **Texts and lists of the settings** (every save: `save_settings`, `import_settings`; checked by
  `crates/steno-core/src/inbound/`, §9). A single line means: control characters and Unicode line
  or paragraph separators become spaces, runs of white space one space, both ends trimmed. A list
  entry longer than its limit once on a single line is dropped, never cut.
  - Word lists, `audio.vocabulary`, `privacy.excluded_titles`, `correlation.exclude_words`,
    `voice.prefixes`, `voice.variants` and each list of `voice.verbs`: at most 500 entries, each
    on a single line of at most 100 characters; empty, repeated and longer entries are dropped,
    then the entries after the 500th.
  - `voice.verbs`: every key is kept, including keys this Sténo does not know (intents of a newer
    version), within bounds: a key on a single line (no control character or line separator), not
    blank, of at most 60 characters, else it is dropped with its list; at most 50 keys, the known
    intents (`search`, `check`, `note`, `recap`, `cancel`, `stop`, `history`) always among them,
    then the other keys in sorted order (by Unicode code point). Each list is a word list.
  - `audio.call_apps`: at most 50 apps (the next ones are dropped), each with an `id` and a `name`
    on a single line of at most 120 characters (cut beyond, ending with `…`), and at most 50
    bundles, each on a single line of at most 255 characters (empty, repeated and longer bundles
    dropped). An app without `id` or bundle is dropped, as is a second app with the same `id`.
  - `voice.wake_word`: a single line, cut to 60 characters without a mark (and without a trailing
    space); empty, the save is refused.
  - `privacy.consent_message`: at most 2,000 characters, line breaks written `\n`, no control
    character other than `\n` and `\t`, both ends trimmed; empty, the default message.
  - `profile.team`: a single line of at most 120 characters (cut beyond, ending with `…`).
    `report.templates`: see above; an `id` on several lines or over 200 characters is derived
    from the template's name, as an empty one is. `profile.jira_key_pattern`,
    `agent.tiers.*.model` and `.effort`: see below.
- `agent.quota_backup` (« Agent de secours si le quota est épuisé », issue #506): an agent id
  (`codex`, `gemini`…), empty = off, the default. When the agent of a `report`, `correlate`,
  `check_actions` or `project_status` job is out of quota, the job goes at once to this agent (payload
  `agent`, every use with the CLI's default model and effort, the summary credited to it) instead of
  waiting, if it is installed, is not `custom` nor the agent out of quota, the job was not already
  handed to another agent, and neither the meeting nor the project is confidential (read failures
  count as confidential). One notification (« 🔁 Agent de secours »). If the backup is out of quota
  too, the job waits as usual, and goes back to the chosen agent once the quota is back. Same
  read-only policy as any run. A value that names no known agent is refused on save. `local` (the
  local AI) only takes `report` jobs: the other jobs wait for the quota.
- Values that reach an agent's command line or instructions are validated on save
  (`save_settings`, `import_settings`): `agent.tiers.*.effort` must match `[a-z0-9][a-z0-9_-]{0,19}`;
  `agent.tiers.*.model` must be 1 to 128 ASCII characters among letters, digits and
  `. _ : / @ [ ] + -`, starting with a letter or a digit (never `-`, which a CLI would read as
  an option), otherwise the save is refused (an invalid old-format `agent.models.*` value is
  cleared instead); `profile.jira_key_pattern` is kept on a single line (control characters
  become spaces), at most 200 characters, and must be a valid regular expression. `test_agent`
  applies the same model and effort rules to its arguments.

---

## 5. App API (Tauri 2)

The front end calls `invoke(name, args)`; argument names are in `camelCase` on the JS side
(converted automatically by Tauri).

Errors: a command that fails rejects with a string in the interface language (`profile.language`;
`auto` follows the system). The core writes its messages with `tr(fr, en)`
(`crates/steno-core/src/i18n.rs`) or in French translated on the way out by
`i18n_messages::localize` (`steno_core::api::dispatch`, and `e()` in
`app/src-tauri/src/commands/mod.rs`). The text is for people: never match on it, in the interface
or in a test. Behind the string, `dispatch` returns a typed `ApiError`: `UnknownCommand` (not
a §5 command), `InvalidArgument` (missing or invalid argument) or `Failed` (the command ran and
failed) or `Unavailable` (an agent feature that the settings leave unavailable: with the local AI
as the main engine, `ask` with a question, `ask_history`, `correlate`, `check_project_actions`,
`refresh_project_status`, `prepare_questions`, `prepare_apply` and `template_from_example` are
refused, whatever calls them: app, menu bar panel, CLI, HTTP backend) or `PasswordRequired` (a
`.steno` file protected by a password, read without one: `inspect_meeting_file`,
`import_meeting_file`, `merge_meeting_file`, `import_project_file`, `open_meeting_file`, and an archive of `.steno` files holding a protected file: `inspect_archive`, `import_archive`); the HTTP backend (§7) answers a status from it.
The failures the interface tells apart carry a stable **code**, which it matches instead of the
text: `password_required` (`ApiError::code`). The app's `inspect_meeting_file`,
`import_meeting_file`, `merge_meeting_file`, `import_project_file`, `open_meeting_file`, `inspect_archive` and `import_archive` reject with `{ message: string, code: string | null }`
instead of a string, the HTTP backend adds `"code"` to its error body, and the interface reads
both into an `ApiError` (`app/ui/src/lib/errors.ts`).

In the app, commands that edit settings, meetings (title, notes, speakers, segments, context,
participants, confidentiality, report), actions, repositories or connectors, delete data (and the
previews of a bulk deletion), install an update, write a file, export, import or merge a `.steno` file (or an archive of them) or request a permission only answer the main window
(`main_window_only` in `app/src-tauri/src/commands/mod.rs`). The other windows may only call the
commands listed for them in `app/src-tauri/src/window_commands.rs`, checked before any command
runs: any other command, a new one included, is refused. The menu bar panel calls `live_state`,
`get_settings`, `get_permissions`, `agent_capabilities`, `start_meeting`, `stop_meeting`,
`pause_meeting`, `resume_meeting`, `set_mic_muted`, `set_live_confidential`, `ask` (live
meeting only), `recent_requests`, `list_projects`, `suggest_project`, `log_ui_error` and
`open_main`; `start_meeting` may carry `projectId` (picked in the panel, preselected with
`suggest_project`). The island (macOS, `audio.island`, window `island`) calls `live_state`,
`get_settings`, `get_permissions`, `agent_capabilities`, `get_transcript` (`include_private:
false` only), `stop_meeting`, `ask` (live meeting only), `log_ui_error` and `open_main` (`/live`,
when its sentences are clicked);
it receives the `steno://island` event (`{ expanded: boolean, notch: { width, height } | null }`,
points) when it is placed and when the cursor enters or leaves it.

### Types (TypeScript)

```ts
type Channel = "me" | "them";
type Meeting = { id: string; title: string | null; title_source: string | null;
  started_at: string; ended_at: string | null;
  status: "planned" | "live" | "ended" | "processing" | "done" | "error"; /* planned: scheduled, started_at = scheduled time */
  confidential: boolean; agent_provider: string | null; agent_session_id: string | null /* unused by the interface */;
  correlation: "off" | "on_demand" | "auto" | null /* null: no mode stored */;
  call_app: string | null /* id of the call's app (teams, slack…), null when started without a call */;
  project_id: number | null /* project of the meeting (at most one) */ };
type MeetingSummary = Meeting & { correlated: boolean; open_actions: number;
  segment_count: number; snippet: string | null };
type Segment = { id: number; meeting_id: string; seq: number; ts: string; t0: number | null; t1: number | null;
  channel: Channel; speaker: string; text: string; private: boolean; is_echo: boolean; request_id: string | null };
type MeetingAudio = { meeting_id: string;
  state: "off" | "on" | "kept" | "failed"; /* on: kept once the meeting ends; failed: see error */
  bytes: number /* size on disk */; duration_s: number /* asides cut */;
  mime: string | null /* audio/mp4 (macOS) or audio/ogg (Linux), once kept */;
  cuts: [number, number][] /* spans of the sentence clock cut from the file (asides): a sentence
    at t plays at t minus the cut time before it */; error: string | null;
  no_audio: number[] /* ids of the sentences the audio has nothing for (merged from a received
    .steno file, or outside the kept audio after a resume): never played */ };
type Speaker = { label: string; display_name: string | null };
type Note = { id: number; meeting_id: string; ts: string; text: string; source: "user" | "voice" | "shared";
  at_s: number | null; kind: "text" | "mark"; private: boolean };
// text: Markdown as typed (a `#` heading or a `-` list item keeps the outline); at_s: seconds on the
// transcript's timeline when started while listening (null after the meeting); kind "mark": "mark this
// moment" (text: an optional label); private: started during an aside (shown to the user only)
type Extract = { id: number; meeting_id: string; meeting_title: string | null; meeting_started_at: string;
  project_id: number | null; t0: number | null; t1: number | null; title: string | null;
  created_at: string; updated_at: string; sentences: ExtractSentence[] };
// A passage of a meeting's transcript the user saved (#947). t0/t1: start and end on the transcript's
// timeline (null without times); title: the user's one-line title or comment; sentences: read from the
// transcript as it is now (§1, 024), in its order, never an aside or an echo; empty when the passage is
// no longer in the transcript.
type ExtractSentence = { segment_id: number; ts: string; t0: number | null; t1: number | null;
  speaker: string /* label */; display_name: string | null /* the name given to that speaker */; text: string };
type Request = { id: string; meeting_id: string | null; created_at: string;
  origin: "voice" | "text" | "hotkey" | "cli"; intent: "search" | "check" | "note" | "recap" | "cancel" | "stop" | "history";
  query: string; context_seconds: number | null; tier: "quick" | "search" | "summary";
  status: "queued" | "running" | "done" | "error" | "cancelled" | "refused";
  started_at: string | null; finished_at: string | null; error: string | null;
  summary: string | null; answer_md: string | null; tools_used: string[];
  project_id?: number | null /* history question about one project's meetings */ };
type Report = { meeting_id: string; markdown: string; generated_at: string; provider: string | null;
  model: string | null; correlated: boolean; version: number };
type ReportVersion = { version: number; generated_at: string; correlated: boolean };
type ReportRef = { id: number; kind: string; ref: string; title: string | null; url: string | null;
  verified: boolean; note: string | null };
type Decision = { id: number; meeting_id: string; text: string; created_at: string;
  replaced_in?: string | null /* meeting whose decision replaced this one */; replaced_by?: string | null;
  meeting_title?: string | null /* its meeting's title, from list_decisions only */ };
type Action = { id: number; meeting_id: string; owner: string | null; text: string; due: string | null;
  status: "open" | "done"; meeting_title?: string | null; meeting_started_at?: string;
  owner_display_name?: string /* listed actions: name given to the owner's speaker label in its meeting */;
  check?: ActionCheck };
// Agent check of an action (`check_project_actions`): a suggestion, never applied by itself.
type ActionCheck = { status: "done" | "in_progress" | "not_started" | "unknown"; evidence: string;
  url: string | null; checked_at: string };
type Draft = { id: number; kind: string; target: string | null; body: string; created_at: string };
type MeetingDetail = { meeting: Meeting; speakers: Speaker[]; notes: Note[]; requests: Request[];
  report: Report | null; report_versions: ReportVersion[]; refs: ReportRef[];
  decisions: Decision[]; actions: Action[]; drafts: Draft[];
  import?: MeetingImport | null /* imported from a `.steno` file; absent for the user's own meetings */ };
type MeetingImport = { from: string | null /* sender's name, when the file gives one */; imported_at: string;
  exported_at: string /* when the file was written (its revision), RFC 3339 UTC */ };
// What a `.steno` file holds, of either kind (`inspect_meeting_file`): nothing is written.
type SharePreview = { kind: "meeting" | "project"; sender: string | null; exported_at: string; transcript: boolean;
  meetings: { share_id: string; title: string; started_at: string; ended_at: string | null;
              segments: number; decisions: number; actions: number; refs: number /* the summary's links */;
              existing: ExistingMeeting | null /* the local meeting it already is */ }[];
  existing: ExistingMeeting | null /* a meeting file: the local meeting it already is; always null for a project file */;
  project: { share_id: string; name: string;
             existing: { project_id: number; name: string; archived: boolean } | null /* the local project that has its share id */ } | null /* a project file only */;
  merge_candidates: MergeCandidate[] /* a meeting file not here yet: the user's meetings at the same time, where it may be merged; [] otherwise */ };
type ExistingMeeting = { meeting_id: string; newer: boolean /* a newer export of a meeting imported (or merged) before */;
  from: string | null /* sender named by the file it was imported (or merged) from (informative only); null for the user's own meeting */;
  merged: boolean /* the file was merged into this meeting: an update merges its new content */ };
type ImportOutcome = { meeting_id: string; status: "created" | "existing" | "updated" };
// A meeting of the user's that took place while the file's meeting did (neither planned nor live), the longest overlap first, at most 5.
type MergeCandidate = { meeting_id: string; title: string | null; started_at: string; ended_at: string | null;
  overlap_seconds: number /* whole seconds both lasted at the same time, more than 0 */; confidential: boolean };
// A meeting file merged into one of the user's meetings (`merge_meeting_file`).
type MergeOutcome = { meeting_id: string /* the meeting merged into */; sentences_added: number;
  sentences_skipped_as_duplicates: number /* the file's sentences it already had: its own kept */;
  actions_added: number; decisions_added: number; refs_added: number;
  summary_queued: boolean /* a new summary is queued, as « Régénérer » queues one */ };
// A project's `.steno` file: the meetings left out of it (named before it is written), and the import of one.
type LeftOutMeeting = { meeting_id: string; title: string | null; started_at: string; reason: "confidential" | "live" };
type ProjectFilePreview = { meetings: number /* in the file */; left_out: LeftOutMeeting[] };
type ProjectFileExport = { data: string /* the file, in base64 */; left_out: LeftOutMeeting[] };
type ProjectImportOutcome = { project_id: number; project_created: boolean; meetings: ImportOutcome[] /* each meeting of the file, in its order */ };
// Several meetings (Id = string) or projects (Id = number) deleted at once, or what would be (preview).
type BulkOutcome<Id> = { deleted: Id[] /* in the order given, each id once */;
  skipped: BulkSkipped<Id>[] /* left out, in the order given: never deleted, never silent */;
  meetings?: number /* projects only: meetings of the deleted projects (planned ones included), deleted with them or detached */ };
type BulkSkipped<Id> = { id: Id; title: string | null /* meeting title or project name; null when none or not found */;
  reason: "live" /* a meeting being listened to; a project with one, when its meetings would be deleted */
    | "planned" /* a meeting that has not taken place yet */ | "not_found" | "failed" /* its deletion failed: cause in steno.log */ };
// A `.steno` file read from a path (`open_meeting_file`): imported as previewed.
type OpenedMeetingFile = { data: string /* the file as read, in base64: what `import_meeting_file` takes */; preview: SharePreview };
// Several meetings, or several projects, shared at once: a `.zip` of `.steno` files ("`.steno` files", Archives).
type SelectionLeftOut = { id: string | number /* the meeting's id, or the project's */;
  title: string | null /* meeting title or project name; null when none or not found */;
  reason: "confidential" | "planned" | "live" | "not_found" };
type SelectionShare = { files: number /* `.steno` files in the archive: one per meeting, or per project */;
  left_out: SelectionLeftOut[] /* selected items left out, in the order given: never shared, never silent */;
  meetings_left_out: LeftOutMeeting[] /* projects only: their meetings left out of their files */ };
type SelectionArchive = SelectionShare & { data: string /* the archive, in base64 */; name: string /* proposed file name */ };
type SavedSelectionArchive = SelectionShare & { path: string };
// What an archive of `.steno` files holds (`inspect_archive`) and what its import did (`import_archive`), file by file, in its order.
type ArchivePreview = { files: { name: string /* its file name in the archive */;
  preview: SharePreview | null /* as `inspect_meeting_file` says it, without merge candidates; null when it cannot be read */;
  error: string | null /* why it cannot be read */ }[] };
type ArchiveImportOutcome = { files: { name: string; meeting: ImportOutcome | null /* a meeting file */;
  project: ProjectImportOutcome | null /* a project file */;
  error: string | null /* not imported (unreadable, or its import failed): nothing of it written */ }[] };
type SearchHit = { meeting_id: string; title: string | null; started_at: string;
  kind: "segment" | "report" | "note" | "extract"; snippet: string; ts: string | null;
  segment_id: number | null /* the sentence a "segment" hit comes from (`?tab=transcript&segment=<id>` opens at it), or an "extract" hit's first sentence; null for a report */;
  extract_id?: number | null /* the extract an "extract" hit is; absent for the other kinds */ };
type LiveState = { state: "idle" | "listening" | "paused" | "processing";
  /* processing: listening is stopped and the core is still saving the sidecar's last sentences
     (from `stop_meeting` until the sidecar drains, a few seconds at most); `meeting` is still
     set, and live commands (a new `start_meeting`, pause, aside, mute) wait until the state is
     `idle`. The summary that follows is reported by `Meeting.status`, not here. */
  meeting: Meeting | null; levels: { me: number; them: number }; aside: boolean;
  mic_muted: boolean;       /* mic muted in Sténo (`set_mic_muted`): nothing you say is transcribed */
  sidecar: "running" | "starting" | "stopped" | "missing" | "error"; last_error: string | null;
  pending_requests: number;
  call: { active: boolean; app: string | null; app_name: string | null; title: string | null };
  keep_audio: boolean /* the meeting being listened to keeps its audio once it ends (D-004): shown while on */ };
type AgentInfo = { id: string; name: string; support: "supported" | "experimental" | "generic";
  installed: boolean; version: string | null; error: string | null;
  capabilities: { resume_session: boolean; stream_json: boolean; read_only_files: boolean;
                  tool_deny_list: boolean; extra_dirs: boolean;
                  reads_any_file: boolean;    /* true: the UI warns where the agent is chosen (D-002) */
                  may_write_files: boolean }; /* true: the UI warns where the agent is chosen (D-008) */
  efforts: string[];        /* reasoning levels the CLI accepts (e.g. low…max); empty = not adjustable */
  lists_models: boolean };  /* true: `list_models` asks the CLI; false: suggestions + free input */
type ModelInfo = { id: string; name: string; note: string | null };
type AudioDevice = { id: string; name: string; default: boolean;
  transport: "builtin" | "usb" | "bluetooth" | "virtual" | "aggregate" | "other" };
type Connector = { id: number; provider: string; name: string; status: string; detected_at: string;
  use_live: boolean; use_correlation: boolean; write_blockable: boolean };
  /* status: "connected" | "needs_auth" | "pending" | "failed" | "configured" | "absent" | "unknown";
     the UI shows a translated label, and "Unknown (token)" for any other value */
type Repo = { id: number; label: string; path: string; use_live: boolean; use_correlation: boolean;
  exclude_globs: string };
type WakeCheck = { warnings: string[]; errors: string[]; syllables: number;
  history_count: number; meetings_scanned: number };
type VariantCheck = { accepted: string[]; rejected: { variant: string; reason: string }[] };
type WakeDetect = { detected: boolean; intent: string | null; query: string | null };
type DoctorItem = { name: string; status: "ok" | "warn" | "error"; message: string; fix: string | null };
type Project = { id: number; name: string; context: string /* base context, free text */;
  template: string | null /* report format, null = the settings' default */; archived: boolean;
  created_at: string; updated_at: string | null;
  language: string | null /* spoken language of its meetings (ISO 639-1), null = the settings' */;
  repo_ids: number[] | null; connectors: string[] | null /* among those checked in Settings, null = all */;
  correlation: "off" | "on_demand" | "auto" | null /* null = the meeting's */; confidential: boolean;
  retention_days: number | null /* transcript retention, never longer than the settings' */;
  agent: { search: TierChoice; summary: TierChoice; quick: TierChoice } | null /* per use, blank = the settings' */ };
type ProjectSummary = Project & { meeting_count: number /* planned ones excluded */; open_actions: number;
  last_meeting_at: string | null; next_meeting_at: string | null /* next planned meeting */ };
type ProjectFile = { id: number; project_id: number; name: string; kind: string; size: number; chars: number;
  truncated: boolean; added_at: string };
type ProjectDetail = Project & { files: ProjectFile[]; doc_chars: number;
  doc_limit: number /* characters of documents sent with each report; beyond, the last ones are left out */;
  status?: ProjectStatus | null /* absent until the user first asks for it */;
  series?: { series: string; title: string }[] /* calendar series whose occurrences join it */;
  status_job?: ProjectJob | null /* last `project_status` job while it waits or runs, or when it failed */;
  check_job?: ProjectJob | null /* last `check_actions` job, the same way */ };
// A project's job, shown until a run of it ends well or is cancelled (then `null`). The core emits
// `steno://meetings` each time a run of it ends, whatever the outcome, once the job is recorded.
type ProjectJob = { state: "pending" | "running" | "error";
  error: string | null /* why it failed, or why it waits (agent out of quota), in the user's language */;
  finished_at: string | null /* when it failed */ };
type ProjectBrief = { last_meeting: { id: string; title: string | null; started_at: string } | null;
  decisions: Decision[] /* standing ones */; questions: string /* markdown */; actions: Action[] };
type ProjectStatus = { markdown: string; updated_at: string;
  context_proposal: string | null /* base context suggested by the agent, applied only if accepted */;
  stale: boolean /* a summary of the project is not in it */ };
type ProjectSuggestion = { key: string; name: string; project_id: number | null;
  meetings: { id: string; title: string | null; started_at: string }[] /* newest first */ };
type ProjectReport = { meeting_id: string; title: string | null; started_at: string; version: number;
  generated_at: string; markdown: string };
type Settings = /* section 4 */;
```

```ts
type AgentCapabilities = { local_only: boolean /* the local AI is the main engine */;
  agent_features: boolean /* questions, correlation, action checks, project status, format suggestion, meeting preparation */;
  local_summary: boolean /* the summaries are written by the local AI */,
  confidential_summary: boolean /* a confidential meeting gets a summary written by the local AI
    (D-001): `privacy.confidential_local_summary` on and a local model ready */ };
type LocalModelEntry = { id: string; name: string; size_class: "fast" | "balanced" | "best"; file: string; url: string;
  sha256: string; size: number /* bytes */; license: string; author: string; languages: string[]; params_b: number;
  min_ram_gb: number; n_ctx: number; quality: { score: number; passed: boolean; minutes: number | null; measured_on: string } | null;
  installed: boolean; verdict: "ok" | "slow" | "insufficient" /* on this machine */; minutes_per_meeting: number | null };
type LocalDownload = { model: string; received: number; total: number;
  state: "downloading" | "verifying" | "done" | "failed" | "cancelled"; error: string | null };
type LocalModelStatus = { active: string; models: LocalModelEntry[]; helper: boolean /* steno-llm found */;
  machine: { ram_gb: number | null; cores: number; apple_silicon: boolean; cpu_supported: boolean };
  download: LocalDownload | null };
// An audio or video file before its import (`inspect_recording`): only its name, size and dates
// are read.
type RecordingPreview = { path: string /* absolute, links resolved */; file_name: string; size: number;
  title: string /* from the file name */; started_at: string | null /* the file's creation date, local time */ };
// The recording import in progress, or the last one since the app started (`import_recording`).
type RecordingImport = { id: string; file_name: string; title: string;
  state: "running" | "done" | "failed" | "cancelled";
  stage: "starting" | "decode" | "transcribe" | "diarize" | "saving";
  done: number; total: number /* seconds of the file in this stage; total 0 while unknown */;
  sentences: number; confidential: boolean;
  meeting_id: string | null /* done */; error: string | null /* failed, in the settings' language */;
  cancelled_by: "listening" | null /* cancelled because listening started; null: by the user */ };
```

### Commands

| Command | Arguments | Returns |
|---|---|---|
| `live_state` | — | `LiveState` |
| `start_meeting` | `title?: string, inPerson?: boolean, projectId?: number` (`projectId`: the meeting goes in that project; refused for an archived project; without a title: the current call's title if there is one; the sound captured is that app's. `inPerson`: in-person meeting, the Mac's microphone only, `call_app = "room"`, sentences labelled « Salle » ("Room"), then speakers identified at the end of the meeting from `me.wav`) | `Meeting` |
| `stop_meeting` | — | `null` (once the meeting is ended: `LiveState.state` goes `processing` while the sidecar drains, then `idle`) |
| `set_aside` | `on: boolean` (no effect outside a meeting; a meeting always starts out of aside) | `null` |
| `set_live_confidential` | `on: boolean` | `null` |
| `ask` | `query: string, meetingId?: string` | `Request` |
| `ask_history` | `query: string, projectId?: number` | `Request`. With `projectId`: only that project's meetings are searched, its base context and status are added, its agent answers (`Request.project_id`); refused for a confidential project |
| `cancel_request` | `id: string` | `null` |
| `recent_requests` | `limit: number` | `Request[]` |
| `list_meetings` | `filter: { query?, from?, to?, correlated?: boolean, openActions?: boolean, planned?: boolean, projectId?: number, noProject?: boolean, limit?, offset? }` (`planned: false`: leaves out the planned meetings, whatever their date, so the sidebar's « Récentes » lists the meetings held and the live one; `planned: true`: only them; `noProject`: meetings without a project; ignored with `projectId`; `limit` defaults to 200, at most 5000) | `MeetingSummary[]`, newest first (`started_at`, then `id`, both descending), so pages asked with `offset` never overlap |
| `get_meeting` | `id` | `MeetingDetail` |
| `get_transcript` | `id, includePrivate: boolean` | `Segment[]` |
| `get_report_version` | `id, version: number` | `Report` |
| `rename_meeting` | `id, title` | `null` (an empty title is refused; unknown meeting: "meeting not found") |
| `set_confidential` | `id, on: boolean` | `null` |
| `get_meeting_audio` | `id` | `MeetingAudio` (`state: "off"` when the meeting keeps no audio; never the audio itself) |
| `set_keep_audio` | `id, on: boolean` | `MeetingAudio` (on: refused for a confidential meeting or project, and for an ended meeting whose recording is gone; an ended meeting has its audio kept at once. Off: deletes the kept audio at once, « Supprimer l'audio », transcript and summary kept) |
| `delete_meeting` | `id` | `null`; refused while the meeting is being listened to (`live`): "stop listening before deleting this meeting" (listening never stops on its own; the meeting screen disables its delete button) |
| `preview_delete_meetings` | `ids: string[]` | `BulkOutcome<string>`: what `delete_meetings` would delete and leave out now; nothing is deleted. The confirmation names the meetings left out before the user confirms |
| `delete_meetings` | `ids: string[]` | `BulkOutcome<string>`: each meeting deleted as by `delete_meeting` (run and cache folders, the agent's session, its automatic export; backups marked outdated); a meeting being listened to (`live`), a planned one (`planned`) and an unknown id (`not_found`) are left out, each one checked just before its deletion; one whose deletion fails is left out (`failed`) and the others are still deleted. One `steno://meetings` at the end, when something was deleted. `ids`: [Bulk deletion ids](#bulk-deletion-ids) (§9), refused as a whole before anything is deleted. `steno meetings delete <id>… [--yes]` runs the same deletion |
| `rename_speaker` | `meetingId, label, displayName` | `null` (unknown meeting: "meeting not found") |
| `add_note` | `meetingId, text` | `Note` (an empty note is refused; unknown meeting: "meeting not found"). For the meeting being listened to, `at_s` is where the note falls on the transcript (the last sentence saved, plus the time since it was said; else the time since the start) and `private` is the aside's state; `steno://notes` follows. Island (macOS): the live meeting only |
| `update_note` | `id: number, text` | `null` (saved at every change by the notepad; a marked moment may be left without text) |
| `delete_note` | `id: number` | `null`; `steno://notes` follows |
| `mark_moment` | `meetingId?: string` (default: the live meeting; the island always marks the live meeting) | `Note` of `kind: "mark"`, empty text, at the current point of the meeting being listened to; "no meeting in progress for this note" when nothing is listened to. `steno://notes` follows. The global shortcut `audio.shortcuts.mark` and `steno-app --mark` do the same |
| `list_extracts` | `meetingId?: string, projectId?: number` (neither: all of them) | `Extract[]`: newest meeting first, then in the order of the transcript |
| `create_extract` | `meetingId, segmentIds?: number[]` (at most 2,000, a repeated id kept once) `, noteId?: number, title?: string` (one line, 500 characters at most, line breaks and control characters become spaces) | `Extract`: the sentences `segmentIds`, or with `noteId` the sentences of that marked moment's passage (from 30 s before it to 30 s after, asides and echoes left out; its label is the title when none is given). Refused, nothing written: an unknown or confidential meeting (« réunion confidentielle : pas d'extrait »), no sentence, a sentence of another meeting or unknown, an aside sentence (« une phrase dite en aparté ne va jamais dans un extrait ») or an echo, a note that is not a marked moment of the meeting, one typed during an aside or one without `at_s`, a passage with no sentence. `steno://meetings` follows |
| `rename_extract` | `id: number, title?: string` (empty or absent: none; same bounds as above) | `Extract` |
| `delete_extract` | `id: number` | `null`; the transcript keeps its sentences. `steno://meetings` follows |
| `export_extract` | `id: number, format?: "txt" \| "markdown"` (default `txt`) | `string`, in the interface language: `txt` is the title or comment (if any), the context line « Comité hebdomadaire, 12 mars 2026, 10:42–10:44 » / "Weekly committee, 12 March 2026, 10:42–10:44" (meeting title, day, local clock times of the passage: the meeting's start plus `t0` / `t1`), an empty line, then the sentences as the `txt` transcript export writes them (`[mm:ss] Speaker: text`, renamed speakers by their name); `markdown` is `## <title or "Extract">`, the context line in italics, then the sentences quoted. Never an aside sentence |
| `save_extract` | `id: number, format: "txt" \| "markdown"` | `string \| null` (app: "Save as…" window — default name `<date>-<meeting title slug>-extrait-<HHMM>.txt\|md`, `extract` in English — then the file written by the core; the path, or null if cancelled or outside the app) |
| `export_extract_file` | `id: number, password?: string` | `string`: the extract as a `.steno` file, in base64 ("`.steno` files", Extract files below), protected by `password` when one is given. Gives the extract its share id the first time. Refused for an unknown extract, one whose passage is no longer in the transcript, a confidential meeting (also when it becomes so while the file is written), a planned or live one, and a password of fewer than 8 or more than 1,024 characters (checked first) |
| `save_extract_file` | `id: number, password?: string` | `string \| null` (app: "Save as…" window — default name `<date>-<meeting title slug>-extrait-<HHMM>.steno` (`extract` in English), `.steno` filter — then the file written by the core, the same as `export_extract_file`'s, with the same refusals checked once the path is chosen, a password's length before the window opens; the path, or null if cancelled or outside the app) |
| `save_extract_audio` | `id: number` | `string \| null` (app only: "Save as…" window — default name `<date>-<meeting title slug>-extrait-<HHMM>.m4a` on macOS, `.ogg` on Linux, `extract` in English — then the extract's audio written by the core: "Audio of an extract" below; the path, or null if cancelled or outside the app). Refused before the window opens, and again once the audio is cut: an unknown extract, a confidential meeting (« réunion confidentielle : pas d'audio d'extrait »), a meeting whose audio is not kept (« l'audio de cette réunion n'est pas conservé sur cet ordinateur »), an extract whose passage is no longer in the transcript, or whose sentences all lack audio (« aucune phrase de cet extrait n'a d'audio sur cet ordinateur »). The audio itself never goes through the API: `steno serve` answers `null` |
| `regenerate_report` | `id` | `null` (a summary waiting for the agent's quota starts at once instead of being queued twice) |
| `get_meeting_context` | `id` | `MeetingContext` `{meeting_id, resumable_until, text, template, files: ContextFile[], report_at, inherited_template, inherited_source, series?, series_title?, series_project_id?}` (without the documents' text; `resumable_until`: UTC time until which `resume_stopped_meeting` accepts this meeting, else `null`; `report_at`: UTC time when writing starts if it is still waiting; without a format of its own, `inherited_template` is the project's format (`inherited_source = "project"`), else the last meeting with the same title's (`"title"`); `series`: calendar series of the recurring event the meeting comes from, its title, and the project the series is linked to; `quota`: `QuotaWait {kind: "report" \| "correlate", agent, until}` when the summary or the correlation waits for the agent's quota, `until` being the next try in UTC, `report_at` is then `null`; `in_progress: ("report" \| "correlate")[]`: the summary and the correlation being written or queued to start now, not those waiting for `report_at` or `quota`; `report` also while a summary asked for waits for the diarization (the report tab shows them in progress whatever tab was open when they were asked); `failure`: `JobFailure {kind: "report" \| "correlate", error}` when the meeting's last summary or correlation failed, `error` in the user's language (500 characters at most), `null` once a newer one is queued). A `steno://meetings` follows the end of every summary and correlation, whatever the outcome |
| `set_meeting_context` | `id, text, template?` | `MeetingContext` (`template`: a format's id, `null` = the settings' default format) |
| `add_context_file` | `id, name, data` (content in base64, 20 MB max) | `ContextFile` `{id, meeting_id, name, kind, size, chars, truncated, added_at}`: text extracted when added (PDF — an encrypted one is refused: its size once decompressed cannot be checked —, xlsx/ods (read cell by cell) — legacy binary `.xls` is refused: save it as `.xlsx` —, csv, docx/odt/rtf/html read in Rust — `textutil` first on macOS —, doc through `antiword` or `catdoc` on Linux, md/txt/json…), 60,000 characters kept. Text files and HTML are read as UTF-8 (a byte order mark dropped), UTF-16 with a byte order mark, or Windows-1252 when they are not UTF-8; an HTML file's `charset` declared in its first kilobyte (UTF-8, Windows-1252, ISO-8859-1) is honoured. Bounded memory: a document that would decompress to more than 200 MB (zip archive, or all the streams of a PDF) is refused, and text beyond 16 MB before tidying is cut (`truncated`) |
| `delete_context_file` | `fileId` | `null` (like any context change: pushes a pending summary back by at least 30 s) |
| `retry_with_agent` | `id, agent` | `null`: « Utiliser Codex pour ce compte rendu ? », confirmed by the user: the summary (or else the correlation) waiting for the agent's quota runs now with `agent` (payload `agent`), this once; refused for a confidential meeting or project, an agent that is not installed, `custom`, or the one out of quota |
| `report_now` | `id` | `null`: "Write now": a summary waiting for the context delay starts at once, and one is queued when none is (as by `regenerate_report`, following the diarization if it is not over; nothing while one is being written); "Try again now": a summary, or else a correlation, waiting for the agent's quota starts at once |
| `take_stop_prompt` | — | `string \| null`: the id of the meeting whose window after a stop is to be shown, once (§1); `null` when there is none, or the meeting is gone or confidential by now |
| `resume_stopped_meeting` | `{ id }` | `Meeting`: listens to a stopped meeting again, only while `MeetingContext.resumable_until` is set (§1 "Resuming a stopped meeting"); main window only in the app |
| `get_update_status` | — | `UpdateStatus` `{current, latest, available, url, notes, published_at, checked_at, state, message, source_dir, can_install, prebuilt_fallback, log_path}`; `state`: `idle \| checking \| installing \| installed \| error`. `installed` (waiting for a restart) lasts until Sténo restarts: later checks, failed ones included, keep it and its message (only `latest`, `available`, `url`, `notes`, `published_at`, `checked_at` are refreshed), and the automatic install does not run again |
| `check_update` | — | `UpdateStatus` after reading the latest published version (public GitHub API, no authentication) |
| `install_update` | `prebuilt?: boolean` | `null`: starts the update in the background: from source (tag `v<version>`, fast-forward on `main` or detached tag, then `make install`, run at low priority: `nice -n 19`, plus `ionice -c 3` on Linux; a clone already on that version is refused, unless its last build of that release commit did not finish (failed or interrupted): it is then built again) if Sténo was built here, otherwise the verified prebuilt version (embedded `scripts/install.sh`; on Windows, the core downloads the NSIS installer and checks `SHA256SUMS.sig` and its hash itself, then keeps it for `restart_app` or "Quit": `state` becomes `installed` before the files are replaced). Refused during a meeting. From source is never possible on Windows. Source blocked (changes, another branch, missing tools): refused, except `prebuilt: true` when `UpdateStatus.prebuilt_fallback` (the user confirmed the replacement by the prebuilt version). Progress through `steno://update` |
| `restart_app` | — | (app only) restarts Sténo after an update; refused during a meeting. Windows: when an installer is staged, the app exits and the installer runs silently (`/S /R`), checked again first, and starts the new version |
| `upcoming` | `days?` (default 7) | `Upcoming` `{planned: Meeting[], events: UpcomingEvent[], calendar}`: planned meetings (status `planned`, `started_at` = planned time) and calendar events (macOS, or Linux sidecar: `{id, title, start, end, all_day, location, url, notes, calendar, attendees: [{name, email, status, organizer, me}], series?, meeting_id}`); `calendar`: `granted \| denied \| unknown \| unavailable` (on Linux and Windows, `unavailable` as long as the sidecar does not announce `granted`) |
| `plan_meeting` | `title, scheduledAt` (ISO 8601), `eventId?` | planned `Meeting`; from an event: invitees (except oneself and those who declined) as participants, the invitation's description as context. Starting to listen between 30 min before and 30 min after the planned time takes up this meeting, unless the user typed another title at start (compared without dates, numbers or the call app's suffix): that starts a new meeting and the planned one stays planned |
| `start_planned` | `id, inPerson?` | `Meeting`: starts listening to the planned meeting, even early |
| `get_participants` | `id` | `Participant[]` `{name, email, source}` (`calendar \| manual`) |
| `set_participants` | `id, participants` | `Participant[]`; passed to the summary (« Participants invités », "Invited participants") to name the speakers |
| `prepare_questions` | `id` | `string[]`: 3 to 5 questions from the agent to prepare the meeting |
| `prepare_apply` | `id, answers: [{question, answer}]` | `MeetingContext`: the agent writes the context from the answers (added to the existing context) |
| `steno_skill_status` | — | `SkillStatus` `{targets: [{agents, path, state: missing\|current\|outdated}], mcp: [{agent, registered, error?, stale?}], manual: [agent], cli}`: the « Sténo » skill and the `steno` MCP server in the user's agents. `registered` only when the server runs the current CLI's `steno mcp` (the same file, through a link or the `PATH`); `stale` is the command it runs instead (a former install, a deleted binary). `manual`: agents present whose CLI cannot declare it without asking questions (OpenCode), where the user adds `<cli> mcp` by hand |
| `install_steno_skill` | — | `SkillStatus`: copies `SKILL.md` to `~/.claude/skills/steno` and `~/.agents/skills/steno` (agents present) and declares `steno mcp` in Claude Code, Codex and Gemini CLI if it is missing, or removes and declares it again where it runs another command (`docs/adapters.md`, "Sténo in the user's agent"); when a CLI refuses, `mcp[].error` gives its answer (last line of its error output) or the reason (no answer after 30 s, exit code) |
| `template_from_example` | `example` | `TemplateDraft` `{name, instructions}`: format the agent infers (tier `quick`, no tool) from a pasted summary; nothing is saved |
| `list_report_templates` | — | `Template[]` `{id, name, description, instructions, builtin}`: built-in formats (`standard`, `daily`, `client`, `atelier`, `arbitrage`, `mail`, `slack`; their `name` and `description` in the interface language), then custom formats (`report.templates`) |
| `correlate` | `id` | `null` (refused while a correlation of the meeting is queued or running; one `steno://meetings`) |
| `export_meeting` | `id, format?: "markdown" \| "txt" \| "srt" \| "vtt"` | `string` (full Markdown by default, with a "Notes taken during the meeting" section before the transcript: the user's notes as typed, without those of an aside, their headings two levels down, each followed by the last two sentences said in the 30 s before it; `txt`/`srt`/`vtt`: transcript only). Fixed headings, reference status and speaker labels in the interface language, as the interface shows them (`Moi` → "Me", `Eux-2` → "Speaker 2"; a speaker's name as given); the summary stays as written. The automatic export and `steno export` follow it too |
| `save_export` | `id, format` | `string \| null` (app: « Enregistrer sous… » ("Save as…") window, then write; null if cancelled or outside the app) |
| `export_meeting_file` | `id, transcript?: boolean` (default `false`), `password?: string` | `string`: the meeting as a `.steno` file, in base64 (see "`.steno` files" below), protected by `password` when one is given ("Protected files" below). Gives the meeting its share id the first time. Refused for a confidential meeting, for a planned or live one, and for a password of fewer than 8 or more than 1,024 characters (checked first: no share id is given then) |
| `inspect_meeting_file` | `data: string` (base64, 32 MB at most, plus 77 bytes for a protected file), `password?: string` | `SharePreview`: what the file holds, of either kind (a meeting, or a project: "`.steno` files", Project files), and the local meetings (and project) it already is; nothing is written. A protected file without `password`: `PasswordRequired` (code `password_required`); with a wrong one, or a damaged file: « mot de passe incorrect ou fichier endommagé » (`Failed`). A plain file ignores `password` |
| `import_meeting_file` | `data: string` (base64, 32 MB at most, plus 77 bytes for a protected file), `password?: string, projectId?: number, confidential?: boolean, update?: boolean` | `ImportOutcome`: `created` (a new meeting), `existing` (already there, or merged into one of the user's meetings: nothing written) or `updated` (with `update`, a newer export of a meeting imported or merged before; see "`.steno` files", Merge). Refused, writing nothing, for an unknown or archived project, for a project file (« ce fichier Sténo contient un projet, pas une réunion »: `import_project_file` imports it), and for a protected file without its password or with a wrong one (as `inspect_meeting_file`) |
| `merge_meeting_file` | `data: string` (base64, 32 MB at most, plus 77 bytes for a protected file), `meetingId: string`, `password?: string` | `MergeOutcome`: the meeting file merged into the user's meeting `meetingId` instead of becoming a new meeting ("`.steno` files", Merge): the data in one transaction, then a new summary queued as `regenerate_report` queues one. Refused, writing nothing, for a project file, for a file that already is one of the user's meetings (« ce fichier est déjà cette réunion », « ce fichier est déjà une autre réunion : ouvrez-la ») or was merged into another one, for an unknown meeting, a live or planned one, one whose summary is being written, a non-confidential meeting when the file's title has an excluded word, and for a protected file without its password or with a wrong one (as `inspect_meeting_file`). One `steno://meetings` |
| `save_meeting_file` | `id, transcript?: boolean` (default `false`), `password?: string` | `string \| null` (app: "Save as…" window — default name `<meeting id>.steno`, `.steno` filter — then the file written by the core, the same as `export_meeting_file`'s, with the same refusals checked once the path is chosen, a password's length before the window opens; the path, or null if cancelled or outside the app). The binary counterpart of `save_export` |
| `open_meeting_file` | `path: string, password?: string` | `OpenedMeetingFile`: the `.steno` file at `path` read by the core, of either kind, and what it holds (as `inspect_meeting_file`, with the same `password` refusals); `data` is the file as read (still protected: the import takes the same password); nothing is written. Only a regular file named `*.steno` (any case) is read, 32 MB at most, plus 77 bytes for a protected file (see "`.steno` files", Opening a file) |
| `take_opened_files` | — | `string[]` (app: paths of the `.steno` files the OS asked Sténo to open since the last call, oldest first, taken once; `[]` outside the app) |
| `pick_recording` | — | `string \| null`: the audio or video file picked in the system's file dialog (app), `null` when cancelled; `null` outside the app (the interface asks for the path) |
| `inspect_recording` | `path: string` | `RecordingPreview`. Refused for a path that is not that of a recording Sténo imports (§9, Imported recordings); nothing is read but the file's name, size and dates, nothing is written |
| `import_recording` | `path: string, title?: string, startedAt?: string, projectId?: number, confidential?: boolean, context?: string` | `RecordingImport` (`running`): the recording is transcribed in the background by a sidecar of its own (§2, Recording import) at the project's language (else the settings' end-of-meeting language, else the interface's), the speakers told apart, then saved as a done meeting in one transaction: sentences on channel `them`, `Eux-1`, `Eux-2`… when two speakers or more were found, `context` as the meeting's context, titled `title` (the file name's when empty) and starting at `startedAt` (RFC 3339; the file's creation date when empty). Confidential when asked, when the project is, or when the title has an excluded word: confidential from the start (D-001). No summary is written: the user asks for one. Progress and the end come as `steno://recording-import`, then `steno://meetings`. The original is never copied; the temporary decoded audio is removed. A file Sténo cannot read ends `failed` with the reason (unsupported format, damaged, protected, no sound, no speech) and no meeting. Refused, starting nothing, for a path refused by `inspect_recording`, an invalid date, an unknown or archived project, a missing audio engine, while another import runs (one at a time), or while a meeting is being listened to, here or in the app next to the CLI (a second sidecar would load the speech models again and slow live transcription): import once listening has stopped. Starting to listen cancels the import running, at once (the capture never waits for its sidecar to stop): it ends `cancelled` with `cancelled_by: "listening"`, no meeting, no file left, and a system notification (« L'import de « <file> » a été annulé car l'écoute a démarré. Relancez-le après la réunion. »); an import run by `steno import` notices the app listening within 2 s (it checks for a live meeting and the app's heartbeat, as this refusal does) and stops the same way (exit code 1). On Linux and Windows, a format only `ffmpeg` reads ends `failed` with « install ffmpeg to import Opus files » when it is not installed |
| `cancel_recording_import` | `id: string` | `null`: the import `id` stops if it is still running (`cancelled`, `cancelled_by: null`): no meeting, no file left |
| `recording_import` | — | `RecordingImport \| null`: the import in progress, or the last one since the app started |
| `preview_share_selection` | `meetingIds?: string[], projectIds?: number[]` (exactly one of them) | `SelectionShare`: what sharing these meetings, or these projects, at once would do now ("`.steno` files", Archives): how many files, the items left out with their reason (a confidential, planned or live meeting, a confidential project, an unknown id) and, for projects, the meetings left out of their files. Nothing is written. Ids: [Selection ids](#selection-ids) (§9) |
| `export_selection_archive` | `meetingIds?: string[], projectIds?: number[]` (exactly one), `transcript?: boolean` (default `false`), `password?: string` | `SelectionArchive`: the archive in base64, its proposed name, and what was left out (each item checked again as its file is written). Gives each item shared its share id the first time. Refused for a password of fewer than 8 or more than 1,024 characters (checked first: nothing gets a share id then), when nothing can be shared (« aucun élément à partager »), over the archive's limits, and as `export_meeting_file` / `export_project_file` refuse a file otherwise |
| `save_selection_archive` | as `export_selection_archive` | `SavedSelectionArchive \| null` (app: "Save as…" window — default name `steno-reunions-<date>.zip` or `steno-projets-<date>.zip`, `.zip` filter — then the archive written by the core, the same as `export_selection_archive`'s, with the same refusals checked once the path is chosen, a password's length before the window opens; where it was written and what it holds, or null if cancelled or outside the app) |
| `inspect_archive` | `data: string` (base64, 32 MB at most), `password?: string` | `ArchivePreview`: each `.steno` file of the archive and what it holds, as `inspect_meeting_file` says it (the local meetings and project it already is), or why it cannot be read; nothing is written. An archive holding a protected file, without `password`: `PasswordRequired` (code `password_required`); a password that does not open its first protected file: « mot de passe incorrect ou fichier endommagé » (`Failed`) |
| `import_archive` | `data: string` (base64, 32 MB at most), `password?: string, projectId?: number, confidential?: boolean, update?: boolean` | `ArchiveImportOutcome`: each file imported in its own transaction ("`.steno` files", Archives): a meeting file as by `import_meeting_file`, into `projectId` (none: no project); a project file as by `import_project_file`, into the project already imported from a file of the same project when it is not archived, otherwise into a new one; `confidential` and `update` as there. A file that cannot be read, or whose import fails, is listed with its reason and nothing of it is written; the others are imported. Never merged. One `steno://meetings` at the end, when something was written. Refused, writing nothing, for an unknown or archived `projectId`, and as `inspect_archive` refuses the archive |
| `print_window` | — | `null` (app: prints the window, hence PDF; outside the app: `window.print()` in the interface) |
| `open_main` | `route?: string` | `null` (app: shows the main window with the Dock icon and opens `route` in it; called by the menu bar panel; outside the app the UI navigates by itself) |
| `search` | `query, projectId?: number` | `SearchHit[]`: at most 100 sentences (`segment`), then at most 100 notes (`note`, none typed during an aside; `ts`: when it was started), then at most 100 summary hits (`report`), then at most 100 extracts found by their title or comment (`extract`, the user's own search only: never in what the agent or the MCP server reads), each kind by relevance, not by date. With `projectId`: that project's meetings only. The search screen says when a kind reached 100 and shows the date range of the earliest and latest meeting found |
| `list_actions` | `filter: { status?, owner?, from?, to?, projectId?: number }` | `Action[]` |
| `set_action_status` | `id: number, status` | `null` |
| `list_decisions` | `since?: string, projectId?: number` | `Decision[]` |
| `get_settings` | — | `Settings` |
| `save_settings` | `settings: Settings` | `Settings` |
| `export_settings` | — | `string` (TOML) |
| `import_settings` | `toml: string` | `Settings` |
| `detect_agents` | — | `AgentInfo[]` |
| `list_audio_devices` | — | `{ inputs: AudioDevice[]; outputs: AudioDevice[] }` (last list received from the sidecar; empty without a sidecar) |
| `list_models` | `provider: string` | `ModelInfo[]` (models the CLI offers; free input stays possible); `note` is in the settings' language |
| `test_agent` | `provider: string`, `model?: string`, `effort?: string` | `{ ok: boolean, message: string, duration_ms: number }` |
| `list_connectors` | — | `Connector[]` |
| `refresh_connectors` | — | `Connector[]` |
| `update_connector` | `id: number, useLive: boolean, useCorrelation: boolean` | `Connector` (unknown id: "connector not found") |
| `list_repos` | — | `Repo[]` |
| `add_repo` | `path, label?` | `Repo`. `path` must be a folder; it is stored canonicalized. A folder already listed answers its existing entry (same `id`), unchanged: its label stays unless a non-blank `label` is passed, which renames it. A new entry without `label` is named after its folder. |
| `update_repo` | `repo: Repo` | `Repo` (unknown id: "repository not found"; refused when `path` is another listed repository's folder) |
| `remove_repo` | `id: number` | `null`. Also removes the id from every project's `repo_ids`, in the same transaction: a project that kept only this repository then reads none (`[]`, not `null`). Ids are never given again (`AUTOINCREMENT`). |
| `pick_folder` | — | `string \| null` |
| `check_wake_word` | `word, strict: boolean` | `WakeCheck` |
| `generate_variants` | `word` | `VariantCheck` |
| `check_variants` | `word, variants: string[]` | `VariantCheck` |
| `wake_detect` | `text` | `WakeDetect` |
| `wake_test_record` | `seconds?: number` (1–30, default 5) | `{ text: string }` |
| `doctor` | — | `DoctorItem[]` |
| `delete_all_data` | — | `null` (deletes the meetings, projects, repositories, connectors, `backups/`, `runs/`, temporary audio, empties `logs/`, then `VACUUM` + `wal_checkpoint(TRUNCATE)`; settings kept; refused, before anything is deleted, while a meeting is being listened to: "stop listening before deleting everything"; error if another process keeps the WAL from being emptied) |
| `set_unsaved_changes` | `on: boolean` | `null` (app, main window: its page has changes not saved yet, Settings; while it does, the window is not destroyed when left hidden; outside the app: nothing) |
| `log_ui_error` | `message` | `null` (written to logs/steno.log) |
| `get_permissions` | — | `{ microphone, system_audio, accessibility, calendar: "granted" \| "denied" \| "unknown", available: boolean, platform, sound_server, session, global_shortcuts, app_command }` (asks the sidecar for the state again; `available` = sidecar started; system fields, optional: `platform` `macos \| linux \| windows \| other`, `sound_server` (« pipewire … », « pulseaudio 16.1 »…), `session` `x11 \| wayland`, `global_shortcuts` (registered global shortcuts), `app_command` (the app's command for desktop shortcuts, runtime key `app_shortcuts`)) |
| `request_permission` | `kind: "microphone" \| "system_audio" \| "accessibility" \| "calendar"` | `null` (macOS prompt shown by the sidecar; no effect if already answered) |
| `open_permission_settings` | `kind` | `null` (opens the permission's System Settings page; fixed addresses. Linux: sound settings — `gnome-control-center sound`, otherwise `pavucontrol` — for `microphone` and `system_audio`, an error for the others. Windows: `ms-settings:privacy-microphone` for `microphone`, `ms-settings:sound` for `system_audio`, an error for the others) |
| `complete_onboarding` | — | `null` (assistant finished or skipped: it no longer opens again) |
| `pause_meeting` | — | `null` (listening paused: the meeting goes on, nothing is transcribed; `LiveState.state = "paused"`) |
| `resume_meeting` | — | `null` (listening resumed) |
| `set_mic_muted` | `on: boolean` | `null` (microphone muted in Sténo: nothing you say is transcribed; restored at the end of the meeting; `LiveState.mic_muted`) |
| `list_projects` | `includeArchived?: boolean` | `ProjectSummary[]` (archived ones last, only with `includeArchived`; otherwise the most recently used first: by `last_meeting_at`, a planned meeting does not count) |
| `get_project` | `id: number` | `ProjectDetail` |
| `create_project` | `name` | `ProjectDetail` (name trimmed, 120 characters at most, refused when empty) |
| `update_project` | `id: number, name, context?: string, template?: string \| null, language?: string \| null` | `ProjectDetail`: name, base context (free text, 60,000 characters kept; left out: unchanged), report format of the project's meetings (`null` = the settings' default) and their spoken language (one of the retranscription languages, `null` = the settings'; an unknown code is refused). The language is read when it is used: sent to the sidecar when listening starts (`start.language`, instead of the settings' language), used by the end-of-meeting retranscription (unless it is `off` in the settings) and for the summary, regenerated ones included (another language than French or English: same structure, headings translated, each followed on its line by its English heading in an HTML comment, `## Offene Fragen <!-- Open questions -->`, the marker Sténo reads the summary back by: open questions carried to the next meeting, project brief, decisions and actions without a JSON block, export, report layout). The project's format applies to a meeting without a format of its own, before the last meeting with the same title's. A report of one of its meetings still waiting for the context delay is pushed back (≥ 30 s), as after any context change |
| `set_project_settings` | `id: number, settings: { repoIds: number[] \| null, connectors: string[] \| null, correlation: "off" \| "on_demand" \| "auto" \| null, confidential: boolean, retentionDays: number \| null, agent?: { search, summary, quick: { agent, model, effort } } \| null }` | `ProjectDetail`. `agent`: agent, model and reasoning effort per use for the project's meetings (all their runs: live requests, summary, correlation, recaps); a use whose agent is set takes the project's model and effort, a blank field keeps the settings'; unknown agents, invalid models and invalid efforts are refused, all blank = no project agent. Every field but `agent` is required (`null` when it sets nothing), and an unknown field is refused, in `agent` too. The connectors of the project's search agent apply, still only those whose write tools it can block. Settings that **narrow** the global ones for the project's meetings, never widen them: the readable repositories and connectors of their agent runs (live requests, correlation) are those checked in Settings **and** kept by the project (unknown ids and names are dropped, the names being those of the search agent these settings lead to, kept as they are while its connectors were never listed; `null` = all of them); the correlation mode replaces the meeting's (Settings → Correlation « off » still wins); a confidential project makes all its meetings confidential (at once, with its pending work cancelled), a meeting created in it or joining it too, and a meeting of a confidential project cannot be made non-confidential (unticking the project leaves its meetings confidential); transcript retention in days, refused when longer than `privacy.transcript_retention_days` |
| `set_project_archived` | `id: number, on: boolean` | `null`: an archived project leaves the pickers and the default list; its meetings keep it, no new meeting can join it |
| `delete_project` | `id: number, deleteMeetings?: boolean` | `null`: the project and its documents are deleted; its meetings are detached, or deleted with `deleteMeetings` (refused while one of them is live); its jobs and questions, queued or running, are cancelled |
| `preview_delete_projects` | `ids: number[], deleteMeetings?: boolean` | `BulkOutcome<number>`: what `delete_projects` would delete and leave out now, with `meetings`; nothing is deleted |
| `delete_projects` | `ids: number[], deleteMeetings?: boolean` | `BulkOutcome<number>`: each project deleted as by `delete_project`, its meetings detached, or deleted with `deleteMeetings`; with `deleteMeetings`, a project with a meeting being listened to is left out (`live`); an unknown id is left out (`not_found`), and so is a project whose deletion fails (`failed`), the others still being deleted. `meetings`: meetings of the deleted projects. One `steno://meetings` at the end, when something was deleted. `ids`: [Bulk deletion ids](#bulk-deletion-ids) (§9) |
| `add_project_file` | `id: number, name, data` (base64, 20 MB max) | `ProjectFile`: document of the base context, text extracted as for `add_context_file`. With each report of the project's meetings, the meeting's own documents come first within the 150,000 characters of documents; the project's get what is left, up to `doc_limit` (100,000) |
| `delete_project_file` | `fileId` | `null` |
| `list_project_reports` | `id: number` | `ProjectReport[]`: current report of each of the project's meetings (confidential ones excluded), newest meeting first |
| `set_meeting_project` | `meetingId, projectId?: number \| null` | `null`: attaches the meeting to a project (`null` detaches it), live or finished; a report not written yet uses the new project's context and format. Refused towards an archived project. With a project, the report request carries « Contexte du projet » (text and documents, data blocks) before the meeting's context, which wins when they disagree, and what earlier, non-confidential meetings of the project left open: their open actions (30 at most, with their id) and the open questions of the latest earlier report. The summary then gets « ## Depuis la dernière fois » (« Since last time » in English), and an action of the meeting that restates one of those open actions carries `"continues": <id>` in the final JSON block: it is not created again, the earlier action stays open and takes the new due date if one is given, which a new version of the earlier meeting's summary keeps (`actions.due_restated`, migration `020`) |
| `suggest_projects` | — | `ProjectSuggestion[]` `{key, name, project_id, meetings: [{id, title, started_at}]}`: finished meetings without a project whose titles were given (user, calendar, call window; not inferred) and match once dates and numbers are left out (normalized title `key`), 2 meetings at least, largest series first (20 at most). `name`: the most frequent spelling of the title without dates nor call app suffix; `project_id`: a non-archived project with the same name, which the meetings would join. Nothing is attached: the user reviews the meetings first. Dismissed series are left out |
| `set_meetings_project` | `meetingIds: string[], projectId?: number \| null` | `number`: meetings whose project changed (same rules as `set_meeting_project`) |
| `export_project` | `id: number` | `string`: project template as TOML (`steno_format = 1` first, then `name`, `context`, `template`, `language`, `correlation`, `confidential`, `retention_days`, `[agent.search\|summary\|quick]`; the agent is named when the project sets one, or next to a model or an effort). Repositories, connectors, documents, meetings and dates are never in it |
| `agent_capabilities` | — | `AgentCapabilities`: what the agents of the settings can do. The interface greys out the agent features from `agent_features` (never from its own reading of the settings) |
| `local_model_status` | — | `LocalModelStatus`: the catalogue of local models, the one chosen, which ones this machine can run, the download in progress |
| `download_local_model` | `id: string` | `LocalModelStatus`: starts downloading a model of the catalogue (nothing if it is there; refused while another one downloads). Progress by `steno://local-model`; the SHA-256 is checked before the file is kept |
| `delete_local_model` | `id: string` | `LocalModelStatus`: deletes the model's file, or stops its download |
| `merge_projects` | `from: number, into: number` | `ProjectDetail` (`into`): the meetings of `from` move to `into` with their actions and decisions (confidential if `into` is), its documents and history questions follow, its base context is added after `into`'s, then `from` is deleted. `into` keeps its name and settings. Refused into itself, into an archived project, from a confidential project into one that is not, or when the base context would exceed 60,000 characters or the documents 100,000 (`doc_limit`). One transaction: a refused or failed merge changes nothing. The status of `into` is forgotten |
| `export_project_markdown` | `id: number` | `string`: the whole project as one Markdown document, for the user (a local export, nothing sent anywhere; confidential meetings are left out, as from the automatic export: their summaries, actions and decisions, and a decision they replaced still stands): base context, status, pending actions with their checks, done actions, standing then replaced decisions, and every summary oldest first (headings moved down under `### <title> — <date>`) |
| `import_project` | `toml` | `ProjectDetail`: a new project from a template. As for team settings, an import never widens the user's choices: `correlation = "auto"` becomes `on_demand`; the `agent` of a use is never imported, and its `model` and `effort` are only kept when the template names the agent and it is the user's own for that use; a retention longer than the settings' is shortened to theirs, and left out when the settings keep everything; unknown formats and languages, invalid models and efforts are dropped; invalid TOML or a missing name is refused, and nothing is created. Size, format version, name and context: [Project template import](#project-template-import) (§9) |
| `preview_project_file` | `id: number` | `ProjectFilePreview`: what the project's `.steno` file would hold now: how many meetings, and those left out (confidential, or being listened to; planned meetings are neither in the file nor listed). Nothing is written. Refused for an unknown or confidential project. The share window names the meetings left out before anything is written |
| `export_project_file` | `id: number, transcript?: boolean` (default `false`), `password?: string` | `ProjectFileExport`: the project as a `.steno` file, in base64 ("`.steno` files", Project files), protected by `password` when one is given, and the meetings left out of it. Gives the project and each meeting in the file its share id the first time. Refused for an unknown or confidential project (also when it becomes so while the file is written), when one of its meetings becomes confidential while the file is written, for more than 2,000 meetings or a file over the size limits, and for a password of fewer than 8 or more than 1,024 characters (checked first: nothing gets a share id then) |
| `save_project_file` | `id: number, transcript?: boolean` (default `false`), `password?: string` | `string \| null` (app: "Save as…" window — default name `<project name in lowercase ASCII words joined by ->.steno`, `projet-<id>.steno` without a letter or a digit, `.steno` filter — then the file written by the core, the same as `export_project_file`'s, with the same refusals checked once the path is chosen, a password's length before the window opens; the path, or null if cancelled or outside the app) |
| `import_project_file` | `data: string` (base64, 32 MB at most, plus 77 bytes for a protected file), `password?: string, projectId?: number, confidential?: boolean, update?: boolean` | `ProjectImportOutcome`: a project file imported in one transaction, into `projectId` (an existing project, which keeps its settings), or without it into a new project made of the file's template, narrowed as `import_project` does (`project_created`); each meeting `created`, `existing` (already there, the user's own or imported before: neither duplicated nor moved) or `updated` (with `update`, a newer export of a meeting imported before). `confidential`: the new project and the new meetings. Refused, writing nothing, for an unknown or archived project, for a meeting file (« ce fichier Sténo contient une réunion, pas un projet »), and for a protected file without its password or with a wrong one (as `inspect_meeting_file`) |
| `check_project_actions` | `id: number` | `null`: queues a `check_actions` job (see `jobs.type`); refused with the reason when it cannot run |
| `dismiss_action_check` | `id: number` (action) | `null`: clears the agent's check of the action; the action is unchanged |
| `refresh_project_status` | `id: number` | `null`: queues a `project_status` job; refused with the reason when it cannot run or one is pending |
| `apply_context_proposal` | `id: number, proposal?: string` | `ProjectDetail`: the base context replaced by the agent's proposal, which is then cleared; refused when it is no longer `proposal` (the one the user read) |
| `dismiss_context_proposal` | `id: number` | `null`: clears the proposal; the base context is unchanged |
| `restore_decision` | `id: number` | `null`: a decision marked as replaced stands again |
| `link_calendar_series` | `meetingId: string, link: boolean` | `number`: links the calendar series of the meeting's recurring event to the meeting's project (refused without a series or a project, or into an archived project), and brings the series' meetings without a project into it (count returned); `link: false` unlinks it. Later occurrences join the project when they are planned from the calendar or linked to a meeting when listening starts; one that joins a confidential project becomes confidential |
| `unlink_calendar_series` | `series: string` | `null`: the series no longer brings meetings into its project (those already in it stay) |
| `project_brief` | `id: number, meetingId?: string` | `ProjectBrief`: before a meeting of the project (`meetingId`: the planned meeting being prepared; none: the next one), no AI call. The last meeting that took place before it (not planned, not live, not confidential), its standing decisions and its summary's open questions, and the project's open actions (not from confidential meetings, up to 30) with their checks |
| `suggest_project` | `title?: string, meetingId?: string` | `number \| null`: likely project of a meeting about to start (`title`: the call's or the one typed) or just started without a project (`meetingId`). First the latest meeting (planned ones included) with the same normalized title in a non-archived project; for a started meeting, then the habit (2 meetings or more of one project on the same weekday, within 30 minutes, from the same call app). Nothing is attached: the UI preselects it before starting, or offers it while listening. `null` for a meeting that already has a project |
| `dismiss_project_suggestion` | `key` | `null`: that series is no longer suggested (runtime key `project_suggestions_dismissed`) |
| `delete_segment` | `id: number` | `null` (sentence never said, removed; event `steno://segment_deleted`) |

### Kept meeting audio

D-004 in `docs/decisions.md`. Opt-in, off by default: per meeting (`set_keep_audio`) and as the
default for new meetings (`privacy.keep_meeting_audio`, §4). `LiveState.keep_audio` says it is on
for the meeting being listened to.

- **What is kept**: when the meeting ends (a stop, a quit, a shutdown or the recovery of a crash
  alike), the core mixes its two recordings (`me.wav` and `them.wav`, §2) into one 16 kHz mono
  track, **cuts** every aside sentence (`segments.private`) with 0.3 s on each side (removed, not
  muted: `MeetingAudio.cuts`), and encodes it into the data folder's `audio/<meeting id>.<ext>`
  (mode 600): AAC in `.m4a` (`audio/mp4`, about 25 kbit/s) on macOS with the system's
  `/usr/bin/afconvert`, Opus in `.ogg` (`audio/ogg`, 24 kbit/s) on Linux with the first of
  `gst-launch-1.0` (GStreamer), `ffmpeg` and `opusenc` found (the `.deb` recommends
  `gstreamer1.0-tools`), and the mixed track itself, 16 kHz mono PCM in `.wav` (`audio/wav`, about
  115 MB an hour), on Windows, which has no encoder to call. Sentences a merge added from a received `.steno` file (`segments.merged_from`)
  were never recorded here: `MeetingAudio.no_audio` lists them, and the interface never plays the
  audio at their time (it would be someone else's speech) but marks them « Pas d'audio pour ce
  passage ». Without an encoder, `state` is `failed` with the reason. The recording
  is kept until the audio is encoded, and while the meeting may still be resumed (then encoded
  again over the whole meeting); after that the usual audio retention applies. A meeting resumed
  after its recording was deleted keeps the audio kept before; when keeping is turned on only after
  such a resume, the silence before it (`recorded-from`) is cut. Either way, the sentences outside
  the kept audio are listed in `MeetingAudio.no_audio`, never played.
- **Never** for a confidential meeting or project: `set_keep_audio(id, true)` is refused, a new
  confidential meeting does not take the default, and a meeting that becomes confidential (by
  itself, its title, its project) loses its row and its file at once. An encoding that ends after
  that keeps nothing.
- **Deleted** with the meeting (`delete_meeting`, `delete_meetings`, `delete_project` with its
  meetings), by « Tout supprimer » (`audio/` removed), by the transcript retention (the settings',
  then the project's: the meetings whose sentences it deletes lose their audio), and by
  `set_keep_audio(id, false)` (« Supprimer l'audio »: transcript and summary stay). The maintenance
  pass (§1) encodes what an interrupted end left to do and removes the files no meeting names.
- **Never shared**: not in a `.steno` file, an export (Markdown, Word, text, automatic export), the
  MCP server, a backup (the file is outside the database) or the API's data (`get_meeting_audio`
  gives its state, size, length and cuts, never the audio). Only the interface plays it: the main
  window of the desktop app reads `stenoaudio://localhost/<meeting id>` (a URI scheme the app
  serves only to that window, with `Range` support; CSP `media-src`), and `steno serve` serves
  `GET /api/audio/<meeting id>` with its token (§7).
- **Playback**: a sentence at `t` (seconds, `Segment.t0`) plays from `t` minus the cut time before
  it. A `.steno` file merged into the meeting (#562) never brings audio: its sentences are on the
  meeting's clock and play the meeting's own audio.

- **Audio of an extract** (#947, `save_extract_audio`): only when the user asks, written where they
  choose, never by itself, never in the extract's `.steno` file, an export, the MCP server or the
  API's data. It covers the extract's time range, from its first sentence's `t0` to its last
  sentence's `t1` with 0.25 s on each side, mapped onto the kept file like playback (minus the cut
  time before each end): asides are already cut from the kept audio, so they are never in it. The
  time of every sentence listed in `no_audio` inside that range (merged from a received file, or
  outside the kept audio) is **cut out**, so the file never plays the wrong speech for a sentence;
  those sentences do not count for the range, and an extract made only of them is refused. Only
  the range is written, in the kept audio's format: on macOS `/usr/bin/avconvert` copies one piece
  without encoding it again (several pieces: each cut by `avconvert`, decoded by
  `/usr/bin/afconvert`, joined and encoded again as AAC); on Linux the first of `ffmpeg`,
  `gst-launch-1.0` and `opusdec` decodes the range (stopped after it), and the kept audio's encoder
  writes it as Opus; on Windows the range is copied from the kept WAV file, no tool needed. The pieces go to a private folder in the system's temporary folder, removed at
  once. Refused for a confidential meeting even if one had kept audio (it never does, D-004).

### `.steno` files

A meeting, or a whole project (Project files below), shared with another Sténo user (`crates/steno-core/src/share/`). Sténo writes and reads
the file; the user passes it on as they like, nothing is sent anywhere. Version 1 is a zip archive
(deflate) holding:

- `manifest.json`: `{ "format": "steno", "version": 1, "kind": "meeting" | "project", "exported_at": "<RFC 3339 UTC>",
  "app_version": "<version>", "sender": "<profile.name> | null", "transcript": bool, "meetings": ["<share_id>"] }`;
- `project.json`, in a `project` file only: `{ share_id (UUID), template: { name, context, template, language,
  correlation, confidential, retention_days, agent } }` (Project files below);
- `meetings/<share_id>.json`, one per listed meeting (one in a `meeting` file): `{ share_id (UUID), title,
  started_at, ended_at, call_app, summary: { markdown, provider, model } | null, refs: [{ kind, ref, title,
  url, verified: bool, note }], decisions: [{ text }], actions: [{ owner, text, due, status: "open" | "done",
  check: { status, evidence, url, checked_at } | null }], speakers: [{ label, display_name }],
  participants: [{ name }], segments: [{ ts, t0, t1, speaker, text }], notes: [{ ts, at_s, kind: "text" | "mark",
  text }] }`. `segments` and `notes` only when `transcript` is true (`notes`: the sender's notepad, its
  outline as typed, without the notes of an aside; `at_s` on the timeline of `t0`, may be `null`). `refs` are the summary's links to code and tools (`report_refs`, `ReportRef`
  without its `id`; `kind`, `ref`, `title`, `note` may be `null`); `check` is the agent's last check of
  the action (`ActionCheck`, `evidence` may be `null`).

Unknown fields are ignored (a later version 1 may add some); a higher `version` is refused with « this
file was made by a newer version of Sténo ». `refs`, `check` and `notes` were added within version 1: a
file without them has no references, no checks and no notes.

**Export** (`export_meeting_file`, `steno export <id> --format steno [--password-file <file>]`,
protected by a password when one is given: "Protected files" below): refused for a confidential
meeting (a meeting of a confidential project is), also when it becomes confidential while the file is
written, and for a `planned` or `live` one. The transcript has no private sentence and no echo. The
user's own voice (speaker `Moi`, or channel `me` outside an in-person meeting) and the actions they own
(`Moi` or `Me`, whatever the case) take `profile.name`, or « Expéditeur » / "Sender" without one.
Renamed speakers take their name; the others keep their label (`Eux-3`), which the recipient's Sténo
shows in its own language. `speakers` is therefore written empty; read from a file, its entries rename those labels. Only standing decisions are written (a
decision replaced in a confidential meeting still stands). The summary's references are written only
when their link is an https link that passes the link check (`inbound::url`, 500 bytes): a reference
without one is left out entirely, since it may name something only the sender can reach. An action's
check is written when its `checked_at` is a readable time not more than 24 hours ahead of the clock
(a stored status other than `done`, `in_progress`, `not_started`, `unknown` is written as
`unknown`); its link only when it is such an https link (`null` otherwise). Their texts are written on one line and cut to the reading
limits below (`…` at the end); at most 500 references. Never the audio, questions, drafts,
meeting context, documents, notes typed during an aside or participants' emails; the other notes only
with the transcript. The meeting keeps its `share_id`
(`meeting_shares`) from one export to the next; an imported meeting keeps the one of its file. The
file is read back as the recipient will read it before it is returned.

**Reading** (untrusted input): 32 MB at most (checked on the base64 before decoding), 2,100 zip entries
at most, 128 MB decompressed at most over the entries read (1 MB for `manifest.json`), each entry read
with a bound whatever size it declares; only the manifest, `project.json` (a `project` file) and the meetings it lists are read. Not a zip,
no manifest or another `format`: « this file is not a Sténo file »; a `kind` other than `meeting` and `project`: « this kind of Sténo
file is not supported yet ». Every listed meeting must be there, listed once (« meeting … listed twice »); share ids are UUIDs, times RFC 3339.
`exported_at` may not be more than 24 hours after the reader's clock (a date in the future would look
newer than every later export and block their updates); `ended_at` may not be before `started_at`
(instants compared); a sentence's `t0` and `t1` are `null` or finite and not negative, `t1` not before
`t0`. The exporter leaves out such values of the sender's own data rather than writing a file the
recipient would refuse.
A reference's `url`, and a check's `url` when it is not `null`, must be an https link of at most 500
bytes with a host and no user name or password (« invalid link in refs / check »); a check's `status`
must be one of the four above (« unknown status in check ») and its `checked_at` an RFC 3339 time not
more than 24 hours after the reader's clock, as `exported_at`. Such a file is refused, not cleaned.
Limits: 200,000 segments, 5,000 decisions or actions, 5,000 notes (a note 20,000 characters, multi-line;
`at_s` absent or finite and not negative, `ts` RFC 3339; an unknown `kind` is `text`, an empty `text`
note is left out), 1,000 speakers or participants, 500 references;
title 500 characters, a name, owner, due date, provider, model or call app 200, a segment 20,000, a
decision or an action 5,000, the summary 2 MB; a reference's `kind` or `ref` 200, its `title` 300, its
`note` 600, a check's `evidence` 600. Single-line fields (title, names, speaker, owner, due date,
provider, model, call app, decisions, actions, the references' and checks' texts) lose their control
characters and line breaks. Multi-line texts (summary, sentences) have their line breaks written `\n`
and keep no control character other than `\n` and `\t`. An unknown action status is `open`; empty decisions, actions and participants are left
out. These checks come from `crates/steno-core/src/inbound/` (§9).

**Protected files** (`crates/steno-core/src/share/crypt.rs`). A file may be protected by a password
chosen by the sender: same `.steno` extension, the plain file above (the whole zip) encrypted.
Format, version 1 (integers little-endian):

| Bytes | Field |
|---|---|
| 0–7 | magic `STENOENC` |
| 8 | container version, `1` |
| 9–12 | Argon2id memory in KiB (`u32`) |
| 13–16 | Argon2id iterations (`u32`) |
| 17–20 | Argon2id parallelism (`u32`) |
| 21–36 | salt, 16 random bytes |
| 37–60 | XChaCha20 nonce, 24 random bytes |
| 61– | XChaCha20-Poly1305 of the plain file, ending with its 16-byte tag |

The key is Argon2id (version 0x13) of the password's UTF-8 bytes and the salt, 32 bytes. The
associated data of the encryption is the whole header (bytes 0–60): a header changed in any way
(costs included) makes the file unreadable, like a changed ciphertext or tag. Written with 64 MiB,
3 iterations and 1 lane, a new random salt and nonce each time (the OS's random generator); 77
bytes are added to the plain file. A password has 8 to 1,024 characters (Unicode scalar values),
any character, and is used **as typed**: neither trimmed nor normalized (a password typed with a
decomposed accent is another password). The derived key and the password buffers Sténo owns are
wiped from memory once used (`zeroize`); the password is never stored nor logged.
Reading, in this order, nothing derived before the last step: a file starting with the magic is a
protected file (detection by magic bytes; any other file is read as a plain one, as before, and a
password given with it is not used); over 32 MB + 77 bytes: « Sténo file too large »; a container
version above 1: « this file was made by a newer version of Sténo: update Sténo » (its header may
differ), version 0: « this file is not a Sténo file »; shorter than the header and the tag: « invalid
Sténo file: truncated encrypted file »; costs outside 19–256 MiB of memory, 2–10 iterations or 1–4
lanes (each checked on its own): « invalid Sténo file: encryption parameters out of bounds » (a
crafted header can neither make the reader allocate nor compute for long); no password:
`PasswordRequired` (code `password_required`, « this Sténo file is protected by a password »); a
password outside 8–1,024 characters: refused with its bound; then the key is derived and the file
decrypted: a wrong password and a damaged file get the same « wrong password or damaged file »
(AEAD cannot tell them apart). The decrypted file is then read as any plain file (above); a
decrypted file that is itself protected is « not a Sténo file ». Nothing is written in any of these
cases. The password protects the file's content in transit only: an imported meeting is stored like
any other (`SECURITY.md`).

**The sender is informative only.** `sender` is free text that anyone can write: it authenticates
nothing, and nothing in an import or an update depends on it. `inspect_meeting_file` shows it next to
`existing.from`, the sender of the file the meeting was imported from, so that the user sees both
("sent by X, earlier import: Y") before deciding; a newer export only replaces an imported meeting when
the user explicitly asks for it (`update: true`) after that preview.

**Import** (`import_meeting_file`, `steno import [--password-file <file>]`), in one transaction, no
AI call and no job (except the summary of a merged meeting updated, below); a protected file is decrypted first (`steno import` decrypts it once, then
previews and imports the plain file). A
`share_id` already known (the user's own meeting, or imported before) writes nothing (`existing`),
unless the file is a newer export (`exported_at`) of an imported meeting and `update` is asked
(`updated`): its transcript (when the file has one), speakers' names, participants, summary (a new
version), the summary's references, decisions and actions are replaced; an action the meeting had done
stays done (same text), and an action keeps the check the meeting had for it (same text) when that
check is more recent than the file's (`checked_at`, instants compared) or the file has none; otherwise
it takes the file's. Its title, project and confidentiality stay the recipient's. Otherwise a new
meeting (`created`): id `YYYY-MM-DD-HHMM-<slug>` from the local time of `started_at`, status `done`,
`title_source = "user"`, times in the local zone, sentences on channel `them` (none private, none an
echo), the file's notes with `source = "shared"` (an update replaces those, never the recipient's own
notes; a merge does not bring notes), participants as `manual` without email, the summary as a version not correlated and its
references (`report_refs`), actions with their status and their check (`checked_at` in the local
zone). It is confidential when asked, when its project is, or when its title has an excluded word
(Settings → Privacy); its project must exist and not be archived. `get_meeting` then returns `import`.
A file merged into one of the user's meetings (Merge, below) is that meeting: `existing` without
`update`, and with `update` a newer export has its new content merged (`updated`; nothing is
replaced). A meeting that took in a merged file is never replaced either: a newer export of its own
file has its new content merged the same way. Either way its summary is then queued again, as after a
merge.

**Merge** (`merge_meeting_file`, `steno import <file> --merge-into <meeting id>`). A meeting file may
go into one of the user's meetings instead of becoming a new one: typically the same meeting, listened
to by both. Rules (`crates/steno-core/src/share/merge.rs`), the data in one transaction:

- Target: an existing meeting that is neither `live` nor `planned` and whose summary is not being
  written (« un compte rendu est déjà en cours de rédaction »). It keeps its id, title, project and
  confidentiality: merging into a confidential meeting is allowed, and it stays confidential. A file
  whose title has an excluded word (it would be imported as confidential) only goes into a
  confidential meeting (« ce fichier serait confidentiel (mot exclu dans son titre) : fusionnez-le dans
  une réunion confidentielle »). A file that already is one of the user's meetings (their own, or
  imported) is refused, and so is a file merged into another meeting.
- Transcript (when the file has one): both transcripts together in the order of the wall clock (each
  side's `ts`). A sentence of the file is left out (`sentences_skipped_as_duplicates`) when the echo
  filter's rules find it among the meeting's sentences (private ones included, echoes not) whose spans
  by the wall clock are within 10 seconds of its own: more than 80 % similar to one of them, or, for a
  sentence of at least 20 characters (normalized, without spaces), at least 60 % of its character
  4-grams found in all of them together. The meeting's own sentence is then the one kept. The others
  are added on channel `them`, neither private nor echoes, with the names the file gives (its
  `speakers` entries rename their labels); a label of Sténo's (`Moi`, `Salle`, `Eux`, `Eux-<n>`)
  becomes a new `Eux-<n>` of the meeting (a number none of its speakers has, the same one for all
  the sentences of that label and for a newer file of the same meeting) so that the sender's speakers
  never take the recipient's names, and is added to its speakers. Their `t0` is placed on the
  meeting's recording clock: the file sentence's wall-clock time minus the offset (wall clock minus
  `t0`) of the meeting's nearest sentence said before it (its first one when none was), or minus the
  meeting's start when none of its sentences has a `t0`; `t1` keeps the file sentence's duration.
- Decisions and actions: one of the file is left out when the meeting has one with the same text once
  normalized (case, accents, punctuation), or, for a text of at least 20 characters, one that holds at
  least 60 % of its character 4-grams; the others are added (an action with its owner, due date,
  status and check), marked with the file's share id (`merged_from`). A summary written again keeps
  them and leaves out its own decisions and actions that are the same by this rule.
- Links: one of the file is left out when the meeting has the same URL; the others are added, marked
  the same way; a correlation written again keeps them and leaves out a new link with the same URL.
- The first 500 characters of a sentence, a decision or an action are compared. The file's summary,
  participants, title and times are not taken. Nothing of the meeting is removed or changed.
- The file's share id is recorded (`meeting_merges`, §1) with its sender and `exported_at`: opened
  again, the file is that meeting (`SharePreview.existing`, `merged: true`); a newer export
  (`existing.newer`) merges again, adding only what the meeting does not have yet by the same rules
  (merged before, or new in it), with the labels given the first time; nothing of the meeting is
  removed, whether it came from the user or from an earlier merge.
- Then, when sentences, decisions or actions were added, a new summary is queued exactly as
  `regenerate_report` queues one, with `report.auto_summary` only: for a confidential meeting only
  when the local AI writes it (D-001), otherwise none (`summary_queued: false`). The merge itself
  makes no AI call.

`SharePreview.merge_candidates` proposes the targets of a meeting file that is not here yet: the
user's meetings, neither planned nor live, whose span (`started_at` to `ended_at`, or `started_at`
alone) overlaps the file's (`started_at` to `ended_at`, or, without an end, to the end of its last
sentence) by more than 0 whole seconds, the longest overlap first (then the closest start), at most 5.
Project files are not merged meeting by meeting: they keep "new project" or "existing project"
(Project files below); a meeting of a project file merged before from a meeting file is that
meeting, as above.

**Sharing in the app.** A meeting's export menus (summary and transcript tabs) offer « Partager en
fichier Sténo… », unavailable with the reason for a confidential, planned or live meeting. A window
asks whether the transcript goes in (unticked by default; the summary, decisions, actions and their
links always do) and offers « Protéger par un mot de passe » (unticked by default): ticked, it shows
a password field and its confirmation (`type="password"`, `autocomplete="new-password"`), refuses
fewer than 8 characters and two different texts before calling anything, and says that the password
cannot be recovered and must reach the recipient another way than the file. The password is sent
only when the box is ticked, and the fields are emptied when the window closes. Then
`save_meeting_file` in the app, or `export_meeting_file` and a download of the decoded bytes
elsewhere (web interface, fake backend).

**Opening a file.** Every way in leads to the same flow: Meetings → « Ouvrir un fichier Sténo… »
and the ⌘K palette (a file picker filtered on `.steno` and `.zip`, an archive of them: Archives below; the interface reads the file in base64,
refuses one over 32 MB + 77 bytes before reading it, and calls `inspect_meeting_file`), or the OS
(below: `open_meeting_file`). A protected file is first refused with the code `password_required`:
a password window (« Fichier protégé par un mot de passe ») asks for it and calls the same command
again with `password`; a refusal (wrong password or damaged file) is shown in that window, where the
user may try again; « Annuler » leaves the file unopened. The password then stays with the file, in
memory only, for its import (`import_meeting_file` with `password`), until the confirmation window or
the update banner is closed. Then, from the preview: a project file (`kind: "project"`) → its own confirmation window (Project files below); `existing` and not `newer` → that meeting opens, no
window (also the meeting a file was merged into); `existing.newer` → that meeting opens with a banner naming the file's sender and
`existing.from`, whose « Mettre à jour » calls `import_meeting_file` with `update: true`, or, for a
merged file (`existing.merged`: « Une version plus récente du fichier fusionné dans cette réunion… »,
« Fusion précédente : … »), `merge_meeting_file` into that meeting, then says what was added (« Ignorer »
forgets it); otherwise a confirmation window shows the title, date, sender (with « Nom saisi par
l'expéditeur, non vérifié »), the numbers of sentences, decisions, actions and links, and whether
the transcript is in it, and offers « Nouvelle réunion » or « Fusionner avec une réunion
existante » — the merge is the default when one of the user's meetings overlaps the file
(`merge_candidates` not empty), a new meeting otherwise. A new meeting asks for the project (none by default, or an existing non-archived
one) and confidentiality (unticked by default). A merge lists the meetings at the same time
(`merge_candidates`, with how long they overlapped; the first one is named next to the choice and
preselected), then the user's recent meetings that may take a merge (`list_meetings`, neither live
nor planned), searchable by title (case and accents ignored); none is preselected without an
overlap, and « Fusionner » waits for one. It says what a merge does, and for the chosen meeting
that its title, project and confidentiality stay, or, for a confidential one, that it stays
confidential and only the local AI writes its summary. Nothing is written before « Importer » or
« Fusionner »; the core's errors are shown as they come; after the import the meeting opens, after a
merge the meeting merged into opens with a message giving the numbers of sentences added and already
there, of actions, decisions and links added, and whether a new summary is being prepared. An imported meeting shows
« Importée de <sender> le <date> (exportée le <date>) » under its title, the sender as plain text.
Files are taken one at a time: the next waits until the window of the previous one is closed.

**Opening from the OS.** The file association declares the extension `steno`: on macOS the
exported type `app.getsteno.steno.meeting` (conforms to `public.data`, MIME type
`application/x-steno`), Sténo being its owner and viewer (`bundle.fileAssociations` in
`app/src-tauri/tauri.conf.json`); on Linux the MIME type `application/x-steno`
(`packaging/linux/steno-mime.xml`, glob `*.steno`, a subclass of `application/zip`), installed in
`mime/packages/` by `make install` (`~/.local/share`, then `update-mime-database`) and by the
`.deb` (`/usr/share/mime/packages/steno.xml`), and declared by the desktop entries
(`MimeType=application/x-steno;`, `Exec=… %f`). A double-click, « Open with Sténo » or
`steno-app <file.steno>` reaches the app as a `file://` URL (macOS: `RunEvent::Opened`, at launch
too) or as an argument (Linux: to the new process, or through `tauri-plugin-single-instance` to
the one already running, which keeps the second launch's working folder for a relative path). The
app (`app/src-tauri/src/opened.rs`) keeps only the paths of existing regular files named `*.steno`
(16 at most per call, no repeats; options, other files, folders, devices and URLs of any other
scheme than `file` are ignored), shows the main window and emits `steno://opened-files` (payload
`null`) to it; the paths wait until the interface takes them with `take_opened_files`, which it
calls when its main screen starts (files received at launch, before the page was ready) and on
each `steno://opened-files`. It then opens each one with `open_meeting_file`: the core reads the
path again, untrusted (regular `*.steno` file, refused over 32 MB without reading more than one
byte past it, a folder, a device or a pipe refused before it is opened), checks the content like
any `.steno` file, and returns it in base64 with its preview, so that the import uses exactly what
was previewed. `save_meeting_file`, `open_meeting_file` and `take_opened_files` answer the main
window only.

**Extract files** (#947; `export_extract_file`, `save_extract_file`). An extract travels as a plain
`meeting` file (any Sténo that reads meeting files opens it, as a short meeting): `transcript: true`,
one meeting with the extract's own `share_id` (never its meeting's, so a recipient who has the whole
meeting gets a meeting of its own), titled « <meeting title> — <extract title> » (no title: « …
— extrait 10:42–10:44 », in the interface language; cut to the title limit), the meeting's
`started_at`, `ended_at` and `call_app`, and only the extract's sentences, written as the transcript
of a meeting file is (no private sentence nor echo; the user's own voice takes `profile.name` or
« Expéditeur » / "Sender"; renamed speakers their name). Never the summary, references, decisions,
actions, participants, notes or audio. Same refusals and password rules as a meeting file
(confidential, planned or live meeting); the file is read back as the recipient will read it before
it is returned.

**Project files** (`kind: "project"`). A whole project in one file: its template and its meetings.
Same container, same version, same optional password and the same reading rules as a meeting file;
a Sténo that does not know this kind refuses it with « this kind of Sténo file is not supported
yet ».

- Content: `project.json` holds the project's `share_id` (a random UUID kept from one export to the
  next, `project_shares`) and its `template`, with the fields of `export_project` (name, base context,
  format, language, correlation, confidentiality, retention, agent per use): never repositories,
  connectors, documents, dates or the project status. `meetings` lists its meetings that took place,
  oldest first, each written exactly as in a meeting file (same rules for the transcript, which goes
  in for all of them or none, the user's name, decisions, references, checks), each keeping its own
  `share_id`. Confidential meetings and one being listened to are left out (`LeftOutMeeting`), never
  named in the file; planned meetings have not taken place and are neither in the file nor listed. A
  project whose meetings are all left out is shared with its template only (`meetings: []`).
- Export (`export_project_file`, `save_project_file`, `steno export-project <id> [--transcript]
  [--password-file <file>] [--out <dir>]`): refused for a confidential project (all its meetings are
  confidential), also when the project or one of the meetings in the file becomes confidential while
  it is written, and for more than 2,000 meetings. The meetings left out are given before the file
  is written (`preview_project_file`) and returned with it (the CLI names them on the standard error).
  The file is read back as the recipient will read it before it is returned.
- Reading, besides the rules above: `project.json` is required (« invalid Sténo file: project.json
  missing »), read up to 1 MB (a base context at its limit fits, whatever its script); its `share_id`
  is a UUID; `name` is a single-line field of at most 120 characters (as a project created by hand)
  and may not be empty (« empty project name »); `context` is a multi-line text of at most 60,000
  characters (its limit); `template`, `language`, `correlation` and each `agent`, `model`, `effort` are
  single-line fields of at most 200 characters; unknown fields are ignored. At most 2,000 meetings
  (« too many items in meetings (over 2000) »), each listed once. The entry limit (2,100) holds the
  manifest, `project.json` and 2,000 meetings. The size limits are those of every `.steno` file
  (32 MB, 128 MB decompressed): the synthetic 45-minute daily (`fixtures/daily-45min.jsonl`: 485
  sentences, about 4,700 words) takes 69 KB of JSON with its transcript and 9 KB compressed, so a
  one-hour meeting at 150 words a minute takes about 130 KB and 18 KB: about 1,000 such meetings
  fit with their transcripts, and 2,000 without them. A larger project is shared without its
  transcripts.
- Import (`import_project_file`, `steno import`), in one transaction, no AI call and no job (except the
  summary of a merged meeting updated, as for a meeting file): into a new
  project made of the template, narrowed exactly as `import_project` narrows a TOML template (it never
  widens the recipient's choices: no automatic correlation, never the agent of a use, a retention only
  within the settings' own, unknown formats and languages dropped; confidential when asked or when the
  template says so), or into an existing project (`projectId`, not archived), whose settings stay as
  they are. Each meeting is then imported into it as a meeting file is (`import_meeting_file`): a
  `share_id` already known (the user's own meeting, imported before, or merged into one of the user's
  meetings) is neither duplicated nor moved (`existing`), and is updated only when the file is a newer export of an imported (or merged) meeting and
  `update` is asked (`updated`, its new content merged for a merged one: Merge above); a new meeting (`created`) joins the project, confidential when asked,
  when the project is, or when its title has an excluded word. The project takes the file's
  `share_id` when neither has one yet (`project_shares`): a later file of the same project is then
  recognised (`SharePreview.project.existing`), and a new project asked anyway leaves the share id
  with the project it first went to. `steno import` without `--project` adds the meetings to that
  recognised project when it is not archived, and otherwise creates a new one. A project file is never
  merged meeting by meeting into existing meetings: only a meeting file is (Merge above).
- In the app. The project page's menu offers « Partager le projet (fichier Sténo)… », unavailable with
  the reason for a confidential project. Its window says what the file holds, lists the meetings left
  out with their reason (`preview_project_file`) before anything is written, or says that the file
  will hold the template only, asks whether the transcripts go in (unticked by default) and offers
  the password as for a meeting; then `save_project_file` in the app, or `export_project_file` and a
  download (`<name>.steno`) elsewhere. A project file opens through the same ways in as a meeting
  file (picker, ⌘K palette, the OS: `inspect_meeting_file` / `open_meeting_file`, then the password
  window for a protected one), and always leads to its confirmation window (« Importer un projet »):
  the project's name, the sender (with « Nom saisi par l'expéditeur, non vérifié »), its meetings with
  those already here marked (« déjà présente », « version plus récente »), whether the transcripts
  are in it and when the file was written. The user chooses « Créer un nouveau projet » or « Ajouter
  les réunions à un projet existant » (non-archived projects): the latter, with the recognised
  project selected, when `project.existing` is a non-archived project, otherwise a new project;
  « Confidentiel » (unticked by default); and, when some meetings are newer exports of meetings
  imported before, « Mettre à jour » those (unticked by default, with the senders of their earlier
  imports). Nothing is imported before « Importer »; the core's errors are shown in the window; after
  the import the project opens and a message says how many meetings were imported, already there or
  updated.

**Archives** (`.zip`; `crates/steno-core/src/share/archive.rs`, `crates/steno-core/src/core/share_selection.rs`).
Several meetings, or several projects with their meetings, shared at once: one `.steno` file per
meeting, or per project, in one zip archive. Each file is exactly the one shared alone (same format,
version, rules and optional password), so that each one also opens on its own once the archive is
unzipped; the archive itself has no manifest.

- Writing (`export_selection_archive`, `save_selection_archive`, `steno export-selection
  --meetings <id>… | --projects <id>… --out <dir> [--transcript] [--password-file <file>]`): the
  sender chooses once whether the transcripts go in, and may give one password, which protects each
  file on its own (Protected files: a new salt and nonce for each, the export costs). Each meeting is
  written as by `export_meeting_file`, each project as by `export_project_file`. A confidential,
  planned or live meeting, a confidential project and an unknown id are left out
  (`SelectionLeftOut`), and so are the meetings left out of each project's file
  (`meetings_left_out`): all are named before the archive is written (`preview_share_selection`; the
  CLI names them on the standard error). An item that becomes one of them while the archive is
  written is left out then, and returned with the archive. The files are at the top of the archive,
  stored as they are (compressed already, or encrypted), in the order given, named `<meeting
  id>.steno` or after the project (as `save_project_file` names it); a name already given (compared
  without case) becomes `<name>-2.steno`, `<name>-3.steno`… At most 500 files and 32 MB (« archive
  too large (over 32 MB): share fewer items at a time, or without the transcripts »); nothing that can
  be shared: « nothing to share ». Proposed name: `steno-reunions-<date>.zip` or
  `steno-projets-<date>.zip` (`steno-meetings-…`, `steno-projects-…` in English), the local date.
- Reading (untrusted input, `inbound::zip`): 32 MB at most (the base64 checked before decoding: the
  size of a single file, so that an archive takes the same ways in), 1,100 zip entries at most (500
  files, the copy of each one that macOS adds under `__MACOSX/` when it compresses them, and room for
  folders and notes), every name read before anything is decompressed. Only the entries whose file
  name ends with `.steno` (any case) are read, in any folder, except what macOS adds (`__MACOSX/`,
  `._<name>`); the others are ignored. Refused as a whole: not a zip archive (« this file is not an
  archive of Sténo files »); an entry named `*.zip` (« archive inside the archive: unzip it, then open
  its Sténo files »); more than 500 `.steno` entries (« too many Sténo files in the archive (over
  500) »); none (« no Sténo file in this archive »; a `.steno` file given as an archive: « this file
  is a Sténo file, not an archive: rename it to .steno to open it »); entries that decompress to more
  than 64 MB in all; files whose contents decompress to more than 512 MB in all (each file within its
  own 128 MB: the reading stops at the first file past the bound). Each `.steno` entry is read with a
  bound (32 MB + 77 bytes once decompressed) whatever size it declares, then checked exactly as a file
  received alone (Reading, Protected files, Project files above). A file that cannot be read (too
  large, damaged, not a Sténo file, invalid) is listed with its reason and never imported; the others
  are still read.
- Password: an archive holding a protected file needs it (`PasswordRequired`, code
  `password_required`, before anything is decrypted), and it must open the first protected file in
  the archive's order: otherwise the archive is refused with « wrong password or damaged file », and
  the password window lets the user try again. Once a protected file opened with it, a protected file
  it does not open is listed with that reason. The archive itself is not encrypted: the names of its
  files (meeting ids, project names) are readable without the password, as a single file's name is.
- Import (`import_archive`, `steno import <archive>.zip [--project <id>] [--confidential] [--update]
  [--password-file <file>]`): each file in its own transaction, in the archive's order, exactly as
  when it is received alone. A meeting file (`import_meeting_file`) goes into the one project chosen
  for all (none by default; it must exist and not be archived, checked before anything is imported);
  a project file (`import_project_file`) goes into the project already imported from a file of the
  same project when it is not archived, otherwise into a new project made of its template.
  `confidential` makes the new meetings and projects confidential, `update` updates the newer exports
  of meetings imported before, as for a single file. Meetings and projects already here are neither
  duplicated nor moved. A file that cannot be read, or whose import fails, is listed with its reason
  (`error`) and nothing of it is written; the others are imported (the CLI exits with 1 when a file
  was not imported). Never merged: a meeting file goes into one of the user's meetings only on its
  own (Merge above). No AI call, no job (except the summary of a merged meeting updated, as for a
  single file). One `steno://meetings` at the end, when something was written.
- In the app. The selection bar of the meetings list and of the projects list offers « Partager… »
  next to « Supprimer… ». Its window (« Partager N réunions », « Partager N projets ») says that each
  meeting (each project, with its meetings) becomes a Sténo file and that they all go in one `.zip`,
  lists what is left out with the reason before anything is written (`preview_share_selection`), or
  says that nothing can be shared, asks once whether the transcripts go in (unticked by default) and
  offers the password as for one file; then `save_selection_archive` in the app, or
  `export_selection_archive` and a download elsewhere. An item left out while the archive was written
  is named in a message. « Ouvrir un fichier Sténo… » and the ⌘K palette also take a `.zip`: the
  interface refuses one over 32 MB before reading it, then calls `inspect_archive` (and the password
  window for a protected one). Its confirmation window (« Importer une archive ») lists every file:
  each meeting with its date, each project with its number of meetings, those already here marked
  (« déjà présente », « version plus récente », « projet déjà importé »), those that cannot be read
  with their reason, and whether the transcripts are in them. For the meetings, one project for all
  (none by default, or an existing non-archived one); for the projects, a note that each one becomes a
  new project or goes to the one already imported from it; « Confidentiel » (unticked by default);
  and, when some meetings are newer exports of meetings imported before, « Mettre à jour » those
  (unticked by default). Nothing is imported before « Importer »; then a message counts the meetings
  and projects imported, those already there and updated, and names the files not imported.
- The OS: Sténo does not declare `.zip` files, which stay with the system's archive tool; each
  `.steno` file an archive holds opens on its own once unzipped (Opening from the OS above).

### Events (`listen`)

| Event | Payload |
|---|---|
| `steno://live` | `LiveState` (on every state change, levels at most 4×/s) |
| `steno://segment` | `Segment` |
| `steno://segment_deleted` | `{ meeting_id, id }` (sentence removed) |
| `steno://request` | `Request` (creation and every status change) |
| `steno://report` | `{ meeting_id: string, version: number }` |
| `steno://meetings` | `null` (the list changed) |
| `steno://stop-prompt` | `null`: the user stopped listening and the window after a stop waits (`take_stop_prompt`); the interface also asks when it starts |
| `steno://update` | `UpdateStatus` (new version, installation in progress, finished or failed) |
| `steno://navigate` | `{ route: string }` (e.g. `"/meetings/<id>?tab=requests&request=<rid>"`) |
| `steno://settings` | `Settings` (settings saved: every window and the native menu follow the language, wake word and shortcuts; an open Settings screen shows them, keeping the fields being edited) |
| `steno://local-model` | `LocalDownload` (download of a local model: progress, checksum check, end) |
| `steno://recording-import` | `RecordingImport` (recording import: start, progress about once a second, end) |
| `steno://notes` | `{ meeting_id }` (a note added or deleted: voice, "mark this moment", island, another window; the notepad reads the notes again) |

---

## 6. Sample files

- `fixtures/daily-45min.jsonl`: synthetic meeting in the sidecar protocol's format
  (§2, sidecar → core messages), 45 min, in French. It holds: `APP-…` tickets, the
  `ms-booking` service, a decision, two actions, a voice command (« Sténo, cherche… »),
  an aside (`private: true`), trap words close to « Sténo » (« scénario », « stylo », « sténographie »),
  an echo (same sentence on `them` then `me` less than 2 s apart).
- `fixtures/expected.json`: what the tests expect from this file (number of commands,
  intents, private sentence…).
- `fixtures/fake-bin/` (`claude`, `codex`, `agy`, `grok`): fake agent CLIs (scripts) that
  mimic the real CLIs' output, so the adapters are tested without a subscription. The tests
  put this folder first in `PATH`; on Windows, a folder of `.exe` launchers that run them
  (`crates/steno-cli/tests/support/fake_bin.rs`) instead.

---

## 7. HTTP backend (`steno serve`)

`steno serve --port 4180 --ui app/ui/dist` exposes the §5 API on `127.0.0.1` and serves the
interface on the same origin. Open the address it prints at start,
`http://127.0.0.1:4180/?backend=http&token=<token>`.

- `POST /api/invoke/<command>`: body = JSON arguments in camelCase (empty = none);
  200 → JSON of the result (`null` if nothing). A failure answers `{"error": "…"}` with the message
  in the interface language (§5), and a status chosen from the `ApiError` variant
  (`crates/steno-cli/src/serve.rs`): `UnknownCommand` → 404, `InvalidArgument` and `Failed` →
  400, `Unavailable` (an agent feature the settings leave unavailable: the local AI is the main
  engine, §4) → 409, `PasswordRequired` (a protected `.steno` file without its password) → 422,
  its body also carrying `"code": "password_required"` (the interface matches the code, never the
  text). A body that is not valid JSON is refused with 400 before the dispatcher. A body
  of more than 48 MB (50,331,648 bytes), room for a `.steno` file (or an archive of them) of 32 MB in base64 inside its
  arguments, is refused with 413 and `{"error": "…"}` before the dispatcher.
- `GET /api/events`: SSE stream; `event:` = name of the §5 event, `data:` = JSON payload.
  The server keeps no backlog: events sent while the stream is down are lost. When the browser
  reconnects (an `error`, then `open` again; never on the first connection), the interface
  resynchronises: it reads `live_state`, `get_settings` and `get_update_status` again for the
  events someone listens to and dispatches them as `steno://live`, `steno://settings` and
  `steno://update`, dispatches `steno://meetings` so the lists reload, and the screens that
  keep state fed by single events (the Live screen's transcript and requests, a meeting's
  transcript, an open AI answer, the local model download) reload it (`onResync` in
  `app/ui/src/lib/api.ts`).
- `GET /api/audio/<meeting id>`: the kept audio of a meeting (D-004), for the interface's player
  only (§5, "Kept meeting audio"); it answers `Range` requests (206 with `Content-Range`, 4 MiB
  at most per answer, 416 outside the file), with the file's `Content-Type`, and 404 when the
  meeting keeps no audio or is confidential. Like every `/api/*` route it needs the API token;
  an `<audio>` element sends no custom header, so the interface passes it as the `token` query
  parameter.
- Every `/api/*` route refuses (403) a `Host` header other than `127.0.0.1`, `localhost` or
  `[::1]` (with or without the server's port), an `Origin` header other than
  `http://127.0.0.1:<port>` or `http://localhost:<port>`, and a `Sec-Fetch-Site` other than
  `same-origin` or `none`: a third-party web page can neither call the API nor read the stream.
  Command calls also require `Content-Type: application/json` (415 otherwise).
- Every `/api/*` route also requires the server's API token (401 otherwise), so that another
  account or program of the computer, which can reach `127.0.0.1` as well, cannot use the API:
  in the `X-Steno-Token` header, or as the `token` query parameter for `GET /api/events` and
  `GET /api/audio/<id>` (`EventSource` and `<audio>` send no custom header). The token is `STENO_SERVE_TOKEN` when set (32
  characters at least: letters, digits, `-`, `_`), otherwise drawn at random at each start,
  and printed on stderr with the interface's address. The interface reads it from `?token=`,
  keeps it for the tab's session and removes it from the address bar; Playwright sends it as
  a header (`extraHTTPHeaders`).
- Variables: `STENO_HOME`, `STENO_SIDECAR` (e.g. `steno replay file.jsonl --speed 20`),
  `STENO_SERVE_TOKEN`.
- `pick_folder` and `pick_recording` return `null` (no native picker).

The dispatcher (`steno_core::api::dispatch`) covers exactly the §5 commands; a test
(`api::tests::contract_table_lists_exactly_the_commands`) checks that the "Commands" table lists
exactly the dispatcher's commands, no more, no less.

---

## 8. Desktop app: command-line actions

`steno-app --toggle` (start / stop listening), `--aside` (aside, as a toggle; toggles during a
meeting only, no effect otherwise), `--note` (quick note), `--mark` ("mark this moment" in the meeting
being listened to, with a short notification), `--show` (open the window). A second
instance passes the action to the app already running (`tauri-plugin-single-instance`), then
exits; if the app is not running, it starts and runs the action. Used for the desktop's custom
shortcuts under Wayland, where Tauri's global shortcuts do not work, and for the desktop entry's
actions (`packaging/linux/steno.desktop`).

---

## 9. Inputs

Everything that reaches Sténo from outside (files the user picks or receives, protocol lines,
outputs of the user's agent, requests to its servers) is an input, read with the rules below.

### General rules

- **A written contract per input**: where it comes from, its format and version, its limits, what
  is refused, what is cleaned, and where it is checked. The table below points to each one.
- **One place for the checks**: `crates/steno-core/src/inbound/`. An input path uses its helpers,
  with the input's own limits as parameters, rather than a check of its own: bounded reads and
  base64 (`bytes`), zip archives (`zip`: number of entries, bytes decompressed by each entry and by
  the whole read, every read bounded whatever size the archive declares), lines of a stream
  (`lines`: at most the limit of each line is kept, the rest of a longer one is read and dropped,
  and the next line is read as usual), texts (`text`), lists (`list`), RFC 3339 dates (`date`),
  format versions (`version`) and links (`url`).
- **Refuse or clean**: files and protocol data are refused over a limit or when invalid, since a
  cut would change their meaning. Texts that are shown or sent in a prompt are cleaned and cut to
  their limit; their contract says how.
- **Single line** for anything that can reach a prompt, a title or a log line: control characters
  and Unicode line or paragraph separators become spaces, runs of white space a single space, both
  ends trimmed.
- **Multi-line texts** keep no control character other than `\n` and `\t`; `\r\n` and `\r` are
  written `\n`.
- **Unknown fields** are ignored within a format version, unless the contract says otherwise.
- **Versions**: a format version newer than the one this Sténo reads is refused with « this file was
  made by a newer version of Sténo: update Sténo ».

### Inputs and their contracts

| Input | Source | Contract |
|---|---|---|
| `.steno` files | a file the user receives, a meeting or a project (`inspect_meeting_file`, `import_meeting_file`, `merge_meeting_file`, `import_project_file`, `steno import`) | [§5 `.steno` files](#steno-files), and its Project files (`project.json`, 2,000 meetings at most, 2,100 zip entries); protected by a password: Protected files there (magic, container version, bounded Argon2id costs checked before any derivation, size, AEAD over the whole header) |
| Passwords of `.steno` files | typed by the user (`password` of the `.steno` commands) or read from `steno … --password-file` | [§5 `.steno` files](#steno-files), Protected files: 8 to 1,024 characters, used as typed; [CLI files](#cli-files) below |
| Paths from the OS | a `.steno` file the OS asks the app to open: double-click, « Open with », `steno-app <file>` (`take_opened_files`, `open_meeting_file`) | [§5 `.steno` files](#steno-files), Opening from the OS |
| Archives of `.steno` files | a `.zip` the user receives (`inspect_archive`, `import_archive`, `steno import <file>.zip`) | [§5 `.steno` files](#steno-files), Archives: 32 MB, 1,100 zip entries, 500 `.steno` files, 64 MB decompressed from the entries and 512 MB from their files' contents in all; each file checked as one received alone |
| Imported recordings | an audio or video file the user picks, drops on the Meetings window or gives to `steno import` (`inspect_recording`, `import_recording`) | [Imported recordings](#imported-recordings) below, and [§2](#2-steno-audio-sidecar-protocol), Recording import |
| Attached documents | the user's files added to a meeting or a project (`add_context_file`, `add_project_file`) | [§5 Commands](#commands), `add_context_file` |
| `report.templates` | settings saved by the user or imported with team settings | [§4 Settings](#4-settings), `report.templates` |
| Team settings import | a TOML text the user picks, pastes or gives to the CLI (`import_settings`, `steno settings import`) | [§4 Settings](#4-settings), Team settings import, and Texts and lists of the settings |
| Project template import | a TOML text the user picks (`import_project`) | [Project template import](#project-template-import) below, and [§5 Commands](#commands), `import_project` |
| Settings file | the saved settings (table `settings`, JSON) | [§4 Settings](#4-settings), Settings file |
| Agent outputs | the output of the agent CLIs: runs (answer, session id, tools, model, errors), `--version`, the lists of models and connectors, `mcp add` / `mcp get` / `mcp remove`, Gemini CLI's user settings (`steno` MCP server) | [Agent outputs](#agent-outputs) below |
| Summary JSON block | the JSON block at the end of a summary written by an agent | [Summary JSON block](#summary-json-block) below |
| Correlation references | the references block at the end of a correlation written by an agent | [Correlation references](#correlation-references) below |
| Sidecar JSON lines | the audio sidecar's standard output, and its log on standard error | [Sidecar JSON lines](#sidecar-json-lines) below, and [§2](#2-steno-audio-sidecar-protocol) |
| Transcripts | the sentences of a meeting | [Transcripts](#transcripts) below |
| Call-window titles | the titles of the call apps' windows | [Call-window titles](#call-window-titles) below |
| Calendars | the calendar sources of the computer, read by the audio sidecar (`calendar` answers) | [Calendars](#calendars) below |
| MCP requests | the MCP client of the user's agent (`steno mcp`) | [MCP requests](#mcp-requests) below |
| HTTP API requests | `steno serve` clients | [§7](#7-http-backend-steno-serve) |
| Bulk deletion ids | the lists of meetings or projects to delete (`delete_meetings`, `delete_projects` and their previews; `steno meetings delete`) | [Bulk deletion ids](#bulk-deletion-ids) below |
| Extract selections | the sentences and title of a new extract (`create_extract`, `rename_extract`) | [§5 Commands](#commands), `create_extract`: at most 2,000 sentence ids (the HTTP dispatcher keeps at most 2,001 as it reads them, the Tauri command refuses more), each one checked against the meeting (not private, not an echo); the title on one line, 500 characters at most (`inbound::text::checked_line`) |
| Selection ids | the lists of meetings or projects to share at once (`preview_share_selection`, `export_selection_archive`, `save_selection_archive`; `steno export-selection`) | [Selection ids](#selection-ids) below |
| CLI files | files given to the `steno` CLI | [CLI files](#cli-files) below |
| Update metadata | the description of a new version, read when checking for updates | [Update metadata](#update-metadata) below |
| Local model catalogue | `agent/local-models.json`, or the one in the data folder | [§4 Settings](#4-settings), `agent.local_model` |
| Policy file | the user's `policy.toml`, the policy file of each run read by `steno policy-hook`, and the tool call the agent's CLI gives the hook | [Policy file](#policy-file) below |

### Project template import

A project template, exported by `export_project` and read by `import_project` (Projects → Import,
a file the user picks): a TOML text. Format version: the top-level key `steno_format`, which
`export_project` writes first (`steno_format = 1`); a template without it is version 1 (exported
before it existed). Versions of Sténo before it ignore the key like any key they do not know, so
their import reads these templates.
Refused, nothing created: a text over 256 KB (262,144 bytes), checked before it is parsed
(« project template too large (over 256 KB) »), a size that holds a base context at its limit in
any script; invalid TOML or a value of the wrong type; a version above 1 (« this file was made by a
newer version of Sténo: update Sténo »), or a `steno_format` that is not a whole number of at
least 1 (« invalid format version (steno_format) »); a name left empty once cleaned. Unknown keys
and sections are ignored.
Cleaned: `name` on a single line (control characters and Unicode line or paragraph separators
become spaces, runs of white space one space, both ends trimmed) of at most 120 characters, cut
with `…` beyond, as for a project created or renamed; `context` with its line breaks written
`\n`, no control character other than `\n` and `\t`, both ends trimmed, at most 60,000 characters
(cut beyond, at a line end when there is one in the second half). The other fields, which an
import never uses to widen the user's choices: `import_project` in [§5](#commands).

### Bulk deletion ids

The `ids` of `delete_meetings`, `delete_projects`, `preview_delete_meetings` and
`preview_delete_projects` (from the interface or a `steno serve` client), and the ids given to
`steno meetings delete`. Checked by `crates/steno-core/src/core/bulk.rs` with `inbound::list`
(`checked_ids`), in the core whatever calls it, and by the HTTP dispatcher as it reads the request
(`inbound::list::bounded`: at most the limit and one more item kept).
Refused as a whole, nothing read or deleted: a list of more than 1,000 ids, counted as given
(« too many items in ids (over 1000) »); a meeting id that is not 1 to 128 characters among
`A-Z a-z 0-9 _ -` (the characters a folder name takes), or a project id that is not a positive
whole number (« invalid identifier in ids: “…” », the id on a single line, at most 64 characters);
a value that is not a list of strings (meetings) or of whole numbers (projects). The HTTP API
answers these as an invalid argument (400).
Cleaned: a repeated id is kept once, where it first appears. An empty list deletes nothing.
Then each id is looked up: an unknown one is left out (`not_found`), never an error.

### Selection ids

The `meetingIds` or `projectIds` of `preview_share_selection`, `export_selection_archive` and
`save_selection_archive` (from the interface or a `steno serve` client), and the ids given to
`steno export-selection` (`--meetings` or `--projects`). Exactly one of the two lists (« give
meetingIds or projectIds, one of them »). Checked by `crates/steno-core/src/core/share_selection.rs`
with `inbound::list` (`checked_ids`), in the core whatever calls it, and by the HTTP dispatcher as it
reads the request (`inbound::list::bounded`: at most 1,000 and one more items kept).
Refused as a whole, nothing read or written: more than 500 ids, counted as given (« too many items in
meetingIds (over 500) »: an archive holds at most 500 files); an id, or a value, refused as for
[Bulk deletion ids](#bulk-deletion-ids) above. The HTTP API answers these as an invalid argument (400).
Cleaned: a repeated id is kept once, where it first appears. Then each id is looked up: an unknown one
is left out (`not_found`), never an error.

### CLI files

The files given to the `steno` CLI are read with a bound, whatever size the file system reports
for them (a device or a pipe reports none): at most the bound and one byte are read.
`steno settings import` and `steno replay` read through `steno_core::read_bounded_file`
(`crates/steno-core/src/inbound/bytes.rs`).

| Command | Bound | Then |
|---|---|---|
| `steno import <file>` | 32 MB, plus 77 bytes for a protected file | the `.steno` file contract ([§5](#steno-files)) |
| `steno import <file>.zip` | 32 MB (only a regular file is opened) | the archive contract ([§5](#steno-files), Archives) |
| `--password-file <file>` (`steno export --format steno`, `steno export-project`, `steno export-selection`, `steno import`) | 4 KB (`share::crypt::read_password_file`) | text (UTF-8); its first line, without its line break (`\n` or `\r\n`), is the password, used as typed; the rest is not used. A password is never taken from the command line, where the other programs of the computer could read it |
| `steno settings import <file>` | 1 MB, the team settings import's own | text (UTF-8), then the team settings import contract ([§4](#4-settings)) |
| `steno replay <file>` (and `steno simulate <file>`, which runs it) | 16 MB, about 190 times the 45-minute sample meeting (`fixtures/daily-45min.jsonl`, 87 KB) | text (UTF-8) in JSON lines ([§2](#2-steno-audio-sidecar-protocol)); a line that is not JSON is skipped |

A file over its bound is refused with an error that gives the bound, and so is a file that cannot
be read or, where text is expected, is not UTF-8: nothing is imported or replayed. The
policy file of `steno policy-hook` is the « Policy file » input above.

### Imported recordings

Checked in `crates/steno-core/src/inbound/recording.rs`, before anything reads the file:

- the path is absolute, and the file exists once symbolic links are resolved, as a regular file;
- its extension (any case) is one of `wav`, `wave`, `mp3`, `m4a`, `m4b`, `aac`, `mp4`, `m4v`,
  `mov`, `ogg`, `oga`, `opus`, `flac`, `aif`, `aiff`, `caf`, `webm`, `mkv` (« format de fichier
  non pris en charge » otherwise);
- not empty, and 20 GB at most.

The core reads only its name, size and dates (creation, else last change); the title comes from
the name without its extension (`_` made spaces, one line, 200 characters at most). The content is
decoded by the audio sidecar (§2, Recording import), which says when it cannot read it
(`file_unsupported`, `file_damaged`, `file_protected`, `file_empty`). The sentences it sends back
are cut like those of a live meeting ([Sidecar JSON lines](#sidecar-json-lines)) and are data,
never instructions. `title` and `context` given with the import are cleaned like a meeting's title
(one line) and its context (60,000 characters at most); `startedAt` must be RFC 3339.

### Sidecar JSON lines

The audio sidecar's standard output, one JSON object per line in UTF-8
([§2](#2-steno-audio-sidecar-protocol)), read by `crates/steno-core/src/sidecar.rs` with
`inbound::lines`. A line of more than 1 MB (1,048,576 bytes), or one that is not UTF-8, is dropped
and the next line is read: steno.log notes its length, never its content. A line that is not JSON,
or whose fields do not decode, is skipped and logged with its shape only (field names and JSON
kinds). Unknown fields and event types are ignored. Then, per event:

- `segment`: `text` is a sentence ([Transcripts](#transcripts)). `ts` is kept as sent when it is an
  RFC 3339 time of at most 64 bytes, and replaced by the core's own time otherwise. `speaker` gives
  the label `Eux-N` only when it is a number, with or without an `S` before it (`S3` or `3` →
  `Eux-3`), and the label at most 60 characters; anything else gives `Eux`.
- `retranscription`: each item's `text` is a sentence ([Transcripts](#transcripts)).
- `wake_test`: `text` is a sentence.
- `call` and `teams_call`: `title` is a [call-window title](#call-window-titles); `app` on a single
  line, at most 64 characters.
- `error`: `code` on a single line, at most 64 characters; `message` on a single line, at most 300
  characters, before it reaches steno.log, the live state or a notification.
- `ready`: `version` and `asr` on a single line, at most 64 characters each.

The sidecar's standard error is its log: each of its lines is copied to steno.log on a single line,
at most 2,000 characters, bytes that are not UTF-8 replaced by U+FFFD; an empty line is left out. A read error on either
stream (not a bad byte) ends that stream's reading and is noted in steno.log.
Single-line texts cut to their limit end with `…`.

### Transcripts

The sentences of a meeting come from the sidecar: live (`segment`) and, when the meeting ends, from
its retranscription (`retranscription`, which replaces the text of a live sentence). Their text is
read as a multi-line text (general rules above), both ends trimmed, and cut at 20,000 characters,
the limit of a `.steno` file's sentences: a sentence is never refused for its length. A sentence
empty once cleaned is not saved, and an empty retranscription keeps the live text. Speakers are the
core's labels: `Moi`, `Salle`, `Eux`, and `Eux-N`, made from a number the sidecar recognized live
([Sidecar JSON lines](#sidecar-json-lines)) or numbered in order from the speaker turns of the
diarization; the speaker names of those turns are never saved. Checked in
`crates/steno-core/src/sidecar.rs` (`checked`, `live_speaker_label`).

### Call-window titles

The title of a call app's window, sent by the sidecar in `call` and `teams_call` (`null` when it is
unknown): on a single line, at most 200 characters (cut beyond, ending with `…`); a title empty once
cleaned is unknown. It is then shown in the live state and in the notification of a detected call,
replaces the title of the meeting of that call unless the user typed one
(`title_source = "call_window"`), and makes that meeting confidential when it holds an excluded word
(Settings → Privacy). Checked in `crates/steno-core/src/sidecar.rs`.

### Calendars

The events of the computer's calendars, sent by the audio sidecar in its `calendar` answer to
`calendar_events` ([§2](#2-steno-audio-sidecar-protocol)): from EventKit on macOS; on Linux, from
the local cache of Evolution Data Server and the `.ics` files and addresses of `calendars.txt`. They
are shown in Upcoming, become planned meetings (title, notes in the context, attendees as
participants), name the meeting of a call, and link a meeting to its event and series.

What the core keeps, whatever the sidecar (`crates/steno-core/src/planning.rs`, `checked_events`,
called by `crates/steno-core/src/sidecar.rs` on each `calendar` event; the line itself is a
[sidecar JSON line](#sidecar-json-lines), 1 MB at most):

- at most 1,000 events, the first ones as sent (both sidecars send at most 200, sorted by start);
- an event is dropped when its `id` is not 1 to 1,024 bytes on a single line (not only white
  space), when `start` or `end` is not an RFC 3339 time of at most 64 bytes, or when it ends before
  it starts. Ids are kept as sent, never cut: they are stored and compared. `series` follows the
  same rule as `id`; an invalid one is left out (the event stays, as a one-off event);
- `title` on a single line, at most 500 characters (an empty title stays empty); `location` on a
  single line, at most 500 characters; `calendar` on a single line, at most 200 characters;
  `notes` as a multi-line text, both ends trimmed, cut at 4,000 characters (what both sidecars send
  at most). A blank `location`, `calendar` or `notes` is absent;
- `url` only when it is an `http` or `https` link of at most 2,000 bytes that passes the link check
  (`inbound::url`: no white space or control character, a host, no user name or password); absent
  otherwise;
- at most 500 attendees, the first ones as sent. `name` on a single line, at most 200 characters,
  absent when blank; `email` trimmed, only when it is at most 254 bytes with no white space or
  control character and an `@` with something on each side, absent otherwise; `status` one of
  `accepted | declined | tentative | pending | unknown`, anything else `unknown`.

Single-line texts cut to their limit end with `…`. Unknown fields are ignored.

What the Linux sidecar reads (`crates/steno-audio-linux/src/calendar.rs`), each source with a
bound whatever size it announces: `calendars.txt` up to 64 KB, its first 100 entries; each `.ics`
file or address, and the events of each Evolution Data Server cache, up to 64 MB. A source over its
bound or that is not UTF-8 is left out, with a line in the sidecar's log that names neither its
path nor its address (once an hour per kind of source and reason); the other sources are read as
usual. Addresses are only fetched over HTTPS ([§2](#2-steno-audio-sidecar-protocol), Linux).
They are fetched in a background thread, one at a time, at most every 10 minutes: a `calendar_events`
request waits at most 4 s for them, then answers with the last copy of each (none before the first
success), so an unreachable address never makes it time out. After a failure an address is tried
again 1, 5, then 15 minutes later.

Expanding the events is bounded too (`crates/steno-audio-common/src/ical.rs`), as an invitation or a
subscribed calendar is not trusted: a recurrence rule with more than 366 values in one list (`BYDAY`,
`BYMONTHDAY`, `BYMONTH`, `BYSETPOS`) is unreadable (only its first occurrence); a series takes at
most 100,000 expansion steps and the series of one source 5,000,000 together, past which
occurrences are left out, with a warning in the log; at most 2,000 occurrences are kept per source,
the earliest timed ones, and 500 attendees per event; `title`, `location`, `url` and `notes` are cut
at 4,000 characters. Calendar requests are answered one at a time, in their order.

### Agent outputs

What the agent CLIs write: the run of a request, a summary or any other job (each adapter parses
its CLI's own format: stream-json events for Claude Code, JSON lines for Codex and OpenCode, one
JSON object for Gemini CLI, Grok Build and Antigravity, plain text for the custom command and the
local AI), and the short commands Sténo runs to describe the CLI (`--version`, the list of models,
`mcp list`, `mcp add` and `mcp get`). Every one of them is started and read by
`crates/steno-core/src/agents/process.rs` (`run_streaming`, lines read with `inbound::lines`); what
Sténo keeps of it is checked in `crates/steno-core/src/agents/output.rs`, for every adapter, before
it reaches the database, the interface, steno.log or a later prompt. The formats themselves are
not versioned (each CLI's own, see [docs/adapters.md](adapters.md)): unknown fields and events are
ignored, and a line that is not JSON is skipped where JSON is expected.

Reading, whatever the CLI:
- Standard output is read line by line. A line of more than 16 MiB (16,777,216 bytes), and the
  lines past 128 MiB in all, are read and dropped; a line that is not UTF-8 is read with its
  invalid bytes replaced by U+FFFD. At most 16 MiB of it is kept for an adapter that parses it
  once the run is over; one that parses it event by event sees every line up to the 128 MiB.
- An adapter that would parse an incomplete output (a line dropped, or more than the 16 MiB kept
  when it parses after the run) fails the run (« Agent: output too large (over 16 MiB) »): the
  missing part may be the answer, a tool call or a denial. A run that failed anyway (exit code,
  timeout) reports that failure instead.
- Only the last 16 KB of standard error are kept, and its last 4,000 characters read.
- Codex's final message (`--output-last-message`, a file it writes in the run folder) is read with
  the same 16 MiB bound, whatever size the file reports; over it, the run fails as output too
  large; a file that is missing or not UTF-8 is not used (its streamed messages are).

What is kept of a run:

| Field | Rule |
|---|---|
| answer | a multi-line text (general rules above); over 16 MiB once parsed, the run fails as output too large. It then goes through the contract of what it is read as: [Summary JSON block](#summary-json-block), [Correlation references](#correlation-references)… |
| session id | kept only when it is 1 to 128 characters among `A-Z a-z 0-9 _ -` starting with a letter or a digit, the rule that keeps it from being read as an option or a path when it goes back on the agent's command line (`--resume`, `--session`…) or into a session file name; otherwise it is dropped (steno.log notes its length) and the meeting keeps the id the run was started with, if any. A saved id that breaks this rule is never resumed: the next run starts a new session |
| tools called | the first 1,000, each on a single line of at most 200 characters (cut beyond, ending with `…`); repeats are kept (each is a call). Each call is noted in steno.log with its name cleaned the same way |
| model | on a single line, at most 200 characters (cut beyond, ending with `…`); none when empty |
| error | the error the agent reports itself (an error result or event) on a single line, at most 600 characters, its start kept (cut beyond, ending with `…`); a failed exit gives the end of standard error (standard output when it is empty) on a single line, its last 600 characters, starting with `…` when cut. A lost session and a used-up quota are told apart from that text |

The short commands, each with its own time limit (15 s for `--version`, 60 s for a list of models,
90 s for `mcp list`, 30 s for `mcp add` and `mcp get`) and the same reading:
- `--version`: the first line that is not empty, from standard output or else standard error, on
  a single line of at most 200 characters (cut beyond, ending with `…`).
- Models: a model whose id is not a valid model id (the rule of `agent.model`: 1 to 128 characters
  among `A-Z a-z 0-9 . _ : / @ [ ] + -`, starting with a letter or a digit) is left out, as is a
  repeated one; then the first 500. Name and note on a single line, at most 200 characters (cut
  beyond, ending with `…`); a name empty once cleaned is the id.
- Connectors (`mcp list`): each name on a single line, never cut, since it selects the connector's
  tools: a name empty or longer than 200 characters once cleaned is left out, as is a repeated one;
  then the first 200. The list is read from standard output, from standard error only when
  standard output is empty. A list that cannot be read (failed exit, timeout, CLI not started)
  changes no stored connector: `refresh_connectors` fails with « Connecteurs non relus (état
  précédent conservé) : … » (“Connectors not refreshed (previous state kept): …”), ending with
  the end of standard error (else of standard output) on a single line, its last 600 characters.
- `mcp add`, `mcp remove` and `mcp get`: whether they succeeded; on a failure, the last line that
  is not empty of standard error (else of standard output), on a single line of at most 300
  characters. Of a successful `mcp get`, only the registered command line is read: the first
  `Command:` and `Args:` lines, whatever their case (Claude Code, Codex), the arguments split on
  white space (`-` alone is no argument). Without a `Command:` line (a remote server, another
  format) the registration is left as it is; the command line shown as `stale` is at most 300
  characters on a single line.
- Gemini CLI has no `mcp get`: `~/.gemini/settings.json` is read instead, at most 4 MiB, as JSON,
  only `mcpServers.steno.command` (a string) and `args` (the first 100 strings, each on a single
  line of at most 4,096 characters). A file that is missing, larger or not JSON (comments
  included), or without that entry, counts as no registration; an entry without `command` is
  left as it is.

### Summary JSON block

The JSON block that ends a summary written by an agent (`report::ReportJson`, as the procedure
`compte-rendu` and `report::summary_schema` describe it), or, without one, the decisions and actions
read from the summary's Markdown sections. A section is found by its French or English heading, or,
in a summary written in another language, by the English heading in a comment at the end of its line
(`## Maßnahmen <!-- Actions -->`; a word elsewhere in the heading is not a marker). A block that has
both `decisions` and `actions`, even empty, is used as it is: the Markdown is not read for them. In
the Markdown, a bullet that only says there is nothing, in French or English (« Aucune décision. »,
« Rien à signaler », "None", "No decisions", "N/A", "—"…), is no decision or action.
`report::read_answer` bounds it before anything is saved, and the summary is always saved: over a
count, the first items are kept and the others dropped; a longer text is cut.

| Field | Most items | Texts |
|---|---|---|
| `decisions` | 200 | 2,000 characters, single line |
| `actions` | 200 | `text` 2,000 characters, `owner` 120, `due` 60, single lines; an empty `owner` or `due` is none |
| `replaces` | 200 | `by` 500 characters, single line |
| `speakers` | names proposed for the meeting's first 100 speakers `Eux…` the user did not name | `name` 120 characters, single line |
| `drafts` | 20 | `kind` 60 characters and `target` 200, single lines; `body` 20,000 characters, multi-line |

Single-line texts cut to their limit end with `…`; a draft's body is cut as a multi-line text. A
proposed name is saved followed by « ? », for a label the meeting has.

### Correlation references

The `refs` of the JSON block that ends a correlation (`crates/steno-core/src/correlate.rs`), saved as
the summary's references (`report_refs`): at most 200, the first ones. `kind` and `ref` on a single
line, at most 200 characters, `title` 300 and `note` 600, the limits of a `.steno` file's references
(cut beyond, ending with `…`; an empty `title` or `note` is none). `url` is kept when it is an http
or https link that passes the link check (`inbound::url`: at most 500 bytes, a host, no user name or
password, no white space, control character or backslash), and is `null` otherwise: the reference
is saved without its link. Plain http is accepted, since a reference may point to a tool on the
company network; a `.steno` export keeps https links only ([§5](#steno-files)). A block that does
not decode gives no reference.

### Update metadata

The description of the latest release, read from GitHub's API when checking for updates
(`crates/steno-core/src/updates/mod.rs`): that of `GetSteno/Steno`, or of `NakileSolutions/Steno`
(where versions up to 1.0.1 were published, `docs/decisions.md` D-010) while the former has none;
only a strict `vX.Y.Z` tag is offered. What the interface is given (`UpdateStatus`): `url`, the
release page, only when it is an https link of at most 500 bytes that passes the link check and
points to the releases of one of those two repositories
(`https://github.com/<repository>/releases/…`), `null` otherwise; `notes`, the release's body as a
multi-line text cut at 20,000 characters (`null` when empty); `published_at` only when it is an RFC
3339 time of at most 64 bytes, `null` otherwise.

### MCP requests

The JSON-RPC 2.0 messages of the MCP client of the user's agent, one per line on the standard input
of `steno mcp` (`crates/steno-cli/src/mcp.rs`, read with `steno_core::read_bounded_line`). A line of
more than 1 MB (1,048,576 bytes) is answered with the error `-32600` and `id` `null`, and the next
line is read; a line that is not JSON in UTF-8 is answered with `-32700`. A batch (a JSON array) is
answered with a single `-32600` error and `id` `null`: MCP 2025-06-18 has no batches. A response from
the client (`result` or `error`, no `method`) gets no answer, like a notification; a message with an
`id` but no `method` string is answered with `-32600`. An unknown method is answered with
`-32601`. `initialize` answers the `protocolVersion` the client asks for when the server implements
it (only `2025-06-18`), `2025-06-18` otherwise. A `tools/call` whose `params` is missing or not an object, whose `name` is missing, not a
string or not one of the tools of `tools/list`, or whose `arguments` is present and neither an object
nor `null` (absent or `null`: no arguments) is answered with the JSON-RPC error `-32602` (invalid
params), not a tool result. A failure inside a known tool (a missing or invalid argument, an unknown
or confidential meeting) is a tool result with `isError: true`. A successful tool result carries its
value as JSON text in `content` and in `structuredContent`, which is always an object: a list comes
under a key (`{"actions": […]}`, `{"decisions": […]}`, `{"projects": […]}`). Each string argument of a tool call
is at most 2,000 characters, refused beyond (the call answers an error, `isError: true`), and is read
on a single line (`steno_core::checked_line`). Unknown arguments are ignored. The `from_ts` and
`to_ts` of `get_transcript` are RFC 3339 timestamps with an offset; one that is given (not absent,
`null` or empty) but does not parse is a tool error, never dropped.

A successful tool result's `content` holds its value as compact JSON (also in `structuredContent`).
`get_transcript` answers one page of segments: `offset` (default 0) and `limit` (default 150, at
most 500, a larger one is lowered to 500; 0 is refused) are non-negative integers (a string of
digits is accepted); the result carries `total` (segments in the window) and `next_offset`, the
`offset` of the next page, `null` on the last one.

`list_actions` and `list_decisions` answer one page, most recent meeting first (open actions
before done ones): `{"actions": […], "next_offset"}` / `{"decisions": […], "next_offset"}`.
`offset` (default 0) and `limit` (default 100, at most 500, a larger one is lowered to 500; 0 is
refused) are non-negative integers (a string of digits is accepted); `next_offset` is the `offset`
of the next page, `null` on the last one. Confidential meetings are left out before the page is
cut. `list_actions` also takes `from` / `to`, ISO dates of the meeting (included).

`list_extracts` answers the user's extracts (#947) one page at a time, as `list_actions`:
`{"extracts": […], "next_offset"}`, each `{id, meeting_id, meeting_title, meeting_started_at,
project_id, t0, t1, title, created_at, sentences: [{ts, speaker, text}]}` (`speaker`: the name given
to the speaker, else its label; never an aside sentence or an echo), newest meeting first. Optional
`meeting_id` (an unknown or confidential meeting: « réunion introuvable », the same answer for both)
and `project` (as the other tools). Confidential meetings are left out.

### Policy file

The read-only policy reaches the agent's hook in three steps, each read with a bound.

**The user's `policy.toml`** (in the data folder, optional), which adjusts `agent/policy.toml`
(`crates/steno-core/src/policy/mod.rs`, `PolicyFile::load`, read before each agent run): at most
256 KB, read with `inbound::bytes` whatever size the file system reports, UTF-8 TOML. Refused as a
whole, the built-in policy then applying, with a line in steno.log giving the reason: a file over
256 KB or not in UTF-8; invalid TOML; an unknown key (unlike most inputs: a typo must never leave a
key out silently) or a value of the wrong type; a list of more than 1,000 entries; an entry that is
empty or only white space (an empty command would match every command), longer than 200
characters, or that holds a control character or a Unicode line or paragraph separator; a command
(`allowed_commands`, `pipe_commands`) with a character other than letters, digits, spaces and
`- _ . / : = + @` (commands are also written into the agent's own permission rules,
`Bash(<command> *)`). Never read in part. No format version: an unknown key refuses the file, so a
key a later Sténo adds is refused by an older one. What a valid file can change: the built-in MCP
write denials always apply, and `builtin_read_tools`, `allowed_tool_exceptions`,
`read_tool_verbs` and `read_tool_names` only narrow. An MCP tool runs only when its name is
recognized as a read ([adapters](adapters.md)). A missing file is the built-in policy, without a log line.

**The policy file of a run**: written by the core for each agent run (JSON, readable by its user
only, in the run's folder), and read by `steno policy-hook <file>` on each tool call (`ReadOnlyPolicy::read_from`):
at most 8 MB. Unknown fields are ignored (it is written by the same Sténo). A file that is missing,
over 8 MB or not valid JSON refuses the tool call (exit code 2).

**The tool call** the agent's CLI writes on the hook's standard input
(`crates/steno-core/src/policy/hook.rs`): at most 4 MB, read with `inbound::bytes`; over it, or
unreadable, the call is refused. Bytes that are not UTF-8 are replaced by U+FFFD, then the call must
be a JSON object; anything else is refused. When in doubt, the hook refuses: an internal error or a
panic is a refusal too.
