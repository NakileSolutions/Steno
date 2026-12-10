//! Session en direct : pilote le sidecar audio, le cycle de vie des réunions, l'écriture
//! des segments, l'anti-écho, le mot d'appel et l'aparté (PLAN §5.1, §6, §7.1).

mod calendar;
mod commands;
mod events;
mod post_meeting;
mod recording;
#[cfg(test)]
mod resume_tests;
mod session;
#[cfg(test)]
mod stop_tests;
#[cfg(test)]
mod tests;

pub(crate) use post_meeting::{diarize, retranscribe};
pub(crate) use recording::{open_samples, recorded_from as recording_starts_at};

use crate::core::{Inner, create_request};
use crate::echo::EchoFilter;
use crate::events::{CoreEvent, Levels};
use crate::model::{Meeting, Segment};
use crate::sidecar::{RetranscribeItem, RetranscribedItem, SidecarCommand, SidecarEvent, SidecarProcess, Turn};
use crate::wake::Detector;
use crate::wake::assembler::{Assembled, CommandAssembler, Utterance};
use crate::{db::NewSegment, now_iso};
use anyhow::{Context, Result, anyhow, bail};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

/// Commande de lancement du sidecar.
#[derive(Debug, Clone)]
pub struct SidecarSpec {
    pub program: String,
    pub args: Vec<String>,
}

pub(crate) enum LiveCmd {
    /// `in_person` : réunion en présentiel (micro seul).
    Start {
        title: Option<String>,
        in_person: bool,
        /// Project of the new meeting (or of the planned meeting picked up).
        project_id: Option<i64>,
        reply: oneshot::Sender<Result<Meeting>>,
    },
    /// The user asked to listen to the last stopped meeting again.
    Resume {
        meeting_id: String,
        reply: oneshot::Sender<Result<Meeting>>,
    },
    Stop {
        reply: oneshot::Sender<Result<()>>,
    },
    /// Aside on or off. Ignored outside a meeting: it must not carry into the next one.
    Aside(bool),
    /// Flips the session's own aside flag (`steno-app --aside`); ignored outside a meeting.
    ToggleAside,
    /// Coupe (ou rétablit) le micro dans Sténo.
    Mute(bool),
    /// Pause / reprise de l'écoute (la réunion continue, rien n'est transcrit).
    Pause(bool),
    NextConfidential(bool),
    /// Arrêt demandé à la voix ou par une demande tapée (« arrête l'écoute »).
    StopRequested,
    SettingsChanged,
    /// The process that held the heartbeat is gone: close the meeting it left live.
    CloseStale,
    WakeTest {
        seconds: u32,
        reply: oneshot::Sender<Result<String>>,
    },
    Diarize {
        meeting_id: String,
        reply: oneshot::Sender<Result<Vec<Turn>>>,
    },
    /// Événements du calendrier entre deux instants (ISO 8601).
    Calendar {
        from: Option<String>,
        to: Option<String>,
        reply: oneshot::Sender<Result<Vec<crate::planning::CalendarEvent>>>,
    },
    Retranscribe {
        meeting_id: String,
        language: String,
        items: Vec<RetranscribeItem>,
        reply: oneshot::Sender<Result<Vec<RetranscribedItem>>>,
    },
    /// Redemande l'état des permissions au sidecar.
    RefreshPermissions,
    /// Déclenche l'invite système d'un droit.
    RequestPermission(String),
    Shutdown,
}

#[derive(Clone)]
pub(crate) struct LiveHandle {
    tx: mpsc::UnboundedSender<LiveCmd>,
}

impl LiveHandle {
    pub(crate) fn send(&self, cmd: LiveCmd) -> bool {
        self.tx.send(cmd).is_ok()
    }
}

/// Délai avant de clore la commande d'aparté après le relâchement du raccourci.
const ASIDE_GRACE: Duration = Duration::from_millis(2500);
/// Minimum wait after the last private sentence before closing the aside request: the call
/// channel's copy of a loudspeaker echo arrives within it and takes the echo out of the request
/// (issue #228), the same guard as for a spoken stop command.
const ASIDE_ECHO_GUARD: Duration = crate::wake::assembler::STOP_FLUSH_AFTER;

/// A transcribed sentence received from the sidecar (`SidecarEvent::Segment`).
struct IncomingSegment<'a> {
    ts: String,
    t0: Option<f64>,
    t1: Option<f64>,
    channel: &'a str,
    text: &'a str,
    private: bool,
    /// Speaker recognized live on the "them" channel (`S3`).
    live_speaker: Option<&'a str>,
}

struct Session {
    inner: Arc<Inner>,
    sidecar: Option<SidecarProcess>,
    events: Option<mpsc::UnboundedReceiver<SidecarEvent>>,
    meeting: Option<Meeting>,
    capturing: bool,
    /// Open only after this Start is acknowledged; remains open during Stop drain.
    accepting_segments: bool,
    /// Stop sent, sidecar still draining: the published state stays `processing`.
    ending: bool,
    detector: Detector,
    assembler: CommandAssembler,
    echo: EchoFilter,
    echo_ids: HashSet<i64>,
    aside: bool,
    aside_buf: Vec<(i64, String)>,
    aside_flush_at: Option<Instant>,
    end_at: Option<Instant>,
    /// The meeting being ended was stopped by the user.
    user_stop: bool,
    /// Appels en cours (app, titre), du plus ancien au plus récent.
    calls: Vec<(String, Option<String>)>,
    /// Micro demandé au sidecar (UID, `None` = défaut du système).
    input_device: Option<String>,
    next_confidential: bool,
    mic_muted: bool,
    paused: bool,
    wake_waiters: Vec<oneshot::Sender<Result<String>>>,
    diarize_waiters: HashMap<String, oneshot::Sender<Result<Vec<Turn>>>>,
    retranscribe_waiters: HashMap<String, oneshot::Sender<Result<Vec<RetranscribedItem>>>>,
    calendar: calendar::CalendarRequests,
    restart_at: Option<Instant>,
    backoff: Duration,
    t_offset: f64,
    t_max: f64,
    /// Added to the numbers of the speakers recognised live: after a resume, the sidecar counts them
    /// from one again, and an earlier label may already carry a name.
    speaker_offset: u32,
    levels: Levels,
    last_level_emit: Instant,
    /// A meeting left live by a crash is to be closed, as soon as this session records none.
    close_stale: bool,
    /// Notice of the live model's first download (a recoverable `model_missing`), shown in
    /// `last_error` until the first sentence proves the model is ready.
    model_notice: Option<String>,
    /// Failure of the capture the user was told about (the sidecar stopped, a sentence was not
    /// saved), shown in `last_error` until a sentence is saved again.
    capture_failure: Option<String>,
}

/// `close_stale`: close a meeting left live by a crash. False when another process (the app)
/// is running and still records that meeting ([`LiveCmd::CloseStale`] follows if it goes away).
pub(crate) fn spawn(inner: Arc<Inner>, close_stale: bool) -> LiveHandle {
    let (tx, rx) = mpsc::unbounded_channel();
    let mut s = Session::new(inner, close_stale);
    let tasks = s.inner.tasks.clone();
    tasks.spawn(async move { s.run(rx).await });
    LiveHandle { tx }
}

impl Session {
    fn new(inner: Arc<Inner>, close_stale: bool) -> Self {
        let detector = Detector::new(&inner.settings().voice);
        Session {
            inner,
            sidecar: None,
            events: None,
            meeting: None,
            capturing: false,
            accepting_segments: false,
            ending: false,
            detector,
            assembler: CommandAssembler::new(),
            echo: EchoFilter::new(),
            echo_ids: HashSet::new(),
            aside: false,
            aside_buf: vec![],
            aside_flush_at: None,
            end_at: None,
            user_stop: false,
            calls: vec![],
            input_device: None,
            next_confidential: false,
            mic_muted: false,
            paused: false,
            wake_waiters: vec![],
            diarize_waiters: HashMap::new(),
            retranscribe_waiters: HashMap::new(),
            calendar: Default::default(),
            restart_at: None,
            backoff: Duration::from_secs(2),
            t_offset: 0.0,
            t_max: 0.0,
            speaker_offset: 0,
            levels: Levels { me: -90.0, them: -90.0 },
            last_level_emit: Instant::now(),
            close_stale,
            model_notice: None,
            capture_failure: None,
        }
    }
}

async fn recv_opt(rx: &mut Option<mpsc::UnboundedReceiver<SidecarEvent>>) -> Option<SidecarEvent> {
    match rx {
        Some(r) => r.recv().await,
        None => std::future::pending().await,
    }
}

/// Sortie par défaut si c'est un casque ou des écouteurs (Bluetooth, USB).
pub(crate) fn headset_default(d: &crate::sidecar::AudioDevices) -> Option<String> {
    d.outputs.iter().find(|o| o.default && matches!(o.transport.as_str(), "bluetooth" | "usb")).map(|o| o.id.clone())
}

/// Apps surveillées (activées) au format du protocole.
pub fn watch_list(audio: &crate::settings::AudioSettings) -> Vec<crate::sidecar::WatchApp> {
    audio
        .call_apps
        .iter()
        .filter(|a| a.enabled)
        .map(|a| crate::sidecar::WatchApp { id: a.id.clone(), name: a.name.clone(), bundles: a.bundles.clone() })
        .collect()
}
