//! The system-independent half of a capture session, from `start` to `stop`: the two channel
//! pipelines (« me » and « them »), the optional WAV files, the level meter, echo cancellation,
//! the mixing of the call apps' streams, the aside, pause and mute switches, and the wake word
//! test's collectors. Port of `CaptureSession.swift`.
//!
//! Each sidecar owns the streams (microphone, call apps) and hands their 16 kHz mono buffers to
//! [`Shared::on_mic`] and [`Shared::on_app`]; it keeps its own stream bookkeeping (reopening,
//! device changes) next to a [`SessionCore`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::aec::EchoCanceller3;
use crate::levels::LevelMeter;
use crate::log::{self, RateLimiter};
use crate::models::SpeechModels;
use crate::pipeline::{ChannelPipeline, PipelineConfig, PipelineFeed};
use crate::protocol::{Outgoing, SegmentPayload};
use crate::wav::WavWriter;
use steno_protocol::{Channel, ErrorCode, iso8601};

#[derive(Debug, Clone)]
pub struct SessionConfig {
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

/// Locks one of this module's mutexes, recovering it when poisoned: no panic may cross a sound
/// server callback, and every critical section on them leaves valid data at each step (sample
/// buffers, an optional feed, the echo canceller's frame queues), so the state stays usable.
/// The sidecars use it for their own stream bookkeeping for the same reason.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sends an `error` unless the same code was already sent less than the limiter's interval ago.
pub fn report(errors: &RateLimiter, code: ErrorCode, message: String, recoverable: bool) {
    if errors.allow(code.as_str()) {
        log::send(&Outgoing::Error { code, message, recoverable });
    }
}

// MARK: - Mélangeur des flux d'apps

/// Mélange plusieurs flux d'apps arrivant de façon asynchrone : le flux « principal » cadence la
/// sortie, les autres y sont ajoutés (au plus 0,5 s de retard gardé).
#[derive(Debug, Default)]
pub struct Mixer {
    bufs: HashMap<u64, Vec<f32>>,
    primary: Option<u64>,
}

const MIX_MAX_BACKLOG: usize = 8_000;

impl Mixer {
    pub fn push(&mut self, id: u64, samples: Vec<f32>) -> Vec<f32> {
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

    pub fn remove(&mut self, id: u64) {
        self.bufs.remove(&id);
        if self.primary == Some(id) {
            self.primary = None;
        }
    }
}

// MARK: - État partagé avec les rappels du serveur son

#[derive(Default)]
struct Flags {
    aside: Vec<(f64, Option<f64>)>,
    collectors: HashMap<u64, Vec<f32>>,
    next_collector: u64,
}

/// State shared with the sound server's callbacks.
///
/// No code path holds two of its locks at once.
#[expect(missing_debug_implementations, reason = "holds the echo canceller, which has no Debug with the `aec` feature")]
pub struct Shared {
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

impl Shared {
    /// A microphone buffer (sound server callback).
    pub fn on_mic(&self, samples: Vec<f32>) {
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

    /// A buffer of the app stream `id` (sound server callback).
    pub fn on_app(&self, id: u64, samples: Vec<f32>) {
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

    /// The app stream `id` is closed: its pending samples are dropped from the mix.
    pub fn remove_stream(&self, id: u64) {
        lock(&self.mixer).remove(id);
    }

    /// Every app stream is gone (sound server restarted): the mix starts afresh.
    pub fn reset_mixer(&self) {
        *lock(&self.mixer) = Mixer::default();
    }

    pub fn has_aec(&self) -> bool {
        lock(&self.aec).is_some()
    }

    pub fn set_aec(&self, aec: Option<EchoCanceller3>) {
        *lock(&self.aec) = aec;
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

// MARK: - Sortie de la session

/// What the transcription of one session sends: nothing once closed, which is how `stopped`
/// stays the last word about a session that is still draining.
#[derive(Debug, Clone, Default)]
pub struct SessionOutput(Arc<Mutex<bool>>);

impl SessionOutput {
    /// Runs `send` unless the output is closed. `close` waits for a send under way.
    pub fn unless_closed(&self, send: impl FnOnce()) {
        let closed = lock(&self.0);
        if !*closed {
            send();
        }
    }

    pub fn close(&self) {
        *lock(&self.0) = true;
    }
}

/// Opens `me.wav` and `them.wav` in `audio_dir` when the meeting audio is kept (both aligned at
/// the same offset when resumed). `Err` is the message of the `recording_failed` error: the
/// capture then goes on without any file.
pub fn open_recordings(keep_audio: bool, audio_dir: Option<&Path>) -> Result<(Option<WavWriter>, Option<WavWriter>), String> {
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

// MARK: - Session

/// The pipelines, files, levels and switches of one capture session. The sidecar feeds it
/// through [`SessionCore::shared`] and ends it with [`SessionCore::finish`].
#[expect(missing_debug_implementations, reason = "holds the shared state, which has no Debug")]
pub struct SessionCore {
    pub cfg: SessionConfig,
    pub start_instant: Instant,
    me: ChannelPipeline,
    them: ChannelPipeline,
    shared: Arc<Shared>,
    levels_stop: Arc<AtomicBool>,
    levels: Option<std::thread::JoinHandle<()>>,
    errors: Arc<RateLimiter>,
    output: SessionOutput,
}

impl SessionCore {
    /// Starts both channels. `aec` is the echo canceller chosen by the sidecar (`None` in a room
    /// meeting, with headphones or without the `aec` feature).
    pub fn start(cfg: SessionConfig, models: SpeechModels, muted: bool, aec: Option<EchoCanceller3>) -> SessionCore {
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

        SessionCore { cfg, start_instant, me, them, shared, levels_stop, levels, errors, output }
    }

    /// Where the sound server's callbacks send their buffers.
    pub fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    /// Sends an `error`, at most one per code every 30 s.
    pub fn report(&self, code: ErrorCode, message: String, recoverable: bool) {
        report(&self.errors, code, message, recoverable);
    }

    // MARK: Aparté, pause, micro coupé

    fn now(&self) -> f64 {
        self.start_instant.elapsed().as_secs_f64()
    }

    pub fn set_aside(&self, on: bool) {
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

    pub fn set_paused(&self, on: bool) {
        self.shared.paused.store(on, Ordering::Relaxed);
    }

    pub fn set_muted(&self, on: bool) {
        self.shared.muted.store(on, Ordering::Relaxed);
    }

    /// Enregistre `seconds` secondes du micro déjà ouvert (test du mot d'appel en réunion).
    pub fn collector_start(&self) -> u64 {
        self.shared.collector_start()
    }

    pub fn collector_take(&self, id: u64) -> Vec<f32> {
        self.shared.collector_take(id)
    }

    // MARK: Arrêt

    pub fn output(&self) -> SessionOutput {
        self.output.clone()
    }

    /// Ends the session once its streams are closed: the channel inputs close, which ends their
    /// loops, then the utterances in progress are transcribed (both channels in parallel).
    pub fn finish(mut self) {
        *lock(&self.shared.me_feed) = None;
        *lock(&self.shared.them_feed) = None;
        self.levels_stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.levels.take() {
            let _ = h.join();
        }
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
