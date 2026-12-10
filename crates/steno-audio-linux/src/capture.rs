//! Session de capture : du `start` au `stop`. Port de `CaptureSession.swift`.
//!
//! Possède le flux du micro (canal « me »), les flux des apps captées (canal « them », un par
//! flux de lecture de l'app, mélangés), les deux chaînes de traitement, les WAV éventuels, la
//! minuterie des niveaux et l'annulation d'écho. Gère la recréation des flux (app qui ouvre un
//! nouveau flux, sortie changée, serveur son redémarré), le changement de micro en cours de
//! capture (`set_input`), le micro débranché (repli sur le micro par défaut, `device_missing`)
//! et le mode aparté.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::calls::PlaybackStream;
use crate::pulse::{DeviceSnapshot, Pulse, RecordSource};
use steno_audio_common::aec::EchoCanceller3;
use steno_audio_common::levels::LevelMeter;
use steno_audio_common::log::{self, RateLimiter};
use steno_audio_common::models::SpeechModels;
use steno_audio_common::pipeline::{ChannelPipeline, PipelineConfig, PipelineFeed};
use steno_audio_common::protocol::{Outgoing, SegmentPayload};
use steno_audio_common::wav::WavWriter;
use steno_protocol::{Channel, ErrorCode, iso8601};

#[derive(Debug, Clone)]
pub(crate) struct SessionConfig {
    pub vocabulary: Vec<String>,
    pub silence_ms: u32,
    pub keep_audio: bool,
    pub audio_dir: Option<PathBuf>,
    /// Micro (`None` = micro par défaut du système, en suivant ses changements).
    pub input_device: Option<String>,
    /// Réunion en présentiel : micro seul, sans capture des apps ni annulation d'écho.
    pub room: bool,
    /// Spoken language of the meeting (`start.language`), for the spelled-letters rule.
    pub language: Option<String>,
}

/// Ce qu'il faut capter sur le canal « them ».
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct TapTargets {
    pub app_names: Vec<String>,
    pub streams: Vec<PlaybackStream>,
}

impl TapTargets {
    pub(crate) fn label(&self) -> String {
        if self.app_names.is_empty() { "aucune app".into() } else { self.app_names.join(", ") }
    }
}

/// Message of a failed app stream capture (retried later). Written in French, the source
/// language, with the same wording as the macOS sidecar, so the core translates it.
fn app_capture_failed(targets: &TapTargets, e: &anyhow::Error) -> String {
    format!("Capture du son de {} impossible ({e:#}). Nouvel essai en cours.", targets.label())
}

/// Plan B : tout le son de la sortie par défaut (`STENO_TAP_MODE=global`).
pub(crate) fn global_mode() -> bool {
    std::env::var("STENO_TAP_MODE").as_deref() == Ok("global")
}

// MARK: - Mélangeur des flux d'apps

/// Mélange plusieurs flux d'apps arrivant de façon asynchrone : le flux « principal » cadence la
/// sortie, les autres y sont ajoutés (au plus 0,5 s de retard gardé).
#[derive(Default)]
struct Mixer {
    bufs: HashMap<u64, Vec<f32>>,
    primary: Option<u64>,
}

const MIX_MAX_BACKLOG: usize = 8_000;

impl Mixer {
    fn push(&mut self, id: u64, samples: Vec<f32>) -> Vec<f32> {
        // An empty buffer takes the samples as they are: a single stream is mixed without copies.
        let buf = self.bufs.entry(id).or_default();
        if buf.is_empty() {
            *buf = samples;
        } else {
            buf.extend_from_slice(&samples);
        }
        let primary = match self.primary {
            Some(p) if self.bufs.contains_key(&p) => p,
            _ => id,
        };
        // Le flux principal s'est tu (en pause) alors qu'un autre parle : il prend le relais.
        let primary_idle = self.bufs.get(&primary).is_none_or(Vec::is_empty);
        let primary = if id != primary && primary_idle && self.bufs.get(&id).map_or(0, Vec::len) > 3_200 { id } else { primary };
        self.primary = Some(primary);
        if id != primary {
            for b in self.bufs.values_mut() {
                if b.len() > MIX_MAX_BACKLOG {
                    let drop = b.len() - MIX_MAX_BACKLOG;
                    b.drain(..drop);
                }
            }
            return vec![];
        }
        let Some(buf) = self.bufs.get_mut(&primary) else { return vec![] };
        let mut out = std::mem::take(buf);
        let n = out.len();
        for (k, b) in self.bufs.iter_mut() {
            if *k == primary {
                continue;
            }
            let take = n.min(b.len());
            for (o, s) in out.iter_mut().zip(b.drain(..take)) {
                *o = (*o + s).clamp(-1.0, 1.0);
            }
            if b.len() > MIX_MAX_BACKLOG {
                let drop = b.len() - MIX_MAX_BACKLOG;
                b.drain(..drop);
            }
        }
        out
    }

    fn remove(&mut self, id: u64) {
        self.bufs.remove(&id);
        if self.primary == Some(id) {
            self.primary = None;
        }
    }
}

// MARK: - Session

#[derive(Default)]
struct Flags {
    aside: Vec<(f64, Option<f64>)>,
    collectors: HashMap<u64, Vec<f32>>,
    next_collector: u64,
}

/// State shared with the PulseAudio callbacks (`steno.pulse` thread).
///
/// No code path holds two of its locks at once.
struct Shared {
    flags: Arc<Mutex<Flags>>,
    /// Read on every buffer without taking `flags`. `Relaxed`: each is a standalone switch that
    /// publishes no other memory, and a buffer racing with a toggle may land on either side.
    muted: AtomicBool,
    paused: AtomicBool,
    /// `!flags.collectors.is_empty()`, written under the `flags` lock, so microphone buffers only
    /// take that lock while a wake-word test records. `Relaxed`: the collectors themselves are
    /// read under the lock; a buffer racing with `collector_start` may be missed.
    collecting: AtomicBool,
    aec: Mutex<Option<EchoCanceller3>>,
    mixer: Mutex<Mixer>,
    /// Entrées des canaux, fermées à l'arrêt (les rappels du serveur son peuvent survivre un instant).
    me_feed: Mutex<Option<PipelineFeed>>,
    them_feed: Mutex<Option<PipelineFeed>>,
}

/// Locks one of this module's mutexes, recovering it when poisoned: no panic may cross the C
/// callback, and every critical section on them leaves valid data at each step (sample buffers,
/// an optional feed, the echo canceller's frame queues, the stream ids and retry counters of
/// `MicState` and `AppState`), so the state stays usable.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// A microphone buffer (PulseAudio callback).
    fn on_mic(&self, samples: Vec<f32>) {
        let mut processed = {
            let mut aec = lock(&self.aec);
            match aec.as_mut() {
                Some(aec) => aec.capture(&samples),
                None => samples,
            }
        };
        if processed.is_empty() {
            return;
        }
        if self.collecting.load(Ordering::Relaxed) {
            let mut f = lock(&self.flags);
            for c in f.collectors.values_mut() {
                c.extend_from_slice(&processed);
            }
        }
        // Muted microphone or pause: silence instead (silent VAD, continuous WAV and clock).
        if self.muted.load(Ordering::Relaxed) || self.paused.load(Ordering::Relaxed) {
            processed.fill(0.0);
        }
        let feed = lock(&self.me_feed);
        if let Some(feed) = feed.as_ref() {
            feed.feed(processed);
        }
    }

    /// A buffer of the app stream `id` (PulseAudio callback).
    fn on_app(&self, id: u64, samples: Vec<f32>) {
        let mut mixed = lock(&self.mixer).push(id, samples);
        if mixed.is_empty() {
            return;
        }
        {
            let mut aec = lock(&self.aec);
            if let Some(aec) = aec.as_mut() {
                aec.render(&mixed);
            }
        }
        if self.paused.load(Ordering::Relaxed) {
            mixed.fill(0.0);
        }
        let feed = lock(&self.them_feed);
        if let Some(feed) = feed.as_ref() {
            feed.feed(mixed);
        }
    }

    fn collector_start(&self) -> u64 {
        let mut f = lock(&self.flags);
        f.next_collector += 1;
        let id = f.next_collector;
        f.collectors.insert(id, vec![]);
        self.collecting.store(true, Ordering::Relaxed);
        id
    }

    fn collector_take(&self, id: u64) -> Vec<f32> {
        let mut f = lock(&self.flags);
        let samples = f.collectors.remove(&id).unwrap_or_default();
        self.collecting.store(!f.collectors.is_empty(), Ordering::Relaxed);
        samples
    }
}

#[derive(Default)]
struct MicState {
    stream: Option<u64>,
    /// Micro demandé (`None` = défaut).
    wanted: Option<String>,
    /// Micro demandé introuvable : le défaut le remplace.
    fallback: bool,
    /// Prochain essai après une perte du flux.
    retry_at: Option<Instant>,
    failures: u32,
}

#[derive(Default)]
struct AppState {
    targets: TapTargets,
    streams: HashMap<PlaybackStream, u64>,
    global: Option<(u64, String)>,
    retry_at: HashMap<PlaybackStream, Instant>,
    global_retry: Option<(String, Instant)>,
    waiting: bool,
}

const APP_RETRY_DELAY: Duration = Duration::from_secs(5);

impl AppState {
    fn open_missing(&mut self, now: Instant, mut open: impl FnMut(PlaybackStream) -> anyhow::Result<u64>) -> Vec<anyhow::Error> {
        self.retry_at.retain(|target, _| self.targets.streams.contains(target));
        let mut errors = Vec::new();
        for &target in &self.targets.streams {
            if self.streams.contains_key(&target) || self.retry_at.get(&target).is_some_and(|at| now < *at) {
                continue;
            }
            // Keep the deadline after success too: a stream that immediately ends
            // must not trigger a tight reopen loop.
            self.retry_at.insert(target, now + APP_RETRY_DELAY);
            match open(target) {
                Ok(id) => {
                    self.streams.insert(target, id);
                }
                Err(e) => errors.push(e),
            }
        }
        errors
    }

    fn open_global(&mut self, now: Instant, monitor: &str, open: impl FnOnce() -> anyhow::Result<u64>) -> anyhow::Result<()> {
        if self.global.as_ref().is_some_and(|(_, name)| name == monitor)
            || self.global_retry.as_ref().is_some_and(|(name, at)| name == monitor && now < *at)
        {
            return Ok(());
        }
        self.global_retry = Some((monitor.to_owned(), now + APP_RETRY_DELAY));
        self.global = Some((open()?, monitor.to_owned()));
        Ok(())
    }

    /// Whether a stream is waiting to be (re)opened at `now`: a wanted app stream that is not
    /// open and whose retry delay has passed, or, with `global` capture, the global stream.
    /// Healthy captures have nothing due, so `Session::tick` asks the sound server for nothing.
    fn retry_due(&self, now: Instant, global: bool) -> bool {
        if global {
            return self.global.is_none() && self.global_retry.as_ref().is_none_or(|(_, at)| now >= *at);
        }
        self.targets
            .streams
            .iter()
            .any(|target| !self.streams.contains_key(target) && self.retry_at.get(target).is_none_or(|at| now >= *at))
    }

    fn stream_ended(&mut self, id: u64) {
        self.streams.retain(|_, active| *active != id);
        if self.global.as_ref().is_some_and(|(active, _)| *active == id) {
            self.global = None;
        }
    }
}

pub(crate) struct Session {
    cfg: SessionConfig,
    pulse: Pulse,
    pub start_instant: Instant,
    me: ChannelPipeline,
    them: ChannelPipeline,
    shared: Arc<Shared>,
    mic: Mutex<MicState>,
    apps: Mutex<AppState>,
    levels_stop: Arc<AtomicBool>,
    levels: Option<std::thread::JoinHandle<()>>,
    errors: Arc<RateLimiter>,
    output: SessionOutput,
}

/// What the transcription of one session sends: nothing once closed, which is how `stopped`
/// stays the last word about a session that is still draining.
#[derive(Clone, Default)]
pub(crate) struct SessionOutput(Arc<Mutex<bool>>);

impl SessionOutput {
    /// Runs `send` unless the output is closed. `close` waits for a send under way.
    fn unless_closed(&self, send: impl FnOnce()) {
        let closed = lock(&self.0);
        if !*closed {
            send();
        }
    }

    pub(crate) fn close(&self) {
        *lock(&self.0) = true;
    }
}

/// Opens `me.wav` and `them.wav` in `audio_dir` when the meeting audio is kept (both aligned at
/// the same offset when resumed). `Err` is the message of the `recording_failed` error: the
/// capture then goes on without any file.
fn open_recordings(keep_audio: bool, audio_dir: Option<&Path>) -> Result<(Option<WavWriter>, Option<WavWriter>), String> {
    if !keep_audio {
        return Ok((None, None));
    }
    let not_recorded = |cause: String| {
        log::error(&format!("meeting audio not recorded: {cause}"));
        format!("L'audio de la réunion n'est pas enregistré ({cause}) : la transcription en direct continue.")
    };
    let Some(dir) = audio_dir else { return Err(not_recorded("aucun dossier audio : audio_dir".into())) };
    let open = || -> anyhow::Result<(WavWriter, WavWriter)> {
        let mut me = WavWriter::create(&dir.join("me.wav"), 16_000)?;
        let mut them = WavWriter::create(&dir.join("them.wav"), 16_000)?;
        WavWriter::align_pair(&mut me, &mut them)?;
        Ok((me, them))
    };
    match open() {
        Ok((me, them)) => Ok((Some(me), Some(them))),
        Err(e) => Err(not_recorded(format!("{e:#}"))),
    }
}

fn report(errors: &RateLimiter, code: ErrorCode, message: String, recoverable: bool) {
    if errors.allow(code.as_str()) {
        log::send(&Outgoing::Error { code, message, recoverable });
    }
}

impl Session {
    pub(crate) fn start(
        cfg: SessionConfig,
        pulse: Pulse,
        models: SpeechModels,
        muted: bool,
        devices: &DeviceSnapshot,
        targets: TapTargets,
    ) -> Session {
        let start_instant = Instant::now();
        let start_wall = jiff::ZonedDateTime::now();
        let meter = Arc::new(LevelMeter::default());
        let errors = Arc::new(RateLimiter::new(30));

        let (me_wav, them_wav) = open_recordings(cfg.keep_audio, cfg.audio_dir.as_deref()).unwrap_or_else(|message| {
            report(&errors, ErrorCode::RecordingFailed, message, true);
            (None, None)
        });
        // The two channels' files usually fail together (disk full): the user is told once.
        let recording_reported = Arc::new(AtomicBool::new(false));

        let flags: Arc<Mutex<Flags>> = Arc::new(Mutex::new(Flags::default()));
        let output = SessionOutput::default();
        let make = |channel: Channel, wav: Option<WavWriter>| {
            let flags = flags.clone();
            let errors = errors.clone();
            let recording_reported = recording_reported.clone();
            let start_wall = start_wall.clone();
            let (segments, reports) = (output.clone(), output.clone());
            ChannelPipeline::start(PipelineConfig {
                channel,
                session_start: start_instant,
                session_start_wall: start_wall.timestamp(),
                silence_ms: cfg.silence_ms,
                vocabulary: cfg.vocabulary.clone(),
                language: cfg.language.clone(),
                models: models.clone(),
                wav,
                meter: meter.clone(),
                on_segment: Arc::new(move |u, text| {
                    let private = channel == Channel::Me && {
                        let f = lock(&flags);
                        f.aside.iter().any(|(s, e)| *s <= u.t1() && e.unwrap_or(f64::INFINITY) >= u.t0())
                    };
                    // `t1` is a sample count over the rate and does not count the time the computer
                    // slept: `clock_shift` adds it back. A value that is not finite (NaN, infinite)
                    // stamps the start of the meeting rather than a time out of range.
                    let end = jiff::SignedDuration::try_from_secs_f64(u.t1() + u.clock_shift).unwrap_or_default();
                    let ts = iso8601(&start_wall.saturating_add(end));
                    segments.unless_closed(|| {
                        log::send(&Outgoing::Segment(SegmentPayload { ts, t0: u.t0(), t1: u.t1(), channel, text, private }));
                    });
                }),
                on_error: Arc::new(move |code, msg, recoverable| match code {
                    ErrorCode::ModelMissing => reports.unless_closed(|| log::send(&Outgoing::Error { code, message: msg, recoverable })),
                    ErrorCode::RecordingFailed => {
                        if !recording_reported.swap(true, Ordering::SeqCst) {
                            log::send(&Outgoing::Error { code, message: msg, recoverable });
                        }
                    }
                    _ => reports.unless_closed(|| report(&errors, code, msg, recoverable)),
                }),
            })
        };
        let me = make(Channel::Me, me_wav);
        let them = make(Channel::Them, them_wav);
        let aec =
            if !cfg.room && steno_audio_common::aec::wanted(devices.default_output_is_headphones()) { EchoCanceller3::new() } else { None };
        if !cfg.room {
            log::info(if aec.is_some() {
                "annulation d'écho active (WebRTC AEC3, sortie sur haut-parleurs)"
            } else {
                "annulation d'écho inactive (casque ou désactivée)"
            });
        }
        // Le même verrou sert aux rappels du serveur son et aux segments (aparté).
        let shared = Arc::new(Shared {
            flags: flags.clone(),
            muted: AtomicBool::new(muted),
            paused: AtomicBool::new(false),
            collecting: AtomicBool::new(false),
            aec: Mutex::new(aec),
            mixer: Mutex::new(Mixer::default()),
            me_feed: Mutex::new(Some(me.sender())),
            them_feed: Mutex::new(Some(them.sender())),
        });

        // Niveaux toutes les 250 ms.
        let levels_stop = Arc::new(AtomicBool::new(false));
        let levels = {
            let stop = levels_stop.clone();
            let meter = meter.clone();
            std::thread::Builder::new()
                .name("steno.levels".into())
                .spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(250));
                        let (me, them) = meter.take();
                        log::send(&Outgoing::Level { me, them });
                    }
                })
                .ok()
        };

        let s = Session {
            cfg: cfg.clone(),
            pulse,
            start_instant,
            me,
            them,
            shared,
            mic: Mutex::new(MicState { wanted: cfg.input_device.clone(), ..Default::default() }),
            apps: Mutex::new(AppState { targets: targets.clone(), ..Default::default() }),
            levels_stop,
            levels,
            errors,
            output,
        };
        s.open_mic(devices);

        if cfg.room {
            log::info("réunion en présentiel : micro seul");
        } else {
            s.reconcile(devices);
            if !global_mode() && targets.streams.is_empty() {
                let message = if targets.app_names.is_empty() {
                    "Aucune app de visio n'est surveillée : seul le micro est capté, pas le son des participants.".to_string()
                } else {
                    let l = targets.label();
                    format!(
                        "Aucun flux audio de {l} : l'app n'est pas lancée ou n'a pas encore ouvert l'audio. Le micro est capté ; le son des participants le sera dès que {l} jouera du son."
                    )
                };
                lock(&s.apps).waiting = true;
                report(&s.errors, ErrorCode::TapFailed, message, true);
            }
        }
        s
    }

    // MARK: Micro

    fn mic_sink(&self) -> crate::pulse::DataSink {
        let shared = self.shared.clone();
        Box::new(move |samples: Vec<f32>| shared.on_mic(samples))
    }

    fn open_mic(&self, devices: &DeviceSnapshot) {
        let mut m = lock(&self.mic);
        if let Some(id) = m.stream.take() {
            self.pulse.close(id);
        }
        let mut device = m.wanted.clone();
        if let Some(uid) = &m.wanted {
            if !devices.inputs.iter().any(|d| &d.id == uid) {
                if !m.fallback {
                    log::send(&Outgoing::Error {
                        code: ErrorCode::DeviceMissing,
                        message: format!("Micro « {uid} » introuvable : micro par défaut utilisé."),
                        recoverable: true,
                    });
                }
                m.fallback = true;
                device = None;
            } else {
                m.fallback = false;
            }
        }
        match self.pulse.open(RecordSource::Source(device.clone()), self.mic_sink()) {
            Ok((id, name)) => {
                log::info(&format!("micro ouvert : {name}"));
                m.stream = Some(id);
                m.failures = 0;
                m.retry_at = None;
            }
            Err(e) => {
                m.failures += 1;
                m.retry_at = Some(Instant::now() + Duration::from_secs(5));
                report(
                    &self.errors,
                    ErrorCode::DeviceChanged,
                    format!("Démarrage du micro impossible ({e:#}). Nouvel essai toutes les 5 s."),
                    true,
                );
            }
        }
    }

    /// Change de micro sans interrompre la capture. `None` = micro par défaut.
    pub(crate) fn set_input(&self, uid: Option<String>, devices: &DeviceSnapshot) {
        {
            let mut m = lock(&self.mic);
            m.wanted = uid;
            m.fallback = false;
        }
        self.open_mic(devices);
    }

    // MARK: Apps captées

    fn app_sink(&self, id_cell: Arc<std::sync::atomic::AtomicU64>) -> crate::pulse::DataSink {
        let shared = self.shared.clone();
        Box::new(move |samples: Vec<f32>| shared.on_app(id_cell.load(Ordering::SeqCst), samples))
    }

    fn open_app_stream(&self, source: RecordSource) -> anyhow::Result<u64> {
        // L'identifiant n'est connu qu'après l'ouverture : le rappel le lit dans une cellule.
        let cell = Arc::new(std::sync::atomic::AtomicU64::new(u64::MAX));
        let (id, _) = self.pulse.open(source, self.app_sink(cell.clone()))?;
        cell.store(id, Ordering::SeqCst);
        Ok(id)
    }

    /// Nouvelles cibles (relevé du moniteur toutes les 2 s, ou `watch`).
    pub(crate) fn update_targets(&self, targets: TapTargets, devices: &DeviceSnapshot) {
        {
            let mut a = lock(&self.apps);
            if a.targets.app_names != targets.app_names {
                log::info(&format!("apps captées : {}", targets.label()));
            }
            a.targets = targets;
        }
        self.reconcile(devices);
    }

    /// Ouvre les flux voulus, ferme les autres.
    pub(crate) fn reconcile(&self, devices: &DeviceSnapshot) {
        if self.cfg.room {
            return;
        }
        let mut a = lock(&self.apps);
        if global_mode() {
            let Some(sink) = devices.default_sink.as_ref().and_then(|n| devices.sinks.iter().find(|s| &s.name == n)) else { return };
            if a.global.as_ref().map(|g| g.1 == sink.monitor_source).unwrap_or(false) {
                return;
            }
            if let Some((id, _)) = a.global.take() {
                self.pulse.close(id);
                lock(&self.shared.mixer).remove(id);
            }
            if let Err(e) = a.open_global(Instant::now(), &sink.monitor_source, || {
                self.open_app_stream(RecordSource::Monitor(sink.monitor_source.clone()))
            }) {
                report(
                    &self.errors,
                    ErrorCode::TapFailed,
                    format!("Capture du son du système impossible ({e:#}). Nouvel essai en cours."),
                    true,
                );
            }
            return;
        }
        let desired = a.targets.streams.clone();
        let stale: Vec<PlaybackStream> = a.streams.keys().filter(|k| !desired.contains(k)).copied().collect();
        for k in stale {
            if let Some(id) = a.streams.remove(&k) {
                self.pulse.close(id);
                lock(&self.shared.mixer).remove(id);
            }
        }
        for e in a.open_missing(Instant::now(), |(index, sink)| {
            let monitor = devices
                .sinks
                .iter()
                .find(|s| s.index == sink)
                .map(|s| s.monitor_source.clone())
                .ok_or_else(|| anyhow::anyhow!("capture sink is unavailable"))?;
            self.open_app_stream(RecordSource::SinkInput { index, monitor_source: monitor })
        }) {
            report(&self.errors, ErrorCode::TapFailed, app_capture_failed(&a.targets, &e), true);
        }
        if a.waiting && !a.streams.is_empty() {
            a.waiting = false;
            log::info(&format!("flux audio de {} apparus : capture du son des participants démarrée", a.targets.label()));
        }
    }

    // MARK: Événements du serveur son

    /// Flux terminé par le serveur (micro débranché, flux d'app fermé…).
    pub(crate) fn stream_ended(&self, id: u64, devices: &DeviceSnapshot) {
        let mic_lost = {
            let mut m = lock(&self.mic);
            if m.stream == Some(id) {
                m.stream = None;
                true
            } else {
                false
            }
        };
        if mic_lost {
            log::info("flux du micro terminé : reprise");
            self.open_mic(devices);
            return;
        }
        let mut a = lock(&self.apps);
        a.stream_ended(id);
        lock(&self.shared.mixer).remove(id);
    }

    /// Annulation d'écho selon la sortie : casque branché → inutile, haut-parleurs → nécessaire.
    fn update_aec(&self, devices: &DeviceSnapshot) {
        if self.cfg.room {
            return;
        }
        let wanted = steno_audio_common::aec::wanted(devices.default_output_is_headphones());
        let mut aec = lock(&self.shared.aec);
        if wanted && aec.is_none() {
            *aec = EchoCanceller3::new();
            log::info("sortie sur haut-parleurs : annulation d'écho activée");
        } else if !wanted && aec.is_some() {
            *aec = None;
            log::info("sortie sur casque : annulation d'écho désactivée");
        }
    }

    /// Liste des périphériques modifiée : micro demandé revenu, sortie par défaut changée…
    pub(crate) fn devices_changed(&self, devices: &DeviceSnapshot) {
        self.update_aec(devices);
        let reopen = {
            let m = lock(&self.mic);
            m.fallback && m.wanted.as_ref().map(|u| devices.inputs.iter().any(|d| &d.id == u)).unwrap_or(false)
        };
        if reopen {
            log::info("micro demandé revenu : reprise");
            self.open_mic(devices);
        }
        self.reconcile(devices);
    }

    /// Connexion au serveur son rétablie : tout est rouvert.
    pub(crate) fn reconnected(&self, devices: &DeviceSnapshot) {
        lock(&self.mic).stream = None;
        {
            let mut a = lock(&self.apps);
            a.streams.clear();
            a.global = None;
            a.retry_at.clear();
            a.global_retry = None;
        }
        *lock(&self.shared.mixer) = Mixer::default();
        self.open_mic(devices);
        self.reconcile(devices);
    }

    /// Retry missing microphone and app streams; healthy streams stay open. `devices` (a round
    /// trip to the sound server) is only called when a retry is due, never for a healthy or
    /// `room` session.
    pub(crate) fn tick(&self, devices: impl FnOnce() -> Option<DeviceSnapshot>) {
        let now = Instant::now();
        let due = {
            let m = lock(&self.mic);
            m.stream.is_none() && m.retry_at.map(|t| now >= t).unwrap_or(false)
        };
        let apps_due = !self.cfg.room && lock(&self.apps).retry_due(now, global_mode());
        if !due && !apps_due {
            return;
        }
        if let Some(d) = devices() {
            if due {
                self.open_mic(&d);
            }
            self.reconcile(&d);
        }
    }

    // MARK: Aparté, pause, micro coupé

    fn now(&self) -> f64 {
        self.start_instant.elapsed().as_secs_f64()
    }

    pub(crate) fn set_aside(&self, on: bool) {
        let now = self.now();
        let mut f = lock(&self.shared.flags);
        if on {
            if f.aside.last().map(|l| l.1.is_some()).unwrap_or(true) {
                f.aside.push((now, None));
            }
        } else if let Some(last) = f.aside.last_mut()
            && last.1.is_none()
        {
            last.1 = Some(now);
        }
    }

    pub(crate) fn set_paused(&self, on: bool) {
        self.shared.paused.store(on, Ordering::Relaxed);
    }

    pub(crate) fn set_muted(&self, on: bool) {
        self.shared.muted.store(on, Ordering::Relaxed);
    }

    /// Enregistre `seconds` secondes du micro déjà ouvert (test du mot d'appel en réunion).
    pub(crate) fn collector_start(&self) -> u64 {
        self.shared.collector_start()
    }

    pub(crate) fn collector_take(&self, id: u64) -> Vec<f32> {
        self.shared.collector_take(id)
    }

    // MARK: Arrêt

    pub(crate) fn output(&self) -> SessionOutput {
        self.output.clone()
    }

    /// Arrête la capture puis vide les segments en cours (attend leur transcription).
    pub(crate) fn stop(mut self) {
        if let Some(id) = lock(&self.mic).stream.take() {
            self.pulse.close(id);
        }
        {
            let mut a = lock(&self.apps);
            for (_, id) in a.streams.drain() {
                self.pulse.close(id);
            }
            if let Some((id, _)) = a.global.take() {
                self.pulse.close(id);
            }
        }
        // Plus aucun échantillon : les entrées des canaux sont fermées, ce qui termine leurs boucles.
        *lock(&self.shared.me_feed) = None;
        *lock(&self.shared.them_feed) = None;
        self.levels_stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.levels.take() {
            let _ = h.join();
        }
        // Les deux canaux se vident en parallèle.
        let (me, them) = (&mut self.me, &mut self.them);
        std::thread::scope(|sc| {
            sc.spawn(|| them.finish());
            me.finish();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_session_output_sends_nothing_more() {
        let output = SessionOutput::default();
        let session_side = output.clone();
        let mut sent = 0;
        session_side.unless_closed(|| sent += 1);
        output.close();
        session_side.unless_closed(|| sent += 1);
        assert_eq!(sent, 1);
    }

    #[test]
    fn recordings_that_cannot_be_created_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        // Kept audio: both files are created.
        let (me, them) = open_recordings(true, Some(&dir.path().join("m1"))).unwrap();
        assert!(me.is_some() && them.is_some());
        // Audio not kept: no file, no error.
        let (me, them) = open_recordings(false, Some(&dir.path().join("m2"))).unwrap();
        assert!(me.is_none() && them.is_none());
        assert!(!dir.path().join("m2").exists());
        // The folder cannot be created (a file is in the way), or no folder was given.
        let blocker = dir.path().join("not-a-folder");
        std::fs::write(&blocker, b"").unwrap();
        for audio_dir in [Some(blocker.join("m3")), None] {
            let message = open_recordings(true, audio_dir.as_deref()).err().unwrap();
            assert!(message.starts_with("L'audio de la réunion n'est pas enregistré ("), "{message}");
            assert!(message.ends_with(") : la transcription en direct continue."), "{message}");
        }
    }

    #[test]
    fn app_capture_failure_is_written_in_the_source_language() {
        let targets = TapTargets { app_names: vec!["Teams".into(), "Slack".into()], streams: vec![(42, 7)] };
        let e = anyhow::anyhow!("capture sink is unavailable");
        // The pattern the core translates (`steno-core`, i18n_messages.rs).
        assert_eq!(
            app_capture_failed(&targets, &e),
            "Capture du son de Teams, Slack impossible (capture sink is unavailable). Nouvel essai en cours."
        );
    }

    #[test]
    fn unchanged_targets_retry_failures_and_ended_streams_without_reopening_healthy_ones() {
        let now = Instant::now();
        let mut apps = AppState { targets: TapTargets { streams: vec![(42, 7), (43, 7)], ..Default::default() }, ..Default::default() };
        let mut attempts = Vec::new();
        assert_eq!(
            apps.open_missing(now, |target| {
                attempts.push(target);
                if target.0 == 42 {
                    anyhow::bail!("simulated open failure")
                }
                Ok(2)
            })
            .len(),
            1
        );
        apps.open_missing(now + Duration::from_secs(1), |_| panic!("retry before deadline"));
        assert!(
            apps.open_missing(now + APP_RETRY_DELAY, |target| {
                attempts.push(target);
                Ok(3)
            })
            .is_empty()
        );
        assert_eq!(attempts, [(42, 7), (43, 7), (42, 7)]);
        apps.stream_ended(3);
        apps.open_missing(now + APP_RETRY_DELAY, |_| panic!("ended stream must back off"));
        apps.open_missing(now + APP_RETRY_DELAY * 2, |target| {
            attempts.push(target);
            Ok(4)
        });
        assert_eq!(apps.streams[&(42, 7)], 4);
        assert_eq!(apps.streams[&(43, 7)], 2);
        assert_eq!(attempts.len(), 4);
    }

    #[test]
    fn a_retry_is_due_only_for_missing_streams_past_their_delay() {
        let now = Instant::now();
        let mut apps = AppState { targets: TapTargets { streams: vec![(42, 7), (43, 7)], ..Default::default() }, ..Default::default() };
        assert!(apps.retry_due(now, false), "streams never opened");
        let mut fail_42 = |target: PlaybackStream| if target.0 == 42 { anyhow::bail!("simulated open failure") } else { Ok(2) };
        apps.open_missing(now, &mut fail_42);
        assert!(!apps.retry_due(now + Duration::from_secs(1), false), "the failed stream waits for its delay");
        assert!(apps.retry_due(now + APP_RETRY_DELAY, false));
        apps.open_missing(now + APP_RETRY_DELAY, |_| Ok(3));
        // Every target open: nothing due, however much time passes.
        assert!(!apps.retry_due(now + APP_RETRY_DELAY * 10, false));
        apps.stream_ended(3);
        assert!(apps.retry_due(now + APP_RETRY_DELAY * 10, false), "an ended stream is reopened");
        // No target (the app plays nothing yet): nothing to open.
        assert!(!AppState::default().retry_due(now, false));

        let mut global = AppState::default();
        assert!(global.retry_due(now, true));
        global.open_global(now, "monitor", || Ok(1)).unwrap();
        assert!(!global.retry_due(now + APP_RETRY_DELAY * 10, true));
        global.stream_ended(1);
        assert!(global.retry_due(now + APP_RETRY_DELAY, true));
        assert!(global.open_global(now + APP_RETRY_DELAY, "monitor", || anyhow::bail!("simulated open failure")).is_err());
        assert!(!global.retry_due(now + APP_RETRY_DELAY + Duration::from_secs(1), true));
        assert!(global.retry_due(now + APP_RETRY_DELAY * 2, true));
    }

    #[test]
    fn global_capture_retries_failures_and_ended_streams() {
        let now = Instant::now();
        let mut apps = AppState::default();
        assert!(apps.open_global(now, "monitor", || anyhow::bail!("simulated open failure")).is_err());
        apps.open_global(now, "monitor", || panic!("retry before deadline")).unwrap();
        apps.open_global(now + APP_RETRY_DELAY, "monitor", || Ok(1)).unwrap();
        apps.open_global(now + APP_RETRY_DELAY * 2, "monitor", || panic!("healthy stream")).unwrap();
        apps.stream_ended(1);
        apps.open_global(now + APP_RETRY_DELAY * 2, "monitor", || Ok(2)).unwrap();
        assert_eq!(apps.global, Some((2, "monitor".into())));
    }

    #[test]
    fn melangeur() {
        let mut m = Mixer::default();
        assert_eq!(m.push(1, vec![0.1; 10]), vec![0.1; 10]);
        assert!(m.push(2, vec![0.2; 5]).is_empty());
        let out = m.push(1, vec![0.1; 10]);
        assert_eq!(out.len(), 10);
        assert!((out[0] - 0.3).abs() < 1e-6 && (out[9] - 0.1).abs() < 1e-6);
        // Le flux principal se tait : l'autre prend le relais au-delà de 0,2 s d'avance.
        assert!(m.push(2, vec![0.2; 4_000]).len() == 4_000);
        m.remove(2);
        assert_eq!(m.push(1, vec![0.5; 3]), vec![0.5; 3]);
    }

    #[test]
    fn mixer_survives_its_primary_stream_disappearing() {
        let mut m = Mixer::default();
        assert_eq!(m.push(1, vec![0.1; 4]), vec![0.1; 4]);
        m.remove(1);
        assert_eq!(m.push(2, vec![0.2; 4]), vec![0.2; 4]);
        m.primary = Some(9);
        assert_eq!(m.push(2, vec![0.3; 2]), vec![0.3; 2]);
    }

    type Received = Box<dyn Fn() -> Vec<Vec<f32>>>;

    fn shared(muted: bool) -> (Shared, Received, Received) {
        let (me, me_received) = PipelineFeed::for_test();
        let (them, them_received) = PipelineFeed::for_test();
        let shared = Shared {
            flags: Arc::default(),
            muted: AtomicBool::new(muted),
            paused: AtomicBool::new(false),
            collecting: AtomicBool::new(false),
            aec: Mutex::new(None),
            mixer: Mutex::default(),
            me_feed: Mutex::new(Some(me)),
            them_feed: Mutex::new(Some(them)),
        };
        (shared, Box::new(me_received), Box::new(them_received))
    }

    #[test]
    fn muted_and_paused_buffers_become_silence_of_the_same_length() {
        let (s, me, them) = shared(true);
        s.on_mic(vec![0.5; 320]);
        assert_eq!(me(), vec![vec![0.0; 320]]);
        s.muted.store(false, Ordering::Relaxed);
        s.on_mic(vec![0.5; 320]);
        assert_eq!(me(), vec![vec![0.5; 320]]);
        s.paused.store(true, Ordering::Relaxed);
        s.on_mic(vec![0.5; 160]);
        s.on_app(7, vec![0.25; 160]);
        assert_eq!(me(), vec![vec![0.0; 160]]);
        assert_eq!(them(), vec![vec![0.0; 160]]);
        s.paused.store(false, Ordering::Relaxed);
        s.on_app(7, vec![0.25; 160]);
        assert_eq!(them(), vec![vec![0.25; 160]]);
    }

    #[test]
    fn collectors_record_the_microphone_only_while_running() {
        let (s, me, _) = shared(true);
        s.on_mic(vec![0.1; 10]);
        assert!(!s.collecting.load(Ordering::Relaxed));
        let first = s.collector_start();
        s.on_mic(vec![0.2; 10]);
        let second = s.collector_start();
        // The wake-word test hears the microphone even while it is muted for the meeting.
        assert_eq!(s.collector_take(first), vec![0.2; 10]);
        assert!(s.collecting.load(Ordering::Relaxed));
        assert!(s.collector_take(second).is_empty());
        assert!(!s.collecting.load(Ordering::Relaxed));
        assert!(s.collector_take(first).is_empty());
        s.on_mic(vec![0.3; 10]);
        assert_eq!(me(), vec![vec![0.0; 10]; 3]);
    }

    fn poison<T: Send>(m: &Mutex<T>) {
        std::thread::scope(|sc| {
            let poisoner = sc.spawn(|| {
                let _guard = m.lock();
                panic!("poisoning the lock on purpose");
            });
            assert!(poisoner.join().is_err());
        });
        assert!(m.is_poisoned());
    }

    #[test]
    fn poisoned_locks_do_not_stop_the_callbacks() {
        let (s, me, them) = shared(false);
        poison(&s.flags);
        poison(&s.aec);
        poison(&s.mixer);
        poison(&s.me_feed);
        poison(&s.them_feed);
        let id = s.collector_start();
        s.on_mic(vec![0.5; 4]);
        s.on_app(1, vec![0.25; 4]);
        assert_eq!(me(), vec![vec![0.5; 4]]);
        assert_eq!(them(), vec![vec![0.25; 4]]);
        assert_eq!(s.collector_take(id), vec![0.5; 4]);
    }
}
