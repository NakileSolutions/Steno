# Environment variables

Every environment variable Sténo itself reads, in one place. None is needed in normal use: the app
works with none set. The sidecar READMEs keep the details of the audio ones
([`audio/StenoAudio/README.md`](../audio/StenoAudio/README.md),
[`crates/steno-audio-linux/README.md`](../crates/steno-audio-linux/README.md)).

The app passes its own environment on to the programs it starts (audio sidecar, local AI helper,
install script), so a variable set when the app is launched reaches them too. An app started from
the Dock, Finder or a desktop entry may not get the variables of your shell: start it from a
terminal to try one (`/Applications/Steno.app/Contents/MacOS/steno-app` on macOS, `steno-app` on
Linux).

## For users

| Variable | Read by | Default | Effect |
|---|---|---|---|
| `RUST_LOG` | app, CLI | `info` (app), `warn` (CLI) | Log detail (`debug`, `trace`, or per module, e.g. `steno_core=debug`). The app writes to `logs/steno.log` in the data folder; the CLI to stderr. |
| `STENO_AUDIO_DEBUG` | both sidecars | off | Verbose sidecar logs, copied into `steno.log` only when `RUST_LOG` allows `debug`. These lines hold transcript words and call window titles: leave it off before attaching logs to a bug report. macOS: any value turns it on; Linux: `1`. |
| `STENO_HOME` | core (app, CLI), Linux sidecar | unset | Moves everything Sténo keeps: the data folder becomes `$STENO_HOME` (database, backups, logs, run folders, `policy.toml`, `agent/` overrides), the cache (meeting audio) becomes `$STENO_HOME/cache`, and on Linux the speech models (`$STENO_HOME/models`) and `calendars.txt` follow. The macOS sidecar keeps its models where they are (see `STENO_MODELS_DIR`). Used for tests and to keep a separate profile. |
| `STENO_MODELS_DIR` | both sidecars | Linux: `$STENO_HOME/models`, else `~/.local/share/Steno/models` (`%LOCALAPPDATA%\Steno\models` on Windows, shared crate ready, no sidecar yet); macOS: FluidAudio's own cache | Folder of the speech models. |
| `STENO_PRELOAD_MODELS` | both sidecars | off | `1` loads the live transcription model when the sidecar starts instead of at the first `start` (faster first sentence, more memory while idle). |
| `STENO_TAP_MODE` | both sidecars | apps | `global` captures all of the computer's audio output except Sténo, instead of the call apps only (plan B when an app plays its audio through a process Sténo does not recognise). |
| `STENO_VAD` | both sidecars | Silero | `energy` uses an energy-based voice detector instead of Silero. |
| `STENO_AEC` | Linux sidecar | automatic | `0` turns echo cancellation off, `1` forces it on (default: on only when the default output is not a headset). |
| `STENO_EMAIL` | Linux sidecar | GNOME online accounts | Your address(es), comma-separated, to recognise you among a calendar event's attendees. |
| `STENO_CANARY_UNITS` | macOS sidecar | GPU | `ane` loads the end-of-meeting Canary model on the Neural Engine instead of the GPU. Not advised: on the machines tried, loading on the Neural Engine took over 30 minutes. |
| `STENO_SOURCE_DIR` | core | the clone the binary was built from | For a build from source: the clone that Settings → Updates → "Install" moves to the new version and builds again. Must hold `.git` and a `Makefile`. |

## For development and packaging

| Variable | Read by | Default | Effect |
|---|---|---|---|
| `STENO_SIDECAR` | app, `steno serve` | `steno-audio` next to the executable, else on the `PATH` (app); none (`steno serve`) | Command that replaces the audio sidecar, split on spaces, e.g. `steno replay fixtures/daily-45min.jsonl --speed 20` (`make dev`, `make serve`). Read by release builds too. |
| `STENO_SERVE_TOKEN` | `steno serve` | random | API token of the HTTP backend (32 characters at least); used by the end-to-end tests. |
| `STENO_LLM` | core, development builds only | `steno-llm` next to the program | Path of the local AI helper. A release build ignores it. |
| `STENO_LLM_DEBUG` | `steno-llm` | off | Any value keeps llama.cpp's own logs (silenced otherwise). |
| `STENO_SUDO` | `scripts/install.sh` | `sudo` | Command used for `apt` on Linux. "Install" in the app sets it to `pkexec`, which asks for the password graphically. |
| `APP_DIR`, `BIN_DIR` | `scripts/install.sh` | `/Applications`, `~/.local/bin` | Where the macOS install puts `Steno.app` and the `steno` CLI. |
| `STENO_RELEASE_KEY` | `scripts/sign-release.sh` | `git config user.signingkey` | Key that signs a release's `SHA256SUMS` (`RELEASING.md`). |

Test-only variables (`STENO_LLM_TEST_MODEL`, `STENO_EVAL_*`, `STENO_ACCEPTANCE_CHILD`,
`STENO_LOCAL_EVAL_CHILD`) are described in the tests that read them. `STENO_CMD_PROMPT_FILE`,
`STENO_CMD_RUN_DIR`, `STENO_CMD_MODEL` and `STENO_CMD_EFFORT` are not read from your environment:
Sténo sets them for the custom agent command ([`docs/adapters.md`](adapters.md#custom)).

## Variables of other programs

Sténo also reads a few variables that belong to the agent CLIs: `CLAUDE_CONFIG_DIR` and
`CODEX_HOME` (where Claude Code and Codex keep their sessions and skills), and the API keys it
removes from the agent's environment unless allowed (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`,
`GEMINI_API_KEY`…; [`docs/adapters.md`](adapters.md#principe-commun)).
