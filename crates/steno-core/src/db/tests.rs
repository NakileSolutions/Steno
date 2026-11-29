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
        correlation: Some("on_demand".into()),
        call_app: None,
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
    let j1 = db.enqueue_job("request", None, &serde_json::json!({ "request_id": "r1" })).unwrap();
    let j2 = db.enqueue_job("request", None, &serde_json::json!({ "request_id": "r2" })).unwrap();
    db.with(|c| c.execute("UPDATE jobs SET status='running', attempts=3 WHERE id=?1", [j1])).unwrap();
    db.with(|c| c.execute("UPDATE jobs SET status='running', attempts=1 WHERE id=?1", [j2])).unwrap();
    db.recover_jobs().unwrap();
    assert_eq!(db.get_job(j1).unwrap().unwrap().status, "error");
    assert_eq!(db.get_request("r1").unwrap().unwrap().status, "error");
    assert_eq!(db.get_job(j2).unwrap().unwrap().status, "pending");
    assert_eq!(db.get_request("r2").unwrap().unwrap().status, "queued", "retried job: request untouched");
}

#[test]
fn other_process_heartbeat() {
    let db = Db::open_in_memory().unwrap();
    assert!(!db.other_process_running().unwrap());
    db.set_runtime("app_heartbeat", &std::process::id().to_string()).unwrap();
    assert!(!db.other_process_running().unwrap(), "our own heartbeat");
    db.set_runtime("app_heartbeat", "999999999").unwrap();
    assert!(db.other_process_running().unwrap());
    db.with(|c| c.execute("UPDATE runtime SET updated_at='1970-01-01T00:00:00+00:00' WHERE key='app_heartbeat'", [])).unwrap();
    assert!(!db.other_process_running().unwrap(), "stale heartbeat");
}

#[test]
fn heartbeat_has_a_single_owner() {
    let db = Db::open_in_memory().unwrap();
    let owner = |db: &Db| db.get_runtime("app_heartbeat").unwrap().map(|(v, _)| v);
    assert!(db.beat_heartbeat(100).unwrap());
    assert!(db.beat_heartbeat(100).unwrap());
    assert!(!db.beat_heartbeat(200).unwrap(), "fresh heartbeat of another process");
    assert_eq!(owner(&db).as_deref(), Some("100"));
    db.release_heartbeat(200).unwrap();
    assert_eq!(owner(&db).as_deref(), Some("100"), "only the owner releases it");
    db.with(|c| c.execute("UPDATE runtime SET updated_at='2020-01-01T00:00:00+00:00' WHERE key='app_heartbeat'", [])).unwrap();
    assert!(db.beat_heartbeat(200).unwrap(), "stale: taken over");
    db.release_heartbeat(200).unwrap();
    assert!(!db.app_is_running().unwrap());
    assert!(db.beat_heartbeat(100).unwrap());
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

#[test]
fn file_de_taches() {
    let db = Db::open_in_memory().unwrap();
    let id = db.enqueue_job("report", Some("m1"), &serde_json::json!({"a":1})).unwrap();
    let j = db.claim_job(&["report"]).unwrap().unwrap();
    assert_eq!(j.id, id);
    assert!(db.claim_job(&["report"]).unwrap().is_none());
    assert_eq!(db.recover_jobs().unwrap(), 1);
    let j = db.claim_job(&["report", "request"]).unwrap().unwrap();
    assert_eq!(j.attempts, 1);
    db.finish_job(j.id, "done", None).unwrap();
    assert!(db.pending_jobs().unwrap().is_empty());
}

#[test]
fn actions_conservent_leur_etat() {
    let db = Db::open_in_memory().unwrap();
    db.insert_meeting(&meeting("m1", "Daily")).unwrap();
    db.replace_decisions_actions("m1", &["On garde le verrou".into()], &[(Some("Marie".into()), "Corriger APP-1234".into(), None)])
        .unwrap();
    let a = db.actions("m1").unwrap();
    db.set_action_status(a[0].id, "done").unwrap();
    db.replace_decisions_actions(
        "m1",
        &["On garde le verrou".into()],
        &[(Some("Marie".into()), "Corriger APP-1234".into(), None), (None, "Autre".into(), None)],
    )
    .unwrap();
    let a = db.actions("m1").unwrap();
    assert_eq!(a[0].status, "done");
    assert_eq!(a[1].status, "open");
    assert_eq!(db.list_actions(&ActionFilter { status: Some("open".into()), ..Default::default() }).unwrap().len(), 1);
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
    db.insert_meeting(&meeting("m1", "Daily")).unwrap();
    db.insert_segment(&seg("m1", "me", "bonjour", false)).unwrap();
    db.add_note("m1", "note", "user").unwrap();
    db.delete_meeting("m1").unwrap();
    assert!(db.search("bonjour", 5).unwrap().is_empty());
    assert!(db.notes("m1").unwrap().is_empty());
}

#[test]
fn migrations_valides() {
    migrations().validate().unwrap();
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
