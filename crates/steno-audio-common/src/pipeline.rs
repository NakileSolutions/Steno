//! Chaîne de traitement d'un canal (« me » ou « them ») :
//!   échantillons 16 kHz → (WAV) → niveaux → VAD → segmenteur → ASR → vocabulaire → segment.
//!
//! Deux threads par canal : la boucle VAD (consomme l'audio, détecte les énoncés) et la boucle
//! ASR (transcrit les énoncés dans l'ordre ; le modèle est partagé entre canaux). Les trous du
//! flux (flux recréé…) sont détectés grâce à l'horloge monotone : l'horloge du
//! segmenteur avance d'autant et le WAV est complété par du silence, ce qui garde t0/t1 alignés
//! sur le `start` de la session. Port de `ChannelPipeline.swift`.
//!
//! A sleep is not such a gap: the monotonic clock stops with the computer. The wall clock does
//! not, and `ClockShifts` carries the difference into each utterance so its `ts` stays right.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender, unbounded};

use crate::backlog::{self, Limits, STOP_DRAIN_BUDGET, StopDeadline};
use crate::filters::{VocabularyCorrector, hallucination, normalize_letters};
use crate::levels::LevelMeter;
use crate::models::{ChannelVad, SpeechModels, VAD_FRAME};
use crate::resample::samples;
use crate::segmenter::{SAMPLE_RATE, SegmenterConfig, Utterance, UtteranceSegmenter};
use crate::wav::WavWriter;
use steno_protocol::{Channel, ErrorCode};

pub type SegmentFn = Arc<dyn Fn(&Utterance, String) + Send + Sync>;
pub type ErrorFn = Arc<dyn Fn(ErrorCode, String, bool) + Send + Sync>;

struct Chunk {
    samples: Vec<f32>,
    /// Monotonic clock when the buffer arrived: it stops while the computer sleeps.
    at: Instant,
    /// Wall clock at the same moment: it keeps counting during a sleep.
    wall: jiff::Timestamp,
}

#[derive(Debug)]
pub struct ChannelPipeline {
    tx: Option<Sender<Chunk>>,
    vad: Option<JoinHandle<()>>,
    asr: Option<JoinHandle<()>>,
    /// Set by `finish`: when the ASR thread gives up what is left of its backlog.
    stop: Arc<StopDeadline>,
}

/// Écart minimal entre l'horloge et l'audio reçu pour considérer qu'il y a un trou.
const GAP_THRESHOLD_SECONDS: f64 = 0.5;

/// A change of at least this much between the wall clock and the monotonic clock is a sleep (or
/// a clock set by hand or by NTP), not jitter.
const CLOCK_JUMP_SECONDS: f64 = 2.0;

/// How far the wall clock is ahead of the session's sample clock, from which sample on.
///
/// `t0`/`t1` and the WAV files follow the monotonic clock (`Instant`, `CLOCK_MONOTONIC`), which
/// stops while the computer sleeps: after a sleep they simply carry on, and `start + t1` would
/// lag behind the real time by the time slept. Each buffer measures the offset between the two
/// clocks; when it moves by more than `CLOCK_JUMP_SECONDS`, the new offset applies from that
/// buffer's first sample. A segment's wall-clock time is `start + t1 + offset at t1`.
#[derive(Debug)]
pub struct ClockShifts {
    /// `(first sample, offset in seconds)`, in increasing sample order.
    shifts: Vec<(usize, f64)>,
}

impl Default for ClockShifts {
    fn default() -> Self {
        ClockShifts { shifts: vec![(0, 0.0)] }
    }
}

impl ClockShifts {
    /// Records the offset measured on a buffer whose first sample is `position`. Returns true
    /// when it moved by more than `CLOCK_JUMP_SECONDS` (the offset is then re-anchored).
    pub fn observe(&mut self, position: usize, offset: f64) -> bool {
        let current = self.shifts.last().map_or(0.0, |s| s.1);
        if (offset - current).abs() < CLOCK_JUMP_SECONDS {
            return false;
        }
        self.shifts.push((position, offset));
        true
    }

    /// Offset for an utterance ending just before sample `end` (exclusive bound).
    pub fn at(&self, end: usize) -> f64 {
        self.shifts.iter().rev().find(|s| s.0 < end).map_or(0.0, |s| s.1)
    }

    fn stamp(&self, mut u: Utterance) -> Utterance {
        u.clock_shift = self.at(u.end_sample);
        u
    }
}

#[expect(missing_debug_implementations, reason = "holds the segment and error callbacks")]
pub struct PipelineConfig {
    pub channel: Channel,
    pub session_start: Instant,
    /// Wall clock at `session_start`.
    pub session_start_wall: jiff::Timestamp,
    pub silence_ms: u32,
    pub vocabulary: Vec<String>,
    /// Spoken language of the meeting, for the spelled-letters rule (`None`: not sent).
    pub language: Option<String>,
    pub models: SpeechModels,
    pub wav: Option<WavWriter>,
    pub meter: Arc<LevelMeter>,
    pub on_segment: SegmentFn,
    pub on_error: ErrorFn,
}

impl ChannelPipeline {
    pub fn start(cfg: PipelineConfig) -> ChannelPipeline {
        let (tx, rx) = unbounded::<Chunk>();
        let (utx, urx) = unbounded::<Utterance>();
        let channel = cfg.channel;
        let seg_config = SegmenterConfig { silence_ms: cfg.silence_ms as usize, ..Default::default() };
        let (start, start_wall, wav, meter, wav_error) =
            (cfg.session_start, cfg.session_start_wall, cfg.wav, cfg.meter, cfg.on_error.clone());
        #[expect(
            clippy::expect_used,
            reason = "spawning a thread only fails when the OS is out of threads or memory; `std::thread::spawn` panics in that case too"
        )]
        let vad = std::thread::Builder::new()
            .name(format!("steno.vad.{}", channel.as_str()))
            .spawn(move || vad_loop((channel, start, start_wall), seg_config, (wav, wav_error), meter, rx, utx))
            .expect("thread VAD");
        let corrector = VocabularyCorrector::new(&cfg.vocabulary);
        let (models, language, on_segment, on_error) = (cfg.models, cfg.language, cfg.on_segment, cfg.on_error);
        let stop = Arc::new(StopDeadline::default());
        let asr_stop = stop.clone();
        #[expect(
            clippy::expect_used,
            reason = "spawning a thread only fails when the OS is out of threads or memory; `std::thread::spawn` panics in that case too"
        )]
        let asr = std::thread::Builder::new()
            .name(format!("steno.asr.{}", channel.as_str()))
            .spawn(move || asr_loop((channel, start), models, corrector, language, (urx, asr_stop), on_segment, on_error))
            .expect("thread ASR");
        ChannelPipeline { tx: Some(tx), vad: Some(vad), asr: Some(asr), stop }
    }

    pub fn sender(&self) -> PipelineFeed {
        PipelineFeed { tx: self.tx.clone() }
    }

    /// Termine le flux : vide le segmenteur, transcrit les énoncés restants, ferme le WAV.
    /// Transcription stops at `STOP_DRAIN_BUDGET`; what is left then is reported (`backlog`).
    pub fn finish(&mut self) {
        self.stop.set(Instant::now() + STOP_DRAIN_BUDGET);
        self.tx = None;
        if let Some(h) = self.vad.take() {
            let _ = h.join();
        }
        if let Some(h) = self.asr.take() {
            let _ = h.join();
        }
    }
}

/// Entrée d'un canal, clonable (rappels du serveur son).
#[derive(Debug, Clone)]
pub struct PipelineFeed {
    tx: Option<Sender<Chunk>>,
}

impl PipelineFeed {
    pub fn feed(&self, samples: Vec<f32>) {
        if let (Some(tx), false) = (&self.tx, samples.is_empty()) {
            let _ = tx.send(Chunk { samples, at: Instant::now(), wall: jiff::Timestamp::now() });
        }
    }

    /// A feed without a pipeline, and a function returning the buffers it received so far (tests of
    /// this crate and of the sidecars, through the `test-support` feature).
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test() -> (PipelineFeed, impl Fn() -> Vec<Vec<f32>>) {
        let (tx, rx) = unbounded::<Chunk>();
        (PipelineFeed { tx: Some(tx) }, move || rx.try_iter().map(|c| c.samples).collect())
    }
}

/// How often (in VAD frames, about 5 s) a channel still without its Silero model looks for it.
const VAD_RECHECK_FRAMES: usize = 156;

fn vad_loop(
    clock: (Channel, Instant, jiff::Timestamp),
    config: SegmenterConfig,
    (wav, on_error): (Option<WavWriter>, ErrorFn),
    meter: Arc<LevelMeter>,
    rx: Receiver<Chunk>,
    out: Sender<Utterance>,
) {
    let mut vad = ChannelVad::make();
    let channel = clock.0.as_str();
    crate::log::info(&format!("canal {channel} : VAD {}", vad.name()));
    let mut frames = 0usize;
    consume_chunks(clock, config, (wav, &on_error), meter, rx, out, |frame| {
        frames += 1;
        if frames.is_multiple_of(VAD_RECHECK_FRAMES) && vad.take_up_silero() {
            crate::log::info(&format!("channel {channel}: now using the Silero VAD"));
        }
        vad.probability(frame)
    });
}

/// Message of the `recording_failed` error sent when a channel's WAV can no longer be written.
fn recording_stopped(path: &std::path::Path, e: &anyhow::Error) -> String {
    let file = path.file_name().map(|f| f.to_string_lossy()).unwrap_or_default();
    format!("L'audio de la réunion n'est plus enregistré ({file} : {e:#}) : la transcription en direct continue.")
}

fn consume_chunks(
    (channel, start, start_wall): (Channel, Instant, jiff::Timestamp),
    config: SegmenterConfig,
    (mut wav, on_error): (Option<WavWriter>, &ErrorFn),
    meter: Arc<LevelMeter>,
    rx: Receiver<Chunk>,
    out: Sender<Utterance>,
    mut probability: impl FnMut(&[f32]) -> f32,
) -> usize {
    let mut segmenter = UtteranceSegmenter::new(config);
    let mut pending: Vec<f32> = Vec::with_capacity(VAD_FRAME * 4);
    let rate = SAMPLE_RATE as f64;
    let gap_threshold = samples(GAP_THRESHOLD_SECONDS * rate);
    let mut wav_failed = false;
    // A failed write (disk full, folder removed, 4 GiB limit) ends the recording of this channel,
    // reported once; listening goes on.
    let mut write_wav = |wav: &mut Option<WavWriter>, f: &mut dyn FnMut(&mut WavWriter) -> anyhow::Result<()>| {
        if let (Some(w), false) = (wav.as_mut(), wav_failed)
            && let Err(e) = f(w)
        {
            wav_failed = true;
            crate::log::error(&format!("écriture de {} impossible : {e:#}", w.path.display()));
            on_error(ErrorCode::RecordingFailed, recording_stopped(&w.path, &e), true);
        }
    };
    let mut shifts = ClockShifts::default();
    let mut process = |frame: &[f32], segmenter: &mut UtteranceSegmenter, shifts: &ClockShifts| {
        let p = probability(frame);
        for u in segmenter.push(frame, p) {
            let _ = out.send(shifts.stamp(u));
        }
    };

    for chunk in rx.iter() {
        // 1. Trou dans le flux ?
        let elapsed = samples((chunk.at.duration_since(start).as_secs_f64() * rate).round());
        let wav_gap = elapsed.saturating_sub(segmenter.position + pending.len() + chunk.samples.len());
        if wav_gap > gap_threshold {
            let mut gap = wav_gap;
            if !pending.is_empty() {
                let pad = VAD_FRAME - pending.len();
                pending.resize(VAD_FRAME, 0.0);
                gap = gap.saturating_sub(pad);
                process(&pending, &mut segmenter, &shifts);
                pending.clear();
            }
            crate::log::debug(&format!("canal {} : trou de {:.2} s", channel.as_str(), gap as f64 / rate));
            if let Some(u) = segmenter.skip(gap) {
                let _ = out.send(shifts.stamp(u));
            }
            // The padded VAD frame consumes part of the gap, but none of its zeroes
            // have reached the WAV: write the full elapsed gap here.
            write_wav(&mut wav, &mut |w| w.append_silence(wav_gap));
        }
        // 2. Did the computer sleep? The monotonic clock did not count it, so it is no gap
        // above; the wall clock did. It ends the sentence and shifts the later ones' `ts`.
        let clock_offset = chunk.wall.duration_since(start_wall).as_secs_f64() - chunk.at.duration_since(start).as_secs_f64();
        if shifts.observe(segmenter.position + pending.len(), clock_offset) {
            crate::log::info(&format!("channel {}: wall clock {clock_offset:+.1} s from the session clock (sleep?)", channel.as_str()));
            if let Some(u) = segmenter.skip(0) {
                let _ = out.send(shifts.stamp(u));
            }
        }
        // 3. Audio réel.
        write_wav(&mut wav, &mut |w| w.append(&chunk.samples));
        meter.add(&chunk.samples, channel);
        pending.extend_from_slice(&chunk.samples);
        let mut offset = 0;
        while pending.len() - offset >= VAD_FRAME {
            let frame = pending[offset..offset + VAD_FRAME].to_vec();
            process(&frame, &mut segmenter, &shifts);
            offset += VAD_FRAME;
        }
        pending.drain(..offset);
    }

    let elapsed_samples = segmenter.position + pending.len();
    // Fin de flux : dernière trame partielle puis vidage.
    if !pending.is_empty() {
        pending.resize(VAD_FRAME, 0.0);
        process(&pending, &mut segmenter, &shifts);
    }
    if let Some(u) = segmenter.flush() {
        let _ = out.send(shifts.stamp(u));
    }
    if let Some(w) = wav.as_mut()
        && let Err(e) = w.close()
    {
        crate::log::warn(&format!("fermeture de {} : {e:#}", w.path.display()));
    }
    elapsed_samples
}

fn asr_loop(
    (channel, start): (Channel, Instant),
    models: SpeechModels,
    corrector: VocabularyCorrector,
    language: Option<String>,
    (rx, stop): (Receiver<Utterance>, Arc<StopDeadline>),
    on_segment: SegmentFn,
    on_error: ErrorFn,
) {
    let report = |code, message, recoverable| on_error(code, message, recoverable);
    backlog::run((channel, start), &rx, &stop, &Limits::default(), report, |u| {
        // Waiting for the model (none once loaded; minutes for its first download) is not
        // transcription lag: `backlog` leaves that time out.
        let asked = Instant::now();
        let recognizer = models.recognizer();
        let waited = asked.elapsed();
        let recognizer = match recognizer {
            Ok(r) => r,
            Err((msg, first)) => {
                if first {
                    on_error(
                        ErrorCode::ModelMissing,
                        format!(
                            "Modèle de transcription indisponible : {msg}. Vérifiez la connexion à Internet (le modèle se télécharge au démarrage de l'écoute) ou lancez `steno doctor`."
                        ),
                        false,
                    );
                }
                return waited;
            }
        };
        let started = Instant::now();
        match recognizer.transcribe_scored(&u.samples) {
            Ok(heard) => {
                let text = corrector.correct(&normalize_letters(&heard.text, language.as_deref()));
                if text.is_empty() {
                    return waited;
                }
                if let Some(why) = hallucination::rejection(&text, heard.confidence, u.duration(), hallucination::rms_db(&u.samples)) {
                    // The words stay out of steno.log: only the debug level prints them.
                    crate::log::info(&rejected_line(channel.as_str(), &text, u.duration(), &why));
                    crate::log::debug(&format!("channel {}: dropped text « {text} »", channel.as_str()));
                    return waited;
                }
                crate::log::debug(&format!(
                    "canal {} : {:.1} s transcrits en {:.2} s",
                    channel.as_str(),
                    u.duration(),
                    started.elapsed().as_secs_f64()
                ));
                on_segment(&u, text);
            }
            Err(e) => on_error(ErrorCode::AsrFailed, format!("Transcription impossible : {e:#}"), true),
        }
        waited
    });
}

/// INFO line for a sentence the false-sentence filter dropped: channel, length, duration and
/// reason, never the words (steno.log ends up in bug reports).
fn rejected_line(channel: &str, text: &str, duration: f64, why: &str) -> String {
    format!("channel {channel}: sentence dropped ({} chars, {duration:.1} s): {why}", text.chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Decoder, Recognizer, Transcript};
    use std::fs::File;
    use std::time::Duration;

    #[test]
    fn rejected_line_has_no_transcript_text() {
        let line = rejected_line("me", "OK, 42k then", 0.84, "phrase courte peu fiable");
        assert_eq!(line, "channel me: sentence dropped (12 chars, 0.8 s): phrase courte peu fiable");
        assert!(!line.contains("42k"));
    }

    /// A recognizer that hears `text` with `confidence`, whatever the audio.
    struct Heard {
        text: &'static str,
        confidence: Option<f32>,
    }

    impl Decoder for Heard {
        fn decode(&self, _samples: &[f32]) -> anyhow::Result<Transcript> {
            Ok(Transcript { text: self.text.into(), confidence: self.confidence })
        }
    }

    fn unsure() -> anyhow::Result<Recognizer> {
        Ok(Recognizer::with_decoder(Heard { text: "Bonjour merci", confidence: Some(0.2) }))
    }

    fn sure() -> anyhow::Result<Recognizer> {
        Ok(Recognizer::with_decoder(Heard { text: "Bonjour merci", confidence: Some(0.9) }))
    }

    /// The sentences `asr_loop` emits for one utterance of 1.5 s of speech, with a recognizer
    /// from `loader`.
    fn emitted(loader: fn() -> anyhow::Result<Recognizer>) -> Vec<String> {
        let segments = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = segments.clone();
        let on_segment: SegmentFn = Arc::new(move |_: &Utterance, text: String| sink.lock().unwrap().push(text));
        let (on_error, _) = error_sink();
        let (tx, rx) = unbounded();
        // A steady level of about -12 dBFS: well above the silence the filter drops.
        let speech = Utterance { samples: vec![0.25; 24_000], start_sample: 0, end_sample: 24_000, sample_rate: 16_000, clock_shift: 0.0 };
        tx.send(speech).unwrap();
        drop(tx);
        let models = SpeechModels::with_loader(loader);
        let stop = Arc::new(StopDeadline::default());
        asr_loop((Channel::Me, Instant::now()), models, VocabularyCorrector::new(&[]), None, (rx, stop), on_segment, on_error);
        segments.lock().unwrap().clone()
    }

    #[test]
    fn a_two_word_sentence_the_model_is_unsure_of_is_dropped() {
        // Issue #331: the model's confidence reaches the false-sentence filter, so its rule for
        // short sentences transcribed with a low confidence applies on Linux as on macOS.
        assert!(emitted(unsure).is_empty());
        // The same words with a confident transcription are kept: the confidence drops them.
        assert_eq!(emitted(sure), ["Bonjour merci"]);
    }

    /// An error callback, and a function returning the errors it received so far.
    fn error_sink() -> (ErrorFn, impl Fn() -> Vec<(ErrorCode, String, bool)>) {
        let errors = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = errors.clone();
        (Arc::new(move |code, message, recoverable| sink.lock().unwrap().push((code, message, recoverable))), move || {
            errors.lock().unwrap().clone()
        })
    }

    /// A file every write to fails: `/dev/full` (disk full) on Linux, a read-only handle
    /// elsewhere.
    fn unwritable(dir: &std::path::Path) -> File {
        if cfg!(target_os = "linux") {
            return File::options().write(true).open("/dev/full").unwrap();
        }
        let path = dir.join("read-only.wav");
        File::create(&path).unwrap();
        File::open(&path).unwrap()
    }

    #[test]
    fn a_failing_recording_is_reported_once_and_listening_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let at_limit = dir.path().join("them.wav");
        let writers = [
            // Disk full (or read-only) from the first write.
            (WavWriter::on_file(&dir.path().join("me.wav"), unwritable(dir.path()), 0), "me.wav"),
            // 4 GiB WAV limit reached after one second of audio (about 37 hours at 16 kHz).
            (WavWriter::on_file(&at_limit, File::create(&at_limit).unwrap(), u32::MAX - 66 - 32_000), "them.wav"),
        ];
        for (wav, file) in writers {
            let (start, start_wall) = (Instant::now(), jiff::Timestamp::now());
            let (tx, rx) = unbounded();
            let (out, _) = unbounded();
            // Several seconds of audio, with a gap (silence written to the WAV) in the middle.
            for (offset, count) in [(0, 16_000), (16_000, 16_000), (64_000, 16_000), (80_000, 512)] {
                let after = Duration::from_secs_f64((offset + count) as f64 / 16_000.0);
                let wall = start_wall + jiff::SignedDuration::try_from(after).unwrap();
                tx.send(Chunk { samples: vec![0.25; count], at: start + after, wall }).unwrap();
            }
            drop(tx);
            let (on_error, errors) = error_sink();
            let elapsed = consume_chunks(
                (Channel::Me, start, start_wall),
                SegmenterConfig::default(),
                (Some(wav), &on_error),
                Arc::new(LevelMeter::default()),
                rx,
                out,
                |_| 0.0,
            );
            // Listening went on to the end of the stream.
            assert_eq!(elapsed, 80_512);
            let errors = errors();
            assert_eq!(errors.len(), 1, "{file}: {errors:?}");
            let (code, message, recoverable) = &errors[0];
            assert_eq!(*code, ErrorCode::RecordingFailed);
            assert!(*recoverable);
            assert!(message.starts_with(&format!("L'audio de la réunion n'est plus enregistré ({file} : ")), "{message}");
            assert!(message.ends_with(") : la transcription en direct continue."), "{message}");
        }
        assert_eq!(std::fs::metadata(&at_limit).unwrap().len(), 32_000);
    }

    #[test]
    fn partial_frames_and_repeated_gaps_preserve_exact_wav_offsets() {
        for initial in [1, 100, 511, 512] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("me.wav");
            let (start, start_wall) = (Instant::now(), jiff::Timestamp::now());
            let (tx, rx) = unbounded();
            let (out, _) = unbounded();
            for (offset, count, value) in [(0, initial, 0.25), (16_000, 512, 0.5), (32_000, 100, 0.25), (48_000, 512, 0.5)] {
                let after = Duration::from_secs_f64((offset + count) as f64 / 16_000.0);
                let wall = start_wall + jiff::SignedDuration::try_from(after).unwrap();
                tx.send(Chunk { samples: vec![value; count], at: start + after, wall }).unwrap();
            }
            drop(tx);
            let elapsed = consume_chunks(
                (Channel::Me, start, start_wall),
                SegmenterConfig::default(),
                (Some(WavWriter::create(&path, 16_000).unwrap()), &error_sink().0),
                Arc::new(LevelMeter::default()),
                rx,
                out,
                |_| 0.0,
            );
            let samples = crate::wav::load_mono_16k(&path).unwrap();
            assert_eq!(elapsed, 48_512);
            assert_eq!(samples.len(), elapsed);
            assert!(samples[initial..16_000].iter().all(|s| *s == 0.0));
            assert!(samples[16_000..16_512].iter().all(|s| *s > 0.49));
            assert!(samples[48_000..48_512].iter().all(|s| *s > 0.49));
        }
    }

    /// Feeds runs of `(value, number of 100 ms buffers, slept)`, where `slept` is how far the wall
    /// clock is ahead of the monotonic one (the computer slept that long before the run).
    fn utterances_for(runs: &[(f32, usize, f64)]) -> Vec<Utterance> {
        let (start, start_wall) = (Instant::now(), jiff::Timestamp::now());
        let (tx, rx) = unbounded();
        let (out, utterances) = unbounded();
        let mut position = 0usize;
        for &(value, buffers, slept) in runs {
            for _ in 0..buffers {
                position += 1_600;
                let at = Duration::from_secs_f64(position as f64 / 16_000.0);
                let wall = start_wall + jiff::SignedDuration::from_secs_f64(at.as_secs_f64() + slept);
                tx.send(Chunk { samples: vec![value; 1_600], at: start + at, wall }).unwrap();
            }
        }
        drop(tx);
        let speech = |frame: &[f32]| if frame.iter().any(|s| s.abs() > 0.1) { 1.0 } else { 0.0 };
        consume_chunks(
            (Channel::Me, start, start_wall),
            SegmenterConfig::default(),
            (None, &error_sink().0),
            Arc::new(LevelMeter::default()),
            rx,
            out,
            speech,
        );
        utterances.try_iter().collect()
    }

    #[test]
    fn sentences_after_a_sleep_carry_the_time_slept() {
        // 1 s of speech, 10 minutes of sleep (the monotonic clock stops), 1 s of speech.
        let u = utterances_for(&[(0.5, 10, 0.0), (0.5, 10, 600.0), (0.0, 20, 600.0)]);
        let ends: Vec<_> = u.iter().map(|u| (u.end_sample, u.clock_shift)).collect();
        assert_eq!(u.len(), 2, "the sleep ends the sentence: {ends:?}");
        assert!(u[0].end_sample <= 16_000);
        assert!(u[0].clock_shift.abs() < 0.01);
        assert!(u[1].t1() > 1.9 && u[1].t1() < 2.3, "t0/t1 stay on the sample clock: {}", u[1].t1());
        assert!((u[1].clock_shift - 600.0).abs() < 0.01, "{}", u[1].clock_shift);
    }

    #[test]
    fn small_clock_jitter_does_not_split_a_sentence() {
        let u = utterances_for(&[(0.5, 10, 0.0), (0.5, 10, 0.3), (0.0, 20, 0.3)]);
        assert_eq!(u.len(), 1);
        assert!(u[0].clock_shift.abs() < 0.01);
    }

    #[test]
    fn clock_shift_applies_from_the_sample_where_it_was_measured() {
        let mut shifts = ClockShifts::default();
        assert!(!shifts.observe(1_000, 0.4));
        assert!(shifts.observe(16_000, 600.0));
        assert!(!shifts.observe(32_000, 600.5));
        assert!(shifts.observe(48_000, -30.0), "a wall clock set back is followed too");
        assert_eq!(shifts.at(16_000), 0.0, "an utterance ending at the sleep was said before it");
        assert_eq!(shifts.at(16_001), 600.0);
        assert_eq!(shifts.at(48_000), 600.0);
        assert_eq!(shifts.at(60_000), -30.0);
    }
}
