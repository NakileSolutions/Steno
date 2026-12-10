#![cfg(test)]
//! Merging a `.steno` meeting file into one of the recipient's meetings (issue #539): two people who
//! both listened to the same meeting, with made-up content.

use super::tests::{ID, core_of, count, edited, error, meeting, written_at};
use super::*;
use crate::core::{Core, RunScope};
use crate::db::{Db, NewSegment, NewSummary};
use crate::model::{JobKind, NewAction, ReportRef};

/// The recipient's own recording of the same meeting.
const TARGET: &str = "2026-11-24-1000-point-nova";

/// A sentence said `at` seconds after 10:00, by the wall clock, on a recording started at
/// `recorded_from` seconds after 10:00.
fn said(db: &Db, id: &str, (channel, speaker): (&str, &str), (at, recorded_from): (u32, u32), text: &str) {
    let t0 = f64::from(at - recorded_from);
    db.insert_segment(&NewSegment {
        meeting_id: id.into(),
        ts: format!("2026-11-24T10:{:02}:{:02}+01:00", at / 60, at % 60),
        t0: Some(t0),
        t1: Some(t0 + 3.0),
        channel: channel.into(),
        speaker: speaker.into(),
        text: text.into(),
        private: false,
        is_echo: false,
    })
    .unwrap();
}

/// A summary reference with an https link.
fn ticket(key: &str) -> ReportRef {
    ReportRef {
        kind: "ticket".into(),
        reference: key.into(),
        url: Some(format!("https://tickets.example.test/{key}")),
        ..Default::default()
    }
}

fn add_ref(db: &Db, meeting: &str, r: &ReportRef) {
    db.with(|c| {
        c.execute(
            "INSERT INTO report_refs (meeting_id, kind, ref, url, verified) VALUES (?1,?2,?3,?4,0)",
            rusqlite::params![meeting, r.kind, r.reference, r.url],
        )
    })
    .unwrap();
}

/// The sender: its recording started at 10:00; its own voice, one speaker of the call per label,
/// two decisions, two actions and two links.
fn sender() -> Core {
    let core = core_of("Camille Durand");
    let db = core.db();
    db.insert_meeting(&meeting(ID, "Revue Nova", "done")).unwrap();
    said(db, ID, ("them", "Eux-1"), (35, 0), "La migration du catalogue est terminée depuis lundi.");
    said(db, ID, ("me", "Moi"), (50, 0), "Il reste les tests de charge sur le catalogue.");
    said(db, ID, ("them", "Eux-2"), (70, 0), "Hugo prépare la note de version pour jeudi.");
    said(db, ID, ("me", "Moi"), (100, 0), "On garde la sortie au 15 décembre, sans exception.");
    db.save_report(ID, "# Revue Nova\n\n## En bref\nMigration terminée.", Some("fake"), None, false).unwrap();
    db.replace_decisions_actions(
        ID,
        &["Garder PostgreSQL".into(), "Sortie le 15 décembre".into()],
        &[
            NewAction { owner: Some("Inès".into()), text: "Publier la note de migration".into(), ..Default::default() },
            NewAction { owner: Some("Hugo".into()), text: "Préparer les tests de charge du catalogue".into(), ..Default::default() },
        ],
    )
    .unwrap();
    add_ref(db, ID, &ticket("NOVA-1"));
    add_ref(db, ID, &ticket("NOVA-2"));
    core
}

/// The sender's file, with its transcript, written at `at`.
fn file_of(sender: &Core, at: &str) -> Vec<u8> {
    written_at(&sender.export_meeting_file(ID, true, None).unwrap(), at)
}

/// The recipient: its recording of the same meeting started 30 s later; the sentences it heard of
/// the sender's (written its own way, a second later by its clock), one of its own, a decision, an
/// action and a link of its own. `Eux-2` is a speaker of its call it renamed.
fn recipient() -> Core {
    let core = core_of("Inès Garnier");
    core.write_summaries_automatically();
    let db = core.db();
    db.insert_meeting(&meeting(TARGET, "Point Nova", "done")).unwrap();
    said(db, TARGET, ("me", "Moi"), (36, 30), "la migration du catalogue est terminée depuis lundi");
    said(db, TARGET, ("them", "Eux-2"), (51, 30), "Il reste les tests de charge sur le catalogue");
    said(db, TARGET, ("me", "Moi"), (85, 30), "Je relance l'équipe sécurité demain matin.");
    db.rename_speaker(TARGET, "Eux-2", "Hugo Petit").unwrap();
    db.replace_decisions_actions(
        TARGET,
        &["garder postgresql.".into()],
        &[NewAction {
            owner: Some("Moi".into()),
            text: "Préparer les tests de charge du catalogue avant jeudi".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    add_ref(db, TARGET, &ticket("NOVA-1"));
    core
}

/// (text, speaker, channel, t0) of the meeting's transcript, in its order.
fn transcript(core: &Core, id: &str) -> Vec<(String, String, String, Option<f64>)> {
    core.db().segments(id, true, false).unwrap().into_iter().map(|s| (s.text, s.speaker, s.channel, s.t0)).collect()
}

fn report_jobs(core: &Core, id: &str) -> usize {
    core.db().pending_jobs().unwrap().into_iter().filter(|j| j.kind == JobKind::Report && j.meeting_id.as_deref() == Some(id)).count()
}

fn texts<T>(items: Vec<T>, text: impl Fn(T) -> String) -> Vec<String> {
    let mut t: Vec<String> = items.into_iter().map(text).collect();
    t.sort();
    t
}

/// Both transcripts together in the order of the wall clock, without the sentences on both sides
/// (the recipient's kept), the sender's on channel `them` with their names and labels of their own,
/// placed on the recipient's recording clock.
#[test]
fn two_transcripts_of_the_same_meeting_merge_in_time_order_without_duplicates() {
    let file = file_of(&sender(), "2026-11-25T08:00:00Z");
    let recipient = recipient();
    let out = recipient.merge_meeting_file(&file, None, TARGET).unwrap();
    assert_eq!((out.meeting_id.as_str(), out.sentences_added, out.sentences_skipped_as_duplicates), (TARGET, 2, 2));
    let t = transcript(&recipient, TARGET);
    assert_eq!(
        t.iter().map(|(text, ..)| text.as_str()).collect::<Vec<_>>(),
        [
            "la migration du catalogue est terminée depuis lundi",
            "Il reste les tests de charge sur le catalogue",
            "Hugo prépare la note de version pour jeudi.",
            "Je relance l'équipe sécurité demain matin.",
            "On garde la sortie au 15 décembre, sans exception.",
        ]
    );
    // The recipient's own sentences, as they were.
    assert_eq!((t[0].1.as_str(), t[0].2.as_str(), t[0].3), ("Moi", "me", Some(6.0)));
    assert_eq!((t[1].1.as_str(), t[3].3), ("Eux-2", Some(55.0)));
    // The sender's: on the recipient's clock (said 40 s and 70 s after its recording started).
    assert_eq!((t[2].2.as_str(), t[2].3), ("them", Some(40.0)));
    assert_eq!((t[4].1.as_str(), t[4].2.as_str(), t[4].3), ("Camille Durand", "them", Some(70.0)));
    // The sender's `Eux-2` is not the recipient's (renamed « Hugo Petit »): a label of its own.
    assert_eq!(t[2].1, "Eux-3");
    let speakers = recipient.db().speakers(TARGET).unwrap();
    assert!(speakers.iter().any(|s| s.label == "Eux-3" && s.display_name.is_none()), "{speakers:?}");
    assert!(speakers.iter().any(|s| s.label == "Eux-2" && s.display_name.as_deref() == Some("Hugo Petit")));
    // Its title, project and confidentiality stay; the sender's summary is not taken.
    let m = recipient.db().get_meeting(TARGET).unwrap().unwrap();
    assert_eq!((m.title.as_deref(), m.project_id, m.confidential), (Some("Point Nova"), None, false));
    assert!(recipient.db().get_report(TARGET).unwrap().is_none());
    assert_eq!(count(recipient.db(), "meetings"), 1);
}

/// Decisions, actions and links of the file that the meeting does not have are added (normalized
/// equality, or most of a text's 4-grams in one of the meeting's); they stay when the summary or the
/// correlation is written again, which leaves out its own duplicates of them.
#[test]
fn actions_decisions_and_links_are_added_without_duplicates_and_stay() {
    let file = file_of(&sender(), "2026-11-25T08:00:00Z");
    let recipient = recipient();
    let db = recipient.db();
    let out = recipient.merge_meeting_file(&file, None, TARGET).unwrap();
    assert_eq!((out.decisions_added, out.actions_added, out.refs_added), (1, 1, 1));
    assert_eq!(texts(db.decisions(TARGET).unwrap(), |d| d.text), ["Sortie le 15 décembre", "garder postgresql."]);
    assert_eq!(
        texts(db.actions(TARGET).unwrap(), |a| a.text),
        ["Préparer les tests de charge du catalogue avant jeudi", "Publier la note de migration"]
    );
    let added = db.actions(TARGET).unwrap().into_iter().find(|a| a.text == "Publier la note de migration").unwrap();
    assert_eq!((added.owner.as_deref(), added.status.as_str()), (Some("Inès"), "open"));
    assert_eq!(texts(db.refs(TARGET).unwrap(), |r| r.reference), ["NOVA-1", "NOVA-2"]);

    // The summary written again: the merged ones stay, once.
    let scope = RunScope { meeting: Some(TARGET.into()), ..Default::default() };
    db.save_summary(&NewSummary {
        meeting_id: TARGET,
        scope: &scope,
        markdown: "# Point Nova",
        provider: Some("fake"),
        model: None,
        decisions: &["Nouvelle décision".into()],
        actions: &[
            NewAction { text: "Publier la note de migration.".into(), ..Default::default() },
            NewAction { text: "Relancer l'équipe sécurité".into(), ..Default::default() },
        ],
        continued: &[],
        replaced: &[],
    })
    .unwrap();
    assert_eq!(texts(db.decisions(TARGET).unwrap(), |d| d.text), ["Nouvelle décision", "Sortie le 15 décembre"]);
    assert_eq!(texts(db.actions(TARGET).unwrap(), |a| a.text), ["Publier la note de migration", "Relancer l'équipe sécurité"]);
    // A correlation written again: the merged link stays, once.
    db.save_correlation(TARGET, &scope, "# Point Nova", ("fake", None), &[ticket("NOVA-2"), ticket("NOVA-3")]).unwrap();
    assert_eq!(texts(db.refs(TARGET).unwrap(), |r| r.reference), ["NOVA-2", "NOVA-3"]);
}

/// After a merge that added something, a new summary is queued as « Régénérer » queues one; none
/// when nothing was added. A confidential meeting stays confidential: its summary is the local AI's
/// only, and without it none is queued (no AI call).
#[test]
fn a_new_summary_is_queued_and_a_confidential_meeting_only_gets_the_local_ai() {
    let sender = sender();
    let file = file_of(&sender, "2026-11-25T08:00:00Z");
    let recipient = recipient();
    assert_eq!(report_jobs(&recipient, TARGET), 0);
    let mut events = recipient.subscribe();
    assert!(recipient.merge_meeting_file(&file, None, TARGET).unwrap().summary_queued);
    assert_eq!(report_jobs(&recipient, TARGET), 1);
    assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, crate::events::CoreEvent::MeetingsChanged)));
    // The same file again: nothing new, no other summary.
    let again = recipient.merge_meeting_file(&file, None, TARGET).unwrap();
    assert_eq!((again.sentences_added, again.decisions_added, again.actions_added, again.summary_queued), (0, 0, 0, false));
    assert_eq!(report_jobs(&recipient, TARGET), 1);

    // A confidential meeting, local summaries turned off: merged, still confidential, no summary.
    let secret = core_of("Inès Garnier");
    let mut s = secret.settings();
    s.privacy.confidential_local_summary = false;
    secret.save_settings(s).unwrap();
    secret.db().insert_meeting(&meeting(TARGET, "Point Nova", "done")).unwrap();
    secret.set_confidential(TARGET, true).unwrap();
    let out = secret.merge_meeting_file(&file, None, TARGET).unwrap();
    assert_eq!((out.sentences_added, out.summary_queued), (4, false));
    assert_eq!(report_jobs(&secret, TARGET), 0);
    let m = secret.db().get_meeting(TARGET).unwrap().unwrap();
    assert!(m.confidential);
    // Its summary, when the local AI is on and ready, is that AI's, whatever the settings' agent.
    assert_eq!(crate::report::origin(&secret.inner, &m).unwrap().agent, crate::local_model::AGENT_ID);
    assert_eq!(error(secret.export_meeting_file(TARGET, true, None)), "réunion confidentielle : partage impossible");
}

/// A meeting being listened to or planned is never a target; nothing is written then.
#[test]
fn a_live_or_planned_meeting_is_refused() {
    let file = file_of(&sender(), "2026-11-25T08:00:00Z");
    let recipient = core_of("Inès Garnier");
    let db = recipient.db();
    db.insert_meeting(&meeting("2026-11-24-1000-live", "Point Nova", "live")).unwrap();
    db.insert_meeting(&meeting("2026-11-24-1000-planned", "Point Nova", "planned")).unwrap();
    assert_eq!(error(recipient.merge_meeting_file(&file, None, "2026-11-24-1000-live")), "la réunion est encore en cours");
    assert_eq!(error(recipient.merge_meeting_file(&file, None, "2026-11-24-1000-planned")), "cette réunion n'a pas encore eu lieu");
    assert_eq!(error(recipient.merge_meeting_file(&file, None, "unknown")), "réunion introuvable");
    for table in ["segments", "decisions", "actions", "report_refs", "meeting_merges", "jobs"] {
        assert_eq!(count(db, table), 0, "{table}");
    }
    // Nor a meeting whose summary is being written: that summary would not have the file's content.
    db.insert_meeting(&meeting(TARGET, "Point Nova", "processing")).unwrap();
    let job = db.enqueue_job(JobKind::Report, Some(TARGET), &serde_json::json!({})).unwrap();
    assert_eq!(db.claim_job(&[JobKind::Report]).unwrap().unwrap().id, job);
    assert_eq!(error(recipient.merge_meeting_file(&file, None, TARGET)), "un compte rendu est déjà en cours de rédaction");
    assert_eq!(count(db, "segments"), 0);
}

/// Merging into a confidential meeting keeps it confidential; a file the recipient would import as
/// confidential (an excluded word in its title) never goes into a meeting that is not.
#[test]
fn a_confidential_file_only_goes_into_a_confidential_meeting() {
    let file = file_of(&sender(), "2026-11-25T08:00:00Z");
    let recipient = recipient();
    let mut s = recipient.settings();
    s.privacy.excluded_titles = vec!["nova".into()];
    recipient.save_settings(s).unwrap();
    // The recipient's own meeting has the same word, but it is not confidential.
    recipient.db().set_confidential(TARGET, false).unwrap();
    assert_eq!(
        error(recipient.merge_meeting_file(&file, None, TARGET)),
        "ce fichier serait confidentiel (mot exclu dans son titre) : fusionnez-le dans une réunion confidentielle"
    );
    assert_eq!(count(recipient.db(), "meeting_merges"), 0);
    assert_eq!(transcript(&recipient, TARGET).len(), 3);
    recipient.set_confidential(TARGET, true).unwrap();
    assert_eq!(recipient.merge_meeting_file(&file, None, TARGET).unwrap().sentences_added, 2);
    assert!(recipient.db().get_meeting(TARGET).unwrap().unwrap().confidential);
}

/// The file's share id goes with the meeting it was merged into: opened again, the file is that
/// meeting (no new one); it cannot go into another meeting, and a file already one of the user's
/// meetings cannot be merged.
#[test]
fn the_same_file_opened_again_opens_the_merged_meeting() {
    let sender = sender();
    let file = file_of(&sender, "2026-11-25T08:00:00Z");
    let recipient = recipient();
    assert!(recipient.inspect_meeting_file(&file, None).unwrap().existing.is_none());
    recipient.merge_meeting_file(&file, None, TARGET).unwrap();
    let preview = recipient.inspect_meeting_file(&file, None).unwrap();
    assert_eq!(
        preview.existing,
        Some(ExistingMeeting { meeting_id: TARGET.into(), newer: false, from: Some("Camille Durand".into()), merged: true })
    );
    assert_eq!(preview.meetings[0].existing, preview.existing);
    assert!(preview.merge_candidates.is_empty());
    let done = recipient.import_meeting_file(&file, None, &ImportOptions::default()).unwrap();
    assert_eq!(done, ImportOutcome { meeting_id: TARGET.into(), status: ImportStatus::Existing });
    assert_eq!(count(recipient.db(), "meetings"), 1);
    assert!(recipient.db().meeting_import(TARGET).unwrap().is_none(), "still the recipient's own meeting");

    recipient.db().insert_meeting(&meeting("2026-11-24-1100-autre", "Autre", "done")).unwrap();
    assert_eq!(
        error(recipient.merge_meeting_file(&file, None, "2026-11-24-1100-autre")),
        "ce fichier a déjà été fusionné dans une autre réunion"
    );
    // A file imported as a new meeting, then merged: refused.
    let other = core_of("Hugo Petit");
    other.db().insert_meeting(&meeting(TARGET, "Point Nova", "done")).unwrap();
    other.import_meeting_file(&file, None, &ImportOptions::default()).unwrap();
    assert_eq!(error(other.merge_meeting_file(&file, None, TARGET)), "ce fichier est déjà une autre réunion : ouvrez-la");
    // The sender's own file into its own meeting.
    assert_eq!(error(sender.merge_meeting_file(&file, None, ID)), "ce fichier est déjà cette réunion");
    // A project file is imported, not merged.
    let p = sender.create_project("Nova").unwrap().project.id;
    sender.set_meeting_project(ID, Some(p)).unwrap();
    let project = sender.export_project_file(p, true, None).unwrap().bytes;
    assert_eq!(error(recipient.merge_meeting_file(&project, None, TARGET)), "ce fichier Sténo contient un projet, pas une réunion");
}

/// A newer export of the merged file merges again: only what the meeting does not have yet is added
/// (its new sentences, with the labels given the first time, its new decisions and actions), nothing
/// of the meeting is removed; through `merge_meeting_file`, or `import_meeting_file` with `update`.
#[test]
fn a_newer_export_merges_only_its_new_content() {
    let sender = sender();
    let first = file_of(&sender, "2026-11-25T08:00:00Z");
    let recipient = recipient();
    recipient.merge_meeting_file(&first, None, TARGET).unwrap();
    let before = transcript(&recipient, TARGET);

    said(sender.db(), ID, ("them", "Eux-2"), (130, 0), "Hugo envoie la note de version vendredi matin.");
    let db = sender.db();
    db.replace_decisions_actions(
        ID,
        &["Garder PostgreSQL".into(), "Sortie le 15 décembre".into(), "Geler le périmètre le 1er décembre".into()],
        &[
            NewAction { owner: Some("Inès".into()), text: "Publier la note de migration".into(), ..Default::default() },
            NewAction { owner: Some("Hugo".into()), text: "Préparer les tests de charge du catalogue".into(), ..Default::default() },
            NewAction { owner: Some("Hugo".into()), text: "Envoyer la note de version".into(), ..Default::default() },
        ],
    )
    .unwrap();
    let newer = file_of(&sender, "2026-11-25T09:00:00Z");
    let preview = recipient.inspect_meeting_file(&newer, None).unwrap();
    assert_eq!(preview.existing.as_ref().map(|e| (e.newer, e.merged)), Some((true, true)));
    let out = recipient.merge_meeting_file(&newer, None, TARGET).unwrap();
    assert_eq!(
        (out.sentences_added, out.sentences_skipped_as_duplicates, out.decisions_added, out.actions_added, out.refs_added),
        (1, 4, 1, 1, 0)
    );
    let after = transcript(&recipient, TARGET);
    assert_eq!(after.len(), before.len() + 1);
    assert!(before.iter().all(|s| after.contains(s)), "nothing of the meeting removed or changed");
    let last = after.last().unwrap();
    assert_eq!((last.0.as_str(), last.1.as_str()), ("Hugo envoie la note de version vendredi matin.", "Eux-3"));
    assert!(recipient.db().actions(TARGET).unwrap().iter().any(|a| a.text == "Préparer les tests de charge du catalogue avant jeudi"));
    assert!(!recipient.inspect_meeting_file(&newer, None).unwrap().existing.unwrap().newer);

    // Newer again, through the update of an import.
    said(sender.db(), ID, ("me", "Moi"), (160, 0), "Je préviens le support de la date de sortie.");
    let third = file_of(&sender, "2026-11-25T10:00:00Z");
    let kept = recipient.import_meeting_file(&third, None, &ImportOptions::default()).unwrap();
    assert_eq!(kept.status, ImportStatus::Existing);
    assert_eq!(transcript(&recipient, TARGET).len(), after.len());
    let jobs = report_jobs(&recipient, TARGET);
    recipient.db().with(|c| c.execute("DELETE FROM jobs", [])).unwrap();
    assert_eq!(jobs, 1);
    let updated = recipient.import_meeting_file(&third, None, &ImportOptions { update: true, ..Default::default() }).unwrap();
    assert_eq!(updated, ImportOutcome { meeting_id: TARGET.into(), status: ImportStatus::Updated });
    let t = transcript(&recipient, TARGET);
    assert_eq!((t.len(), t.last().map(|s| s.0.as_str())), (after.len() + 1, Some("Je préviens le support de la date de sortie.")));
    assert_eq!(report_jobs(&recipient, TARGET), 1, "a new summary, as after a merge");
}

/// A meeting the file was imported as, that took in a merge, is only added to by a newer export of
/// its own file: the merged content stays.
#[test]
fn an_imported_meeting_that_took_in_a_merge_is_never_replaced() {
    let sender = sender();
    let recipient = core_of("Inès Garnier");
    let imported = recipient.import_meeting_file(&file_of(&sender, "2026-11-25T08:00:00Z"), None, &ImportOptions::default()).unwrap();
    // A third person's file of the same meeting, merged into it.
    let third = core_of("Hugo Petit");
    third.db().insert_meeting(&meeting(TARGET, "Point Nova", "done")).unwrap();
    said(third.db(), TARGET, ("me", "Moi"), (200, 0), "Je mets à jour le planning de recette ce soir.");
    let merged = written_at(&third.export_meeting_file(TARGET, true, None).unwrap(), "2026-11-25T08:00:00Z");
    assert_eq!(recipient.merge_meeting_file(&merged, None, &imported.meeting_id).unwrap().sentences_added, 1);

    said(sender.db(), ID, ("them", "Eux-1"), (300, 0), "Dernier point : la démo client est confirmée.");
    let newer = file_of(&sender, "2026-11-25T09:00:00Z");
    let out = recipient.import_meeting_file(&newer, None, &ImportOptions { update: true, ..Default::default() }).unwrap();
    assert_eq!(out.status, ImportStatus::Updated);
    let t: Vec<String> = transcript(&recipient, &imported.meeting_id).into_iter().map(|s| s.0).collect();
    assert_eq!(t.len(), 6, "{t:?}");
    assert!(t.contains(&"Je mets à jour le planning de recette ce soir.".to_string()));
    assert!(t.contains(&"Dernier point : la démo client est confirmée.".to_string()));
    // Its labels stay those of its own file.
    let sp = recipient.db().segments(&imported.meeting_id, false, false).unwrap();
    assert!(sp.iter().any(|s| s.text.starts_with("Dernier point") && s.speaker == "Eux-1"));
}

/// The meetings proposed for a merge: those that took place at the same time, the longest overlap
/// first, never a planned one nor one being listened to; none without an overlap.
#[test]
fn merge_candidates_are_the_meetings_at_the_same_time_best_overlap_first() {
    let file = file_of(&sender(), "2026-11-25T08:00:00Z");
    let recipient = core_of("Inès Garnier");
    let db = recipient.db();
    let at = |id: &str, (start, end): (&str, Option<&str>), status: &str, confidential: bool| {
        let mut m = meeting(id, id, status);
        m.started_at = format!("2026-11-24T{start}:00+01:00");
        m.ended_at = end.map(|e| format!("2026-11-24T{e}:00+01:00"));
        m.confidential = confidential;
        db.insert_meeting(&m).unwrap();
    };
    assert!(recipient.inspect_meeting_file(&file, None).unwrap().merge_candidates.is_empty(), "no meeting at all");
    at("half-hour", ("09:30", Some("10:30")), "done", false);
    at("five-minutes", ("10:40", Some("11:30")), "done", false);
    at("later", ("11:00", Some("12:00")), "done", false);
    at("touching", ("10:45", Some("11:00")), "done", false);
    at("live", ("10:00", None), "live", false);
    at("planned", ("10:00", Some("10:45")), "planned", false);
    at("secret", ("10:00", Some("10:45")), "done", true);
    let candidates = recipient.inspect_meeting_file(&file, None).unwrap().merge_candidates;
    assert_eq!(
        candidates.iter().map(|c| (c.meeting_id.as_str(), c.overlap_seconds, c.confidential)).collect::<Vec<_>>(),
        [("secret", 2700, true), ("half-hour", 1800, false), ("five-minutes", 300, false)]
    );
    // The same file, on another day: no overlap, nothing proposed.
    let elsewhere = edited(&file, |name, json| {
        if name.starts_with("meetings/") {
            json["started_at"] = "2026-11-23T10:00:00+01:00".into();
            json["ended_at"] = "2026-11-23T10:45:00+01:00".into();
        }
    });
    assert!(recipient.inspect_meeting_file(&elsewhere, None).unwrap().merge_candidates.is_empty());
}

/// Without automatic writing, a merge queues no summary: the user writes it when they want.
#[test]
fn no_summary_after_a_merge_without_automatic_writing() {
    let recipient = recipient();
    let mut s = recipient.settings();
    s.report.auto_summary = false;
    recipient.save_settings(s).unwrap();
    let out = recipient.merge_meeting_file(&file_of(&sender(), "2026-11-25T08:00:00Z"), None, TARGET).unwrap();
    assert!(out.sentences_added > 0 && !out.summary_queued);
    assert_eq!(report_jobs(&recipient, TARGET), 0);
}

/// Through the API, as the interface and `steno serve` call it: base64 and `meetingId`.
#[tokio::test]
async fn api_merge_meeting_file() {
    use crate::api::{ApiError, dispatch};
    use serde_json::json;
    let sender = sender();
    let recipient = recipient();
    let data = encode_base64(&file_of(&sender, "2026-11-25T08:00:00Z"));
    let preview = dispatch(&recipient, "inspect_meeting_file", json!({ "data": data })).await.unwrap();
    assert_eq!(preview["merge_candidates"][0]["meeting_id"], TARGET);
    assert_eq!(preview["merge_candidates"][0]["overlap_seconds"], 2700);
    let out = dispatch(&recipient, "merge_meeting_file", json!({ "data": data, "meetingId": TARGET })).await.unwrap();
    assert_eq!(
        out,
        json!({
            "meeting_id": TARGET, "sentences_added": 2, "sentences_skipped_as_duplicates": 2, "actions_added": 1,
            "decisions_added": 1, "refs_added": 1, "summary_queued": true
        })
    );
    let preview = dispatch(&recipient, "inspect_meeting_file", json!({ "data": data })).await.unwrap();
    assert_eq!(preview["existing"], json!({ "meeting_id": TARGET, "newer": false, "from": "Camille Durand", "merged": true }));
    assert!(matches!(dispatch(&recipient, "merge_meeting_file", json!({ "data": data })).await, Err(ApiError::InvalidArgument(_))));
    let locked = encode_base64(&protect(&file_of(&sender, "2026-11-25T08:00:00Z"), "synthétique-42").unwrap());
    let err = dispatch(&recipient, "merge_meeting_file", json!({ "data": locked, "meetingId": TARGET })).await.unwrap_err();
    assert_eq!(err.code(), Some("password_required"));
}

/// The sentences a merge adds were never recorded here: the meeting's kept audio (D-004) lists them
/// as having no audio, so that a click never plays someone else's speech at their time. Its own
/// sentences stay playable, and the kept file is untouched.
#[test]
fn merged_sentences_have_no_kept_audio() {
    let file = file_of(&sender(), "2026-11-25T08:00:00Z");
    let recipient = recipient();
    let db = recipient.db();
    assert!(db.keep_meeting_audio(TARGET).unwrap());
    assert!(db.set_meeting_audio_file(TARGET, "point-nova.m4a", "audio/mp4", 4_000, 90.0, &[]).unwrap());
    assert!(recipient.meeting_audio(TARGET).unwrap().no_audio.is_empty());

    recipient.merge_meeting_file(&file, None, TARGET).unwrap();
    let audio = recipient.meeting_audio(TARGET).unwrap();
    assert_eq!((audio.state.as_str(), audio.bytes), ("kept", 4_000));
    let segments = db.segments(TARGET, true, false).unwrap();
    let silent: Vec<&str> = segments.iter().filter(|s| audio.no_audio.contains(&s.id)).map(|s| s.text.as_str()).collect();
    assert_eq!(silent, ["Hugo prépare la note de version pour jeudi.", "On garde la sortie au 15 décembre, sans exception."]);
    assert_eq!(segments.len() - silent.len(), 3, "the recipient's own sentences stay playable");
}
