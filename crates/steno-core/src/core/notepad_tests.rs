#![cfg(test)]
//! The notepad during the meeting (#944): notes placed on the transcript's timeline, "mark this
//! moment", the user's outline kept in the summary, notes of an aside kept out of everything that
//! leaves the user's own view, a confidential meeting's notes read by the local AI only, and the
//! notes in the exports, search and `.steno` files. Invented data only.

use super::Core;
use crate::Db;
use crate::agents::fake::FakeAgent;
use crate::db::{NewNote, NewSegment};
use crate::events::{CoreEvent, LiveState};
use crate::model::*;
use std::time::Duration;

const ID: &str = "2026-11-24-1000-revue-atlas";
const ASIDE: &str = "Ne pas le dire : Jade quitte l'équipe";

fn core() -> Core {
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut s = core.settings();
    s.profile.language = "fr".into();
    core.save_settings(s).unwrap();
    core
}

fn meeting(id: &str, started_at: &str, status: &str) -> Meeting {
    Meeting {
        id: id.into(),
        title: Some("Revue Atlas".into()),
        title_source: Some("user".into()),
        started_at: started_at.into(),
        ended_at: None,
        status: status.into(),
        confidential: false,
        agent_provider: None,
        agent_session_id: None,
        correlation: None,
        call_app: None,
        project_id: None,
    }
}

fn say(db: &Db, id: &str, ts: &str, t0: f64, speaker: &str, text: &str) {
    db.insert_segment(&NewSegment {
        meeting_id: id.into(),
        ts: ts.into(),
        t0: Some(t0),
        t1: Some(t0 + 4.0),
        channel: if speaker == "Moi" { "me" } else { "them" }.into(),
        speaker: speaker.into(),
        text: text.into(),
        private: false,
        is_echo: false,
    })
    .unwrap();
}

fn note(db: &Db, id: &str, text: &str, kind: &str, at_s: Option<f64>, private: bool) -> Note {
    db.insert_note(&NewNote { meeting_id: id, text, source: "user", kind, at_s, private, ts: None }).unwrap()
}

/// An ended meeting with a short transcript and a notepad: a heading, a list item, a marked moment
/// with a label, a line typed after the meeting, and a line typed during an aside.
fn meeting_with_notes(core: &Core) {
    let db = core.db();
    db.insert_meeting(&meeting(ID, "2026-11-24T10:00:00+01:00", "ended")).unwrap();
    say(db, ID, "2026-11-24T10:00:50+01:00", 50.0, "Eux-1", "Le devis du prestataire arrive vendredi.");
    say(db, ID, "2026-11-24T10:00:58+01:00", 58.0, "Moi", "Il faudra le comparer au budget de mars.");
    say(db, ID, "2026-11-24T10:01:25+01:00", 85.0, "Eux-2", "On décale la mise en production au 12 janvier.");
    note(db, ID, "# Budget", NOTE_TEXT, Some(60.0), false);
    note(db, ID, "- revoir le devis avec Malo", NOTE_TEXT, Some(65.0), false);
    note(db, ID, "", NOTE_MARK, Some(90.0), false);
    note(db, ID, ASIDE, NOTE_TEXT, Some(95.0), true);
    note(db, ID, "Relancer le prestataire", NOTE_TEXT, None, false);
}

/// The live session's state, as it publishes it while listening to `m`.
fn listening(core: &Core, m: &Meeting, aside: bool) {
    *core.inner.live_state.lock().unwrap() = LiveState { state: "listening".into(), meeting: Some(m.clone()), aside, ..Default::default() };
}

fn iso(t: jiff::Timestamp) -> String {
    steno_protocol::iso8601(&t.in_tz("UTC").unwrap())
}

/// A note typed while listening falls where the transcript is: after the last sentence saved, by the
/// time elapsed since it was said. During an aside it stays private. "Mark this moment" needs a
/// meeting being listened to, and a note added after the meeting has no time.
#[test]
fn notes_typed_while_listening_are_placed_on_the_transcript() {
    let core = core();
    let db = core.db();
    let now = jiff::Timestamp::now();
    let ago = |s: i64| iso(now.checked_sub(jiff::SignedDuration::from_secs(s)).unwrap());
    let m = meeting(ID, &ago(300), "live");
    db.insert_meeting(&m).unwrap();
    say(db, ID, &ago(20), 200.0, "Eux-1", "On garde le fournisseur actuel.");
    listening(&core, &m, false);
    let mut events = core.subscribe();

    let n = core.add_note(ID, "## Fournisseur").unwrap();
    let at = n.at_s.unwrap();
    assert!((219.0..=223.0).contains(&at), "200 s on the transcript, said 20 s ago: {at}");
    assert_eq!((n.kind.as_str(), n.private, n.text.as_str()), (NOTE_TEXT, false, "## Fournisseur"));
    assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, CoreEvent::Notes { meeting_id } if meeting_id == ID)));

    let mark = core.mark_moment(None).unwrap();
    assert_eq!((mark.kind.as_str(), mark.text.as_str(), mark.meeting_id.as_str()), (NOTE_MARK, "", ID));
    assert!(mark.at_s.unwrap() >= at);
    core.update_note(mark.id, "Chiffre à vérifier").unwrap();

    listening(&core, &m, true);
    assert!(core.add_note(ID, ASIDE).unwrap().private, "typed during an aside");
    let public: Vec<String> = db.public_notes(ID).unwrap().into_iter().map(|n| n.text).collect();
    assert_eq!(public, ["## Fournisseur", "Chiffre à vérifier"]);
    assert_eq!(db.notes(ID).unwrap().len(), 3, "the user still sees the aside's note");

    // Nothing listened to: no moment to mark, and a note has no time.
    *core.inner.live_state.lock().unwrap() = LiveState::default();
    let err = core.mark_moment(None).unwrap_err().to_string();
    assert_eq!(err, "aucune réunion en cours pour cette note");
    assert!(core.mark_moment(Some(ID)).is_err());
    let after = core.add_note(ID, "Envoyer le compte rendu à Malo").unwrap();
    assert_eq!((after.at_s, after.private), (None, false));
}

/// Before the first sentence, a note's time is the time since the meeting started.
#[test]
fn before_any_sentence_a_note_counts_from_the_start() {
    let core = core();
    let now = jiff::Timestamp::now();
    let m = meeting(ID, &iso(now.checked_sub(jiff::SignedDuration::from_secs(42)).unwrap()), "live");
    core.db().insert_meeting(&m).unwrap();
    listening(&core, &m, false);
    let at = core.add_note(ID, "Ordre du jour").unwrap().at_s.unwrap();
    assert!((41.0..=45.0).contains(&at), "{at}");
}

/// The summary's request has the notes as typed, in the user's outline, each with its time on the
/// transcript, the marked moment and the note added afterwards; never the aside's note. It tells the
/// agent that they weigh more and how to list them under « Mes notes ».
#[tokio::test]
async fn the_summary_follows_the_outline_without_the_aside() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    meeting_with_notes(&core);
    core.db().enqueue_job(JobKind::Report, Some(ID), &serde_json::json!({})).unwrap();
    let jobs = {
        let core = core.clone();
        tokio::spawn(async move { core.run_pending_jobs().await.unwrap() })
    };
    let run = agent.run().await;
    let p = &run.req.prompt;
    assert!(
        p.contains("# Budget (01:00)\n- revoir le devis avec Malo (01:05)\n- ⏱ (01:30) moment marqué\n- Relancer le prestataire\n"),
        "{p}"
    );
    assert!(p.contains("pèsent plus") && p.contains("suit ce plan") && p.contains("Mes notes"), "{p}");
    assert!(!p.contains("Jade"), "the aside's note: {p}");
    run.answer("# Revue Atlas\n\n## En bref\nDevis vendredi.\n\n```json\n{\"decisions\": [], \"actions\": []}\n```");
    tokio::time::timeout(Duration::from_secs(10), jobs).await.unwrap().unwrap();
}

/// A note that contradicts the context is flagged with the meeting's other changes.
#[test]
fn notes_contradicting_the_context_are_flagged() {
    let core = core();
    meeting_with_notes(&core);
    let m = core.db().get_meeting(ID).unwrap().unwrap();
    let ctx = crate::prompts::ReportContext { text: "Mise en production le 5 janvier.".into(), ..Default::default() };
    let notes = core.db().public_notes(ID).unwrap();
    let p = crate::prompts::report(&m, "24 novembre", "[00:50] Eux : …", &notes, &[], &ctx);
    assert!(p.contains("Changements importants") && p.contains("source : note de l'utilisateur"), "{p}");
    // No note: nothing said about notes.
    let p = crate::prompts::report(&m, "24 novembre", "[00:50] Eux : …", &[], &[], &ctx);
    assert!(!p.contains("note de l'utilisateur") && !p.contains("pèsent plus"), "{p}");
}

/// D-001: a confidential meeting's notes go with its summary to the local AI only. The cloud agent
/// of the settings gets nothing (here the local AI is not installed, so the summary fails).
#[tokio::test]
async fn a_confidential_meetings_notes_reach_only_the_local_ai() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    meeting_with_notes(&core);
    core.set_confidential(ID, true).unwrap();
    let m = core.db().get_meeting(ID).unwrap().unwrap();
    assert_eq!(crate::report::origin(&core.inner, &m).unwrap().agent, crate::local_model::AGENT_ID);
    core.db().enqueue_job(JobKind::Report, Some(ID), &serde_json::json!({})).unwrap();
    tokio::time::timeout(Duration::from_secs(10), core.run_pending_jobs()).await.unwrap().unwrap();
    assert_eq!(agent.pending(), 0, "nothing reached the cloud agent");
    // Nor a recap or a question: a confidential meeting makes no other AI call.
    assert!(core.db().public_notes(ID).unwrap().iter().any(|n| n.text == "# Budget"));
}

/// The Markdown export lists the notes as typed (headings under the section's), each with the passage
/// it relates to, and leaves out the aside's note.
#[test]
fn the_markdown_export_has_the_notes_and_their_passage() {
    let core = core();
    meeting_with_notes(&core);
    let md = core.export_meeting_as(ID, "markdown").unwrap();
    let notes = md.split("## Notes prises pendant la réunion").nth(1).unwrap_or_else(|| panic!("{md}"));
    let notes = notes.split("\n---\n").next().unwrap();
    assert!(notes.contains("### Budget (01:00)\n  > [00:50] Intervenant 1 : Le devis du prestataire arrive vendredi.\n  > [00:58] Moi : Il faudra le comparer au budget de mars.\n"), "{notes}");
    assert!(notes.contains("- revoir le devis avec Malo (01:05)\n"), "{notes}");
    assert!(
        notes.contains("- ⏱ (01:30) Moment marqué\n  > [01:25] Intervenant 2 : On décale la mise en production au 12 janvier.\n"),
        "{notes}"
    );
    assert!(notes.contains("- Relancer le prestataire\n"), "{notes}");
    assert!(!md.contains("Jade"), "{md}");
    // In English, the section's heading too.
    let mut s = core.settings();
    s.profile.language = "en".into();
    core.save_settings(s).unwrap();
    let md = core.export_meeting_as(ID, "markdown").unwrap();
    assert!(md.contains("## Notes taken during the meeting") && md.contains("Marked moment"), "{md}");
}

/// The note-vault automatic export goes through the same filter: the notes, never an aside's.
#[test]
fn the_vault_export_has_the_notes_but_not_the_asides() {
    let core = core();
    meeting_with_notes(&core);
    let dir = tempfile::tempdir().unwrap();
    let style = crate::export::AutoExportStyle { vault: true, wikilinks: true, me: Some("Alex Martin".into()) };
    let path = crate::export::auto_export_as(core.db(), ID, dir.path(), "fr", &style).unwrap().unwrap();
    let md = std::fs::read_to_string(path).unwrap();
    assert!(md.contains("## Notes prises pendant la réunion") && md.contains("### Budget (01:00)"), "{md}");
    assert!(md.contains("- revoir le devis avec Malo (01:05)"), "{md}");
    assert!(!md.contains("Jade"), "{md}");
}

/// Search finds the notes, never one typed during an aside; the public search (MCP) never a
/// confidential meeting's.
#[test]
fn search_finds_the_notes_but_not_the_asides() {
    let core = core();
    meeting_with_notes(&core);
    let db = core.db();
    let hits = db.search("Malo", 20).unwrap();
    assert!(hits.iter().any(|h| h.kind == "note" && h.meeting_id == ID && h.snippet.contains("Malo")), "{hits:?}");
    assert!(db.search("Jade", 20).unwrap().is_empty(), "the aside's note");
    let listed = db.list_meetings(&MeetingFilter { query: Some("prestataire Relancer".into()), ..Default::default() }).unwrap();
    assert_eq!(listed.len(), 1);
    core.set_confidential(ID, true).unwrap();
    assert!(db.search_public("Malo", 20).unwrap().is_empty());
    assert!(!db.search("Malo", 20).unwrap().is_empty(), "the user still finds it");
    // A note changed or deleted is searched as it is now.
    let n = db.notes(ID).unwrap().into_iter().find(|n| n.text.contains("Malo")).unwrap();
    core.update_note(n.id, "- revoir le devis avec Inès").unwrap();
    assert!(db.search("Malo", 20).unwrap().is_empty());
    core.delete_note(n.id).unwrap();
    assert!(db.search("Inès", 20).unwrap().is_empty());
}

/// A `.steno` file carries the notes with the transcript only, never the aside's; the recipient gets
/// them as shared notes, and a newer export replaces them without touching the recipient's own.
#[test]
fn a_steno_file_carries_the_notes_with_the_transcript() {
    let sender = core();
    meeting_with_notes(&sender);
    let without = crate::share::read(&sender.export_meeting_file(ID, false, None).unwrap()).unwrap();
    assert!(without.meetings[0].notes.is_empty());
    let bytes = sender.export_meeting_file(ID, true, None).unwrap();
    let file = crate::share::read(&bytes).unwrap();
    let texts: Vec<(&str, &str, Option<f64>)> = file.meetings[0].notes.iter().map(|n| (n.kind.as_str(), n.text.as_str(), n.at_s)).collect();
    assert_eq!(
        texts,
        [
            ("text", "# Budget", Some(60.0)),
            ("text", "- revoir le devis avec Malo", Some(65.0)),
            ("mark", "", Some(90.0)),
            ("text", "Relancer le prestataire", None)
        ]
    );

    let recipient = core();
    let id = recipient.import_meeting_file(&bytes, None, &Default::default()).unwrap().meeting_id;
    let notes = recipient.db().notes(&id).unwrap();
    assert_eq!(notes.len(), 4);
    assert!(notes.iter().all(|n| n.source == "shared" && !n.private));
    assert_eq!(notes[2].kind, NOTE_MARK);
    recipient.add_note(&id, "Ma propre note").unwrap();
    // A newer export: its notes replace the file's, the recipient's own note stays.
    sender.update_note(sender.db().notes(ID).unwrap()[0].id, "# Budget 2027").unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    let newer = sender.export_meeting_file(ID, true, None).unwrap();
    let options = crate::share::ImportOptions { update: true, ..Default::default() };
    recipient.import_meeting_file(&newer, None, &options).unwrap();
    let texts: Vec<String> = recipient.db().notes(&id).unwrap().into_iter().map(|n| n.text).collect();
    assert!(texts.contains(&"# Budget 2027".to_string()) && texts.contains(&"Ma propre note".to_string()), "{texts:?}");
    assert_eq!(texts.len(), 5, "{texts:?}");
}

/// A file's notes are checked: a negative time is refused.
#[test]
fn a_file_with_a_bad_note_time_is_refused() {
    let sender = core();
    meeting_with_notes(&sender);
    let bytes = sender.export_meeting_file(ID, true, None).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let entries: Vec<(String, String)> = (0..archive.len())
        .map(|i| {
            let mut f = archive.by_index(i).unwrap();
            let mut text = String::new();
            std::io::Read::read_to_string(&mut f, &mut text).unwrap();
            (f.name().unwrap().to_string(), text)
        })
        .collect();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in entries {
        let text = if name.starts_with("meetings/") { text.replace("\"at_s\":60.0", "\"at_s\":-1.0") } else { text };
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut zip, text.as_bytes()).unwrap();
    }
    let bad = zip.finish().unwrap().into_inner();
    let err = crate::share::read(&bad).unwrap_err().to_string();
    assert!(err.contains("notes"), "{err}");
}
