//! Protocol mode on Windows (docs/contracts.md §2): reads the commands, drives the capture
//! session, the device lists (`devices`, `set_input`), the permissions and the sound cue
//! (`play`). One loop on the main thread handles, in order: stdin lines, device change
//! notifications, streams Windows ended, and a timer. Long jobs (wake word test, diarization,
//! retranscription, recording import) run on threads of their own (`steno_audio_common::jobs`).
//!
//! The timer also looks for calls every 2 s, capturing or not (`calls.rs`): `watch` sets the
//! apps whose calls are announced and that a `start` captures.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, select, unbounded};
use steno_audio_common::calls::resolve_capture;
use steno_audio_common::jobs::{self, FileJobs, StopSignal};
use steno_audio_common::log;
use steno_audio_common::models::{self, SpeechModels};
use steno_audio_common::protocol::{self, Command, Outgoing, PermissionsSnapshot, StartOptions, WatchedApp, selection_label};
use steno_audio_common::session::SessionConfig;
use steno_protocol::{AudioDevices, CaptureState, ErrorCode, PermissionValue};
use wasapi::DeviceEventRegistration;

use crate::calls::{self, CallEvent, CallTracker};
use crate::devices::{self, DeviceSnapshot, DevicesChanged};
use crate::session::Session;
use crate::stream::{self, Ended, Source};
use crate::targets::{self, CaptureTarget};

/// Timer step while a capture runs or a device refresh is pending.
const TICK: Duration = Duration::from_millis(200);
/// Timer step otherwise.
const IDLE_TICK: Duration = Duration::from_secs(1);
/// How often a running capture looks at the processes (apps started or quit) and at the meters.
const SCAN_EVERY: Duration = Duration::from_secs(1);
/// Device notifications come in bursts (a headset is several endpoints).
const DEVICES_DEBOUNCE: Duration = Duration::from_millis(300);
/// How often the microphones' sessions are looked at for calls (as on Linux).
const CALL_SCAN_EVERY: Duration = Duration::from_secs(2);

fn tick_interval(session: bool, devices_due: bool) -> Duration {
    if session || devices_due { TICK } else { IDLE_TICK }
}

pub(crate) struct Controller {
    devices_events: Receiver<DevicesChanged>,
    /// Device change notifications, unregistered when dropped.
    _devices_watch: Option<DeviceEventRegistration>,
    ended_tx: Sender<Ended>,
    ended_rx: Receiver<Ended>,
    models: SpeechModels,
    session: Option<Arc<Session>>,
    session_active: Arc<AtomicBool>,
    pending_stop: Option<Arc<StopSignal>>,
    mic_muted: bool,
    input_selection: Option<String>,
    /// `start.apps`, resolved against `watched` at each scan.
    capture_request: Vec<String>,
    watched: Vec<WatchedApp>,
    devices: DeviceSnapshot,
    last_devices: Option<AudioDevices>,
    devices_due: Option<Instant>,
    next_scan: Instant,
    calls: CallTracker,
    next_call_scan: Instant,
    shutting_down: bool,
    file_jobs: FileJobs,
}

impl Controller {
    pub(crate) fn new() -> Controller {
        // COM on the main thread: device lists, meters and notifications are read from here.
        let _ = wasapi::initialize_mta();
        let (tx, devices_events) = unbounded();
        let devices_watch = match devices::watch(tx) {
            Ok(r) => Some(r),
            Err(e) => {
                log::warn(&format!("device change notifications unavailable: {e:#}"));
                None
            }
        };
        let (ended_tx, ended_rx) = unbounded();
        Controller {
            devices_events,
            _devices_watch: devices_watch,
            ended_tx,
            ended_rx,
            models: SpeechModels::default(),
            session: None,
            session_active: Arc::new(AtomicBool::new(false)),
            pending_stop: None,
            mic_muted: false,
            input_selection: None,
            capture_request: vec![],
            watched: WatchedApp::defaults(),
            devices: DeviceSnapshot::default(),
            last_devices: None,
            devices_due: None,
            next_scan: Instant::now(),
            calls: CallTracker::default(),
            next_call_scan: Instant::now(),
            shutting_down: false,
            file_jobs: FileJobs::default(),
        }
    }

    fn permissions(&self) -> PermissionsSnapshot {
        PermissionsSnapshot {
            microphone: crate::privacy_settings::microphone(),
            // Process loopback and window titles need no permission on Windows.
            system_audio: PermissionValue::Granted,
            accessibility: PermissionValue::Granted,
            // No calendar source yet: `calendar_events` answers an empty list.
            calendar: PermissionValue::Unknown,
        }
    }

    fn refresh_devices(&mut self) -> bool {
        match devices::snapshot() {
            Ok(d) => {
                self.devices = d;
                true
            }
            Err(e) => {
                log::debug(&format!("devices: {e:#}"));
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

    fn boot(&mut self) {
        log::send(&Outgoing::Ready { version: protocol::VERSION.into(), asr: models::ASR_NAME.into() });
        log::send(&Outgoing::Permissions(self.permissions()));
        self.refresh_devices();
        self.emit_devices(true);
        if std::env::var("STENO_PRELOAD_MODELS").as_deref() == Ok("1") {
            self.models.preload();
        }
        log::info(&format!(
            "ready (steno-audio {} for Windows, ASR {}, models in {})",
            protocol::VERSION,
            models::ASR_NAME,
            models::models_dir().display()
        ));
    }

    /// Serves the protocol until `shutdown` or the end of stdin, then returns the exit code.
    pub(crate) fn run(mut self, lines: Receiver<Option<String>>) -> i32 {
        self.boot();
        let mut next_tick = Instant::now() + TICK;
        loop {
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
                    Ok(None) | Err(_) => self.shutdown("end of stdin"),
                },
                recv(self.devices_events) -> e => if e.is_ok() {
                    self.devices_due.get_or_insert(Instant::now() + DEVICES_DEBOUNCE);
                },
                recv(self.ended_rx) -> e => if let Ok(e) = e {
                    match &self.session {
                        Some(s) => s.stream_ended(&e),
                        None => log::debug(&format!("stream {} ended after its session: {}", e.id, e.error)),
                    }
                },
                default(next_tick.saturating_duration_since(now)) => {}
            }
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        if let Some(t) = self.devices_due
            && now >= t
        {
            self.devices_due = None;
            if self.refresh_devices() {
                self.emit_devices(false);
                if let Some(s) = &self.session {
                    s.devices_changed(&self.devices);
                }
            }
        }
        if now >= self.next_call_scan {
            self.next_call_scan = now + CALL_SCAN_EVERY;
            self.scan_calls();
        }
        let Some(s) = self.session.clone() else { return };
        if s.mic_due(now) {
            self.refresh_devices();
            s.reopen_mic(&self.devices);
        }
        if now >= self.next_scan {
            self.next_scan = now + SCAN_EVERY;
            let procs = match crate::processes::snapshot() {
                Ok(p) => p,
                Err(e) => {
                    log::debug(&format!("process list: {e:#}"));
                    return;
                }
            };
            s.update_targets(self.targets(&procs), now);
            s.watch_silence(&procs, now);
        }
    }

    /// Looks for calls in the watched apps and sends a `call` event for each change. The
    /// process list is only read when some other process records a microphone, and the windows
    /// only when a call needs a title.
    fn scan_calls(&mut self) {
        let recording: Vec<u32> = devices::recording_sessions()
            .unwrap_or_else(|e| {
                log::debug(&format!("microphone sessions: {e:#}"));
                vec![]
            })
            .into_iter()
            .map(|s| s.pid)
            .collect();
        let self_pid = std::process::id();
        let procs = if calls::needs_processes(&recording, self_pid) {
            crate::processes::snapshot().unwrap_or_else(|e| {
                log::debug(&format!("process list: {e:#}"));
                vec![]
            })
        } else {
            vec![]
        };
        let activity = calls::activity(&recording, &procs, &self.watched, self_pid);
        let mut windows = None;
        let events =
            self.calls.update(&activity, |app| calls::call_title(app, windows.get_or_insert_with(crate::window_titles::top_level_windows)));
        for e in events {
            announce(&e);
        }
    }

    /// The apps a `start` captures (its `apps`, or every watched app).
    fn capture_apps(&self) -> (Vec<WatchedApp>, Vec<String>) {
        resolve_capture(&self.capture_request, &self.watched)
    }

    fn targets(&self, procs: &[targets::ProcEntry]) -> Vec<CaptureTarget> {
        targets::roots(procs, &self.capture_apps().0)
    }

    fn handle_line(&mut self, line: &str) {
        match protocol::parse(line) {
            Ok(cmd) => self.handle(cmd),
            Err(e) => {
                log::warn(&format!("command rejected: {}", e.message()));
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
                    "watched apps: {}",
                    if apps.is_empty() { "none".into() } else { apps.iter().map(|a| a.id.as_str()).collect::<Vec<_>>().join(", ") }
                ));
                for e in self.calls.set_apps(&self.watched, &apps) {
                    log::info(&format!("{} no longer watched during a call: end of the call announced", e.app().name));
                    log::send(&e.message());
                }
                self.watched = apps;
                self.next_call_scan = Instant::now();
            }
            Command::Start(o) => self.start(o),
            Command::SetInput(sel) => {
                self.input_selection = sel.clone();
                match self.session.clone() {
                    Some(s) => {
                        log::info(&format!("set_input: microphone {}", selection_label(&sel)));
                        self.refresh_devices();
                        s.set_input(sel, &self.devices);
                    }
                    None => {
                        log::info(&format!("set_input outside a capture: microphone {} kept for the next start", selection_label(&sel)));
                    }
                }
            }
            Command::Devices => {
                self.refresh_devices();
                self.emit_devices(true);
            }
            Command::Play { device, .. } => {
                // An output that is gone: the default one.
                let device = device.filter(|d| self.devices.outputs.iter().any(|o| &o.id == d));
                stream::play(device, steno_audio_common::devices::detect_tone(), steno_audio_common::devices::TONE_RATE);
            }
            Command::Stop => self.stop(),
            Command::Aside(on) => {
                if let Some(s) = &self.session {
                    s.set_aside(on);
                }
                log::info(&format!("aside {}", if on { "on" } else { "off" }));
            }
            Command::Pause => {
                if let Some(s) = &self.session {
                    s.set_paused(true);
                    log::info("listening paused");
                    log::send(&Outgoing::State(CaptureState::Paused));
                }
            }
            Command::Resume => {
                if let Some(s) = &self.session {
                    s.set_paused(false);
                    log::info("listening resumed");
                    log::send(&Outgoing::State(CaptureState::Listening));
                }
            }
            Command::Mute(on) => {
                self.mic_muted = on;
                if let Some(s) = &self.session {
                    s.set_muted(on);
                }
                log::info(&format!("microphone {} in Sténo", if on { "muted" } else { "unmuted" }));
            }
            Command::WakeTest { seconds } => self.wake_test(seconds),
            Command::Diarize { meeting_id, audio_dir, file } => {
                let pending = self.pending_stop.clone();
                std::thread::spawn(move || jobs::diarize(pending, meeting_id, PathBuf::from(audio_dir), file));
            }
            Command::Retranscribe { meeting_id, audio_dir, language, vocabulary, items } => {
                let pending = self.pending_stop.clone();
                std::thread::spawn(move || jobs::retranscribe(pending, meeting_id, PathBuf::from(audio_dir), language, vocabulary, items));
            }
            Command::TranscribeFile(request) => self.file_jobs.start(request, &self.models, &self.session_active),
            Command::CancelFile { request_id } => self.file_jobs.cancel(&request_id),
            Command::Permissions => log::send(&Outgoing::Permissions(self.permissions())),
            Command::RequestPermission(kind) => {
                if kind == "microphone" {
                    crate::privacy_settings::open_microphone_settings();
                } else {
                    log::info(&format!("request_permission {kind}: nothing to ask on Windows"));
                }
                log::send(&Outgoing::Permissions(self.permissions()));
            }
            // No calendar source on Windows yet: exactly one answer, empty.
            Command::CalendarEvents { .. } => log::send(&Outgoing::Calendar { events: vec![] }),
            Command::Shutdown => self.shutdown("shutdown command"),
        }
    }

    fn start(&mut self, o: StartOptions) {
        if let Some(s) = self.session.clone() {
            log::warn("start while capturing: ignored (except input_device)");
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
        let (apps, unknown) = self.capture_apps();
        if !unknown.is_empty() {
            log::warn(&format!("start.apps: apps not watched, ignored: {}", unknown.join(", ")));
        }
        let procs = crate::processes::snapshot().unwrap_or_else(|e| {
            log::warn(&format!("process list: {e:#}"));
            vec![]
        });
        let targets = if o.room { vec![] } else { targets::roots(&procs, &apps) };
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
        // Acknowledge the new session before its audio can produce segments.
        log::send(&Outgoing::State(CaptureState::Listening));
        if let Some(message) = jobs::live_model_notice(&models::models_dir()) {
            log::info("live transcription model missing: downloading it before the first sentence");
            log::send(&Outgoing::Error { code: ErrorCode::ModelMissing, message, recoverable: true });
        }
        let app_ids = apps.iter().map(|a| a.id.clone()).collect::<Vec<_>>().join(", ");
        let session = Session::start(cfg, self.models.clone(), self.mic_muted, &self.devices, apps, targets, self.ended_tx.clone());
        self.session = Some(Arc::new(session));
        self.session_active.store(true, Ordering::SeqCst);
        self.next_scan = Instant::now() + SCAN_EVERY;
        log::info(&format!(
            "capture started (microphone {}, {}, silence {} ms, vocabulary {} words, audio {})",
            selection_label(&self.input_selection),
            if o.room { "in-room meeting".to_string() } else { format!("apps {app_ids}") },
            o.silence_ms,
            o.vocabulary.len(),
            if o.keep_audio { "kept" } else { "not kept" }
        ));
    }

    fn stop_session(&mut self) -> Option<Arc<StopSignal>> {
        let s = self.session.take()?;
        self.session_active.store(false, Ordering::SeqCst);
        // The end of the session must not wait for a model download (minutes on a slow link).
        self.models.interrupt_waits();
        let output = s.output();
        // Only the controller holds the session (wake word tests keep a weak reference).
        let done = jobs::stop_in_background(s, output, Session::stop);
        self.pending_stop = Some(done.clone());
        Some(done)
    }

    fn stop(&mut self) {
        let Some(done) = self.stop_session() else {
            log::send(&Outgoing::State(CaptureState::Stopped));
            return;
        };
        jobs::answer_stop(done, &self.models, &self.session_active);
    }

    fn wake_test(&mut self, seconds: f64) {
        let models = self.models.clone();
        let duration = Duration::from_secs_f64(seconds);
        if let Some(s) = &self.session {
            let id = s.collector_start();
            let weak = Arc::downgrade(s);
            std::thread::spawn(move || {
                std::thread::sleep(duration);
                let samples = weak.upgrade().map(|s| s.collector_take(id)).unwrap_or_default();
                jobs::finish_wake_test(models.recognizer(), samples);
            });
            return;
        }
        let device = self.input_selection.clone().filter(|d| self.devices.inputs.iter().any(|i| &i.id == d));
        let (active, ended) = (self.session_active.clone(), self.ended_tx.clone());
        std::thread::spawn(move || {
            let buf = Arc::new(Mutex::new(Vec::<f32>::new()));
            let b = buf.clone();
            let sink = Box::new(move |s: Vec<f32>| b.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&s));
            match stream::open(0, Source::Microphone(device), sink, ended) {
                // Dropping the stream after the test's duration stops it.
                Ok(mic) => {
                    std::thread::sleep(duration);
                    drop(mic);
                }
                Err(e) => {
                    log::send(&Outgoing::Error {
                        code: ErrorCode::WakeTestFailed,
                        message: crate::messages::wake_test_microphone(&format!("{e:#}")),
                        recoverable: true,
                    });
                    return;
                }
            }
            let samples = std::mem::take(&mut *buf.lock().unwrap_or_else(|e| e.into_inner()));
            jobs::finish_wake_test(models.recognizer_for_wake_test(), samples);
            // As at the end of a capture, the idle sidecar does not keep the model in memory.
            jobs::unload_if_idle(&models, &active);
        });
    }

    /// Clean stop: the capture is cut (segments flushed within 5 s when possible), then `run`
    /// returns. Diarization, retranscription and import threads are not joined.
    fn shutdown(&mut self, reason: &str) {
        if !self.shutting_down {
            self.shutting_down = true;
            log::info(&format!("stopping ({reason})"));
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

/// Logs a call event (never the title at INFO: it is often the meeting's name, and steno.log
/// ends up in bug reports) and sends it.
fn announce(e: &CallEvent) {
    match e {
        CallEvent::Started { app, title } => {
            log::info(&steno_audio_common::calls::call_started_line(&app.name, title.as_deref()));
            if let Some(title) = title {
                log::debug(&format!("call {}: window title « {title} »", app.name));
            }
        }
        CallEvent::TitleFound { app, title } => log::debug(&format!("call {}: window title found « {title} »", app.name)),
        CallEvent::Ended { app } => log::info(&format!("end of the call {}", app.name)),
    }
    log::send(&e.message());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_timer_slows_down_while_idle() {
        assert_eq!(tick_interval(false, false), IDLE_TICK);
        assert_eq!(tick_interval(true, false), TICK);
        assert_eq!(tick_interval(false, true), TICK);
    }
}
