#![cfg(test)]
//! Extracts of a meeting (#947): saved from a selection of sentences or from a marked moment,
//! renamed, deleted; read from the transcript as it is now (retranscription, renamed speakers,
//! new sentence ids found again by time range); never an aside; gone with their meeting or when it
//! becomes confidential; exported as text, Markdown and `.steno`; found by Search. Invented data only.

use super::Core;
use crate::Db;
use crate::db::{NewNote, NewSegment};
use crate::model::*;
use std::time::Duration;

const ID: &str = "2026-11-24-1000-revue-atlas";

fn core_in(lang: &str) -> Core {
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut s = core.settings();
    s.profile.language = lang.into();
    core.save_settings(s).unwrap();
    core
}

fn core() -> Core {
    core_in("fr")
}

fn meeting(id: &str) -> Meeting {
    Meeting {
        id: id.into(),
        title: Some("Revue Atlas".into()),
        title_source: Some("user".into()),
        started_at: "2026-11-24T10:00:00+01:00".into(),
        ended_at: Some("2026-11-24T10:30:00+01:00".into()),
        status: "done".into(),
        confidential: false,
        agent_provider: None,
        agent_session_id: None,
        correlation: None,
        call_app: None,
        project_id: None,
    }
}

fn say(db: &Db, id: &str, t0: f64, speaker: &str, text: &str, private: bool) -> Segment {
    let secs = crate::text::whole(t0);
    db.insert_segment(&NewSegment {
        meeting_id: id.into(),
        ts: format!("2026-11-24T10:{:02}:{:02}+01:00", secs / 60, secs % 60),
        t0: Some(t0),
        t1: Some(t0 + 4.0),
        channel: if speaker == "Moi" { "me" } else { "them" }.into(),
        speaker: speaker.into(),
        text: text.into(),
        private,
        is_echo: false,
    })
    .unwrap()
}

/// A meeting of five sentences, the fourth said during an aside. Returns them.
fn atlas(core: &Core) -> Vec<Segment> {
    let db = core.db();
    db.insert_meeting(&meeting(ID)).unwrap();
    vec![
        say(db, ID, 50.0, "Eux-1", "Le devis du prestataire arrive vendredi.", false),
        say(db, ID, 58.0, "Moi", "Il faudra le comparer au budget de mars.", false),
        say(db, ID, 85.0, "Eux-2", "On décale la mise en production au 12 janvier.", false),
        say(db, ID, 92.0, "Eux-2", "Entre nous, Jade quitte l'équipe.", true),
        say(db, ID, 140.0, "Eux-1", "Point suivant : le recrutement.", false),
    ]
}

fn texts(e: &Extract) -> Vec<&str> {
    e.sentences.iter().map(|s| s.text.as_str()).collect()
}

fn pointer_rows(db: &Db) -> i64 {
    db.with(|c| c.query_row("SELECT COUNT(*) FROM extract_segments", [], |r| r.get(0))).unwrap()
}

#[test]
fn an_extract_is_created_renamed_and_deleted() {
    let core = core();
    let s = atlas(&core);
    let e = core.create_extract(ID, &[s[2].id, s[1].id, s[2].id], None, Some("  Décision\nde date  ")).unwrap();
    assert_eq!(texts(&e), ["Il faudra le comparer au budget de mars.", "On décale la mise en production au 12 janvier."]);
    assert_eq!(e.title.as_deref(), Some("Décision de date"));
    assert_eq!((e.t0, e.t1), (Some(58.0), Some(89.0)));
    assert_eq!(e.meeting_title.as_deref(), Some("Revue Atlas"));
    assert_eq!(core.list_extracts(Some(ID), None).unwrap(), std::slice::from_ref(&e));

    let renamed = core.rename_extract(e.id, "Mise en production").unwrap();
    assert_eq!(renamed.title.as_deref(), Some("Mise en production"));
    assert_eq!(core.rename_extract(e.id, "   ").unwrap().title, None);
    assert!(core.rename_extract(e.id, &"x".repeat(501)).is_err());
    assert_eq!(core.rename_extract(999, "x").unwrap_err().to_string(), "extrait introuvable");

    core.delete_extract(e.id).unwrap();
    assert!(core.list_extracts(Some(ID), None).unwrap().is_empty());
    assert_eq!(core.db().segments(ID, true, true).unwrap().len(), 5, "the transcript keeps its sentences");
    assert_eq!(pointer_rows(core.db()), 0);
    assert_eq!(core.delete_extract(e.id).unwrap_err().to_string(), "extrait introuvable");
}

#[test]
fn an_aside_sentence_can_never_be_in_an_extract() {
    let core = core();
    let s = atlas(&core);
    let err = core.create_extract(ID, &[s[2].id, s[3].id], None, None).unwrap_err().to_string();
    assert_eq!(err, "une phrase dite en aparté ne va jamais dans un extrait");
    let db = core.db();
    let echo = db
        .insert_segment(&NewSegment {
            meeting_id: ID.into(),
            ts: "2026-11-24T10:01:40+01:00".into(),
            t0: Some(100.0),
            t1: Some(101.0),
            channel: "me".into(),
            speaker: "Moi".into(),
            text: "écho".into(),
            private: false,
            is_echo: true,
        })
        .unwrap();
    assert!(core.create_extract(ID, &[echo.id], None, None).is_err());
    // A sentence of another meeting, none at all, an unknown meeting.
    db.insert_meeting(&meeting("autre")).unwrap();
    let other = say(db, "autre", 5.0, "Eux", "Autre chose.", false);
    assert_eq!(core.create_extract(ID, &[other.id], None, None).unwrap_err().to_string(), "phrase introuvable dans cette réunion");
    assert!(core.create_extract(ID, &[], None, None).is_err());
    assert_eq!(core.create_extract("absente", &[s[0].id], None, None).unwrap_err().to_string(), "réunion introuvable");
    assert!(core.list_extracts(None, None).unwrap().is_empty(), "nothing written");

    // A range that spans the aside (found again by time, below) still leaves it out.
    let e = core.create_extract(ID, &[s[2].id, s[4].id], None, None).unwrap();
    db.with(|c| c.execute("DELETE FROM extract_segments", [])).unwrap();
    let again = db.extract(e.id).unwrap().unwrap();
    assert_eq!(texts(&again), ["On décale la mise en production au 12 janvier.", "Point suivant : le recrutement."]);
    for format in ["txt", "markdown"] {
        assert!(!core.export_extract(e.id, format).unwrap().contains("Jade"));
    }
}

#[test]
fn a_marked_moment_becomes_an_extract() {
    let core = core();
    atlas(&core);
    let db = core.db();
    let mark = |text: &str, at_s: Option<f64>, private: bool| {
        db.insert_note(&NewNote { meeting_id: ID, text, source: "user", kind: NOTE_MARK, at_s, private, ts: None }).unwrap()
    };
    let m = mark("Date de mise en production", Some(88.0), false);
    let e = core.create_extract(ID, &[], Some(m.id), None).unwrap();
    // From 30 s before the mark to 30 s after it (the sentence ended at 54 s is out), without the
    // aside said at 92 s.
    assert_eq!(texts(&e), ["Il faudra le comparer au budget de mars.", "On décale la mise en production au 12 janvier."]);
    assert_eq!(e.title.as_deref(), Some("Date de mise en production"));
    let titled = core.create_extract(ID, &[], Some(m.id), Some("Mon titre")).unwrap();
    assert_eq!(titled.title.as_deref(), Some("Mon titre"));

    let aside = mark("", Some(92.0), true);
    assert!(core.create_extract(ID, &[], Some(aside.id), None).is_err());
    let text = db
        .insert_note(&NewNote {
            meeting_id: ID,
            text: "Une ligne",
            source: "user",
            kind: NOTE_TEXT,
            at_s: Some(50.0),
            private: false,
            ts: None,
        })
        .unwrap();
    assert!(core.create_extract(ID, &[], Some(text.id), None).is_err());
    let nothing_said = mark("", Some(600.0), false);
    assert_eq!(
        core.create_extract(ID, &[], Some(nothing_said.id), None).unwrap_err().to_string(),
        "aucune phrase transcrite autour de ce moment"
    );
}

#[test]
fn an_extract_follows_retranscription_and_speaker_renaming() {
    let core = core();
    let s = atlas(&core);
    let e = core.create_extract(ID, &[s[1].id, s[2].id], None, None).unwrap();
    let db = core.db();
    // The end-of-meeting retranscription rewrites a sentence in place; a speaker gets a name.
    db.set_segment_text(s[2].id, "On décale la mise en production au 19 janvier.").unwrap();
    db.rename_speaker(ID, "Eux-2", "Inès").unwrap();
    let now = db.extract(e.id).unwrap().unwrap();
    assert_eq!(now.sentences[1].text, "On décale la mise en production au 19 janvier.");
    assert_eq!(now.sentences[1].display_name.as_deref(), Some("Inès"));
    let txt = core.export_extract(e.id, "txt").unwrap();
    assert!(txt.contains("Inès : On décale la mise en production au 19 janvier."), "{txt}");
    // A sentence deleted from the transcript (never said) leaves the extract.
    core.delete_segment(s[1].id).unwrap();
    assert_eq!(texts(&db.extract(e.id).unwrap().unwrap()), ["On décale la mise en production au 19 janvier."]);
}

/// A newer `.steno` file of an imported meeting rewrites its transcript: every sentence gets a new
/// id, and the recipient's extracts point again at the sentences of their time range.
#[test]
fn new_sentence_ids_are_found_again_by_time_range() {
    let sender = core();
    atlas(&sender);
    let bytes = sender.export_meeting_file(ID, true, None).unwrap();
    let recipient = core();
    let id = recipient.import_meeting_file(&bytes, None, &Default::default()).unwrap().meeting_id;
    let rdb = recipient.db();
    let before = rdb.segments(&id, false, false).unwrap();
    let e = recipient.create_extract(&id, &[before[1].id, before[2].id], None, Some("Dates")).unwrap();

    // The sender's transcript changed: a sentence retranscribed, one found at the start.
    sender
        .db()
        .set_segment_text(sender.db().segments(ID, false, false).unwrap()[2].id, "On décale la mise en production au 26 janvier.")
        .unwrap();
    say(sender.db(), ID, 10.0, "Eux-1", "Bonjour à tous.", false);
    std::thread::sleep(Duration::from_millis(1100));
    let newer = sender.export_meeting_file(ID, true, None).unwrap();
    recipient.import_meeting_file(&newer, None, &crate::share::ImportOptions { update: true, ..Default::default() }).unwrap();
    let after = rdb.segments(&id, false, false).unwrap();
    assert_eq!(after.len(), before.len() + 1);
    // SQLite may hand the freed ids out again, to other sentences: the old pointers went with
    // their sentences, so none of them points at the wrong one.
    assert_ne!([after[2].id, after[3].id], [before[1].id, before[2].id], "other sentence ids");

    let now = rdb.extract(e.id).unwrap().unwrap();
    assert_eq!(now.title.as_deref(), Some("Dates"));
    assert_eq!(texts(&now), ["Il faudra le comparer au budget de mars.", "On décale la mise en production au 26 janvier."]);
    let ids: Vec<i64> = now.sentences.iter().map(|s| s.segment_id).collect();
    assert_eq!(ids, [after[2].id, after[3].id], "it points at the new sentences");
    assert_eq!(pointer_rows(rdb), 2);
}

/// Deleting a meeting, making it confidential, or moving it into a confidential project removes
/// its extracts; a confidential meeting gets none.
#[test]
fn extracts_go_with_their_meeting_and_with_confidentiality() {
    let core = core();
    let s = atlas(&core);
    let db = core.db();
    let keep = |c: &Core| c.create_extract(ID, &[s[0].id], None, Some("Devis")).unwrap();

    keep(&core);
    core.set_confidential(ID, true).unwrap();
    assert!(core.list_extracts(None, None).unwrap().is_empty());
    assert_eq!(pointer_rows(db), 0);
    assert_eq!(core.create_extract(ID, &[s[0].id], None, None).unwrap_err().to_string(), "réunion confidentielle : pas d'extrait");
    assert!(core.db().search_in("Devis", 100, None).unwrap().iter().all(|h| h.kind != "extract"));
    core.set_confidential(ID, false).unwrap();

    let secret = core.create_project("Paie").unwrap().project.id;
    core.set_project_settings(secret, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    keep(&core);
    core.set_meeting_project(ID, Some(secret)).unwrap();
    assert!(core.list_extracts(None, None).unwrap().is_empty());
    core.set_meeting_project(ID, None).unwrap();
    core.set_confidential(ID, false).unwrap();

    keep(&core);
    core.delete_meeting(ID).unwrap();
    assert!(core.list_extracts(None, None).unwrap().is_empty());
    assert_eq!(pointer_rows(db), 0);
    assert_eq!(
        db.with(|c| c.query_row("SELECT COUNT(*) FROM extracts_fts WHERE extracts_fts MATCH 'Devis'", [], |r| r.get::<_, i64>(0))).unwrap(),
        0
    );
}

#[test]
fn extracts_are_listed_by_project_and_found_by_search() {
    let core = core();
    let s = atlas(&core);
    let project = core.create_project("Atlas").unwrap().project.id;
    core.set_meeting_project(ID, Some(project)).unwrap();
    let db = core.db();
    db.insert_meeting(&meeting("libre")).unwrap();
    let other = say(db, "libre", 5.0, "Eux", "Rien à signaler.", false);
    let e = core.create_extract(ID, &[s[2].id], None, Some("Report de la mise en production")).unwrap();
    core.create_extract("libre", &[other.id], None, Some("Hors projet")).unwrap();

    let listed = core.list_extracts(None, Some(project)).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, e.id);
    assert_eq!(core.list_extracts(None, None).unwrap().len(), 2);

    let hits = core.db().search_in("report production", 100, None).unwrap();
    let hit = hits.iter().find(|h| h.kind == "extract").expect("extract hit");
    assert_eq!((hit.extract_id, hit.segment_id, hit.meeting_id.as_str()), (Some(e.id), Some(s[2].id), ID));
    assert!(core.db().search_in("report production", 100, Some(project + 1)).unwrap().iter().all(|h| h.kind != "extract"));
    // Never sent to the agent: the searches it reads have no extract.
    assert!(db.search_relevant("report production", 50).unwrap().iter().all(|h| h.kind != "extract"));
    assert!(db.search_public("report production", 50).unwrap().iter().all(|h| h.kind != "extract"));
}

#[test]
fn an_extract_is_exported_as_text_and_markdown_with_its_context_line() {
    let core = core();
    let s = atlas(&core);
    let e = core.create_extract(ID, &[s[1].id, s[2].id], None, Some("Dates")).unwrap();
    let txt = core.export_extract(e.id, "txt").unwrap();
    assert_eq!(
        txt,
        "Dates\nRevue Atlas, 24 novembre 2026, 10:00–10:01\n\n[00:58] Moi : Il faudra le comparer au budget de mars.\n[01:25] Intervenant 2 : On décale la mise en production au 12 janvier.\n"
    );
    let md = core.export_extract(e.id, "markdown").unwrap();
    assert!(md.starts_with("## Dates\n\n_Revue Atlas, 24 novembre 2026, 10:00–10:01_\n\n> [00:58] Moi : Il faudra"), "{md}");
    assert!(core.export_extract(e.id, "pdf").is_err());
    assert_eq!(core.extract_file_name(e.id, "markdown").unwrap(), "2026-11-24-revue-atlas-extrait-1000.md");

    let en = core_in("en");
    let s = atlas(&en);
    let e = en.create_extract(ID, &[s[2].id, s[4].id], None, None).unwrap();
    let txt = en.export_extract(e.id, "txt").unwrap();
    assert!(txt.starts_with("Revue Atlas, 24 November 2026, 10:01–10:02\n\n[01:25] Speaker 2: On décale"), "{txt}");
    assert!(en.export_extract(e.id, "markdown").unwrap().starts_with("## Extract\n"));
}

#[test]
fn an_extract_is_shared_as_a_steno_file_of_its_own() {
    let sender = core();
    let s = atlas(&sender);
    sender.db().save_report(ID, "# Revue Atlas\n\nCompte rendu complet.", None, None, false).unwrap();
    let e = sender.create_extract(ID, &[s[1].id, s[2].id], None, Some("Dates")).unwrap();
    let bytes = sender.export_extract_file(e.id, None).unwrap();
    let file = crate::share::read(&bytes).unwrap();
    assert!(file.manifest.transcript);
    let m = &file.meetings[0];
    assert_eq!(m.title, "Revue Atlas — Dates");
    assert!(m.summary.is_none() && m.decisions.is_empty() && m.actions.is_empty() && m.notes.is_empty() && m.participants.is_empty());
    let said: Vec<(&str, &str)> = m.segments.iter().map(|s| (s.speaker.as_str(), s.text.as_str())).collect();
    assert_eq!(
        said,
        [("Expéditeur", "Il faudra le comparer au budget de mars."), ("Eux-2", "On décale la mise en production au 12 janvier.")]
    );
    // Its own share id, kept from one export to the next, never the meeting's.
    let again = crate::share::read(&sender.export_extract_file(e.id, None).unwrap()).unwrap();
    assert_eq!(again.meetings[0].share_id, m.share_id);
    let whole = crate::share::read(&sender.export_meeting_file(ID, true, None).unwrap()).unwrap();
    assert_ne!(whole.meetings[0].share_id, m.share_id);

    // The recipient opens it as a short meeting.
    let recipient = core();
    let id = recipient.import_meeting_file(&bytes, None, &Default::default()).unwrap().meeting_id;
    assert_eq!(recipient.db().segments(&id, false, false).unwrap().len(), 2);

    // Protected by a password.
    let locked = sender.export_extract_file(e.id, Some("mot de passe sûr")).unwrap();
    assert!(crate::share::read(&locked).is_err());
    let plain = crate::share::unlock(&locked, Some("mot de passe sûr")).unwrap();
    assert_eq!(crate::share::read(&plain).unwrap().meetings[0].segments.len(), 2);
    assert!(sender.export_extract_file(e.id, Some("court")).is_err());

    // Never once the meeting is confidential (its extracts are gone with it).
    sender.set_confidential(ID, true).unwrap();
    assert_eq!(sender.export_extract_file(e.id, None).unwrap_err().to_string(), "extrait introuvable");
}

#[test]
fn extract_errors_are_translated() {
    for fr in [
        "choisissez au moins une phrase pour l'extrait",
        "un extrait a au plus 2000 phrases",
        "réunion confidentielle : pas d'extrait",
        "phrase introuvable dans cette réunion",
        "une phrase dite en aparté ne va jamais dans un extrait",
        "un écho ne va pas dans un extrait",
        "moment marqué introuvable",
        "seul un moment marqué hors aparté peut devenir un extrait",
        "ce moment marqué n'a pas d'heure dans la transcription",
        "aucune phrase transcrite autour de ce moment",
        "extrait introuvable",
        "ce passage n'est plus dans la transcription",
        "titre de l'extrait trop long (plus de 500 caractères)",
    ] {
        let en = crate::i18n_messages::localize("en", fr);
        assert_ne!(en, fr);
        assert!(!en.contains("extrait") && !en.contains("phrase"), "{en}");
    }
}

/// An extract is text only (D-004, #943): even when its meeting's audio is kept on this computer,
/// its `.steno` file holds only the manifest and the meeting's JSON, with no audio in it, and its
/// text exports never point at the recording.
#[test]
fn an_extract_never_carries_the_kept_audio() {
    let core = core();
    let s = atlas(&core);
    let db = core.db();
    assert!(db.keep_meeting_audio(ID).unwrap());
    assert!(db.set_meeting_audio_file(ID, "revue-atlas.m4a", "audio/mp4", 4_000, 180.0, &[]).unwrap());
    let e = core.create_extract(ID, &[s[1].id, s[2].id], None, Some("Dates")).unwrap();

    let bytes = core.export_extract_file(e.id, None).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut names: Vec<String> = (0..zip.len()).map(|i| zip.by_index(i).unwrap().name().unwrap().to_string()).collect();
    names.sort();
    let share_id = &crate::share::read(&bytes).unwrap().meetings[0].share_id;
    assert_eq!(names, ["manifest.json".to_string(), format!("meetings/{share_id}.json")]);
    for i in 0..zip.len() {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut zip.by_index(i).unwrap(), &mut text).unwrap();
        assert!(!text.contains("revue-atlas.m4a") && !text.contains("audio/mp4") && !text.contains("audio"), "{text}");
    }
    for format in ["txt", "markdown"] {
        let out = core.export_extract(e.id, format).unwrap();
        assert!(!out.contains("revue-atlas.m4a") && !out.contains("audio"), "{out}");
    }
}
