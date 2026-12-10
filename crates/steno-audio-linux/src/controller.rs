//! Contrôleur du mode protocole : reçoit les commandes, pilote la session de capture, relaie la
//! surveillance des apps de visio (`watch` → `call`), les permissions, les périphériques
//! (`devices`, `set_input`) et le signal sonore (`play`). Port de `Controller.swift`.
//!
//! Une seule boucle (thread principal) traite dans l'ordre : lignes de stdin, événements du
//! serveur son, événements du moniteur d'appels, minuterie. Les travaux longs (test du mot
//! d'appel, diarisation, retranscription, calendrier) partent dans des threads.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, select, unbounded};

use crate::calls::{CallMonitor, CallSnapshot, MonitorEvent};
use crate::capture::{Session, SessionConfig, SessionOutput, TapTargets};
use crate::pulse::{DeviceSnapshot, Pulse, PulseEvent, RecordSource};
use steno_audio_common::calls::resolve_capture;
use steno_audio_common::log;
use steno_audio_common::models::{self, SpeechModels};
use steno_audio_common::protocol::{self, Command, Outgoing, PermissionsSnapshot, StartOptions, selection_label};
use steno_protocol::{AudioDevices, CaptureState, ErrorCode, PermissionValue};

pub(crate) static SHUTDOWN: AtomicBool = AtomicBool::new(false);

/// Timer step while a capture runs or a device refresh is pending.
const TICK: Duration = Duration::from_millis(200);
/// Timer step otherwise: only to notice a SIGTERM / SIGINT (its handler can only set
/// [`SHUTDOWN`]), so an idle sidecar wakes up once a second instead of five times.
const IDLE_TICK: Duration = Duration::from_secs(1);
/// Longest `stop` waits for the session to drain before answering `stopped`: the core waits 5 s,
/// then replaces this process, and the audio not yet written would be lost with it.
const STOP_ANSWER_WITHIN: Duration = Duration::from_millis(4_500);
/// Sent before `stopped` when the session is still draining at [`STOP_ANSWER_WITHIN`].
const STILL_DRAINING: &str =
    "La fin de la réunion était encore en cours de traitement à l'arrêt : ses dernières phrases peuvent manquer à la transcription.";

/// Pure decision (tested): how long until the next timer step.
fn tick_interval(session: bool, devices_due: bool) -> Duration {
    if session || devices_due { TICK } else { IDLE_TICK }
}

/// The range of a `calendar_events` request.
type CalendarRange = (jiff::ZonedDateTime, jiff::ZonedDateTime);

/// The thread that answers the calendar requests, one at a time and in their order: reading and
/// expanding large calendars never runs several times at once next to the recording.
fn calendar_worker() -> Sender<CalendarRange> {
    let (tx, rx) = unbounded::<CalendarRange>();
    std::thread::spawn(move || {
        for (start, end) in rx {
            log::send(&Outgoing::Calendar { events: crate::calendar::events(&start, &end) });
        }
    });
    tx
}

/// Fin d'un arrêt de capture (les WAV ne sont complets qu'à ce moment).
#[derive(Default)]
struct StopSignal {
    done: Mutex<bool>,
    cv: Condvar,
    /// The stopping session's output, closed when `stopped` cannot wait for it.
    output: SessionOutput,
}

impl StopSignal {
    fn set(&self) {
        *self.done.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.cv.notify_all();
    }
    fn wait(&self, timeout: Option<Duration>) -> bool {
        let g = self.done.lock().unwrap_or_else(|e| e.into_inner());
        match timeout {
            Some(t) => *self.cv.wait_timeout_while(g, t, |d| !*d).unwrap_or_else(|e| e.into_inner()).0,
            None => *self.cv.wait_while(g, |d| !*d).unwrap_or_else(|e| e.into_inner()),
        }
    }
}

pub(crate) struct Controller {
    pulse: Pulse,
    pulse_events: Receiver<PulseEvent>,
    monitor: CallMonitor,
    monitor_events: Receiver<MonitorEvent>,
    models: SpeechModels,
    session: Option<Arc<Session>>,
    session_active: Arc<AtomicBool>,
    pending_stop: Option<Arc<StopSignal>>,
    mic_muted: bool,
    input_selection: Option<String>,
    capture_request: Vec<String>,
    devices: DeviceSnapshot,
    last_devices: Option<AudioDevices>,
    devices_due: Option<Instant>,
    snapshot: CallSnapshot,
    connected: bool,
    /// An X server answered the last check (boot, `permissions`, `request_permission`).
    x11_reachable: bool,
    shutting_down: bool,
    calendar_jobs: Sender<CalendarRange>,
    /// The `transcribe_file` in progress (one at a time): its request id and cancellation flag.
    file_job: Arc<Mutex<Option<(String, steno_audio_common::media::Cancel)>>>,
}

impl Controller {
    pub(crate) fn new() -> Controller {
        let (pulse, pulse_events) = Pulse::start();
        let (mtx, monitor_events) = unbounded();
        let monitor = CallMonitor::start(pulse.clone(), mtx);
        Controller {
            pulse,
            pulse_events,
            monitor,
            monitor_events,
            models: SpeechModels::default(),
            session: None,
            session_active: Arc::new(AtomicBool::new(false)),
            pending_stop: None,
            mic_muted: false,
            input_selection: None,
            capture_request: vec![],
            devices: DeviceSnapshot::default(),
            last_devices: None,
            devices_due: None,
            snapshot: CallSnapshot::default(),
            connected: false,
            x11_reachable: false,
            shutting_down: false,
            calendar_jobs: calendar_worker(),
            file_job: Arc::default(),
        }
    }

    fn permissions(&self) -> PermissionsSnapshot {
        // Pas d'autorisation à accorder sous Linux : micro et son des apps sont accessibles dès
        // que le serveur son répond. Le titre de l'appel passe par X11 (XWayland sous Wayland).
        let audio = if self.connected { PermissionValue::Granted } else { PermissionValue::Unknown };
        PermissionsSnapshot {
            microphone: audio,
            system_audio: audio,
            accessibility: if self.x11_reachable { PermissionValue::Granted } else { PermissionValue::Unknown },
            calendar: crate::calendar::status(),
        }
    }

    fn refresh_devices(&mut self) -> bool {
        match self.pulse.devices() {
            Ok(d) => {
                self.devices = d;
                true
            }
            Err(e) => {
                log::debug(&format!("périphériques : {e:#}"));
                false
            }
        }
    }

    fn emit_devices(&mut self, force: bool) {
        let list = AudioDevices { inputs: self.devices.inputs.clone(), outputs: self.devices.outputs.clone() };
        if force || self.last_devices.as_ref() != Some(&list) {
            log::send(&Outgoing::Devices(list.clone()));
            self.last_devices = Some(list);
        }
    }

    /// Démarrage : `ready`, `permissions`, `devices`, surveillance des apps.
    fn boot(&mut self) {
        // Attend la connexion au serveur son (au plus 3 s) pour annoncer un état juste.
        let deadline = Instant::now() + Duration::from_secs(3);
        while !self.connected && Instant::now() < deadline {
            if let Ok(PulseEvent::Connected) = self.pulse_events.recv_timeout(Duration::from_millis(100)) {
                self.connected = true;
            }
        }
        log::send(&Outgoing::Ready { version: protocol::VERSION.into(), asr: models::ASR_NAME.into() });
        self.x11_reachable = crate::x11::reachable();
        log::send(&Outgoing::Permissions(self.permissions()));
        if self.connected {
            self.refresh_devices();
        } else {
            log::warn("serveur son injoignable au démarrage (PulseAudio ou PipeWire avec pipewire-pulse) : nouvel essai en arrière-plan");
        }
        self.emit_devices(true);
        if std::env::var("STENO_PRELOAD_MODELS").as_deref() == Ok("1") {
            self.models.preload();
        }
        log::info(&format!(
            "prêt (steno-audio {}, ASR {}, modèles dans {})",
            protocol::VERSION,
            models::ASR_NAME,
            models::models_dir().display()
        ));
    }

    /// Serves the protocol until `shutdown`, the end of stdin or a signal, then returns the
    /// process exit code to `main`, so the controller and its owners are dropped normally.
    pub(crate) fn run(mut self, lines: Receiver<Option<String>>) -> i32 {
        self.boot();
        let mut next_tick = Instant::now() + TICK;
        loop {
            if SHUTDOWN.load(Ordering::SeqCst) {
                self.shutdown("signal");
            }
            if self.shutting_down {
                return 0;
            }
            let now = Instant::now();
            next_tick = next_tick.min(now + tick_interval(self.session.is_some(), self.devices_due.is_some()));
            if now >= next_tick {
                self.tick();
                next_tick = Instant::now() + tick_interval(self.session.is_some(), self.devices_due.is_some());
                continue;
            }
            select! {
                recv(lines) -> l => match l {
                    Ok(Some(line)) => self.handle_line(&line),
                    Ok(None) | Err(_) => self.shutdown("fin de stdin"),
                },
                recv(self.pulse_events) -> e => if let Ok(e) = e { self.pulse_event(e) },
                recv(self.monitor_events) -> e => if let Ok(e) = e { self.monitor_event(e) },
                default(next_tick.saturating_duration_since(now)) => {}
            }
        }
    }

    fn tick(&mut self) {
        if let Some(t) = self.devices_due
            && Instant::now() >= t
        {
            self.devices_due = None;
            if self.refresh_devices() {
                self.emit_devices(false);
                if let Some(s) = &self.session {
                    s.devices_changed(&self.devices);
                }
            }
        }
        if let Some(s) = self.session.clone() {
            let pulse = self.pulse.clone();
            s.tick(|| pulse.devices().ok());
        }
    }

    fn pulse_event(&mut self, e: PulseEvent) {
        match e {
            PulseEvent::Connected => {
                self.connected = true;
                self.refresh_devices();
                self.emit_devices(false);
                log::send(&Outgoing::Permissions(self.permissions()));
                // Serveur redémarré pendant une écoute : micro et flux des apps sont rouverts.
                if let Some(s) = &self.session {
                    s.reconnected(&self.devices);
                }
                self.monitor.poke();
            }
            PulseEvent::Disconnected => {
                if self.connected {
                    self.connected = false;
                    log::send(&Outgoing::Permissions(self.permissions()));
                }
            }
            PulseEvent::DevicesChanged => {
                // Anti-rebond : un branchement produit une rafale d'événements.
                self.devices_due.get_or_insert(Instant::now() + Duration::from_millis(300));
            }
            PulseEvent::ClientsChanged => self.monitor.poke(),
            PulseEvent::StreamEnded(id) => {
                if let Some(s) = self.session.clone() {
                    self.refresh_devices();
                    s.stream_ended(id, &self.devices);
                }
            }
        }
    }

    fn targets(&self, snapshot: &CallSnapshot) -> TapTargets {
        let (apps, _) = resolve_capture(&self.capture_request, &snapshot.watched());
        let ids: Vec<String> = apps.iter().map(|a| a.id.clone()).collect();
        TapTargets { app_names: apps.iter().map(|a| a.name.clone()).collect(), streams: snapshot.streams(&ids) }
    }

    fn monitor_event(&mut self, e: MonitorEvent) {
        match e {
            MonitorEvent::Call { app, active, title } => log::send(&Outgoing::Call { active, app: app.id, title }),
            MonitorEvent::Snapshot(snap) => {
                if let Some(s) = self.session.clone() {
                    let t = self.targets(&snap);
                    if snap.apps.iter().any(|a| !a.streams.is_empty()) || !t.streams.is_empty() {
                        self.refresh_devices();
                    }
                    s.update_targets(t, &self.devices);
                }
                self.snapshot = snap;
            }
        }
    }

    fn handle_line(&mut self, line: &str) {
        match protocol::parse(line) {
            Ok(cmd) => self.handle(cmd),
            Err(e) => {
                log::warn(&format!("commande rejetée : {}", e.message()));
                log::send(&Outgoing::Error { code: ErrorCode::BadCommand, message: e.message(), recoverable: true });
            }
        }
    }

    fn handle(&mut self, cmd: Command) {
        if self.shutting_down {
            return;
        }
        match cmd {
            Command::Watch(apps) => {
                log::info(&format!(
                    "apps surveillées : {}",
                    if apps.is_empty() { "aucune".into() } else { apps.iter().map(|a| a.id.as_str()).collect::<Vec<_>>().join(", ") }
                ));
                self.monitor.set_apps(apps);
            }
            Command::Start(o) => self.start(o),
            Command::SetInput(sel) => {
                self.input_selection = sel.clone();
                match self.session.clone() {
                    Some(s) => {
                        log::info(&format!("set_input : micro {}", selection_label(&sel)));
                        self.refresh_devices();
                        s.set_input(sel, &self.devices);
                    }
                    None => log::info(&format!("set_input hors capture : micro {} mémorisé pour le prochain start", selection_label(&sel))),
                }
            }
            Command::Devices => {
                self.refresh_devices();
                self.emit_devices(true);
            }
            Command::Play { device, .. } => {
                // Sortie introuvable : sortie par défaut.
                let device = device.filter(|d| self.devices.outputs.iter().any(|o| &o.id == d));
                self.pulse.play(device, crate::devices::detect_tone(), crate::devices::TONE_RATE);
            }
            Command::Stop => self.stop(),
            Command::Aside(on) => {
                if let Some(s) = &self.session {
                    s.set_aside(on);
                }
                log::info(&format!("aparté {}", if on { "activé" } else { "désactivé" }));
            }
            Command::Pause => {
                if let Some(s) = &self.session {
                    s.set_paused(true);
                    log::info("écoute en pause");
                    log::send(&Outgoing::State(CaptureState::Paused));
                }
            }
            Command::Resume => {
                if let Some(s) = &self.session {
                    s.set_paused(false);
                    log::info("écoute reprise");
                    log::send(&Outgoing::State(CaptureState::Listening));
                }
            }
            Command::Mute(on) => {
                self.mic_muted = on;
                if let Some(s) = &self.session {
                    s.set_muted(on);
                }
                log::info(&format!("micro {} dans Sténo", if on { "coupé" } else { "rétabli" }));
            }
            Command::WakeTest { seconds } => self.wake_test(seconds),
            Command::Diarize { meeting_id, audio_dir, file } => {
                let pending = self.pending_stop.clone();
                std::thread::spawn(move || diarize(pending, meeting_id, PathBuf::from(audio_dir), file));
            }
            Command::Retranscribe { meeting_id, audio_dir, language, vocabulary, items } => {
                let pending = self.pending_stop.clone();
                std::thread::spawn(move || retranscribe(pending, meeting_id, PathBuf::from(audio_dir), language, vocabulary, items));
            }
            Command::TranscribeFile(request) => self.transcribe_file(request),
            Command::CancelFile { request_id } => {
                let job = self.file_job.lock().unwrap_or_else(|e| e.into_inner());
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
            Command::Permissions => {
                self.x11_reachable = crate::x11::reachable();
                log::send(&Outgoing::Permissions(self.permissions()));
            }
            Command::RequestPermission(kind) => {
                // Aucune invite système sous Linux : on renvoie l'état courant.
                log::info(&format!("request_permission {kind} : aucune autorisation à demander sous Linux"));
                self.x11_reachable = crate::x11::reachable();
                log::send(&Outgoing::Permissions(self.permissions()));
            }
            Command::CalendarEvents { from, to } => {
                let tz = jiff::tz::TimeZone::system();
                let start = from.map_or_else(jiff::ZonedDateTime::now, |t| t.to_zoned_datetime(tz.clone()));
                let end = to.map_or_else(|| start.saturating_add(jiff::SignedDuration::from_hours(7 * 24)), |t| t.to_zoned_datetime(tz));
                if let Err(unsent) = self.calendar_jobs.send((start, end)) {
                    // The worker died on an earlier request: a new one takes over.
                    self.calendar_jobs = calendar_worker();
                    let _ = self.calendar_jobs.send(unsent.into_inner());
                }
            }
            Command::Shutdown => self.shutdown("commande shutdown"),
        }
    }

    /// Starts a `transcribe_file` on a thread of its own; a second request while one runs is refused.
    fn transcribe_file(&mut self, request: protocol::FileRequest) {
        let cancel = steno_audio_common::media::Cancel::default();
        {
            let mut job = self.file_job.lock().unwrap_or_else(|e| e.into_inner());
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
        let (job, models, active) = (self.file_job.clone(), self.models.clone(), self.session_active.clone());
        let spawned = std::thread::Builder::new().name("steno.file".into()).spawn(move || {
            steno_audio_common::filejob::run(request, cancel, &models);
            *job.lock().unwrap_or_else(|e| e.into_inner()) = None;
            unload_if_idle(&models, &active);
        });
        if let Err(e) = spawned {
            *self.file_job.lock().unwrap_or_else(|e| e.into_inner()) = None;
            log::send(&Outgoing::Error {
                code: ErrorCode::FileFailed,
                message: format!("Transcription du fichier impossible : {e}"),
                recoverable: true,
            });
        }
    }

    fn start(&mut self, o: StartOptions) {
        if let Some(s) = self.session.clone() {
            log::warn("start reçu alors que la capture tourne déjà : ignoré (sauf input_device)");
            if let Some(sel) = o.input_device
                && sel != self.input_selection
            {
                self.input_selection = sel.clone();
                self.refresh_devices();
                s.set_input(sel, &self.devices);
            }
            log::send(&Outgoing::State(CaptureState::Listening));
            return;
        }
        self.models.retry_if_failed();
        self.models.preload();
        if let Some(sel) = o.input_device {
            self.input_selection = sel;
        }
        self.capture_request = o.apps.clone();
        // Relevé frais : le dernier relevé du minuteur peut dater de 2 s ou précéder un `watch`.
        let snapshot = self.monitor.scan_now();
        let (apps, unknown) = resolve_capture(&self.capture_request, &snapshot.watched());
        if !unknown.is_empty() {
            log::warn(&format!("start.apps : app(s) non surveillée(s) ignorée(s) : {}", unknown.join(", ")));
        }
        let targets = self.targets(&snapshot);
        self.snapshot = snapshot;
        self.refresh_devices();
        let cfg = SessionConfig {
            vocabulary: o.vocabulary.clone(),
            silence_ms: o.silence_ms,
            keep_audio: o.keep_audio,
            audio_dir: o.audio_dir.as_ref().map(PathBuf::from),
            input_device: self.input_selection.clone(),
            room: o.room,
            language: o.language.clone(),
        };
        // Acknowledge the new session before its audio callbacks can emit segments.
        log::send(&Outgoing::State(CaptureState::Listening));
        if let Some(message) = live_model_notice(&models::models_dir()) {
            log::info("live transcription model missing: downloading it before the first sentence");
            log::send(&Outgoing::Error { code: ErrorCode::ModelMissing, message, recoverable: true });
        }
        let session = Session::start(cfg, self.pulse.clone(), self.models.clone(), self.mic_muted, &self.devices, targets);
        self.session = Some(Arc::new(session));
        self.session_active.store(true, Ordering::SeqCst);
        log::info(&format!(
            "capture démarrée (micro {}, {}, silence {} ms, vocabulaire {} mots, audio {})",
            selection_label(&self.input_selection),
            if o.room {
                "présentiel".to_string()
            } else {
                format!("apps {}", apps.iter().map(|a| a.id.as_str()).collect::<Vec<_>>().join(", "))
            },
            o.silence_ms,
            o.vocabulary.len(),
            if o.keep_audio { "conservé" } else { "non conservé" }
        ));
    }

    fn stop_session(&mut self) -> Option<Arc<StopSignal>> {
        let s = self.session.take()?;
        self.session_active.store(false, Ordering::SeqCst);
        // The end of the session must not wait for a model download (minutes on a slow link).
        self.models.interrupt_waits();
        let done = Arc::new(StopSignal { output: s.output(), ..Default::default() });
        self.pending_stop = Some(done.clone());
        let d = done.clone();
        std::thread::spawn(move || {
            // Seul le contrôleur détient la session (les tests du mot d'appel n'ont qu'une référence faible).
            let mut s = s;
            let session = loop {
                match Arc::try_unwrap(s) {
                    Ok(x) => break x,
                    Err(back) => {
                        s = back;
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
            };
            session.stop();
            d.set();
        });
        Some(done)
    }

    fn stop(&mut self) {
        let Some(done) = self.stop_session() else {
            log::send(&Outgoing::State(CaptureState::Stopped));
            return;
        };
        // Stopped is a drain boundary: no segment from this session may follow it. A session that
        // takes too long goes on writing its audio in the background (`diarize`, `retranscribe`
        // and `shutdown` wait for it), but sends nothing more.
        if !done.wait(Some(STOP_ANSWER_WITHIN)) {
            done.output.close();
            log::warn("the session is still draining: answering `stopped`, its audio is still being written");
            log::send(&Outgoing::Error { code: ErrorCode::AsrFailed, message: STILL_DRAINING.into(), recoverable: true });
        }
        log::info("capture stopped");
        log::send(&Outgoing::State(CaptureState::Stopped));
        // Retour au niveau de repos, jamais pendant que les derniers énoncés sont transcrits.
        let (models, active) = (self.models.clone(), self.session_active.clone());
        std::thread::spawn(move || {
            done.wait(None);
            unload_if_idle(&models, &active);
        });
    }

    fn wake_test(&mut self, seconds: f64) {
        let models = self.models.clone();
        let dur = Duration::from_secs_f64(seconds);
        if let Some(s) = &self.session {
            let id = s.collector_start();
            let weak = Arc::downgrade(s);
            std::thread::spawn(move || {
                std::thread::sleep(dur);
                let samples = weak.upgrade().map(|s| s.collector_take(id)).unwrap_or_default();
                // During a session, the session's own retry policy applies.
                finish_wake_test(models.recognizer(), samples);
            });
            return;
        }
        let (pulse, device) = (self.pulse.clone(), self.input_selection.clone().filter(|d| self.devices.inputs.iter().any(|i| &i.id == d)));
        let active = self.session_active.clone();
        std::thread::spawn(move || {
            let buf = Arc::new(Mutex::new(Vec::<f32>::new()));
            let b = buf.clone();
            match pulse
                .open(RecordSource::Source(device), Box::new(move |s| b.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&s)))
            {
                Ok((id, _)) => {
                    std::thread::sleep(dur);
                    pulse.close(id);
                }
                Err(e) => {
                    log::send(&Outgoing::Error {
                        code: ErrorCode::WakeTestFailed,
                        message: format!("Micro indisponible pour le test : {e:#}"),
                        recoverable: true,
                    });
                    return;
                }
            }
            let samples = std::mem::take(&mut *buf.lock().unwrap_or_else(|e| e.into_inner()));
            finish_wake_test(models.recognizer_for_wake_test(), samples);
            // A test from Settings outside any capture: like the end of a capture, the idle
            // sidecar does not keep the model in memory (a capture started meanwhile keeps it).
            unload_if_idle(&models, &active);
        });
    }

    /// Clean stop: call monitoring stopped, capture cut (segments flushed within 5 s when
    /// possible); `run` then returns. Diarization, retranscription and calendar threads are
    /// not joined: they can take minutes, and the core kills the sidecar after its own grace.
    fn shutdown(&mut self, reason: &str) {
        if !self.shutting_down {
            self.shutting_down = true;
            log::info(&format!("arrêt ({reason})"));
            self.monitor.stop();
            if let Some(done) = self.stop_session() {
                done.wait(Some(Duration::from_secs(5)));
                log::send(&Outgoing::State(CaptureState::Stopped));
            } else if let Some(done) = &self.pending_stop {
                // A session already answered `stopped` may still be writing its audio.
                done.wait(Some(Duration::from_secs(5)));
            }
        }
    }
}

/// Frees the transcription model unless a capture runs: memory goes back to its idle level.
fn unload_if_idle(models: &SpeechModels, active: &AtomicBool) {
    if !active.load(Ordering::SeqCst) {
        models.unload();
    }
}

fn finish_wake_test(recognizer: Result<Arc<models::Recognizer>, (String, bool)>, samples: Vec<f32>) {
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

fn diarize(pending: Option<Arc<StopSignal>>, meeting_id: String, dir: PathBuf, file: String) {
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
    let samples = match steno_audio_common::wav::load_mono_16k(&path) {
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
    if samples.len() < 16_000 || steno_audio_common::levels::dbfs(&samples) < -70.0 {
        log::info(&format!("diarisation : aucune voix dans {file}"));
        log::send(&Outgoing::Diarization { meeting_id, turns: vec![] });
        return;
    }
    let started = Instant::now();
    match models::diarize(&samples) {
        Ok(raw) => {
            let turns = steno_audio_common::post::turns(&raw, 0.3);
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

fn retranscribe(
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
    let corrector = steno_audio_common::filters::VocabularyCorrector::new(&vocabulary);
    let out = steno_audio_common::post::run(
        &items,
        &dir,
        |s| recognizer.transcribe(s),
        |t| corrector.correct(&steno_audio_common::filters::normalize_letters(t, Some(&language))),
        steno_audio_common::wav::WavClipReader::open,
    );
    log::send(&Outgoing::Retranscription { meeting_id, items: out });
}

/// What `start` tells the core when the live transcription model is not on disk yet: its first
/// download (≈ 490 MB) takes minutes, during which nothing is transcribed. `None` when it is there.
/// Sent as a recoverable `model_missing` (docs/contracts.md §2); the core shows it until the first
/// sentence. `--prefetch-models` (run by the install script) avoids it.
fn live_model_notice(dir: &std::path::Path) -> Option<String> {
    (!models::Asset::Parakeet.present(dir)).then(|| {
        "Première utilisation : téléchargement du modèle de transcription (≈ 490 Mo, une seule fois). \
         La transcription en direct commencera à la fin du téléchargement, dans quelques minutes."
            .to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_timer_slows_down_while_idle() {
        assert_eq!(tick_interval(false, false), IDLE_TICK);
        assert_eq!(tick_interval(true, false), TICK);
        assert_eq!(tick_interval(false, true), TICK);
        assert!(IDLE_TICK >= Duration::from_secs(1));
    }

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
}
