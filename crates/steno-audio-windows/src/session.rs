//! Capture session on Windows, from `start` to `stop`: the microphone (« me » channel), the
//! call apps' sound (« them » channel: one process loopback per watched app's root process,
//! mixed), or the whole output when per-app capture stays silent (`fallback.rs`) or with
//! `STENO_TAP_MODE=global`. Reopens what Windows ends (device unplugged, app restarted), follows
//! `set_input` and a chosen microphone that comes back, and turns echo cancellation on or off
//! with the default output.
//!
//! The pipelines, files, levels, mixing and the aside, pause and mute switches are
//! `steno_audio_common::session`.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use steno_audio_common::aec::{self, EchoCanceller3};
use steno_audio_common::log;
use steno_audio_common::models::SpeechModels;
use steno_audio_common::protocol::{Outgoing, WatchedApp};
use steno_audio_common::session::{SessionConfig, SessionCore, SessionOutput, lock};
use steno_protocol::ErrorCode;

use crate::devices::{self, DeviceSnapshot};
use crate::endpoints::{InputChoice, choose_input};
use crate::fallback::{Observation, SilenceWatch};
use crate::messages;
use crate::stream::{self, DataSink, Ended, Source, Stream};
use crate::targets::{self, CaptureTarget, ProcEntry, RETRY_DELAY};

/// `STENO_TAP_MODE=global`: everything the default output plays, from the start, instead of
/// the call apps (the other sidecars' plan B; here also the automatic fallback).
pub(crate) fn global_mode() -> bool {
    std::env::var("STENO_TAP_MODE").as_deref() == Ok("global")
}

/// Logged when echo cancellation would be on but this build has none (built without the default
/// `aec` feature).
const AEC_UNAVAILABLE: &str = "echo cancellation unavailable in this build (built without the `aec` feature): on \
     loudspeakers the microphone also hears the participants, and only the core's echo filter drops their repeated \
     sentences; a headset avoids it";

const MIC_RETRY: Duration = Duration::from_secs(5);

/// Stream ids, unique for the whole process: an `Ended` that arrives after its session cannot be
/// mistaken for a stream of the next one. 0 is the wake word test's microphone outside a session.
static NEXT_STREAM_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
struct MicState {
    stream: Option<Stream>,
    /// The chosen microphone (`None`: the default one).
    wanted: Option<String>,
    /// The chosen microphone is missing: the default one replaces it.
    fallback: bool,
    /// When to try again after a failure or the end of the stream.
    retry_at: Option<Instant>,
}

struct AppCapture {
    target: CaptureTarget,
    stream: Stream,
    /// Loudest sample since the last silence check, as `f32` bits (non-negative floats order
    /// like their bits, so `fetch_max` works).
    peak: Arc<AtomicU32>,
    watch: SilenceWatch,
}

/// The whole output's capture: `STENO_TAP_MODE=global`, or the silence fallback.
#[derive(Default)]
struct OutputCapture {
    stream: Option<Stream>,
    /// The output the call app was heard on (`None`: the default output).
    device: Option<String>,
    retry_at: Option<Instant>,
}

#[derive(Default)]
struct AppState {
    /// The apps this session captures (`start.apps` resolved against `watch`).
    apps: Vec<WatchedApp>,
    targets: Vec<CaptureTarget>,
    /// By root process id.
    captures: HashMap<u32, AppCapture>,
    retry_at: HashMap<u32, Instant>,
    /// `Some`: the whole output is captured instead of the apps, for the rest of the session.
    output: Option<OutputCapture>,
    /// No app ran at `start`: logged once their sound is captured.
    waiting: bool,
    last_watch: Option<Instant>,
}

impl AppState {
    fn label(&self) -> String {
        let names: Vec<&str> = self.apps.iter().map(|a| a.name.as_str()).collect();
        if names.is_empty() { "aucune app".into() } else { names.join(", ") }
    }
}

pub(crate) struct Session {
    core: SessionCore,
    ended: Sender<Ended>,
    mic: Mutex<MicState>,
    apps: Mutex<AppState>,
}

impl Session {
    pub(crate) fn start(
        cfg: SessionConfig,
        models: SpeechModels,
        muted: bool,
        devices: &DeviceSnapshot,
        apps: Vec<WatchedApp>,
        targets: Vec<CaptureTarget>,
        ended: Sender<Ended>,
    ) -> Session {
        let aec = if cfg.room { None } else { initial_aec(devices.default_output_headphones) };
        let room = cfg.room;
        let wanted = cfg.input_device.clone();
        let core = SessionCore::start(cfg, models, muted, aec);
        let s = Session {
            core,
            ended,
            mic: Mutex::new(MicState { wanted, ..Default::default() }),
            apps: Mutex::new(AppState { apps, targets, ..Default::default() }),
        };
        s.open_mic(devices);
        if room {
            log::info("in-room meeting: microphone only");
            return s;
        }
        {
            let mut a = lock(&s.apps);
            if global_mode() {
                log::info("STENO_TAP_MODE=global: capturing everything the default output plays");
                a.output = Some(OutputCapture::default());
            } else if a.apps.is_empty() {
                a.waiting = true;
                s.core.report(ErrorCode::TapFailed, messages::NO_WATCHED_APP.into(), true);
            } else if a.targets.is_empty() {
                a.waiting = true;
                s.core.report(ErrorCode::TapFailed, messages::no_app_process(&a.label()), true);
            }
        }
        s.reconcile(Instant::now());
        s
    }

    fn id(&self) -> u64 {
        NEXT_STREAM_ID.fetch_add(1, Ordering::Relaxed)
    }

    // MARK: Microphone

    fn mic_sink(&self) -> DataSink {
        let shared = self.core.shared().clone();
        Box::new(move |samples: Vec<f32>| shared.on_mic(samples))
    }

    fn open_mic(&self, devices: &DeviceSnapshot) {
        let mut m = lock(&self.mic);
        // The previous stream stops before the next one opens.
        m.stream = None;
        let source = match choose_input(m.wanted.as_deref(), &devices.inputs) {
            InputChoice::Device(id) => {
                m.fallback = false;
                Source::Microphone(Some(id))
            }
            InputChoice::Default { missing: Some(id) } => {
                if !m.fallback {
                    log::send(&Outgoing::Error {
                        code: ErrorCode::DeviceMissing,
                        message: messages::microphone_missing(&id),
                        recoverable: true,
                    });
                }
                m.fallback = true;
                Source::Microphone(None)
            }
            InputChoice::Default { missing: None } => Source::Microphone(None),
        };
        match stream::open(self.id(), source, self.mic_sink(), self.ended.clone()) {
            Ok(s) => {
                log::info(&format!("microphone open: {}", s.label));
                m.stream = Some(s);
                m.retry_at = None;
            }
            Err(e) => {
                m.retry_at = Some(Instant::now() + MIC_RETRY);
                self.core.report(ErrorCode::DeviceChanged, messages::microphone_failed(&format!("{e:#}")), true);
            }
        }
    }

    /// Another microphone without stopping the capture (`None`: the default one).
    pub(crate) fn set_input(&self, wanted: Option<String>, devices: &DeviceSnapshot) {
        {
            let mut m = lock(&self.mic);
            m.wanted = wanted;
            m.fallback = false;
        }
        self.open_mic(devices);
    }

    /// The microphone is to be opened again now (it failed or ended).
    pub(crate) fn mic_due(&self, now: Instant) -> bool {
        let m = lock(&self.mic);
        m.stream.is_none() && m.retry_at.is_some_and(|t| now >= t)
    }

    pub(crate) fn reopen_mic(&self, devices: &DeviceSnapshot) {
        self.open_mic(devices);
    }

    // MARK: Call apps

    fn app_sink(&self, id: u64, peak: Arc<AtomicU32>) -> DataSink {
        let shared = self.core.shared().clone();
        Box::new(move |samples: Vec<f32>| {
            let loudest = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            peak.fetch_max(loudest.to_bits(), Ordering::Relaxed);
            shared.on_app(id, samples);
        })
    }

    fn open_app(&self, target: &CaptureTarget) -> anyhow::Result<AppCapture> {
        let id = self.id();
        let peak = Arc::new(AtomicU32::new(0));
        let stream = stream::open(id, Source::ProcessTree(target.pid), self.app_sink(id, peak.clone()), self.ended.clone())?;
        Ok(AppCapture { target: target.clone(), stream, peak, watch: SilenceWatch::default() })
    }

    /// New capture targets (process scan, every second while listening).
    pub(crate) fn update_targets(&self, targets: Vec<CaptureTarget>, now: Instant) {
        lock(&self.apps).targets = targets;
        self.reconcile(now);
    }

    /// Opens the captures wanted, closes the others, retries failures past their delay.
    fn reconcile(&self, now: Instant) {
        if self.core.cfg.room {
            return;
        }
        let mut a = lock(&self.apps);
        if let Some(out) = a.output.as_mut() {
            if out.stream.is_some() || out.retry_at.is_some_and(|t| now < t) {
                return;
            }
            out.retry_at = Some(now + RETRY_DELAY);
            let id = self.id();
            match stream::open(id, Source::Output(out.device.clone()), self.app_sink(id, Arc::default()), self.ended.clone()) {
                Ok(s) => {
                    log::info(&format!("capturing {}", s.label));
                    out.stream = Some(s);
                }
                Err(e) => {
                    // The output the app played on may be gone: the default one next time.
                    out.device = None;
                    self.core.report(ErrorCode::TapFailed, messages::system_capture_failed(&format!("{e:#}")), true);
                }
            }
            return;
        }
        let open: Vec<u32> = a.captures.keys().copied().collect();
        let plan = targets::plan(&open, &a.targets, &a.retry_at, now);
        for pid in plan.close {
            if let Some(c) = a.captures.remove(&pid) {
                log::info(&format!("{} (process {pid}) no longer captured", c.target.app_name));
                self.core.shared().remove_stream(c.stream.id);
            }
        }
        let mut failed: Vec<String> = Vec::new();
        for t in plan.open {
            a.retry_at.insert(t.pid, now + RETRY_DELAY);
            match self.open_app(&t) {
                Ok(c) => {
                    log::info(&format!("capturing {} ({})", t.app_name, c.stream.label));
                    a.captures.insert(t.pid, c);
                }
                Err(e) => {
                    log::warn(&format!("capture of {} (process {}) failed: {e:#}", t.app_name, t.pid));
                    failed.push(format!("{e:#}"));
                }
            }
        }
        if let Some(cause) = failed.first() {
            self.core.report(ErrorCode::TapFailed, messages::app_capture_failed(&a.label(), cause), true);
        }
        let wanted: Vec<u32> = a.targets.iter().map(|t| t.pid).collect();
        a.retry_at.retain(|pid, _| wanted.contains(pid));
        if a.waiting && !a.captures.is_empty() {
            a.waiting = false;
            log::info(&format!("{} found: capturing the participants' sound", a.label()));
        }
    }

    /// Compares each app's capture with what Windows' meters say it plays; switches to the whole
    /// output when a capture stays silent while its app is heard (`fallback.rs`).
    pub(crate) fn watch_silence(&self, procs: &[ProcEntry], now: Instant) {
        if self.core.cfg.room {
            return;
        }
        let switched = {
            let mut a = lock(&self.apps);
            let elapsed = a.last_watch.map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
            a.last_watch = Some(now);
            if a.output.is_some() || a.captures.is_empty() {
                return;
            }
            let (sessions, device_peaks) = match devices::meters() {
                Ok(m) => m,
                Err(e) => {
                    log::debug(&format!("audio session meters: {e:#}"));
                    return;
                }
            };
            let table = targets::proc_table(procs);
            let default_output = devices::default_output_id();
            let AppState { apps, captures, .. } = &mut *a;
            let mut fallback: Option<(String, Option<String>)> = None;
            for c in captures.values_mut() {
                let captured_peak = f32::from_bits(c.peak.swap(0, Ordering::Relaxed));
                let mine: Vec<&devices::SessionMeter> = sessions
                    .iter()
                    .filter(|m| targets::session_owner(m.pid, &table, apps).is_some_and(|app| app.id == c.target.app_id))
                    .collect();
                let loudest = mine.iter().max_by(|x, y| x.peak.total_cmp(&y.peak));
                let device = loudest.map(|m| m.device_id.clone());
                let observation = Observation {
                    captured_peak,
                    session_peak: loudest.map(|m| m.peak),
                    device_peak: device.as_ref().or(default_output.as_ref()).and_then(|d| device_peaks.get(d)).copied(),
                };
                if c.watch.observe(elapsed, observation) && fallback.is_none() {
                    fallback = Some((c.target.app_name.clone(), device));
                }
            }
            let Some((app, device)) = fallback else { return };
            log::warn(&format!("{app}'s own capture stays silent while it plays: capturing the whole output instead"));
            for (_, c) in a.captures.drain() {
                self.core.shared().remove_stream(c.stream.id);
            }
            a.retry_at.clear();
            a.output = Some(OutputCapture { device, ..Default::default() });
            app
        };
        self.core.report(ErrorCode::TapFailed, messages::fallback_to_output(&switched), true);
        self.reconcile(now);
    }

    // MARK: Windows events

    /// A stream Windows ended (device unplugged, process gone): reopened later.
    pub(crate) fn stream_ended(&self, ended: &Ended) {
        let now = Instant::now();
        {
            let mut m = lock(&self.mic);
            if m.stream.as_ref().is_some_and(|s| s.id == ended.id) {
                log::info(&format!("microphone stream ended ({}): reopening", ended.error));
                m.stream = None;
                m.retry_at = Some(now);
                return;
            }
        }
        let mut a = lock(&self.apps);
        if let Some(out) = a.output.as_mut()
            && out.stream.as_ref().is_some_and(|s| s.id == ended.id)
        {
            log::info(&format!("output capture ended ({}): reopening", ended.error));
            out.stream = None;
            out.device = None;
            out.retry_at = Some(now + RETRY_DELAY);
        }
        let gone: Option<u32> = a.captures.iter().find(|(_, c)| c.stream.id == ended.id).map(|(pid, _)| *pid);
        if let Some(pid) = gone
            && let Some(c) = a.captures.remove(&pid)
        {
            log::info(&format!("capture of {} (process {pid}) ended ({})", c.target.app_name, ended.error));
            a.retry_at.insert(pid, now + RETRY_DELAY);
        }
        self.core.shared().remove_stream(ended.id);
    }

    /// Echo cancellation follows the default output: off with a headset, on with loudspeakers.
    fn update_aec(&self, devices: &DeviceSnapshot) {
        if self.core.cfg.room {
            return;
        }
        let wanted = aec::wanted(devices.default_output_headphones);
        let shared = self.core.shared();
        if wanted && !shared.has_aec() {
            if let Some(canceller) = EchoCanceller3::new() {
                shared.set_aec(Some(canceller));
                log::info("output on loudspeakers: echo cancellation on");
            }
        } else if !wanted && shared.has_aec() {
            shared.set_aec(None);
            log::info("output on a headset: echo cancellation off");
        }
    }

    /// The device lists changed: the chosen microphone may be back, the default output changed.
    pub(crate) fn devices_changed(&self, devices: &DeviceSnapshot) {
        self.update_aec(devices);
        let back = {
            let m = lock(&self.mic);
            m.fallback && m.wanted.as_ref().is_some_and(|w| devices.inputs.iter().any(|d| &d.id == w))
        };
        if back {
            log::info("the chosen microphone is back: switching to it");
            self.open_mic(devices);
        }
        self.reconcile(Instant::now());
    }

    // MARK: Aside, pause, mute, wake word test

    pub(crate) fn set_aside(&self, on: bool) {
        self.core.set_aside(on);
    }

    pub(crate) fn set_paused(&self, on: bool) {
        self.core.set_paused(on);
    }

    pub(crate) fn set_muted(&self, on: bool) {
        self.core.set_muted(on);
    }

    pub(crate) fn collector_start(&self) -> u64 {
        self.core.collector_start()
    }

    pub(crate) fn collector_take(&self, id: u64) -> Vec<f32> {
        self.core.collector_take(id)
    }

    // MARK: Stop

    pub(crate) fn output(&self) -> SessionOutput {
        self.core.output()
    }

    /// Stops every stream, then lets the channels transcribe what they hold.
    pub(crate) fn stop(self) {
        lock(&self.mic).stream = None;
        {
            let mut a = lock(&self.apps);
            a.captures.clear();
            a.output = None;
        }
        self.core.finish();
    }
}

/// Echo cancellation at `start`, logged.
fn initial_aec(headphones: Option<bool>) -> Option<EchoCanceller3> {
    if !aec::wanted(headphones) {
        log::info("echo cancellation off (headset, or STENO_AEC=0)");
        return None;
    }
    let canceller = EchoCanceller3::new();
    if canceller.is_some() {
        log::info("echo cancellation on (WebRTC AEC3 through sonora, output on loudspeakers)");
    } else {
        log::warn(AEC_UNAVAILABLE);
    }
    canceller
}
