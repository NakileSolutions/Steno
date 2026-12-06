#![cfg(test)]
//! Meeting and summary times keep the offset of the moment they were written (travel, DST
//! change): they are compared and sorted as instants, never as text.

use super::*;
use crate::model::*;

/// A meeting in Paris: 08:00 UTC.
const PARIS: &str = "2026-11-30T09:00:00+01:00";
/// A meeting in New York the same day: 13:30 UTC, later, although its text sorts first.
const NEW_YORK: &str = "2026-11-30T08:30:00-05:00";

fn insert(db: &Db, id: &str, started_at: &str, status: &str, project_id: Option<i64>) {
    db.insert_meeting(&Meeting {
        id: id.into(),
        title: Some("Comité Orion".into()),
        title_source: Some("user".into()),
        started_at: started_at.into(),
        ended_at: None,
        status: status.into(),
        confidential: false,
        agent_provider: None,
        agent_session_id: None,
        correlation: None,
        call_app: None,
        project_id,
    })
    .unwrap();
}

fn action(text: &str) -> NewAction {
    NewAction { owner: None, text: text.into(), due: None }
}

#[test]
fn meetings_are_listed_by_instant_whatever_their_offset() {
    let db = Db::open_in_memory().unwrap();
    insert(&db, "paris", PARIS, "done", None);
    insert(&db, "new-york", NEW_YORK, "done", None);
    let listed: Vec<String> = db.list_meetings(&MeetingFilter::default()).unwrap().into_iter().map(|m| m.meeting.id).collect();
    assert_eq!(listed, ["new-york", "paris"], "newest first");
    assert_eq!(db.recent_meeting_ids(1).unwrap(), ["new-york"]);

    // The format of the most recent meeting of the same title.
    db.set_meeting_context("paris", "", Some("daily")).unwrap();
    db.set_meeting_context("new-york", "", Some("mail")).unwrap();
    insert(&db, "next", "2026-12-01T09:00:00+01:00", "live", None);
    assert_eq!(db.template_for_title("Comité Orion", "next").unwrap().as_deref(), Some("mail"));

    // Two meetings left live (the app was killed): the most recent one is the current one.
    db.set_meeting_status("paris", "live").unwrap();
    db.set_meeting_status("new-york", "live").unwrap();
    db.set_meeting_status("next", "done").unwrap();
    assert_eq!(db.live_meeting().unwrap().map(|m| m.id).as_deref(), Some("new-york"));
}

#[test]
fn earlier_project_meetings_are_found_by_instant() {
    let db = Db::open_in_memory().unwrap();
    let p = db.insert_project("Orion").unwrap();
    insert(&db, "paris", PARIS, "done", Some(p));
    insert(&db, "new-york", NEW_YORK, "done", Some(p));
    db.save_report("paris", "Compte rendu de Paris", None, None, false).unwrap();
    db.save_report("new-york", "Compte rendu de New York", None, None, false).unwrap();
    db.replace_decisions_actions("paris", &["Garder Postgres".into()], &[action("Relire le devis")]).unwrap();
    db.replace_decisions_actions("new-york", &["Passer à SQLite".into()], &[action("Envoyer la maquette")]).unwrap();

    // New York's summary is written from Paris, the meeting held before it.
    assert_eq!(db.previous_project_report(p, "new-york").unwrap().as_deref(), Some("Compte rendu de Paris"));
    assert_eq!(db.previous_project_report(p, "paris").unwrap(), None, "nothing was held before Paris");
    let carried: Vec<String> = db.open_actions_before(p, "new-york").unwrap().into_iter().map(|a| a.text).collect();
    assert_eq!(carried, ["Relire le devis"]);
    assert!(db.open_actions_before(p, "paris").unwrap().is_empty());
    let standing: Vec<String> = db.standing_decisions_before(p, "new-york").unwrap().into_iter().map(|d| d.text).collect();
    assert_eq!(standing, ["Garder Postgres"]);
    assert!(db.standing_decisions_before(p, "paris").unwrap().is_empty());

    // The brief before a meeting shows the last one held before it.
    let last = |before: &str| db.last_project_meeting(p, before, None).unwrap().map(|m| m.id);
    assert_eq!(last("2026-11-30T10:00:00+00:00").as_deref(), Some("paris"), "10:00 UTC: New York has not started");
    assert_eq!(last("2026-11-30T15:00:00+01:00").as_deref(), Some("new-york"), "14:00 UTC");
}

#[test]
fn project_lists_follow_instants() {
    let db = Db::open_in_memory().unwrap();
    let orion = db.insert_project("Orion").unwrap();
    let vega = db.insert_project("Vega").unwrap();
    insert(&db, "paris", PARIS, "done", Some(orion));
    insert(&db, "new-york", NEW_YORK, "done", Some(orion));
    // Planned for 08:00 and 13:30 UTC on 7 December.
    insert(&db, "planned-paris", "2026-12-07T09:00:00+01:00", "planned", Some(orion));
    insert(&db, "planned-new-york", "2026-12-07T08:30:00-05:00", "planned", Some(orion));
    // 10:00 UTC on 30 November: after Paris, before New York, although its text sorts last. Planned
    // meetings do not count in the order (#206).
    insert(&db, "vega", "2026-11-30T10:00:00+00:00", "done", Some(vega));
    db.save_report("paris", "Paris", None, None, false).unwrap();
    db.save_report("new-york", "New York", None, None, false).unwrap();
    db.replace_decisions_actions("paris", &["Garder Postgres".into()], &[action("Relire le devis")]).unwrap();
    db.replace_decisions_actions("new-york", &["Passer à SQLite".into()], &[action("Envoyer la maquette")]).unwrap();

    let projects = db.list_projects(false).unwrap();
    assert_eq!(projects.iter().map(|p| p.project.id).collect::<Vec<_>>(), [orion, vega], "most recent meeting first");
    assert_eq!(projects[0].last_meeting_at.as_deref(), Some(NEW_YORK));
    assert_eq!(projects[0].next_meeting_at.as_deref(), Some("2026-12-07T09:00:00+01:00"));

    let reports: Vec<String> = db.project_reports(orion).unwrap().into_iter().map(|r| r.meeting_id).collect();
    assert_eq!(reports, ["new-york", "paris"], "newest first");
    let exported: Vec<String> = db.project_reports_for_export(orion).unwrap().into_iter().map(|r| r.started_at).collect();
    assert_eq!(exported, [PARIS, NEW_YORK], "oldest first");
    assert_eq!(db.project_meeting_ids(orion).unwrap(), ["paris", "new-york", "planned-paris", "planned-new-york"]);
    let recent: Vec<String> = db.recent_project_meetings().unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(recent, ["planned-new-york", "planned-paris", "new-york", "vega", "paris"]);

    let actions: Vec<String> = db.readable_open_actions(orion).unwrap().into_iter().map(|a| a.text).collect();
    assert_eq!(actions, ["Envoyer la maquette", "Relire le devis"], "most recent meeting first");
    let filter = ActionFilter { project_id: Some(orion), ..Default::default() };
    let actions: Vec<String> = db.list_actions(&filter).unwrap().into_iter().map(|a| a.text).collect();
    assert_eq!(actions, ["Envoyer la maquette", "Relire le devis"]);
    let decisions: Vec<String> = db.list_decisions(None, Some(orion)).unwrap().into_iter().map(|d| d.text).collect();
    assert_eq!(decisions, ["Passer à SQLite", "Garder Postgres"]);
}

#[test]
fn titled_meetings_without_project_newest_first() {
    let db = Db::open_in_memory().unwrap();
    insert(&db, "paris", PARIS, "done", None);
    insert(&db, "new-york", NEW_YORK, "done", None);
    let ids: Vec<String> = db.titled_meetings_without_project().unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["new-york", "paris"]);
}

#[test]
fn retention_cutoff_compares_instants() {
    let db = Db::open_in_memory().unwrap();
    let p = db.insert_project("Orion").unwrap();
    // 05:30 UTC: before the cutoff, although its text is after it.
    insert(&db, "tokyo", "2026-11-30T10:30:00+05:00", "done", None);
    insert(&db, "new-york", NEW_YORK, "done", None);
    insert(&db, "project-tokyo", "2026-11-30T10:30:00+05:00", "done", Some(p));
    insert(&db, "project-new-york", NEW_YORK, "done", Some(p));
    for id in ["tokyo", "new-york", "project-tokyo", "project-new-york"] {
        db.insert_segment(&NewSegment {
            meeting_id: id.into(),
            ts: crate::now_iso(),
            t0: Some(1.0),
            t1: Some(2.0),
            channel: "them".into(),
            speaker: "Eux".into(),
            text: "Bonjour".into(),
            private: false,
            is_echo: false,
        })
        .unwrap();
    }
    // 09:00 UTC.
    let cutoff = "2026-11-30T10:00:00+01:00";
    assert_eq!(db.purge_project_transcripts_before(p, cutoff).unwrap(), 1);
    assert!(db.segments("project-tokyo", true, true).unwrap().is_empty(), "held before the cutoff");
    assert_eq!(db.segments("project-new-york", true, true).unwrap().len(), 1, "held after the cutoff");
    assert_eq!(db.purge_transcripts_before(cutoff).unwrap(), 1);
    assert!(db.segments("tokyo", true, true).unwrap().is_empty());
    assert_eq!(db.segments("new-york", true, true).unwrap().len(), 1);
}

#[test]
fn project_status_is_stale_after_a_later_summary_across_a_dst_change() {
    let db = Db::open_in_memory().unwrap();
    let p = db.insert_project("Orion").unwrap();
    insert(&db, "paris", PARIS, "done", Some(p));
    db.save_report("paris", "Compte rendu", None, None, false).unwrap();
    db.save_project_status(p, "## Où en est le projet\n- Export en recette", None).unwrap();
    let stale = |status_at: &str, report_at: &str| {
        db.with(|c| c.execute("UPDATE project_status SET updated_at=?1", [status_at])).unwrap();
        db.with(|c| c.execute("UPDATE reports SET generated_at=?1", [report_at])).unwrap();
        db.project_status(p).unwrap().unwrap().stale
    };
    // Paris, 25 October 2026: 02:50 summer time (00:50 UTC), then 02:10 winter time (01:10 UTC).
    assert!(stale("2026-10-25T02:50:00+02:00", "2026-10-25T02:10:00+01:00"), "summary written after the status");
    assert!(!stale("2026-10-25T02:10:00+01:00", "2026-10-25T02:50:00+02:00"), "summary written before the status");
}
