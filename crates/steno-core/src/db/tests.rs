use super::search::{fts_query, fts_query_any};
use super::*;
use crate::model::*;
use crate::now_iso;

fn meeting(id: &str, title: &str) -> Meeting {
    Meeting {
        id: id.into(),
        title: Some(title.into()),
        title_source: Some("user".into()),
        started_at: "2026-11-26T10:30:00+01:00".into(),
        ended_at: None,
        status: "live".into(),
        confidential: false,
        agent_provider: None,
        agent_session_id: None,
        correlation: Some(CorrelationMode::OnDemand),
        call_app: None,
        project_id: None,
    }
}

fn seg(mid: &str, ch: &str, text: &str, private: bool) -> NewSegment {
    NewSegment {
        meeting_id: mid.into(),
        ts: now_iso(),
        t0: Some(1.0),
        t1: Some(2.0),
        channel: ch.into(),
        speaker: if ch == "me" { "Moi".into() } else { "Eux".into() },
        text: text.into(),
        private,
        is_echo: false,
    }
}

#[test]
fn format_repris_des_reunions_du_meme_titre() {
    let db = Db::open_in_memory().unwrap();
    let mut old = meeting("m1", "Daily équipe 12/11");
    old.started_at = "2026-11-12T09:30:00+01:00".into();
    db.insert_meeting(&old).unwrap();
    db.set_meeting_context("m1", "", Some("daily")).unwrap();
    let mut guess = meeting("m2", "Daily équipe");
    guess.title_source = Some("inferred".into());
    guess.started_at = "2026-11-20T09:30:00+01:00".into();
    db.insert_meeting(&guess).unwrap();
    db.set_meeting_context("m2", "", Some("mail")).unwrap();
    db.insert_meeting(&meeting("m3", "DAILY Équipe 19/11 | Microsoft Teams")).unwrap();
    // Le titre déduit (m2) ne compte pas ; m1 donne « daily ».
    assert_eq!(db.template_for_title("DAILY Équipe 19/11 | Microsoft Teams", "m3").unwrap().as_deref(), Some("daily"));
    assert_eq!(db.template_for_title("Point client", "m3").unwrap(), None);
    assert_eq!(db.template_for_title("27/11", "m3").unwrap(), None);
}

#[test]
fn confidential_meetings_never_sent_to_the_ai() {
    let db = Db::open_in_memory().unwrap();
    db.insert_meeting(&meeting("pub", "Daily ORION")).unwrap();
    db.insert_meeting(&meeting("conf", "Point RH")).unwrap();
    db.insert_segment(&seg("pub", "them", "Le verrou de créneau est prêt", false)).unwrap();
    db.insert_segment(&seg("conf", "them", "Le verrou de créneau et le salaire de Marie", false)).unwrap();
    db.save_report("conf", "# Point RH\n\nverrou de créneau, augmentation de Marie", None, None, false).unwrap();
    db.set_confidential("conf", true).unwrap();
    let ids = |hits: Vec<SearchHit>| hits.into_iter().map(|h| h.meeting_id).collect::<Vec<_>>();
    assert!(ids(db.search("verrou creneau", 10).unwrap()).contains(&"conf".to_string()), "the user finds their own meetings");
    let ai = ids(db.search_relevant("qu'a-t-on dit du verrou de créneau ?", 20).unwrap());
    assert!(ai.contains(&"pub".to_string()));
    assert!(!ai.contains(&"conf".to_string()), "no confidential excerpt for the agent: {ai:?}");
    assert!(!ids(db.search_public("augmentation", 10).unwrap()).contains(&"conf".to_string()));
    assert_eq!(db.confidential_meeting_ids().unwrap().into_iter().collect::<Vec<_>>(), ["conf"]);
}

#[test]
fn segments_fts_et_apartes() {
    let db = Db::open_in_memory().unwrap();
    db.insert_meeting(&meeting("m1", "Daily ORION")).unwrap();
    let s1 = db.insert_segment(&seg("m1", "them", "Le verrou de créneau bloque ms-booking", false)).unwrap();
    let s2 = db.insert_segment(&seg("m1", "me", "Phrase privée sur l'évaluation", true)).unwrap();
    assert_eq!(s1.seq, 1);
    assert_eq!(s2.seq, 2);
    let hits = db.search("verrou creneau", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].snippet.contains("verrou de créneau"));
    assert!(db.search("évaluation", 10).unwrap().is_empty(), "les apartés ne sont pas cherchables");
    assert_eq!(db.segments("m1", false, false).unwrap().len(), 1);
    // accents ignorés
    assert_eq!(db.search("verrou de créneau Ms-Booking", 10).unwrap().len(), 1);
    let list = db.list_meetings(&MeetingFilter { query: Some("creneau".into()), ..Default::default() }).unwrap();
    assert_eq!(list.len(), 1);
    assert!(list[0].snippet.as_deref().unwrap_or("").contains("créneau"));
}

#[test]
fn search_hits_name_the_sentence_they_come_from() {
    let db = Db::open_in_memory().unwrap();
    db.insert_meeting(&meeting("m1", "Daily ORION")).unwrap();
    db.insert_segment(&seg("m1", "them", "Bonjour à tous", false)).unwrap();
    let s = db.insert_segment(&seg("m1", "them", "On garde la date du douze mars", false)).unwrap();
    db.save_report("m1", "# Daily ORION\n\nLa date du douze mars est gardée", None, None, false).unwrap();
    let hits = db.search("douze mars", 10).unwrap();
    let seg_hit = hits.iter().find(|h| h.kind == "segment").unwrap();
    assert_eq!(seg_hit.segment_id, Some(s.id), "the transcript can open at this sentence");
    let rep_hit = hits.iter().find(|h| h.kind == "report").unwrap();
    assert_eq!(rep_hit.segment_id, None);
}

#[test]
fn fts_ignores_tokens_without_letters_or_digits() {
    assert_eq!(fts_query("Daily - Équipe").as_deref(), Some("\"Daily\"* \"Équipe\"*"));
    assert_eq!(fts_query("---"), None);
    assert_eq!(fts_query("_ -"), None);
    assert_eq!(fts_query_any("Nova --- ___ planning").as_deref(), Some("\"Nova\"* OR \"planning\"*"));
    let db = Db::open_in_memory().unwrap();
    db.insert_meeting(&meeting("m1", "Daily - Équipe")).unwrap();
    db.insert_segment(&seg("m1", "them", "Le daily de l'équipe Nova", false)).unwrap();
    assert_eq!(db.search("Daily - Équipe", 10).unwrap().len(), 1);
    assert!(db.search("---", 10).unwrap().is_empty());
    assert!(db.search_relevant("quoi de neuf --- sur Nova ?", 10).unwrap().len() == 1);
    let list = db.list_meetings(&MeetingFilter { query: Some("daily - équipe".into()), ..Default::default() }).unwrap();
    assert_eq!(list.len(), 1);
}

fn request(id: &str, status: &str) -> Request {
    Request {
        id: id.into(),
        meeting_id: None,
        created_at: now_iso(),
        origin: "cli".into(),
        intent: "history".into(),
        query: "Où en est Nova ?".into(),
        context_seconds: None,
        tier: "search".into(),
        status: status.into(),
        started_at: None,
        finished_at: None,
        error: None,
        summary: None,
        answer_md: None,
        tools_used: vec![],
        project_id: None,
    }
}

#[test]
fn cancelled_request_is_not_set_running_again() {
    let db = Db::open_in_memory().unwrap();
    db.insert_request(&request("r1", "queued")).unwrap();
    assert!(db.set_request_running("r1").unwrap());
    assert!(db.set_request_running("r1").unwrap(), "a retried job resumes a running request");
    db.finish_request("r1", "cancelled", Some("Demande annulée."), None, &[], None).unwrap();
    assert!(!db.set_request_running("r1").unwrap());
    assert_eq!(db.get_request("r1").unwrap().unwrap().status, "cancelled");
}

#[test]
fn abandoned_request_jobs_fail_their_requests() {
    let db = Db::open_in_memory().unwrap();
    db.insert_request(&request("r1", "running")).unwrap();
    db.insert_request(&request("r2", "queued")).unwrap();
    let j1 = db.enqueue_job(JobKind::Request, None, &serde_json::json!({ "request_id": "r1" })).unwrap();
    let j2 = db.enqueue_job(JobKind::Request, None, &serde_json::json!({ "request_id": "r2" })).unwrap();
    db.with(|c| c.execute("UPDATE jobs SET status='running', attempts=3 WHERE id=?1", [j1])).unwrap();
    db.with(|c| c.execute("UPDATE jobs SET status='running', attempts=1 WHERE id=?1", [j2])).unwrap();
    let recovered = db.recover_jobs("given up").unwrap();
    assert_eq!(recovered.requeued, 1);
    assert_eq!(
        recovered.abandoned.iter().map(|a| (a.job.id, a.meeting_settled, a.request_failed.as_deref())).collect::<Vec<_>>(),
        [(j1, false, Some("r1"))]
    );
    assert_eq!(db.get_job(j1).unwrap().unwrap().status, "error");
    let r1 = db.get_request("r1").unwrap().unwrap();
    assert_eq!((r1.status.as_str(), r1.error.as_deref()), ("error", Some("given up")));
    assert_eq!(db.get_job(j2).unwrap().unwrap().status, "pending");
    assert_eq!(db.get_request("r2").unwrap().unwrap().status, "queued", "retried job: request untouched");
    assert!(db.recover_jobs("given up").unwrap().abandoned.is_empty(), "given up once");
}

/// A summary given up after 3 interrupted runs ends its meeting's wait in the same transaction,
/// unless another summary of it is queued; a job of a kind this version does not know is given up
/// too, without being read.
#[test]
fn abandoned_jobs_settle_what_waits_for_them() {
    let db = Db::open_in_memory().unwrap();
    for id in ["alone", "queued", "written"] {
        db.insert_meeting(&Meeting { status: if id == "written" { "done" } else { "processing" }.into(), ..meeting(id, "Revue") }).unwrap();
    }
    let interrupted = |id: i64, attempts: i64| {
        db.with(|c| c.execute("UPDATE jobs SET status='running', attempts=?2 WHERE id=?1", rusqlite::params![id, attempts])).unwrap();
    };
    let alone = db.enqueue_job(JobKind::Report, Some("alone"), &serde_json::json!({})).unwrap();
    let queued = db.enqueue_job(JobKind::Report, Some("queued"), &serde_json::json!({})).unwrap();
    let retried = db.enqueue_job(JobKind::Report, Some("queued"), &serde_json::json!({})).unwrap();
    let written = db.enqueue_job(JobKind::Report, Some("written"), &serde_json::json!({})).unwrap();
    for (job, attempts) in [(alone, 3), (queued, 3), (retried, 2), (written, 4)] {
        interrupted(job, attempts);
    }
    db.with(|c| {
        c.execute(
            "INSERT INTO jobs (type, payload, status, attempts, created_at) VALUES ('archive', 'not json', 'running', 3, ?1)",
            [now_iso()],
        )
    })
    .unwrap();
    let recovered = db.recover_jobs("given up").unwrap();
    assert_eq!(recovered.requeued, 1);
    assert_eq!(
        recovered.abandoned.iter().map(|a| (a.job.id, a.meeting_settled)).collect::<Vec<_>>(),
        [(alone, true), (queued, false), (written, false)]
    );
    let status = |id: &str| db.get_meeting(id).unwrap().unwrap().status;
    assert_eq!([status("alone"), status("queued"), status("written")], ["error", "processing", "done"]);
    let unknown = db.with(|c| c.query_row("SELECT status FROM jobs WHERE type='archive'", [], |r| r.get::<_, String>(0))).unwrap();
    assert_eq!(unknown, "error");
}

/// Someone waits for a request's answer: it is claimed before older background jobs, and requests
/// keep their order among themselves.
#[test]
fn requests_are_claimed_before_older_jobs() {
    let db = Db::open_in_memory().unwrap();
    let project = serde_json::json!({ "project_id": 1 });
    let report = db.enqueue_job(JobKind::Report, Some("m1"), &serde_json::json!({})).unwrap();
    let correlate = db.enqueue_job(JobKind::Correlate, Some("m1"), &serde_json::json!({})).unwrap();
    let check = db.enqueue_job(JobKind::CheckActions, None, &project).unwrap();
    let status = db.enqueue_job(JobKind::ProjectStatus, None, &project).unwrap();
    let first = db.enqueue_job(JobKind::Request, None, &serde_json::json!({ "request_id": "r1" })).unwrap();
    let not_yet = db.enqueue_job_at(JobKind::Request, None, &serde_json::json!({ "request_id": "r2" }), Some(&utc_in(600))).unwrap();
    let second = db.enqueue_job(JobKind::Request, None, &serde_json::json!({ "request_id": "r3" })).unwrap();
    let ai = [JobKind::Report, JobKind::Correlate, JobKind::CheckActions, JobKind::ProjectStatus, JobKind::Request];
    let order: Vec<i64> = std::iter::from_fn(|| db.claim_job(&ai).unwrap().map(|j| j.id)).collect();
    assert_eq!(order, [first, second, report, correlate, check, status]);
    assert_eq!(db.get_job(not_yet).unwrap().unwrap().status, "pending", "its time has not come");

    // The CLI drains every kind in the same order.
    let db = Db::open_in_memory().unwrap();
    let diarize = db.enqueue_job(JobKind::Diarize, Some("m2"), &serde_json::json!({})).unwrap();
    let asked = db.enqueue_job(JobKind::Request, None, &serde_json::json!({ "request_id": "r1" })).unwrap();
    let order: Vec<i64> = std::iter::from_fn(|| db.claim_job(&JobKind::ALL).unwrap().map(|j| j.id)).collect();
    assert_eq!(order, [asked, diarize]);
}

#[test]
fn other_process_heartbeat() {
    let db = Db::open_in_memory().unwrap();
    assert!(!db.other_process_running().unwrap());
    db.set_runtime("app_heartbeat", &std::process::id().to_string()).unwrap();
    assert!(!db.other_process_running().unwrap(), "our own heartbeat");
    db.set_runtime("app_heartbeat", "1").unwrap();
    assert!(db.other_process_running().unwrap());
    db.with(|c| c.execute("UPDATE runtime SET updated_at='1970-01-01T00:00:00+00:00' WHERE key='app_heartbeat'", [])).unwrap();
    assert!(!db.other_process_running().unwrap(), "stale heartbeat");
}

#[test]
fn heartbeat_has_a_single_owner() {
    let db = Db::open_in_memory().unwrap();
    let owner = |db: &Db| db.get_runtime("app_heartbeat").unwrap().map(|(v, _)| v);
    assert!(db.beat_heartbeat(1).unwrap());
    assert!(db.beat_heartbeat(1).unwrap());
    assert!(!db.beat_heartbeat(200).unwrap(), "fresh heartbeat of another process");
    assert_eq!(owner(&db).as_deref(), Some("1"));
    db.release_heartbeat(200).unwrap();
    assert_eq!(owner(&db).as_deref(), Some("1"), "only the owner releases it");
    db.with(|c| c.execute("UPDATE runtime SET updated_at='2020-01-01T00:00:00+00:00' WHERE key='app_heartbeat'", [])).unwrap();
    assert!(db.beat_heartbeat(200).unwrap(), "stale: taken over");
    db.release_heartbeat(200).unwrap();
    assert!(!db.app_is_running().unwrap());
    assert!(db.beat_heartbeat(1).unwrap());
}

/// A crash leaves a recent heartbeat behind: it no longer counts once its process is gone (#880).
#[cfg(unix)]
#[test]
fn heartbeat_of_a_gone_process_is_stale() {
    let db = Db::open_in_memory().unwrap();
    let mut dead = std::process::Command::new("true").spawn().unwrap();
    let pid = dead.id();
    dead.wait().unwrap();
    db.set_runtime("app_heartbeat", &pid.to_string()).unwrap();
    assert!(!db.app_is_running().unwrap());
    assert!(!db.other_process_running().unwrap());
    assert!(db.beat_heartbeat(1).unwrap(), "taken over");
}

/// A heartbeat dated an hour ahead (written while the clock was ahead, by a process now gone) is
/// stale, not fresh until the clock catches up (#204); a small skew still counts as fresh.
#[test]
fn heartbeat_from_the_future_is_stale() {
    let db = Db::open_in_memory().unwrap();
    let ahead = |secs: i64| {
        let at = jiff::Timestamp::now().checked_add(jiff::SignedDuration::from_secs(secs)).unwrap().to_string();
        db.with(|c| c.execute("UPDATE runtime SET value='1', updated_at=?1 WHERE key='app_heartbeat'", [at])).unwrap();
    };
    db.set_runtime("app_heartbeat", "1").unwrap();
    ahead(3600);
    assert!(!db.app_is_running().unwrap());
    assert!(!db.other_process_running().unwrap());
    assert!(db.beat_heartbeat(100).unwrap(), "taken over");
    ahead(2);
    assert!(db.app_is_running().unwrap(), "small clock skew");
    assert!(!db.beat_heartbeat(100).unwrap());
}

#[test]
fn segments_dans_l_ordre_chronologique_et_retranscription() {
    let db = Db::open_in_memory().unwrap();
    db.insert_meeting(&meeting("m1", "Daily")).unwrap();
    let at = |ch: &str, text: &str, t0: Option<f64>| NewSegment { t0, t1: t0.map(|t| t + 1.0), ..seg("m1", ch, text, false) };
    // Une réponse courte de l'appel arrive avant la longue phrase du micro, commencée plus tôt.
    db.insert_segment(&at("them", "Ouais.", Some(35.0))).unwrap();
    let long = db.insert_segment(&at("me", "Longue phrase", Some(2.0))).unwrap();
    db.insert_segment(&at("me", "Sans horodatage", None)).unwrap();
    db.insert_segment(&at("me", "Suite", Some(24.0))).unwrap();
    let order: Vec<String> = db.segments("m1", false, false).unwrap().into_iter().map(|s| s.text).collect();
    assert_eq!(order, ["Longue phrase", "Sans horodatage", "Suite", "Ouais."], "sans horodatage : derrière la phrase insérée avant");
    db.set_segment_text(long.id, "Phrase retranscrite en français").unwrap();
    assert_eq!(db.search("retranscrite", 5).unwrap().len(), 1, "l'index suit le nouveau texte");
    assert!(db.search("Longue", 5).unwrap().is_empty());
}

#[test]
fn versions_de_compte_rendu() {
    let db = Db::open_in_memory().unwrap();
    db.insert_meeting(&meeting("m1", "Daily")).unwrap();
    assert_eq!(db.save_report("m1", "# v1 export Brindille", None, None, false).unwrap(), 1);
    assert_eq!(db.save_report("m1", "# v2 corrélée", None, None, true).unwrap(), 2);
    let r = db.get_report("m1").unwrap().unwrap();
    assert_eq!(r.version, 2);
    assert!(r.correlated);
    assert_eq!(db.report_versions("m1").unwrap().len(), 2);
    assert!(db.get_report_version("m1", 1).unwrap().unwrap().markdown.contains("v1"));
    assert_eq!(db.search("corrélée", 5).unwrap().len(), 1);
    assert!(db.search("Brindille", 5).unwrap().is_empty(), "l'index suit la version courante");
}

/// What `run_report` queues after a summary: never for a meeting confidential or deleted
/// meanwhile, and a switch to confidential cancels what it queued before.
#[test]
fn meeting_jobs_never_queued_for_a_confidential_meeting() {
    let db = Db::open_in_memory().unwrap();
    db.insert_meeting(&meeting("pub", "Daily ORION")).unwrap();
    db.insert_meeting(&meeting("conf", "Point RH")).unwrap();
    db.set_confidential("conf", true).unwrap();
    assert!(db.enqueue_meeting_job(JobKind::Export, "pub", &serde_json::json!({})).unwrap());
    assert!(!db.enqueue_meeting_job(JobKind::Export, "conf", &serde_json::json!({})).unwrap());
    assert!(!db.enqueue_meeting_job(JobKind::Correlate, "gone", &serde_json::json!({})).unwrap());
    assert!(!db.has_job(JobKind::Export, "conf", &["pending", "running", "cancelled"]).unwrap());
    db.set_confidential("pub", true).unwrap();
    assert!(db.has_job(JobKind::Export, "pub", &["cancelled"]).unwrap());
    assert!(!db.has_job(JobKind::Export, "pub", &["pending", "running"]).unwrap());
    assert!(db.pending_jobs().unwrap().is_empty());
}

#[test]
fn file_de_taches() {
    let db = Db::open_in_memory().unwrap();
    let id = db.enqueue_job(JobKind::Report, Some("m1"), &serde_json::json!({"a":1})).unwrap();
    let j = db.claim_job(&[JobKind::Report]).unwrap().unwrap();
    assert_eq!(j.id, id);
    assert!(db.claim_job(&[JobKind::Report]).unwrap().is_none());
    assert_eq!(db.recover_jobs("given up").unwrap().requeued, 1);
    let j = db.claim_job(&[JobKind::Report, JobKind::Request]).unwrap().unwrap();
    assert_eq!(j.attempts, 1);
    assert!(db.finish_job(&j, "done", None).unwrap());
    assert!(db.pending_jobs().unwrap().is_empty());
}

#[test]
fn actions_conservent_leur_etat() {
    let db = Db::open_in_memory().unwrap();
    db.insert_meeting(&meeting("m1", "Daily")).unwrap();
    db.replace_decisions_actions(
        "m1",
        &["On garde le verrou".into()],
        &[NewAction { owner: Some("Marie".into()), text: "Corriger APP-1234".into(), ..Default::default() }],
    )
    .unwrap();
    let a = db.actions("m1").unwrap();
    db.set_action_status(a[0].id, "done").unwrap();
    db.replace_decisions_actions(
        "m1",
        &["On garde le verrou".into()],
        &[
            NewAction { owner: Some("Marie".into()), text: "Corriger APP-1234".into(), ..Default::default() },
            NewAction { text: "Autre".into(), ..Default::default() },
        ],
    )
    .unwrap();
    let a = db.actions("m1").unwrap();
    assert_eq!(a[0].status, "done");
    assert_eq!(a[1].status, "open");
    assert_eq!(db.list_actions(&ActionFilter { status: Some("open".into()), ..Default::default() }).unwrap().len(), 1);
}

/// Listed actions carry the name given to their owner's speaker in their own meeting, so the
/// Actions page, the project page and the brief show it as the meeting does (issue #463).
#[test]
fn listed_actions_carry_owner_speaker_name() {
    let db = Db::open_in_memory().unwrap();
    let nova = db.insert_project("Nova").unwrap();
    for id in ["a", "b"] {
        let mut m = meeting(id, &format!("Point {id}"));
        m.project_id = Some(nova);
        db.insert_meeting(&m).unwrap();
    }
    let owned = |owner: &str| NewAction { owner: Some(owner.into()), text: format!("tâche de {owner}"), ..Default::default() };
    db.replace_decisions_actions("a", &[], &[owned("Eux-2"), owned("Moi"), owned("Léa")]).unwrap();
    db.replace_decisions_actions("b", &[], &[owned("Eux-2")]).unwrap();
    db.rename_speaker("a", "Eux-2", "Sacha").unwrap();
    db.rename_speaker("b", "Moi", "Camille").unwrap();

    let names = |actions: Vec<Action>| {
        let mut v: Vec<_> = actions.into_iter().map(|a| (a.meeting_id, a.owner.unwrap_or_default(), a.owner_display_name)).collect();
        v.sort();
        v
    };
    let expected = vec![
        ("a".to_string(), "Eux-2".to_string(), Some("Sacha".to_string())),
        ("a".into(), "Léa".into(), None),
        ("a".into(), "Moi".into(), None),
        // Another meeting's « Eux-2 » is another person.
        ("b".into(), "Eux-2".into(), None),
    ];
    assert_eq!(names(db.list_actions(&ActionFilter::default()).unwrap()), expected);
    assert_eq!(names(db.readable_open_actions(nova).unwrap()), expected);
    // The meeting's own page has its speakers: its actions carry no name.
    assert!(db.actions("a").unwrap().iter().all(|a| a.owner_display_name.is_none()));
    // Sent only when there is one.
    let json = serde_json::to_value(db.list_actions(&ActionFilter::default()).unwrap()).unwrap();
    assert_eq!(json.as_array().unwrap().iter().filter(|a| a.get("owner_display_name").is_some()).count(), 1);
}

#[test]
fn connecteurs_non_bloquables() {
    let db = Db::open_in_memory().unwrap();
    db.sync_connectors("x", &[("atlassian".into(), "connected".into())], false).unwrap();
    let c = &db.list_connectors(Some("x")).unwrap()[0];
    let c = db.update_connector(c.id, true, true).unwrap();
    assert!(!c.use_live && !c.use_correlation);
}

#[test]
fn suppression_en_cascade() {
    let db = Db::open_in_memory().unwrap();
    db.insert_meeting(&Meeting { status: "done".into(), ..meeting("m1", "Daily") }).unwrap();
    db.insert_segment(&seg("m1", "me", "bonjour", false)).unwrap();
    db.add_note("m1", "note", "user").unwrap();
    let _withdrawn = db.delete_meeting("m1").unwrap();
    assert!(db.search("bonjour", 5).unwrap().is_empty());
    assert!(db.notes("m1").unwrap().is_empty());
}

#[test]
fn migrations_valides() {
    migrations().validate().unwrap();
}

/// The rows of a meeting are found through an index, not by scanning the whole table: its page,
/// the list counters and the foreign key actions of a delete look them up by meeting (#194).
#[test]
fn per_meeting_lookups_use_an_index() {
    let db = Db::open_in_memory().unwrap();
    for sql in [
        "SELECT * FROM decisions WHERE meeting_id='m'",
        "UPDATE decisions SET replaced_in=NULL WHERE replaced_in='m'",
        "SELECT * FROM notes WHERE meeting_id='m'",
        "SELECT * FROM report_refs WHERE meeting_id='m'",
        "SELECT * FROM drafts WHERE meeting_id='m'",
        "SELECT COUNT(*) FROM actions WHERE meeting_id='m' AND status='open'",
        "DELETE FROM jobs WHERE meeting_id='m'",
    ] {
        let plan: Vec<String> = db
            .with(|c| {
                let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                let rows = st.query_map([], |r| r.get(3))?;
                rows.collect()
            })
            .unwrap();
        assert!(
            plan.iter().any(|p| p.starts_with("SEARCH") && p.contains(" INDEX ")) && !plan.iter().any(|p| p.starts_with("SCAN")),
            "{sql}: {plan:?}"
        );
    }
}

#[test]
fn ouverture_fichier_et_permissions() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("steno.db");
    let db = Db::open(&p).unwrap();
    db.with(|c| c.execute("INSERT INTO settings(key, value) VALUES ('a', '1')", [])).unwrap();
    drop(db);
    let db = Db::open(&p).unwrap();
    let v: String = db.with(|c| c.query_row("SELECT value FROM settings WHERE key='a'", [], |r| r.get(0))).unwrap();
    assert_eq!(v, "1");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}

/// A database written by a newer version (after a downgrade) is refused with an explicit
/// message, untouched and without a migration backup.
#[test]
fn newer_schema_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("steno.db");
    let newer = i64::try_from(MIGRATIONS.len()).unwrap() + 1;
    Db::open(&p).unwrap().with(|c| c.pragma_update(None, "user_version", newer)).unwrap();
    let err = format!("{:#}", Db::open(&p).unwrap_err());
    assert!(err.contains("version plus récente de Sténo"), "{err}");
    assert!(err.contains(&format!("schéma {newer}")), "{err}");
    // Says the data is still there, so nobody deletes the file to get Sténo to start.
    assert!(err.contains("vos données sont intactes"), "{err}");
    assert!(!err.contains("rusqlite_migration"), "{err}");
    // The startup dialog shows it in English too, with the context the app adds.
    let en = crate::i18n_messages::localize("en", &format!("ouverture de la base de données: {err}"));
    assert!(en.starts_with("opening the database: the database "), "{en}");
    assert!(
        en.ends_with(&format!(
            "(schema version {newer}, this version knows up to {}): your data is unchanged; install the newer version again to use it",
            MIGRATIONS.len()
        )),
        "{en}"
    );
    let version: i64 = Db::open_read_only(&p).unwrap().with(|c| c.pragma_query_value(None, "user_version", |r| r.get(0))).unwrap();
    assert_eq!(version, newer);
}

#[test]
fn read_only_open() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("steno.db");
    Db::open(&p).unwrap().with(|c| c.execute("INSERT INTO settings(key, value) VALUES ('a', '1')", [])).unwrap();
    let ro = Db::open_read_only(&p).unwrap();
    let v: String = ro.with(|c| c.query_row("SELECT value FROM settings WHERE key='a'", [], |r| r.get(0))).unwrap();
    assert_eq!(v, "1");
    assert!(ro.with(|c| c.execute("INSERT INTO settings(key, value) VALUES ('b', '2')", [])).is_err());
    assert!(Db::open_read_only(&dir.path().join("absente.db")).is_err(), "no database created");
    assert!(!dir.path().join("absente.db").exists());
}

/// `planned: false` leaves out the planned meetings, however many there are and even when their
/// time has passed; `planned: true` keeps only them. Live meetings count as held.
#[test]
fn list_meetings_filters_planned() {
    let db = Db::open_in_memory().unwrap();
    let rows = [
        ("held", "done", "2026-11-26T10:30:00+01:00"),
        ("live", "live", "2026-11-27T09:00:00+01:00"),
        ("overdue", "planned", "2026-11-25T14:00:00+01:00"),
        ("soon", "planned", "2026-12-01T09:00:00+01:00"),
        ("later", "planned", "2026-12-08T09:00:00+01:00"),
    ];
    for (id, status, started_at) in rows {
        let mut m = meeting(id, &format!("Point {id}"));
        m.status = status.into();
        m.started_at = started_at.into();
        db.insert_meeting(&m).unwrap();
    }
    let ids = |f: MeetingFilter| db.list_meetings(&f).unwrap().into_iter().map(|m| m.meeting.id).collect::<Vec<_>>();
    assert_eq!(ids(MeetingFilter::default()), ["later", "soon", "live", "held", "overdue"]);
    // As the UI sends it (`api.listMeetings({ planned: false, limit: 6 })`).
    let held: MeetingFilter = serde_json::from_value(serde_json::json!({ "planned": false, "limit": 2 })).unwrap();
    assert_eq!(ids(held), ["live", "held"]);
    assert_eq!(ids(MeetingFilter { planned: Some(true), ..Default::default() }), ["later", "soon", "overdue"]);
}

/// Listed decisions carry their meeting's title, so the Actions page can name the meeting of an
/// old decision without loading every meeting (#464).
#[test]
fn listed_decisions_carry_their_meeting_title() {
    let db = Db::open_in_memory().unwrap();
    for (id, title, started_at) in
        [("old", "Kickoff Nova", "2024-01-08T09:00:00+01:00"), ("new", "Point Orion", "2026-11-23T09:00:00+01:00")]
    {
        let mut m = meeting(id, title);
        m.status = "done".into();
        m.started_at = started_at.into();
        db.insert_meeting(&m).unwrap();
        db.replace_decisions_actions(id, &[format!("décision {id}")], &[]).unwrap();
    }
    let listed = db.list_decisions(None, None).unwrap();
    let titles = listed.iter().map(|d| (d.meeting_id.as_str(), d.meeting_title.as_deref())).collect::<Vec<_>>();
    assert_eq!(titles, [("new", Some("Point Orion")), ("old", Some("Kickoff Nova"))]);
    let json = serde_json::to_value(&listed[1]).unwrap();
    assert_eq!(json["meeting_title"], "Kickoff Nova");
}

/// Inserts a planned meeting `id` at `started_at`.
fn plan(db: &Db, id: &str, started_at: &str) {
    let mut m = meeting(id, &format!("Point {id}"));
    m.status = "planned".into();
    m.started_at = started_at.into();
    db.insert_meeting(&m).unwrap();
}

/// The planned meeting due now is found by instant, whatever offset its time was written with:
/// planned at 15:00 in a `+01:00` zone, listening started at the same instant in London or New
/// York (issue #222). A meeting whose text falls inside the window but whose instant does not is
/// left out.
#[test]
fn due_planned_meeting_compares_instants_across_offsets() {
    let due = |db: &Db, now: &str| {
        let now = steno_protocol::parse_rfc3339(now).unwrap();
        db.due_planned_meeting(&now, crate::planning::DUE_BEFORE, crate::planning::DUE_AFTER).unwrap().map(|m| m.id)
    };
    let db = Db::open_in_memory().unwrap();
    plan(&db, "review", "2026-12-03T15:00:00+01:00");
    assert_eq!(due(&db, "2026-12-03T14:05:00+00:00").as_deref(), Some("review"));
    assert_eq!(due(&db, "2026-12-03T09:10:00-05:00").as_deref(), Some("review"));
    assert_eq!(due(&db, "2026-12-03T15:20:00+01:00").as_deref(), Some("review"));
    assert_eq!(due(&db, "2026-12-03T14:45:00+00:00"), None, "45 minutes late");

    // 13:10Z: "14:10+01:00" sorts inside "13:35+00:00".."14:35+00:00", but is 55 minutes early.
    let db = Db::open_in_memory().unwrap();
    plan(&db, "early", "2026-12-03T14:10:00+01:00");
    assert_eq!(due(&db, "2026-12-03T14:05:00+00:00"), None);
    // The nearest one by instant wins, not the nearest by text.
    plan(&db, "standup", "2026-12-03T08:50:00-05:00"); // 13:50Z
    plan(&db, "sync", "2026-12-03T14:25:00+00:00"); // 14:25Z
    assert_eq!(due(&db, "2026-12-03T14:05:00+00:00").as_deref(), Some("standup"));
}

/// Upcoming planned meetings are kept and sorted by instant, not by the text of their time.
#[test]
fn planned_meetings_sorted_by_instant_across_offsets() {
    let at = |hours: i64, offset: i8| {
        let t = jiff::Timestamp::now().checked_add(jiff::SignedDuration::from_hours(hours)).unwrap();
        steno_protocol::iso8601(&t.to_zoned_datetime(jiff::tz::TimeZone::fixed(jiff::tz::offset(offset))))
    };
    let db = Db::open_in_memory().unwrap();
    plan(&db, "first", &at(3, 5)); // reads 8 hours ahead
    plan(&db, "second", &at(4, -5)); // reads 1 hour behind
    // 20 hours ago, but its text reads 32 hours behind UTC.
    plan(&db, "yesterday", &at(-20, -12));
    // 30 hours ago, but its text reads 16 hours behind UTC: more than a day ago.
    plan(&db, "stale", &at(-30, 14));
    let ids: Vec<String> = db.planned_meetings().unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["yesterday", "first", "second"]);
}

/// Projects: filters on meetings, actions and decisions; deleting a project detaches its
/// meetings; deleting everything removes the projects too.
#[test]
fn projects_filter_and_detach_meetings() {
    let db = Db::open_in_memory().unwrap();
    let nova = db.insert_project("Nova").unwrap();
    let orion = db.insert_project("Orion").unwrap();
    for (id, project) in [("a", Some(nova)), ("b", Some(nova)), ("c", Some(orion)), ("d", None)] {
        let mut m = meeting(id, &format!("Point {id}"));
        m.status = "done".into();
        m.project_id = project;
        db.insert_meeting(&m).unwrap();
        db.replace_decisions_actions(id, &[format!("décision {id}")], &[NewAction { text: format!("action {id}"), ..Default::default() }])
            .unwrap();
    }
    let ids = |f: MeetingFilter| db.list_meetings(&f).unwrap().into_iter().map(|m| m.meeting.id).collect::<Vec<_>>();
    let mut of_nova = ids(MeetingFilter { project_id: Some(nova), ..Default::default() });
    of_nova.sort();
    assert_eq!(of_nova, ["a", "b"]);
    assert_eq!(ids(MeetingFilter { no_project: Some(true), ..Default::default() }), ["d"]);
    assert_eq!(db.get_meeting("c").unwrap().unwrap().project_id, Some(orion));

    let actions = db.list_actions(&ActionFilter { project_id: Some(orion), ..Default::default() }).unwrap();
    assert_eq!(actions.iter().map(|a| a.text.as_str()).collect::<Vec<_>>(), ["action c"]);
    let decisions = db.list_decisions(None, Some(nova)).unwrap();
    assert_eq!(decisions.len(), 2);
    assert_eq!(db.list_decisions(None, None).unwrap().len(), 4);

    let summary = db.list_projects(false).unwrap();
    let n = summary.iter().find(|p| p.project.id == nova).unwrap();
    assert_eq!((n.meeting_count, n.open_actions), (2, 2));

    db.set_project_archived(orion, true).unwrap();
    assert_eq!(db.list_projects(false).unwrap().len(), 1);
    assert_eq!(db.list_projects(true).unwrap().len(), 2);

    db.add_project_file(nova, "cadrage.md", "texte", 12, "Objectif : TVA belge", false).unwrap();
    let _withdrawn = db.delete_project(nova, false).unwrap();
    assert_eq!(db.get_meeting("a").unwrap().unwrap().project_id, None, "meeting detached, not deleted");
    assert!(db.project_texts(nova).unwrap().is_empty(), "documents go with the project");

    db.delete_all().unwrap();
    assert!(db.list_projects(true).unwrap().is_empty());
}

/// A meeting planned far ahead does not move its project above those used since (#206): the order
/// follows the last meeting shown.
#[test]
fn planned_meeting_does_not_reorder_projects() {
    let db = Db::open_in_memory().unwrap();
    let nova = db.insert_project("Nova").unwrap();
    let orion = db.insert_project("Orion").unwrap();
    for (id, project, started_at, status) in [
        ("n1", nova, "2026-11-02T10:00:00+01:00", "done"),
        ("o1", orion, "2026-11-26T10:00:00+01:00", "done"),
        ("n2", nova, "2027-03-01T10:00:00+01:00", "planned"),
    ] {
        let mut m = meeting(id, &format!("Point {id}"));
        (m.project_id, m.started_at, m.status) = (Some(project), started_at.into(), status.into());
        db.insert_meeting(&m).unwrap();
    }
    let order = db.list_projects(false).unwrap().into_iter().map(|p| p.project.name).collect::<Vec<_>>();
    assert_eq!(order, ["Orion", "Nova"]);
}

/// A database created before projects keeps its meetings, now without a project.
#[test]
fn projects_migration_keeps_existing_meetings() {
    use rusqlite_migration::{M, Migrations};
    let mut conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    // Migrations 001 to 005: before `006_projects.sql`.
    let before = &MIGRATIONS[..5];
    Migrations::new(before.iter().map(|sql| M::up(sql)).collect()).to_latest(&mut conn).unwrap();
    conn.execute(
        "INSERT INTO meetings (id, title, started_at, status, confidential) VALUES ('old', 'Daily', '2026-11-02T09:30:00+01:00', 'done', 0)",
        [],
    )
    .unwrap();
    migrations().to_latest(&mut conn).unwrap();
    let db = Db { conn: Arc::new(Mutex::new(conn)), path: None };
    let m = db.get_meeting("old").unwrap().unwrap();
    assert_eq!((m.title.as_deref(), m.project_id), (Some("Daily"), None));
    let p = db.insert_project("Nova").unwrap();
    assert!(db.attach_meeting("old", Some(p)).unwrap().changed);
    assert_eq!(db.get_meeting("old").unwrap().unwrap().project_id, Some(p));
}

/// An action saved before agent checks reads as never checked, then keeps a proposed check
/// until it is dismissed.
#[test]
fn action_checks_migration_and_round_trip() {
    use rusqlite_migration::{M, Migrations};
    let mut conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    // Migrations 001 to 009: before `010_action_checks.sql`.
    Migrations::new(MIGRATIONS[..9].iter().map(|sql| M::up(sql)).collect()).to_latest(&mut conn).unwrap();
    conn.execute(
        "INSERT INTO meetings (id, title, started_at, status, confidential) VALUES ('m', 'Daily', '2026-11-02T09:30:00+01:00', 'done', 0)",
        [],
    )
    .unwrap();
    conn.execute("INSERT INTO actions (meeting_id, owner, text, status) VALUES ('m', 'Léa', 'Publier la note de version', 'open')", [])
        .unwrap();
    migrations().to_latest(&mut conn).unwrap();
    let db = Db { conn: Arc::new(Mutex::new(conn)), path: None };
    let a = db.actions("m").unwrap().remove(0);
    assert!(a.check.is_none());
    db.set_action_check(a.id, Some((CheckStatus::Done, "Note publiée sur le wiki", Some("https://wiki.example.test/notes/42")))).unwrap();
    let c = db.actions("m").unwrap().remove(0).check.unwrap();
    assert_eq!(
        (c.status, c.evidence.as_str(), c.url.as_deref()),
        (CheckStatus::Done, "Note publiée sur le wiki", Some("https://wiki.example.test/notes/42"))
    );
    assert!(!c.checked_at.is_empty());
    db.set_action_check(a.id, None).unwrap();
    assert!(db.actions("m").unwrap().remove(0).check.is_none());
}

/// Upgrading repairs a public meeting left in a confidential project, and forgets whatever may have
/// been derived from a meeting withdrawn since: nothing recorded where it came from.
#[test]
fn source_revision_migration() {
    use rusqlite_migration::{M, Migrations};
    let mut conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    // Migrations 001 to 014: before `015_project_source_rev.sql`.
    Migrations::new(MIGRATIONS[..14].iter().map(|sql| M::up(sql)).collect()).to_latest(&mut conn).unwrap();
    // `rh` fed the status of Nova, then moved to RH: nothing in Nova says so any more.
    conn.execute_batch(
        "INSERT INTO projects (id, name, created_at, confidential) VALUES (1,'RH','2026-11-01',1), (2,'Nova','2026-11-01',0);
         INSERT INTO meetings (id, started_at, status, confidential, project_id, agent_provider, agent_session_id) VALUES
           ('rh','2026-11-02T09:30:00+01:00','done',0,1,'fake','s1'), ('a','2026-11-02T09:30:00+01:00','done',0,2,'fake','s2'),
           ('left','2026-11-02T09:30:00+01:00','done',0,NULL,'fake','s3');
         INSERT INTO reports (meeting_id, markdown, generated_at) VALUES ('a', 'x', '2026-11-02T10:00:00+01:00');
         INSERT INTO project_status (project_id, markdown, updated_at, context_proposal) VALUES
           (1,'x','2026-11-03T00:00:00+01:00','p'), (2,'x','2026-11-03T00:00:00+01:00','p');
         INSERT INTO requests (id, meeting_id, created_at, origin, intent, query, tier, status, summary) VALUES
           ('q1','a','2026-11-02T09:31:00+01:00','voice','search','q','search','done','réponse'),
           ('q2','left','2026-11-02T09:31:00+01:00','voice','search','q','search','done','réponse'),
           ('n1','a','2026-11-02T09:32:00+01:00','voice','note','q','quick','done','Noté');
         INSERT INTO actions (meeting_id, text, status, check_status, check_evidence, checked_at) VALUES
           ('left','Publier','open','done','preuve','2026-11-03T00:00:00+01:00');
         INSERT INTO jobs (type, status, created_at) VALUES ('export', 'pending', '2026-11-02T09:32:00+01:00');",
    )
    .unwrap();
    migrations().to_latest(&mut conn).unwrap();
    let db = Db { conn: Arc::new(Mutex::new(conn)), path: None };
    assert!(db.get_meeting("rh").unwrap().unwrap().confidential);
    assert!(!db.get_meeting("a").unwrap().unwrap().confidential && !db.get_meeting("left").unwrap().unwrap().confidential);
    for project in [1, 2] {
        assert!(db.project_status(project).unwrap().is_none(), "project {project}");
        assert!(db.follows_project_status(project).unwrap(), "still kept up to date");
        assert_eq!(db.project_source_rev(project).unwrap(), Some(0));
    }
    let session = |id: &str| db.get_meeting(id).unwrap().unwrap().agent_session_id;
    // `left` may have been in a project, deleted since: its session, checks and answers count too.
    assert_eq!((session("rh"), session("a"), session("left")), (None, None, None));
    assert!(db.actions("left").unwrap()[0].check.is_none());
    // Answers given in a project's meeting stay, but are not sent again; notes are the user's.
    let replayed = |m: &str| db.replayable_requests(m).unwrap().into_iter().map(|r| (r.id, r.summary.is_some())).collect::<Vec<_>>();
    assert_eq!(replayed("a"), [("q1".to_string(), false), ("n1".to_string(), true)]);
    assert_eq!(replayed("left"), [("q2".to_string(), false)]);
    assert!(db.get_request("q1").unwrap().unwrap().summary.is_some());
    assert!(db.claim_job(&[JobKind::Export]).unwrap().is_some_and(|j| j.claim.is_some()));
}

/// Someone who never had a project loses no session and no answer.
#[test]
fn source_revision_migration_without_projects() {
    use rusqlite_migration::{M, Migrations};
    let mut conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    Migrations::new(MIGRATIONS[..14].iter().map(|sql| M::up(sql)).collect()).to_latest(&mut conn).unwrap();
    conn.execute_batch(
        "INSERT INTO meetings (id, started_at, status, agent_provider, agent_session_id) VALUES ('m','2026-11-02T09:30:00+01:00','done','fake','s');
         INSERT INTO requests (id, meeting_id, created_at, origin, intent, query, tier, status, summary) VALUES
           ('q','m','2026-11-02T09:31:00+01:00','voice','search','q','search','done','réponse');",
    )
    .unwrap();
    migrations().to_latest(&mut conn).unwrap();
    let db = Db { conn: Arc::new(Mutex::new(conn)), path: None };
    assert!(db.get_meeting("m").unwrap().unwrap().agent_session_id.is_some());
    assert!(db.replayable_requests("m").unwrap()[0].summary.is_some());
}

/// Upgrading drops from the projects' allowlists the ids of repositories removed before, and no
/// repository id is given twice from then on (issue #189).
#[test]
fn repo_ids_migration() {
    use rusqlite_migration::{M, Migrations};
    let mut conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    // Migrations 001 to 015: before `016_repo_ids_never_reused.sql`.
    Migrations::new(MIGRATIONS[..15].iter().map(|sql| M::up(sql)).collect()).to_latest(&mut conn).unwrap();
    // `/dev/gone` (id 3) was removed by an earlier version, which left its id in the allowlists.
    conn.execute_batch(
        "INSERT INTO repos (id, label, path, use_live, use_correlation, exclude_globs) VALUES
           (1,'front','/dev/front',1,1,''), (2,'back','/dev/back',0,1,'*.env'), (3,'gone','/dev/gone',1,1,'');
         DELETE FROM repos WHERE id = 3;
         INSERT INTO projects (id, name, created_at, repo_ids) VALUES
           (1,'Nova','2026-11-01','[2,3]'), (2,'Vega','2026-11-01','[3]'), (3,'Orion','2026-11-01',NULL),
           (4,'Lyra','2026-11-01','[1,2]'), (5,'Draco','2026-11-01','{');",
    )
    .unwrap();
    migrations().to_latest(&mut conn).unwrap();
    let db = Db { conn: Arc::new(Mutex::new(conn)), path: None };
    let back = db.list_repos().unwrap().into_iter().find(|r| r.id == 2).unwrap();
    assert_eq!(
        (back.label.as_str(), back.path.as_str(), back.use_live, back.exclude_globs.as_str()),
        ("back", "/dev/back", false, "*.env")
    );
    let raw =
        |id: i64| db.with(|c| c.query_row("SELECT repo_ids FROM projects WHERE id=?1", [id], |r| r.get::<_, Option<String>>(0))).unwrap();
    assert_eq!(raw(1).as_deref(), Some("[2]"));
    assert_eq!(raw(2).as_deref(), Some("[]"), "no repository, not all of them");
    assert_eq!((raw(3), raw(4).as_deref(), raw(5).as_deref()), (None, Some("[1,2]"), Some("{")));
    // Ids are no longer reused: removing the last repository does not hand its id to the next one.
    let new = db.add_repo("/dev/tools", "tools").unwrap();
    db.remove_repo(new.id).unwrap();
    assert!(db.add_repo("/dev/docs", "docs").unwrap().id > new.id);
    assert!(db.add_repo("/dev/back", "back").is_ok_and(|r| r.id == 2), "paths stay unique");
}

/// Adding a folder that is already listed returns its entry as it is: the label the user gave it
/// stays (issue #479). An explicit label still renames it.
#[test]
fn adding_a_listed_folder_keeps_its_label() {
    let db = Db::open_in_memory().unwrap();
    let first = db.add_repo_keeping_label("/dev/web", "web").unwrap();
    assert_eq!(first.label, "web");
    db.update_repo(&Repo { label: "Mon front".into(), use_live: false, ..first.clone() }).unwrap();
    let again = db.add_repo_keeping_label("/dev/web", "web").unwrap();
    assert_eq!((again.id, again.label.as_str(), again.use_live), (first.id, "Mon front", false));
    assert_eq!(db.list_repos().unwrap().len(), 1);
    let renamed = db.add_repo("/dev/web", "Portail").unwrap();
    assert_eq!((renamed.id, renamed.label.as_str()), (first.id, "Portail"));
}

/// Meetings shared as `.steno` files (issue #539): the table is added to an existing database, a
/// meeting gets its share id once, the row goes with its meeting, and « delete everything » empties it.
#[test]
fn shared_meetings_migration() {
    use rusqlite_migration::{M, Migrations};
    let mut conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    // Migrations 001 to 016: before `017_shared_meetings.sql`.
    Migrations::new(MIGRATIONS[..16].iter().map(|sql| M::up(sql)).collect()).to_latest(&mut conn).unwrap();
    conn.execute(
        "INSERT INTO meetings (id, title, started_at, status, confidential) VALUES ('m', 'Daily', '2026-11-02T09:30:00+01:00', 'done', 0)",
        [],
    )
    .unwrap();
    migrations().to_latest(&mut conn).unwrap();
    let db = Db { conn: Arc::new(Mutex::new(conn)), path: None };
    assert!(db.meeting_detail("m").unwrap().unwrap().import.is_none());
    let share_id = db.meeting_share_id("m").unwrap();
    assert!(uuid::Uuid::parse_str(&share_id).is_ok());
    assert_eq!(db.meeting_share_id("m").unwrap(), share_id, "given once");
    let row = db.share_row(&share_id).unwrap().unwrap();
    assert_eq!((row.meeting_id.as_str(), row.imported_at, row.exported_at), ("m", None, None));
    assert!(db.meeting_import("m").unwrap().is_none(), "the user's own meeting");
    let _withdrawn = db.delete_meeting("m").unwrap();
    assert!(db.share_row(&share_id).unwrap().is_none(), "deleted with its meeting");
    db.insert_meeting(&Meeting { status: "done".into(), ..meeting("m2", "Daily") }).unwrap();
    db.meeting_share_id("m2").unwrap();
    db.delete_all().unwrap();
    assert_eq!(db.with(|c| c.query_row("SELECT COUNT(*) FROM meeting_shares", [], |r| r.get::<_, i64>(0))).unwrap(), 0);
}

/// Projects shared as `.steno` files (issue #539): the table is added to an existing database, a
/// project gets its share id once, the row goes with its project, and « delete everything »
/// empties it.
#[test]
fn shared_projects_migration() {
    use rusqlite_migration::{M, Migrations};
    let mut conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    // Migrations 001 to 017: before `018_shared_projects.sql`.
    Migrations::new(MIGRATIONS[..17].iter().map(|sql| M::up(sql)).collect()).to_latest(&mut conn).unwrap();
    conn.execute("INSERT INTO projects (id, name, created_at) VALUES (7, 'Nova', '2026-11-02T09:30:00+01:00')", []).unwrap();
    migrations().to_latest(&mut conn).unwrap();
    let db = Db { conn: Arc::new(Mutex::new(conn)), path: None };
    assert_eq!(db.project_by_share_id("c0ffee00-0000-4000-8000-000000000001").unwrap(), None);
    let share_id = db.project_share_id(7).unwrap();
    assert!(uuid::Uuid::parse_str(&share_id).is_ok());
    assert_eq!(db.project_share_id(7).unwrap(), share_id, "given once");
    assert_eq!(db.project_by_share_id(&share_id).unwrap(), Some(7));
    let own: (Option<String>, Option<String>) = db
        .with(|c| c.query_row("SELECT imported_at, exported_at FROM project_shares WHERE project_id=7", [], |r| Ok((r.get(0)?, r.get(1)?))))
        .unwrap();
    assert_eq!(own, (None, None), "the user's own project");
    db.with(|c| c.execute("DELETE FROM projects WHERE id=7", [])).unwrap();
    assert_eq!(db.project_by_share_id(&share_id).unwrap(), None, "deleted with its project");
    let p = db.insert_project("Orion").unwrap();
    db.project_share_id(p).unwrap();
    db.delete_all().unwrap();
    assert_eq!(db.with(|c| c.query_row("SELECT COUNT(*) FROM project_shares", [], |r| r.get::<_, i64>(0))).unwrap(), 0);
}

/// Meeting files merged into a meeting (issue #539): the table and the `merged_from` columns are added
/// to an existing database (none of its decisions, actions or references is merged), the rows go with
/// their meeting, and « delete everything » empties the table.
#[test]
fn meeting_merges_migration() {
    use rusqlite_migration::{M, Migrations};
    let mut conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    // Migrations 001 to 018: before `019_meeting_merges.sql`.
    Migrations::new(MIGRATIONS[..18].iter().map(|sql| M::up(sql)).collect()).to_latest(&mut conn).unwrap();
    conn.execute_batch(
        "INSERT INTO meetings (id, title, started_at, status, confidential) VALUES ('m', 'Daily', '2026-11-02T09:30:00+01:00', 'done', 0);
         INSERT INTO decisions (meeting_id, text) VALUES ('m', 'Garder PostgreSQL');
         INSERT INTO actions (meeting_id, text, status) VALUES ('m', 'Relire la note', 'open');
         INSERT INTO report_refs (meeting_id, kind, ref, url) VALUES ('m', 'ticket', 'NOVA-1', 'https://tickets.example.test/NOVA-1');",
    )
    .unwrap();
    migrations().to_latest(&mut conn).unwrap();
    let db = Db { conn: Arc::new(Mutex::new(conn)), path: None };
    for table in ["decisions", "actions", "report_refs"] {
        let merged: i64 =
            db.with(|c| c.query_row(&format!("SELECT COUNT(*) FROM {table} WHERE merged_from IS NOT NULL"), [], |r| r.get(0))).unwrap();
        assert_eq!(merged, 0, "{table}");
    }
    assert!(!db.has_merges("m").unwrap());
    db.with(|c| {
        c.execute(
            "INSERT INTO meeting_merges (share_id, meeting_id, merged_at, exported_at) VALUES ('c0ffee00-0000-4000-8000-000000000001', 'm', 'x', 'y')",
            [],
        )
    })
    .unwrap();
    assert!(db.has_merges("m").unwrap());
    let row = db.share_row("c0ffee00-0000-4000-8000-000000000001").unwrap().unwrap();
    assert_eq!((row.meeting_id.as_str(), row.merged), ("m", true));
    let _withdrawn = db.delete_meeting("m").unwrap();
    assert!(db.share_row("c0ffee00-0000-4000-8000-000000000001").unwrap().is_none(), "deleted with its meeting");
    db.insert_meeting(&Meeting { status: "done".into(), ..meeting("m2", "Daily") }).unwrap();
    db.with(|c| c.execute("INSERT INTO meeting_merges (share_id, meeting_id, merged_at, exported_at) VALUES ('s', 'm2', 'x', 'y')", []))
        .unwrap();
    db.delete_all().unwrap();
    assert_eq!(db.with(|c| c.query_row("SELECT COUNT(*) FROM meeting_merges", [], |r| r.get::<_, i64>(0))).unwrap(), 0);
}

/// Where an action comes from (issue #188): an action saved before the column was a summary's,
/// except one with the same text as a note of its meeting (noted by voice or typed while listening),
/// which a summary written again keeps.
#[test]
fn action_sources_migration() {
    use rusqlite_migration::{M, Migrations};
    let mut conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    // Migrations 001 to 019: before `020_action_sources.sql`.
    Migrations::new(MIGRATIONS[..19].iter().map(|sql| M::up(sql)).collect()).to_latest(&mut conn).unwrap();
    conn.execute_batch(
        "INSERT INTO meetings (id, title, started_at, status, confidential) VALUES
           ('m', 'Daily', '2026-11-02T09:30:00+01:00', 'done', 0), ('o', 'Daily', '2026-11-03T09:30:00+01:00', 'done', 0);
         INSERT INTO notes (meeting_id, ts, text, source) VALUES
           ('m', '2026-11-02T09:40:00+01:00', 'Appeler le fournisseur', 'voice'), ('o', '2026-11-03T09:40:00+01:00', 'Relire la note', 'user');
         INSERT INTO actions (meeting_id, text, due, status) VALUES
           ('m', 'Appeler le fournisseur', NULL, 'open'), ('m', 'Relire la note', 'lundi', 'open');",
    )
    .unwrap();
    migrations().to_latest(&mut conn).unwrap();
    let db = Db { conn: Arc::new(Mutex::new(conn)), path: None };
    let sources = db
        .with(|c| {
            let mut st = c.prepare("SELECT text, source, due_restated FROM actions ORDER BY id")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap();
    assert_eq!(
        sources,
        [("Appeler le fournisseur".to_string(), "user".to_string(), 0), ("Relire la note".to_string(), "summary".to_string(), 0)]
    );
    db.replace_decisions_actions("m", &[], &[]).unwrap();
    assert_eq!(db.actions("m").unwrap().iter().map(|a| a.text.as_str()).collect::<Vec<_>>(), ["Appeler le fournisseur"]);
    // Noted from now on: the user's too.
    db.add_action("m", None, "Préparer la démo", None).unwrap();
    db.replace_decisions_actions("m", &[], &[]).unwrap();
    assert_eq!(db.actions("m").unwrap().len(), 2);
}

/// Removing a repository takes its id out of every project's allowlist, at once; one that cannot
/// be decoded is left as it is (it fails closed).
#[test]
fn removed_repository_leaves_allowlists() {
    let db = Db::open_in_memory().unwrap();
    let a = db.add_repo("/dev/a", "a").unwrap().id;
    let b = db.add_repo("/dev/b", "b").unwrap().id;
    let set = |id: i64, json: Option<&str>| {
        db.with(|c| {
            c.execute("INSERT INTO projects (id, name, created_at, repo_ids) VALUES (?1,'P','2026-11-01',?2)", rusqlite::params![id, json])
        })
        .unwrap();
    };
    set(1, Some(&format!("[{a},{b}]")));
    set(2, Some(&format!("[{b}]")));
    set(3, None);
    set(4, Some("{"));
    db.remove_repo(b).unwrap();
    let raw =
        |id: i64| db.with(|c| c.query_row("SELECT repo_ids FROM projects WHERE id=?1", [id], |r| r.get::<_, Option<String>>(0))).unwrap();
    assert_eq!(raw(1), Some(format!("[{a}]")));
    assert_eq!(raw(2).as_deref(), Some("[]"));
    assert_eq!((raw(3), raw(4).as_deref()), (None, Some("{")));
}

/// Database reads that decide anything must not take a failure for an absence: looks, on the result
/// of a `db.<method>(…)` call and before any `?`, for `.ok()` and the like, and for `let Ok(…) =` and
/// `matches!(…, Ok(…))` and `match` arms that catch any error, which drop it the same way. Returns the
/// number of calls seen, and (method, form) of those found. A result kept in a variable, or returned
/// by a function, is not followed.
fn swallowed_reads(src: &str) -> (usize, Vec<(String, String)>) {
    use crate::i18n_messages::tests::{skip_non_code, strip_cfg_test};
    const DROPPING: &[&str] = &[
        "ok",
        "is_ok",
        "is_ok_and",
        "is_err",
        "err",
        "unwrap_or",
        "unwrap_or_default",
        "unwrap_or_else",
        "map_or",
        "map_or_else",
        "into_iter",
        "iter",
    ];
    let src = strip_cfg_test(src);
    let b = src.as_bytes();
    let skip_space = |mut i: usize| {
        while i < b.len() {
            match skip_non_code(&src, i) {
                Some(end) if b[i] == b'/' => i = end,
                _ if b[i].is_ascii_whitespace() => i += 1,
                _ => break,
            }
        }
        i
    };
    // End of the parenthesis opened at `i`.
    let close = |mut i: usize| {
        let mut depth = 0usize;
        while i < b.len() {
            if let Some(end) = skip_non_code(&src, i) {
                i = end;
                continue;
            }
            match b[i] {
                b'(' => depth += 1,
                b')' if depth == 1 => return i + 1,
                b')' => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        i
    };
    let is_word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let word = |i: usize| b[i..].iter().take_while(|c| is_word(**c)).count();
    let mut out = vec![];
    let mut calls = 0;
    let mut at = 0;
    // Start of the statement or block being read.
    let mut statement = 0;
    while at < b.len() {
        if let Some(end) = skip_non_code(&src, at) {
            at = end;
            continue;
        }
        if matches!(b[at], b';' | b'{' | b'}') {
            statement = at + 1;
        }
        let starts_word = is_word(b[at]) && (at == 0 || !is_word(b[at - 1]));
        if !starts_word || &src[at..at + word(at)] != "db" {
            at += 1;
            continue;
        }
        // `db.method(` or `db().method(`.
        let mut i = skip_space(at + 2);
        at += 2;
        if src[i..].starts_with("()") {
            i = skip_space(i + 2);
        }
        if b.get(i) != Some(&b'.') {
            continue;
        }
        let name_at = skip_space(i + 1);
        let method = src[name_at..name_at + word(name_at)].to_string();
        let open = skip_space(name_at + method.len());
        if method.is_empty() || b.get(open) != Some(&b'(') {
            continue;
        }
        calls += 1;
        // The method chain, up to `?`, which propagates the error.
        let mut i = skip_space(close(open));
        let mut form = None;
        while b.get(i) == Some(&b'.') {
            let name_at = skip_space(i + 1);
            let name = &src[name_at..name_at + word(name_at)];
            if DROPPING.contains(&name) {
                form = Some(format!(".{name}(…)"));
                break;
            }
            let args = skip_space(name_at + name.len());
            if b.get(args) != Some(&b'(') {
                break;
            }
            i = skip_space(close(args));
        }
        let before: String = src[statement..at].split_whitespace().collect::<Vec<_>>().join(" ");
        if form.is_none() && b.get(i) != Some(&b'?') {
            if before.rsplit("&&").next().is_some_and(|last| last.contains("let Ok(")) {
                form = Some("let Ok(…)".into());
            } else if before.contains("matches!(") && b.get(i) == Some(&b',') && src[skip_space(i + 1)..].starts_with("Ok(") {
                form = Some("matches!(…, Ok(…))".into());
            } else if b.get(i) == Some(&b'{') && before.rsplit([' ', '(']).any(|w| w == "match") {
                // The arms of `match db.x() { … }`.
                let (mut depth, mut j, mut arm) = (0usize, i, i + 1);
                while j < b.len() {
                    if let Some(end) = skip_non_code(&src, j) {
                        j = end;
                        continue;
                    }
                    match b[j] {
                        b'{' | b'(' | b'[' => depth += 1,
                        b'}' | b')' | b']' => depth -= 1,
                        _ => {}
                    }
                    if depth == 0 {
                        break;
                    }
                    if depth == 1 && src[j..].starts_with("=>") {
                        let start = skip_space(arm);
                        let start = if b.get(start) == Some(&b',') { skip_space(start + 1) } else { start };
                        let pattern = src[start..j].trim();
                        // Without its guard, one alternative at a time.
                        let catches_any =
                            |p: &str| p == "_" || p.strip_prefix("Err(").is_some_and(|e| e.starts_with('_') || e.starts_with(".."));
                        if pattern.split(" if ").next().unwrap_or_default().split('|').any(|p| catches_any(p.trim())) {
                            form = Some(format!("match {{ {pattern} => … }}"));
                        }
                        j += 2;
                        continue;
                    }
                    // An arm ends with its comma, or with its block.
                    if depth == 1 && matches!(b[j], b',' | b'}') {
                        arm = j + 1;
                    }
                    j += 1;
                }
            }
        }
        if let Some(form) = form {
            out.push((method, form));
        }
    }
    (calls, out)
}

#[test]
fn swallowed_reads_are_found() {
    let found = |body: &str| {
        swallowed_reads(&format!("fn f(db: &Db) {{ {body} }}")).1.into_iter().map(|(m, f)| format!("{m}{f}")).collect::<Vec<_>>()
    };
    for (body, expected) in [
        ("db.get_project(id).ok().flatten()", "get_project.ok(…)"),
        ("pid.and_then(|p| inner.db.get_project(p).ok().flatten())", "get_project.ok(…)"),
        ("self.db\n    .get_meeting(&f(g(id)))\n    // why\n    .ok()", "get_meeting.ok(…)"),
        ("db.get_meeting(id).context(\"x (y\").unwrap_or_default()", "get_meeting.unwrap_or_default(…)"),
        ("core.db().confidential_meeting_ids().unwrap_or_default()", "confidential_meeting_ids.unwrap_or_default(…)"),
        ("inner.db.project_source_rev(p).ok()", "project_source_rev.ok(…)"),
        ("db.get_project(p).map_or(false, |p| p.is_some())", "get_project.map_or(…)"),
        ("db.get_project(p).is_ok_and(|p| p.is_some())", "get_project.is_ok_and(…)"),
        ("if let Ok(Some(p)) = self.inner.db.get_project(id) { x() }", "get_projectlet Ok(…)"),
        ("if a && let Ok(p) = db.get_project(id) && b { x() }", "get_projectlet Ok(…)"),
        ("let Ok(all) = self.db.list_repos() else { return vec![] };", "list_reposlet Ok(…)"),
        ("let idle = matches!(db.live_meeting(), Ok(None));", "live_meetingmatches!(…, Ok(…))"),
        ("let f = match db.get_meeting(&id) { Ok(Some(m)) if m.x() => Some(1), _ => None };", "get_meetingmatch { _ => … }"),
        ("match self.db.get_meeting(&id) { Ok(m) => { a(m, _b); } Err(_) => {} }", "get_meetingmatch { Err(_) => … }"),
        ("match db.get_meeting(&id) { Ok(Some(m)) => a(m), Ok(None) | Err(_) => b() }", "get_meetingmatch { Ok(None) | Err(_) => … }"),
        ("match db.get_meeting(&id) { Ok(m) => a(m), // unreadable\n Err(_e) => b() }", "get_meetingmatch { Err(_e) => … }"),
        ("match db.get_meeting(&id) { Ok(m) => a(m), Err(..) => b() }", "get_meetingmatch { Err(..) => … }"),
        ("db.get_meeting(id).err()", "get_meeting.err(…)"),
    ] {
        assert_eq!(found(body), [expected], "{body}");
    }
    for body in [
        "db.get_meeting(id)?.map(|m| m.confidential).unwrap_or(true)",
        "db.get_project(id)?.context(\"x\")?; other().ok();",
        "if let Ok(x) = other() { let p = db.get_project(1)?; }",
        "if let Ok(x) = other() && let Some(p) = db.get_project(1)? { }",
        "if matches!(status, Ok(_)) { db.get_project(1)?; }",
        "// db.get_project(id).ok()\n let s = \"db.get_project(1).ok()\"; mydb.get_project(id).ok();",
        "match db.get_project(1) { Ok(p) => match p { Some(_) => 1, _ => 2 }, Err(e) => return Err(e) }",
        "match db.get_project(1)? { Some(p) => p, _ => return Ok(()) }",
    ] {
        assert!(found(body).is_empty(), "{body}: {:?}", found(body));
    }
    assert!(swallowed_reads("#[cfg(test)]\nmod tests { fn t() { db.get_project(1).ok(); } }").1.is_empty());
}

/// Reads shown to the user and nothing else, one call each: a failure shows a default value.
const DISPLAY_ONLY: &[(&str, &str, &str)] = &[
    ("core/session.rs", "count_active_requests", "counter of the live state"),
    ("core/session.rs", "get_meeting", "live state: the copy in memory is shown instead"),
    ("core/system.rs", "get_runtime", "permissions shown in the settings"),
    ("doctor.rs", "get_runtime", "permissions shown by the diagnosis"),
    ("doctor.rs", "list_connectors", "connectors counted by the diagnosis"),
    ("permissions.rs", "get_runtime", "shortcuts shown by the diagnosis"),
    ("updates/mod.rs", "get_runtime", "the new version may be announced twice"),
    ("src-tauri/src/lib.rs", "count_active_requests", "counter of the menu bar"),
    ("src-tauri/src/tray.rs", "get_request", "page a menu bar entry opens"),
];

#[test]
fn no_swallowed_database_read() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = vec![];
    for dir in ["src", "../steno-cli/src", "../../app/src-tauri/src"] {
        crate::i18n_messages::tests::rs_files(&root.join(dir), &mut files);
    }
    let mut calls = 0;
    let mut swallowed = vec![];
    let mut allowed = vec![0; DISPLAY_ONLY.len()];
    for f in &files {
        let src = std::fs::read_to_string(f).unwrap();
        let (seen, found) = swallowed_reads(&src);
        calls += seen;
        for (method, form) in found {
            match DISPLAY_ONLY.iter().position(|(file, m, _)| f.ends_with(file) && *m == method) {
                Some(i) => allowed[i] += 1,
                None => swallowed.push(format!("{}: {method} {form}", f.display())),
            }
        }
    }
    assert!(calls >= 300, "only {calls} calls found: is the scan broken?");
    assert!(swallowed.is_empty(), "a failed read is taken for an absent row:\n{}", swallowed.join("\n"));
    let counts: Vec<_> = DISPLAY_ONLY.iter().zip(&allowed).filter(|(_, n)| **n != 1).collect();
    assert!(counts.is_empty(), "no longer needed, or used for another call: {counts:?}");
}

/// Values written before they had a type, or by a newer version: nothing that could be read becomes an
/// error, and nothing starts by itself.
#[test]
fn texts_of_another_version_are_still_read() {
    let db = Db::open_in_memory().unwrap();
    let project = db.insert_project("Nova").unwrap();
    db.insert_meeting(&Meeting { project_id: Some(project), ..meeting("m", "Point Nova") }).unwrap();
    db.add_action("m", None, "Publier la note", None).unwrap();
    for (stored, read) in [
        (Some("off"), Some(CorrelationMode::Off)),
        (Some("on_demand"), Some(CorrelationMode::OnDemand)),
        (Some("auto"), Some(CorrelationMode::Auto)),
        (Some("souvent"), Some(CorrelationMode::OnDemand)),
        (Some(""), Some(CorrelationMode::OnDemand)),
        (None, None),
    ] {
        for table in ["meetings", "projects"] {
            db.with(|c| c.execute(&format!("UPDATE {table} SET correlation=?1"), [stored])).unwrap();
        }
        assert_eq!(db.get_meeting("m").unwrap().unwrap().correlation, read, "{stored:?}");
        assert_eq!(db.get_project(project).unwrap().unwrap().correlation, read, "{stored:?}");
    }
    for (stored, read) in [
        ("done", CheckStatus::Done),
        ("in_progress", CheckStatus::InProgress),
        ("not_started", CheckStatus::NotStarted),
        ("unknown", CheckStatus::Unknown),
        ("bloquée", CheckStatus::Unknown),
    ] {
        db.with(|c| c.execute("UPDATE actions SET check_status=?1", [stored])).unwrap();
        assert_eq!(db.actions("m").unwrap()[0].check.as_ref().unwrap().status, read, "{stored}");
    }
}

/// What is written stays the text that older versions read.
#[test]
fn typed_values_are_stored_as_their_texts() {
    let db = Db::open_in_memory().unwrap();
    let column = |sql: &str| db.with(|c| c.query_row(sql, [], |r| r.get::<_, String>(0))).unwrap();
    db.insert_meeting(&Meeting { status: "done".into(), ..meeting("m", "Point Nova") }).unwrap();
    db.add_action("m", None, "Publier la note", None).unwrap();
    let action = db.actions("m").unwrap()[0].id;
    for status in CheckStatus::ALL {
        db.set_action_check(action, Some((status, "", None))).unwrap();
        assert_eq!(column("SELECT check_status FROM actions"), status.as_str());
    }
    for mode in CorrelationMode::ALL {
        let _withdrawn = db.delete_meeting("m").unwrap();
        db.insert_meeting(&Meeting { correlation: Some(mode), status: "done".into(), ..meeting("m", "Point Nova") }).unwrap();
        assert_eq!(column("SELECT correlation FROM meetings"), mode.as_str());
    }
    for kind in JobKind::ALL {
        let id = db.enqueue_job(kind, None, &serde_json::json!({})).unwrap();
        assert_eq!(column(&format!("SELECT type FROM jobs WHERE id={id}")), kind.as_str());
        assert_eq!(db.claim_job(&[kind]).unwrap().unwrap().kind, kind);
    }
    assert_eq!(serde_json::to_value(db.pending_jobs().unwrap().remove(3)).unwrap()["type"], "check_actions");
}

/// A job queued by a newer version stays where it is, and hides nothing.
#[test]
fn jobs_of_an_unknown_kind_are_left_alone() {
    let db = Db::open_in_memory().unwrap();
    db.with(|c| {
        c.execute("INSERT INTO jobs (type, payload, status, attempts, created_at) VALUES ('traduire', '{}', 'pending', 0, 'x')", [])
    })
    .unwrap();
    let known = db.enqueue_job(JobKind::Export, Some("m"), &serde_json::json!({})).unwrap();
    assert_eq!(db.pending_jobs().unwrap().iter().map(|j| j.id).collect::<Vec<_>>(), [known]);
    assert_eq!(db.claim_job(&JobKind::ALL).unwrap().unwrap().id, known);
    assert!(db.claim_job(&JobKind::ALL).unwrap().is_none());
    let status = db.with(|c| c.query_row("SELECT status FROM jobs WHERE type='traduire'", [], |r| r.get::<_, String>(0))).unwrap();
    assert_eq!(status, "pending");
}

/// Paging with `limit`/`offset` never shows a meeting twice nor skips one, even when several
/// meetings started at the same instant (newest first, then by id).
#[test]
fn list_meetings_pages_are_stable_on_equal_start_times() {
    let db = Db::open_in_memory().unwrap();
    for id in ["b", "e", "a", "d", "c"] {
        db.insert_meeting(&meeting(id, &format!("Point {id}"))).unwrap();
    }
    let page = |offset: i64| {
        db.list_meetings(&MeetingFilter { limit: Some(2), offset: Some(offset), ..Default::default() })
            .unwrap()
            .into_iter()
            .map(|m| m.meeting.id)
            .collect::<Vec<_>>()
    };
    let all: Vec<String> = [0, 2, 4].into_iter().flat_map(page).collect();
    assert_eq!(all, ["e", "d", "c", "b", "a"]);
}
