//! Contrôles à la saisie du mot d'appel (avertissements, pas des blocages).

use super::variants::{builtin_forbidden, common_words};
use crate::db::Db;
use crate::i18n::tr;
use crate::text::{normalize, syllables_fr};
use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WakeCheck {
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
    pub syllables: usize,
    pub history_count: i64,
    pub meetings_scanned: i64,
}

/// Analyse un mot d'appel. `db` permet l'analyse de l'historique (facultative).
/// `lang`: the interface language of the messages (`fr` or `en`).
pub(crate) fn check_wake_word(word: &str, strict: bool, db: Option<&Db>, lang: &str) -> Result<WakeCheck> {
    let mut c = WakeCheck::default();
    let n = normalize(word);
    if n.is_empty() {
        c.errors.push(tr(lang, "Le mot d'appel ne peut pas être vide.", "The wake word cannot be empty."));
        return Ok(c);
    }
    let forbidden = builtin_forbidden();
    if n.split(' ').any(|w| forbidden.contains(w)) {
        c.errors.push(tr(
            lang,
            &format!("« {word} » fait partie des mots interdits : il apparaît trop souvent en réunion."),
            &format!("“{word}” is a forbidden word: it comes up too often in meetings."),
        ));
    }
    c.syllables = syllables_fr(&n);
    if c.syllables < 2 && !strict {
        c.warnings.push(tr(
            lang,
            &format!("« {word} » n'a qu'une syllabe : risque de faux déclenchements. Le mode strict (« OK {word} ») les réduit."),
            &format!("“{word}” has only one syllable: it may trigger by mistake. Strict mode (“OK {word}”) reduces that."),
        ));
    }
    let common = common_words();
    if n.split(' ').all(|w| common.contains(w)) {
        c.warnings.push(tr(
            lang,
            &format!("« {word} » est un mot très courant en français : risque de faux déclenchements."),
            &format!("“{word}” is a very common French word: it may trigger by mistake."),
        ));
    }
    if let Some(db) = db {
        // Analyse de l'historique : chaque mot du mot d'appel.
        let last = n.split(' ').next_back().unwrap_or(&n).to_string();
        let (count, scanned) = db.count_word_in_recent(&last, 20)?;
        c.history_count = count;
        c.meetings_scanned = scanned;
        if count >= 3 {
            c.warnings.push(if scanned == 1 {
                tr(
                    lang,
                    &format!("Ce mot apparaît {count} fois dans votre dernière réunion sans être une commande."),
                    &format!("This word comes up {count} times in your last meeting without being a command."),
                )
            } else {
                tr(
                    lang,
                    &format!("Ce mot apparaît {count} fois dans vos {scanned} dernières réunions sans être une commande."),
                    &format!("This word comes up {count} times in your last {scanned} meetings without being a command."),
                )
            });
        }
        let names = db.all_speaker_names()?;
        if let Some(name) = names.iter().find(|nm| normalize(nm).split(' ').any(|p| n.split(' ').any(|w| w == p))) {
            c.warnings.push(tr(
                lang,
                &format!("« {name} » est le nom d'un participant repéré dans vos réunions."),
                &format!("“{name}” is the name of a participant found in your meetings."),
            ));
        }
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::NewSegment;
    use crate::model::Meeting;

    #[test]
    fn avertissements() {
        let c = check_wake_word("Scribe", false, None, "fr").unwrap();
        assert_eq!(c.syllables, 1);
        assert_eq!(c.warnings.len(), 1);
        assert!(c.errors.is_empty());
        let c = check_wake_word("Script", false, None, "fr").unwrap();
        assert!(!c.errors.is_empty());
        let c = check_wake_word("bonjour", false, None, "fr").unwrap();
        assert!(c.warnings.iter().any(|w| w.contains("courant")));
        let c = check_wake_word("Greffier", false, None, "fr").unwrap();
        assert!(c.warnings.is_empty());
    }

    #[test]
    fn messages_follow_the_interface_language() {
        let c = check_wake_word("Scribe", false, None, "en").unwrap();
        assert_eq!(c.warnings, ["“Scribe” has only one syllable: it may trigger by mistake. Strict mode (“OK Scribe”) reduces that."]);
        let c = check_wake_word("Script", false, None, "en").unwrap();
        assert_eq!(c.errors, ["“Script” is a forbidden word: it comes up too often in meetings."]);
        let c = check_wake_word("bonjour", false, None, "en").unwrap();
        assert!(c.warnings.iter().any(|w| w.contains("very common French word")), "{c:?}");
        let c = check_wake_word(" ", false, None, "en").unwrap();
        assert_eq!(c.errors, ["The wake word cannot be empty."]);
    }

    #[test]
    fn default_wake_word_is_accepted() {
        let c = check_wake_word("Sténo", false, None, "fr").unwrap();
        assert!(c.errors.is_empty(), "{c:?}");
        assert!(c.warnings.is_empty(), "{c:?}");
        let c = check_wake_word("Créneau", false, None, "fr").unwrap();
        assert!(!c.errors.is_empty(), "créneau is too frequent in meetings: {c:?}");
    }

    #[test]
    fn historique_et_prenoms() {
        let db = Db::open_in_memory().unwrap();
        db.insert_meeting(&Meeting {
            id: "m".into(),
            title: None,
            title_source: None,
            started_at: "2026-11-20T10:00:00+01:00".into(),
            ended_at: None,
            status: "done".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        })
        .unwrap();
        for i in 0..4 {
            db.insert_segment(&NewSegment {
                meeting_id: "m".into(),
                ts: "2026-11-20T10:00:00+01:00".into(),
                t0: Some(i as f64),
                t1: Some(i as f64 + 1.0),
                channel: "them".into(),
                speaker: "Eux".into(),
                text: "Marie a dit que Jarvis tourne".into(),
                private: false,
                is_echo: false,
            })
            .unwrap();
        }
        db.rename_speaker("m", "Eux-1", "Marie").unwrap();
        let c = check_wake_word("Jarvis", false, Some(&db), "fr").unwrap();
        assert_eq!(c.history_count, 4);
        assert!(c.warnings.iter().any(|w| w.contains("4 fois")));
        let c = check_wake_word("Marie", false, Some(&db), "fr").unwrap();
        assert!(c.warnings.iter().any(|w| w.contains("participant")));
        let c = check_wake_word("Jarvis", false, Some(&db), "en").unwrap();
        assert!(c.warnings.contains(&"This word comes up 4 times in your last meeting without being a command.".to_string()), "{c:?}");
        let c = check_wake_word("Marie", false, Some(&db), "en").unwrap();
        assert!(c.warnings.contains(&"“Marie” is the name of a participant found in your meetings.".to_string()), "{c:?}");
    }
}
