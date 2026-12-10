//! The system-independent part of a sidecar's controller: the end of a capture session (`stop`
//! answered once the session drained, or after 4.5 s), the wake word test's transcription,
//! diarization, end-of-meeting retranscription and recording import (`transcribe_file`). Each
//! sidecar's controller reads the commands and calls these.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::log;
use crate::media::Cancel;
use crate::models::{self, SpeechModels};
use crate::protocol::{FileRequest, Outgoing};
use crate::session::SessionOutput;
use steno_protocol::{CaptureState, ErrorCode};

/// Longest `stop` waits for the session to drain before answering `stopped`: the core waits 5 s,
/// then replaces this process, and the audio not yet written would be lost with it.
pub const STOP_ANSWER_WITHIN: Duration = Duration::from_millis(4_500);
/// Sent before `stopped` when the session is still draining at [`STOP_ANSWER_WITHIN`].
const STILL_DRAINING: &str =
    "La fin de la réunion était encore en cours de traitement à l'arrêt : ses dernières phrases peuvent manquer à la transcription.";

/// Fin d'un arrêt de capture (les WAV ne sont complets qu'à ce moment).
#[derive(Debug, Default)]
pub struct StopSignal {
    done: Mutex<bool>,
    cv: Condvar,
    /// The stopping session's output, closed when `stopped` cannot wait for it.
    output: SessionOutput,
}

impl StopSignal {
    pub fn new(output: SessionOutput) -> StopSignal {
        StopSignal { output, ..Default::default() }
    }

    pub fn set(&self) {
        *self.done.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.cv.notify_all();
    }

    pub fn wait(&self, timeout: Option<Duration>) -> bool {
        let g = self.done.lock().unwrap_or_else(|e| e.into_inner());
        match timeout {
            Some(t) => *self.cv.wait_timeout_while(g, t, |d| !*d).unwrap_or_else(|e| e.into_inner()).0,
            None => *self.cv.wait_while(g, |d| !*d).unwrap_or_else(|e| e.into_inner()),
        }
    }

    pub fn output(&self) -> &SessionOutput {
        &self.output
    }
}

/// Stops `session` on a thread of its own once the controller's reference is the last one (the
/// wake word tests only hold weak ones), and returns the signal set when it is done.
pub fn stop_in_background<S: Send + Sync + 'static>(
    session: Arc<S>,
    output: SessionOutput,
    stop: impl FnOnce(S) + Send + 'static,
) -> Arc<StopSignal> {
    let done = Arc::new(StopSignal::new(output));
    let d = done.clone();
    std::thread::spawn(move || {
        let mut s = session;
        let session = loop {
            match Arc::try_unwrap(s) {
                Ok(x) => break x,
                Err(back) => {
                    s = back;
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        };
        stop(session);
        d.set();
    });
    done
}

/// Answers `stop` for a stopping session: `stopped` once it drained, or at
/// [`STOP_ANSWER_WITHIN`] with a recoverable `asr_failed` before it. Stopped is a drain boundary:
/// no segment from this session may follow it. A session that takes too long goes on writing
/// its audio in the background (`diarize`, `retranscribe` and `shutdown` wait for it), but sends
/// nothing more. The model is then unloaded unless another capture started.
pub fn answer_stop(done: Arc<StopSignal>, models: &SpeechModels, active: &Arc<AtomicBool>) {
    if !done.wait(Some(STOP_ANSWER_WITHIN)) {
        done.output.close();
        log::warn("the session is still draining: answering `stopped`, its audio is still being written");
        log::send(&Outgoing::Error { code: ErrorCode::AsrFailed, message: STILL_DRAINING.into(), recoverable: true });
    }
    log::info("capture stopped");
    log::send(&Outgoing::State(CaptureState::Stopped));
    // Retour au niveau de repos, jamais pendant que les derniers énoncés sont transcrits.
    let (models, active) = (models.clone(), active.clone());
    std::thread::spawn(move || {
        done.wait(None);
        unload_if_idle(&models, &active);
    });
}

/// Frees the transcription model unless a capture runs: memory goes back to its idle level.
pub fn unload_if_idle(models: &SpeechModels, active: &AtomicBool) {
    if !active.load(Ordering::SeqCst) {
        models.unload();
    }
}

/// Transcribes a wake word test's recording and sends `wake_test`, or `wake_test_failed`.
pub fn finish_wake_test(recognizer: Result<Arc<models::Recognizer>, (String, bool)>, samples: Vec<f32>) {
    let recognizer = match recognizer {
        Ok(r) => r,
        Err((msg, _)) => {
            log::send(&Outgoing::Error {
                code: ErrorCode::WakeTestFailed,
                message: format!("Modèle de transcription indisponible : {msg}"),
                // The next test or `start` tries the model again.
                recoverable: true,
            });
            return;
        }
    };
    // Transcription brute, sans correction par le vocabulaire (c'est ce qu'on teste).
    match recognizer.transcribe(&samples) {
        Ok(text) => log::send(&Outgoing::WakeTest { text: text.trim().to_string() }),
        Err(e) => log::send(&Outgoing::Error {
            code: ErrorCode::WakeTestFailed,
            message: format!("Transcription du test impossible : {e:#}"),
            recoverable: true,
        }),
    }
}

fn wait_pending(pending: Option<Arc<StopSignal>>) {
    if let Some(p) = pending {
        p.wait(None);
    }
}

/// `diarize`: speaker turns of a meeting's `them.wav`, once the capture that writes it stopped.
pub fn diarize(pending: Option<Arc<StopSignal>>, meeting_id: String, dir: PathBuf, file: String) {
    // Le fichier n'est complet qu'une fois la capture arrêtée.
    wait_pending(pending);
    let path = dir.join(&file);
    if !path.is_file() {
        log::send(&Outgoing::Error {
            code: ErrorCode::DiarizeFailed,
            message: format!("Diarisation impossible : Fichier audio introuvable : {}", path.display()),
            recoverable: true,
        });
        return;
    }
    let samples = match crate::wav::load_mono_16k(&path) {
        Ok(s) => s,
        Err(e) => {
            log::send(&Outgoing::Error {
                code: ErrorCode::DiarizeFailed,
                message: format!("Diarisation impossible : {e:#}"),
                recoverable: true,
            });
            return;
        }
    };
    // Personne n'a parlé côté appel (fichier vide ou silencieux) : rien à attribuer.
    if samples.len() < 16_000 || crate::levels::dbfs(&samples) < -70.0 {
        log::info(&format!("diarisation : aucune voix dans {file}"));
        log::send(&Outgoing::Diarization { meeting_id, turns: vec![] });
        return;
    }
    let started = Instant::now();
    match models::diarize(&samples) {
        Ok(raw) => {
            let turns = crate::post::turns(&raw, 0.3);
            let speakers: std::collections::HashSet<&str> = turns.iter().map(|t| t.speaker.as_str()).collect();
            log::info(&format!(
                "diarisation : {} tours, {} locuteurs, {:.1} s",
                turns.len(),
                speakers.len(),
                started.elapsed().as_secs_f64()
            ));
            log::send(&Outgoing::Diarization { meeting_id, turns });
        }
        Err(e) => {
            let msg = format!("{e:#}");
            log::error(&format!("diarisation : {msg}"));
            let prefix = if msg.contains("téléchargement") || msg.contains("chargement") {
                "Modèles de diarisation indisponibles"
            } else {
                "Diarisation impossible"
            };
            log::send(&Outgoing::Error { code: ErrorCode::DiarizeFailed, message: format!("{prefix} : {msg}"), recoverable: true });
        }
    }
}

/// `retranscribe`: the meeting's sentences again with the end-of-meeting model.
pub fn retranscribe(
    pending: Option<Arc<StopSignal>>,
    meeting_id: String,
    dir: PathBuf,
    language: String,
    vocabulary: Vec<String>,
    items: Vec<steno_protocol::RetranscribeItem>,
) {
    wait_pending(pending);
    let started = Instant::now();
    let recognizer = match models::FinalRecognizer::load(&language) {
        Ok(r) => r,
        Err(e) => {
            log::error(&format!("modèle de retranscription : {e:#}"));
            log::send(&Outgoing::Error {
                code: ErrorCode::RetranscribeFailed,
                message: format!("Retranscription impossible : {e:#}"),
                recoverable: true,
            });
            return;
        }
    };
    log::info(&format!("modèle de retranscription {} prêt en {:.1} s", recognizer.name, started.elapsed().as_secs_f64()));
    let corrector = crate::filters::VocabularyCorrector::new(&vocabulary);
    let out = crate::post::run(
        &items,
        &dir,
        |s| recognizer.transcribe(s),
        |t| corrector.correct(&crate::filters::normalize_letters(t, Some(&language))),
        crate::wav::WavClipReader::open,
    );
    log::send(&Outgoing::Retranscription { meeting_id, items: out });
}

/// What `start` tells the core when the live transcription model is not on disk yet: its first
/// download (≈ 490 MB) takes minutes, during which nothing is transcribed. `None` when it is there.
/// Sent as a recoverable `model_missing` (docs/contracts.md §2); the core shows it until the first
/// sentence. `--prefetch-models` (run by the install script) avoids it.
pub fn live_model_notice(dir: &std::path::Path) -> Option<String> {
    (!models::Asset::Parakeet.present(dir)).then(|| {
        "Première utilisation : téléchargement du modèle de transcription (≈ 490 Mo, une seule fois). \
         La transcription en direct commencera à la fin du téléchargement, dans quelques minutes."
            .to_string()
    })
}

/// The `transcribe_file` in progress (one at a time): its request id and cancellation flag.
#[derive(Debug, Clone, Default)]
pub struct FileJobs(Arc<Mutex<Option<(String, Cancel)>>>);

impl FileJobs {
    /// Starts a `transcribe_file` on a thread of its own; a second request while one runs is refused.
    pub fn start(&self, request: FileRequest, models: &SpeechModels, active: &Arc<AtomicBool>) {
        let cancel = Cancel::default();
        {
            let mut job = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if job.is_some() {
                log::send(&Outgoing::Error {
                    code: ErrorCode::FileFailed,
                    message: "Une transcription de fichier est déjà en cours.".into(),
                    recoverable: true,
                });
                return;
            }
            *job = Some((request.request_id.clone(), cancel.clone()));
        }
        let (job, models, active) = (self.0.clone(), models.clone(), active.clone());
        let spawned = std::thread::Builder::new().name("steno.file".into()).spawn(move || {
            crate::filejob::run(request, cancel, &models);
            *job.lock().unwrap_or_else(|e| e.into_inner()) = None;
            unload_if_idle(&models, &active);
        });
        if let Err(e) = spawned {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
            log::send(&Outgoing::Error {
                code: ErrorCode::FileFailed,
                message: format!("Transcription du fichier impossible : {e}"),
                recoverable: true,
            });
        }
    }

    /// `cancel_file`: cancels the job `request_id`, or answers at once when none runs under it.
    pub fn cancel(&self, request_id: &str) {
        let job = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match job.as_ref() {
            Some((id, cancel)) if *id == request_id => {
                log::info(&format!("transcribe_file {request_id}: cancelling"));
                cancel.cancel();
            }
            // Nothing runs under that id: the core gets its answer at once.
            _ => log::send(&Outgoing::Error {
                code: ErrorCode::FileCancelled,
                message: "Transcription du fichier annulée.".into(),
                recoverable: true,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #327: the first meeting after a package install downloaded the model without a word.
    #[test]
    fn start_says_when_the_live_model_must_be_downloaded_first() {
        let d = tempfile::tempdir().unwrap();
        let notice = live_model_notice(d.path()).expect("no notice while the model is missing");
        assert!(notice.contains("490 Mo"), "the size is shown: {notice}");
        assert!(!notice.to_lowercase().contains("retranscription"), "the core would take it for a retranscription error");

        let parakeet = d.path().join(models::PARAKEET);
        std::fs::create_dir_all(&parakeet).unwrap();
        for f in ["encoder.int8.onnx", "tokens.txt"] {
            std::fs::write(parakeet.join(f), b"").unwrap();
        }
        assert_eq!(live_model_notice(d.path()), None);
    }

    #[test]
    fn a_session_is_stopped_once_the_last_strong_reference_is_its_own() {
        let session = Arc::new(7_u32);
        let weak = Arc::downgrade(&session);
        let extra = session.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let done = stop_in_background(session, SessionOutput::default(), move |s| {
            let _ = tx.send(s);
        });
        assert!(!done.wait(Some(Duration::from_millis(100))), "stopped while another reference lives");
        drop(extra);
        assert!(done.wait(Some(Duration::from_secs(5))));
        assert_eq!(rx.recv().unwrap(), 7);
        assert!(weak.upgrade().is_none());
    }
}
