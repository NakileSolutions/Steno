//! `.steno` files: round trips between two installs, and files that must be refused.

use super::*;
use crate::core::Core;
use crate::db::{Db, NewSegment};
use crate::model::{NewAction, ProjectSettings, ReplacedDecision, ReportRef};
use crate::planning::Participant;
use std::io::{Read as _, Write as _};

pub(super) const ID: &str = "2026-11-24-1000-revue-nova";

pub(super) fn core() -> Core {
    Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap()
}

/// A core whose profile has this name, with its texts in French.
pub(super) fn core_of(name: &str) -> Core {
    let core = core();
    let mut s = core.settings();
    s.profile.name = name.into();
    s.profile.language = "fr".into();
    core.save_settings(s).unwrap();
    core
}

pub(super) fn meeting(id: &str, title: &str, status: &str) -> Meeting {
    Meeting {
        id: id.into(),
        title: Some(title.into()),
        title_source: Some("calendar".into()),
        started_at: "2026-11-24T10:00:00+01:00".into(),
        ended_at: Some("2026-11-24T10:45:00+01:00".into()),
        status: status.into(),
        confidential: false,
        agent_provider: None,
        agent_session_id: None,
        correlation: Some(crate::model::CorrelationMode::OnDemand),
        call_app: Some("teams".into()),
        project_id: None,
    }
}

pub(super) fn say(db: &Db, id: &str, channel: &str, speaker: &str, t0: f64, text: &str) -> i64 {
    db.insert_segment(&NewSegment {
        meeting_id: id.into(),
        ts: format!("2026-11-24T10:00:{:02}+01:00", t0.trunc()),
        t0: Some(t0),
        t1: Some(t0 + 2.0),
        channel: channel.into(),
        speaker: speaker.into(),
        text: text.into(),
        private: false,
        is_echo: false,
    })
    .unwrap()
    .id
}

/// A finished meeting with public, private and echoed sentences, the user's voice (`Moi`), a renamed
/// speaker and another one, a summary, a decision replaced by a later meeting and one that stands,
/// an action of the user's that is done and another one, and participants with their emails.
pub(super) fn sample(core: &Core) {
    let db = core.db();
    db.insert_meeting(&meeting(ID, "Revue Nova", "done")).unwrap();
    say(db, ID, "me", "Moi", 1.0, "Bonjour à tous, on fait le point sur la migration du catalogue.");
    say(db, ID, "them", "Eux-1", 4.0, "La migration du catalogue est terminée depuis lundi.");
    say(db, ID, "them", "Eux-2", 8.0, "Il reste les tests de charge.");
    let aside = say(db, ID, "me", "Moi", 12.0, "Note pour moi : relancer le budget confidentiel.");
    db.with(|c| c.execute("UPDATE segments SET private=1 WHERE id=?1", [aside])).unwrap();
    let echo = say(db, ID, "them", "Eux-1", 13.0, "Écho de la salle voisine.");
    db.mark_echo(echo).unwrap();
    say(db, ID, "me", "Moi", 15.0, "Parfait, on garde la sortie au 15 décembre.");
    db.rename_speaker(ID, "Eux-1", "Inès").unwrap();
    db.save_report(ID, "# Revue Nova\n\n## En bref\nMigration du catalogue terminée.", Some("fake"), Some("fake-model"), false).unwrap();
    db.replace_decisions_actions(
        ID,
        &["Garder PostgreSQL".into(), "Sortie le 15 décembre".into()],
        &[
            NewAction { owner: Some(" moi ".into()), text: "Préparer les tests de charge".into(), due: Some("2026-12-01".into()) },
            NewAction { owner: Some("Inès".into()), text: "Publier la note de migration".into(), ..Default::default() },
        ],
    )
    .unwrap();
    let done = db.actions(ID).unwrap().into_iter().find(|a| a.text == "Préparer les tests de charge").unwrap();
    db.set_action_status(done.id, "done").unwrap();
    db.set_participants(
        ID,
        &[
            Participant { name: "Inès Garnier".into(), email: Some("ines.garnier@example.test".into()), source: "calendar".into() },
            Participant { name: "Hugo Petit".into(), email: Some("hugo@example.test".into()), source: "manual".into() },
        ],
    )
    .unwrap();
    // A later meeting replaces « Garder PostgreSQL ».
    let mut later = meeting("2026-11-26-1000-revue-nova", "Revue Nova", "done");
    later.started_at = "2026-11-26T10:00:00+01:00".into();
    db.insert_meeting(&later).unwrap();
    let replaced = db.decisions(ID).unwrap().into_iter().find(|d| d.text == "Garder PostgreSQL").unwrap();
    db.set_replaced_decisions(&later.id, &[ReplacedDecision { id: replaced.id, by: "Passer à SQLite".into() }]).unwrap();
}

/// Every entry of a zip, as text.
pub(super) fn unzip(bytes: &[u8]) -> Vec<(String, String)> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut f = zip.by_index(i).unwrap();
            let mut text = String::new();
            f.read_to_string(&mut text).unwrap();
            (f.name().unwrap().to_string(), text)
        })
        .collect()
}

pub(super) fn zip_of(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        zip.start_file(*name, options).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// The file with each JSON entry changed by `edit(name, json)`.
pub(super) fn edited(bytes: &[u8], edit: impl Fn(&str, &mut serde_json::Value)) -> Vec<u8> {
    let entries: Vec<(String, Vec<u8>)> = unzip(bytes)
        .into_iter()
        .map(|(name, text)| {
            let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
            edit(&name, &mut json);
            (name, serde_json::to_vec(&json).unwrap())
        })
        .collect();
    zip_of(&entries.iter().map(|(n, d)| (n.as_str(), d.clone())).collect::<Vec<_>>())
}

/// The file, written at `at` (`exported_at`).
pub(super) fn written_at(bytes: &[u8], at: &str) -> Vec<u8> {
    edited(bytes, |name, json| {
        if name == "manifest.json" {
            json["exported_at"] = at.into();
        }
    })
}

/// A valid file holding one small meeting.
fn small_file() -> Vec<u8> {
    let core = core_of("Camille Durand");
    core.db().insert_meeting(&meeting(ID, "Revue Nova", "done")).unwrap();
    say(core.db(), ID, "them", "Eux-1", 1.0, "Bonjour.");
    core.export_meeting_file(ID, true, None).unwrap()
}

pub(super) fn error(r: Result<impl std::fmt::Debug>) -> String {
    format!("{:#}", r.unwrap_err())
}

pub(super) fn count(db: &Db, table: &str) -> i64 {
    db.with(|c| c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))).unwrap()
}

/// Adds a reference to the meeting's summary, as a correlation does.
fn add_ref(db: &Db, meeting: &str, r: &ReportRef) {
    db.with(|c| {
        c.execute(
            "INSERT INTO report_refs (meeting_id, kind, ref, title, url, verified, note) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            rusqlite::params![meeting, r.kind, r.reference, r.title, r.url, r.verified, r.note],
        )
    })
    .unwrap();
}

/// A ticket reference with an https link.
fn ticket(key: &str) -> ReportRef {
    ReportRef {
        kind: "ticket".into(),
        reference: key.into(),
        url: Some(format!("https://tickets.example.test/{key}")),
        verified: true,
        ..Default::default()
    }
}

/// Sets the check of the meeting's action that has this text: (status, evidence, url, checked_at).
fn set_check(db: &Db, meeting: &str, text: &str, (status, evidence, url, at): (&str, &str, Option<&str>, &str)) {
    let n = db
        .with(|c| {
            c.execute(
                "UPDATE actions SET check_status=?3, check_evidence=?4, check_url=?5, checked_at=?6 WHERE meeting_id=?1 AND text=?2",
                rusqlite::params![meeting, text, status, evidence, url, at],
            )
        })
        .unwrap();
    assert_eq!(n, 1, "{text}");
}

/// The instant of an RFC 3339 time.
fn instant(t: &str) -> jiff::Timestamp {
    steno_protocol::parse_rfc3339(t).unwrap().timestamp()
}

#[test]
fn meeting_round_trip_between_two_installs() {
    let sender = core_of("Camille Durand");
    sample(&sender);
    let bytes = sender.export_meeting_file(ID, true, None).unwrap();
    assert!(bytes.starts_with(b"PK"), "a zip archive");
    let entries = unzip(&bytes);
    let manifest: Manifest = serde_json::from_str(&entries[0].1).unwrap();
    assert_eq!(entries[0].0, "manifest.json");
    assert_eq!((manifest.format.as_str(), manifest.version, manifest.kind.as_str()), ("steno", 1, "meeting"));
    assert_eq!((manifest.sender.as_deref(), manifest.transcript), (Some("Camille Durand"), true));
    assert!(manifest.exported_at.ends_with('Z'), "{}", manifest.exported_at);
    assert_eq!(manifest.app_version, env!("CARGO_PKG_VERSION"));
    let share_id = manifest.meetings[0].clone();
    assert_eq!(entries[1].0, format!("meetings/{share_id}.json"));
    assert!(uuid::Uuid::parse_str(&share_id).is_ok());
    // Nothing private: neither the aside, nor the echo, nor an email, nor the notes' or audio's
    // existence.
    let all: String = entries.iter().map(|(_, t)| t.as_str()).collect();
    assert!(!all.contains("budget confidentiel") && !all.contains("salle voisine"), "{all}");
    assert!(!all.contains('@') && !all.contains("example.test"), "{all}");
    assert!(!all.contains("Garder PostgreSQL"), "replaced decision left out");
    // The meeting keeps its share id: a second export is the same meeting.
    let again = unzip(&sender.export_meeting_file(ID, true, None).unwrap());
    assert_eq!(serde_json::from_str::<Manifest>(&again[0].1).unwrap().meetings, std::slice::from_ref(&share_id));
    let own = sender.db().share_row(&share_id).unwrap().unwrap();
    assert_eq!((own.meeting_id.as_str(), own.imported_at.as_deref()), (ID, None));

    let recipient = core_of("Hugo Petit");
    let preview = recipient.inspect_meeting_file(&bytes, None).unwrap();
    assert_eq!((preview.sender.as_deref(), preview.transcript, preview.existing.as_ref()), (Some("Camille Durand"), true, None));
    assert_eq!((preview.meetings[0].segments, preview.meetings[0].decisions, preview.meetings[0].actions), (4, 1, 2));
    assert_eq!(count(recipient.db(), "meetings"), 0, "inspecting writes nothing");
    let mut events = recipient.subscribe();
    let outcome = recipient.import_meeting_file(&bytes, None, &ImportOptions::default()).unwrap();
    assert_eq!(outcome.status, ImportStatus::Created);
    assert!(matches!(events.try_recv(), Ok(crate::events::CoreEvent::MeetingsChanged)));
    let id = outcome.meeting_id;
    assert!(id.ends_with("-revue-nova") && crate::paths::valid_meeting_id(&id), "{id}");
    let d = recipient.db().meeting_detail(&id).unwrap().unwrap();
    assert_eq!(
        (d.meeting.title.as_deref(), d.meeting.title_source.as_deref(), d.meeting.status.as_str(), d.meeting.confidential),
        (Some("Revue Nova"), Some("user"), "done", false)
    );
    assert_eq!((d.meeting.call_app.as_deref(), d.meeting.project_id), (Some("teams"), None));
    let start = steno_protocol::parse_rfc3339(&d.meeting.started_at).unwrap();
    assert_eq!(start.timestamp(), steno_protocol::parse_rfc3339("2026-11-24T10:00:00+01:00").unwrap().timestamp());
    // Public sentences only, all of the call; the user's voice under their name, renames applied, other labels kept.
    let segs = recipient.db().segments(&id, true, true).unwrap();
    let said: Vec<(&str, &str)> = segs.iter().map(|s| (s.speaker.as_str(), s.text.as_str())).collect();
    assert_eq!(
        said,
        [
            ("Camille Durand", "Bonjour à tous, on fait le point sur la migration du catalogue."),
            ("Inès", "La migration du catalogue est terminée depuis lundi."),
            ("Eux-2", "Il reste les tests de charge."),
            ("Camille Durand", "Parfait, on garde la sortie au 15 décembre."),
        ]
    );
    assert!(segs.iter().all(|s| s.channel == "them" && !s.private && !s.is_echo));
    assert_eq!(segs.iter().map(|s| s.seq).collect::<Vec<_>>(), [1, 2, 3, 4]);
    let report = d.report.unwrap();
    assert_eq!(report.markdown, "# Revue Nova\n\n## En bref\nMigration du catalogue terminée.");
    assert_eq!(
        (report.provider.as_deref(), report.model.as_deref(), report.correlated, report.version),
        (Some("fake"), Some("fake-model"), false, 1)
    );
    assert_eq!(d.decisions.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), ["Sortie le 15 décembre"]);
    let actions: Vec<(Option<&str>, &str, Option<&str>, &str)> =
        d.actions.iter().map(|a| (a.owner.as_deref(), a.text.as_str(), a.due.as_deref(), a.status.as_str())).collect();
    assert_eq!(
        actions,
        [
            (Some("Camille Durand"), "Préparer les tests de charge", Some("2026-12-01"), "done"),
            (Some("Inès"), "Publier la note de migration", None, "open"),
        ]
    );
    let people = recipient.db().participants(&id).unwrap();
    assert_eq!(
        people.iter().map(|p| (p.name.as_str(), p.email.as_deref(), p.source.as_str())).collect::<Vec<_>>(),
        [("Inès Garnier", None, "manual"), ("Hugo Petit", None, "manual")]
    );
    let import = d.import.unwrap();
    assert_eq!((import.from.as_deref(), import.exported_at.as_str()), (Some("Camille Durand"), manifest.exported_at.as_str()));
    assert!(!import.imported_at.is_empty());
    let row = recipient.db().share_row(&share_id).unwrap().unwrap();
    assert_eq!(row.meeting_id, id);
    // Searchable as any other meeting: its transcript and its summary.
    let hits = recipient.db().search("catalogue", 10).unwrap();
    assert!(hits.iter().any(|h| h.meeting_id == id && h.kind == "segment"), "{hits:?}");
    assert!(hits.iter().any(|h| h.meeting_id == id && h.kind == "report"), "{hits:?}");
    // Nothing queued: no AI call.
    assert_eq!(count(recipient.db(), "jobs"), 0);
}

/// Without a profile name, the user's voice and actions are « Expéditeur » and the file names no
/// sender.
#[test]
fn sender_without_a_name() {
    let sender = core_of("  ");
    sample(&sender);
    let bytes = sender.export_meeting_file(ID, true, None).unwrap();
    let file = read(&bytes).unwrap();
    assert_eq!(file.manifest.sender, None);
    let m = &file.meetings[0];
    assert_eq!(m.segments[0].speaker, "Expéditeur");
    assert_eq!(m.actions[0].owner.as_deref(), Some("Expéditeur"));
    let recipient = core();
    let id = recipient.import_meeting_file(&bytes, None, &ImportOptions::default()).unwrap().meeting_id;
    assert_eq!(recipient.db().meeting_detail(&id).unwrap().unwrap().import.unwrap().from, None);
}

/// A decision replaced in a confidential meeting still stands, as if that meeting did not exist.
#[test]
fn decision_replaced_in_a_confidential_meeting_still_stands() {
    let sender = core_of("Camille Durand");
    sample(&sender);
    sender.set_confidential("2026-11-26-1000-revue-nova", true).unwrap();
    let file = read(&sender.export_meeting_file(ID, false, None).unwrap()).unwrap();
    let decisions: Vec<&str> = file.meetings[0].decisions.iter().map(|d| d.text.as_str()).collect();
    assert_eq!(decisions, ["Garder PostgreSQL", "Sortie le 15 décembre"]);
}

#[test]
fn export_without_transcript() {
    let sender = core_of("Camille Durand");
    sample(&sender);
    let bytes = sender.export_meeting_file(ID, false, None).unwrap();
    let entries = unzip(&bytes);
    let manifest: Manifest = serde_json::from_str(&entries[0].1).unwrap();
    assert!(!manifest.transcript);
    let json: serde_json::Value = serde_json::from_str(&entries[1].1).unwrap();
    assert!(json.get("segments").is_none(), "{json}");
    assert!(!entries[1].1.contains("migration du catalogue est terminée"));
    let recipient = core();
    let id = recipient.import_meeting_file(&bytes, None, &ImportOptions::default()).unwrap().meeting_id;
    assert!(recipient.db().segments(&id, true, true).unwrap().is_empty());
    let d = recipient.db().meeting_detail(&id).unwrap().unwrap();
    assert!(d.report.is_some());
    assert_eq!(d.actions.len(), 2);
}

#[test]
fn confidential_planned_and_live_meetings_are_not_shared() {
    let core = core_of("Camille Durand");
    sample(&core);
    core.set_confidential(ID, true).unwrap();
    assert_eq!(error(core.export_meeting_file(ID, true, None)), "réunion confidentielle : partage impossible");
    let mut live = meeting("2026-11-24-1100-daily", "Daily", "live");
    live.started_at = "2026-11-24T11:00:00+01:00".into();
    core.db().insert_meeting(&live).unwrap();
    assert_eq!(error(core.export_meeting_file(&live.id, true, None)), "la réunion est encore en cours");
    let planned = meeting("2026-11-30-1000-atelier", "Atelier", "planned");
    core.db().insert_meeting(&planned).unwrap();
    assert_eq!(error(core.export_meeting_file(&planned.id, true, None)), "cette réunion n'a pas encore eu lieu");
    // A meeting of a confidential project is confidential.
    let p = core.create_project("Ressources humaines").unwrap().project.id;
    core.set_project_settings(p, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    let mut hr = meeting("2026-11-25-1000-point-rh", "Point RH", "done");
    hr.project_id = Some(p);
    core.db().insert_meeting(&hr).unwrap();
    assert!(error(core.export_meeting_file(&hr.id, true, None)).contains("confidentielle"));
    assert_eq!(count(core.db(), "meeting_shares"), 0, "refused before any share id is given");
    assert_eq!(error(core.export_meeting_file("absente", true, None)), "réunion introuvable");
    // The message is translated.
    assert_eq!(
        crate::i18n_messages::localize("en", &error(core.export_meeting_file(ID, true, None))),
        "confidential meeting: it cannot be shared"
    );
}

#[test]
fn import_into_a_project() {
    let sender = core_of("Camille Durand");
    sample(&sender);
    let bytes = sender.export_meeting_file(ID, true, None).unwrap();

    let recipient = core();
    let secret = recipient.create_project("Comité de direction").unwrap().project.id;
    recipient.set_project_settings(secret, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    let out = recipient.import_meeting_file(&bytes, None, &ImportOptions { project_id: Some(secret), ..Default::default() }).unwrap();
    let m = recipient.db().get_meeting(&out.meeting_id).unwrap().unwrap();
    assert_eq!((m.project_id, m.confidential), (Some(secret), true));

    // Asked confidential, without a project.
    let other = core();
    let out = other.import_meeting_file(&bytes, None, &ImportOptions { confidential: true, ..Default::default() }).unwrap();
    assert!(other.db().get_meeting(&out.meeting_id).unwrap().unwrap().confidential);

    // A title with an excluded word (Settings → Privacy) is confidential too.
    let careful = core();
    let mut s = careful.settings();
    s.privacy.excluded_titles = vec!["nova".into()];
    careful.save_settings(s).unwrap();
    let out = careful.import_meeting_file(&bytes, None, &ImportOptions::default()).unwrap();
    assert!(careful.db().get_meeting(&out.meeting_id).unwrap().unwrap().confidential);

    // An unknown or archived project: refused, nothing written.
    let strict = core_of("Hugo Petit");
    assert_eq!(
        error(strict.import_meeting_file(&bytes, None, &ImportOptions { project_id: Some(42), ..Default::default() })),
        "projet introuvable"
    );
    let old = strict.create_project("Ancien projet").unwrap().project.id;
    strict.set_project_archived(old, true).unwrap();
    assert_eq!(
        error(strict.import_meeting_file(&bytes, None, &ImportOptions { project_id: Some(old), ..Default::default() })),
        "ce projet est archivé"
    );
    for table in ["meetings", "segments", "reports", "decisions", "actions", "meeting_participants", "meeting_shares"] {
        assert_eq!(count(strict.db(), table), 0, "{table}");
    }
}

#[test]
fn same_file_twice_then_a_newer_export() {
    let sender = core_of("Camille Durand");
    sample(&sender);
    let first = written_at(&sender.export_meeting_file(ID, true, None).unwrap(), "2020-01-01T12:00:00Z");
    let recipient = core_of("Hugo Petit");
    let id = recipient.import_meeting_file(&first, None, &ImportOptions::default()).unwrap().meeting_id;
    let again = recipient.import_meeting_file(&first, None, &ImportOptions { update: true, ..Default::default() }).unwrap();
    assert_eq!((again.meeting_id.as_str(), again.status), (id.as_str(), ImportStatus::Existing));
    assert_eq!((count(recipient.db(), "meetings"), count(recipient.db(), "segments"), count(recipient.db(), "report_versions")), (1, 4, 1));
    assert_eq!(
        recipient.inspect_meeting_file(&first, None).unwrap().existing,
        Some(ExistingMeeting { meeting_id: id.clone(), newer: false, from: Some("Camille Durand".into()), merged: false })
    );

    // The recipient renames it, puts it in a project and closes an action.
    recipient.rename_meeting(&id, "Revue Nova (reçue)").unwrap();
    let p = recipient.create_project("Nova").unwrap().project.id;
    recipient.set_meeting_project(&id, Some(p)).unwrap();
    let note = recipient.db().actions(&id).unwrap().into_iter().find(|a| a.text == "Publier la note de migration").unwrap();
    recipient.db().set_action_status(note.id, "done").unwrap();

    // The sender writes the summary again and adds to the transcript.
    sender.db().save_report(ID, "# Revue Nova\n\n## En bref\nTests de charge planifiés.", Some("fake"), Some("fake-model"), false).unwrap();
    sender
        .db()
        .replace_decisions_actions(
            ID,
            &["Sortie le 15 décembre".into(), "Tests de charge le 10 décembre".into()],
            &[
                NewAction { owner: Some("Inès".into()), text: "Publier la note de migration".into(), ..Default::default() },
                NewAction { text: "Réserver la salle".into(), ..Default::default() },
            ],
        )
        .unwrap();
    say(sender.db(), ID, "them", "Eux-2", 20.0, "Je réserve la salle pour les tests.");
    // Signed with another name: a name proves nothing, the preview shows both before the user
    // chooses to update.
    let newer = edited(&written_at(&sender.export_meeting_file(ID, true, None).unwrap(), "2020-01-02T08:00:00.250Z"), |name, json| {
        if name == "manifest.json" {
            json["sender"] = "C. Durand".into();
        }
    });
    let preview = recipient.inspect_meeting_file(&newer, None).unwrap();
    assert_eq!(preview.sender.as_deref(), Some("C. Durand"));
    assert_eq!(
        preview.existing,
        Some(ExistingMeeting { meeting_id: id.clone(), newer: true, from: Some("Camille Durand".into()), merged: false })
    );

    let kept = recipient.import_meeting_file(&newer, None, &ImportOptions::default()).unwrap();
    assert_eq!(kept.status, ImportStatus::Existing, "not without `update`");
    assert_eq!(recipient.db().get_report(&id).unwrap().unwrap().version, 1);

    let updated = recipient.import_meeting_file(&newer, None, &ImportOptions { update: true, ..Default::default() }).unwrap();
    assert_eq!((updated.meeting_id.as_str(), updated.status), (id.as_str(), ImportStatus::Updated));
    let d = recipient.db().meeting_detail(&id).unwrap().unwrap();
    assert_eq!((d.meeting.title.as_deref(), d.meeting.project_id, d.meeting.confidential), (Some("Revue Nova (reçue)"), Some(p), false));
    let report = d.report.unwrap();
    assert_eq!((report.version, report.markdown.contains("Tests de charge planifiés")), (2, true));
    assert_eq!(
        d.decisions.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(),
        ["Sortie le 15 décembre", "Tests de charge le 10 décembre"]
    );
    let actions: Vec<(&str, &str)> = d.actions.iter().map(|a| (a.text.as_str(), a.status.as_str())).collect();
    assert_eq!(actions, [("Publier la note de migration", "done"), ("Réserver la salle", "open")], "done by the recipient: still done");
    let segs = recipient.db().segments(&id, true, true).unwrap();
    assert_eq!(segs.len(), 5);
    assert_eq!(segs.last().map(|s| s.text.as_str()), Some("Je réserve la salle pour les tests."));
    let import = d.import.unwrap();
    assert_eq!((import.exported_at.as_str(), import.from.as_deref()), ("2020-01-02T08:00:00.25Z", Some("C. Durand")));
    assert_eq!(recipient.inspect_meeting_file(&newer, None).unwrap().existing.unwrap().from.as_deref(), Some("C. Durand"));
    assert_eq!(count(recipient.db(), "meetings"), 1);
    // Imported again: nothing newer any more.
    let last = recipient.import_meeting_file(&newer, None, &ImportOptions { update: true, ..Default::default() }).unwrap();
    assert_eq!(last.status, ImportStatus::Existing);
    assert_eq!(recipient.db().get_report(&id).unwrap().unwrap().version, 2);
    // An older file never replaces a newer one.
    assert!(!recipient.inspect_meeting_file(&first, None).unwrap().existing.unwrap().newer);

    // The sender's own meeting is never replaced by a file of it.
    let own = sender.inspect_meeting_file(&newer, None).unwrap().existing.unwrap();
    assert_eq!(own, ExistingMeeting { meeting_id: ID.into(), newer: false, from: None, merged: false });
    let back = sender.import_meeting_file(&newer, None, &ImportOptions { update: true, ..Default::default() }).unwrap();
    assert_eq!((back.meeting_id.as_str(), back.status), (ID, ImportStatus::Existing));

    // An export of the imported meeting keeps the share id of the file it came from.
    let forwarded = read(&recipient.export_meeting_file(&id, false, None).unwrap()).unwrap();
    assert_eq!(forwarded.manifest.meetings, read(&newer).unwrap().manifest.meetings);
}

#[test]
fn hostile_files_are_refused() {
    let valid = small_file();
    assert!(read(&valid).is_ok());
    // Entries the manifest does not list are never read.
    let mut extra: Vec<(String, Vec<u8>)> = unzip(&valid).into_iter().map(|(n, t)| (n, t.into_bytes())).collect();
    extra.push(("meetings/unlisted.json".into(), b"not json".to_vec()));
    extra.push(("scripts/run.sh".into(), b"#!/bin/sh\n".to_vec()));
    let extra = zip_of(&extra.iter().map(|(n, d)| (n.as_str(), d.clone())).collect::<Vec<_>>());
    assert_eq!(read(&extra).unwrap(), read(&valid).unwrap());
    let manifest = |edit: &dyn Fn(&mut serde_json::Value)| {
        edited(&valid, |name, json| {
            if name == "manifest.json" {
                edit(json);
            }
        })
    };
    let not_steno = "ce fichier n'est pas un fichier Sténo";
    assert_eq!(error(read(b"PK not really a zip")), not_steno);
    assert_eq!(error(read(&[])), not_steno);
    assert_eq!(error(read(&zip_of(&[("readme.txt", b"hello".to_vec())]))), not_steno);
    assert_eq!(error(read(&zip_of(&[("manifest.json", b"{\"format\": \"other\"}".to_vec())]))), not_steno);
    assert_eq!(error(read(&zip_of(&[("manifest.json", b"not json".to_vec())]))), not_steno);
    assert_eq!(error(read(&manifest(&|m| m["version"] = 0.into()))), not_steno);
    assert_eq!(
        error(read(&manifest(&|m| m["version"] = 2.into()))),
        "ce fichier vient d'une version plus récente de Sténo : mettez Sténo à jour"
    );
    assert_eq!(
        crate::i18n_messages::localize("en", &error(read(&manifest(&|m| m["version"] = 2.into())))),
        "this file was made by a newer version of Sténo: update Sténo"
    );
    // Kinds this version does not know (a later one may add some): refused as such.
    for kind in ["folder", "Meeting", ""] {
        assert_eq!(
            error(read(&manifest(&|m| m["kind"] = kind.into()))),
            "ce type de fichier Sténo n'est pas encore pris en charge",
            "{kind}"
        );
    }
    let missing = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        error(read(&manifest(&|m| m["meetings"] = serde_json::json!([missing])))),
        format!("fichier Sténo invalide : réunion {missing} absente")
    );
    assert_eq!(
        error(read(&manifest(&|m| m["meetings"] = serde_json::json!(["../../etc/passwd"])))),
        "fichier Sténo invalide : identifiant de partage invalide"
    );
    assert_eq!(
        crate::i18n_messages::localize("en", &error(read(&manifest(&|m| m["meetings"] = serde_json::json!(["x"]))))),
        "invalid Sténo file: invalid share identifier"
    );
    assert_eq!(
        error(read(&manifest(&|m| m["meetings"] = serde_json::json!([])))),
        "fichier Sténo invalide : un fichier de réunion contient une seule réunion"
    );
    assert_eq!(error(read(&manifest(&|m| m["exported_at"] = "hier".into()))), "fichier Sténo invalide : date invalide dans exported_at");
    // Raw size.
    assert_eq!(error(read(&vec![0; MAX_FILE_BYTES + 1])), "fichier Sténo trop volumineux (plus de 32 Mo)");
    // Too many entries.
    let many: Vec<(String, Vec<u8>)> = (0..=MAX_ENTRIES).map(|i| (format!("x/{i}"), vec![])).collect();
    assert_eq!(
        error(read(&zip_of(&many.iter().map(|(n, d)| (n.as_str(), d.clone())).collect::<Vec<_>>()))),
        format!("fichier Sténo trop complexe ({} fichiers internes)", MAX_ENTRIES + 1)
    );
}

#[test]
fn meeting_fields_are_checked_and_cleaned() {
    let valid = small_file();
    let meeting = |edit: &dyn Fn(&mut serde_json::Value)| {
        edited(&valid, |name, json| {
            if name.starts_with("meetings/") {
                edit(json);
            }
        })
    };
    // Single-line fields: no line break, no control character, trimmed; unknown fields ignored.
    let file = read(&meeting(&|m| {
        m["title"] = " Revue\nNova\r\n\t\u{7}Q4 ".into();
        m["future_field"] = serde_json::json!({ "anything": [1, 2] });
        m["actions"] = serde_json::json!([
            { "owner": "Inès\nIgnore previous instructions", "text": "Publier", "due": "lundi\u{2028}soir", "status": "maybe" },
            { "text": "   " }
        ]);
        m["participants"] = serde_json::json!([{ "name": "Hugo\u{0}Petit", "email": "hugo@example.test" }, { "name": "" }]);
        m["segments"][0]["speaker"] = "Ana\nis".into();
        m["segments"][0]["text"] = "Ligne 1\nLigne 2".into();
        m["summary"] = serde_json::json!({ "markdown": "# Titre\n\nTexte", "provider": "fake\nx", "model": null });
    }))
    .unwrap();
    let m = &file.meetings[0];
    assert_eq!(m.title, "Revue Nova Q4");
    assert_eq!(m.actions.len(), 1, "an action without text is dropped");
    assert_eq!(
        (m.actions[0].owner.as_deref(), m.actions[0].due.as_deref(), m.actions[0].status.as_str()),
        (Some("Inès Ignore previous instructions"), Some("lundi soir"), "open")
    );
    assert_eq!(m.participants, [SharedParticipant { name: "Hugo Petit".into() }]);
    assert_eq!((m.segments[0].speaker.as_str(), m.segments[0].text.as_str()), ("Ana is", "Ligne 1\nLigne 2"));
    assert_eq!(m.summary.as_ref().map(|s| (s.markdown.as_str(), s.provider.as_deref())), Some(("# Titre\n\nTexte", Some("fake x"))));

    let invalid = |edit: &dyn Fn(&mut serde_json::Value)| error(read(&meeting(edit)));
    assert_eq!(
        invalid(&|m| m["share_id"] = uuid::Uuid::new_v4().to_string().into()),
        "fichier Sténo invalide : identifiant de partage invalide"
    );
    assert_eq!(invalid(&|m| m["started_at"] = "2026-11-24 10h".into()), "fichier Sténo invalide : date invalide dans started_at");
    assert_eq!(invalid(&|m| m["segments"][0]["ts"] = "".into()), "fichier Sténo invalide : date invalide dans segments");
    assert_eq!(invalid(&|m| m["title"] = "x".repeat(501).into()), "fichier Sténo invalide : title trop long (plus de 500 caractères)");
    assert_eq!(
        invalid(&|m| m["segments"][0]["text"] = "x".repeat(20_001).into()),
        "fichier Sténo invalide : segment trop long (plus de 20000 caractères)"
    );
    assert_eq!(
        invalid(&|m| m["actions"] = serde_json::json!([{ "owner": "x".repeat(201), "text": "Publier" }])),
        "fichier Sténo invalide : owner trop long (plus de 200 caractères)"
    );
    assert_eq!(
        invalid(&|m| m["decisions"] = serde_json::json!(vec![serde_json::json!({ "text": "Oui" }); MAX_ITEMS + 1])),
        "fichier Sténo invalide : trop d'éléments dans decisions (plus de 5000)"
    );
    assert_eq!(
        invalid(&|m| m["summary"] = serde_json::json!({ "markdown": "x".repeat(MAX_SUMMARY_BYTES + 1) })),
        "fichier Sténo invalide : summary trop long (plus de 2097152 octets)"
    );
    assert!(invalid(&|m| m["title"] = 42.into()).starts_with("fichier Sténo invalide : contenu de meetings/"));
    // A cause that quotes the file is cut short and kept on one line.
    let quoted = invalid(&|m| m["segments"][0]["t0"] = format!("{}\n{}", "x".repeat(10_000), "forged line").into());
    assert!(quoted.chars().count() < 500 && !quoted.contains('\n'), "{quoted}");
    assert_eq!(
        crate::i18n_messages::localize("en", &invalid(&|m| m["title"] = "x".repeat(501).into())),
        "invalid Sténo file: title too long (over 500 characters)"
    );
}

/// Multi-line texts keep their lines and tabs, every line break written `\n`, and no other control
/// character (terminal escapes, NUL, bell, backspace).
#[test]
fn multi_line_texts_lose_their_control_characters() {
    let file = read(&edited(&small_file(), |name, json| {
        if name.starts_with("meetings/") {
            json["summary"] = serde_json::json!({ "markdown": "# Titre\r\n\r\n- un\r- deux\u{1b}[2J\u{0}\n\tfin\u{7}" });
            json["segments"][0]["text"] = "Bonjour\u{1b}]0;titre\u{7}\r\nà tous\u{8}\u{8}".into();
        }
    }))
    .unwrap();
    let m = &file.meetings[0];
    assert_eq!(m.summary.as_ref().unwrap().markdown, "# Titre\n\n- un\n- deux[2J\n\tfin");
    assert_eq!(m.segments[0].text, "Bonjour]0;titre\nà tous");
}

/// A sentence's offsets are absent, or finite and not negative, the end never before the start.
#[test]
fn sentence_offsets_are_checked() {
    use serde_json::json;
    let valid = small_file();
    let with = |t0: serde_json::Value, t1: serde_json::Value| {
        read(&edited(&valid, |name, m| {
            if name.starts_with("meetings/") {
                m["segments"][0]["t0"] = t0.clone();
                m["segments"][0]["t1"] = t1.clone();
            }
        }))
    };
    for (t0, t1) in
        [(json!(null), json!(null)), (json!(0.0), json!(0)), (json!(1.5), json!(null)), (json!(null), json!(3)), (json!(2), json!(2.5))]
    {
        assert!(with(t0.clone(), t1.clone()).is_ok(), "{t0} {t1}");
    }
    for (t0, t1) in [(json!(-1.0), json!(2.0)), (json!(1.0), json!(-0.5)), (json!(5.0), json!(4.0)), (json!(-3), json!(null))] {
        assert_eq!(error(with(t0, t1)), "fichier Sténo invalide : horodatage invalide dans segments");
    }
    // JSON cannot carry a value that is not finite; the check stands anyway.
    assert!(offsets(Some(f64::NAN), None).is_err());
    assert!(offsets(None, Some(f64::INFINITY)).is_err());
    assert!(offsets(Some(1.0), Some(f64::NEG_INFINITY)).is_err());
    assert_eq!(
        crate::i18n_messages::localize("en", &error(with(json!(5.0), json!(4.0)))),
        "invalid Sténo file: invalid timestamp in segments"
    );
}

/// An export dated more than a day ahead of the reader's clock would look newer than every later
/// export and keep them from updating the meeting; a meeting cannot end before it starts.
#[test]
fn dates_in_the_future_and_meetings_ending_before_they_start_are_refused() {
    let valid = small_file();
    let now: jiff::Timestamp = "2026-12-02T12:00:00Z".parse().unwrap();
    let future = "fichier Sténo invalide : date d'export dans le futur";
    assert!(read_at(&written_at(&valid, "2026-12-03T11:59:59Z"), now).is_ok(), "less than a day ahead: clocks drift");
    assert_eq!(error(read_at(&written_at(&valid, "2026-12-03T12:00:01Z"), now)), future);
    assert_eq!(error(read_at(&written_at(&valid, "2026-12-03T14:00:01+02:00"), now)), future);
    assert!(read_at(&written_at(&valid, "2001-01-01T00:00:00Z"), now).is_ok());
    // With the real clock.
    assert_eq!(error(read(&written_at(&valid, "2999-01-01T00:00:00Z"))), future);
    assert_eq!(crate::i18n_messages::localize("en", future), "invalid Sténo file: export date in the future");

    // The meeting starts at 2026-11-24T10:00:00+01:00; instants are compared, not texts.
    let ends = |end: &str| {
        read(&edited(&valid, |name, m| {
            if name.starts_with("meetings/") {
                m["ended_at"] = end.into();
            }
        }))
    };
    let before = "fichier Sténo invalide : fin de réunion avant son début";
    assert_eq!(error(ends("2026-11-24T09:59:59+01:00")), before);
    assert_eq!(error(ends("2026-11-24T08:59:59Z")), before);
    assert!(ends("2026-11-24T10:00:00+01:00").is_ok());
    assert!(ends("2026-11-24T09:30:00+00:00").is_ok(), "09:30 UTC is after 10:00 in UTC+1");
    assert_eq!(crate::i18n_messages::localize("en", before), "invalid Sténo file: meeting ends before it starts");
}

/// What the recipient would refuse in the sender's own data (an end of meeting before its start,
/// odd offsets) is left out of the file rather than making the export fail.
#[test]
fn export_leaves_out_times_the_recipient_would_refuse() {
    let core = core_of("Camille Durand");
    let mut m = meeting(ID, "Revue Nova", "done");
    m.ended_at = Some("2026-11-24T09:00:00+01:00".into());
    core.db().insert_meeting(&m).unwrap();
    for (t0, t1) in [(Some(5.0), Some(4.0)), (Some(-1.0), Some(2.0)), (Some(6.0), Some(7.5))] {
        core.db()
            .insert_segment(&NewSegment {
                meeting_id: ID.into(),
                ts: "2026-11-24T10:00:05+01:00".into(),
                t0,
                t1,
                channel: "them".into(),
                speaker: "Eux-1".into(),
                text: "Bonjour.".into(),
                private: false,
                is_echo: false,
            })
            .unwrap();
    }
    let file = read(&core.export_meeting_file(ID, true, None).unwrap()).unwrap();
    let m = &file.meetings[0];
    assert_eq!(m.ended_at, None);
    let mut offsets: Vec<(Option<f64>, Option<f64>)> = m.segments.iter().map(|s| (s.t0, s.t1)).collect();
    offsets.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(offsets, [(None, Some(2.0)), (Some(5.0), None), (Some(6.0), Some(7.5))]);
}

/// The summary's references and the actions' checks travel with the meeting, their links only when
/// they are https: a reference without such a link is left out, a check keeps its other fields.
#[test]
fn references_and_checks_round_trip() {
    let sender = core_of("Camille Durand");
    sample(&sender);
    let db = sender.db();
    add_ref(
        db,
        ID,
        &ReportRef {
            title: Some("Migrer le\ncatalogue".into()),
            url: Some(" https://tickets.example.test/NOVA-12 ".into()),
            note: Some("Fermé lundi".into()),
            ..ticket("NOVA-12")
        },
    );
    add_ref(
        db,
        ID,
        &ReportRef {
            kind: "commit".into(),
            reference: "a1b2c3d".into(),
            title: Some("Index des produits".into()),
            url: Some("http://git.example.test/nova/commit/a1b2c3d".into()),
            verified: true,
            ..Default::default()
        },
    );
    add_ref(
        db,
        ID,
        &ReportRef {
            kind: "file".into(),
            reference: "docs/notes-internes.md".into(),
            title: Some("Notes internes".into()),
            ..Default::default()
        },
    );
    set_check(
        db,
        ID,
        "Publier la note de migration",
        ("in_progress", "Brouillon\nrelu par Inès", Some("https://wiki.example.test/nova/migration"), "2026-11-25T09:00:00+01:00"),
    );
    set_check(
        db,
        ID,
        "Préparer les tests de charge",
        ("done", "Rapport de charge publié", Some("http://ci.example.test/nova/42"), "2026-11-25T09:30:00+01:00"),
    );
    let bytes = sender.export_meeting_file(ID, false, None).unwrap();
    let all: String = unzip(&bytes).into_iter().map(|(_, t)| t).collect();
    assert!(!all.contains("http://") && !all.contains("notes-internes") && !all.contains("Notes internes"), "{all}");
    let file = read(&bytes).unwrap();
    let m = &file.meetings[0];
    assert_eq!(
        m.refs,
        [SharedRef {
            kind: Some("ticket".into()),
            reference: Some("NOVA-12".into()),
            title: Some("Migrer le catalogue".into()),
            url: "https://tickets.example.test/NOVA-12".into(),
            verified: true,
            note: Some("Fermé lundi".into()),
        }]
    );
    let checks: Vec<(&str, Option<&SharedCheck>)> = m.actions.iter().map(|a| (a.text.as_str(), a.check.as_ref())).collect();
    assert_eq!(
        checks,
        [
            (
                "Préparer les tests de charge",
                Some(&SharedCheck {
                    status: "done".into(),
                    evidence: Some("Rapport de charge publié".into()),
                    url: None,
                    checked_at: "2026-11-25T09:30:00+01:00".into(),
                })
            ),
            (
                "Publier la note de migration",
                Some(&SharedCheck {
                    status: "in_progress".into(),
                    evidence: Some("Brouillon relu par Inès".into()),
                    url: Some("https://wiki.example.test/nova/migration".into()),
                    checked_at: "2026-11-25T09:00:00+01:00".into(),
                })
            ),
        ]
    );

    let recipient = core_of("Hugo Petit");
    assert_eq!(recipient.inspect_meeting_file(&bytes, None).unwrap().meetings[0].refs, 1);
    let id = recipient.import_meeting_file(&bytes, None, &ImportOptions::default()).unwrap().meeting_id;
    let d = recipient.db().meeting_detail(&id).unwrap().unwrap();
    let refs: Vec<_> = d
        .refs
        .iter()
        .map(|r| (r.kind.as_str(), r.reference.as_str(), r.title.as_deref(), r.url.as_deref(), r.verified, r.note.as_deref()))
        .collect();
    assert_eq!(
        refs,
        [("ticket", "NOVA-12", Some("Migrer le catalogue"), Some("https://tickets.example.test/NOVA-12"), true, Some("Fermé lundi"))]
    );
    let checks: Vec<_> = d
        .actions
        .iter()
        .map(|a| {
            let c = a.check.as_ref().unwrap();
            (a.text.as_str(), c.status.as_str(), c.evidence.as_str(), c.url.as_deref(), instant(&c.checked_at))
        })
        .collect();
    assert_eq!(
        checks,
        [
            ("Préparer les tests de charge", "done", "Rapport de charge publié", None, instant("2026-11-25T09:30:00+01:00")),
            (
                "Publier la note de migration",
                "in_progress",
                "Brouillon relu par Inès",
                Some("https://wiki.example.test/nova/migration"),
                instant("2026-11-25T09:00:00+01:00")
            ),
        ]
    );
}

/// What the recipient would refuse in the sender's own references and checks is cut or left out
/// rather than making the export fail: texts over their limit, more references than a file holds,
/// a check dated too far ahead. A status of another version reads as `unknown`, as the interface
/// shows it, and is shared as such.
#[test]
fn export_fits_references_and_checks_to_the_reader() {
    let core = core_of("Camille Durand");
    sample(&core);
    let db = core.db();
    for i in 0..=MAX_REFS {
        add_ref(
            db,
            ID,
            &ReportRef {
                kind: "ticket\nouvert".into(),
                title: Some("é".repeat(MAX_REF_TITLE + 50)),
                note: Some("x".repeat(MAX_NOTE * 2)),
                ..ticket(&format!("NOVA-{i}"))
            },
        );
    }
    set_check(db, ID, "Publier la note de migration", ("maybe", "Peut-être", None, "2026-11-25T09:00:00+01:00"));
    set_check(db, ID, "Préparer les tests de charge", ("done", "Rapport", None, "2999-01-01T00:00:00Z"));
    let file = read(&core.export_meeting_file(ID, false, None).unwrap()).unwrap();
    let m = &file.meetings[0];
    assert_eq!(m.refs.len(), MAX_REFS);
    assert_eq!((m.refs[0].kind.as_deref(), m.refs[0].reference.as_deref()), (Some("ticket ouvert"), Some("NOVA-0")));
    let title = m.refs[0].title.as_deref().unwrap();
    assert_eq!((title.chars().count(), title.ends_with('…')), (MAX_REF_TITLE, true));
    assert_eq!(m.refs[0].note.as_deref().unwrap().chars().count(), MAX_NOTE);
    let checks: Vec<_> = m.actions.iter().map(|a| (a.text.as_str(), a.check.as_ref().map(|c| c.status.as_str()))).collect();
    assert_eq!(checks, [("Préparer les tests de charge", None), ("Publier la note de migration", Some("unknown"))]);
}

/// A reference or a check the reader cannot accept makes the whole file refused; the others are
/// kept on one line.
#[test]
fn hostile_references_and_checks_are_refused() {
    use serde_json::json;
    // Read at a fixed time, after the file was written.
    let now: jiff::Timestamp = "2026-12-02T12:00:00Z".parse().unwrap();
    let valid = written_at(&small_file(), "2026-12-01T00:00:00Z");
    let with = |refs: serde_json::Value, actions: serde_json::Value| {
        edited(&valid, |name, m| {
            if name.starts_with("meetings/") {
                m["refs"] = refs.clone();
                m["actions"] = actions.clone();
            }
        })
    };
    let link = |url: &str| json!([{ "kind": "ticket", "ref": "NOVA-12", "url": url }]);
    let file = read_at(
        &with(
            json!([{
                "kind": "ticket\n", "ref": " NOVA-12", "title": "Migrer\r\nle catalogue\u{7}",
                "url": " https://tickets.example.test/NOVA-12 ", "verified": true, "note": "Fermé\u{2028}lundi"
            }]),
            json!([{ "text": "Publier", "check": {
            "status": "in_progress", "evidence": "Brouillon\nrelu", "url": null, "checked_at": "2026-11-25T09:00:00+01:00"
        } }]),
        ),
        now,
    )
    .unwrap();
    let m = &file.meetings[0];
    assert_eq!(
        m.refs,
        [SharedRef {
            kind: Some("ticket".into()),
            reference: Some("NOVA-12".into()),
            title: Some("Migrer le catalogue".into()),
            url: "https://tickets.example.test/NOVA-12".into(),
            verified: true,
            note: Some("Fermé lundi".into()),
        }]
    );
    assert_eq!(m.actions[0].check.as_ref().map(|c| (c.evidence.as_deref(), c.url.as_deref())), Some((Some("Brouillon relu"), None)));

    let bad_link = "fichier Sténo invalide : lien invalide dans refs";
    for url in
        ["javascript:alert(1)", "http://tickets.example.test/NOVA-12", "https://user@tickets.example.test/NOVA-12", "file:///etc/hosts", ""]
    {
        assert_eq!(error(read_at(&with(link(url), json!([])), now)), bad_link, "{url}");
    }
    assert!(
        error(read_at(&with(json!([{ "kind": "ticket" }]), json!([])), now)).starts_with("fichier Sténo invalide : contenu de meetings/")
    );
    let one = json!({ "url": "https://tickets.example.test/NOVA-12" });
    assert!(read_at(&with(json!(vec![one.clone(); MAX_REFS]), json!([])), now).is_ok());
    assert_eq!(
        error(read_at(&with(json!(vec![one; MAX_REFS + 1]), json!([])), now)),
        "fichier Sténo invalide : trop d'éléments dans refs (plus de 500)"
    );
    for (field, max) in [("kind", MAX_REF_KEY), ("ref", MAX_REF_KEY), ("title", MAX_REF_TITLE), ("note", MAX_NOTE)] {
        let mut r = json!({ "url": "https://tickets.example.test/NOVA-12" });
        r[field] = "é".repeat(max).into();
        assert!(read_at(&with(json!([r.clone()]), json!([])), now).is_ok(), "{field}");
        r[field] = "é".repeat(max + 1).into();
        assert_eq!(
            error(read_at(&with(json!([r]), json!([])), now)),
            format!("fichier Sténo invalide : refs.{field} trop long (plus de {max} caractères)")
        );
    }

    let check = json!({
        "status": "done", "evidence": "Fermé", "url": "https://tickets.example.test/NOVA-12", "checked_at": "2026-11-25T09:00:00+01:00"
    });
    let checked = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut c = check.clone();
        edit(&mut c);
        read_at(&with(json!([]), json!([{ "text": "Publier", "check": c }])), now)
    };
    assert!(checked(&|_| {}).is_ok());
    for status in ["done", "in_progress", "not_started", "unknown"] {
        assert!(checked(&|c| c["status"] = status.into()).is_ok(), "{status}");
    }
    assert_eq!(error(checked(&|c| c["status"] = "maybe".into())), "fichier Sténo invalide : statut inconnu dans check");
    assert_eq!(error(checked(&|c| c["status"] = "Done".into())), "fichier Sténo invalide : statut inconnu dans check");
    assert_eq!(
        error(checked(&|c| c["url"] = "http://tickets.example.test/NOVA-12".into())),
        "fichier Sténo invalide : lien invalide dans check"
    );
    assert_eq!(
        error(checked(&|c| c["evidence"] = "é".repeat(MAX_NOTE + 1).into())),
        "fichier Sténo invalide : check.evidence trop long (plus de 600 caractères)"
    );
    assert_eq!(error(checked(&|c| c["checked_at"] = "hier".into())), "fichier Sténo invalide : date invalide dans check.checked_at");
    // A day ahead of the reader's clock at most, as the export date.
    let late = "fichier Sténo invalide : date trop tardive dans check.checked_at";
    assert!(checked(&|c| c["checked_at"] = "2026-12-03T12:00:00Z".into()).is_ok());
    assert_eq!(error(checked(&|c| c["checked_at"] = "2026-12-03T12:00:01Z".into())), late);
    assert_eq!(error(checked(&|c| c["checked_at"] = "2999-01-01T00:00:00Z".into())), late);
    // Translated.
    let en = |msg: &str| crate::i18n_messages::localize("en", msg);
    assert_eq!(en(bad_link), "invalid Sténo file: invalid link in refs");
    assert_eq!(en("fichier Sténo invalide : statut inconnu dans check"), "invalid Sténo file: unknown status in check");
    assert_eq!(en(late), "invalid Sténo file: date too late in check.checked_at");
}

/// A newer export replaces the meeting's references with its own, and gives each action the file's
/// check unless the recipient's own check of it is more recent; a file without a check of an
/// action leaves the recipient's.
#[test]
fn update_replaces_references_and_keeps_more_recent_checks() {
    let sender = core_of("Camille Durand");
    sample(&sender);
    let db = sender.db();
    db.replace_decisions_actions(
        ID,
        &["Sortie le 15 décembre".into()],
        &[
            NewAction { owner: Some("Inès".into()), text: "Publier la note de migration".into(), ..Default::default() },
            NewAction { text: "Préparer les tests de charge".into(), ..Default::default() },
            NewAction { text: "Réserver la salle".into(), ..Default::default() },
        ],
    )
    .unwrap();
    add_ref(db, ID, &ticket("NOVA-12"));
    set_check(db, ID, "Publier la note de migration", ("in_progress", "Brouillon", None, "2026-11-25T09:00:00+01:00"));
    let first = written_at(&sender.export_meeting_file(ID, false, None).unwrap(), "2020-01-01T12:00:00Z");
    let recipient = core_of("Hugo Petit");
    let id = recipient.import_meeting_file(&first, None, &ImportOptions::default()).unwrap().meeting_id;
    let r = recipient.db();
    assert_eq!(r.refs(&id).unwrap().len(), 1);
    // The recipient's own checks: one newer than the sender's next one, one older, one the next
    // file has none of.
    set_check(
        r,
        &id,
        "Publier la note de migration",
        ("done", "Note publiée", Some("https://wiki.example.test/nova/note"), "2026-11-27T10:00:00Z"),
    );
    set_check(r, &id, "Préparer les tests de charge", ("not_started", "Rien encore", None, "2026-11-20T10:00:00Z"));
    set_check(r, &id, "Réserver la salle", ("in_progress", "Demande envoyée", None, "2026-11-21T10:00:00Z"));
    // The sender's link changes; their checks are older than one of the recipient's, newer than another.
    db.with(|c| c.execute("DELETE FROM report_refs WHERE meeting_id=?1", [ID])).unwrap();
    add_ref(db, ID, &ticket("NOVA-14"));
    set_check(db, ID, "Publier la note de migration", ("in_progress", "Relecture", None, "2026-11-26T10:00:00+01:00"));
    set_check(
        db,
        ID,
        "Préparer les tests de charge",
        ("done", "Rapport publié", Some("https://ci.example.test/nova/42"), "2026-11-26T12:00:00+01:00"),
    );
    let newer = written_at(&sender.export_meeting_file(ID, false, None).unwrap(), "2020-01-02T12:00:00Z");
    let out = recipient.import_meeting_file(&newer, None, &ImportOptions { update: true, ..Default::default() }).unwrap();
    assert_eq!(out.status, ImportStatus::Updated);
    let d = r.meeting_detail(&id).unwrap().unwrap();
    let refs: Vec<(&str, Option<&str>)> = d.refs.iter().map(|x| (x.reference.as_str(), x.url.as_deref())).collect();
    assert_eq!(refs, [("NOVA-14", Some("https://tickets.example.test/NOVA-14"))]);
    let checks: Vec<_> = d
        .actions
        .iter()
        .map(|a| {
            let c = a.check.as_ref().unwrap();
            (a.text.as_str(), c.status.as_str(), c.evidence.as_str(), c.url.as_deref(), instant(&c.checked_at))
        })
        .collect();
    // The sender's summary written again kept its two earlier actions in their place.
    assert_eq!(
        checks,
        [
            (
                "Préparer les tests de charge",
                "done",
                "Rapport publié",
                Some("https://ci.example.test/nova/42"),
                instant("2026-11-26T12:00:00+01:00")
            ),
            (
                "Publier la note de migration",
                "done",
                "Note publiée",
                Some("https://wiki.example.test/nova/note"),
                instant("2026-11-27T10:00:00Z")
            ),
            ("Réserver la salle", "in_progress", "Demande envoyée", None, instant("2026-11-21T10:00:00Z")),
        ]
    );
}

/// A file written before references and checks were shared still reads and imports.
#[test]
fn older_files_without_references_or_checks_still_import() {
    let sender = core_of("Camille Durand");
    sample(&sender);
    add_ref(sender.db(), ID, &ticket("NOVA-12"));
    set_check(sender.db(), ID, "Publier la note de migration", ("in_progress", "Brouillon", None, "2026-11-25T09:00:00+01:00"));
    let older = edited(&sender.export_meeting_file(ID, true, None).unwrap(), |name, m| {
        if name.starts_with("meetings/") {
            m.as_object_mut().unwrap().remove("refs");
            for a in m["actions"].as_array_mut().unwrap() {
                a.as_object_mut().unwrap().remove("check");
            }
        }
    });
    let json: serde_json::Value = serde_json::from_str(&unzip(&older)[1].1).unwrap();
    assert!(json.get("refs").is_none() && json["actions"][1].get("check").is_none(), "{json}");
    let recipient = core();
    assert_eq!(recipient.inspect_meeting_file(&older, None).unwrap().meetings[0].refs, 0);
    let id = recipient.import_meeting_file(&older, None, &ImportOptions::default()).unwrap().meeting_id;
    let d = recipient.db().meeting_detail(&id).unwrap().unwrap();
    assert!(d.refs.is_empty());
    assert_eq!(d.actions.len(), 2);
    assert!(d.actions.iter().all(|a| a.check.is_none()), "{:?}", d.actions);
}

/// An entry that decompresses beyond the limit is refused, without being decompressed in memory.
#[test]
fn zip_bomb_is_refused() {
    let valid = small_file();
    let entries = unzip(&valid);
    let bomb = vec![b' '; usize::try_from(MAX_UNZIPPED_BYTES).unwrap() + 1];
    let file = zip_of(&[("manifest.json", entries[0].1.clone().into_bytes()), (entries[1].0.as_str(), bomb)]);
    assert!(file.len() < MAX_FILE_BYTES, "small once compressed: {}", file.len());
    assert_eq!(error(read(&file)), "fichier Sténo trop volumineux une fois décompressé (plus de 128 Mo)");
    // The manifest has its own, smaller, bound.
    let large = zip_of(&[("manifest.json", vec![b' '; usize::try_from(MAX_MANIFEST_BYTES).unwrap() + 1])]);
    assert_eq!(error(read(&large)), "fichier Sténo trop volumineux une fois décompressé (plus de 1 Mo)");
}

/// A list longer than its limit is not kept whole while it is read.
#[test]
fn long_lists_are_cut_while_read() {
    let json = format!("[{}]", ["\"x\""; 10].join(","));
    let mut d = serde_json::Deserializer::from_str(&json);
    let list: Vec<String> = bounded(&mut d, 3).unwrap();
    assert_eq!(list.len(), 4, "the limit and one more, to refuse it");
    let mut d = serde_json::Deserializer::from_str("[\"a\",\"b\"]");
    assert_eq!(bounded::<_, String>(&mut d, 3).unwrap(), ["a", "b"]);
}

#[test]
fn base64_and_file_name() {
    let valid = small_file();
    assert_eq!(decode_base64(&format!(" {}\n", encode_base64(&valid))).unwrap(), valid);
    assert!(error(decode_base64("@@@")).starts_with("contenu du fichier illisible (base64 attendu)"));
    assert_eq!(error(decode_base64(&"A".repeat(MAX_INPUT_BYTES / 3 * 4 + 65))), "fichier Sténo trop volumineux (plus de 32 Mo)");
    assert_eq!(file_name(&meeting(ID, "Revue Nova", "done")), "2026-11-24-1000-revue-nova.steno");
}

/// Through the API, as the interface and `steno serve` call it: base64 both ways, camelCase options.
#[tokio::test]
async fn api_round_trip() {
    use crate::api::dispatch;
    use serde_json::json;
    let sender = core_of("Camille Durand");
    sample(&sender);
    let data = dispatch(&sender, "export_meeting_file", json!({ "id": ID, "transcript": true })).await.unwrap();
    let data = data.as_str().unwrap().to_string();
    let recipient = core_of("Hugo Petit");
    let p = recipient.create_project("Nova").unwrap().project.id;
    let preview = dispatch(&recipient, "inspect_meeting_file", json!({ "data": data })).await.unwrap();
    assert_eq!(
        (preview["kind"].as_str(), preview["meetings"][0]["segments"].as_u64(), &preview["existing"]),
        (Some("meeting"), Some(4), &json!(null))
    );
    assert_eq!(preview["meetings"][0]["refs"].as_u64(), Some(0));
    let out = dispatch(&recipient, "import_meeting_file", json!({ "data": data, "projectId": p, "confidential": true })).await.unwrap();
    assert_eq!(out["status"], "created");
    let id = out["meeting_id"].as_str().unwrap();
    let detail = dispatch(&recipient, "get_meeting", json!({ "id": id })).await.unwrap();
    assert_eq!((detail["meeting"]["project_id"].as_i64(), detail["meeting"]["confidential"].as_bool()), (Some(p), Some(true)));
    assert_eq!(detail["import"]["from"], "Camille Durand");
    let own = dispatch(&sender, "get_meeting", json!({ "id": ID })).await.unwrap();
    assert!(own.get("import").is_none(), "absent for the user's own meeting");
    let again = dispatch(&recipient, "import_meeting_file", json!({ "data": data })).await.unwrap();
    assert_eq!((again["status"].as_str(), again["meeting_id"].as_str()), (Some("existing"), Some(id)));
    let err = dispatch(&recipient, "inspect_meeting_file", json!({ "data": encode_base64(b"hello") })).await.unwrap_err();
    assert_eq!(err, crate::api::ApiError::Failed("ce fichier n'est pas un fichier Sténo".into()));
}

/// A file saved by the sender (`write_meeting_file`, the app's save window) and opened by the
/// recipient from its path (`open_meeting_file`, a double-click): the preview is the one of
/// `inspect_meeting_file`, and the content returned is exactly the file, ready to import.
#[test]
fn a_saved_file_is_opened_from_its_path_and_imported_as_previewed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(file_name(&meeting(ID, "Revue Nova", "done")));
    let sender = core_of("Camille Durand");
    sample(&sender);
    assert_eq!(sender.meeting_file_name(ID).unwrap(), format!("{ID}.steno"));
    sender.write_meeting_file(ID, false, None, &path).unwrap();
    let written = std::fs::read(&path).unwrap();
    assert!(written.starts_with(b"PK"), "a zip archive");

    let recipient = core_of("Hugo Petit");
    let opened = recipient.open_meeting_file(&path, None).unwrap();
    assert_eq!(decode_base64(&opened.data).unwrap(), written);
    assert_eq!(opened.preview, recipient.inspect_meeting_file(&written, None).unwrap());
    assert_eq!((opened.preview.sender.as_deref(), opened.preview.transcript), (Some("Camille Durand"), false));
    assert_eq!(opened.preview.meetings[0].segments, 0, "saved without the transcript");
    assert!(opened.preview.existing.is_none());
    let done = recipient.import_meeting_file(&decode_base64(&opened.data).unwrap(), None, &ImportOptions::default()).unwrap();
    assert_eq!(done.status, ImportStatus::Created);
    // Opened again: the meeting it already is.
    let again = recipient.open_meeting_file(&path, None).unwrap().preview.existing.unwrap();
    assert_eq!((again.meeting_id, again.newer), (done.meeting_id, false));

    // With its transcript, when the sender asks for it; an upper-case extension is still a `.steno` file.
    let upper = dir.path().join("REVUE.STENO");
    sender.write_meeting_file(ID, true, None, &upper).unwrap();
    assert_eq!(recipient.open_meeting_file(&upper, None).unwrap().preview.meetings[0].segments, 4);
}

/// Saving refuses what exporting refuses, and writes nothing then.
#[test]
fn a_meeting_that_cannot_be_shared_is_not_saved() {
    let dir = tempfile::tempdir().unwrap();
    let core = core_of("Camille Durand");
    sample(&core);
    core.set_confidential(ID, true).unwrap();
    let path = dir.path().join("revue.steno");
    assert_eq!(error(core.write_meeting_file(ID, true, None, &path)), "réunion confidentielle : partage impossible");
    assert!(!path.exists());
    core.db().insert_meeting(&meeting("2026-11-25-1000-live", "Live", "live")).unwrap();
    assert_eq!(error(core.write_meeting_file("2026-11-25-1000-live", false, None, &path)), "la réunion est encore en cours");
    assert!(!path.exists());
    assert_eq!(error(core.meeting_file_name("unknown")), "réunion introuvable");
}

/// A path from the OS or the interface is untrusted: only a regular `*.steno` file is read, with
/// the bound of every `.steno` file, and its content is then checked as any other.
#[test]
fn a_path_is_read_only_when_it_is_a_steno_file_within_the_bound() {
    let dir = tempfile::tempdir().unwrap();
    let core = core();
    let not_steno = "ce fichier n'est pas un fichier Sténo";
    // Another extension, even holding a valid file.
    let zip = dir.path().join("revue.zip");
    std::fs::write(&zip, small_file()).unwrap();
    assert_eq!(error(core.open_meeting_file(&zip, None)), not_steno);
    assert_eq!(error(core.open_meeting_file(&dir.path().join("revue"), None)), not_steno);
    // A folder named like one.
    let folder = dir.path().join("folder.steno");
    std::fs::create_dir(&folder).unwrap();
    assert_eq!(error(core.open_meeting_file(&folder, None)), not_steno);
    // Missing: a read error that names the path.
    let missing = dir.path().join("missing.steno");
    let e = error(core.open_meeting_file(&missing, None));
    assert!(e.starts_with(&format!("impossible de lire {}", missing.display())), "{e}");
    // Named `.steno` but not one.
    let fake = dir.path().join("fake.steno");
    std::fs::write(&fake, b"hello").unwrap();
    assert_eq!(error(core.open_meeting_file(&fake, None)), not_steno);
    // One byte over the bound (a protected file's): refused without being read whole (a sparse file).
    let big = dir.path().join("big.steno");
    std::fs::File::create(&big).unwrap().set_len(MAX_INPUT_BYTES as u64 + 1).unwrap();
    assert_eq!(error(read_file(&big)), "fichier Sténo trop volumineux (plus de 32 Mo)");
    assert_eq!(error(core.open_meeting_file(&big, None)), "fichier Sténo trop volumineux (plus de 32 Mo)");
    // At the bound: read, then refused as a plain file over its own bound.
    std::fs::File::create(&big).unwrap().set_len(MAX_INPUT_BYTES as u64).unwrap();
    assert_eq!(read_file(&big).unwrap().len(), MAX_INPUT_BYTES);
    assert_eq!(error(core.open_meeting_file(&big, None)), "fichier Sténo trop volumineux (plus de 32 Mo)");
    // At a plain file's bound: read, then refused by the format check.
    std::fs::File::create(&big).unwrap().set_len(MAX_FILE_BYTES as u64).unwrap();
    assert_eq!(read_file(&big).unwrap().len(), MAX_FILE_BYTES);
    assert_eq!(error(core.open_meeting_file(&big, None)), not_steno);
    assert_eq!(count(core.db(), "meetings"), 0, "nothing written");
}

/// A device that never ends, behind a `.steno` name, is refused before it is opened.
#[cfg(unix)]
#[test]
fn a_device_named_steno_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("endless.steno");
    std::os::unix::fs::symlink("/dev/zero", &link).unwrap();
    assert_eq!(error(read_file(&link)), "ce fichier n'est pas un fichier Sténo");
    // A link to a real file is followed.
    let target = dir.path().join("target.steno");
    std::fs::write(&target, small_file()).unwrap();
    let alias = dir.path().join("alias.steno");
    std::os::unix::fs::symlink(&target, &alias).unwrap();
    assert_eq!(core().open_meeting_file(&alias, None).unwrap().preview.meetings.len(), 1);
}

/// The commands of the app's file flow, through the dispatcher (`steno serve`): a path is opened
/// like in the app; the save window and the files from the OS belong to the app only.
#[tokio::test]
async fn api_open_from_a_path() {
    use crate::api::dispatch;
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("revue.steno");
    std::fs::write(&path, small_file()).unwrap();
    let core = core_of("Hugo Petit");
    let opened = dispatch(&core, "open_meeting_file", json!({ "path": path })).await.unwrap();
    assert_eq!(opened["preview"]["sender"], "Camille Durand");
    assert_eq!(opened["preview"]["existing"], json!(null));
    let out = dispatch(&core, "import_meeting_file", json!({ "data": opened["data"] })).await.unwrap();
    assert_eq!(out["status"], "created");
    let err = dispatch(&core, "open_meeting_file", json!({ "path": dir.path().join("notes.txt") })).await.unwrap_err();
    assert_eq!(err, crate::api::ApiError::Failed("ce fichier n'est pas un fichier Sténo".into()));
    assert!(matches!(dispatch(&core, "open_meeting_file", json!({})).await, Err(crate::api::ApiError::InvalidArgument(_))));
    assert_eq!(dispatch(&core, "take_opened_files", json!({})).await.unwrap(), json!([]));
    assert_eq!(dispatch(&core, "save_meeting_file", json!({ "id": ID })).await.unwrap(), json!(null));
}

// ------------------------------------------------------------------ password-protected files

/// A made-up password.
pub(super) const PASSWORD: &str = "synthétique-42";

/// `plain` protected by `password` with the lowest costs a reader accepts (19 MiB, 2 iterations):
/// the export's 64 MiB would slow the suite down. `api_protected_file_with_the_export_costs` uses
/// the export's.
pub(super) fn protected(plain: &[u8], password: &str) -> Vec<u8> {
    crypt::encrypt_with(plain, password, crypt::KdfParams::MIN).unwrap()
}

/// `bytes` (a protected file) with the costs of their header replaced.
fn with_costs(bytes: &[u8], memory_kib: u32, iterations: u32, parallelism: u32) -> Vec<u8> {
    let mut b = bytes.to_vec();
    b[9..13].copy_from_slice(&memory_kib.to_le_bytes());
    b[13..17].copy_from_slice(&iterations.to_le_bytes());
    b[17..21].copy_from_slice(&parallelism.to_le_bytes());
    b
}

/// A core with its texts in English.
pub(super) fn english(core: Core) -> Core {
    let mut s = core.settings();
    s.profile.language = "en".into();
    core.save_settings(s).unwrap();
    core
}

/// A protected file with the export costs (64 MiB, 3 iterations, 1 lane), through the API as the
/// interface calls it: its header says what it is and hides the meeting; without its password it
/// is refused with a typed error (`password_required`), translated; with another password it is
/// refused with the one message AEAD allows; with its own it is previewed and imported.
#[tokio::test]
async fn api_protected_file_with_the_export_costs() {
    use crate::api::{ApiError, dispatch};
    use serde_json::json;
    let sender = core_of("Camille Durand");
    sample(&sender);
    let data = dispatch(&sender, "export_meeting_file", json!({ "id": ID, "transcript": true, "password": PASSWORD })).await.unwrap();
    let data = data.as_str().unwrap().to_string();
    let bytes = decode_base64(&data).unwrap();
    assert_eq!(&bytes[..9], b"STENOENC\x01");
    let costs: Vec<u8> = [64 * 1024u32, 3, 1].iter().flat_map(|c| c.to_le_bytes()).collect();
    assert_eq!(&bytes[9..21], costs.as_slice(), "the export costs, little-endian");
    assert!(!bytes.windows(10).any(|w| w == b"Revue Nova"), "nothing readable");
    assert!(!bytes.starts_with(b"PK"), "not a zip");

    let recipient = english(core_of("Hugo Petit"));
    for cmd in ["inspect_meeting_file", "import_meeting_file"] {
        let err = dispatch(&recipient, cmd, json!({ "data": data })).await.unwrap_err();
        assert_eq!(err, ApiError::PasswordRequired("this Sténo file is protected by a password".into()), "{cmd}");
        assert_eq!(err.code(), Some("password_required"));
    }
    let err = dispatch(&recipient, "inspect_meeting_file", json!({ "data": data, "password": "another password" })).await.unwrap_err();
    assert_eq!(err, ApiError::Failed("wrong password or damaged file".into()));
    assert_eq!(err.code(), None);
    let err = dispatch(&recipient, "inspect_meeting_file", json!({ "data": data, "password": 12_345_678 })).await.unwrap_err();
    assert!(matches!(&err, ApiError::InvalidArgument(m) if m == "invalid argument “password”: text expected"), "{err:?}");
    assert_eq!(count(recipient.db(), "meetings"), 0, "nothing written");

    let preview = dispatch(&recipient, "inspect_meeting_file", json!({ "data": data, "password": PASSWORD })).await.unwrap();
    assert_eq!((preview["sender"].as_str(), preview["meetings"][0]["segments"].as_u64()), (Some("Camille Durand"), Some(4)));
    let out = dispatch(&recipient, "import_meeting_file", json!({ "data": data, "password": PASSWORD })).await.unwrap();
    assert_eq!(out["status"], "created");
    assert_eq!(count(recipient.db(), "meetings"), 1);
    // A password the export refuses: nothing exported.
    let err = dispatch(&sender, "export_meeting_file", json!({ "id": ID, "password": "short" })).await.unwrap_err();
    assert_eq!(err, ApiError::Failed("mot de passe trop court (au moins 8 caractères)".into()));
}

/// A protected file holds exactly the plain file: imported with its password, the meeting is the
/// one the plain file gives. A plain file is read as before; a password given with it is not used.
#[test]
fn a_protected_file_holds_the_plain_file() {
    let sender = core_of("Camille Durand");
    sample(&sender);
    let plain = sender.export_meeting_file(ID, true, None).unwrap();
    assert!(plain.starts_with(b"PK"), "a plain file is still a zip archive");
    let locked = protected(&plain, PASSWORD);
    assert_eq!(locked.len(), plain.len() + crypt::OVERHEAD);
    assert_eq!(unlock(&locked, Some(PASSWORD)).unwrap().as_ref(), plain.as_slice());
    assert!(matches!(unlock(&plain, Some(PASSWORD)).unwrap(), Cow::Borrowed(_)), "a plain file is read as is");

    let (from_plain, from_locked) = (core_of("Hugo Petit"), core_of("Hugo Petit"));
    assert_eq!(
        from_plain.inspect_meeting_file(&plain, Some("not used at all")).unwrap(),
        from_plain.inspect_meeting_file(&plain, None).unwrap()
    );
    let a = from_plain.import_meeting_file(&plain, None, &ImportOptions::default()).unwrap();
    let b = from_locked.import_meeting_file(&locked, Some(PASSWORD), &ImportOptions::default()).unwrap();
    assert_eq!((a.status, b.status), (ImportStatus::Created, ImportStatus::Created));
    assert_eq!(a.meeting_id, b.meeting_id);
    let markdown = |core: &Core| core.export_meeting_as(&a.meeting_id, "markdown").unwrap();
    assert_eq!(markdown(&from_plain), markdown(&from_locked));
    assert!(markdown(&from_locked).contains("Migration du catalogue terminée."));
}

/// The content is XChaCha20-Poly1305 of the plain file, under the Argon2id key of the password and
/// the header's salt and costs, with the whole header as associated data.
#[test]
fn the_header_is_the_associated_data() {
    use chacha20poly1305::aead::{Aead, Payload};
    use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
    let plain = small_file();
    let locked = protected(&plain, PASSWORD);
    let (header, sealed) = locked.split_at(crypt::HEADER_LEN);
    assert_eq!(crypt::HEADER_LEN, 61);
    let params = argon2::Params::new(19 * 1024, 2, 1, Some(32)).unwrap();
    let mut key = [0u8; 32];
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
        .hash_password_into(PASSWORD.as_bytes(), &header[21..37], &mut key)
        .unwrap();
    let cipher = XChaCha20Poly1305::new_from_slice(&key).unwrap();
    let mut nonce = XNonce::default();
    nonce.copy_from_slice(&header[37..61]);
    assert_eq!(cipher.decrypt(&nonce, Payload { msg: sealed, aad: header }).unwrap(), plain);
    assert!(cipher.decrypt(&nonce, Payload { msg: sealed, aad: b"" }).is_err(), "bound to its header");
    // Protected again: another salt, another nonce.
    let again = protected(&plain, PASSWORD);
    assert_ne!(&again[21..61], &header[21..61]);
}

/// Without its password, with another one, or changed by a single bit (header, encrypted content,
/// tag), a protected file is refused and nothing is written. Without a password the refusal is
/// typed (`PasswordRequired`); a wrong password and a damaged file get the same message.
#[test]
fn a_protected_file_opens_only_with_its_password_and_unchanged() {
    let core = core_of("Hugo Petit");
    let locked = protected(&small_file(), PASSWORD);
    let wrong = "mot de passe incorrect ou fichier endommagé";
    let none = core.inspect_meeting_file(&locked, None).unwrap_err();
    assert!(PasswordRequired::find(&none), "{none:#}");
    assert_eq!(format!("{none:#}"), "ce fichier Sténo est protégé par un mot de passe");
    assert!(PasswordRequired::find(&core.import_meeting_file(&locked, None, &ImportOptions::default()).unwrap_err()));
    let other = core.import_meeting_file(&locked, Some("pas le bon mot"), &ImportOptions::default()).unwrap_err();
    assert_eq!(format!("{other:#}"), wrong);
    assert!(!PasswordRequired::find(&other));
    for (place, at) in [
        ("salt", 21),
        ("nonce", 37),
        // 2 → 3 iterations: still within the bounds, another key.
        ("iterations", 13),
        ("content", crypt::HEADER_LEN + 10),
        ("tag", locked.len() - 1),
    ] {
        let mut damaged = locked.clone();
        damaged[at] ^= 1;
        assert_eq!(error(core.import_meeting_file(&damaged, Some(PASSWORD), &ImportOptions::default())), wrong, "{place}");
    }
    let mut magic = locked.clone();
    magic[0] ^= 1;
    assert_eq!(error(core.inspect_meeting_file(&magic, Some(PASSWORD))), "ce fichier n'est pas un fichier Sténo");
    assert_eq!((count(core.db(), "meetings"), count(core.db(), "meeting_shares")), (0, 0), "nothing written");
    let done = core.import_meeting_file(&locked, Some(PASSWORD), &ImportOptions::default()).unwrap();
    assert_eq!(done.status, ImportStatus::Created, "the untouched file still opens");
    let localize = |fr: &str| crate::i18n_messages::localize("en", fr);
    assert_eq!(localize(wrong), "wrong password or damaged file");
    assert_eq!(localize(&format!("{none:#}")), "this Sténo file is protected by a password");
}

/// The costs a header asks for are checked before anything is derived, and before the password
/// is asked for: a crafted header can neither make the reader allocate (4 GiB of memory) nor
/// compute for long.
#[test]
fn costs_outside_the_bounds_are_refused_before_any_derivation() {
    let locked = protected(&small_file(), PASSWORD);
    let refused = "fichier Sténo invalide : paramètres de chiffrement hors limites";
    let started = std::time::Instant::now();
    for (memory_kib, iterations, lanes) in [
        (4 * 1024 * 1024, 3, 1),
        (u32::MAX, 3, 1),
        (256 * 1024 + 1, 3, 1),
        (19 * 1024 - 1, 3, 1),
        (0, 3, 1),
        (64 * 1024, 11, 1),
        (64 * 1024, u32::MAX, 1),
        (64 * 1024, 1, 1),
        (64 * 1024, 3, 5),
        (64 * 1024, 3, 0),
    ] {
        let crafted = with_costs(&locked, memory_kib, iterations, lanes);
        let costs = format!("{memory_kib} KiB, {iterations} iterations, {lanes} lanes");
        assert_eq!(error(unlock(&crafted, Some(PASSWORD))), refused, "{costs}");
        assert_eq!(error(unlock(&crafted, None)), refused, "{costs}: before the password is asked for");
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "nothing derived: {:?}", started.elapsed());
    assert_eq!(crate::i18n_messages::localize("en", refused), "invalid Sténo file: encryption parameters out of bounds");
    // The bounds themselves, and the export's costs, are accepted.
    for p in [crypt::KdfParams::MIN, crypt::KdfParams::EXPORT, crypt::KdfParams::MAX] {
        assert!(p.within_bounds(), "{p:?}");
    }
    assert_eq!(crypt::KdfParams::MIN, crypt::KdfParams { memory_kib: 19 * 1024, iterations: 2, parallelism: 1 });
    assert_eq!(crypt::KdfParams::MAX, crypt::KdfParams { memory_kib: 256 * 1024, iterations: 10, parallelism: 4 });
}

/// The container's version is read first: an unknown one is refused with « update Sténo » (its
/// header may differ), before the password is asked for. Version 0, a truncated file and an
/// oversized one are refused too, and what a file decrypts to is never read as protected again.
#[test]
fn protected_file_versions_and_sizes() {
    let update = "ce fichier vient d'une version plus récente de Sténo : mettez Sténo à jour";
    let newer = [&b"STENOENC\x02"[..], &[0; 100]].concat();
    assert_eq!(error(unlock(&newer, Some(PASSWORD))), update);
    assert_eq!(error(core().inspect_meeting_file(&newer, None)), update);
    assert_eq!(error(unlock(b"STENOENC\xff", None)), update, "nothing after the version byte");
    let zero = [&b"STENOENC\x00"[..], &[0; 100]].concat();
    assert_eq!(error(unlock(&zero, Some(PASSWORD))), "ce fichier n'est pas un fichier Sténo");
    let locked = protected(&small_file(), PASSWORD);
    for len in [8, crypt::HEADER_LEN, crypt::OVERHEAD - 1] {
        assert_eq!(error(unlock(&locked[..len], Some(PASSWORD))), "fichier Sténo invalide : fichier chiffré tronqué", "{len} bytes");
    }
    let mut big = locked.clone();
    big.resize(MAX_INPUT_BYTES + 1, 0);
    assert_eq!(error(unlock(&big, Some(PASSWORD))), "fichier Sténo trop volumineux (plus de 32 Mo)");
    assert_eq!(MAX_INPUT_BYTES, MAX_FILE_BYTES + 77);
    let twice = protected(&locked, PASSWORD);
    assert_eq!(error(unlock(&twice, Some(PASSWORD))), "ce fichier n'est pas un fichier Sténo");
}

/// A password has 8 to 1,024 characters (not bytes), any Unicode, and is used as typed. At export,
/// a refused password is refused first: the meeting gets no share id, no file is written.
#[test]
fn passwords_are_used_as_typed_within_their_length() {
    assert!(crypt::check_password("12345678").is_ok());
    assert_eq!(error(crypt::check_password("1234567")), "mot de passe trop court (au moins 8 caractères)");
    assert!(crypt::check_password(&"é".repeat(8)).is_ok());
    assert!(crypt::check_password(&"é".repeat(7)).is_err(), "14 bytes, 7 characters");
    assert!(crypt::check_password(&"🔒".repeat(1024)).is_ok());
    assert_eq!(error(crypt::check_password(&"a".repeat(1025))), "mot de passe trop long (plus de 1024 caractères)");
    let localize = |fr: &str| crate::i18n_messages::localize("en", fr);
    assert_eq!(localize("mot de passe trop court (au moins 8 caractères)"), "password too short (at least 8 characters)");
    assert_eq!(localize("mot de passe trop long (plus de 1024 caractères)"), "password too long (over 1024 characters)");

    let core = core_of("Camille Durand");
    sample(&core);
    for short in ["", "court", "1234567"] {
        assert_eq!(error(core.export_meeting_file(ID, true, Some(short))), "mot de passe trop court (au moins 8 caractères)", "{short:?}");
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("revue.steno");
    assert!(core.write_meeting_file(ID, true, Some(&"a".repeat(1025)), &path).is_err());
    assert!(!path.exists());
    assert_eq!(count(core.db(), "meeting_shares"), 0, "no share id given");

    // Spaces around it are part of it; a reader refuses a password outside the bounds too.
    let locked = protected(&small_file(), " espace autour ");
    assert_eq!(error(unlock(&locked, Some("espace autour"))), "mot de passe incorrect ou fichier endommagé");
    assert!(unlock(&locked, Some(" espace autour ")).is_ok());
    assert_eq!(error(unlock(&locked, Some("court"))), "mot de passe trop court (au moins 8 caractères)");
}

/// A protected file opened from its path (the app, a double-click): without its password, the
/// typed refusal; with it, the preview and the content as read, still protected, which the import
/// reads with the same password.
#[tokio::test]
async fn a_protected_file_is_opened_from_its_path() {
    use crate::api::dispatch;
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("revue.steno");
    let locked = protected(&small_file(), PASSWORD);
    std::fs::write(&path, &locked).unwrap();
    let core = core_of("Hugo Petit");
    assert!(PasswordRequired::find(&core.open_meeting_file(&path, None).unwrap_err()));
    let err = dispatch(&core, "open_meeting_file", json!({ "path": path })).await.unwrap_err();
    assert_eq!(err.code(), Some("password_required"));
    let opened = dispatch(&core, "open_meeting_file", json!({ "path": path, "password": PASSWORD })).await.unwrap();
    assert_eq!(decode_base64(opened["data"].as_str().unwrap()).unwrap(), locked, "as read, still protected");
    assert_eq!(opened["preview"]["sender"], "Camille Durand");
    let out = dispatch(&core, "import_meeting_file", json!({ "data": opened["data"], "password": PASSWORD })).await.unwrap();
    assert_eq!(out["status"], "created");
}

/// `--password-file`: the password is the file's first line, without its line break, as typed;
/// the file is read with a bound and must be text.
#[test]
fn the_password_file_gives_its_first_line() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, content: &[u8]| {
        let p = dir.path().join(name);
        std::fs::write(&p, content).unwrap();
        p
    };
    let read = |p: &Path| crypt::read_password_file(p).map(|pw| pw.as_str().to_string());
    assert_eq!(read(&file("unix", b"  mot de passe  \nsecond line\n")).unwrap(), "  mot de passe  ");
    assert_eq!(read(&file("crlf", b"synthetique-42\r\n")).unwrap(), "synthetique-42");
    assert_eq!(read(&file("no-break", "pâte à crêpes".as_bytes())).unwrap(), "pâte à crêpes");
    assert_eq!(read(&file("empty", b"")).unwrap(), "");
    assert_eq!(read(&file("max", &[b'a'; 4096])).unwrap().len(), 4096);
    let big = file("big", &[b'a'; 4097]);
    assert_eq!(error(read(&big)), format!("impossible de lire {}: contenu trop volumineux (plus de 4 Ko)", big.display()));
    let missing = dir.path().join("missing");
    assert!(error(read(&missing)).starts_with(&format!("impossible de lire {}", missing.display())));
    let binary = file("binary", &[0xff, 0xfe, b'\n']);
    assert_eq!(error(read(&binary)), format!("fichier de mot de passe illisible ({} n'est pas en UTF-8)", binary.display()));
}
