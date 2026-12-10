//! Import of an existing audio or video recording as a meeting (`docs/contracts.md` §2 and §5,
//! "Recording import").
//!
//! The file is transcribed by an audio sidecar started for the import alone (`transcribe_file`),
//! never the one of the live session, and cancelling stops that process. An import and a meeting
//! being listened to never run together: a second sidecar would load the speech models again and
//! compete with live transcription, which cannot be redone. So an import is refused while a
//! meeting is listened to, and starting to listen (window, menu bar, shortcut, voice, planned
//! meeting, resume, CLI) cancels the import running, without waiting for it: the user is told it
//! can be started again after the meeting (`cancel_for_listening`). An import run by the CLI
//! notices the app listening by polling, as its own guard does (`LISTENING_POLL`).
//!
//! The original is only read; the sidecar decodes it into a temporary folder of the cache, removed
//! when the import ends, whatever the outcome. The meeting is created only at the end, in one
//! transaction (`db::ImportedRecording`): a cancelled or failed import leaves no meeting and no
//! file. No summary is written: the user asks for one when they want it.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use steno_protocol::{SidecarCommand, SidecarEvent, Turn};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::core::{Core, Inner};
use crate::events::CoreEvent;
use crate::i18n::tr;

/// Extensions of the files offered for import (any case): the file dialog's filter.
pub const EXTENSIONS: &[&str] = crate::inbound::recording::EXTENSIONS;

/// Whether `path` names an audio or video recording (by its extension), rather than a `.steno` file.
pub fn is_recording_path(path: &std::path::Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.contains(&e.to_lowercase().as_str()))
}

/// The audio sidecar installed with Sténo, for a recording imported from the CLI: next to the
/// running program (the `.deb`, the macOS app), where `make install` puts it, in the macOS app,
/// then in the PATH.
pub fn installed_sidecar() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = vec![];
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.canonicalize().ok()).as_deref().and_then(std::path::Path::parent) {
        candidates.push(dir.join(crate::paths::exe_name("steno-audio")));
    }
    let home = crate::paths::home();
    candidates.push(home.join(".local/lib/steno").join(crate::paths::exe_name("steno-audio")));
    if cfg!(target_os = "macos") {
        candidates.push(PathBuf::from("/Applications/Steno.app/Contents/MacOS/steno-audio"));
        candidates.push(home.join("Applications/Steno.app/Contents/MacOS/steno-audio"));
    }
    if let Ok(p) = crate::paths::resolve_program("steno-audio") {
        candidates.push(p);
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// What the import window shows of a file before importing it ([`Core::inspect_recording`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecordingPreview {
    /// Absolute path, symbolic links resolved.
    pub path: String,
    pub file_name: String,
    pub size: u64,
    /// Title from the file name (editable).
    pub title: String,
    /// The file's creation date (else its last change), local time; the start of the meeting
    /// (editable). `None` when the system does not tell.
    pub started_at: Option<String>,
}

/// An import asked by the user ([`Core::import_recording`]).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct RecordingImportRequest {
    pub path: String,
    /// Title of the meeting; the file name's when empty.
    #[serde(default)]
    pub title: Option<String>,
    /// Start of the meeting (RFC 3339); the file's creation date when empty.
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub project_id: Option<i64>,
    #[serde(default)]
    pub confidential: bool,
    /// Context of the meeting, as in the context window.
    #[serde(default)]
    pub context: Option<String>,
}

/// The import in progress, or the last one (`steno://recording-import`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecordingImport {
    pub id: String,
    pub file_name: String,
    pub title: String,
    /// `running`, `done`, `failed` or `cancelled`.
    pub state: String,
    /// While running: `starting`, `decode`, `transcribe`, `diarize`, then `saving`.
    pub stage: String,
    /// Seconds of the file done in this stage, and the file's length (0 while unknown).
    pub done: f64,
    pub total: f64,
    /// Sentences recognized so far.
    pub sentences: usize,
    pub confidential: bool,
    /// The meeting created (`done`).
    pub meeting_id: Option<String>,
    /// Why it failed, in the language of the settings (`failed`).
    pub error: Option<String>,
    /// `listening` when the import was cancelled because listening started (`cancelled`); `None`
    /// when the user cancelled it.
    pub cancelled_by: Option<String>,
}

impl RecordingImport {
    fn running(&self) -> bool {
        self.state == "running"
    }
}

/// Time the sidecar gets to answer `cancel_file` before it is stopped anyway.
const CANCEL_GRACE: Duration = Duration::from_secs(10);

/// How often a running import checks that no meeting is being listened to, here or in the app
/// next to this core: the CLI's import learns that way that the app started listening.
pub(crate) const LISTENING_POLL: Duration = Duration::from_secs(2);

/// [`RecordingImport::cancelled_by`] of an import cancelled because listening started.
pub const CANCELLED_BY_LISTENING: &str = "listening";

/// Everything the import task needs, checked.
#[derive(Debug, Clone)]
struct Job {
    id: String,
    file: PathBuf,
    title: String,
    started_at: jiff::ZonedDateTime,
    project_id: Option<i64>,
    confidential: bool,
    context: String,
    language: String,
    vocabulary: Vec<String>,
    correlation: crate::model::CorrelationMode,
}

/// What the sidecar sent back for a file.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Transcript {
    pub duration: f64,
    /// Start, end (seconds from the start of the file) and text of each sentence, in order.
    pub sentences: Vec<(f64, f64, String)>,
    pub turns: Vec<Turn>,
}

/// Why an import ended without a meeting.
#[derive(Debug)]
pub(crate) enum Failure {
    Cancelled,
    /// The sidecar's `file_*` error code.
    Sidecar(String),
    /// Linux and Windows: a format only ffmpeg reads (Opus…), and no ffmpeg installed.
    NeedsFfmpeg,
    /// The sidecar stopped before answering.
    Stopped,
    NoSpeech,
    Other(anyhow::Error),
}

impl Failure {
    /// The message shown, in `lang`.
    pub(crate) fn message(&self, lang: &str) -> String {
        match self {
            Failure::Cancelled => tr(lang, "Import annulé.", "Import cancelled."),
            Failure::NeedsFfmpeg => tr(
                lang,
                "Format non lu sans ffmpeg : installez ffmpeg pour importer les fichiers Opus.",
                "Format not readable without ffmpeg: install ffmpeg to import Opus files.",
            ),
            Failure::Sidecar(code) => match code.as_str() {
                "file_unsupported" => tr(lang, "Format de fichier non pris en charge.", "Unsupported file format."),
                "file_damaged" => tr(lang, "Ce fichier est endommagé ou incomplet.", "This file is damaged or incomplete."),
                "file_protected" => tr(
                    lang,
                    "Ce fichier est protégé (DRM) : Sténo ne peut pas lire son audio.",
                    "This file is protected (DRM): Sténo cannot read its audio.",
                ),
                "file_empty" => tr(lang, "Ce fichier n'a pas de son exploitable.", "This file has no usable sound."),
                "file_cancelled" => tr(lang, "Import annulé.", "Import cancelled."),
                _ => tr(lang, "La transcription du fichier a échoué.", "Transcribing the file failed."),
            },
            Failure::Stopped => tr(lang, "Le moteur audio s'est arrêté pendant l'import.", "The audio engine stopped during the import."),
            Failure::NoSpeech => tr(lang, "Aucune parole reconnue dans cet enregistrement.", "No speech was recognized in this recording."),
            Failure::Other(e) => crate::i18n_messages::localize(lang, &format!("{e:#}")),
        }
    }
}

/// Progress reported while the sidecar works.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Progress {
    pub stage: String,
    pub done: f64,
    pub total: f64,
    pub sentences: usize,
}

/// Follows the sidecar's answer to the `transcribe_file` of `id` until `file_done` or an error.
/// When `cancel` fires, sends `cancel_file` and waits `grace` at most for its answer.
/// Events of other kinds (the sidecar's own start: `ready`, `permissions`…) are ignored.
pub(crate) async fn follow(
    events: &mut mpsc::UnboundedReceiver<SidecarEvent>,
    id: &str,
    send: impl Fn(SidecarCommand),
    cancel: &CancellationToken,
    grace: Duration,
    mut progress: impl FnMut(&Progress),
) -> Result<Transcript, Failure> {
    let mut transcript = Transcript::default();
    let mut current = Progress { stage: "starting".into(), done: 0.0, total: 0.0, sentences: 0 };
    let mut cancelled = false;
    loop {
        let event = if cancelled {
            match tokio::time::timeout(grace, events.recv()).await {
                Ok(e) => e,
                Err(_) => return Err(Failure::Cancelled),
            }
        } else {
            tokio::select! {
                e = events.recv() => e,
                () = cancel.cancelled() => {
                    cancelled = true;
                    send(SidecarCommand::CancelFile { request_id: id.to_string() });
                    continue;
                }
            }
        };
        let Some(event) = event else {
            return Err(if cancelled { Failure::Cancelled } else { Failure::Stopped });
        };
        match event {
            SidecarEvent::FileProgress { request_id, stage, done, total } if request_id == id => {
                if steno_protocol::FILE_STAGES.contains(&stage.as_str()) {
                    current.stage = stage;
                    current.done = done.max(0.0);
                    current.total = total.max(0.0);
                    progress(&current);
                }
            }
            SidecarEvent::FileSegment { request_id, t0, t1, text } if request_id == id => {
                let text = text.trim();
                if !text.is_empty() && t0.is_finite() && t1.is_finite() && t1 >= t0 && t0 >= 0.0 {
                    transcript.sentences.push((t0, t1, text.to_string()));
                    current.sentences = transcript.sentences.len();
                }
            }
            SidecarEvent::FileDone { request_id, duration, turns } if request_id == id => {
                if cancelled {
                    return Err(Failure::Cancelled);
                }
                transcript.duration = if duration.is_finite() { duration.max(0.0) } else { 0.0 };
                transcript.turns = turns;
                return Ok(transcript);
            }
            SidecarEvent::Error { code, message, .. } if code.starts_with("file_") => {
                tracing::warn!("recording import: {code} ({message})");
                return Err(if cancelled || code == "file_cancelled" { Failure::Cancelled } else { Failure::Sidecar(code) });
            }
            _ => {}
        }
    }
}

/// The speaker label of each sentence: `Eux-1`, `Eux-2`… in order of first appearance, from the
/// diarization turn it overlaps most; `Eux` for a sentence no turn covers, and for every sentence
/// when fewer than two speakers were found (as after a meeting listened to).
pub(crate) fn speaker_labels(sentences: &[(f64, f64, String)], turns: &[Turn]) -> Vec<String> {
    let mut names: Vec<&str> = vec![];
    let labels: Vec<Option<usize>> = sentences
        .iter()
        .map(|(a, b, _)| {
            let best = turns
                .iter()
                .map(|t| (t, (b.min(t.t1) - a.max(t.t0)).max(0.0)))
                .filter(|(_, o)| *o > 0.0)
                .max_by(|x, y| x.1.partial_cmp(&y.1).unwrap_or(std::cmp::Ordering::Equal))?;
            let speaker = best.0.speaker.as_str();
            Some(match names.iter().position(|n| *n == speaker) {
                Some(i) => i,
                None => {
                    names.push(speaker);
                    names.len() - 1
                }
            })
        })
        .collect();
    labels
        .into_iter()
        .map(|l| match l {
            Some(i) if names.len() >= 2 => format!("Eux-{}", i + 1),
            _ => "Eux".to_string(),
        })
        .collect()
}

/// File of an import's temporary folder naming the process that runs it (its pid).
const OWNER_FILE: &str = "owner";

/// Whether a meeting is being listened to, here or in the app next to this core (the CLI): a
/// second sidecar would load the speech models again and compete with live transcription, so an
/// import is refused meanwhile, and one running is cancelled ([`cancel_for_listening`]).
fn listening(inner: &Inner) -> Result<bool> {
    if inner.live_state.lock().unwrap_or_else(|e| e.into_inner()).meeting.is_some() {
        return Ok(true);
    }
    Ok(inner.db.live_meeting()?.is_some() && inner.db.other_process_running()?)
}

/// Listening started (here, or in the app next to this CLI): the running import, if any, is
/// cancelled as `cancel_recording_import` does (no meeting, no file left), marked
/// [`CANCELLED_BY_LISTENING`] so the user is told why and that it can be started again. Returns
/// at once: the import's sidecar stops in the background, never delaying the capture. An import
/// the user already cancelled keeps its own reason.
pub(crate) fn cancel_for_listening(inner: &Inner) {
    let mut current = inner.recording_import.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((r, cancel)) = current.as_mut()
        && r.running()
        && !cancel.is_cancelled()
    {
        r.cancelled_by = Some(CANCELLED_BY_LISTENING.into());
        cancel.cancel();
        tracing::info!(id = r.id, "recording import cancelled: listening started");
    }
}

/// The notification of an import cancelled because listening started.
fn notify_cancelled_by_listening(inner: &Inner, file_name: &str) {
    inner.emit(CoreEvent::Notify {
        title: inner.tr("Import d'enregistrement annulé", "Recording import cancelled"),
        body: inner.tr(
            &format!("L'import de « {file_name} » a été annulé car l'écoute a démarré. Relancez-le après la réunion."),
            &format!("The import of “{file_name}” was cancelled because listening started. Start it again after the meeting."),
        ),
        route: None,
    });
}

/// Removes the temporary folders of imports whose process is gone (the app or the CLI was killed
/// during an import): their decoded audio would otherwise stay in the cache. A folder whose owner
/// cannot be read is left alone, unless it is more than a day old.
pub(crate) fn sweep_leftovers() {
    let Ok(entries) = std::fs::read_dir(crate::paths::cache_dir()) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if !entry.file_name().to_string_lossy().starts_with("import-") || !path.is_dir() {
            continue;
        }
        let gone = match std::fs::read_to_string(path.join(OWNER_FILE)) {
            Ok(owner) => crate::db::process_gone(owner.trim()),
            Err(_) => {
                entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age > Duration::from_secs(24 * 3600)))
            }
        };
        if gone {
            match std::fs::remove_dir_all(&path) {
                Ok(()) => tracing::info!("left-over recording import folder removed"),
                Err(e) => tracing::warn!("left-over recording import folder not removed: {e}"),
            }
        }
    }
}

/// Removes the import's temporary folder when dropped.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("temporary folder of a recording import not removed: {e}");
        }
    }
}

impl Core {
    /// What the import window shows of the file at `path`: its name, size, the title and the start
    /// it gives the meeting. Reads only the file's name, size and dates.
    ///
    /// # Errors
    ///
    /// When the path is not that of a recording Sténo imports (`inbound::recording::checked`).
    pub fn inspect_recording(&self, path: &str) -> Result<RecordingPreview> {
        let f = crate::inbound::recording::checked(path)?;
        let tz = jiff::tz::TimeZone::system();
        Ok(RecordingPreview {
            path: f.path.to_string_lossy().into_owned(),
            title: crate::inbound::recording::title_from_name(&f.name),
            file_name: f.name,
            size: f.size,
            started_at: f.created.map(|t| steno_protocol::iso8601(&t.to_zoned_datetime(tz))),
        })
    }

    /// The import in progress, or the last one since the app started.
    pub fn recording_import(&self) -> Option<RecordingImport> {
        self.inner.recording_import.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|(r, _)| r.clone())
    }

    /// Starts importing a recording: it is transcribed in the background at the project's language
    /// (else the settings' end-of-meeting language, else the interface's) with the speakers told
    /// apart, then saved as a done meeting. Progress and the end come as `steno://recording-import`
    /// events. One import at a time.
    ///
    /// # Errors
    ///
    /// Refused, starting nothing, when the file is not a recording Sténo imports, the date is not
    /// RFC 3339, the project does not exist or is archived, the audio engine is missing, or an
    /// import is already running.
    pub fn import_recording(&self, request: &RecordingImportRequest) -> Result<RecordingImport> {
        let inner = &self.inner;
        if listening(inner)? {
            bail!("une réunion est en cours d'écoute : importez l'enregistrement une fois l'écoute arrêtée");
        }
        let file = crate::inbound::recording::checked(&request.path)?;
        let spec = inner.sidecar_spec.clone().context("moteur audio introuvable : réinstallez Sténo")?;
        sweep_leftovers();
        let settings = self.settings();
        let title = request
            .title
            .as_deref()
            .map(|t| crate::inbound::text::single_line(t, 199))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| crate::inbound::recording::title_from_name(&file.name));
        let tz = jiff::tz::TimeZone::system();
        let started_at = match request.started_at.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => crate::inbound::date::rfc3339("started_at", s)?,
            None => file.created.unwrap_or_else(jiff::Timestamp::now),
        }
        .to_zoned_datetime(tz);
        let project = match request.project_id {
            Some(id) => {
                let p = inner.db.get_project(id)?.context("projet introuvable")?;
                if p.archived {
                    bail!("ce projet est archivé");
                }
                Some(p)
            }
            None => None,
        };
        let language = project
            .as_ref()
            .and_then(|p| p.language.clone())
            .filter(|l| crate::settings::FINAL_LANGUAGES.contains(&l.as_str()))
            .unwrap_or_else(|| settings.live_language());
        let confidential =
            request.confidential || settings.privacy.title_excluded(&title) || project.as_ref().is_some_and(|p| p.confidential);
        let (context, _) = crate::context::cap(request.context.as_deref().unwrap_or("").trim(), crate::context::MAX_FILE_CHARS);
        let job = Job {
            id: format!("import-{}", uuid::Uuid::new_v4().simple()),
            file: file.path,
            title,
            started_at,
            project_id: request.project_id,
            confidential,
            context,
            language,
            vocabulary: settings.audio.vocabulary.clone(),
            correlation: settings.correlation.mode,
        };
        let state = RecordingImport {
            id: job.id.clone(),
            file_name: file.name,
            title: job.title.clone(),
            state: "running".into(),
            stage: "starting".into(),
            done: 0.0,
            total: 0.0,
            sentences: 0,
            confidential,
            meeting_id: None,
            error: None,
            cancelled_by: None,
        };
        let cancel = CancellationToken::new();
        {
            // Checked and set under one lock: two clicks never start two imports.
            let mut current = inner.recording_import.lock().unwrap_or_else(|e| e.into_inner());
            if current.as_ref().is_some_and(|(r, _)| r.running()) {
                bail!("un enregistrement est déjà en cours d'import");
            }
            *current = Some((state.clone(), cancel.clone()));
        }
        tracing::info!(id = job.id, "recording import started ({} bytes, language {})", file.size, job.language);
        inner.emit(CoreEvent::RecordingImport(state.clone()));
        let task_inner = inner.clone();
        let job_file_name = state.file_name.clone();
        inner.tasks.spawn(async move {
            let lang = task_inner.lang();
            let result = {
                let run = run(&task_inner, &job, &spec, &cancel);
                tokio::pin!(run);
                loop {
                    tokio::select! {
                        r = &mut run => break r,
                        // Listening started in the app next to this CLI (here, the start itself
                        // cancels the import at once).
                        () = tokio::time::sleep(LISTENING_POLL), if !cancel.is_cancelled() => {
                            match listening(&task_inner) {
                                Ok(true) => cancel_for_listening(&task_inner),
                                Ok(false) => {}
                                Err(e) => tracing::warn!("recording import: listening not checked: {e:#}"),
                            }
                        }
                    }
                }
            };
            let mut by_listening = false;
            update(&task_inner, &job.id, |r| {
                match result {
                    Ok(meeting_id) => {
                        r.state = "done".into();
                        r.meeting_id = Some(meeting_id);
                    }
                    Err(Failure::Cancelled) => r.state = "cancelled".into(),
                    Err(e) => {
                        r.state = "failed".into();
                        r.error = Some(e.message(lang));
                    }
                }
                // Saved before the cancellation reached it, or failed for another reason: not
                // cancelled by listening after all.
                if r.state != "cancelled" {
                    r.cancelled_by = None;
                }
                by_listening = r.cancelled_by.as_deref() == Some(CANCELLED_BY_LISTENING);
            });
            if by_listening {
                notify_cancelled_by_listening(&task_inner, &job_file_name);
            }
        });
        Ok(state)
    }

    /// Cancels the import `id` if it is still running: no meeting is created and its temporary
    /// files are removed. Nothing happens for an import already ended.
    pub fn cancel_recording_import(&self, id: &str) {
        let current = self.inner.recording_import.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((r, cancel)) = current.as_ref()
            && r.id == id
            && r.running()
        {
            cancel.cancel();
        }
    }
}

/// Changes the state of the import `id` (if it still is the current one) and publishes it.
fn update(inner: &Inner, id: &str, f: impl FnOnce(&mut RecordingImport)) {
    let state = {
        let mut current = inner.recording_import.lock().unwrap_or_else(|e| e.into_inner());
        match current.as_mut() {
            Some((r, _)) if r.id == id => {
                f(r);
                r.clone()
            }
            _ => return,
        }
    };
    inner.emit(CoreEvent::RecordingImport(state));
}

/// The whole import: transcription by a sidecar of its own, then the meeting. Returns its id.
async fn run(inner: &Arc<Inner>, job: &Job, spec: &crate::live::SidecarSpec, cancel: &CancellationToken) -> Result<String, Failure> {
    let dir = crate::paths::cache_dir().join(&job.id);
    crate::paths::create_private_dir(&dir).map_err(|e| Failure::Other(anyhow::Error::new(e).context("dossier temporaire de l'import")))?;
    let _temp = TempDir(dir.clone());
    // Swept at the next start if this process dies before removing the folder.
    std::fs::write(dir.join(OWNER_FILE), std::process::id().to_string())
        .map_err(|e| Failure::Other(anyhow::Error::new(e).context("dossier temporaire de l'import")))?;
    // Linux and Windows: formats the sidecar's decoder does not read (Opus…) go through ffmpeg when
    // installed, found here like every other program (the sidecar does not look it up itself).
    let ffmpeg = crate::paths::resolve_program("ffmpeg").ok().map(|p| p.to_string_lossy().into_owned());
    let has_ffmpeg = ffmpeg.is_some();
    let envs: Vec<(&str, String)> = ffmpeg.into_iter().map(|p| (steno_protocol::FFMPEG_ENV, p)).collect();
    let (process, mut events) = crate::sidecar::SidecarProcess::spawn_with_env(&spec.program, &spec.args, &envs).map_err(Failure::Other)?;
    process.send(SidecarCommand::TranscribeFile {
        request_id: job.id.clone(),
        file: job.file.to_string_lossy().into_owned(),
        audio_dir: dir.to_string_lossy().into_owned(),
        language: job.language.clone(),
        vocabulary: job.vocabulary.clone(),
        diarize: true,
    });
    let transcript = follow(
        &mut events,
        &job.id,
        |c| process.send(c),
        cancel,
        CANCEL_GRACE,
        |p| {
            update(inner, &job.id, |r| {
                r.stage = p.stage.clone();
                r.done = p.done;
                r.total = p.total;
                r.sentences = p.sentences;
            });
        },
    )
    .await;
    // The import's sidecar has no capture to save: stopped right away.
    drop(process);
    let transcript = transcript.map_err(|e| match e {
        Failure::Sidecar(code) if code == "file_unsupported" && cfg!(any(target_os = "linux", windows)) && !has_ffmpeg => {
            Failure::NeedsFfmpeg
        }
        e => e,
    })?;
    if transcript.sentences.is_empty() {
        return Err(Failure::NoSpeech);
    }
    if cancel.is_cancelled() {
        return Err(Failure::Cancelled);
    }
    update(inner, &job.id, |r| {
        r.stage = "saving".into();
        r.sentences = transcript.sentences.len();
    });
    let labels = speaker_labels(&transcript.sentences, &transcript.turns);
    let record = crate::db::ImportedRecording {
        title: job.title.clone(),
        started_at: job.started_at.clone(),
        duration: transcript.duration.max(transcript.sentences.last().map_or(0.0, |s| s.1)),
        project_id: job.project_id,
        confidential: job.confidential,
        correlation: job.correlation,
        context: job.context.clone(),
        sentences: transcript
            .sentences
            .into_iter()
            .zip(labels)
            .map(|((t0, t1, text), label)| (t0, t1, label, crate::inbound::text::block(&text, crate::sidecar::MAX_SENTENCE_CHARS)))
            .collect(),
    };
    let id = inner.db.insert_imported_recording(&record).map_err(Failure::Other)?;
    tracing::info!(id = job.id, meeting = id, "recording imported ({} sentences)", record.sentences.len());
    inner.emit(CoreEvent::MeetingsChanged);
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(t0: f64, t1: f64, speaker: &str) -> Turn {
        Turn { t0, t1, speaker: speaker.into() }
    }

    fn sentence(t0: f64, t1: f64) -> (f64, f64, String) {
        (t0, t1, "Une phrase.".into())
    }

    #[test]
    fn speakers_are_numbered_in_order_of_first_appearance() {
        let sentences = [sentence(0.0, 2.0), sentence(2.5, 5.0), sentence(5.5, 6.0), sentence(20.0, 21.0)];
        let turns = [turn(0.0, 2.2, "S7"), turn(2.2, 5.2, "S3"), turn(5.2, 9.0, "S7")];
        assert_eq!(speaker_labels(&sentences, &turns), ["Eux-1", "Eux-2", "Eux-1", "Eux"]);
        // One voice only: everyone stays « Eux ».
        assert_eq!(speaker_labels(&sentences[..2], &[turn(0.0, 9.0, "S1")]), ["Eux", "Eux"]);
        assert_eq!(speaker_labels(&sentences[..1], &[]), ["Eux"]);
    }

    fn channel() -> (mpsc::UnboundedSender<SidecarEvent>, mpsc::UnboundedReceiver<SidecarEvent>) {
        mpsc::unbounded_channel()
    }

    #[tokio::test]
    async fn sentences_and_turns_are_collected_until_done() {
        let (tx, mut rx) = channel();
        for e in [
            SidecarEvent::Ready { version: "1".into(), asr: "fake".into() },
            SidecarEvent::FileProgress { request_id: "r1".into(), stage: "decode".into(), done: 0.0, total: 10.0 },
            SidecarEvent::FileProgress { request_id: "other".into(), stage: "decode".into(), done: 5.0, total: 10.0 },
            SidecarEvent::FileProgress { request_id: "r1".into(), stage: "bizarre".into(), done: 5.0, total: 10.0 },
            SidecarEvent::FileSegment { request_id: "r1".into(), t0: 1.0, t1: 3.0, text: " On valide. ".into() },
            SidecarEvent::FileSegment { request_id: "r1".into(), t0: 4.0, t1: 3.0, text: "À l'envers.".into() },
            SidecarEvent::FileSegment { request_id: "r1".into(), t0: 4.0, t1: 5.0, text: "   ".into() },
            SidecarEvent::FileProgress { request_id: "r1".into(), stage: "transcribe".into(), done: 10.0, total: 10.0 },
            SidecarEvent::Error { code: "model_missing".into(), message: "x".into(), recoverable: true },
            SidecarEvent::FileDone { request_id: "r1".into(), duration: 10.0, turns: vec![turn(0.0, 3.0, "S1")] },
        ] {
            tx.send(e).unwrap();
        }
        let mut seen = vec![];
        let t =
            follow(&mut rx, "r1", |_| {}, &CancellationToken::new(), CANCEL_GRACE, |p| seen.push((p.stage.clone(), p.done))).await.unwrap();
        assert_eq!(t.sentences, vec![(1.0, 3.0, "On valide.".to_string())]);
        assert_eq!(t.duration, 10.0);
        assert_eq!(t.turns.len(), 1);
        assert_eq!(seen, [("decode".to_string(), 0.0), ("transcribe".to_string(), 10.0)]);
    }

    #[tokio::test]
    async fn a_file_error_ends_the_import() {
        let (tx, mut rx) = channel();
        tx.send(SidecarEvent::Error { code: "file_protected".into(), message: "DRM".into(), recoverable: true }).unwrap();
        let r = follow(&mut rx, "r1", |_| {}, &CancellationToken::new(), CANCEL_GRACE, |_| {}).await;
        assert!(matches!(&r, Err(Failure::Sidecar(c)) if c == "file_protected"), "{r:?}");
        let message = r.unwrap_err().message("en");
        assert!(message.contains("DRM"), "{message}");
        drop(tx);
        // The sidecar dying is said too.
        assert!(matches!(follow(&mut rx, "r1", |_| {}, &CancellationToken::new(), CANCEL_GRACE, |_| {}).await, Err(Failure::Stopped)));
    }

    #[tokio::test]
    async fn cancelling_sends_cancel_file_and_waits_for_the_answer() {
        let (tx, mut rx) = channel();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let sent = std::sync::Mutex::new(vec![]);
        let answer = tx.clone();
        let r = follow(
            &mut rx,
            "r1",
            |c| {
                sent.lock().unwrap().push(c);
                answer.send(SidecarEvent::Error { code: "file_cancelled".into(), message: String::new(), recoverable: true }).unwrap();
            },
            &cancel,
            CANCEL_GRACE,
            |_| {},
        )
        .await;
        assert!(matches!(r, Err(Failure::Cancelled)));
        assert_eq!(*sent.lock().unwrap(), [SidecarCommand::CancelFile { request_id: "r1".into() }]);
    }

    #[tokio::test]
    async fn a_sidecar_that_ignores_cancel_is_given_up_on() {
        let (_tx, mut rx) = channel();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let r = follow(&mut rx, "r1", |_| {}, &cancel, Duration::from_millis(50), |_| {}).await;
        assert!(matches!(r, Err(Failure::Cancelled)));
    }

    fn live_meeting() -> crate::model::Meeting {
        crate::model::Meeting {
            id: "m-live".into(),
            title: Some("Point Hublot".into()),
            title_source: Some("user".into()),
            started_at: crate::now_iso(),
            ended_at: None,
            status: "live".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        }
    }

    /// No import while a meeting is being listened to: here (the app) or in the app next to this
    /// core (the CLI, which sees the live meeting and the app's heartbeat).
    #[tokio::test]
    async fn no_import_while_listening() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("atelier.wav");
        std::fs::write(&file, b"RIFF....WAVE").unwrap();
        let request = RecordingImportRequest { path: file.display().to_string(), ..Default::default() };
        let refused = |core: &Core| core.import_recording(&request).map(|_| ()).unwrap_err().to_string().contains("en cours d'écoute");

        let core = Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        assert!(!refused(&core), "nothing listened to: refused for another reason (no sidecar here)");
        core.inner.live_state.lock().unwrap().meeting = Some(live_meeting());
        assert!(refused(&core), "listening in this process");

        let cli = Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        cli.db().insert_meeting(&live_meeting()).unwrap();
        assert!(!refused(&cli), "a meeting left live by a crash does not block imports");
        cli.db().set_runtime("app_heartbeat", "1").unwrap();
        assert!(refused(&cli), "the app is listening");
        assert!(cli.recording_import().is_none(), "nothing started");
    }

    /// A fake audio sidecar, for imports and for listening: it starts decoding on `transcribe_file`,
    /// answers `cancel_file` with `file_cancelled` and `stop` with `stopped`, and ignores the rest.
    #[cfg(unix)]
    fn fake_sidecar() -> crate::live::SidecarSpec {
        let script = r#"
while read -r line; do
    case "$line" in
        *'"cmd":"transcribe_file"'*)
            id=$(printf '%s' "$line" | sed 's/.*"request_id":"\([^"]*\)".*/\1/')
            printf '{"type":"file_progress","request_id":"%s","stage":"decode","done":0,"total":60}\n' "$id" ;;
        *'"cmd":"cancel_file"'*) printf '%s\n' '{"type":"error","code":"file_cancelled","message":"","recoverable":true}' ;;
        *'"cmd":"stop"'*) printf '%s\n' '{"type":"state","state":"stopped"}' ;;
        *'"cmd":"shutdown"'*) exit 0 ;;
    esac
done
"#;
        crate::live::SidecarSpec { program: "sh".into(), args: vec!["-c".into(), script.into()] }
    }

    /// The next `steno://recording-import` of `id` that `ok` accepts.
    #[cfg(unix)]
    async fn next_import(
        events: &mut tokio::sync::broadcast::Receiver<CoreEvent>,
        id: &str,
        ok: impl Fn(&RecordingImport) -> bool,
    ) -> RecordingImport {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let CoreEvent::RecordingImport(r) = events.recv().await.unwrap()
                    && r.id == id
                    && ok(&r)
                {
                    return r;
                }
            }
        })
        .await
        .expect("import event in time")
    }

    /// A recording import running in `core`, past its start (temporary folder created).
    #[cfg(unix)]
    async fn running_import(core: &Core, events: &mut tokio::sync::broadcast::Receiver<CoreEvent>) -> (RecordingImport, PathBuf) {
        let file = crate::paths::cache_dir().join("source").join("atelier_hublot.wav");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"RIFF....WAVE").unwrap();
        let request = RecordingImportRequest { path: file.display().to_string(), ..Default::default() };
        let started = core.import_recording(&request).unwrap();
        next_import(events, &started.id, |r| r.stage == "decode").await;
        let temp = crate::paths::cache_dir().join(&started.id);
        assert!(temp.is_dir(), "temporary folder of the running import");
        (started, temp)
    }

    /// Starting to listen while an import runs (#954): listening starts at once and the import is
    /// cancelled, leaving no meeting and no temporary folder; the user is told why and that it
    /// can be started again. Once listening has stopped, an import is accepted again.
    #[cfg(unix)]
    #[tokio::test]
    async fn listening_cancels_the_running_import() {
        let core = Core::new(
            crate::db::Db::open_in_memory().unwrap(),
            crate::core::CoreOptions { sidecar: Some(fake_sidecar()), ..Default::default() },
        )
        .unwrap();
        let mut s = core.settings();
        s.profile.language = "en".into();
        core.save_settings(s).unwrap();
        let mut events = core.subscribe();
        let h = crate::live::spawn(core.inner.clone(), false);
        *core.inner.live.lock().unwrap() = Some(h);
        let (started, temp) = running_import(&core, &mut events).await;

        let m = tokio::time::timeout(Duration::from_secs(10), core.start_meeting(Some("Point Hublot".into()))).await.unwrap().unwrap();
        assert_eq!(core.live_state().meeting.map(|l| l.id), Some(m.id.clone()), "listening started");
        let cancelled = core.inner.recording_import.lock().unwrap().as_ref().is_some_and(|(_, c)| c.is_cancelled());
        assert!(cancelled, "cancelled by the start itself, not by the next poll");

        let end = next_import(&mut events, &started.id, |r| !r.running()).await;
        assert_eq!((end.state.as_str(), end.cancelled_by.as_deref()), ("cancelled", Some(CANCELLED_BY_LISTENING)));
        assert_eq!(end.meeting_id, None);
        let body = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let CoreEvent::Notify { body, .. } = events.recv().await.unwrap() {
                    return body;
                }
            }
        })
        .await
        .expect("the user is told");
        assert!(body.contains("atelier_hublot.wav") && body.contains("after the meeting"), "{body}");
        assert!(!temp.exists(), "no temporary folder left");
        let meetings = core.db().list_meetings(&Default::default()).unwrap();
        assert_eq!(meetings.iter().map(|x| x.meeting.id.as_str()).collect::<Vec<_>>(), [m.id.as_str()], "no imported meeting");
        assert_eq!(core.live_state().meeting.map(|l| l.id), Some(m.id.clone()), "still listening");

        // Refused while listening, accepted again once it stops.
        let file = crate::paths::cache_dir().join("source").join("atelier_hublot.wav");
        let request = RecordingImportRequest { path: file.display().to_string(), ..Default::default() };
        assert!(core.import_recording(&request).is_err());
        tokio::time::timeout(Duration::from_secs(10), core.stop_meeting()).await.unwrap().unwrap();
        let again = core.import_recording(&request).unwrap();
        core.cancel_recording_import(&again.id);
        let end = next_import(&mut events, &again.id, |r| !r.running()).await;
        assert_eq!((end.state.as_str(), end.cancelled_by), ("cancelled", None), "cancelled by the user");
        core.shutdown();
    }

    /// An import run by the CLI stops when the app next to it starts listening: it sees the
    /// meeting live and the app's heartbeat, as its own guard does.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_cli_import_stops_when_the_app_starts_listening() {
        let cli = Core::new(
            crate::db::Db::open_in_memory().unwrap(),
            crate::core::CoreOptions { sidecar: Some(fake_sidecar()), ..Default::default() },
        )
        .unwrap();
        let mut events = cli.subscribe();
        let (started, temp) = running_import(&cli, &mut events).await;
        cli.db().insert_meeting(&live_meeting()).unwrap();
        cli.db().set_runtime("app_heartbeat", "1").unwrap();
        let end = next_import(&mut events, &started.id, |r| !r.running()).await;
        assert_eq!((end.state.as_str(), end.cancelled_by.as_deref()), ("cancelled", Some(CANCELLED_BY_LISTENING)));
        assert!(!temp.exists());
        assert_eq!(cli.db().list_meetings(&Default::default()).unwrap().len(), 1, "only the app's live meeting");
        cli.shutdown();
    }

    /// Temporary folders of imports whose process is gone are removed; those of a running import,
    /// and recent ones whose owner is unknown, stay.
    #[test]
    fn leftovers_of_a_killed_import_are_swept() {
        let cache = crate::paths::cache_dir();
        let folder = |name: &str, owner: Option<String>| {
            let dir = cache.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(steno_protocol::DECODED_FILE), b"audio").unwrap();
            if let Some(owner) = owner {
                std::fs::write(dir.join(OWNER_FILE), owner).unwrap();
            }
            dir
        };
        let killed = folder("import-killed", Some(i32::MAX.to_string()));
        let running = folder("import-running", Some(std::process::id().to_string()));
        let unknown = folder("import-unknown", None);
        let other = folder("models", Some(i32::MAX.to_string()));
        sweep_leftovers();
        assert!(!killed.exists());
        assert!(running.exists() && unknown.exists() && other.exists());
    }

    #[test]
    fn every_failure_has_a_message_in_both_languages() {
        let failures = || {
            vec![
                Failure::Cancelled,
                Failure::Stopped,
                Failure::NoSpeech,
                Failure::NeedsFfmpeg,
                Failure::Sidecar("file_unsupported".into()),
                Failure::Sidecar("file_damaged".into()),
                Failure::Sidecar("file_protected".into()),
                Failure::Sidecar("file_empty".into()),
                Failure::Sidecar("file_failed".into()),
            ]
        };
        for (fr, en) in failures().iter().zip(failures()) {
            let (fr, en) = (fr.message("fr"), en.message("en"));
            assert!(!fr.is_empty() && !en.is_empty() && fr != en, "{fr} / {en}");
        }
    }
}
