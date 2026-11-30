//! Fin de réunion : retranscription (`Retranscriber.swift`) et mise en forme de la diarisation
//! (`Diarizer.swift`). Logique pure, testée ; les modèles sont dans `models.rs`.

use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;

use steno_protocol::{RetranscribeItem, RetranscribedItem, Turn, round};

// MARK: - Retranscription

/// Marge autour des bornes de la phrase (la VAD coupe parfois un peu tôt).
pub(crate) const MARGIN: f64 = 0.15;
/// En dessous, la phrase est trop courte : on garde le direct.
pub(crate) const MINIMUM_DURATION: f64 = 0.4;

/// A recording read by excerpt, positions counted in 16 kHz mono samples (`AudioClipSource` in
/// `Retranscriber.swift`).
pub(crate) trait ClipSource {
    /// Length in 16 kHz samples.
    fn length(&self) -> usize;
    /// The 16 kHz mono samples of `range`.
    fn read(&mut self, range: Range<usize>) -> anyhow::Result<Vec<f32>>;
}

/// Bounds (in 16 kHz samples) of a sentence's excerpt, margin included, in a recording of
/// `length` samples, or `None` if outside the file or too short.
pub(crate) fn bounds(t0: f64, t1: f64, length: usize) -> Option<Range<usize>> {
    let rate = 16_000.0;
    if !(t0.is_finite() && t1.is_finite()) || t1 - t0 < MINIMUM_DURATION {
        return None;
    }
    let a = (((t0 - MARGIN) * rate).floor().max(0.0)) as usize;
    let b = (((t1 + MARGIN) * rate).ceil() as usize).min(length);
    if b <= a || b - a < (MINIMUM_DURATION * rate) as usize {
        return None;
    }
    Some(a..b)
}

/// Le nouveau texte remplace-t-il le direct ? Non s'il est vide, sans lettre, part en boucle
/// ou contient bien plus de texte que l'audio n'en permet.
pub(crate) fn usable(text: &str, duration: f64) -> bool {
    if !text.chars().any(char::is_alphabetic) {
        return false;
    }
    if has_loop(text) {
        return false;
    }
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if words.len() >= 12 {
        let distinct: std::collections::HashSet<&&str> = words.iter().collect();
        if (distinct.len() as f64) / (words.len() as f64) < 0.3 {
            return false;
        }
    }
    // Faster than 40 characters per second: not real speech.
    !(duration > 0.0 && text.chars().count() as f64 / duration > 40.0)
}

/// Motif de 1 à 12 caractères répété au moins 7 fois de suite (`(.{1,12}?)\1{6,}`).
fn has_loop(text: &str) -> bool {
    let c: Vec<char> = text.chars().collect();
    for len in 1..=12 {
        if c.len() < len * 7 {
            break;
        }
        for start in 0..=c.len() - len * 7 {
            let pat = &c[start..start + len];
            if (1..7).all(|k| &c[start + k * len..start + (k + 1) * len] == pat) {
                return true;
            }
        }
    }
    false
}

/// Transcrit chaque phrase demandée depuis les fichiers conservés ; les phrases absentes du
/// résultat gardent le texte du direct. Each recording is opened once and only the current
/// sentence's samples are in memory.
pub(crate) fn run<S: ClipSource>(
    items: &[RetranscribeItem],
    audio_dir: &Path,
    mut transcribe: impl FnMut(&[f32]) -> anyhow::Result<String>,
    correct: impl Fn(&str) -> String,
    open: impl Fn(&Path) -> anyhow::Result<S>,
) -> Vec<RetranscribedItem> {
    let mut sources: HashMap<&str, Option<S>> = HashMap::new();
    let mut out = vec![];
    let mut kept = 0;
    let started = std::time::Instant::now();
    for item in items {
        let source = sources.entry(item.file.as_str()).or_insert_with(|| match open(&audio_dir.join(&item.file)) {
            Ok(s) => Some(s),
            Err(e) => {
                crate::log::warn(&format!("retranscription: {} is unreadable ({e:#})", item.file));
                None
            }
        });
        let Some((source, range)) = source.as_mut().and_then(|s| bounds(item.t0, item.t1, s.length()).map(|r| (s, r))) else {
            kept += 1;
            continue;
        };
        let chunk = match source.read(range) {
            Ok(chunk) => chunk,
            Err(e) => {
                crate::log::warn(&format!("retranscription: reading sentence {} failed ({e:#})", item.id));
                kept += 1;
                continue;
            }
        };
        match transcribe(&chunk) {
            Ok(raw) => {
                let raw = raw.trim();
                if !usable(raw, item.t1 - item.t0) {
                    // The words stay out of steno.log: only the debug level prints them.
                    crate::log::info(&doubtful_line(item.id, raw, item.t1 - item.t0));
                    crate::log::debug(&format!(
                        "retranscription: doubtful text of sentence {} « {} »",
                        item.id,
                        raw.chars().take(60).collect::<String>()
                    ));
                    kept += 1;
                    continue;
                }
                out.push(RetranscribedItem { id: item.id, text: correct(raw) });
            }
            Err(e) => {
                crate::log::warn(&format!("retranscription de la phrase {} : {e:#}", item.id));
                kept += 1;
            }
        }
    }
    crate::log::info(&format!(
        "retranscription : {} phrases réécrites, {kept} gardées, {:.1} s",
        out.len(),
        started.elapsed().as_secs_f64()
    ));
    out
}

// MARK: - Diarisation

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawSpeakerTurn {
    pub speaker: i32,
    pub start: f64,
    pub end: f64,
}

/// Renomme les locuteurs S1, S2… par ordre de première prise de parole et fusionne les tours
/// consécutifs d'un même locuteur séparés de moins de `merge_gap` secondes.
pub(crate) fn turns(raw: &[RawSpeakerTurn], merge_gap: f64) -> Vec<Turn> {
    // Non-finite bounds (NaN, infinity) are dropped before any comparison or rounding.
    let mut sorted: Vec<&RawSpeakerTurn> = raw.iter().filter(|t| t.start.is_finite() && t.end.is_finite() && t.end > t.start).collect();
    sorted.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut labels: Vec<(i32, String)> = vec![];
    let mut result: Vec<Turn> = vec![];
    for t in sorted {
        let label = match labels.iter().find(|(id, _)| *id == t.speaker) {
            Some((_, l)) => l.clone(),
            None => {
                let l = format!("S{}", labels.len() + 1);
                labels.push((t.speaker, l.clone()));
                l
            }
        };
        match result.last_mut() {
            Some(last) if last.speaker == label && t.start - last.t1 <= merge_gap => last.t1 = last.t1.max(t.end),
            _ => result.push(Turn { t0: t.start, t1: t.end, speaker: label }),
        }
    }
    result.into_iter().map(|t| Turn { t0: round(t.t0, 2), t1: round(t.t1, 2), speaker: t.speaker }).collect()
}

/// INFO line for a sentence kept because its re-transcription looks doubtful: id, length and
/// duration, never the words (steno.log ends up in bug reports).
fn doubtful_line(id: i64, raw: &str, duration: f64) -> String {
    format!("retranscription: sentence {id} kept (doubtful text, {} chars, {duration:.1} s)", raw.chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubtful_line_has_no_transcript_text() {
        let line = doubtful_line(7, "merci merci merci", 2.04);
        assert_eq!(line, "retranscription: sentence 7 kept (doubtful text, 17 chars, 2.0 s)");
        assert!(!line.contains("merci"));
    }

    #[test]
    fn extraits() {
        let n = 16_000 * 10;
        assert!(bounds(1.0, 1.2, n).is_none());
        assert_eq!(bounds(1.0, 2.0, n).unwrap().len(), (1.3 * 16_000.0) as usize);
        assert!(bounds(20.0, 22.0, n).is_none());
        assert_eq!(bounds(0.0, 1.0, n).unwrap().len(), (1.15 * 16_000.0) as usize);
        assert!(bounds(f64::NAN, 2.0, n).is_none());
        assert!(bounds(0.0, f64::INFINITY, n).is_none());
        assert_eq!(bounds(9.0, 12.0, n).map(|r| r.end), Some(n));
    }

    #[test]
    fn textes_exploitables() {
        assert!(usable("Ce deuxième sujet concerne la flotte.", 3.0));
        assert!(!usable("1.1.1.1.1.1.1.1.1", 3.0));
        assert!(!usable("...", 1.0));
        assert!(!usable("oui oui oui oui oui oui oui oui oui oui oui oui oui", 30.0));
        assert!(!usable(&"bonjour à tous ".repeat(10), 1.0));
        assert!(usable("Le planning de la semaine prochaine est validé par l'équipe.", 0.0));
    }

    #[test]
    fn tours_de_parole() {
        let raw = vec![
            RawSpeakerTurn { speaker: 3, start: 5.0, end: 6.0 },
            RawSpeakerTurn { speaker: 1, start: 0.0, end: 2.0 },
            RawSpeakerTurn { speaker: 1, start: 2.2, end: 4.0 },
            RawSpeakerTurn { speaker: 1, start: 7.0, end: 7.0 },
            RawSpeakerTurn { speaker: 1, start: 6.5, end: 8.123 },
        ];
        let t = turns(&raw, 0.3);
        assert_eq!(t.len(), 3);
        assert_eq!((t[0].speaker.as_str(), t[0].t0, t[0].t1), ("S1", 0.0, 4.0));
        assert_eq!(t[1].speaker, "S2");
        assert_eq!((t[2].speaker.as_str(), t[2].t1), ("S1", 8.12));
    }

    #[test]
    fn non_finite_speaker_turns_are_dropped() {
        let raw = vec![
            RawSpeakerTurn { speaker: 2, start: f64::NAN, end: 3.0 },
            RawSpeakerTurn { speaker: 1, start: 1.0, end: 2.0 },
            RawSpeakerTurn { speaker: 2, start: 0.5, end: f64::NAN },
            RawSpeakerTurn { speaker: 3, start: f64::NEG_INFINITY, end: 4.0 },
            RawSpeakerTurn { speaker: 3, start: 4.0, end: f64::INFINITY },
            RawSpeakerTurn { speaker: 2, start: 2.5, end: 3.5 },
        ];
        let t = turns(&raw, 0.3);
        assert_eq!(t, vec![Turn { t0: 1.0, t1: 2.0, speaker: "S1".into() }, Turn { t0: 2.5, t1: 3.5, speaker: "S2".into() },]);
        assert!(serde_json::to_string(&t).is_ok());
    }

    /// Samples in memory; counts how often it was read.
    struct InMemory {
        samples: Vec<f32>,
        reads: std::rc::Rc<std::cell::Cell<usize>>,
        fail: bool,
    }

    impl ClipSource for InMemory {
        fn length(&self) -> usize {
            self.samples.len()
        }
        fn read(&mut self, range: Range<usize>) -> anyhow::Result<Vec<f32>> {
            self.reads.set(self.reads.get() + 1);
            if self.fail {
                anyhow::bail!("disk error");
            }
            Ok(self.samples[range].to_vec())
        }
    }

    #[test]
    fn execution_avec_moteur_simule() {
        let dir = tempfile::tempdir().unwrap();
        let items = vec![
            RetranscribeItem { id: 1, file: "them.wav".into(), t0: 0.0, t1: 2.0 },
            RetranscribeItem { id: 2, file: "them.wav".into(), t0: 0.0, t1: 0.1 },
            RetranscribeItem { id: 3, file: "me.wav".into(), t0: 0.0, t1: 2.0 },
            RetranscribeItem { id: 4, file: "them.wav".into(), t0: 1.0, t1: 2.5 },
            RetranscribeItem { id: 5, file: "me.wav".into(), t0: 1.0, t1: 2.5 },
            RetranscribeItem { id: 6, file: "broken.wav".into(), t0: 0.0, t1: 1.0 },
        ];
        let opened = std::cell::RefCell::new(vec![]);
        let reads = std::rc::Rc::new(std::cell::Cell::new(0));
        let lengths = std::cell::RefCell::new(vec![]);
        let out = run(
            &items,
            dir.path(),
            |s| {
                lengths.borrow_mut().push(s.len());
                Ok("atlass est prêt".into())
            },
            |t| t.replace("atlass", "Atlas"),
            |p| {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                opened.borrow_mut().push(name.clone());
                match name.as_str() {
                    "me.wav" => anyhow::bail!("absent"),
                    "broken.wav" => Ok(InMemory { samples: vec![0.0; 48_000], reads: reads.clone(), fail: true }),
                    _ => Ok(InMemory { samples: vec![0.0; 48_000], reads: reads.clone(), fail: false }),
                }
            },
        );
        assert_eq!(
            out,
            vec![RetranscribedItem { id: 1, text: "Atlas est prêt".into() }, RetranscribedItem { id: 4, text: "Atlas est prêt".into() },]
        );
        // Each recording is opened once, even when it failed to open.
        assert_eq!(*opened.borrow(), vec!["them.wav", "me.wav", "broken.wav"]);
        // Only the sentences' excerpts are read: (2.0 + 0.15) s, then (2.5 + 0.15 - 0.85) s.
        assert_eq!(reads.get(), 3);
        assert_eq!(*lengths.borrow(), vec![34_400, 28_800]);
    }
}
