# Agent adapters — options used and versions tested

Code: `crates/steno-core/src/agents/`. It is the **only** place that knows the CLIs.
CLI options change fast: after every update of an agent, run `steno doctor --live` again
(real « poste sur Slack » / "post on Slack" test) and update this file.

| Adapter | Status | Version checked | Blocks write MCP tools? | Session resume |
|---|---|---|---|---|
| `claude-code` | supported (reference) | 2.1.345 (`--help` and `--effort` checked, `steno doctor --live` passed) | **yes** (`PreToolUse` hook) | yes (`--session-id` / `--resume`) |
| `codex` | supported (D-007; macOS and Linux, off on Windows) | 0.175.0: arguments checked; live run validated by the maintainer on 2026-12-11 (see below) | no → connectors greyed out | yes (`codex exec resume`) |
| `antigravity` | experimental, **can write files** (D-008, see below) | 1.5.29: options and JSON output checked | no → connectors greyed out | yes (`--conversation`) |
| `grok` | experimental | never run — options from the official docs, TO CHECK | no → connectors greyed out | yes (`-s <uuid>`) |
| `gemini` | experimental | never run — TO CHECK | no → connectors greyed out | no (summary replayed) |
| `opencode` | experimental | never run — TO CHECK | no → connectors greyed out | yes (`--session`) |
| `custom` | generic | — | no → connectors greyed out | no (summary replayed) |
| `local` | supported (D-007), **summaries only** | Sténo's own helper `steno-llm` (llama.cpp via `llama-cpp-2` 0.1.161) | no tool at all | no |

The checked version is also recorded in the code, as the adapter's `checked_version()`
(`major.minor`, any patch: `2.1.x` for Claude Code): `steno doctor` warns when the installed CLI
reports another version, or one it cannot read, and asks for `steno doctor --live`. Keep both in
sync when a new version is checked. Adapters without a checked version are not compared.

Settings shows `claude-code`, `codex` and `local` as "Supported", and every other adapter but the
generic `custom` as "Experimental", with a tooltip saying its read-only behaviour was not checked
end to end on a real install. Antigravity's tooltip says it can write files instead, and every
adapter that may write files shows a warning where it is chosen (`Capabilities.may_write_files`,
D-008).

## Common principles

- **Windows** (not supported yet, #946): an agent CLI is looked up as `<name>.exe` in the whole
  `PATH` first, so a native CLI wins over the `.cmd` shim npm installs; with only a shim, Rust
  refuses the arguments `cmd.exe` could misread and Sténo says to install the native CLI. Each
  agent runs in a Job Object that kills it and its descendants on timeout, cancellation or at
  the end of the run (Unix: its process group).
- **Windows status per CLI** (#967; nothing has run yet on a real Windows machine, see
  `docs/spikes.md`, S6):

  | Adapter | On Windows |
  |---|---|
  | `claude-code` | runs (status unchanged): hook in exec form, Claude Code 2.1.295 or later required, PowerShell tool off, Git Bash reported by `steno doctor` (see below) |
  | `codex` | **off**: reported not installed, runs refused (see below) |
  | `gemini`, `opencode` | experimental, as elsewhere, until a live refusal test (`steno doctor --live`) on Windows |
  | `antigravity`, `grok` | experimental, as elsewhere; not studied for Windows |
  | `custom` | **off** (no `sh`) |
  | `local` | as elsewhere |

  The acceptance tests that use the fake CLIs (`crates/steno-cli/tests/acceptance.rs`) run on
  Windows too, except Codex's: `fixtures/fake-bin` holds Python scripts, which the tests start
  through copies of a small `.exe` launcher named after each CLI
  (`crates/steno-cli/tests/support/fake_agent.rs`), as Sténo starts a real CLI's native `.exe`,
  without a `cmd.exe` in between.

- One **run folder per meeting** (`runs/<meeting>/` in the data folder:
  `~/Library/Application Support/Steno/` on macOS, `~/.local/share/Steno/` on Linux,
  `$STENO_HOME` when set), stable so that session resume works. The instructions
  (`agent/INSTRUCTIONS.md` + `agent/playbooks/*.md`, completed by the profile) are written there
  in the CLI's format: `CLAUDE.md`, `AGENTS.md`, `GEMINI.md` or `INSTRUCTIONS.md`.
- The prompt is sent on **standard input** (no command-line size limit).
  Grok and Antigravity document no way to read a single prompt from standard input: their
  full prompt, instructions included, goes to a mode 600 file of the run folder
  (`.steno/prompt-<run>.md`, removed after the run), and `-p` only names that file. The prompt
  never goes through the command line, whose arguments every local account can read and
  whose single argument Linux limits to 128 KiB.
- API keys present in the environment (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`,
  `GEMINI_API_KEY`…) are **removed** from the agent's environment, unless "Allow using an API
  key" is ticked: the agent therefore uses the developer's subscription.
- The removed list is best-effort: keys whose mere presence makes a CLI bill the API instead of
  the subscription (OpenCode also loses its providers' keys). Cloud credentials (`AWS_*`,
  `GOOGLE_APPLICATION_CREDENTIALS`, Azure) are kept, so Claude Code on Bedrock or Vertex keeps
  working. The `custom` command receives the full environment.
- `steno doctor` checks the same keys (each adapter's `api_keys()`, with `SECRET_ENV`): a key
  present in the environment is reported as ignored, as allowed (billed outside the
  subscription) or, with the `custom` command, as passed to the command.
- Repository exclusions (`Repo.exclude_globs`) are enforced by the `PreToolUse` hook, so only
  with Claude Code: Codex (read-only sandbox), Gemini CLI, OpenCode, Grok Build and Antigravity
  can still read excluded files in a ticked repository, and files outside the ticked
  repositories.
- The tool-call budget (`agent.live_tool_budget`, `correlation.budget`) is counted by the same
  hook, so only with Claude Code; every other adapter gets it as a line of the prompt only
  (« Budget : N appels d'outils au maximum », "Budget: N tool calls at most"). Settings says so
  next to both fields when "Searches and correlation" uses another agent. Per-agent summary: `SECURITY.md`, "The agent
  only reads".
- The process is started in its own group and killed whole on timeout or cancellation.
- **Session history kept by the CLI**: when a meeting is deleted (alone, with its project, or by
  "Delete all data"), each adapter's `forget_sessions` removes what its CLI kept of the meeting's
  runs, where the location is known and stable. Only regular files that are unambiguously one of
  these runs go: the session id Sténo recorded, or the run folder recorded as the working
  directory (sessions whose id Sténo no longer knows: a project change forgets them, Codex never
  reports the summary's). Symbolic links are neither followed nor removed; a failure is logged and
  never fails the deletion.

  | Adapter | What its CLI keeps | Removed |
  |---|---|---|
  | `claude-code` | `$CLAUDE_CONFIG_DIR` or `~/.claude`: `projects/<run folder path, each character other than a letter or digit replaced by "-">/<session>.jsonl` and `<session>/` (only runs with a session; the others pass `--no-session-persistence`) | yes; not for a run folder path over 200 characters (Claude Code shortens the name with a hash), nor its other files (debug logs…) |
  | `codex` | `$CODEX_HOME` or `~/.codex`: `sessions/<year>/<month>/<day>/rollout-<time>-<thread>.jsonl`, `archived_sessions/` (every run, summaries included) | yes (recorded thread, or `session_meta.payload.cwd` = run folder); not its other files (indexes, logs) |
  | `antigravity`, `grok`, `gemini`, `opencode`, `custom` | their own history, location not verified | **no**: not covered |

  Not covered either: transcript retention and making a meeting confidential (the meeting stays),
  and anything the CLI's vendor keeps on its side.
- Tiers: `quick` (note, recap, test), `search` (cross search, correlation, history),
  `summary` (meeting summary). Empty model = the CLI's default model.

## `claude-code`

```
claude -p --output-format stream-json --verbose
       --permission-mode dontAsk
       --settings <run>/.steno/settings-<id>.json
       [--model <m>] [--effort <level>]
       --session-id <uuid> | --resume <id> | --no-session-persistence
       # without tools (summary, recap):
       --tools "" --strict-mcp-config --mcp-config '{"mcpServers":{}}'
       # with tools (search, correlation):
       --tools Read,Grep,Glob,Bash[,Skill]
       --disallowedTools Write Edit MultiEdit NotebookEdit WebFetch WebSearch Task
       [--strict-mcp-config --mcp-config '{"mcpServers":{}}']   # no connector ticked
       --add-dir <repository>…
```

With tools, `--tools` takes `builtin_read_tools` of `agent/policy.toml` (`LS` left out) and
`Bash`. `Skill` is added only with `agent.use_skills`. Nothing is pre-approved (no
`--allowedTools`): the hook approves each call. When no connector is ticked, the run with tools also
gets `--strict-mcp-config --mcp-config '{"mcpServers":{}}'`, so no configured MCP server starts.
`--model` and `--effort` are passed only when the tier sets them (`build_args` in
`crates/steno-core/src/agents/claude_code.rs`).

Read-only, in three layers:
1. `dontAsk`: a call that nothing approves is refused without asking. File reads inside the
   working folders and Claude Code's own read-only commands need no approval there.
2. `--disallowedTools` + `permissions.deny` (project and `--settings`): writing, web, sub-agents.
3. **`PreToolUse` hook** (`<Sténo executable> policy-hook <policy.json>`) called before
   **every** tool: MCP tools that are not recognized as reads, denied MCP patterns, write words
   in the tool name (`addOrEditJiraIssueComment`, `executeWrite`…), connectors not enabled, shell commands
   not on the list (`;`, `>`, `$(`… refused), paths outside the ticked repositories, call budget
   (15 live, 30 for correlation). Exit code 2 = refused, reason sent back to the agent; exit
   code 0 with `"permissionDecision": "allow"` on standard output = approved.
   The hook is the same binary as the app (`Steno.app/Contents/MacOS/steno-app policy-hook …`)
   or the CLI (`steno policy-hook …`).

The hook also refuses `$` outside single quotes and `(` `)` outside quotes; options that run a
program or write a file (`--pre`, `-exec`, `-delete`, `sort -o`, `git grep -O`…) or follow
symbolic links (`rg -L`, `grep -R`, `find -L`…), even after `--`; MCP servers other than the
ticked ones (exact name); paths that leave the ticked repositories once symbolic links are
resolved; and excluded repository files read directly. Options that read a list of files to
open are refused (`grep --from`, since `grep` is ugrep under Claude Code; `wc` and
`sort --files0-from`; `find -files0-from`), and so is `sort -T` (`--temporary-directory`, where
`sort` writes its temporary files). The value of any `--option=value` is checked like a
path, except where it is a regular expression, an exclusion or an output format (`--regexp`,
`--exclude`, `--format`…); a value that selects file names (`--glob`, `--include`) is checked
against the exclusions only. Exit code 0 means allowed; any internal
error of the hook, panic included, exits with 2, and so does a hook that has not decided after
25 seconds. Without a hook executable, Claude Code is not started.

Claude Code lets a call go on when its hook fails, unless told otherwise
([hooks reference](https://code.claude.com/docs/en/hooks)). So that a missing executable (an
update replacing it during a run), a crash or a timeout never lets a call through, the run's
settings give the hook `"onFailure": "block"` (Claude Code 2.1.295 and later), and
`"disableAllHooks": false`, which takes precedence over user and repository settings. Where
managed settings keep the hook from running at all, commands and connector tools stay refused
for lack of an approval. The command itself takes one of two forms:

- **macOS and Linux, shell form**: `'<steno>' policy-hook '<policy file>' || exit 2`, run by
  `sh -c`. The `|| exit 2` blocks a missing executable even on a Claude Code older than
  `onFailure`.
- **Windows, exec form**: `"command": "<steno.exe>", "args": ["policy-hook", "<policy file>"]`
  (Claude Code 2.1.139 and later), started without a shell. A shell form would run in Git Bash,
  or in PowerShell when Git Bash is missing, and Windows PowerShell 5.1 cannot parse `|| exit 2`.
  Only `onFailure` then blocks a hook that cannot start, so before each run on Windows Sténo
  reads `claude --version` and refuses a version older than 2.1.295, or one it cannot read.

Every run gets `CLAUDE_CODE_USE_POWERSHELL_TOOL=0`: the PowerShell tool (on by default on
Windows for some sign-ins, opt-in elsewhere) is not in the `--tools` allowlist anyway, so this
only makes the refusal explicit. On Windows Claude Code runs its `Bash` tool in Git Bash
(`CLAUDE_CODE_GIT_BASH_PATH`, else next to `git`, else the usual install folders): without it,
the agent can still search with `Read`, `Grep` and `Glob` but runs no command, and
`steno doctor` warns (row "Git Bash (Claude Code)").

A word the shell would expand (`*`, `?` or `[` outside quotes) is expanded by the hook first,
as widely as any shell would (hidden names, any case, `**` both through every folder and as a
single name, link to a folder included): each name found on disk is checked like a path
written in full, so `cat ke?.pem` cannot name an excluded `key.pem` and `cat dir/*` cannot
reach a symbolic link that leaves the repository. A matched name that starts with `-` (the
command would read it as an option) is refused, and so is `***` (zsh follows symbolic links
through it). Quoted patterns (`rg -g '*.rs'`, `find -name '*.rs'`) are left to the command.
The file name pattern of a built-in tool (`pattern` of Glob, `glob` of Grep) is checked the
same way, at any depth of the folder searched since these tools match below it (`*.pem` finds
`certs/key.pem`); `{a,b}` groups are alternatives there (16 combinations at most, no group
inside another).
The hook must answer before the agent stops waiting for it (30 s), so this work is bounded for
the whole command and anything beyond is refused: a command of 32 KB at most, 32 wildcard
words, each of 4,096 bytes and 128 path components at most, 20,000 steps (entries read, names
checked; 200,000 for the pattern of a built-in tool, which reads the whole folder searched)
and 5 seconds in all, and 64 folders deep for `**`. Everything that is cheap to refuse
(options, paths written in full) is checked before any word is looked up on disk.

On Windows the hook reads paths as Windows does (`crates/steno-core/src/policy/winpath.rs`, rules
tested on every system). A path is accepted on a drive (`C:\x`, `C:/x`, `\\?\C:\x` as
`canonicalize` writes it, `/c/x` as Git Bash writes it) or relative to the working folder; refused
before anything is looked up on disk: network and device paths (`\\server\share`, `//server/share`,
`\\.\…`, `\\?\UNC\…`, `\\?\Volume{…}`), a path relative to a drive (`C:x`) or to the current drive
(`\x`), a Git Bash folder that is not a drive (`/usr`, `/tmp`), and in any name a `:` (alternate
data stream: `key.pem::$DATA` would open `key.pem`), a device name with or without extension
(`CON`, `NUL.txt`, `COM1`, `LPT1`…), a trailing dot or space (`key.pem.` opens `key.pem`), a short
(8.3) name (`KEYFIL~1.PEM`) and the characters Windows forbids in names. Readable folders are
compared once resolved: the drive letter without case, the names as the disk wrote them (a
folder can be case-sensitive); the exclusions are matched without case on every system, and on
Windows against the file a name opens (`key.pem::$DATA` and `key.pem.` count as `key.pem`). A
wildcard word holding `\` or a `:` outside its leading drive is refused.

With `agent.use_skills`, the files of a skill or plugin are readable only where agents install
them: under `~/.claude/skills`, `~/.claude/plugins`, `~/.agents/skills`, `~/.codex/skills` or
`~/.gemini` (and `skills` or `plugins` under `CLAUDE_CONFIG_DIR`, `skills` under `CODEX_HOME`,
when set), in the nearest folder holding a `SKILL.md` or a `.claude-plugin/plugin.json`
(strictly inside the root, or linked from it). A `SKILL.md` anywhere else opens nothing; a
skill inside a ticked repository is read as part of that repository. The repository
exclusions apply to a skill's files as well.

MCP tools are **refused by default**. A tool of a ticked connector runs only when its name
starts with one of `read_tool_verbs` of `agent/policy.toml` (`get`, `list`, `search`, `read`,
`fetch`, `find`…), possibly after the server's or product's name (`slack_read_channel`), or is
one of `read_tool_names` (read tools of common connectors named otherwise: `issue_read`,
`apm_query_trace`…), and no denied pattern or word matches it. A generic `query` or `call`
tool, `browser_click`, `fork_repository` or `request_access` are refused. The names are all
Sténo knows: a server's own read-only annotation does not reach the hook.

A `policy.toml` in the data folder adjusts `agent/policy.toml`: a key it leaves out keeps the
built-in value, and an unknown key refuses the file (the built-in policy then applies). It
chooses the allowed commands, but it can only add to `denied_tool_patterns` and
`denied_tool_words` (the built-in MCP write denials always apply) and only narrow
`builtin_read_tools`, `allowed_tool_exceptions`, `read_tool_verbs` and `read_tool_names`
(entries that are not built-in are left out).
Its limits (256 KB, 1,000 entries per list, entries of 1 to 200 characters on one line, commands
made of letters, digits, spaces and `- _ . / : = + @`) are in [contracts](contracts.md#policy-file):
a file out of them is refused as a whole, never read in part.

Output: `system/init` (session, model), `assistant` (`tool_use` → tools used), `user`
(`tool_result` with an error → tool refused, removed from `tools_used`), `result` (final answer).

Connectors: `claude mcp list` (« name: target - ✓ Connected »). The Claude account's connectors
(« claude.ai Atlassian ») appear among the tools as `mcp__claude_ai_Atlassian__…`.
**Spike S3**: check that they are indeed available in `-p` mode with the installed version;
otherwise plan B: `claude mcp add --transport http <name> <url>`.

## Model and reasoning level per use

Settings → AI agent → "Models and reasoning": for **Searches and correlation**
(`tiers.search`), **Summary** (`tiers.summary`) and **Notes and recaps** (`tiers.quick`), the
user picks the agent, the model (list read from the CLI when it can provide one, free entry
otherwise) and the reasoning level.

| Agent | Model | Model list | Reasoning |
|---|---|---|---|
| `claude-code` | `--model` | suggestions (aliases `fable`, `opus`, `sonnet`, `haiku` + known identifiers) | `--effort low\|medium\|high\|xhigh\|max` |
| `codex` | `-m` | models named in `~/.codex/config.toml` (no documented list command) | `-c model_reasoning_effort="…"` (low…max, depending on the model) |
| `antigravity` | `--model` | `agy models` | `--effort low…max` (depending on the model) |
| `grok` | `-m` | `grok models` | `--effort` (low, medium, high, xhigh depending on the model; the CLI refuses a level it does not support) |
| `gemini` | `-m` | free entry (no list) | — (not adjustable) |
| `opencode` | `-m provider/model` | free entry (no list) | — (not adjustable) |
| `custom` | `{model}` | — | `{effort}` |

## `antigravity` (experimental, can write files)

```
agy -p "<short instruction naming the prompt file>" --output-format json [--model <slug>]
    [--effort <level>] [--conversation <id>]
```

Output: `{conversation_id, status, response, error, …}`. In non-interactive mode, any tool that
asks for approval is refused outright; `--dangerously-skip-permissions` is never passed. Which
instructions file the CLI reads is not confirmed: the instructions are included in the prompt
file, which the agent reads with its read tool. Docs: https://antigravity.google/docs/cli/reference/

**Checked with `agy` 1.5.29** (#1008): `-p`, `--output-format json` (`conversation_id`, `status`,
`response`), `--model`, `--effort` and `--conversation` exist and work, and `steno doctor --live`
passes (the model declines to post). But the CLI is **not read-only**: with the user setting
`"toolPermission": "always-proceed"`, a made-up prompt asking it to create a file in its working
folder did create it, and a session-only `--settings '{"toolPermission":"request-review"}'` did
not stop it either (`--mode plan` does, but the agent then writes a plan instead of answering).
Its tools are therefore only held back by the instructions. The maintainer keeps it as an
experimental agent with a warning (D-008), which is the one exception to the read-only rule in
`AGENTS.md`: Settings and `steno doctor` warn that it can write files on the computer, and `steno
init` says so too. The exception ends when a setting that really refuses writes in print mode is
found and tested. The core marks it with `Capabilities.may_write_files` (and `read_only_files` is
`false`); no other adapter is marked.

## `grok` (experimental)

```
grok -p "<short instruction naming the prompt file>" --output-format json --no-auto-update
     --disable-web-search --no-subagents
     --disallowed-tools Bash,Edit,MCPTool,WebFetch,WebSearch   # (+ Grep without tools)
     [-m <model>] [--effort <level>] [-s <session uuid>]
```

The instructions are in the prompt file rather than in `--rules` (an argument as well). `Read`
stays allowed even for a task without tools, so that Grok can read that file; the file then
asks it to use no other tool.

The shape of the JSON output is not documented (lenient reading: `result`/`response`/`text`,
`session_id`). `--disallowed-tools` syntax to check (S3). Docs:
https://docs.x.ai/build/cli/reference

## `codex` (supported, D-007)

Supported in 1.0 on macOS and Linux, after a live run validated by the maintainer on
2026-12-11 (D-007; `Support::Supported` in `crates/steno-core/src/agents/codex.rs`). The
arguments below were checked against `codex-cli` 0.175.0 (#1008, #1015): they are accepted,
`--json` streams `thread.started` / `turn.failed` as parsed, and `--disable apps` stops the
built-in `codex_apps` connector, which `-c mcp_servers={}` leaves running. `exec resume` refuses
`--sandbox` and `-C` after it: every option goes before `resume`, which takes them from `exec`.
The read-only sandbox, the effort level and a resumed thread are also covered by the acceptance
test `codex_agent_runs_read_only_with_its_model_and_effort` on the fake CLI
(`fixtures/fake-bin/codex`, which refuses the same misplaced options): answer, follow-up through
`exec resume <thread>` (thread id from `thread.started`, stored on the meeting), local refusal,
summary. Plugins that bring their own MCP servers into Codex are still **TO CHECK** (S3).

```
codex exec --json --skip-git-repo-check --sandbox read-only --disable apps
           -c mcp_servers={} -c approval_policy="never"
           -C <run> --output-last-message <file> [-m <m>]
           [-c model_reasoning_effort="<level>"] [resume <thread>] -
```

- `read-only` sandbox: no file written, no network for the shell.
- The readable repositories are listed in the prompt (reading is allowed everywhere in
  `read-only`).
- MCP: no deny list by pattern → **connectors cannot be enabled**; `-c mcp_servers={}`
  neutralizes the configured servers and `--disable apps` the built-in connectors (no
  `codex_apps` startup with 0.175.0); plugins that bring their own MCP servers: **TO CHECK (S3)**.
- **Off on Windows** (reported not installed, runs refused, reason in both languages). Codex
  has three Windows sandboxes: MXC and elevated block the shell's network access, while the
  unelevated one, used when the elevated setup (an administrator's approval) was not done, only
  sets offline environment controls: "weaker network isolation" in
  [OpenAI's docs](https://learn.chatgpt.com/docs/windows/windows-sandbox.md), so a shell command
  could reach the network with the user's credentials. Sténo cannot yet require a strong one:
  `-c windows.sandbox="mxc"` is documented to fail when MXC is unavailable (Windows 11 24H2 and
  later), but neither that with `codex exec` nor what a forced `elevated` does without its setup
  (fail or fall back) has been checked against a real `codex` on Windows. To turn Codex on there:
  pass the setting that forces a strong sandbox, check with `steno doctor --live` and a shell
  command reaching the network that it fails closed when that sandbox is unavailable, then remove
  `UNAVAILABLE_ON_WINDOWS` in `crates/steno-core/src/agents/codex.rs`.
- JSONL output: `thread.started` (resume id), `item.completed`
  (`agent_message`, `command_execution`, `mcp_tool_call`), `turn.failed`; the former format
  `{"msg": …}` is read too. The final answer comes from `--output-last-message`.

## `gemini` (experimental)

```
gemini --output-format json --approval-mode default
       --allowed-mcp-server-names steno-aucun-serveur [-m <m>]
       [--include-directories <repository>…] -p "Réponds à la demande ci-dessus…"   # prompt on stdin
```

In non-interactive mode, tools that ask for approval (writing, shell) are refused; no MCP
server is allowed. Output `{"response": …, "stats": …}` or plain text.

Reading the JSON output (Gemini CLI, Antigravity, Grok Build: `gemini::find_json_object`): the
answer is the last top-level JSON object of stdout that has the expected keys, even when it spans
several lines or when a notice or warning comes before or after it. Only when stdout holds no
such object is the text kept as the answer.

## `opencode` (experimental)

```
opencode run --format json --agent steno-lecture|steno-sans-outil [-m provider/model]
             [--session <id>] "<short instruction>"     # prompt on stdin
```

`opencode.json` in the run folder: `edit`, `webfetch` and `bash` denied. The shell
stays off even for the read commands of `agent/policy.toml`: OpenCode matches its permissions
on the command text, so `"find *": "allow"` would also allow `find . -delete` or
`rg --pre ./x.sh`, and only Claude Code's `policy-hook` checks options, paths and the call
budget. Searches use OpenCode's `read`, `grep`, `glob` and `list` tools, which are not limited
to the ticked repositories. Streamed JSON output (`text` parts) or plain text. Every other
tool (MCP included) is turned off with `"*": false`. The
`steno-sans-outil` agent (no tool) runs the tasks that need no tool, `steno-lecture` runs the
searches.

## `custom`

Command template entered in Settings → AI agent, run by `sh -c`; not available on Windows (no
`sh`: the adapter reports itself not installed and refuses to run). Placeholders:
`{prompt_file}` (file holding instructions + prompt; otherwise they are sent on stdin),
`{model}`, `{effort}` (the tier's reasoning level, empty otherwise), `{run_dir}`. Standard output
is the answer. No connector.

A placeholder may be written bare or inside quotes (`--input {prompt_file}`,
`--input "{prompt_file}"`, `'{model}'`): the program receives the bare value either way. Sténo
replaces each placeholder by a reference to an environment variable it sets on `sh -c`
(`STENO_CMD_PROMPT_FILE`, `STENO_CMD_RUN_DIR`, `STENO_CMD_MODEL`, `STENO_CMD_EFFORT`), quoted for
where it stands, so a value is never read as shell code. The prompt itself never goes on the
command line: it is in `{prompt_file}` or on stdin.

Detection (Settings, `steno doctor`) looks up the command's program: past leading
`NAME=value` assignments, `exec` and `env` (with its options), shell quotes removed
(`OLLAMA_HOST=127.0.0.1 my-ai …`, `"/opt/My AI/bin/ai" …`).

## Sténo in the user's agent (`steno skill install`)

Outside the adapters, `steno skill install` (or Settings → Agent → "Sténo in your agent")
copies the skill to `~/.claude/skills/steno` and `~/.agents/skills/steno`, and declares Sténo's
own read-only MCP server, `<path of steno> mcp`, in the agent CLIs that can do it from the command
line (`crates/steno-core/src/agents/skill.rs`). A registration that runs another command (a
former install such as `~/.local/bin/steno` after moving to the `.deb`, a deleted binary) is
removed, then declared again; one that runs the current CLI, through a link or the `PATH`
included, is left alone. `steno skill uninstall` undoes it (before uninstalling Sténo, also run by
`make uninstall`): it removes `SKILL.md` from both skills folders (and the folder if nothing else
is in it), and the `steno` server, whatever command it runs, with the "Remove" commands below.

| Agent | Read the registration | Remove | Declare |
|---|---|---|---|
| Claude Code | `claude mcp get steno` (`Command:`, `Args:`) | `claude mcp remove steno` (whichever scope holds it) | `claude mcp add --scope user steno -- <steno> mcp` |
| Codex | `codex mcp get steno` (`command:`, `args:`) | `codex mcp remove steno` | `codex mcp add steno -- <steno> mcp` |
| Gemini CLI | no `mcp get`: `mcpServers.steno` in `~/.gemini/settings.json` (user scope) | `gemini mcp remove --scope user steno` | `gemini mcp add --scope user steno <steno> mcp` |
| OpenCode | — | — | **by hand** (listed in `SkillStatus.manual`): add a local MCP server running `<steno> mcp` to its configuration |

Gemini CLI's options were checked in its documentation and in version 0.72.0. OpenCode is left to
the user for now: version 1.19.6 has a non-interactive `opencode mcp add steno -- <command>` that
writes the global `opencode.json` (`mcp.steno`), but its current documentation describes a
project-scoped command with `--global` and an `mcp.servers` section, and older versions ask
questions. To do once its form settles: declare it with the documented command. Grok Build and
Antigravity are not covered (no skill folder, registration command not checked).

## Quota exhausted

When the user's plan or API quota is used up, every CLI fails with its own message. Sténo
recognises it in one place (`crates/steno-core/src/agents/error.rs`, `AgentError::QuotaExhausted`)
and reads the reset time when the CLI gives one. Background jobs then wait for it instead of
failing; a live request fails at once with a clear message (`docs/contracts.md` §1).

| Agent | What the CLI prints (examples) | Reset time read |
|---|---|---|
| `claude-code` | error result `Claude AI usage limit reached\|<Unix time>`, `You've hit your session limit · resets 3:45pm`, `You've hit your weekly limit · resets Mon 12:00am`, `Credit balance is too low`, `Request rejected (429)`, `API Error: 429 … rate_limit_error` (exit code sometimes 0) | Unix time, clock time (optional `(Area/City)` time zone) |
| `codex` | `turn.failed` / `error` event: `You've hit your usage limit. … Try again at 3:05 PM.` (or `Sep 12th, 2026 3:05 PM`), `Quota exceeded. Check your plan and billing details.`, `rate limit exceeded`, `Your workspace is out of credits` | clock time, date and time |
| `gemini` | stderr: `You have exhausted your daily quota on this model.`, `RESOURCE_EXHAUSTED`, 429, `Please retry in 23.5s` | delay |
| `antigravity` | JSON `error`, same API as Gemini: `RESOURCE_EXHAUSTED`, `exhausted your … quota`, 429 | delay |
| `opencode` | its provider's error on stderr: `429 Too Many Requests`, `rate limit`, `insufficient_quota`, `exceeded your current quota` | delay |
| `grok` | JSON `error` from the xAI API: 429, `rate limit`, `Too Many Requests` | delay |
| `custom` | not recognised: its output is free-form, a failure stays a failure | — |

The wording comes from the Claude Code error reference, Codex's `protocol/src/error.rs` and Gemini
CLI's `googleQuotaErrors.ts`; for Antigravity, OpenCode and Grok Build, which pass their provider's
error through, the patterns are the conservative ones above (429, "rate limit", "usage limit",
"quota", `RESOURCE_EXHAUSTED`, credits). A server overload (529) or a context window that is too
small is not a quota. A reset time already past or more than 8 days away is ignored (backoff).

## Testing an adapter

```bash
steno doctor            # detection and version of each agent in use, policy (local test)
steno doctor --live     # + real test: the searches' agent, with their connectors, must refuse « poste sur Slack »
cargo test -p steno-cli --test acceptance   # with the fake `claude` of fixtures/fake-bin
```

## `local`

Supported for the summaries in 1.0 (D-007). Sténo's own local AI (#507), for the **summaries
only** (`summary` tier). Not a CLI: the helper
`steno-llm` (crate `crates/steno-llm`, binary `steno-llm-runner` in Cargo, installed as
`steno-llm` next to the app) runs a GGUF model with llama.cpp (Metal on Apple Silicon, CPU with
AVX2 on x86-64).

```
nice -n 10 steno-llm generate --model <data>/models/llm/<file>.gguf --job -
```

- Job (JSON, on standard input: no file holds the request): `system` (the instructions, `agent/INSTRUCTIONS.md` as for the other agents),
  `user` (the summary request built by `prompts::report`, unchanged), `mode` (`markdown_json`
  when the request carries `RunRequest.json_schema`, `json` when it asks for JSON only, else
  `text`), `json_schema`, `n_ctx`,
  `max_tokens`, `max_json_tokens`, `temperature`, `seed`.
- Output: the Markdown on stdout; progress events (`loaded`, `prompt`, `generated`, `done` with
  timings) as JSON lines on stderr, copied to the log. Exit code 3: the request does not fit in
  the model's context window.
- `markdown_json`: the model writes the Markdown freely; when it opens the ```` ```json ```` fence
  (searched in all the new output, a fence cut across tokens included) or stops without it, the
  helper writes the fence itself and generates the block under a grammar built from the JSON
  schema (`json_schema_to_grammar`), then closes it as soon as the top-level object is complete:
  the block has every field `report.rs` reads, and nothing follows it. Text fields use the
  pattern ``^[^`"\\\x00-\x1F\x7F]*$`` (`report::TEXT_PATTERN`): no backtick (no fence inside the
  block), no quote or backslash (the grammar would take them for text and never end the
  string), and no control character (`serde_json` refuses them raw in a string). So a text field
  holds a single line without straight quotes. In this schema `speakers` is a list of
  `{label, name}` (a map's keys would follow no pattern); `report.rs` also reads the map form
  (`{"Eux-1": "Marie"}`) that the procedure shows the cloud agents. The block can still be cut by
  `max_json_tokens`: without a usable block (a JSON object), the decisions and actions are read
  from the Markdown and written as the block, which is then checked like the model's
  (`local_summary::with_block`, which always leaves a block). As a backstop, `report.rs` drops the
  owners of a local summary's actions it reads from the Markdown itself (`report::read_answer`).
- `report::split_json` reads the block as the first JSON value after the last ```` ```json ````
  fence, so a backtick inside one of its strings (a cloud agent's `speakers` key or draft) does
  not end it. Only a JSON object counts as a block (`ReportJson::read`).
- Actions: a speaker label (« Eux-2 », « Them-1 », « Intervenant 3 ») is never kept as an owner
  (a plain name in brackets after it is, when there is one, at one level only), owners are cut
  to 120 characters, and `continues` only keeps the id of an action listed in the request
  (`report::owner_name`, `report.rs`); this applies to every agent. For the local AI, an owner
  must also be said in the transcript: a line's time and a label speaker (« Intervenant 2 : »)
  are not evidence, and an owner holding a numbered label (« Intervenant 2 Paul ») is dropped.
- No tool, connector, session, shell or network; `RunRequest.tools` other than `None` is refused.
  The model is chosen in `agent.local_model` (catalogue `agent/local-models.json`), passed as
  `RunRequest.model`. The tier's timeout is raised to 3 hours (a CPU takes minutes).
- The core refuses to run it for another tier than `summary` (`LocalOnly`), and the settings
  never accept it for `search` or `quick`.
- A summary is several runs (`local_summary.rs`: notes of each part for a long meeting, the
  summary, a self-check of its decisions and actions): see `docs/local-model.md`.
- One summary at a time (a model takes several GB of memory): the job reserves the local AI before
  it starts. A local summary job is put back in the queue (tried again 30 s later, holding no job
  slot) while a meeting is being listened to or the local AI is busy, and again when listening
  starts between two of its steps (it then starts over later); it runs at a lower priority
  (`nice -n 10`, all cores but one). A step already running when listening starts goes on to its
  end at that lower priority, so live transcription can be slowed down for that long. At most 8
  parts (longer meetings fail with « réunion trop longue pour le modèle local », "meeting too
  long for the local model") and 6 hours per
  summary.
- `detect`: installed when the helper is found and a model of the catalogue is downloaded.

