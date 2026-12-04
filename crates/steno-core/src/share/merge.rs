//! Merging a `.steno` meeting file into one of the recipient's meetings (issue #539): the rules that
//! tell what of the file the meeting already has, where the file's sentences go on the meeting's
//! clock, the labels its speakers take, and the meetings that took place at the same time. Pure
//! functions: `crate::db` writes the merge, `crate::core::share` drives it.
//!
//! - A sentence of the file is already in the meeting when the echo filter's rules find it
//!   (`crate::echo::heard_in`) among the meeting's sentences said within [`WINDOW_S`] of it, by the
//!   wall clock (each side's `ts`): more than 80 % similar to one of them, or, for a sentence of at
//!   least 20 characters, at least 60 % of its character 4-grams found in all of them together.
//! - A decision or an action of the file is already in the meeting when one of the meeting's has the
//!   same text once normalized (case, accents, punctuation), or, for a text of at least 20
//!   characters, when at least 60 % of its character 4-grams are found in one of them.
//! - A link is already there when the meeting has the same URL.
//!
//! Only the first [`COMPARED_CHARS`] characters of a text are compared.

use crate::echo::{CONTAINMENT_MIN_CHARS, CONTAINMENT_THRESHOLD};
use crate::share::SharedMeeting;
use crate::text::{CONTAINMENT_NGRAM, char_ngrams, normalize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Sentences of the two sides are compared when their spans, by the wall clock, are within this many
/// seconds of each other: the two computers' clocks differ, and their transcriptions do not cut speech
/// at the same moments.
pub(crate) const WINDOW_S: f64 = 10.0;
/// Characters of a sentence, a decision or an action that are compared (the start of a longer one).
pub(crate) const COMPARED_CHARS: usize = 500;
/// Meetings proposed as the target of a merge, the longest overlap first.
pub(crate) const MAX_CANDIDATES: usize = 5;

/// The start of `text` that is compared.
fn compared(text: &str) -> &str {
    match text.char_indices().nth(COMPARED_CHARS) {
        Some((end, _)) => &text[..end],
        None => text,
    }
}

/// Long enough for the containment rule (as the echo filter counts it: normalized, without spaces).
fn long_enough(text: &str) -> bool {
    normalize(text).replace(' ', "").chars().count() >= CONTAINMENT_MIN_CHARS
}

/// How many times each character 4-gram of `text` occurs.
fn gram_counts(text: &str) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for g in char_ngrams(text, CONTAINMENT_NGRAM) {
        *counts.entry(g).or_insert(0) += 1;
    }
    counts
}

/// A meeting's decisions or actions, to tell which of a file's it already has.
#[derive(Debug, Default)]
pub(crate) struct Items {
    /// Normalized texts.
    keys: HashSet<String>,
    /// The 4-grams of each one, and how many they are.
    grams: Vec<(HashMap<String, usize>, usize)>,
}

impl Items {
    pub(crate) fn new<'a>(texts: impl IntoIterator<Item = &'a str>) -> Self {
        let mut items = Self::default();
        for t in texts {
            items.add(t);
        }
        items
    }

    pub(crate) fn add(&mut self, text: &str) {
        let text = compared(text);
        self.keys.insert(normalize(text));
        let grams = gram_counts(text);
        let total = grams.values().sum();
        self.grams.push((grams, total));
    }

    /// The same text once normalized as one of them, or, for a text of at least 20 characters, at
    /// least 60 % of its character 4-grams found in one of them (each of its 4-grams used once).
    pub(crate) fn has(&self, text: &str) -> bool {
        let text = compared(text);
        if self.keys.contains(&normalize(text)) {
            return true;
        }
        if !long_enough(text) {
            return false;
        }
        let needle = gram_counts(text);
        let total: usize = needle.values().sum();
        if total == 0 {
            return false;
        }
        let needed = CONTAINMENT_THRESHOLD * total as f64;
        self.grams.iter().any(|(grams, size)| {
            // Too few 4-grams to hold enough of this text's.
            if (*size as f64) < needed {
                return false;
            }
            let found: usize = needle.iter().map(|(g, n)| (*n).min(grams.get(g).copied().unwrap_or(0))).sum();
            found as f64 >= needed
        })
    }
}

/// A sentence of the meeting, by the wall clock (seconds since 1970).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Heard {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// The meeting's sentences by the wall clock, to tell which of a file's it already has.
#[derive(Debug)]
pub(crate) struct Sentences {
    /// By start.
    heard: Vec<Heard>,
    /// The longest span among them: how far back a sentence that still reaches a time may start.
    longest: f64,
}

impl Sentences {
    pub(crate) fn new(mut heard: Vec<Heard>) -> Self {
        heard.sort_by(|a, b| a.start.total_cmp(&b.start));
        let longest = heard.iter().map(|h| h.end - h.start).fold(0.0, f64::max);
        Self { heard, longest }
    }

    /// The sentence `text`, said from `start` to `end` by the wall clock, is one of the meeting's
    /// sentences said within [`WINDOW_S`] of it (the echo filter's rules).
    pub(crate) fn has(&self, start: f64, end: f64, text: &str) -> bool {
        let first = self.heard.partition_point(|h| h.start < start - WINDOW_S - self.longest);
        let last = self.heard.partition_point(|h| h.start <= end + WINDOW_S);
        let near: Vec<&str> = self
            .heard
            .get(first..last)
            .unwrap_or_default()
            .iter()
            .filter(|h| h.end + WINDOW_S >= start)
            .map(|h| compared(&h.text))
            .collect();
        crate::echo::heard_in(compared(text), &near)
    }
}

/// Places a time of the file (by the wall clock) on the meeting's recording clock (`t0`, seconds from
/// the start of its recording, which a pause does not count): from the meeting's nearest sentence said
/// before it that has both times (from its first one when none was said before), or from the start of
/// the meeting when none has. Sentences are listed in the order of that clock.
#[derive(Debug)]
pub(crate) struct Clock {
    /// (wall clock, wall clock minus `t0`) of the meeting's sentences, by wall clock.
    anchors: Vec<(f64, f64)>,
    start: Option<f64>,
}

impl Clock {
    pub(crate) fn new(mut anchors: Vec<(f64, f64)>, start: Option<f64>) -> Self {
        anchors.sort_by(|a, b| a.0.total_cmp(&b.0));
        Self { anchors, start }
    }

    pub(crate) fn offset(&self, wall: f64) -> Option<f64> {
        let anchor = match self.anchors.partition_point(|a| a.0 <= wall) {
            0 => self.anchors.first(),
            i => self.anchors.get(i - 1),
        };
        anchor.map(|(_, origin)| wall - origin).or_else(|| self.start.map(|s| wall - s))
    }
}

/// A speaker label Sténo gives itself (`Moi`, `Salle`, `Eux`, `Eux-<n>`). Taken from a file as it is,
/// it would mix the sender's speakers with the recipient's own (and `Moi` would be the recipient).
pub(crate) fn is_label(speaker: &str) -> bool {
    matches!(speaker, "Moi" | "Salle" | "Eux") || label_number(speaker).is_some()
}

/// `n` of `Eux-<n>`.
fn label_number(speaker: &str) -> Option<u64> {
    speaker.strip_prefix("Eux-").filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).and_then(|n| n.parse().ok())
}

/// The labels a file's sentences take in the meeting: a name stays as it is; each label of the file
/// ([`is_label`]) becomes a new `Eux-<n>` of the meeting (a number none of its speakers has), the same
/// one for all its sentences and for those of a newer file of the same meeting.
#[derive(Debug)]
pub(crate) struct Labels {
    taken: BTreeMap<String, String>,
    next: u64,
}

impl Labels {
    /// `taken`: those given by an earlier merge of the same meeting; `used`: the meeting's speakers.
    pub(crate) fn new<'a>(taken: BTreeMap<String, String>, used: impl IntoIterator<Item = &'a str>) -> Self {
        let used = used.into_iter().filter_map(label_number).max();
        let given = taken.values().filter_map(|l| label_number(l)).max();
        Self { next: used.max(given).unwrap_or(0).saturating_add(1), taken }
    }

    pub(crate) fn of(&mut self, speaker: &str) -> String {
        if !is_label(speaker) {
            return speaker.to_string();
        }
        if let Some(label) = self.taken.get(speaker) {
            return label.clone();
        }
        let label = format!("Eux-{}", self.next);
        self.next = self.next.saturating_add(1);
        self.taken.insert(speaker.to_string(), label.clone());
        label
    }

    pub(crate) fn taken(&self) -> &BTreeMap<String, String> {
        &self.taken
    }
}

/// An RFC 3339 time (checked when the file or the row was written) as seconds since 1970, by the
/// wall clock.
pub(crate) fn wall(t: &str) -> Option<f64> {
    steno_protocol::parse_rfc3339(t).map(|t| t.timestamp().as_millisecond() as f64 / 1000.0)
}

/// When the file's meeting took place, by the wall clock: from its start to its end, or, without an
/// end, to the end of its last sentence (its start when it has none).
pub(crate) fn file_span(m: &SharedMeeting) -> Option<(f64, f64)> {
    let start = wall(&m.started_at)?;
    let end = match m.ended_at.as_deref().and_then(wall) {
        Some(end) => end,
        None => m
            .segments
            .iter()
            .filter_map(|s| {
                let len = match (s.t0, s.t1) {
                    (Some(a), Some(b)) if b >= a => b - a,
                    _ => 0.0,
                };
                wall(&s.ts).map(|w| w + len)
            })
            .fold(start, f64::max),
    };
    Some((start, end.max(start)))
}

/// Whole seconds during which two spans (by the wall clock) overlap; 0 when they do not.
pub(crate) fn overlap(a: (f64, f64), b: (f64, f64)) -> u64 {
    crate::text::whole(a.1.min(b.1) - a.0.max(b.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_is_already_there_when_equal_once_normalized_or_mostly_contained_in_one() {
        let items = Items::new(["Envoyer le devis à Nova avant vendredi", "Livrer jeudi"]);
        // Same text once normalized.
        assert!(items.has("envoyer le devis a Nova, avant vendredi !"));
        assert!(items.has("LIVRER JEUDI."));
        // Most of its 4-grams in one of them.
        assert!(items.has("Envoyer le devis à Nova vendredi"));
        // Short and not equal: never by containment.
        assert!(!items.has("Livrer"));
        // Unrelated, and spread over two items: not there.
        assert!(!items.has("Relire la note de migration du catalogue"));
        assert!(!items.has("Livrer jeudi le devis à Nova"));
    }

    #[test]
    fn a_sentence_is_already_there_when_said_near_it_by_the_wall_clock() {
        let s = Sentences::new(vec![
            Heard { start: 100.0, end: 104.0, text: "La migration du catalogue est terminée depuis lundi.".into() },
            Heard { start: 106.0, end: 108.0, text: "Il reste les tests de charge.".into() },
        ]);
        // The same sentence, cut and written differently, a second later on the other computer.
        assert!(s.has(101.0, 105.0, "la migration du catalogue est terminée depuis lundi"));
        // Spanning two of the meeting's sentences.
        assert!(s.has(103.0, 107.0, "terminée depuis lundi, il reste les tests de charge"));
        // Far away in time: not compared.
        assert!(!s.has(200.0, 204.0, "La migration du catalogue est terminée depuis lundi."));
        // Said at the same time, but something else.
        assert!(!s.has(101.0, 105.0, "On garde la sortie au 15 décembre, sans exception."));
    }

    #[test]
    fn the_clock_follows_the_nearest_earlier_sentence_of_the_meeting() {
        // Recorded from 1000 (t0 = 0); a pause of 60 s before 1200, after which t0 = wall - 1060.
        let clock = Clock::new(vec![(1010.0, 1000.0), (1100.0, 1000.0), (1200.0, 1060.0)], Some(990.0));
        assert_eq!(clock.offset(1050.0), Some(50.0));
        assert_eq!(clock.offset(1250.0), Some(190.0));
        // Before the meeting's first sentence: from it.
        assert_eq!(clock.offset(995.0), Some(-5.0));
        // A meeting without timed sentences: from its start.
        assert_eq!(Clock::new(vec![], Some(990.0)).offset(1000.0), Some(10.0));
        assert_eq!(Clock::new(vec![], None).offset(1000.0), None);
    }

    #[test]
    fn labels_of_the_file_never_mix_with_the_meeting_s() {
        let mut labels = Labels::new(BTreeMap::new(), ["Moi", "Eux-1", "Eux-3", "Inès"]);
        assert_eq!(labels.of("Camille Durand"), "Camille Durand");
        assert_eq!(labels.of("Eux-1"), "Eux-4");
        assert_eq!(labels.of("Moi"), "Eux-5");
        assert_eq!(labels.of("Eux-1"), "Eux-4", "the same label for all its sentences");
        assert_eq!(labels.of("Eux"), "Eux-6");
        // A newer file of the same meeting: the same labels again.
        let mut again = Labels::new(labels.taken().clone(), ["Moi", "Eux-1", "Eux-3", "Eux-4", "Eux-5", "Eux-6"]);
        assert_eq!(again.of("Eux-1"), "Eux-4");
        assert_eq!(again.of("Eux-2"), "Eux-7");
        assert!(!is_label("Eux-") && !is_label("Eux-2b") && is_label("Salle"));
    }

    #[test]
    fn overlap_in_whole_seconds() {
        assert_eq!(overlap((0.0, 100.0), (40.0, 200.0)), 60);
        assert_eq!(overlap((0.0, 100.0), (100.0, 200.0)), 0);
        assert_eq!(overlap((0.0, 100.0), (150.0, 200.0)), 0);
    }
}
