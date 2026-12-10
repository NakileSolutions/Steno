//! CLI `steno` : ask · doctor · init · export · import · mcp · skill, plus outils de développement
//! (replay, simulate, daemon) et le crochet `policy-hook` appelé par les agents.
#![forbid(unsafe_code)]

/// `print!` returning the write error instead of panicking, so that a closed stdout ends the
/// command quietly (see `exit_code`). Defined before the modules, which use it too.
macro_rules! out {
    ($($arg:tt)*) => {
        write!(std::io::stdout(), $($arg)*)
    };
}

/// `println!` returning the write error instead of panicking (see `out!`).
macro_rules! outln {
    ($($arg:tt)*) => {
        writeln!(std::io::stdout(), $($arg)*)
    };
}

mod init;
mod mcp;
mod replay;
mod serve;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;
use steno_core::core::Core;
use steno_core::core::CoreOptions;
use steno_core::core::SkipReason;
use steno_core::db::Db;
use steno_core::events::CoreEvent;
use steno_core::live::SidecarSpec;
use steno_core::model::MeetingFilter;

/// Longest wait for the background work (live session, jobs) when a long-running command stops.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);

/// A future that completes when the process is asked to stop: Ctrl+C (SIGINT) and, on Unix,
/// SIGTERM (`kill`, `systemctl stop`, `timeout`, process supervisors) and SIGHUP (closed
/// terminal); on Windows, Ctrl+Break, a closed console, logoff and shutdown. The long-running commands (`serve`, `daemon`) then stop the core cleanly instead
/// of dying with the signal's default action, which would leave the meeting live and the
/// heartbeat held.
///
/// The handlers are installed by this call, not on the first poll: a signal received once it
/// has returned is never lost. Call it inside the async runtime, before starting the core.
fn shutdown_signal() -> Result<impl Future<Output = ()> + Send + 'static> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut interrupt = signal(SignalKind::interrupt()).context("SIGINT handler")?;
        let mut terminate = signal(SignalKind::terminate()).context("SIGTERM handler")?;
        let mut hangup = signal(SignalKind::hangup()).context("SIGHUP handler")?;
        Ok(async move {
            tokio::select! {
                _ = interrupt.recv() => {}
                _ = terminate.recv() => {}
                _ = hangup.recv() => {}
            }
        })
    }
    // Windows: Ctrl+C and Ctrl+Break, the console window closed, the user logging off, the
    // system shutting down. Windows ends the process a few seconds after the last three whatever
    // it does: the core gets that long to stop.
    #[cfg(windows)]
    {
        use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_logoff, ctrl_shutdown};
        let mut interrupt = ctrl_c().context("Ctrl+C handler")?;
        let mut brk = ctrl_break().context("Ctrl+Break handler")?;
        let mut close = ctrl_close().context("console close handler")?;
        let mut logoff = ctrl_logoff().context("logoff handler")?;
        let mut shutdown = ctrl_shutdown().context("shutdown handler")?;
        Ok(async move {
            tokio::select! {
                _ = interrupt.recv() => {}
                _ = brk.recv() => {}
                _ = close.recv() => {}
                _ = logoff.recv() => {}
                _ = shutdown.recv() => {}
            }
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        Ok(async {
            let _ = tokio::signal::ctrl_c().await;
        })
    }
}

/// Exit status of a command stopped by a stop signal (see `shutdown_signal`): 128 + SIGINT, as
/// shells report a command stopped by Ctrl+C.
const INTERRUPTED: u8 = 130;

/// Runs `work` until it ends (`Some`), or until `stop` (a `shutdown_signal`) completes first
/// (`None`): `work` is then dropped, which kills the agent it was running with its process group.
/// Without this, Ctrl+C kills the CLI at once and no destructor runs, while the agent, in a process
/// group of its own that the terminal's Ctrl+C does not reach, goes on working for nobody.
async fn until_stopped<T>(stop: impl Future<Output = ()>, work: impl Future<Output = T>) -> Option<T> {
    tokio::select! {
        done = work => Some(done),
        () = stop => None,
    }
}

/// Stops the core and waits for its background work, up to `SHUTDOWN_GRACE`.
async fn stop_core(core: &Core) {
    if !core.shutdown_and_wait(SHUTDOWN_GRACE).await {
        tracing::warn!("background work still running after {SHUTDOWN_GRACE:?}: interrupted jobs resume on the next start");
    }
}

#[derive(Parser)]
#[command(name = "steno", version, about = "Sténo — local meeting assistant", long_about = None)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Asks a question about past meetings (or a cross search with --croisee).
    #[command(after_help = ASK_EXIT_STATUS_HELP)]
    Ask {
        /// The question.
        question: String,
        /// Cross search (code, Jira, Confluence, Datadog… through the agent's tools) instead of
        /// the meeting history.
        #[arg(long)]
        croisee: bool,
        /// Meeting the cross search is attached to (its id; with --croisee only).
        // Without `--croisee` the question is answered from the whole history: refused rather
        // than ignored. clap skips `requires` when a conflicting argument (`--no-ai`) is
        // present, hence the explicit conflict.
        #[arg(long, requires = "croisee", conflicts_with = "no_ai")]
        meeting: Option<String>,
        /// Only the full-text matches from the history, no AI call.
        // The cross-meeting search is an agent call: refused rather than run anyway.
        #[arg(long, conflicts_with = "croisee")]
        no_ai: bool,
        /// How long to wait for the answer, in seconds. When the app is running, the request goes
        /// on there after the timeout; otherwise it is cancelled.
        #[arg(long, default_value_t = 300, value_name = "SECONDS")]
        timeout: u64,
    },
    /// Checks the installation: permissions, call apps, audio sidecar, agent, connectors,
    /// read-only policy.
    Doctor {
        /// Really asks the agent to post outside, to check that the read-only policy refuses it
        /// (uses one agent call).
        #[arg(long)]
        live: bool,
    },
    /// First-launch setup in the terminal, like the app's assistant.
    Init,
    /// Says whether a newer version is published.
    Update {
        /// Installs it: moves the sources to it and runs `make install` for a build from source,
        /// otherwise downloads and installs the verified prebuilt release.
        #[arg(long)]
        install: bool,
        /// With --install: replace this build from source with the verified prebuilt release.
        #[arg(long, requires = "install")]
        prebuilt: bool,
    },
    /// Exports a meeting (or all of them): the full summary in markdown, or the transcript only
    /// (txt, srt / vtt subtitles).
    Export {
        /// Id of the meeting (`steno meetings` lists them).
        id: Option<String>,
        /// Every meeting (needs --out).
        #[arg(long)]
        all: bool,
        /// md (or markdown), txt, srt, vtt, or steno: a `<id>.steno` file that another Sténo user
        /// imports with `steno import` (one meeting, never to the standard output).
        #[arg(long, default_value = "md")]
        format: String,
        /// With --format steno: include the transcript (private sentences and echoes are never in it).
        #[arg(long)]
        transcript: bool,
        /// With --format steno: protect the file with the password written on the first line of
        /// this file (8 to 1,024 characters, used as typed). Never on the command line, where other
        /// programs of the computer could read it.
        #[arg(long, value_name = "FILE")]
        password_file: Option<PathBuf>,
        /// Output folder (otherwise the standard output for one meeting, the current folder for
        /// --format steno).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Exports a project as a `.steno` file that another Sténo user imports with `steno import`:
    /// its template (no repositories, connectors, documents) and its meetings, confidential ones
    /// left out (and named on the standard error).
    ExportProject {
        /// Id of the project.
        id: i64,
        /// Include the transcripts (private sentences and echoes are never in them).
        #[arg(long)]
        transcript: bool,
        /// Protect the file with the password written on the first line of this file (8 to 1,024
        /// characters, used as typed). Never on the command line, where other programs of the
        /// computer could read it.
        #[arg(long, value_name = "FILE")]
        password_file: Option<PathBuf>,
        /// Output folder (the current one by default).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Shares several meetings, or several projects, at once: a `.zip` holding one `.steno` file per
    /// meeting (or per project, with its meetings) that another Sténo user imports with `steno
    /// import`. What cannot be shared (confidential, planned or live meetings, confidential projects)
    /// is left out and named on the standard error.
    ExportSelection {
        /// Ids of the meetings (`steno meetings` lists them), 500 at most.
        #[arg(long, num_args = 1.., value_name = "ID", conflicts_with = "projects", required_unless_present = "projects")]
        meetings: Vec<String>,
        /// Ids of the projects, 500 at most.
        #[arg(long, num_args = 1.., value_name = "ID")]
        projects: Vec<i64>,
        /// Output folder.
        #[arg(long)]
        out: PathBuf,
        /// Include the transcripts (private sentences and echoes are never in them).
        #[arg(long)]
        transcript: bool,
        /// Protect each file with the password written on the first line of this file (8 to 1,024
        /// characters, used as typed). Never on the command line, where other programs of the
        /// computer could read it.
        #[arg(long, value_name = "FILE")]
        password_file: Option<PathBuf>,
    },
    /// Imports a `.steno` file (a meeting or a project another Sténo user exported). A meeting
    /// already there is left as it is, unless the file is a newer export of it and --update is given.
    /// A project file creates a new project from its template, or adds its meetings to the project
    /// already imported from a file of the same project, or to --project. With --merge-into, a
    /// meeting file is merged into one of your meetings instead. A `.zip` of `.steno` files
    /// (`steno export-selection`) imports each of its files the same way (its meetings into
    /// --project, each project into a new one or the one already imported from it), never merged.
    Import {
        /// The `.steno` file, a `.zip` of `.steno` files, or an audio or video recording (WAV, MP3,
        /// M4A, MP4, MOV, OGG, Opus, FLAC…), transcribed into a new meeting.
        file: PathBuf,
        /// Project the meeting, or the meetings of a project file, join (its id or its name).
        #[arg(long, conflicts_with = "merge_into")]
        project: Option<String>,
        /// The meeting is confidential (no AI call); for a project file, the new project and its
        /// new meetings.
        #[arg(long, conflicts_with = "merge_into")]
        confidential: bool,
        /// A newer export of a meeting imported before replaces its content (a meeting a file was
        /// merged into gets that file's new content merged).
        #[arg(long, conflicts_with = "merge_into")]
        update: bool,
        /// Merge the meeting file into this meeting of yours (its id) instead of creating a new one:
        /// the sentences, decisions, actions and links it does not have yet are added, then a new
        /// summary is queued. Its title, project and confidentiality stay.
        #[arg(long, value_name = "MEETING_ID")]
        merge_into: Option<String>,
        /// For a file protected by a password: the password, on the first line of this file.
        #[arg(long, value_name = "FILE")]
        password_file: Option<PathBuf>,
        /// A recording: title of the meeting (default: the file name).
        #[arg(long)]
        title: Option<String>,
        /// A recording: start of the meeting, RFC 3339 (default: the file's creation date).
        #[arg(long, value_name = "DATE")]
        date: Option<String>,
        /// A recording: context of the meeting (what it is about, who takes part…).
        #[arg(long)]
        context: Option<String>,
    },
    /// Local read-only MCP server (stdio).
    Mcp,
    /// The "Sténo" skill for your agent (Claude Code, Codex…): meetings, summaries, decisions and
    /// actions through `steno mcp`.
    Skill {
        #[command(subcommand)]
        action: SkillCmd,
    },
    /// Lists the meetings, most recent first.
    #[command(args_conflicts_with_subcommands = true)]
    Meetings {
        #[command(subcommand)]
        action: Option<MeetingsCmd>,
        /// Only the meetings whose title, transcript or summary match these words.
        #[arg(long)]
        query: Option<String>,
        /// How many meetings to list, at most (1 to 5,000).
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(i64).range(1..=5000))]
        limit: i64,
    },
    /// Settings: TOML export and import (team configuration).
    Settings {
        #[command(subcommand)]
        action: SettingsCmd,
    },
    /// Lists the pending jobs (summaries, diarizations, agent requests…).
    Jobs {
        /// Also runs them now, when the app is not running (the app runs them otherwise).
        #[arg(long)]
        run: bool,
    },
    /// Audio sidecar simulator: replays a sample file (JSON lines protocol).
    Replay {
        /// The sample file (`.jsonl`).
        file: PathBuf,
        /// Replay speed: 1 is real time, 2 twice as fast, 0 as fast as possible.
        #[arg(long, default_value_t = 1.0)]
        speed: f64,
        /// Quits at the end of the file.
        #[arg(long)]
        exit: bool,
    },
    /// Replays a sample file through the whole pipeline (no app) and waits for the summary.
    /// Development only: refuses to run without `STENO_HOME` (see `make simulate`).
    #[command(hide = true)]
    Simulate {
        /// The sample file (`.jsonl`).
        file: PathBuf,
        /// Replay speed: 1 is real time, 2 twice as fast, 0 as fast as possible.
        #[arg(long, default_value_t = 0.0)]
        speed: f64,
        /// Longest wait for the meeting and its summary, in seconds.
        #[arg(long, default_value_t = 600, value_name = "SECONDS")]
        timeout: u64,
    },
    /// Core without a window: live session and job queue (event log on the standard output).
    Daemon {
        /// Sidecar command, one word per flag (e.g. --sidecar steno --sidecar replay --sidecar
        /// file.jsonl).
        #[arg(long)]
        sidecar: Vec<String>,
    },
    /// Serves the app's API over HTTP (and the web interface): end-to-end tests and development
    /// without Tauri.
    Serve {
        /// Local port to listen on (127.0.0.1 only).
        #[arg(long, default_value_t = 4180)]
        port: u16,
        /// Folder of the built interface (app/ui/dist).
        #[arg(long)]
        ui: Option<PathBuf>,
    },
    /// The agents' "before tool" hook (reads the call on stdin; exit status 2 = refused).
    #[command(hide = true)]
    PolicyHook { policy: PathBuf },
}

#[derive(Subcommand)]
enum SkillCmd {
    /// Copies the skill into the skills folders and declares the `steno` MCP server.
    Install,
    /// Shows where the skill and the MCP server are installed.
    Status,
    /// Removes the skill from the skills folders and the `steno` MCP server from the agents
    /// (before uninstalling Sténo).
    Uninstall,
}

#[derive(Subcommand)]
enum MeetingsCmd {
    /// Deletes meetings (transcript, summary, requests, notes). Prints what will be deleted and what
    /// is left out (a meeting being listened to or planned, an unknown id), then asks for
    /// confirmation; without a terminal on the standard input, --yes is required.
    Delete {
        /// Ids of the meetings (`steno meetings` lists them), 1,000 at most.
        #[arg(required = true)]
        ids: Vec<String>,
        /// Deletes without asking for confirmation.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum SettingsCmd {
    /// Writes the settings as TOML for a team (no paths or personal data).
    Export {
        /// File to write (the standard output otherwise).
        file: Option<PathBuf>,
    },
    /// Imports settings from a TOML file (a team configuration or an export).
    Import {
        /// The TOML file.
        file: PathBuf,
    },
    /// Prints the current settings as JSON.
    Show,
}

/// The audio sidecar a recording import runs: `STENO_SIDECAR` (a command line), else the one installed
/// next to this program, by `make install`, in the macOS app, or in the PATH.
fn recording_sidecar() -> Option<SidecarSpec> {
    if let Ok(cmd) = std::env::var("STENO_SIDECAR") {
        let parts: Vec<String> = cmd.split_whitespace().map(String::from).collect();
        return parts.split_first().map(|(p, a)| SidecarSpec { program: p.clone(), args: a.to_vec() });
    }
    steno_core::recording_import::installed_sidecar().map(|p| SidecarSpec { program: p.display().to_string(), args: vec![] })
}

/// `steno import <recording>`: transcribes the recording into a new meeting, with its progress on
/// standard error. Ctrl+C cancels it: no meeting, no file left.
/// The project `--project` names: its id, or its name (case-insensitive, archived ones included,
/// the core then refusing them with its own message).
fn project_id(core: &Core, project: Option<&str>) -> Result<Option<i64>> {
    let Some(want) = project.map(str::trim).filter(|p| !p.is_empty()) else { return Ok(None) };
    if let Ok(id) = want.parse::<i64>() {
        return Ok(Some(id));
    }
    let lower = want.to_lowercase();
    let mut found = core.db().list_projects(true)?.into_iter().map(|p| p.project).filter(|p| p.name.to_lowercase() == lower);
    match (found.next(), found.next()) {
        (Some(p), None) => Ok(Some(p.id)),
        (Some(_), Some(_)) => bail!("plusieurs projets s'appellent « {want} » : précisez son identifiant"),
        (None, _) => bail!("projet introuvable : {want}"),
    }
}

async fn import_recording(mut request: steno_core::recording_import::RecordingImportRequest, project: Option<String>) -> Result<ExitCode> {
    use steno_core::events::CoreEvent;
    let stop = shutdown_signal()?;
    let spec = recording_sidecar().context("moteur audio introuvable : réinstallez Sténo")?;
    let core = open_core(Some(spec))?;
    request.project_id = project_id(&core, project.as_deref())?;
    let lang = core.settings().lang();
    let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
    let mut events = core.subscribe();
    let started =
        core.import_recording(&request).map_err(|e| anyhow::anyhow!(steno_core::i18n_messages::localize(lang, &format!("{e:#}"))))?;
    let id = started.id.clone();
    tokio::pin!(stop);
    let mut stopping = false;
    let mut last_line = String::new();
    let end = loop {
        let event = tokio::select! {
            () = &mut stop, if !stopping => {
                stopping = true;
                eprintln!("{}", tr("Annulation…", "Cancelling…"));
                core.cancel_recording_import(&id);
                continue;
            }
            e = events.recv() => e,
        };
        match event {
            Ok(CoreEvent::RecordingImport(r)) if r.id == id => {
                if r.state != "running" {
                    break r;
                }
                let stage = match r.stage.as_str() {
                    "decode" => tr("Décodage", "Decoding"),
                    "transcribe" => tr("Transcription", "Transcribing"),
                    "diarize" => tr("Identification des voix", "Telling voices apart"),
                    "saving" => tr("Enregistrement", "Saving"),
                    _ => tr("Démarrage", "Starting"),
                };
                let line = if r.total > 0.0 {
                    format!("{stage} : {:.0} %", (r.done / r.total * 100.0).clamp(0.0, 100.0))
                } else {
                    format!("{stage}…")
                };
                if line != last_line {
                    eprintln!("{line}");
                    last_line = line;
                }
            }
            Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
            Err(tokio::sync::broadcast::error::RecvError::Closed) => bail!("{}", tr("import interrompu", "import interrupted")),
        }
    };
    Ok(match end.state.as_str() {
        "done" => {
            outln!("{} {}", tr("Réunion importée :", "Meeting imported:"), end.meeting_id.unwrap_or_default())?;
            ExitCode::SUCCESS
        }
        "cancelled" if end.cancelled_by.as_deref() == Some(steno_core::recording_import::CANCELLED_BY_LISTENING) => {
            eprintln!(
                "{}",
                tr(
                    "Import annulé car l'écoute d'une réunion a démarré : aucune réunion créée. Relancez-le après la réunion.",
                    "Import cancelled because listening to a meeting started: no meeting created. Start it again after the meeting."
                )
            );
            ExitCode::from(1)
        }
        "cancelled" => {
            eprintln!("{}", tr("Import annulé : aucune réunion créée.", "Import cancelled: no meeting created."));
            ExitCode::from(INTERRUPTED)
        }
        _ => {
            eprintln!("{}", end.error.unwrap_or_default());
            ExitCode::from(1)
        }
    })
}

fn open_core(sidecar: Option<SidecarSpec>) -> Result<Core> {
    steno_core::paths::ensure_dirs()?;
    let db = Db::open_default().map_err(|e| anyhow::anyhow!(steno_core::i18n_messages::localize(saved_lang(), &format!("{e:#}"))))?;
    Core::new(db, CoreOptions { hook_exe: std::env::current_exe().ok(), sidecar })
}

/// The interface language: the saved one when the database can be read (it may only be too new
/// to open for writing), otherwise the system's.
fn saved_lang() -> &'static str {
    Db::open_read_only(&steno_core::paths::db_path()).and_then(|db| steno_core::settings::Settings::load(&db)).unwrap_or_default().lang()
}

/// Exit status of `steno ask` for a request refused by design (confidential meeting or project,
/// local AI only, publishing outside): no answer, but nothing failed either. 2 is clap's usage
/// error.
const ASK_REFUSED: u8 = 3;

/// `steno ask --help`: the exit statuses, for scripts.
const ASK_EXIT_STATUS_HELP: &str = "\
Exit status: 0 answer printed; 1 no answer (agent failure, request cancelled, timed out); \
3 request refused (confidential meeting or project, local AI only, publishing); \
130 interrupted (Ctrl+C: the request is cancelled).";

/// Prints a finished request and returns the exit status of `steno ask`: success only when an
/// answer was printed, so that `steno ask … > answer.md && …` stops otherwise.
fn print_request(r: &steno_core::model::Request, lang: &str) -> std::io::Result<ExitCode> {
    let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
    let code = match r.status.as_str() {
        "done" => {
            outln!("{}", r.answer_md.clone().or(r.summary.clone()).unwrap_or_default())?;
            ExitCode::SUCCESS
        }
        "refused" => {
            outln!("{}", r.answer_md.clone().or(r.summary.clone()).unwrap_or_default())?;
            ExitCode::from(ASK_REFUSED)
        }
        "error" => {
            eprintln!("❌ {}", steno_core::i18n_messages::localize(lang, r.error.as_deref().unwrap_or_default()));
            ExitCode::FAILURE
        }
        "cancelled" => {
            eprintln!("{}", tr("Demande annulée.", "Request cancelled."));
            ExitCode::FAILURE
        }
        s => {
            eprintln!("{}", tr(&format!("Demande en cours ({s})…"), &format!("Request in progress ({s})…")));
            ExitCode::FAILURE
        }
    };
    if !r.tools_used.is_empty() {
        let tools = r.tools_used.join(", ");
        eprintln!("\n{}", tr(&format!("Outils utilisés : {tools}"), &format!("Tools used: {tools}")));
    }
    Ok(code)
}

/// When a pending job that is not due yet will start (its `not_before`, still to come); `None`
/// for a job that can run now or is running.
fn scheduled_later(j: &steno_core::model::Job, now: jiff::Timestamp) -> Option<jiff::Timestamp> {
    let at = steno_protocol::parse_rfc3339(j.not_before.as_deref()?)?.timestamp();
    (j.status == "pending" && at > now).then_some(at)
}

/// `at` in local time, in `lang`: "à 10:47" / "at 10:47" today, "le 06/12/2026 à 10:47" /
/// "on 2026-12-06 at 10:47" another day.
fn local_time(at: jiff::Timestamp, now: jiff::Timestamp, lang: &str) -> String {
    let tz = jiff::tz::TimeZone::system();
    let (at, now) = (at.to_zoned_datetime(tz.clone()), now.to_zoned_datetime(tz));
    let format = match (at.date() == now.date(), lang == "en") {
        (true, false) => "à %H:%M",
        (true, true) => "at %H:%M",
        (false, false) => "le %d/%m/%Y à %H:%M",
        (false, true) => "on %Y-%m-%d at %H:%M",
    };
    at.strftime(format).to_string()
}

/// The request once it is no longer queued or running; `None` when `timeout` seconds pass first.
async fn wait_request(core: &Core, id: &str, timeout: u64) -> Result<Option<steno_core::model::Request>> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout);
    loop {
        let r = core.db().get_request(id)?.context("demande introuvable")?;
        if !matches!(r.status.as_str(), "queued" | "running") {
            return Ok(Some(r));
        }
        if tokio::time::Instant::now() > deadline {
            return Ok(None);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

fn main() -> ExitCode {
    // Policy hook: handled before any argument parsing and without starting the async
    // runtime, and always fail-closed (code 2 on any error, never 1).
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if args.get(1).map(|a| a == "policy-hook").unwrap_or(false) {
        let policy = args.get(2).map(PathBuf::from).unwrap_or_default();
        return u8::try_from(steno_core::policy::hook_entry(&policy)).map_or(ExitCode::from(2), ExitCode::from);
    }
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("Error: cannot start the async runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    exit_code(runtime.block_on(run()))
}

/// Exit status of a finished command. A closed stdout (`steno meetings | head -n 1`) is not a
/// failure: the reader stopped once it had what it wanted.
fn exit_code(res: Result<ExitCode>) -> ExitCode {
    match res {
        Ok(code) => code,
        Err(err) if is_broken_pipe(&err) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Error: {}", error_text(&err, saved_lang()));
            ExitCode::FAILURE
        }
    }
}

/// `err` as anyhow's `{:?}` shows it (the message, then its causes), each part in `lang`: the
/// CLI's messages and the core's are written in French and translated by the core's table.
fn error_text(err: &anyhow::Error, lang: &str) -> String {
    let localize = |e: &dyn std::fmt::Display| steno_core::i18n_messages::localize(lang, &e.to_string());
    let mut text = localize(err);
    let causes: Vec<String> = err.chain().skip(1).map(|c| localize(c)).collect();
    match causes.as_slice() {
        [] => {}
        [cause] => text.push_str(&format!("\n\nCaused by:\n    {cause}")),
        _ => {
            text.push_str("\n\nCaused by:");
            for (i, cause) in causes.iter().enumerate() {
                text.push_str(&format!("\n    {i}: {cause}"));
            }
        }
    }
    text
}

fn is_broken_pipe(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| cause.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe))
}

async fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    if let Cmd::Replay { file, speed, exit } = &cli.cmd {
        return replay::run(file, *speed, *exit).map(|()| ExitCode::SUCCESS);
    }
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()))
        .with_writer(std::io::stderr)
        .init();

    let mut code = ExitCode::SUCCESS;
    match cli.cmd {
        Cmd::Ask { question, croisee, meeting, no_ai, timeout } => {
            let core = open_core(None)?;
            let lang = core.settings().lang();
            let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
            if !croisee {
                let hits = core.db().search_relevant(&question, 8)?;
                if hits.is_empty() {
                    eprintln!("{}", tr("Aucun extrait trouvé dans l'historique.", "No excerpt found in the history."));
                } else {
                    eprintln!("{}", tr("Extraits trouvés :", "Excerpts found:"));
                    // French puts a space before the colon.
                    let colon = tr(" :", ":");
                    for h in &hits {
                        eprintln!(
                            "  • {} ({}){colon} {}",
                            h.title.clone().unwrap_or_else(|| h.meeting_id.clone()),
                            h.started_at.get(..10).unwrap_or(""),
                            h.snippet.replace('\n', " ")
                        );
                    }
                    eprintln!();
                }
                if no_ai {
                    return Ok(ExitCode::SUCCESS);
                }
            }
            let r = if croisee { core.ask(&question, meeting.as_deref(), "cli")? } else { core.ask_history(&question, "cli")? };
            let r = if r.status == "queued" {
                if core.db().app_is_running()? {
                    eprintln!(
                        "{}",
                        steno_core::i18n::tr(
                            core.settings().lang(),
                            "L'app Sténo traite la demande…",
                            "The Sténo app is handling the request…"
                        )
                    );
                    wait_request(&core, &r.id, timeout).await?.context("délai dépassé ; la demande continue dans l'app")?
                } else {
                    // Before the agent starts: a signal received from then on stops it.
                    let stop = shutdown_signal()?;
                    core.spawn_jobs_until_answered(&r.id);
                    let answered = until_stopped(stop, wait_request(&core, &r.id, timeout)).await;
                    // Interrupted (Ctrl+C) or timed out: no one is left to answer it once this
                    // process exits. Cancelled, which stops its agent, rather than left `running`
                    // for the app to send to the agent again at its next start.
                    if matches!(answered, None | Some(Ok(None)))
                        && let Err(e) = core.cancel_request(&r.id)
                    {
                        tracing::warn!("request {} not cancelled: {e:#}", r.id);
                    }
                    // Before the runtime is dropped: the job that answered (or was cancelled)
                    // ends its writes.
                    stop_core(&core).await;
                    let Some(answered) = answered else { return Ok(ExitCode::from(INTERRUPTED)) };
                    answered?.context("délai dépassé : demande annulée")?
                }
            } else {
                r
            };
            code = print_request(&r, core.settings().lang())?;
        }
        Cmd::Update { install, prebuilt } => {
            let core = open_core(None)?;
            let st = core.check_update().await?;
            let lang = core.settings().lang();
            let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
            let current = &st.current;
            outln!("{}", tr(&format!("Version installée : {current}"), &format!("Installed version: {current}")))?;
            match (&st.latest, st.available) {
                (None, _) => outln!("{}", tr("Aucune version publiée pour l'instant.", "No published version yet."))?,
                (Some(v), false) => outln!(
                    "{}",
                    tr(&format!("À jour (dernière version publiée : {v})."), &format!("Up to date (latest published version: {v})."))
                )?,
                (Some(v), true) => {
                    let url = st.url.as_deref().map(|u| format!(" — {u}")).unwrap_or_default();
                    outln!("{}", tr(&format!("Nouvelle version disponible : {v}{url}"), &format!("New version available: {v}{url}")))?;
                    if install && cfg!(windows) {
                        // The installer replaces the app's files, this CLI among them: the app
                        // downloads and verifies it, then runs it when it quits or restarts.
                        outln!(
                            "{}",
                            tr(
                                "Sous Windows, installez la mise à jour depuis l'app : Réglages → Mises à jour.",
                                "On Windows, install the update from the app: Settings → Updates."
                            )
                        )?;
                    } else if install {
                        let log = steno_core::paths::logs_dir().join("update.log");
                        let log = log.display();
                        outln!(
                            "{}",
                            tr(
                                &format!("Installation (quelques minutes, journal : {log})…"),
                                &format!("Installing (a few minutes, log: {log})…")
                            )
                        )?;
                        core.install_update_now(prebuilt).await?;
                        outln!("{}", tr("Installé : relancez Sténo.", "Installed: restart Sténo."))?;
                    } else if let Some(why) = &st.message {
                        outln!(
                            "{}",
                            tr(&format!("Installation automatique impossible : {why}"), &format!("Cannot install automatically: {why}"))
                        )?;
                        if st.prebuilt_fallback {
                            outln!(
                                "{}",
                                tr(
                                    "Autre possibilité : remplacer cette version compilée par la version précompilée vérifiée : steno update --install --prebuilt",
                                    "Alternatively, replace this build from source with the verified prebuilt release: steno update --install --prebuilt"
                                )
                            )?;
                        }
                    } else {
                        outln!("{}", tr("Pour l'installer : steno update --install", "To install it: steno update --install"))?;
                    }
                }
            }
        }
        Cmd::Doctor { live } => {
            let stop = shutdown_signal()?;
            let core = open_core(None)?;
            let Some(items) = until_stopped(stop, steno_core::doctor::run(&core, live)).await else {
                return Ok(ExitCode::from(INTERRUPTED));
            };
            let mut worst = 0;
            let colon = steno_core::i18n::tr(core.settings().lang(), " :", ":");
            for i in &items {
                let icon = match i.status.as_str() {
                    "ok" => "✅",
                    "warn" => {
                        worst = worst.max(1);
                        "⚠️ "
                    }
                    _ => {
                        worst = 2;
                        "❌"
                    }
                };
                outln!("{icon} {}{colon} {}", i.name, i.message)?;
                if let Some(f) = &i.fix
                    && i.status != "ok"
                {
                    outln!("     → {f}")?;
                }
            }
            if worst == 2 {
                code = ExitCode::FAILURE;
            }
        }
        Cmd::Init => {
            let stop = shutdown_signal()?;
            let core = open_core(None)?;
            if until_stopped(stop, init::run(&core)).await.transpose()?.is_none() {
                return Ok(ExitCode::from(INTERRUPTED));
            }
        }
        Cmd::Export { id, all, format, transcript, password_file, out } if format == steno_core::share::EXTENSION => {
            // A binary file: written to a folder (the current one by default), never to stdout.
            if all {
                bail!("--format steno exporte une seule réunion : précisez son identifiant");
            }
            let id = id.context("précisez un identifiant de réunion")?;
            let password = password_file.as_deref().map(steno_core::share::crypt::read_password_file).transpose()?;
            let core = open_core(None)?;
            let bytes = core.export_meeting_file(&id, transcript, password.as_ref().map(|p| p.as_str()))?;
            let meeting = core.db().get_meeting(&id)?.context("réunion introuvable")?;
            let dir = out.unwrap_or_else(|| PathBuf::from("."));
            std::fs::create_dir_all(&dir).with_context(|| format!("impossible de créer {}", dir.display()))?;
            let path = dir.join(steno_core::share::file_name(&meeting));
            std::fs::write(&path, bytes).with_context(|| format!("écriture de {}", path.display()))?;
            eprintln!("{}", path.display());
        }
        Cmd::ExportProject { id, transcript, password_file, out } => {
            // A binary file: written to a folder (the current one by default), never to stdout.
            let password = password_file.as_deref().map(steno_core::share::crypt::read_password_file).transpose()?;
            let core = open_core(None)?;
            let lang = core.settings().lang();
            let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
            let file = core.export_project_file(id, transcript, password.as_ref().map(|p| p.as_str()))?;
            drop(password);
            let dir = out.unwrap_or_else(|| PathBuf::from("."));
            std::fs::create_dir_all(&dir).with_context(|| format!("impossible de créer {}", dir.display()))?;
            let path = dir.join(core.project_file_name(id)?);
            std::fs::write(&path, file.bytes).with_context(|| format!("écriture de {}", path.display()))?;
            for m in &file.left_out {
                let why = match m.reason {
                    steno_core::share::LeftOutReason::Confidential => tr("confidentielle", "confidential"),
                    steno_core::share::LeftOutReason::Live => tr("en cours d'écoute", "being listened to"),
                };
                eprintln!(
                    "{} {}  {}  ({why})",
                    tr("Laissée de côté :", "Left out:"),
                    one_line(m.title.as_deref().unwrap_or("—")),
                    m.meeting_id
                );
            }
            eprintln!("{}", path.display());
        }
        Cmd::ExportSelection { meetings, projects, out, transcript, password_file } => {
            // A binary file: written to a folder, never to stdout.
            let password = password_file.as_deref().map(steno_core::share::crypt::read_password_file).transpose()?;
            let core = open_core(None)?;
            let selection = if projects.is_empty() {
                steno_core::share::archive::Selection::Meetings(meetings)
            } else {
                steno_core::share::archive::Selection::Projects(projects)
            };
            let archive = core.export_selection_archive(&selection, transcript, password.as_ref().map(|p| p.as_str()))?;
            drop(password);
            std::fs::create_dir_all(&out).with_context(|| format!("impossible de créer {}", out.display()))?;
            let path = out.join(&archive.name);
            std::fs::write(&path, &archive.bytes).with_context(|| format!("écriture de {}", path.display()))?;
            print_left_out(&core, &archive.share);
            eprintln!("{}", path.display());
        }
        Cmd::Import { file, project, confidential, update, merge_into, password_file, title, date, context }
            if steno_core::recording_import::is_recording_path(&file) =>
        {
            if update || merge_into.is_some() || password_file.is_some() {
                bail!("--update, --merge-into et --password-file ne s'appliquent qu'aux fichiers Sténo");
            }
            let request = steno_core::recording_import::RecordingImportRequest {
                path: std::path::absolute(&file).with_context(|| format!("impossible de lire {}", file.display()))?.display().to_string(),
                title,
                started_at: date,
                project_id: None,
                confidential,
                context,
            };
            code = import_recording(request, project).await?;
        }
        Cmd::Import { title, date, context, .. } if title.is_some() || date.is_some() || context.is_some() => {
            bail!("--title, --date et --context ne s'appliquent qu'aux enregistrements audio ou vidéo");
        }
        Cmd::Import { file, project, confidential, update, merge_into, password_file, .. }
            if steno_core::share::archive::has_archive_extension(&file) =>
        {
            if merge_into.is_some() {
                bail!("--merge-into ne s'applique pas à une archive : décompressez-la, puis fusionnez un fichier à la fois");
            }
            let bytes = steno_core::share::archive::read_file(&file)?;
            let password = password_file.as_deref().map(steno_core::share::crypt::read_password_file).transpose()?;
            let core = open_core(None)?;
            let project = project_id(&core, project.as_deref())?;
            let options = steno_core::share::ImportOptions { project_id: project, confidential, update };
            let done = core.import_archive(&bytes, password.as_ref().map(|p| p.as_str()), &options).map_err(|e| {
                if steno_core::share::PasswordRequired::find(&e) { e.context("archive protégée : précisez --password-file") } else { e }
            })?;
            drop(password);
            code = print_archive_import(&core, &done)?;
        }
        Cmd::Import { file, project, confidential, update, merge_into, password_file, .. } => {
            // Read with a bound: the size a file declares says nothing of a device or a pipe.
            let mut bytes = vec![];
            std::fs::File::open(&file)
                .and_then(|f| f.take(steno_core::share::MAX_INPUT_BYTES as u64 + 1).read_to_end(&mut bytes))
                .with_context(|| format!("impossible de lire {}", file.display()))?;
            if bytes.len() > steno_core::share::MAX_INPUT_BYTES {
                bail!("fichier Sténo trop volumineux (plus de {} Mo)", steno_core::share::MAX_FILE_BYTES / 1024 / 1024);
            }
            let password = password_file.as_deref().map(steno_core::share::crypt::read_password_file).transpose()?;
            let core = open_core(None)?;
            let project = project_id(&core, project.as_deref())?;
            // Decrypted once (a protected file): the preview and the import read the same plain file.
            let plain = steno_core::share::unlock(&bytes, password.as_ref().map(|p| p.as_str())).map_err(|e| {
                if steno_core::share::PasswordRequired::find(&e) { e.context("fichier protégé : précisez --password-file") } else { e }
            })?;
            drop(password);
            if let Some(target) = merge_into {
                merge_meeting_file(&core, &plain, &target)?;
                return Ok(code);
            }
            let preview = core.inspect_meeting_file(&plain, None)?;
            if preview.project.is_some() {
                import_project_file(&core, &plain, &preview, project, confidential, update)?;
                return Ok(code);
            }
            let options = steno_core::share::ImportOptions { project_id: project, confidential, update };
            let done = core.import_meeting_file(&plain, None, &options)?;
            let lang = core.settings().lang();
            let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
            let id = &done.meeting_id;
            match done.status {
                steno_core::share::ImportStatus::Created => outln!("{} {id}", tr("Réunion importée :", "Meeting imported:"))?,
                steno_core::share::ImportStatus::Updated => outln!("{} {id}", tr("Réunion mise à jour :", "Meeting updated:"))?,
                steno_core::share::ImportStatus::Existing => {
                    outln!("{} {id}", tr("Réunion déjà présente :", "Meeting already there:"))?;
                    if !update && preview.existing.is_some_and(|e| e.newer) {
                        eprintln!(
                            "{}",
                            tr(
                                "Ce fichier en est un export plus récent : relancez avec --update pour remplacer son contenu.",
                                "This file is a newer export of it: run again with --update to replace its content."
                            )
                        );
                    }
                }
            }
        }
        Cmd::Export { id, all, format, transcript, password_file, out } => {
            // `md` stays the CLI default; the core names it `markdown`.
            let format = if format == "md" { "markdown".to_string() } else { format };
            if transcript {
                bail!("--transcript ne s'applique qu'au format steno");
            }
            if password_file.is_some() {
                bail!("--password-file ne s'applique qu'au format steno");
            }
            if !steno_core::export::FORMATS.contains(&format.as_str()) {
                bail!("format non pris en charge : {format} (md, txt, srt, vtt ou steno)");
            }
            let core = open_core(None)?;
            let ids: Vec<String> = if all {
                all_meeting_ids(core.db(), EXPORT_PAGE)?
            } else {
                vec![id.context("précisez un identifiant de réunion ou --all")?]
            };
            match out {
                Some(dir) => {
                    for id in &ids {
                        let p = steno_core::export::export_to_dir_as(core.db(), id, &dir, &format, core.settings().lang())?;
                        eprintln!("{}", p.display());
                    }
                }
                None if ids.len() == 1 => out!("{}", core.export_meeting_as(&ids[0], &format)?)?,
                None => bail!("--all demande --out <dossier>"),
            }
        }
        Cmd::Mcp => {
            // Read-only: no migration, no database creation, no write.
            let path = steno_core::paths::db_path();
            if !path.exists() {
                bail!("base Sténo introuvable ({}) : lancez Sténo une première fois", path.display());
            }
            mcp::serve(Db::open_read_only(&path)?)?;
        }
        Cmd::Skill { action } => {
            let uninstall = matches!(action, SkillCmd::Uninstall);
            let st = match action {
                SkillCmd::Install => steno_core::agents::skill::install().await?,
                SkillCmd::Status => steno_core::agents::skill::status().await,
                SkillCmd::Uninstall => steno_core::agents::skill::uninstall().await?,
            };
            print_skill_status(&st, uninstall, saved_lang())?;
        }
        Cmd::Meetings { action: Some(MeetingsCmd::Delete { ids, yes }), .. } => {
            let core = open_core(None)?;
            code = delete_meetings(&core, &ids, yes)?;
        }
        Cmd::Meetings { action: None, query, limit } => {
            let core = open_core(None)?;
            for m in core.db().list_meetings(&MeetingFilter { query, limit: Some(limit), ..Default::default() })? {
                outln!(
                    "{}  {:<10} {}{}  {}",
                    m.meeting.started_at.get(..16).unwrap_or("").replace('T', " "),
                    m.meeting.status,
                    if m.meeting.confidential { "🔒 " } else { "" },
                    m.meeting.title.clone().unwrap_or_default(),
                    m.meeting.id
                )?;
            }
        }
        Cmd::Settings { action } => {
            let core = open_core(None)?;
            match action {
                SettingsCmd::Export { file } => {
                    let t = core.export_settings()?;
                    match file {
                        Some(f) => std::fs::write(f, t)?,
                        None => out!("{t}")?,
                    }
                }
                SettingsCmd::Import { file } => {
                    // Read with the core's bound: the size a file declares says nothing of a device or a pipe.
                    let max = steno_core::settings::MAX_TEAM_TOML_BYTES as u64;
                    let bytes =
                        steno_core::read_bounded_file(&file, max).with_context(|| format!("impossible de lire {}", file.display()))?;
                    let text =
                        String::from_utf8(bytes).with_context(|| format!("{} n'est pas un fichier texte (UTF-8)", file.display()))?;
                    core.import_settings(&text)?;
                    // In the language just imported.
                    eprintln!("{}", steno_core::i18n::tr(core.settings().lang(), "Réglages importés.", "Settings imported."));
                }
                SettingsCmd::Show => outln!("{}", serde_json::to_string_pretty(&core.settings())?)?,
            }
        }
        Cmd::Jobs { run } => {
            let core = open_core(None)?;
            let lang = core.settings().lang();
            let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
            // Only the app's core reaches the audio sidecar: the CLI leaves these jobs to it.
            let for_the_app = |j: &steno_core::model::Job| j.status == "pending" && j.kind.needs_the_sidecar();
            let now = jiff::Timestamp::now();
            for j in core.db().pending_jobs()? {
                let note = match scheduled_later(&j, now) {
                    Some(at) => {
                        let at = local_time(at, now, lang);
                        tr(&format!(" — prévue {at}"), &format!(" — scheduled {at}"))
                    }
                    None if for_the_app(&j) => tr(" — attend l'app Sténo", " — waiting for the Sténo app"),
                    None => String::new(),
                };
                let about = match (&j.meeting_id, j.payload.get("project_id").and_then(|p| p.as_i64())) {
                    (Some(m), _) => m.clone(),
                    (None, Some(p)) => tr(&format!("projet {p}"), &format!("project {p}")),
                    (None, None) => String::new(),
                };
                let attempts = tr(&format!("essais {}", j.attempts), &format!("attempts {}", j.attempts));
                outln!("#{} {} {about} ({}, {attempts}){note}", j.id, j.kind, j.status)?;
            }
            if run {
                if core.db().app_is_running()? {
                    bail!("l'app Sténo tourne : c'est elle qui traite la file");
                }
                // Before the first job starts: a signal received from then on stops it.
                let stop = shutdown_signal()?;
                let Some(n) = until_stopped(stop, core.run_pending_jobs()).await else {
                    // No grace: the job in progress is stopped at once (an agent run kills its
                    // agent's process group) and the app runs it again.
                    core.shutdown_and_wait(Duration::ZERO).await;
                    return Ok(ExitCode::from(INTERRUPTED));
                };
                let n = n?;
                eprintln!("{}", tr(&format!("{n} tâche(s) exécutée(s)."), &format!("{n} job(s) run.")));
                let left = core.db().pending_jobs()?.iter().filter(|j| for_the_app(j)).count();
                if left > 0 {
                    eprintln!(
                        "{}",
                        tr(
                            &format!("{left} tâche(s) laissée(s) à l'app Sténo (diarisation) : elle les exécutera à son lancement."),
                            &format!("{left} job(s) left to the Sténo app (diarization): it runs them when it starts.")
                        )
                    );
                }
                let now = jiff::Timestamp::now();
                let later: Vec<jiff::Timestamp> = core.db().pending_jobs()?.iter().filter_map(|j| scheduled_later(j, now)).collect();
                if let Some(next) = later.iter().min() {
                    let (count, next) = (later.len(), local_time(*next, now, lang));
                    eprintln!(
                        "{}",
                        tr(
                            &format!("{count} tâche(s) prévue(s) plus tard, la prochaine {next}."),
                            &format!("{count} job(s) scheduled for later, the next one {next}.")
                        )
                    );
                }
            }
        }
        Cmd::Simulate { file, speed, timeout } => simulate(file, speed, timeout).await?,
        Cmd::Serve { port, ui } => {
            // Sidecar : STENO_SIDECAR (ex. « steno replay fichier.jsonl --speed 20 »), sinon aucun.
            let spec = std::env::var("STENO_SIDECAR").ok().and_then(|c| {
                let parts: Vec<String> = c.split_whitespace().map(String::from).collect();
                parts.split_first().map(|(p, a)| SidecarSpec { program: p.clone(), args: a.to_vec() })
            });
            // Started by a service manager, without a terminal: the login shell is asked for its
            // PATH now rather than at the first agent lookup.
            steno_core::paths::warm_up_program_lookup();
            // Before the core starts: a signal received from then on stops it cleanly.
            let stop = shutdown_signal()?;
            let core = open_core(spec)?;
            core.start_background();
            serve::run(core, port, ui, stop).await?;
        }
        Cmd::Daemon { sidecar } => {
            let spec = (!sidecar.is_empty()).then(|| SidecarSpec { program: sidecar[0].clone(), args: sidecar[1..].to_vec() });
            steno_core::paths::warm_up_program_lookup();
            // Before the core starts: a signal received from then on stops it cleanly.
            let stop = shutdown_signal()?;
            tokio::pin!(stop);
            let core = open_core(spec)?;
            core.start_background();
            let mut rx = core.subscribe();
            let lang = core.settings().lang();
            eprintln!(
                "{}",
                steno_core::i18n::tr(
                    lang,
                    "Sténo tourne sans interface (Ctrl+C pour arrêter).",
                    "Sténo runs without a window (Ctrl+C to stop)."
                )
            );
            // A closed stdout ends the loop like a stop signal: the core still stops cleanly.
            let logged = loop {
                tokio::select! {
                    ev = rx.recv() => match ev {
                        Ok(ev) => {
                            if let Err(e) = log_event(&ev, lang) {
                                break Err(e);
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(_) => break Ok(()),
                    },
                    () = &mut stop => break Ok(()),
                }
            };
            stop_core(&core).await;
            logged?;
        }
        Cmd::PolicyHook { .. } | Cmd::Replay { .. } => unreachable!(),
    }
    std::io::stdout().flush()?;
    Ok(code)
}

/// `steno skill install | status | uninstall`: the state of each skills folder and of the `steno`
/// MCP server in each agent, in `lang`.
fn print_skill_status(st: &steno_core::agents::skill::SkillStatus, uninstall: bool, lang: &str) -> std::io::Result<()> {
    let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
    let cli = st.cli.as_deref().unwrap_or("steno");
    for t in &st.targets {
        let state = match t.state.as_str() {
            "current" => tr("à jour", "current"),
            "outdated" => tr("ancienne version", "outdated"),
            _ => tr("absent", "missing"),
        };
        outln!("skill   {:<12} {} ({})", state, t.path, t.agents)?;
    }
    for m in &st.mcp {
        let state = match (&m.stale, m.registered) {
            (_, true) => tr("déclaré", "registered"),
            (Some(_), false) => tr("à réparer", "to repair"),
            (None, false) => tr("absent", "missing"),
        };
        outln!("mcp     {:<12} {}", state, m.agent)?;
        if let Some(old) = &m.stale {
            outln!(
                "        {}",
                tr(&format!("lance « {old} » au lieu de « {cli} mcp »"), &format!("runs “{old}” instead of “{cli} mcp”"))
            )?;
        }
        if let Some(e) = &m.error {
            let e = steno_core::i18n_messages::localize(lang, e);
            outln!("        {}", tr(&format!("{} a répondu : {e}", m.agent), &format!("{} answered: {e}", m.agent)))?;
        }
    }
    let by_hand = tr("à la main", "by hand");
    for agent in &st.manual {
        let what = if uninstall {
            tr(
                &format!("{agent} : retirez le serveur « steno » de sa configuration"),
                &format!("{agent}: remove the “steno” server from its configuration"),
            )
        } else {
            tr(&format!("{agent} : ajoutez « {cli} mcp » à sa configuration"), &format!("{agent}: add “{cli} mcp” to its configuration"))
        };
        outln!("mcp     {by_hand:<12} {what}")?;
    }
    if st.targets.is_empty() && st.mcp.is_empty() && st.manual.is_empty() && !uninstall {
        outln!("{}", tr("aucun agent compatible trouvé (Claude Code, Codex…)", "no compatible agent found (Claude Code, Codex…)"))?;
    }
    Ok(())
}

/// A meeting's title on one line: a control character in it cannot drive the terminal.
fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// `steno import <file> --merge-into <meeting id>`: the meeting file (`plain`, decrypted) merged into
/// `target` by the core, then what was added.
fn merge_meeting_file(core: &Core, plain: &[u8], target: &str) -> Result<()> {
    let lang = core.settings().lang();
    let done = core.merge_meeting_file(plain, None, target)?;
    let (added, skipped) = (done.sentences_added, done.sentences_skipped_as_duplicates);
    let (actions, decisions, links) = (done.actions_added, done.decisions_added, done.refs_added);
    if lang == "en" {
        outln!("Meeting merged: {}", done.meeting_id)?;
        outln!("Sentences: {added} added, {skipped} already there; {actions} action(s), {decisions} decision(s), {links} link(s) added")?;
        outln!("{}", if done.summary_queued { "A new summary is queued." } else { "No new summary." })?;
    } else {
        outln!("Réunion fusionnée : {}", done.meeting_id)?;
        outln!(
            "Phrases : {added} ajoutée(s), {skipped} déjà présente(s) ; {actions} action(s), {decisions} décision(s), {links} lien(s) ajouté(s)"
        )?;
        outln!("{}", if done.summary_queued { "Un nouveau compte rendu est en file d'attente." } else { "Pas de nouveau compte rendu." })?;
    }
    Ok(())
}

/// `steno import` of a project file (`plain`, decrypted, previewed as `preview`): into `project`
/// when given, otherwise into the project already imported from a file of the same project (or
/// the user's own, when it is not archived), otherwise into a new project made of its template.
fn import_project_file(
    core: &Core,
    plain: &[u8],
    preview: &steno_core::share::SharePreview,
    project: Option<i64>,
    confidential: bool,
    update: bool,
) -> Result<()> {
    use steno_core::share::{ImportStatus, ProjectImportOptions, ProjectTarget};
    let lang = core.settings().lang();
    let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
    let known = preview.project.as_ref().and_then(|p| p.existing.as_ref()).filter(|e| !e.archived).map(|e| e.project_id);
    let target = project.or(known).map_or(ProjectTarget::New, ProjectTarget::Existing);
    let done = core.import_project_file(plain, None, &ProjectImportOptions { target, confidential, update })?;
    let count = |status: ImportStatus| done.meetings.iter().filter(|m| m.status == status).count();
    let (created, existing, updated) = (count(ImportStatus::Created), count(ImportStatus::Existing), count(ImportStatus::Updated));
    if done.project_created {
        outln!("{} {}", tr("Projet importé :", "Project imported:"), done.project_id)?;
    } else {
        outln!("{} {}", tr("Réunions ajoutées au projet :", "Meetings added to project:"), done.project_id)?;
    }
    outln!(
        "{}",
        if lang == "en" {
            format!("Meetings: {created} imported, {existing} already there, {updated} updated")
        } else {
            format!("Réunions : {created} importée(s), {existing} déjà présente(s), {updated} mise(s) à jour")
        }
    )?;
    let newer = preview.meetings.iter().filter(|m| m.existing.as_ref().is_some_and(|e| e.newer)).count();
    if !update && newer > 0 {
        eprintln!(
            "{}",
            if lang == "en" {
                format!(
                    "This file holds a newer export of {newer} meeting(s) imported before: run again with --update to replace their content."
                )
            } else {
                format!(
                    "Ce fichier contient un export plus récent de {newer} réunion(s) déjà importée(s) : relancez avec --update pour remplacer leur contenu."
                )
            }
        );
    }
    Ok(())
}

/// `steno export-selection`: the items left out of the archive, and the meetings left out of its
/// projects' files, on the standard error.
fn print_left_out(core: &Core, share: &steno_core::share::archive::SelectionShare) {
    use steno_core::share::archive::{SelectedId, SelectionLeftOutReason as Why};
    let lang = core.settings().lang();
    let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
    for l in &share.left_out {
        let (id, project) = match &l.id {
            SelectedId::Meeting(id) => (id.clone(), false),
            SelectedId::Project(id) => (id.to_string(), true),
        };
        let why = match (l.reason, project) {
            (Why::Confidential, false) => tr("confidentielle", "confidential"),
            (Why::Confidential, true) => tr("confidentiel", "confidential"),
            (Why::Planned, _) => tr("prévue, pas encore eu lieu", "planned, not taken place yet"),
            (Why::Live, _) => tr("en cours d'écoute", "being listened to"),
            (Why::NotFound, _) => tr("introuvable", "not found"),
        };
        eprintln!("{} {}  {id}  ({why})", tr("Laissé de côté :", "Left out:"), one_line(l.title.as_deref().unwrap_or("—")));
    }
    for m in &share.meetings_left_out {
        let why = match m.reason {
            steno_core::share::LeftOutReason::Confidential => tr("confidentielle", "confidential"),
            steno_core::share::LeftOutReason::Live => tr("en cours d'écoute", "being listened to"),
        };
        eprintln!(
            "{} {}  {}  ({why})",
            tr("Réunion laissée de côté :", "Meeting left out:"),
            one_line(m.title.as_deref().unwrap_or("—")),
            m.meeting_id
        );
    }
}

/// `steno import <archive>.zip`: what the import of each file did, then how many were imported.
/// Exit code 1 when a file was not imported (the others were).
fn print_archive_import(core: &Core, done: &steno_core::share::archive::ArchiveImportOutcome) -> Result<ExitCode> {
    use steno_core::share::ImportStatus;
    let lang = core.settings().lang();
    let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
    let mut failed = 0;
    for f in &done.files {
        let name = one_line(&f.name);
        if let Some(m) = &f.meeting {
            let what = match m.status {
                ImportStatus::Created => tr("Réunion importée :", "Meeting imported:"),
                ImportStatus::Existing => tr("Réunion déjà présente :", "Meeting already there:"),
                ImportStatus::Updated => tr("Réunion mise à jour :", "Meeting updated:"),
            };
            outln!("{what} {}  ({name})", m.meeting_id)?;
        } else if let Some(p) = &f.project {
            let what = if p.project_created {
                tr("Projet importé :", "Project imported:")
            } else {
                tr("Réunions ajoutées au projet :", "Meetings added to project:")
            };
            let count = |status: ImportStatus| p.meetings.iter().filter(|m| m.status == status).count();
            let (created, existing, updated) = (count(ImportStatus::Created), count(ImportStatus::Existing), count(ImportStatus::Updated));
            let detail = if lang == "en" {
                format!("{created} imported, {existing} already there, {updated} updated")
            } else {
                format!("{created} importée(s), {existing} déjà présente(s), {updated} mise(s) à jour")
            };
            outln!("{what} {}  ({name}) — {detail}", p.project_id)?;
        } else {
            failed += 1;
            let error = steno_core::i18n_messages::localize(lang, f.error.as_deref().unwrap_or("—"));
            outln!("{} {name} — {}", tr("Non importé :", "Not imported:"), one_line(&error))?;
        }
    }
    let n = done.files.len();
    if lang == "en" {
        outln!("{} of {n} file(s) imported.", n - failed)?;
    } else {
        outln!("{} fichier(s) importé(s) sur {n}.", n - failed)?;
    }
    Ok(if failed == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// `steno meetings delete`: the core's bulk deletion (`Core::delete_meetings`, the one the app
/// uses), once the user has seen what it deletes and what it leaves out, and confirmed on a
/// terminal unless `yes`. Without a terminal and without `yes`, nothing is deleted. Exit code 1
/// when a meeting was left out or the user said no.
fn delete_meetings(core: &Core, ids: &[String], yes: bool) -> Result<ExitCode> {
    use std::io::IsTerminal as _;
    let lang = core.settings().lang();
    let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
    let localized = |e: anyhow::Error| anyhow::anyhow!(steno_core::i18n_messages::localize(lang, &format!("{e:#}")));
    let print_skipped = |skipped: &[steno_core::core::Skipped<String>]| -> std::io::Result<()> {
        if skipped.is_empty() {
            return Ok(());
        }
        outln!("{}", tr("Laissées de côté :", "Left out:"))?;
        for s in skipped {
            let why = match s.reason {
                SkipReason::Live => tr("en cours d'écoute", "being listened to"),
                SkipReason::Planned => tr("prévue, pas encore eu lieu", "planned, not taken place yet"),
                SkipReason::NotFound => tr("introuvable", "not found"),
                SkipReason::Failed => tr("échec de la suppression (voir steno.log)", "deletion failed (see steno.log)"),
            };
            outln!("  {}  {}  ({why})", one_line(s.title.as_deref().unwrap_or("—")), s.id)?;
        }
        Ok(())
    };

    let preview = core.preview_delete_meetings(ids).map_err(localized)?;
    if !preview.deleted.is_empty() {
        outln!("{}", tr("À supprimer :", "To delete:"))?;
        for id in &preview.deleted {
            let m = core.db().get_meeting(id)?;
            let started = m.as_ref().map(|m| m.started_at.get(..16).unwrap_or("").replace('T', " ")).unwrap_or_default();
            let title = m.and_then(|m| m.title).unwrap_or_default();
            outln!("  {started}  {}  {id}", one_line(&title))?;
        }
    }
    print_skipped(&preview.skipped)?;
    if preview.deleted.is_empty() {
        eprintln!("{}", tr("Aucune réunion à supprimer.", "No meeting to delete."));
        return Ok(ExitCode::FAILURE);
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            bail!(tr(
                "pas de terminal pour confirmer : rien n'a été supprimé ; relancez avec --yes pour supprimer ces réunions",
                "no terminal to confirm: nothing was deleted; run again with --yes to delete these meetings"
            ));
        }
        let n = preview.deleted.len();
        eprint!(
            "{}",
            if lang == "en" {
                format!("Delete {n} meeting(s) for good (transcript, summary, requests, notes)? [y/N] ")
            } else {
                format!("Supprimer définitivement {n} réunion(s) (transcription, compte rendu, demandes, notes) ? [o/N] ")
            }
        );
        std::io::stderr().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim().to_lowercase().as_str(), "o" | "oui" | "y" | "yes") {
            eprintln!("{}", tr("Rien n'a été supprimé.", "Nothing was deleted."));
            return Ok(ExitCode::FAILURE);
        }
    }
    // Only what the user saw; each meeting is checked again just before its deletion.
    let done = core.delete_meetings(&preview.deleted).map_err(localized)?;
    let n = done.deleted.len();
    outln!("{}", if lang == "en" { format!("{n} meeting(s) deleted.") } else { format!("{n} réunion(s) supprimée(s).") })?;
    print_skipped(&done.skipped)?;
    Ok(if preview.skipped.is_empty() && done.skipped.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

fn log_event(ev: &CoreEvent, lang: &str) -> std::io::Result<()> {
    let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
    match ev {
        CoreEvent::Segment(s) => outln!(
            "[{}] {}{}{}{} {}",
            s.ts.get(11..19).unwrap_or(""),
            s.speaker,
            if s.private { tr(" (aparté)", " (aside)") } else { String::new() },
            if s.is_echo { tr(" (écho)", " (echo)") } else { String::new() },
            tr(" :", ":"),
            s.text
        ),
        CoreEvent::Request(r) => outln!(
            "» {} {} [{}] {}{} {}",
            tr("demande", "request"),
            r.id.chars().take(8).collect::<String>(),
            r.intent,
            r.status,
            tr(" :", ":"),
            r.summary.clone().unwrap_or(r.query.clone())
        ),
        CoreEvent::Report { meeting_id, version } => {
            outln!("» {} v{version}{} {meeting_id}", tr("compte rendu", "summary"), tr(" :", ":"))
        }
        CoreEvent::Notify { title, body, .. } => outln!("🔔 {title} — {body}"),
        CoreEvent::CommandDetected { .. } => outln!("🔔 {}", tr("commande vocale détectée", "voice command detected")),
        CoreEvent::Update(u) => {
            outln!("⬆ {}{} {} {}", tr("mise à jour", "update"), tr(" :", ":"), u.state, u.message.clone().unwrap_or_default())
        }
        CoreEvent::Live(_)
        | CoreEvent::MeetingsChanged
        | CoreEvent::SegmentDeleted { .. }
        | CoreEvent::SettingsChanged(_)
        | CoreEvent::LocalModel(_)
        | CoreEvent::RecordingImport(_)
        | CoreEvent::Notes { .. }
        // No window here.
        | CoreEvent::StopPrompt => Ok(()),
    }
}

/// Pipeline complet sans app : replay → réunion → demandes → compte rendu.
async fn simulate(file: PathBuf, speed: f64, timeout: u64) -> Result<()> {
    // The made-up meeting must never land in the user's real history nor reach their agent.
    if std::env::var_os("STENO_HOME").is_none_or(|h| h.is_empty()) {
        // The user's settings are not read on purpose: the system language.
        let lang = steno_core::settings::Settings::default().lang();
        bail!(
            "{}",
            steno_core::i18n::tr(
                lang,
                "steno simulate rejoue une réunion inventée dans tout le pipeline : sans STENO_HOME, elle irait dans \
                 vos vraies données (historique, recherche) et votre agent en rédigerait le compte rendu. Lancez-la \
                 avec `make simulate` (dossier .dev-home du dépôt, faux agent de fixtures/fake-bin) ou fixez \
                 STENO_HOME vers un dossier de test.",
                "steno simulate replays a made-up meeting through the whole pipeline: without STENO_HOME it would land \
                 in your real data (history, search) and your agent would write its summary. Run it with \
                 `make simulate` (the repository's .dev-home folder, fake agent from fixtures/fake-bin) or set \
                 STENO_HOME to a test folder.",
            )
        );
    }
    let exe = std::env::current_exe()?;
    let spec = SidecarSpec {
        program: exe.display().to_string(),
        // `--exit`: the replay quits at the end of the file, which is how the meeting ends.
        args: vec!["replay".into(), file.display().to_string(), "--speed".into(), speed.to_string(), "--exit".into()],
    };
    let core = open_core(Some(spec))?;
    // The core stops cleanly on every exit path, errors and a closed stdout included.
    let simulated = simulate_meeting(&core, timeout).await;
    stop_core(&core).await;
    simulated
}

async fn simulate_meeting(core: &Core, timeout: u64) -> Result<()> {
    let mut rx = core.subscribe();
    core.start_background();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout);
    // L'écoute ne démarre jamais seule : on la démarre comme le ferait l'utilisateur.
    while core.live_state().sidecar != "running" && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let m = core.start_meeting(None).await?;
    let lang = core.settings().lang();
    let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
    eprintln!("{} {}", tr("Écoute démarrée :", "Listening started:"), m.title.clone().unwrap_or_default());
    let mut meeting: Option<String> = None;
    let mut seen_segments = 0usize;
    let mut stopped = false;
    loop {
        if tokio::time::Instant::now() > deadline {
            bail!("délai dépassé");
        }
        if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(300), rx.recv()).await {
            if let CoreEvent::Segment(s) = &ev {
                meeting = Some(s.meeting_id.clone());
                seen_segments += 1;
            }
            if !matches!(ev, CoreEvent::Segment(_)) {
                log_event(&ev, lang)?;
            }
        }
        // End of the file: the replay has sent its last line and quit (`--exit`). The core reads
        // every line of a sidecar before it sees the process end, so no segment is left behind,
        // whatever the pauses in the file and the speed. A pause is not the end: at a real pace,
        // a silence of a few seconds is common. The meeting stops at once, well before the
        // core's restart of the sidecar (2 s at least), which then gets no `start`.
        if !stopped && core.live_state().sidecar != "running" {
            stopped = true;
            eprintln!(
                "{}",
                tr(
                    &format!("{seen_segments} segments reçus ; fin de la réunion."),
                    &format!("{seen_segments} segments received; end of the meeting.")
                )
            );
            let _ = core.stop_meeting().await;
            // Simulation: the summary is the point, written at once whatever the settings say.
            if let Some(id) = &meeting {
                let _ = core.report_now(id);
            }
        }
        if stopped {
            let Some(id) = &meeting else { break };
            let pending = core.db().pending_jobs()?;
            let m = core.db().get_meeting(id)?.context("réunion introuvable")?;
            let active = core.db().count_active_requests()?;
            if pending.is_empty() && active == 0 && matches!(m.status.as_str(), "done" | "error") {
                outln!("\n{} {} ({})", tr("Réunion :", "Meeting:"), m.title.unwrap_or_default(), id)?;
                for r in core.db().requests(id)? {
                    outln!("  • [{}] {} → {}{} {}", r.intent, r.query, r.status, tr(" :", ":"), r.summary.unwrap_or_default())?;
                }
                if let Some(r) = core.db().get_report(id)? {
                    outln!("\n{}", r.markdown)?;
                }
                break;
            }
        }
    }
    Ok(())
}

/// Meetings read per `list_meetings` call by `export --all` (the core returns 5,000 at most).
const EXPORT_PAGE: u16 = 5000;

/// Ids of every meeting, read `page` at a time until a short page comes back.
fn all_meeting_ids(db: &Db, page: u16) -> Result<Vec<String>> {
    // The core clamps a page to 1..=5,000: a larger one would look short and end the loop early.
    let page = page.clamp(1, EXPORT_PAGE);
    let mut ids = vec![];
    let mut offset = 0;
    loop {
        let list = db.list_meetings(&MeetingFilter { limit: Some(page.into()), offset: Some(offset), ..Default::default() })?;
        let short = list.len() < usize::from(page);
        ids.extend(list.into_iter().map(|m| m.meeting.id));
        if short {
            return Ok(ids);
        }
        offset += i64::from(page);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use steno_core::model::Meeting;

    fn add(db: &Db, id: &str, started_at: &str) {
        db.insert_meeting(&Meeting {
            id: id.into(),
            title: Some("Atelier des lutins".into()),
            title_source: Some("user".into()),
            started_at: started_at.into(),
            ended_at: None,
            status: "done".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        })
        .unwrap();
    }

    /// `export --all` reads every meeting, page after page, not only the first page: with a page
    /// of 2, seven meetings (some starting at the same time, across page boundaries) all come back
    /// once, a planned one included.
    #[test]
    fn all_meeting_ids_reads_every_page() {
        let db = Db::open_in_memory().unwrap();
        let mut expected = vec![];
        for (i, started_at) in [
            "2026-01-05T09:00:00+01:00",
            "2026-01-06T09:00:00+01:00",
            "2026-01-06T09:00:00+01:00",
            "2026-01-06T09:00:00+01:00",
            "2026-01-07T09:00:00+01:00",
            "2026-01-08T09:00:00+01:00",
            "2026-01-09T09:00:00+01:00",
        ]
        .iter()
        .enumerate()
        {
            let id = format!("2026-01-0{i}-lutins-{i}");
            add(&db, &id, started_at);
            expected.push(id);
        }
        db.set_meeting_status(&expected[0], "planned").unwrap();
        for page in [1, 2, 3, 7, 50] {
            let mut ids = all_meeting_ids(&db, page).unwrap();
            ids.sort();
            assert_eq!(ids, expected, "page of {page}");
        }
    }
}
