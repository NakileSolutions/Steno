//! Anti-echo: without echo cancellation (or when it fails to start), the microphone also
//! records the call played on the speakers. A `me` segment is an echo when, within a ±2 s
//! window (PLAN §5.1):
//! - it is more than 80 % similar to one `them` segment, or
//! - at least 60 % of its character 4-grams are found in the text of all the overlapping
//!   `them` segments together. The two channels do not cut sentences at the same moments, so
//!   an echoed `me` segment often spans two or three `them` segments and resembles none of
//!   them on its own. Segments shorter than 20 characters only use the first rule: a short
//!   interjection ("oui, d'accord") is found by chance in a long stretch of speech.

use std::collections::VecDeque;

pub(crate) const SIMILARITY_THRESHOLD: f64 = 0.8;
pub(crate) const CONTAINMENT_THRESHOLD: f64 = 0.6;
pub(crate) const CONTAINMENT_MIN_CHARS: usize = 20;
pub(crate) const WINDOW_S: f64 = 2.0;

#[derive(Debug, Clone)]
struct Recent {
    id: i64,
    t0: f64,
    t1: f64,
    text: String,
}

/// Mémoire courte des derniers segments de chaque canal.
#[derive(Debug, Default)]
pub(crate) struct EchoFilter {
    them: VecDeque<Recent>,
    me: VecDeque<Recent>,
}

fn overlaps(a0: f64, a1: f64, b0: f64, b1: f64) -> bool {
    a0 <= b1 + WINDOW_S && b0 <= a1 + WINDOW_S
}

/// Is the `me` segment (`t0`..`t1`, `text`) an echo of the `them` segments heard around it?
fn is_echo_of(them: &VecDeque<Recent>, t0: f64, t1: f64, text: &str) -> bool {
    let near: Vec<&str> = them.iter().filter(|r| overlaps(t0, t1, r.t0, r.t1)).map(|r| r.text.as_str()).collect();
    heard_in(text, &near)
}

/// Is `text` found in `near`, the sentences said around it: more than 80 % similar to one of them,
/// or, for a text of at least 20 characters, at least 60 % of its character 4-grams found in all of
/// them together (the rules of the module's documentation). Also the rule that tells a sentence of
/// a merged `.steno` file already in the meeting (`crate::share::merge`).
pub(crate) fn heard_in(text: &str, near: &[&str]) -> bool {
    if near.iter().any(|r| crate::text::similarity(r, text) > SIMILARITY_THRESHOLD) {
        return true;
    }
    if near.is_empty() || crate::text::normalize(text).replace(' ', "").chars().count() < CONTAINMENT_MIN_CHARS {
        return false;
    }
    crate::text::containment(text, &near.join(" ")) >= CONTAINMENT_THRESHOLD
}

impl EchoFilter {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn prune(q: &mut VecDeque<Recent>, now_t: f64) {
        while q.front().map(|r| r.t1 + 30.0 < now_t).unwrap_or(false) {
            q.pop_front();
        }
        while q.len() > 50 {
            q.pop_front();
        }
    }

    /// Un segment `me` arrive : renvoie vrai s'il s'agit d'un écho d'un segment `them` récent.
    pub(crate) fn check_me(&mut self, id: i64, t0: f64, t1: f64, text: &str) -> bool {
        Self::prune(&mut self.them, t1);
        let echo = is_echo_of(&self.them, t0, t1, text);
        if !echo {
            self.me.push_back(Recent { id, t0, t1, text: text.to_string() });
            Self::prune(&mut self.me, t1);
        }
        echo
    }

    /// A `them` segment arrives: returns the `me` segments already received that were its echo
    /// (the microphone may be transcribed before the call's channel), counting the `them`
    /// segments that arrived before it, since an echo can span several of them.
    pub(crate) fn add_them(&mut self, t0: f64, t1: f64, text: &str) -> Vec<i64> {
        Self::prune(&mut self.them, t1);
        self.them.push_back(Recent { id: 0, t0, t1, text: text.to_string() });
        let them = &self.them;
        let mut echoes = vec![];
        self.me.retain(|r| {
            let e = overlaps(t0, t1, r.t0, r.t1) && is_echo_of(them, r.t0, r.t1, &r.text);
            if e {
                echoes.push(r.id);
            }
            !e
        });
        echoes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_apres_them() {
        let mut f = EchoFilter::new();
        assert!(f.add_them(10.0, 13.0, "Sténo, cherche les erreurs sur ms-booking").is_empty());
        assert!(f.check_me(1, 10.4, 13.5, "Sténo cherche les erreurs sur MS booking"));
        assert!(!f.check_me(2, 10.4, 13.5, "Je pense qu'on devrait livrer jeudi"));
    }

    #[test]
    fn echo_avant_them() {
        let mut f = EchoFilter::new();
        assert!(!f.check_me(7, 20.0, 22.0, "on regarde le ticket APP-1234"));
        assert_eq!(f.add_them(19.8, 22.1, "On regarde le ticket APP-1234."), vec![7]);
    }

    // The call's channel and the microphone cut the same speech at different moments: the
    // echoed `me` segment spans the end of one `them` segment and the start of the next.
    const THEM_A: &str = "Bonjour à tous, on fait le point sur la migration. La base est copiée depuis hier soir";
    const THEM_B: &str = "et les tests de charge passent. Il reste à basculer le DNS jeudi matin, avant la démo client.";
    const ECHO: &str = "la base est copiée depuis hier soir et les tests de charge passent il reste à basculer le DNS";

    #[test]
    fn echo_spanning_two_them_segments() {
        let mut f = EchoFilter::new();
        f.add_them(0.0, 9.0, THEM_A);
        f.add_them(9.0, 18.0, THEM_B);
        // Resembles neither segment on its own…
        assert!(crate::text::similarity(ECHO, THEM_A) <= SIMILARITY_THRESHOLD);
        assert!(crate::text::similarity(ECHO, THEM_B) <= SIMILARITY_THRESHOLD);
        // …but is found whole in both together.
        assert!(f.check_me(1, 5.0, 15.0, ECHO));
    }

    #[test]
    fn echo_spanning_them_segments_that_arrive_later() {
        let mut f = EchoFilter::new();
        assert!(!f.check_me(1, 5.0, 15.0, ECHO));
        // Half of it is heard: not enough yet.
        assert!(f.add_them(0.0, 9.0, THEM_A).is_empty());
        assert_eq!(f.add_them(9.0, 18.0, THEM_B), vec![1]);
    }

    #[test]
    fn own_speech_during_the_call_is_kept() {
        let mut f = EchoFilter::new();
        f.add_them(0.0, 9.0, THEM_A);
        f.add_them(9.0, 18.0, THEM_B);
        assert!(!f.check_me(1, 6.0, 14.0, "attends, pour jeudi je préfère qu'on garde l'ancienne version en secours"));
        // A short interjection is not compared with the whole stretch of speech.
        assert!(!f.check_me(2, 8.0, 9.0, "oui, d'accord"));
    }

    #[test]
    fn own_sentence_between_unrelated_call_sentences_is_kept() {
        // Common French letter pairs: 83 % of this sentence's bigrams are in the two sentences
        // around it, but few of its 4-grams.
        let mut f = EchoFilter::new();
        f.add_them(0.0, 4.0, "Le monitor de latence sur ms-booking a sonné deux fois cette semaine.");
        f.add_them(8.0, 12.0, "Je vais pairer avec Paul sur la reprise des données clients.");
        assert!(!f.check_me(1, 5.0, 7.0, "On en reparle en fin de semaine."));
        // Restating a decision just heard is the user's own speech too.
        f.add_them(20.0, 28.0, "Donc on décide de garder le verrou de créneau côté ms-booking jusqu'à la v2, on ne le déplace pas.");
        assert!(!f.check_me(2, 28.5, 32.0, "D'accord, décision actée : on garde le verrou dans ms-booking jusqu'à la v2."));
    }

    #[test]
    fn hors_fenetre() {
        let mut f = EchoFilter::new();
        f.add_them(10.0, 12.0, "on regarde le ticket");
        assert!(!f.check_me(1, 20.0, 22.0, "on regarde le ticket"));
    }
}
