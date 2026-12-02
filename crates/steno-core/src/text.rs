//! Outils texte : normalisation (casse, accents, ponctuation), distances, syllabes.

use unicode_normalization::UnicodeNormalization;

/// `x` without its decimals; 0 for a negative number or NaN, and at most `u64::MAX`.
pub(crate) fn whole(x: f64) -> u64 {
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a float-to-integer cast saturates, as documented above")]
    let n = x as u64;
    n
}

/// Minuscules, sans accents, ponctuation remplacée par des espaces, espaces fusionnés.
pub(crate) fn normalize(s: &str) -> String {
    normalize_keep(s, "")
}

/// Clé de comparaison d'un titre de réunion récurrente : partie avant un éventuel ` | `
/// (suffixe de l'app de visio), normalisée, sans les mots qui contiennent des chiffres
/// (dates, numéros). « Daily équipe 12/11 | Microsoft Teams » → « daily equipe ».
pub(crate) fn title_key(title: &str) -> String {
    let head = title.split('|').next().unwrap_or("");
    normalize(head).split_whitespace().filter(|w| !w.chars().any(|c| c.is_ascii_digit())).collect::<Vec<_>>().join(" ")
}

/// Readable name of a recurring meeting: the title before an optional ` | `, without the words
/// that contain digits, trimmed of dangling separators. « Daily équipe 12/11 | Microsoft Teams »
/// → « Daily équipe ».
pub(crate) fn series_name(title: &str) -> String {
    let is_sep = |w: &str| w.chars().all(|c| matches!(c, '-' | '–' | '—' | ':' | '·' | ',' | '/' | '(' | ')'));
    let head = title.split('|').next().unwrap_or("");
    let mut words: Vec<&str> = vec![];
    for w in head.split_whitespace().filter(|w| !w.chars().any(|c| c.is_ascii_digit())) {
        // A separator left alone by a removed date: kept once, never first.
        if is_sep(w) && words.last().is_none_or(|l| is_sep(l)) {
            continue;
        }
        words.push(w);
    }
    while words.last().is_some_and(|l| is_sep(l)) {
        words.pop();
    }
    words.join(" ").trim_end_matches([':', ',', '-', '–', '—']).trim().to_string()
}

/// Comme `normalize`, en gardant certains caractères de ponctuation (ex. `":"`).
pub(crate) fn normalize_keep(s: &str, keep: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_space = true;
    for c in s.nfd() {
        if unicode_normalization::char::is_combining_mark(c) {
            continue;
        }
        let c = match c {
            'œ' | 'Œ' => {
                out.push_str("oe");
                last_space = false;
                continue;
            }
            'æ' | 'Æ' => {
                out.push_str("ae");
                last_space = false;
                continue;
            }
            '’' | '\'' => ' ',
            _ => c,
        };
        if c.is_alphanumeric() || keep.contains(c) {
            for l in c.to_lowercase() {
                out.push(l);
            }
            last_space = false;
        } else if c == '-' || c == '_' {
            // garder les identifiants comme ms-booking ou APP-1234
            out.push(c);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    let t = out.trim().to_string();
    // Retirer les tirets isolés.
    t.split(' ').map(|w| w.trim_matches(|c| c == '-' || c == '_')).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Distance d'édition (Levenshtein) sur les caractères.
pub(crate) fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Similarité de Sørensen–Dice sur les bigrammes de caractères (0..1), après normalisation.
pub(crate) fn similarity(a: &str, b: &str) -> f64 {
    let a = normalize(a).replace(' ', "");
    let b = normalize(b).replace(' ', "");
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    if a == b {
        return 1.0;
    }
    let bg = |s: &str| -> Vec<(char, char)> {
        let c: Vec<char> = s.chars().collect();
        c.windows(2).map(|w| (w[0], w[1])).collect()
    };
    let x = bg(&a);
    let mut y = bg(&b);
    if x.is_empty() || y.is_empty() {
        return 0.0;
    }
    let total = x.len() + y.len();
    let mut inter = 0usize;
    for p in &x {
        if let Some(pos) = y.iter().position(|q| q == p) {
            y.swap_remove(pos);
            inter += 1;
        }
    }
    2.0 * inter as f64 / total as f64
}

/// Length of the character n-grams used by `containment`. Bigrams are too common in French:
/// "On en reparle en fin de semaine." finds 83 % of its bigrams in two unrelated sentences
/// heard around it, against 23 % of its 4-grams.
pub(crate) const CONTAINMENT_NGRAM: usize = 4;

/// Character n-grams of the normalized text, spaces removed (same basis as `similarity`).
pub(crate) fn char_ngrams(s: &str, n: usize) -> Vec<String> {
    let c: Vec<char> = normalize(s).replace(' ', "").chars().collect();
    c.windows(n).map(|w| w.iter().collect()).collect()
}

/// Share (0..1) of `needle`'s character 4-grams found in `haystack`, each haystack 4-gram used
/// once. Unlike `similarity`, it does not penalize a haystack longer than the needle: a
/// sentence cut at other points (the call's channel and the microphone do not split speech at
/// the same moments) is still found whole in the concatenation of the overlapping sentences.
pub(crate) fn containment(needle: &str, haystack: &str) -> f64 {
    let x = char_ngrams(needle, CONTAINMENT_NGRAM);
    if x.is_empty() {
        return 0.0;
    }
    let mut available: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for p in char_ngrams(haystack, CONTAINMENT_NGRAM) {
        *available.entry(p).or_default() += 1;
    }
    let found = x
        .iter()
        .filter(|p| match available.get_mut(p.as_str()) {
            Some(n) if *n > 0 => {
                *n -= 1;
                true
            }
            _ => false,
        })
        .count();
    found as f64 / x.len() as f64
}

/// Estimation du nombre de syllabes d'un mot français (groupes de voyelles, e muet final).
pub(crate) fn syllables_fr(word: &str) -> usize {
    let w = normalize(word);
    let mut total = 0;
    for part in w.split(' ') {
        let chars: Vec<char> = part.chars().collect();
        let is_v = |c: char| "aeiouy".contains(c);
        let mut n = 0;
        let mut prev = false;
        for &c in &chars {
            let v = is_v(c);
            if v && !prev {
                n += 1;
            }
            prev = v;
        }
        // e muet final (« steno » = 1 syllabe), sauf mot d'une seule syllabe
        if n > 1 {
            let s: String = chars.iter().collect();
            if s.ends_with('e') || s.ends_with("es") || s.ends_with("ent") {
                let before_e = if s.ends_with("ent") {
                    chars.len().saturating_sub(4)
                } else if s.ends_with("es") {
                    chars.len().saturating_sub(3)
                } else {
                    chars.len().saturating_sub(2)
                };
                if chars.get(before_e).map(|c| !is_v(*c)).unwrap_or(false) {
                    n -= 1;
                }
            }
        }
        total += n.max(if part.is_empty() { 0 } else { 1 });
    }
    total
}

/// Tronque proprement à `max` caractères en ajoutant « … ».
pub(crate) fn truncate(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out = out.trim_end().to_string();
    out.push('…');
    out
}

/// Transforme un titre en identifiant (`daily-orion`).
pub(crate) fn slugify(s: &str) -> String {
    let n = normalize(s);
    let mut out = String::new();
    for c in n.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    out.chars().take(40).collect::<String>().trim_matches('-').to_string()
}

/// Délai lisible : « 45 s », « 1 min », « 1 min 30 ».
pub(crate) fn human_delay(secs: u32) -> String {
    match (secs / 60, secs % 60) {
        (0, s) => format!("{s} s"),
        (m, 0) => format!("{m} min"),
        (m, s) => format!("{m} min {s:02}"),
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn containment_finds_a_sentence_split_across_others() {
        let whole = "on livre jeudi si les tests passent, sinon lundi";
        let split = "bon, on livre jeudi. Si les tests passent. Sinon lundi, on verra";
        assert_eq!(containment(whole, whole), 1.0);
        assert!(containment(whole, split) > 0.95);
        // Pairwise similarity is penalized by the extra words around the sentence.
        assert!(similarity(whole, split) < 0.9);
        assert!(containment("je pense qu'il faut décaler la démo", split) < 0.5);
        assert_eq!(containment("", split), 0.0);
        assert_eq!(containment(whole, ""), 0.0);
    }

    #[test]
    fn series_name_leaves_out_dates_and_the_call_app() {
        assert_eq!(series_name("Daily équipe 12/11 | Microsoft Teams"), "Daily équipe");
        assert_eq!(series_name("Point — 12/11 — client Brindille"), "Point — client Brindille");
        assert_eq!(series_name("Comité 2026-11-24 —"), "Comité");
        assert_eq!(series_name("Revue sprint 48:"), "Revue sprint");
        assert_eq!(series_name("27/11"), "");
    }

    #[test]
    fn cle_de_titre() {
        assert_eq!(title_key("Daily équipe 12/11 | Microsoft Teams"), "daily equipe");
        assert_eq!(title_key("DAILY  Équipe"), "daily equipe");
        assert_eq!(title_key("2026-11-27"), "");
    }

    use super::*;

    #[test]
    fn normalisation() {
        assert_eq!(normalize("Sténo, cherche l’erreur sur MS-Booking !"), "steno cherche l erreur sur ms-booking");
        assert_eq!(normalize("Vérifie ça — tout de suite."), "verifie ca tout de suite");
        assert_eq!(normalize("  -  "), "");
        assert_eq!(normalize_keep("1:1 Alex", ":"), "1:1 alex");
    }

    #[test]
    fn distances() {
        assert_eq!(levenshtein("scribe", "script"), 2);
        assert_eq!(levenshtein("scripe", "script"), 1);
        assert!(similarity("on regarde le ticket APP-1234", "On regarde le ticket APP 1234.") > 0.9);
        assert!(similarity("bonjour à tous", "le verrou de créneau") < 0.3);
    }

    #[test]
    fn syllabes() {
        assert_eq!(syllables_fr("Scribe"), 1);
        assert_eq!(syllables_fr("Greffier"), 2);
        assert_eq!(syllables_fr("Jarvis"), 2);
        assert_eq!(syllables_fr("ok"), 1);
        assert_eq!(syllables_fr("assistant"), 3);
    }

    #[test]
    fn slug() {
        assert_eq!(slugify("Daily ORION"), "daily-orion");
        assert_eq!(slugify("Point RH : 1:1 / Équipe"), "point-rh-1-1-equipe");
    }
}
