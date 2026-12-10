//! `transcribe_file` (docs/contracts.md §2, "Recording import"): an existing recording becomes
//! sentences and speaker turns. The file is decoded once into a 16 kHz WAV ([`crate::media`]),
//! then read 30 s at a time through voice detection and the segmenter, like live audio: memory
//! holds one excerpt and one sentence, whatever the length of the file. Diarization reads the
//! whole decoded WAV (as after a meeting, `load_mono_16k`).

use crate::media::{Cancel, FileError};
use crate::post::ClipSource;
use crate::segmenter::{SegmenterConfig, UtteranceSegmenter};

/// Samples read at a time (30 s at 16 kHz).
pub(crate) const EXCERPT_SAMPLES: usize = 30 * 16_000;
/// Voice detection frame (Silero's).
pub(crate) const FRAME: usize = 512;

/// Cuts the decoded audio into sentences and transcribes them. `probability` is the voice
/// detection, `recognize` the transcription, `progress(seconds)` follows the reading and
/// `emit(t0, t1, text)` gets each kept sentence. Returns the number of sentences sent.
#[expect(clippy::too_many_arguments, reason = "the steps are passed in so tests can replace the models")]
pub(crate) fn transcribe<S: ClipSource>(
    source: &mut S,
    probability: &mut dyn FnMut(&[f32]) -> f32,
    language: &str,
    corrector: &crate::filters::VocabularyCorrector,
    cancel: &Cancel,
    recognize: &mut dyn FnMut(&[f32]) -> anyhow::Result<String>,
    progress: &mut dyn FnMut(f64),
    emit: &mut dyn FnMut(f64, f64, String),
) -> Result<usize, FileError> {
    let mut segmenter = UtteranceSegmenter::new(SegmenterConfig::default());
    let length = source.length();
    let mut sent = 0;
    let mut frame: Vec<f32> = Vec::with_capacity(FRAME);
    let mut position = 0;
    let mut handle = |u: crate::segmenter::Utterance, sent: &mut usize| -> Result<(), FileError> {
        cancel.check()?;
        let text = match recognize(&u.samples) {
            Ok(t) => t,
            Err(e) => {
                crate::log::warn(&format!("file sentence at {:.1} s not transcribed: {e:#}", u.t0()));
                return Ok(());
            }
        };
        let text = text.trim();
        if !crate::post::usable(text, u.duration()) {
            return Ok(());
        }
        let text = corrector.correct(&crate::filters::normalize_letters(text, Some(language)));
        emit(u.t0(), u.t1(), text);
        *sent += 1;
        Ok(())
    };
    while position < length {
        cancel.check()?;
        let end = (position + EXCERPT_SAMPLES).min(length);
        let samples = source.read(position..end).map_err(|e| FileError::Failed(format!("lecture de l'audio décodé ({e:#})")))?;
        if samples.is_empty() {
            break;
        }
        for &s in &samples {
            frame.push(s);
            if frame.len() == FRAME {
                let p = probability(&frame);
                for u in segmenter.push(&frame, p) {
                    handle(u, &mut sent)?;
                }
                frame.clear();
            }
        }
        position = end;
        progress(position as f64 / 16_000.0);
    }
    if !frame.is_empty() {
        frame.resize(FRAME, 0.0);
        let p = probability(&frame);
        for u in segmenter.push(&frame, p) {
            handle(u, &mut sent)?;
        }
    }
    if let Some(u) = segmenter.flush() {
        handle(u, &mut sent)?;
    }
    Ok(sent)
}

/// Sends at most one progress event per second and stage (the last one always goes).
pub(crate) struct Throttle {
    last: Option<std::time::Instant>,
}

impl Throttle {
    pub(crate) fn new() -> Self {
        Throttle { last: None }
    }

    pub(crate) fn allow(&mut self, force: bool) -> bool {
        let now = std::time::Instant::now();
        if force || self.last.is_none_or(|t| now.duration_since(t) >= std::time::Duration::from_secs(1)) {
            self.last = Some(now);
            return true;
        }
        false
    }
}

/// Runs a whole request on the calling thread and sends its events: progress, sentences, then
/// `file_done` or one `error`. The decoded audio is deleted whatever happens.
#[cfg(target_os = "linux")]
pub(crate) fn run(request: crate::protocol::FileRequest, cancel: Cancel, models: &crate::models::SpeechModels) {
    use crate::log;
    use crate::protocol::Outgoing;
    let id = request.request_id.clone();
    let decoded = std::path::Path::new(&request.audio_dir).join(steno_protocol::DECODED_FILE);
    let started = std::time::Instant::now();
    let result = run_steps(&request, &cancel, models, &decoded);
    if let Err(e) = std::fs::remove_file(&decoded)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn(&format!("decoded audio not deleted ({e}): {}", decoded.display()));
    }
    match result {
        Ok((duration, turns)) => {
            log::info(&format!("file transcribed: {duration:.0} s of audio in {:.1} s", started.elapsed().as_secs_f64()));
            log::send(&Outgoing::FileDone { request_id: id, duration, turns });
        }
        Err(e) => {
            log::warn(&format!("transcribe_file: {}", e.message()));
            log::send(&Outgoing::Error { code: e.code(), message: e.message(), recoverable: true });
        }
    }
}

#[cfg(target_os = "linux")]
fn run_steps(
    request: &crate::protocol::FileRequest,
    cancel: &Cancel,
    models: &crate::models::SpeechModels,
    decoded: &std::path::Path,
) -> Result<(f64, Vec<steno_protocol::Turn>), FileError> {
    use crate::log;
    use crate::models;
    use crate::protocol::Outgoing;
    let id = &request.request_id;
    let send_progress = |stage: &'static str, done: f64, total: f64| {
        log::send(&Outgoing::FileProgress { request_id: id.clone(), stage, done, total });
    };

    // 1. Decoding.
    let ffmpeg = crate::media::ffmpeg_from_core();
    let mut throttle = Throttle::new();
    let duration = crate::media::decode_to_wav(
        std::path::Path::new(&request.file),
        decoded,
        cancel,
        &mut |done, total| {
            if throttle.allow(done == 0.0) {
                send_progress("decode", done, total);
            }
        },
        ffmpeg.as_deref(),
    )?;
    send_progress("decode", duration, duration);

    // 2. Transcription: Canary at the fixed language when it knows it, Parakeet otherwise.
    cancel.check()?;
    let language = request.language.as_str();
    let canary = if models::FINAL_LANGUAGES.contains(&language) {
        match models::FinalRecognizer::load(language) {
            Ok(r) => Some(r),
            Err(e) => {
                log::warn(&format!("Canary unavailable for the file ({e:#}): Parakeet instead"));
                None
            }
        }
    } else {
        None
    };
    let parakeet = match canary {
        Some(_) => None,
        None => Some(models.recognizer().map_err(|(e, _)| FileError::Failed(format!("modèle de transcription indisponible ({e})")))?),
    };
    models::fetch_vad_model();
    let mut vad = models::ChannelVad::make();
    let mut reader = crate::wav::WavClipReader::open(decoded).map_err(|e| FileError::Failed(format!("{e:#}")))?;
    let corrector = crate::filters::VocabularyCorrector::new(&request.vocabulary);
    let mut throttle = Throttle::new();
    send_progress("transcribe", 0.0, duration);
    let sentences = transcribe(
        &mut reader,
        &mut |frame| vad.probability(frame),
        language,
        &corrector,
        cancel,
        &mut |samples| match (&canary, &parakeet) {
            (Some(c), _) => c.transcribe(samples),
            (None, Some(p)) => p.transcribe(samples),
            (None, None) => Err(anyhow::anyhow!("aucun modèle")),
        },
        &mut |done| {
            if throttle.allow(false) {
                send_progress("transcribe", done, duration);
            }
        },
        &mut |t0, t1, text| log::send(&Outgoing::FileSegment { request_id: id.clone(), t0, t1, text }),
    )?;
    drop(canary);
    send_progress("transcribe", duration, duration);
    if sentences == 0 {
        // No speech: nothing to diarize, and the core creates no meeting.
        return Ok((duration, vec![]));
    }

    // 3. Speakers.
    if !request.diarize {
        return Ok((duration, vec![]));
    }
    cancel.check()?;
    send_progress("diarize", 0.0, duration);
    let turns = match crate::wav::load_mono_16k(decoded).and_then(|s| models::diarize(&s)) {
        Ok(raw) => crate::post::turns(&raw, 0.3),
        Err(e) => {
            // The sentences stay usable without speakers.
            log::warn(&format!("file diarization failed: {e:#}"));
            vec![]
        }
    };
    cancel.check()?;
    send_progress("diarize", duration, duration);
    Ok((duration, turns))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::tests::bursts;

    struct Memory(Vec<f32>);
    impl ClipSource for Memory {
        fn length(&self) -> usize {
            self.0.len()
        }
        fn read(&mut self, range: std::ops::Range<usize>) -> anyhow::Result<Vec<f32>> {
            Ok(self.0[range.start.min(self.0.len())..range.end.min(self.0.len())].to_vec())
        }
    }

    /// A recording of `seconds` never held in memory: one 2 s burst every minute.
    struct Generated {
        length: usize,
        reads: usize,
        largest: usize,
    }
    impl ClipSource for Generated {
        fn length(&self) -> usize {
            self.length
        }
        #[expect(clippy::cast_possible_truncation, reason = "samples within [-0.3, 0.3]")]
        fn read(&mut self, range: std::ops::Range<usize>) -> anyhow::Result<Vec<f32>> {
            self.reads += 1;
            self.largest = self.largest.max(range.len());
            Ok(range
                .map(|i| {
                    let in_minute = i % (60 * 16_000);
                    if (10 * 16_000..12 * 16_000).contains(&in_minute) { (0.3 * (i as f64 * 0.0864).sin()) as f32 } else { 0.0 }
                })
                .collect())
        }
    }

    fn energy() -> impl FnMut(&[f32]) -> f32 {
        let mut vad = crate::segmenter::EnergyVad::default();
        move |f| vad.probability(f)
    }

    #[test]
    fn each_burst_is_one_sentence_at_its_place() {
        let mut n = 0;
        let mut sentences = vec![];
        let mut progress = vec![];
        let signal = bursts(3, 2.0, 1.5, 16_000);
        let count = transcribe(
            &mut Memory(signal.clone()),
            &mut energy(),
            "fr",
            &crate::filters::VocabularyCorrector::new(&["Hublot".into()]),
            &Cancel::default(),
            &mut |_| {
                n += 1;
                Ok(format!("  Phrase numéro {n} sur le projet Hublot. "))
            },
            &mut |s| progress.push(s),
            &mut |t0, t1, text| sentences.push((t0, t1, text)),
        )
        .unwrap();
        assert_eq!(count, 3);
        for (k, (t0, t1, text)) in sentences.iter().enumerate() {
            let start = 1.5 + k as f64 * 3.5;
            assert!((t0 - start).abs() < 0.3, "sentence {k} starts at {t0}");
            assert!((t1 - (start + 2.0)).abs() < 0.3, "sentence {k} ends at {t1}");
            assert_eq!(text, &format!("Phrase numéro {} sur le projet Hublot.", k + 1));
        }
        assert!((progress.last().unwrap() - signal.len() as f64 / 16_000.0).abs() < 1e-9);
    }

    /// Doubtful text (no letter, loops) is dropped, a failed sentence does not stop the file.
    #[test]
    fn doubtful_or_failed_sentences_are_dropped() {
        let mut n = 0;
        let mut texts = vec![];
        let count = transcribe(
            &mut Memory(bursts(3, 2.0, 1.5, 16_000)),
            &mut energy(),
            "fr",
            &crate::filters::VocabularyCorrector::new(&[]),
            &Cancel::default(),
            &mut |_| {
                n += 1;
                match n {
                    1 => Ok("…".into()),
                    2 => Err(anyhow::anyhow!("modèle en panne")),
                    _ => Ok("On garde celle-ci.".into()),
                }
            },
            &mut |_| {},
            &mut |_, _, t| texts.push(t),
        )
        .unwrap();
        assert_eq!(count, 1);
        assert_eq!(texts, vec!["On garde celle-ci."]);
    }

    /// A 3-hour file is read by 30 s excerpts only, and a sentence holds its own samples only.
    #[test]
    fn a_three_hour_file_is_read_by_excerpts() {
        let mut source = Generated { length: 3 * 3600 * 16_000, reads: 0, largest: 0 };
        let mut longest = 0;
        let count = transcribe(
            &mut source,
            &mut energy(),
            "fr",
            &crate::filters::VocabularyCorrector::new(&[]),
            &Cancel::default(),
            &mut |s| {
                longest = longest.max(s.len());
                Ok("Une phrase du point hebdomadaire.".into())
            },
            &mut |_| {},
            &mut |_, _, _| {},
        )
        .unwrap();
        assert_eq!(count, 180);
        assert_eq!(source.largest, EXCERPT_SAMPLES);
        assert_eq!(source.reads, 3 * 3600 / 30);
        assert!(longest <= 4 * 16_000, "{longest}");
    }

    #[test]
    fn cancellation_stops_between_sentences() {
        let cancel = Cancel::default();
        let mut sentences = 0;
        let r = transcribe(
            &mut Memory(bursts(5, 2.0, 1.5, 16_000)),
            &mut energy(),
            "fr",
            &crate::filters::VocabularyCorrector::new(&[]),
            &cancel.clone(),
            &mut |_| Ok("Une phrase.".into()),
            &mut |_| {},
            &mut |_, _, _| {
                sentences += 1;
                cancel.cancel();
            },
        );
        assert_eq!(r, Err(FileError::Cancelled));
        assert_eq!(sentences, 1);
    }

    #[test]
    fn progress_is_throttled_but_forced_events_go() {
        let mut t = Throttle::new();
        assert!(t.allow(false));
        assert!(!t.allow(false));
        assert!(t.allow(true));
    }
}
