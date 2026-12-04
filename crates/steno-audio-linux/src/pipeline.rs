//! Chaîne de traitement d'un canal (« me » ou « them ») :
//!   échantillons 16 kHz → (WAV) → niveaux → VAD → segmenteur → ASR → vocabulaire → segment.
//!
//! Deux threads par canal : la boucle VAD (consomme l'audio, détecte les énoncés) et la boucle
//! ASR (transcrit les énoncés dans l'ordre ; le modèle est partagé entre canaux). Les trous du
//! flux (flux recréé, veille…) sont détectés grâce à l'horloge monotone : l'horloge du
//! segmenteur avance d'autant et le WAV est complété par du silence, ce qui garde t0/t1 alignés
//! sur le `start` de la session. Port de `ChannelPipeline.swift`.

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

pub(crate) type SegmentFn = Arc<dyn Fn(&Utterance, String) + Send + Sync>;
pub(crate) type ErrorFn = Arc<dyn Fn(ErrorCode, String, bool) + Send + Sync>;

struct Chunk {
    samples: Vec<f32>,
    at: Instant,
}

pub(crate) struct ChannelPipeline {
    tx: Option<Sender<Chunk>>,
    vad: Option<JoinHandle<()>>,
    asr: Option<JoinHandle<()>>,
    /// Set by `finish`: when the ASR thread gives up what is left of its backlog.
    stop: Arc<StopDeadline>,
}

/// Écart minimal entre l'horloge et l'audio reçu pour considérer qu'il y a un trou.
const GAP_THRESHOLD_SECONDS: f64 = 0.5;

pub(crate) struct PipelineConfig {
    pub channel: Channel,
    pub session_start: Instant,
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
    pub(crate) fn start(cfg: PipelineConfig) -> ChannelPipeline {
        let (tx, rx) = unbounded::<Chunk>();
        let (utx, urx) = unbounded::<Utterance>();
        let channel = cfg.channel;
        let seg_config = SegmenterConfig { silence_ms: cfg.silence_ms as usize, ..Default::default() };
        let (start, wav, meter) = (cfg.session_start, cfg.wav, cfg.meter);
        #[expect(
            clippy::expect_used,
            reason = "spawning a thread only fails when the OS is out of threads or memory; `std::thread::spawn` panics in that case too"
        )]
        let vad = std::thread::Builder::new()
            .name(format!("steno.vad.{}", channel.as_str()))
            .spawn(move || vad_loop(channel, start, seg_config, wav, meter, rx, utx))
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

    pub(crate) fn sender(&self) -> PipelineFeed {
        PipelineFeed { tx: self.tx.clone() }
    }

    /// Termine le flux : vide le segmenteur, transcrit les énoncés restants, ferme le WAV.
    /// Transcription stops at `STOP_DRAIN_BUDGET`; what is left then is reported (`backlog`).
    pub(crate) fn finish(&mut self) {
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
#[derive(Clone)]
pub(crate) struct PipelineFeed {
    tx: Option<Sender<Chunk>>,
}

impl PipelineFeed {
    pub(crate) fn feed(&self, samples: Vec<f32>) {
        if let (Some(tx), false) = (&self.tx, samples.is_empty()) {
            let _ = tx.send(Chunk { samples, at: Instant::now() });
        }
    }

    /// A feed without a pipeline, and a function returning the buffers it received so far.
    #[cfg(test)]
    pub(crate) fn for_test() -> (PipelineFeed, impl Fn() -> Vec<Vec<f32>>) {
        let (tx, rx) = unbounded::<Chunk>();
        (PipelineFeed { tx: Some(tx) }, move || rx.try_iter().map(|c| c.samples).collect())
    }
}

fn vad_loop(
    channel: Channel,
    start: Instant,
    config: SegmenterConfig,
    wav: Option<WavWriter>,
    meter: Arc<LevelMeter>,
    rx: Receiver<Chunk>,
    out: Sender<Utterance>,
) {
    let mut vad = ChannelVad::make();
    crate::log::info(&format!("canal {} : VAD {}", channel.as_str(), vad.name()));
    consume_chunks((channel, start), config, wav, meter, rx, out, |frame| vad.probability(frame));
}

fn consume_chunks(
    (channel, start): (Channel, Instant),
    config: SegmenterConfig,
    mut wav: Option<WavWriter>,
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
    let mut write_wav = |wav: &mut Option<WavWriter>, f: &mut dyn FnMut(&mut WavWriter) -> anyhow::Result<()>| {
        if let (Some(w), false) = (wav.as_mut(), wav_failed)
            && let Err(e) = f(w)
        {
            wav_failed = true;
            crate::log::error(&format!("écriture de {} impossible : {e:#}", w.path.display()));
        }
    };
    let mut process = |frame: &[f32], segmenter: &mut UtteranceSegmenter| {
        let p = probability(frame);
        for u in segmenter.push(frame, p) {
            let _ = out.send(u);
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
                process(&pending, &mut segmenter);
                pending.clear();
            }
            crate::log::debug(&format!("canal {} : trou de {:.2} s", channel.as_str(), gap as f64 / rate));
            if let Some(u) = segmenter.skip(gap) {
                let _ = out.send(u);
            }
            // The padded VAD frame consumes part of the gap, but none of its zeroes
            // have reached the WAV: write the full elapsed gap here.
            write_wav(&mut wav, &mut |w| w.append_silence(wav_gap));
        }
        // 2. Audio réel.
        write_wav(&mut wav, &mut |w| w.append(&chunk.samples));
        meter.add(&chunk.samples, channel);
        pending.extend_from_slice(&chunk.samples);
        let mut offset = 0;
        while pending.len() - offset >= VAD_FRAME {
            let frame = pending[offset..offset + VAD_FRAME].to_vec();
            process(&frame, &mut segmenter);
            offset += VAD_FRAME;
        }
        pending.drain(..offset);
    }

    let elapsed_samples = segmenter.position + pending.len();
    // Fin de flux : dernière trame partielle puis vidage.
    if !pending.is_empty() {
        pending.resize(VAD_FRAME, 0.0);
        process(&pending, &mut segmenter);
    }
    if let Some(u) = segmenter.flush() {
        let _ = out.send(u);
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
                            "Modèle de transcription indisponible : {msg}. Lancez `make install` (téléchargement des modèles) puis réessayez."
                        ),
                        false,
                    );
                }
                return waited;
            }
        };
        let started = Instant::now();
        match recognizer.transcribe(&u.samples) {
            Ok(raw) => {
                let text = corrector.correct(&normalize_letters(raw.trim(), language.as_deref()));
                if text.is_empty() {
                    return waited;
                }
                if let Some(why) = hallucination::rejection(&text, None, u.duration(), hallucination::rms_db(&u.samples)) {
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
    use std::time::Duration;

    #[test]
    fn rejected_line_has_no_transcript_text() {
        let line = rejected_line("me", "OK, 42k then", 0.84, "phrase courte peu fiable");
        assert_eq!(line, "channel me: sentence dropped (12 chars, 0.8 s): phrase courte peu fiable");
        assert!(!line.contains("42k"));
    }

    #[test]
    fn partial_frames_and_repeated_gaps_preserve_exact_wav_offsets() {
        for initial in [1, 100, 511, 512] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("me.wav");
            let start = Instant::now();
            let (tx, rx) = unbounded();
            let (out, _) = unbounded();
            for (offset, count, value) in [(0, initial, 0.25), (16_000, 512, 0.5), (32_000, 100, 0.25), (48_000, 512, 0.5)] {
                tx.send(Chunk { samples: vec![value; count], at: start + Duration::from_secs_f64((offset + count) as f64 / 16_000.0) })
                    .unwrap();
            }
            drop(tx);
            let elapsed = consume_chunks(
                (Channel::Me, start),
                SegmenterConfig::default(),
                Some(WavWriter::create(&path, 16_000).unwrap()),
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
}
