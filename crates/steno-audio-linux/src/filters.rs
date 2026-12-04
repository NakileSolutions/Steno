//! Filtres de texte : fausses phrases (`HallucinationFilter.swift`) et correction par le
//! vocabulaire (`VocabularyCorrector.swift`). Ports fidèles, mêmes seuils.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

// MARK: - Fausses phrases

/// Sur un bruit (souffle, clic, voix lointaine), le modèle « invente » parfois une courte phrase,
/// souvent en anglais (« Thank you. »). Une phrase est écartée si :
///   1. l'énoncé est presque silencieux ;
///   2. ou c'est une interjection anglaise isolée, brève ou transcrite avec une confiance faible ;
///   3. ou c'est une phrase très courte transcrite avec une confiance très faible.
pub(crate) mod hallucination {
    pub(crate) const SILENCE_DB: f64 = -55.0;
    pub(crate) const FILLER_CONFIDENCE: f32 = 0.8;
    pub(crate) const SHORT_CONFIDENCE: f32 = 0.35;

    pub(crate) const FILLERS: &[&str] = &[
        "thank you",
        "thanks",
        "thank god",
        "thank you very much",
        "thanks for watching",
        "okay",
        "ok",
        "oh",
        "ah",
        "uh",
        "um",
        "hmm",
        "mm",
        "mhm",
        "mm hmm",
        "uh huh",
        "yeah",
        "yes",
        "no",
        "so",
        "right",
        "bye",
        "bye bye",
        "you",
        "shall we",
        "well",
        "all right",
        "alright",
        "sorry",
        "hello",
        "hi",
        "wow",
        "yep",
        "nope",
        "huh",
    ];

    /// Raison de l'écart, ou `None` si la phrase est conservée.
    pub(crate) fn rejection(text: &str, confidence: Option<f32>, duration: f64, rms_db: f64) -> Option<String> {
        let norm = normalized(text);
        if norm.is_empty() {
            return Some("texte vide".into());
        }
        if rms_db < SILENCE_DB {
            return Some(format!("énoncé presque silencieux ({rms_db:.0} dBFS)"));
        }
        let words = norm.split(' ').count();
        if FILLERS.contains(&norm.as_str()) && (duration < 1.5 || confidence.unwrap_or(1.0) < FILLER_CONFIDENCE) {
            return Some("interjection isolée typique d'une hallucination".into());
        }
        if words <= 3
            && let Some(c) = confidence
            && c < SHORT_CONFIDENCE
        {
            return Some(format!("phrase courte peu fiable (confiance {c:.2})"));
        }
        None
    }

    /// Minuscules, sans ponctuation ni espaces superflus.
    pub(crate) fn normalized(text: &str) -> String {
        let lowered: String = text.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
        lowered.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Niveau moyen (RMS) d'un énoncé, en dBFS (−120 sans signal).
    pub(crate) fn rms_db(samples: &[f32]) -> f64 {
        if samples.is_empty() {
            return -120.0;
        }
        let r = crate::levels::rms(samples);
        if r > 0.0 { 20.0 * r.log10() } else { -120.0 }
    }
}

// MARK: - Vocabulaire

/// Correction par dictionnaire, après la transcription : remplace dans le texte les formes
/// approchantes par la forme canonique du vocabulaire. Garde-fous :
/// - distance d'édition maximale selon la longueur (0 jusqu'à 4 lettres, 1 jusqu'à 8, 2 au-delà) ;
/// - pour une correction approchée, la première lettre doit être la même ;
/// - les entrées de moins de 4 caractères normalisés sont ignorées ;
/// - une fenêtre de plusieurs mots ne franchit pas la ponctuation (espaces et tirets seulement).
#[derive(Debug, Clone)]
pub(crate) struct VocabularyCorrector {
    entries: Vec<Entry>,
    max_window: usize,
}

#[derive(Debug, Clone, PartialEq)]
struct Entry {
    canonical: String,
    key: Vec<char>,
    token_count: usize,
}

#[derive(Debug, Clone, Copy)]
struct Token {
    start: usize,
    end: usize,
    is_word: bool,
}

impl VocabularyCorrector {
    pub(crate) fn new(vocabulary: &[String]) -> Self {
        let mut entries: Vec<Entry> = vec![];
        for raw in vocabulary {
            let canonical = raw.trim().to_string();
            let key: Vec<char> = normalize(&canonical).chars().collect();
            if key.len() < 4 || entries.iter().any(|e| e.key == key) {
                continue;
            }
            let tokens = tokenize(&canonical).iter().filter(|t| t.is_word).count();
            entries.push(Entry { canonical, key, token_count: tokens.max(1) });
        }
        let max_window = (entries.iter().map(|e| e.token_count).max().unwrap_or(1) + 1).min(4);
        VocabularyCorrector { entries, max_window }
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn correct(&self, text: &str) -> String {
        if self.entries.is_empty() || text.is_empty() {
            return text.to_string();
        }
        let tokens = tokenize(text);
        let words: Vec<usize> = (0..tokens.len()).filter(|i| tokens[*i].is_word).collect();
        if words.is_empty() {
            return text.to_string();
        }
        let mut result = String::new();
        let mut cursor = 0;
        let mut i = 0;
        while i < words.len() {
            let mut matched = false;
            let longest = self.max_window.min(words.len() - i);
            for n in (1..=longest).rev() {
                let window = &words[i..i + n];
                if !joinable(window, &tokens, text) {
                    continue;
                }
                let Some((entry, distance)) = self.window_match(window, &tokens, text) else { continue };
                if self.inner_window_is_as_close(window, entry, distance, &tokens, text) {
                    continue;
                }
                let start = tokens[window[0]].start;
                let end = tokens[window[n - 1]].end;
                result.push_str(&text[cursor..start]);
                result.push_str(&entry.canonical);
                cursor = end;
                i += n;
                matched = true;
                break;
            }
            if !matched {
                i += 1;
            }
        }
        result.push_str(&text[cursor..]);
        result
    }

    /// Best entry for a window of words, with its edit distance.
    fn window_match(&self, window: &[usize], tokens: &[Token], text: &str) -> Option<(&Entry, usize)> {
        let joined: String = window.iter().map(|w| normalize(&text[tokens[*w].start..tokens[*w].end])).collect();
        self.best_match(&joined, window.len())
    }

    /// An approximate match on a window can absorb a short neighbouring word (« Atlas a » is
    /// one edit away from « Atlas », « atlas nuag s » one edit away from « Atlas Nuage »).
    /// Such a window is rejected when a smaller window inside it matches the same entry at least
    /// as closely: the extra word is not part of the term.
    fn inner_window_is_as_close(&self, window: &[usize], entry: &Entry, distance: usize, tokens: &[Token], text: &str) -> bool {
        if distance == 0 {
            return false;
        }
        (1..window.len()).any(|len| {
            window.windows(len).any(|inner| {
                let joined: Vec<char> =
                    inner.iter().flat_map(|w| normalize(&text[tokens[*w].start..tokens[*w].end]).chars().collect::<Vec<_>>()).collect();
                levenshtein(&joined, &entry.key, distance) <= distance
            })
        })
    }

    fn best_match(&self, joined: &str, window_size: usize) -> Option<(&Entry, usize)> {
        if joined.is_empty() {
            return None;
        }
        let a: Vec<char> = joined.chars().collect();
        let mut best: Option<(&Entry, usize)> = None;
        for e in &self.entries {
            if a == e.key {
                return Some((e, 0));
            }
            if window_size > e.token_count + 1 || a.len() < 4 {
                continue;
            }
            let limit = max_distance(e.key.len());
            if limit == 0 || a.len().abs_diff(e.key.len()) > limit || a.first() != e.key.first() {
                continue;
            }
            let d = levenshtein(&a, &e.key, limit);
            if d <= limit && d < best.map(|b| b.1).unwrap_or(usize::MAX) {
                best = Some((e, d));
            }
        }
        best
    }
}

pub(crate) fn max_distance(n: usize) -> usize {
    match n {
        0..=4 => 0,
        5..=8 => 1,
        _ => 2,
    }
}

/// Distance de Levenshtein bornée (renvoie `limit + 1` dès que la borne est dépassée).
pub(crate) fn levenshtein(a: &[char], b: &[char], limit: usize) -> usize {
    if a == b {
        return 0;
    }
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        current[0] = i;
        let mut row_min = current[0];
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            current[j] = (previous[j] + 1).min(current[j - 1] + 1).min(previous[j - 1] + cost);
            row_min = row_min.min(current[j]);
        }
        if row_min > limit {
            return limit + 1;
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

// MARK: - Spelled-out letters

/// Spelled-out acronyms and letters said on their own, for every acronym (not only the
/// vocabulary's): `une p d f` → `une PDF`, `le P.D.F. est prêt` → `le PDF est prêt`,
/// `le plan b` → `le plan B`. Runs before [`VocabularyCorrector`], which can then set the
/// casing (`r o p a` → `ROPA` → `RoPA`). Port of `SpelledLetters.swift`, same rules.
///
/// Only single ASCII letters count (`à`, `ô` are words). Guards:
/// - `a` and `y` are words in French and English, and the meeting's `language` adds its own
///   one-letter words ([`word_letters`]: Portuguese `o projeto e o prazo`, Italian
///   `tu e i colleghi`, Spanish `uno o dos`, Dutch `kunt u dat sturen` are unchanged). In a
///   spoken run, such word letters are only letters between two other letters
///   (`il y a b et c` → `il y a B et C`, `le p d f a été envoyé` → `le PDF a été envoyé`,
///   `une a p i` is left as is); alone, only after a label word and before a pause or
///   `et`/`ou` (`l'option a.` → `l'option A.`, `le plan a été validé` is unchanged), or paired
///   with another letter (`a ou b` → `A ou B`);
/// - after an elided article, a run may start with `a` or `y` (`l'a g` → `l'AG`, `l'A.P.I.` →
///   `l'API`), as long as it has another letter (`il l'a vu`, `il l'y a mis` are unchanged);
/// - a letter glued to something else is left alone: elisions (`l'API`, `j'ai`), hyphenated
///   words (`e-mail`, `a-t-il`), symbols (`n°`, `C++`, `Q&A`), file names (`main.c`);
/// - a letter right after a number is a unit (`12 h 30`, `3 m`, `5 p.m.`);
/// - a letter followed by a dot and a lowercase word is an abbreviation (`p. ex.`), and
///   `i.e.` / `e.g.` are kept.
pub(crate) fn normalize_letters(text: &str, language: Option<&str>) -> String {
    let words = word_letters(language);
    let tokens = tokenize(text);
    let mut result = String::new();
    let mut cursor = 0;
    let mut i = 0;
    while i < tokens.len() {
        if !is_letter(&tokens[i], text) {
            i += 1;
            continue;
        }
        // Longest run of letters separated by spaces, dots or hyphens.
        let mut run = vec![i];
        let mut last = i;
        while let (Some(sep), Some(next)) = (tokens.get(last + 1), tokens.get(last + 2)) {
            if !is_letter(next, text) || !joins_letters(&text[sep.start..sep.end]) {
                break;
            }
            last += 2;
            run.push(last);
        }
        i = last + 1;
        if let Some((start, end, replacement)) = letters_edit(&run, &tokens, text, words) {
            result.push_str(&text[cursor..start]);
            result.push_str(&replacement);
            cursor = end;
        }
    }
    result.push_str(&text[cursor..]);
    result
}

/// Single letters that are also words of the meeting's language (ISO 639-1 code, region
/// ignored), lowercase: `a` and `y` in every language, as without a language (older core), plus
/// Spanish `e o u` (and, or), Italian `e i o` (and, the, or), Portuguese `e o` (and, the),
/// Dutch `u` (you). German has none of its own. Same lists as `SpelledLetters.wordLetters`.
fn word_letters(language: Option<&str>) -> &'static [char] {
    let code = language.and_then(|l| l.trim().split(['-', '_']).next()).unwrap_or_default().to_ascii_lowercase();
    match code.as_str() {
        "es" => &['a', 'e', 'o', 'u', 'y'],
        "it" => &['a', 'e', 'i', 'o', 'y'],
        "pt" => &['a', 'e', 'o', 'y'],
        "nl" => &['a', 'u', 'y'],
        _ => &['a', 'y'],
    }
}

/// Words after which a lone `a` or `y` is a label (`plan a`, `options a et b`), normalized.
const LETTER_LABELS: &[&str] = &[
    // French
    "plan",
    "option",
    "type",
    "classe",
    "categorie",
    "niveau",
    "version",
    "etape",
    "lettre",
    "annexe",
    "partie",
    "colonne",
    "batiment",
    "escalier",
    "porte",
    "zone",
    "groupe",
    "equipe",
    "lot",
    "scenario",
    "variante",
    "cas",
    "point",
    "phase",
    "piste",
    "section",
    "salle",
    "bloc",
    "aile",
    "hall",
    "voie",
    "rang",
    "rangee",
    "serie",
    "modele",
    "format",
    "note",
    "grade",
    "priorite",
    "offre",
    "formule",
    "profil",
    "axe",
    "critere",
    "hypothese",
    "solution",
    // English
    "class",
    "step",
    "letter",
    "appendix",
    "part",
    "column",
    "building",
    "gate",
    "group",
    "team",
    "case",
    "room",
    "block",
    "wing",
    "row",
    "series",
    "model",
    "priority",
    "track",
    "tier",
    "level",
    "variant",
    "offer",
    "profile",
    "criterion",
];

/// Words that keep a lone `a` or `y` a letter when they follow it (`l'option a ou la b`).
const LETTER_LINKS: &[&str] = &["et", "ou", "ni", "contre", "puis", "vs", "versus", "and", "or", "nor", "then"];

/// Dotted runs that are not acronyms.
const DOTTED_EXCEPTIONS: &[&str] = &["ie", "eg", "am", "pm"];

const OPENING: &str = "([{«\"“‹";
const CLOSING: &str = ",;:!?…)]}»\"”›";

fn token_text<'a>(t: &Token, text: &'a str) -> &'a str {
    &text[t.start..t.end]
}

/// A single ASCII letter.
fn is_letter(t: &Token, text: &str) -> bool {
    let mut chars = token_text(t, text).chars();
    t.is_word && chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && chars.next().is_none()
}

/// A single letter that is also a word (`a`, `y`, and the language's [`word_letters`]).
fn is_word_letter(t: &Token, text: &str, words: &[char]) -> bool {
    let mut chars = token_text(t, text).chars();
    matches!((chars.next(), chars.next()), (Some(c), None) if words.contains(&c.to_ascii_lowercase()))
}

fn is_blank(s: &str) -> bool {
    !s.is_empty() && s.chars().all(char::is_whitespace)
}

fn joins_letters(sep: &str) -> bool {
    sep == "." || sep == "-" || is_blank(sep)
}

/// Word token `k - 2` when only spaces separate it from token `k`.
fn word_before(k: usize, tokens: &[Token], text: &str) -> Option<usize> {
    let sep = tokens.get(k.checked_sub(1)?)?;
    let word = k.checked_sub(2)?;
    (is_blank(token_text(sep, text)) && tokens[word].is_word).then_some(word)
}

/// Word token `k + 2` when only spaces separate it from token `k`.
fn word_after(k: usize, tokens: &[Token], text: &str) -> Option<usize> {
    let sep = tokens.get(k + 1)?;
    let word = tokens.get(k + 2)?;
    (is_blank(token_text(sep, text)) && word.is_word).then_some(k + 2)
}

fn normalized_in(word: &str, list: &[&str]) -> bool {
    let n = normalize(word);
    list.contains(&n.as_str()) || n.strip_suffix(['s', 'x']).is_some_and(|stem| list.contains(&stem))
}

/// Lone `a` / `y` used as a letter: paired with a following letter through a link (`a ou b`),
/// or followed by a pause or a link and preceded by a label word (`l'option a.`) or by a letter
/// and a link (`b ou a.`, but not `le b et a relancé`).
fn word_letter_is_label(k: usize, tokens: &[Token], text: &str, words: &[char]) -> bool {
    let is_link = |w: usize| normalized_in(token_text(&tokens[w], text), LETTER_LINKS);
    let is_plain_letter = |w: usize| is_letter(&tokens[w], text) && !is_word_letter(&tokens[w], text, words);
    let paired_after =
        word_after(k, tokens, text).filter(|w| is_link(*w)).and_then(|w| word_after(w, tokens, text)).is_some_and(is_plain_letter);
    let paired_before =
        word_before(k, tokens, text).filter(|w| is_link(*w)).and_then(|w| word_before(w, tokens, text)).is_some_and(is_plain_letter);
    let labelled = word_before(k, tokens, text).is_some_and(|w| normalized_in(token_text(&tokens[w], text), LETTER_LABELS));
    let pause = text[tokens[k].end..].chars().next().is_none_or(|c| c == '.' || CLOSING.contains(c))
        || word_after(k, tokens, text).is_some_and(is_link);
    paired_after || ((labelled || paired_before) && pause)
}

/// The replacement for a run of letters, as `(start, end, text)`, or `None` to leave it.
fn letters_edit(run: &[usize], tokens: &[Token], text: &str, words: &[char]) -> Option<(usize, usize, String)> {
    let sep_after = |k: usize| token_text(&tokens[k + 1], text);
    let explicit = run.len() > 1 && run[..run.len() - 1].iter().all(|k| matches!(sep_after(*k), "." | "-"));
    let dotted = explicit && run[..run.len() - 1].iter().all(|k| sep_after(*k) == ".");
    // « l'a g », « l'A.P.I. »: an acronym after an elided article.
    let elided = run[0] >= 2
        && matches!(token_text(&tokens[run[0] - 1], text), "'" | "’")
        && matches!(token_text(&tokens[run[0] - 2], text), "l" | "L" | "d" | "D");
    let span: &[usize] = if explicit {
        let joined: String = run.iter().map(|k| token_text(&tokens[*k], text).to_ascii_lowercase()).collect();
        if DOTTED_EXCEPTIONS.contains(&joined.as_str()) {
            return None;
        }
        run
    } else {
        // Spoken run: word letters at either end are words (« il y a b », « p d f a été »),
        // except at the start right after an elided article, where they need another letter
        // (« l'a g » → « l'AG », but « il l'a vu », « il l'y a mis »).
        let lead = if elided { 0 } else { run.iter().take_while(|k| is_word_letter(&tokens[**k], text, words)).count() };
        let trail = run[lead..].iter().rev().take_while(|k| is_word_letter(&tokens[**k], text, words)).count();
        let core = &run[lead..run.len() - trail];
        if elided && core.iter().all(|k| is_word_letter(&tokens[*k], text, words)) {
            return None;
        }
        match (core.first(), core.last()) {
            (Some(&first), Some(&last)) => {
                let blank_edges =
                    (lead == 0 || is_blank(token_text(&tokens[first - 1], text))) && (trail == 0 || is_blank(sep_after(last)));
                // « une a p i »: maybe an acronym, maybe not.
                if !blank_edges || (lead > 0 && core.len() > 1) {
                    return None;
                }
                core
            }
            // A lone `a` or `y`; « y a » is never a run.
            _ if run.len() == 1 => run,
            _ => return None,
        }
    };
    let (first, last) = (*span.first()?, *span.last()?);
    let start = tokens[first].start;
    let mut end = tokens[last].end;
    let elided = elided && first == run[0];
    if !elided && text[..start].chars().next_back().is_some_and(|c| !c.is_whitespace() && !OPENING.contains(c)) {
        return None;
    }
    // A unit after a number: « 12 h 30 », « 3 m ».
    if word_before(first, tokens, text).is_some_and(|w| token_text(&tokens[w], text).chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let rest = &text[end..];
    let mut drop_dot = false;
    match rest.chars().next() {
        None => {}
        Some('.') => match rest[1..].chars().next() {
            None => {}
            Some(c) if CLOSING.contains(c) => drop_dot = dotted,
            Some(c) if c.is_whitespace() => {
                if rest[1..].trim_start().chars().next().is_some_and(char::is_lowercase) {
                    // « p. ex. »: an abbreviation; « le P.D.F. est prêt »: the acronym's dot.
                    if span.len() == 1 {
                        return None;
                    }
                    drop_dot = dotted;
                }
            }
            // « main.c », « c.-à-d. »
            Some(_) => return None,
        },
        Some(c) if c.is_whitespace() || CLOSING.contains(c) => {}
        Some(_) => return None,
    }
    if span.len() == 1 {
        if is_word_letter(&tokens[first], text, words) && !word_letter_is_label(first, tokens, text, words) {
            return None;
        }
        let letter = token_text(&tokens[first], text);
        let upper = letter.to_ascii_uppercase();
        return (upper != letter).then_some((start, end, upper));
    }
    let replacement: String = span.iter().map(|k| token_text(&tokens[*k], text).to_ascii_uppercase()).collect();
    if drop_dot {
        end += 1;
    }
    Some((start, end, replacement))
}

/// Minuscules, sans accents, lettres et chiffres seulement.
pub(crate) fn normalize(s: &str) -> String {
    s.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).filter(|c| c.is_alphanumeric()).collect()
}

fn tokenize(text: &str) -> Vec<Token> {
    let mut tokens = vec![];
    let mut start = 0;
    let mut current: Option<bool> = None;
    for (idx, ch) in text.char_indices() {
        let is_word = ch.is_alphanumeric() || (is_combining_mark(ch) && current == Some(true));
        if let Some(c) = current
            && c != is_word
        {
            tokens.push(Token { start, end: idx, is_word: c });
            start = idx;
        }
        current = Some(is_word);
    }
    if let Some(c) = current {
        tokens.push(Token { start, end: text.len(), is_word: c });
    }
    tokens
}

/// Les mots de la fenêtre ne sont séparés que par des espaces ou des tirets.
fn joinable(window: &[usize], tokens: &[Token], text: &str) -> bool {
    if window.len() <= 1 {
        return true;
    }
    for k in 0..window.len() - 1 {
        let (a, b) = (window[k], window[k + 1]);
        if b != a + 2 {
            return false;
        }
        let sep = &text[tokens[a + 1].start..tokens[a + 1].end];
        if !sep.chars().all(|c| c.is_whitespace() || c == '-') {
            return false;
        }
    }
    // The last word is not elided onto the next one (« s'applique »).
    let after = window[window.len() - 1] + 1;
    !tokens.get(after).is_some_and(|t| text[t.start..t.end].starts_with(['\'', '’']))
}

#[cfg(test)]
mod tests {
    use super::hallucination::*;
    use super::*;

    #[test]
    fn competing_terms_preserve_neighbours_and_exact_multiword_matches() {
        for vocabulary in [["AtlasX", "Atlas"], ["Atlas", "AtlasX"]] {
            let c = VocabularyCorrector::new(&vocabulary.map(str::to_owned));
            for text in ["Atlas a redémarré", "l'Atlas a redémarré", "d’Atlas a redémarré", "Atlas l'allume", "Atlas d'abord"] {
                assert_eq!(c.correct(text), text);
            }
        }
        for vocabulary in [["Atlas Cloud", "Atlas"], ["Atlas", "Atlas Cloud"]] {
            let c = VocabularyCorrector::new(&vocabulary.map(str::to_owned));
            assert_eq!(c.correct("Atlas Cloud a redémarré"), "Atlas Cloud a redémarré");
        }
    }

    #[test]
    fn decomposed_accents_keep_original_token_boundaries() {
        let c = VocabularyCorrector::new(&["Sténo".into()]);
        assert_eq!(c.correct("ste\u{301}no"), "Sténo");
        assert_eq!(c.correct("l'ste\u{301}no, d’ste\u{301}no!"), "l'Sténo, d’Sténo!");
        assert_eq!(c.correct("🙂 ste\u{301}no a redémarré"), "🙂 Sténo a redémarré");
        let tokens = tokenize("ste\u{301}no");
        assert_eq!(tokens.len(), 1);
        assert_eq!((tokens[0].start, tokens[0].end), (0, 7));
    }

    fn v(words: &[&str]) -> VocabularyCorrector {
        VocabularyCorrector::new(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn vocabulaire() {
        let c = v(&["Sténo", "ms-booking", "Atlas", "AI"]);
        assert_eq!(c.correct("ok steno cherche"), "ok Sténo cherche");
        assert_eq!(c.correct("les erreurs ms booking hier"), "les erreurs ms-booking hier");
        assert_eq!(c.correct("le script tourne"), "le script tourne");
        assert_eq!(c.correct("ai dit"), "ai dit");
        assert_eq!(c.correct("Atlass, puis"), "Atlas, puis");
        assert_eq!(c.correct("ms, booking"), "ms, booking");
        assert!(v(&[]).is_empty());
    }

    #[test]
    fn keeps_the_words_next_to_a_term() {
        let c = v(&["Sténo", "Atlas", "Brindille", "Lampadaire"]);
        for text in [
            "Atlas a redémarré cette nuit",
            "on déploie Atlas à midi",
            "Sténo a-t-on reçu le devis",
            "Brindille et Atlas sont à jour",
            "les erreurs de Brindille de ce matin",
            "on relance le Lampadaire demain",
            "Atlas, a priori, tient la charge",
        ] {
            assert_eq!(c.correct(text), text, "{text}");
        }
        // Close misspellings are still fixed, without eating the neighbour either.
        assert_eq!(c.correct("atlass a redémarré"), "Atlas a redémarré");
        assert_eq!(c.correct("la brindile de ce matin"), "la Brindille de ce matin");
        assert_eq!(c.correct("le lampadère et Atlas"), "le Lampadaire et Atlas");
    }

    #[test]
    fn keeps_an_elided_word_next_to_a_term() {
        let c = v(&["Atlas Nuage"]);
        assert_eq!(c.correct("atlas nuag s'allume"), "Atlas Nuage s'allume");
        assert_eq!(c.correct("atlas nuag l’allume"), "Atlas Nuage l’allume");
        assert_eq!(c.correct("Atlas Nuage s'allume"), "Atlas Nuage s'allume");
        assert_eq!(c.correct("atlas nuag s"), "Atlas Nuage s");
    }

    #[test]
    fn longer_entry_containing_another_still_matches() {
        let c = v(&["Atlas", "Atlas Cloud", "ms-booking", "booking"]);
        assert_eq!(c.correct("atlas clou est en panne"), "Atlas Cloud est en panne");
        assert_eq!(c.correct("le service ms booking"), "le service ms-booking");
        assert_eq!(c.correct("atlas a redémarré"), "Atlas a redémarré");
    }

    #[test]
    fn spelled_out_acronyms_are_joined() {
        for (text, expected) in [
            ("on envoie une p d f demain", "on envoie une PDF demain"),
            ("on envoie une P D F demain", "on envoie une PDF demain"),
            ("le P.D.F. est prêt", "le PDF est prêt"),
            ("le P.D.F., puis le reste", "le PDF, puis le reste"),
            ("on envoie le p.d.f.", "on envoie le PDF."),
            ("on envoie le p.d.f. Ensuite on verra", "on envoie le PDF. Ensuite on verra"),
            ("la p-d-f est prête", "la PDF est prête"),
            ("la c i est verte", "la CI est verte"),
            ("le p d f a été envoyé", "le PDF a été envoyé"),
            ("le x y z tourne", "le XYZ tourne"),
            ("l'A.P.I. répond", "l'API répond"),
            ("l'a g a lieu demain", "l'AG a lieu demain"),
            ("l’a p i répond", "l’API répond"),
            ("la date d'a g", "la date d'AG"),
            ("une A.P.I. répond", "une API répond"),
            ("we use the s q l database", "we use the SQL database"),
        ] {
            assert_eq!(normalize_letters(text, None), expected, "{text}");
        }
    }

    #[test]
    fn letters_said_on_their_own_are_uppercased() {
        for (text, expected) in [
            ("on passe au plan b", "on passe au plan B"),
            ("le bâtiment c, au fond", "le bâtiment C, au fond"),
            ("il y a b et c", "il y a B et C"),
            ("l'option a.", "l'option A."),
            ("les options a et b", "les options A et B"),
            ("entre a ou b", "entre A ou B"),
            ("le plan b ou a.", "le plan B ou A."),
            ("la lettre « g »", "la lettre « G »"),
            ("le plan b a été validé", "le plan B a été validé"),
            ("on a corrigé le b et a relancé", "on a corrigé le B et a relancé"),
            ("i think so", "I think so"),
        ] {
            assert_eq!(normalize_letters(text, None), expected, "{text}");
        }
    }

    #[test]
    fn words_and_glued_letters_are_left_alone() {
        for text in [
            "il y a deux tickets",
            "Y a pas de souci",
            "il a fini hier",
            "il l'a vu hier, on l'a, enfin",
            "il l'y a mis",
            "le plan a été validé",
            "l'équipe a décidé",
            "une a p i publique",
            "l'API répond, j'ai vu, c'est bon, qu'il vienne, d'accord",
            "l’API répond, j’ai vu",
            "a-t-il fini ? Sténo a-t-on reçu",
            "envoie un e-mail",
            "le n° 12",
            "en C++ ou en C#",
            "la session Q&A",
            "regarde main.c et c.-à-d. le reste",
            "rendez-vous à 12 h 30, à 3 m du mur, en 5 s",
            "at 5 p.m. today",
            "p. ex. demain",
            "i.e. demain, e.g. lundi",
            "la MR 482 et le PDF",
            "J. Martin est là",
            "www.x.com",
            "",
        ] {
            assert_eq!(normalize_letters(text, None), text, "{text}");
        }
    }

    #[test]
    fn one_letter_words_of_the_meeting_language_are_left_alone() {
        for (language, text) in [
            ("pt", "o projeto e o prazo"),
            ("pt", "a equipe e a cliente"),
            ("pt-BR", "o projeto e o prazo"),
            ("it", "tu e i colleghi"),
            ("it", "o domani o mai"),
            ("es", "uno o dos"),
            ("es", "siete u ocho"),
            ("es", "Pedro e Inés"),
            ("ES", "uno o dos"),
            ("nl", "kunt u dat sturen"),
            ("nl", "dat is 't plan"),
            ("fr", "il y a deux tickets"),
            ("en", "a plan for today"),
        ] {
            assert_eq!(normalize_letters(text, Some(language)), text, "{language}: {text}");
        }
    }

    #[test]
    fn spelled_acronyms_still_work_in_every_language() {
        for (language, text, expected) in [
            ("pt", "o arquivo p d f e o prazo", "o arquivo PDF e o prazo"),
            ("pt", "o plano b", "o plano B"),
            ("it", "la c d n e i server", "la CDN e i server"),
            ("es", "el s q l o el p d f", "el SQL o el PDF"),
            ("nl", "kunt u de p d f sturen", "kunt u de PDF sturen"),
            ("de", "die p d f ist fertig", "die PDF ist fertig"),
            ("fr", "on envoie une P D F demain", "on envoie une PDF demain"),
            ("fr", "il y a b et c", "il y a B et C"),
            ("en", "i think so", "I think so"),
        ] {
            assert_eq!(normalize_letters(text, Some(language)), expected, "{language}: {text}");
        }
    }

    #[test]
    fn vocabulary_sets_the_casing_of_spelled_acronyms() {
        let c = v(&["RoPA"]);
        assert_eq!(c.correct(&normalize_letters("la r o p a est à jour", None)), "la RoPA est à jour");
    }

    #[test]
    fn fausses_phrases() {
        assert!(rejection("Thank you.", None, 0.8, -30.0).is_some());
        assert!(rejection("Thank you.", None, 2.0, -30.0).is_none());
        assert!(rejection("Oui.", None, 0.5, -30.0).is_none());
        assert!(rejection("Bonjour à tous", None, 1.0, -70.0).is_some());
        assert!(rejection("on y va", Some(0.2), 1.0, -30.0).is_some());
        assert_eq!(normalized("  D'accord,   OK! "), "d accord ok");
        assert_eq!(rms_db(&[]), -120.0);
    }

    #[test]
    fn distance() {
        let a: Vec<char> = "steno".chars().collect();
        let b: Vec<char> = "stenoo".chars().collect();
        assert_eq!(levenshtein(&a, &b, 2), 1);
        let c: Vec<char> = "xxxxxxxx".chars().collect();
        assert_eq!(levenshtein(&a, &c, 1), 2);
    }
}
