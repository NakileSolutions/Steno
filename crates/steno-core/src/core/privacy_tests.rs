#![cfg(test)]
//! What is withdrawn from the AI (confidential, deleted, moved) is neither sent again nor saved by
//! a run that was already under way, and no change leaves a half-made state behind.

use super::Core;
use super::{RunScope, pause};
use crate::Db;
use crate::agents::fake::{Behaviour, FakeAgent};
use crate::events::CoreEvent;
use crate::model::*;
use std::time::Duration;
use tokio::task::JoinHandle;

const SECRET: &str = "Geler les salaires";

/// What a user does to a meeting or to its project.
type Change = fn(&Core, i64);

fn core() -> Core {
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut s = core.settings();
    s.profile.language = "fr".into();
    core.save_settings(s).unwrap();
    core
}

fn meeting(id: &str, day: u8, project_id: Option<i64>) -> Meeting {
    Meeting {
        id: id.into(),
        title: Some(format!("Comité {id}")),
        title_source: Some("user".into()),
        started_at: format!("2026-11-{day:02}T09:30:00+01:00"),
        ended_at: None,
        status: "done".into(),
        confidential: false,
        agent_provider: None,
        agent_session_id: None,
        correlation: None,
        call_app: None,
        project_id,
    }
}

fn confidential_project() -> ProjectSettings {
    ProjectSettings { confidential: true, ..Default::default() }
}

fn get(core: &Core, id: &str) -> Meeting {
    core.db().get_meeting(id).unwrap().unwrap()
}

/// A project with a public meeting `pub`, and a meeting `rh` whose content must not come out once
/// it is withdrawn. Both have a summary and an open action.
fn project_with_two_meetings(core: &Core) -> i64 {
    project_with_two_meetings_named(core, "pub", "rh")
}

fn project_with_two_meetings_named(core: &Core, public: &str, withdrawn: &str) -> i64 {
    let db = core.db();
    let p = core.create_project("Nova").unwrap().project.id;
    for (id, day, text) in [(public, 16, "Publier la note"), (withdrawn, 18, SECRET)] {
        db.insert_meeting(&meeting(id, day, Some(p))).unwrap();
        db.save_report(id, &format!("# Comité\n\n## En bref\n{text}\n"), None, None, false).unwrap();
        db.replace_decisions_actions(id, &[text.into()], &[NewAction { text: text.into(), ..Default::default() }]).unwrap();
    }
    let dir = std::env::temp_dir().display().to_string();
    db.add_repo(&dir, "nova").unwrap();
    p
}

/// Runs every queued job, in the background.
fn run_jobs(core: &Core) -> JoinHandle<usize> {
    let core = core.clone();
    tokio::spawn(async move { core.run_pending_jobs().await.unwrap() })
}

async fn ended(jobs: JoinHandle<usize>) -> usize {
    tokio::time::timeout(Duration::from_secs(10), jobs).await.expect("the jobs never ended").unwrap()
}

/// The ways a meeting is withdrawn from a project.
fn withdrawals() -> [(&'static str, Change); 5] {
    [
        ("confidential", |core, _| core.set_confidential("rh", true).unwrap()),
        ("deleted", |core, _| core.delete_meeting("rh").unwrap()),
        ("detached", |core, _| core.set_meeting_project("rh", None).unwrap()),
        ("moved", |core, _| {
            let other = core.create_project("Orion").unwrap().project.id;
            assert_eq!(core.set_meetings_project(&["rh".into()], Some(other)).unwrap(), 1);
        }),
        ("started elsewhere", |core, _| {
            // Planned in the project, then started in another one.
            let other = core.create_project("Orion").unwrap().project.id;
            core.db().set_meeting_status("rh", "planned").unwrap();
            let w = core.db().activate_planned("rh", "2026-11-30T09:30:00+01:00", None, Some(other), false).unwrap();
            core.inner.settle(&w);
        }),
    ]
}

/// A status derived from a meeting is forgotten with it: neither the next status, nor a question
/// about the project, nor a live request receives it again.
#[tokio::test]
async fn derived_status_is_forgotten_with_its_source() {
    for (how, withdraw) in withdrawals() {
        let core = core();
        let mut agent = FakeAgent::install(&core);
        let db = core.db();
        let p = project_with_two_meetings(&core);
        db.insert_meeting(&Meeting { status: "live".into(), ..meeting("now", 30, Some(p)) }).unwrap();
        db.save_project_status(p, &format!("## État\n- {SECRET}"), Some(&format!("Contexte : {SECRET}"))).unwrap();
        db.set_agent_session("pub", &RunScope::default(), "fake", "session-qui-l-a-lu").unwrap();
        let block = || crate::jobs::live_project_block(&core.inner, &get(&core, "now")).unwrap().unwrap_or_default();
        assert!(block().contains(SECRET));

        withdraw(&core, p);
        assert!(core.project_detail(p).unwrap().status.is_none(), "{how}");
        assert_eq!(core.apply_context_proposal(p, None).unwrap_err().to_string(), "aucune proposition de contexte", "{how}");
        assert_eq!(get(&core, "pub").agent_session_id, None, "{how}: a session that may hold it is not resumed");
        assert!(db.follows_project_status(p).unwrap(), "{how}: the user asked for a status, it is still kept up to date");
        assert!(!block().contains(SECRET) && block().contains("Publier la note"), "{how}: {}", block());

        core.refresh_project_status(p).unwrap();
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        assert!(run.req.prompt.contains("Publier la note") && !run.req.prompt.contains(SECRET), "{how}: {}", run.req.prompt);
        run.answer("## Où en est le projet\n- Note publiée");
        ended(jobs).await;
        assert!(core.project_detail(p).unwrap().status.unwrap().markdown.contains("Note publiée"));

        core.ask_history_in("Publier la note ou geler les salaires ?", "text", RequestScope::Project(p)).unwrap();
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        assert!(run.req.prompt.contains("Publier la note") && !run.req.prompt.contains(SECRET), "{how}: {}", run.req.prompt);
        run.answer("TL;DR: publiée");
        ended(jobs).await;
    }
}

/// A status being written when one of its sources is withdrawn is not saved, even if the agent
/// answers anyway: it is written again from what is left.
#[tokio::test]
async fn status_in_flight_never_restores_what_was_withdrawn() {
    for (how, withdraw) in withdrawals() {
        for deaf in [false, true] {
            let core = core();
            let mut agent = if deaf { FakeAgent::install_deaf(&core) } else { FakeAgent::install(&core) };
            let p = project_with_two_meetings(&core);
            core.refresh_project_status(p).unwrap();
            let jobs = run_jobs(&core);
            let run = agent.run().await;
            assert!(run.req.prompt.contains(SECRET));
            let mut events = core.subscribe();
            withdraw(&core, p);
            run.answer(&format!("## État\n- {SECRET}\n```json\n{{\"context_proposal\": \"{SECRET}\"}}\n```"));

            let again = agent.run().await;
            assert!(!again.req.prompt.contains(SECRET), "{how}, deaf = {deaf}: {}", again.req.prompt);
            assert!(core.project_detail(p).unwrap().status.is_none(), "{how}, deaf = {deaf}");
            again.answer("## État\n- Note publiée");
            ended(jobs).await;
            assert!(!core.project_detail(p).unwrap().status.unwrap().markdown.contains(SECRET));
            let notified = std::iter::from_fn(|| events.try_recv().ok()).filter(|e| matches!(e, CoreEvent::Notify { .. })).count();
            assert_eq!(notified, 0, "{how}: a status written again is not a failure");
        }
    }
}

/// The revision check is in the write itself, whatever cancellation did.
#[test]
fn status_of_an_older_revision_is_refused() {
    let core = core();
    let db = core.db();
    let p = project_with_two_meetings(&core);
    let before = db.status_inputs(p).unwrap().unwrap();
    core.set_confidential("rh", true).unwrap();
    assert!(!db.save_project_status_from(p, &before, SECRET, Some(SECRET)).unwrap());
    let now = db.status_inputs(p).unwrap().unwrap();
    assert_ne!(now, before);
    core.set_project_settings(p, &confidential_project()).unwrap();
    let secret = db.status_inputs(p).unwrap().unwrap();
    assert!(!db.save_project_status_from(p, &secret, "x", None).unwrap(), "a confidential project has no status");
    assert!(core.project_detail(p).unwrap().status.is_none());
}

/// An action check being run stops with its meeting or its project, and stores nothing.
#[tokio::test]
async fn action_check_stops_with_its_sources() {
    for (how, withdraw) in withdrawals() {
        let core = core();
        let mut agent = FakeAgent::install_deaf(&core);
        let db = core.db();
        let p = project_with_two_meetings(&core);
        let ids: Vec<i64> = ["pub", "rh"].iter().map(|m| db.actions(m).unwrap()[0].id).collect();
        core.check_project_actions(p).unwrap();
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        assert!(run.req.prompt.contains(SECRET));
        withdraw(&core, p);
        run.answer(&format!(
            "```json\n{{\"checks\": [{{\"id\": {}, \"status\": \"done\"}}, {{\"id\": {}, \"status\": \"done\"}}]}}\n```",
            ids[0], ids[1]
        ));
        let again = agent.run().await;
        assert!(!again.req.prompt.contains(SECRET), "{how}");
        for m in ["pub", "rh"] {
            assert!(db.actions(m).unwrap().iter().all(|a| a.check.is_none()), "{how}: nothing stored from the first run");
        }
        again.answer("```json\n{\"checks\": []}\n```");
        assert_eq!(ended(jobs).await, 2, "{how}");
    }
}

/// Making a project confidential or deleting it stops all its work for good: runs, queued jobs and
/// questions, without a failure notification.
#[tokio::test]
async fn project_work_stops_with_the_project() {
    let changes: [(&str, Change); 3] = [
        ("confidential", |core, p| drop(core.set_project_settings(p, &confidential_project()).unwrap())),
        ("deleted", |core, p| core.delete_project(p, false).unwrap()),
        ("deleted with its meetings", |core, p| core.delete_project(p, true).unwrap()),
    ];
    for (how, change) in changes {
        let core = core();
        let mut agent = FakeAgent::install_deaf(&core);
        let db = core.db();
        let p = project_with_two_meetings(&core);
        let q = core.create_project("Orion").unwrap().project.id;
        db.insert_meeting(&meeting("o", 20, Some(q))).unwrap();
        db.save_report("o", "# Comité Orion\n\nPublier la note d'Orion\n", None, None, false).unwrap();

        // Running: a question. Queued behind it: a check, a status, and another question.
        let running = core.ask_history_in("Publier la note ?", "text", RequestScope::Project(p)).unwrap();
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        assert!(run.req.prompt.contains(SECRET) || run.req.prompt.contains("Publier la note"));
        core.check_project_actions(p).unwrap();
        core.refresh_project_status(p).unwrap();
        let queued = core.ask_history_in("Publier la note ?", "text", RequestScope::Project(p)).unwrap();
        let mut events = core.subscribe();
        change(&core, p);
        run.answer("TL;DR: réponse tardive");
        ended(jobs).await;

        assert_eq!(agent.pending(), 0, "{how}: nothing else reached the agent");
        for id in [&running.id, &queued.id] {
            let r = db.get_request(id).unwrap().unwrap();
            assert_eq!((r.status.as_str(), r.summary.as_deref(), r.answer_md), ("cancelled", Some("Demande annulée."), None), "{how}");
        }
        assert!(db.pending_jobs().unwrap().is_empty(), "{how}");
        assert!(core.inner.cancels.lock().unwrap().is_empty());
        let events: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert!(!events.iter().any(|e| matches!(e, CoreEvent::Notify { .. })), "{how}: {events:?}");
        let told = |id: &str| events.iter().any(|e| matches!(e, CoreEvent::Request(r) if r.id == id && r.status == "cancelled"));
        assert!(told(&running.id) && told(&queued.id), "{how}");
    }
}

/// A queued question whose project is gone never becomes one about every meeting, even without the
/// cancellation that comes with the deletion.
#[tokio::test]
async fn question_about_a_lost_project_is_not_widened() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let db = core.db();
    let p = project_with_two_meetings(&core);
    let r = core.ask_history_in("Publier la note ?", "text", RequestScope::Project(p)).unwrap();
    db.with(|c| c.execute("DELETE FROM projects WHERE id=?1", [p])).unwrap();
    assert_eq!(db.get_request(&r.id).unwrap().unwrap().project_id, None);
    ended(run_jobs(&core)).await;
    assert_eq!(agent.pending(), 0);
    let r = db.get_request(&r.id).unwrap().unwrap();
    assert_eq!((r.status.as_str(), r.error.as_deref()), ("error", Some("projet introuvable")));
}

/// A question over every meeting stops with one of the meetings it quotes.
#[tokio::test]
async fn history_question_stops_with_a_quoted_meeting() {
    for deaf in [false, true] {
        let core = core();
        let mut agent = if deaf { FakeAgent::install_deaf(&core) } else { FakeAgent::install(&core) };
        project_with_two_meetings(&core);
        let r = core.ask_history("Publier la note ou geler les salaires ?", "text").unwrap();
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        assert!(run.req.prompt.contains(SECRET));
        core.set_confidential("rh", true).unwrap();
        run.answer(&format!("TL;DR: {SECRET}"));
        ended(jobs).await;
        let r = core.db().get_request(&r.id).unwrap().unwrap();
        assert_eq!((r.status.as_str(), r.answer_md), ("cancelled", None), "deaf = {deaf}");
    }
}

/// The summary of a meeting carries what its project's earlier meetings left open: withdrawn while
/// it is written, they make it start again without them.
#[tokio::test]
async fn summary_starts_again_without_what_was_withdrawn() {
    for (how, withdraw) in withdrawals() {
        let core = core();
        let mut agent = FakeAgent::install_deaf(&core);
        let db = core.db();
        let p = project_with_two_meetings(&core);
        db.insert_meeting(&meeting("next", 25, Some(p))).unwrap();
        core.add_note("next", "Point sur la note").unwrap();
        core.regenerate_report("next").unwrap();
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        assert!(run.req.prompt.contains(SECRET));
        let mut events = core.subscribe();
        withdraw(&core, p);
        run.answer(&format!("# Comité\n\n## En bref\n{SECRET}\n"));
        let again = agent.run().await;
        assert!(again.req.prompt.contains("Publier la note") && !again.req.prompt.contains(SECRET), "{how}");
        assert!(db.get_report("next").unwrap().is_none(), "{how}");
        again.answer("# Comité\n\n## En bref\nNote publiée\n");
        ended(jobs).await;
        assert!(db.get_report("next").unwrap().unwrap().markdown.contains("Note publiée"));
        assert_eq!(get(&core, "next").status, "done");
        let failed =
            std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, CoreEvent::Notify { title, .. } if title.contains("échec")));
        assert!(!failed, "{how}");
    }
}

/// A meeting whose own summary is being written when it is withdrawn.
#[tokio::test]
async fn summary_of_a_withdrawn_meeting() {
    let changes: [(&str, Change, Option<&str>); 4] = [
        ("confidential", |core, _| core.set_confidential("pub", true).unwrap(), Some("done")),
        ("deleted", |core, _| core.delete_meeting("pub").unwrap(), None),
        ("project confidential", |core, p| drop(core.set_project_settings(p, &confidential_project()).unwrap()), Some("done")),
        (
            "merged into a confidential one",
            |core, p| {
                let secret = core.create_project("RH").unwrap().project.id;
                core.set_project_settings(secret, &confidential_project()).unwrap();
                core.merge_projects(p, secret).unwrap();
            },
            Some("done"),
        ),
    ];
    for (how, change, status) in changes {
        let core = core();
        let mut agent = FakeAgent::install_deaf(&core);
        let db = core.db();
        let p = project_with_two_meetings(&core);
        let version = db.get_report("pub").unwrap().unwrap().version;
        core.add_note("pub", "Point sur la note").unwrap();
        core.regenerate_report("pub").unwrap();
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        change(&core, p);
        run.answer("# Comité\n\n## En bref\nTrop tard\n");
        assert_eq!(ended(jobs).await, 1, "{how}: not started again");
        assert_eq!(db.get_meeting("pub").unwrap().map(|m| m.status).as_deref(), status, "{how}");
        assert!(db.get_report("pub").unwrap().is_none_or(|r| r.version == version), "{how}");
    }

    // Moved: written again with its new project.
    let core = core();
    let mut agent = FakeAgent::install(&core);
    project_with_two_meetings(&core);
    let other = core.create_project("Orion").unwrap().project.id;
    core.update_project(other, "Orion", "Contexte d'Orion", None, None).unwrap();
    core.add_note("pub", "Point sur la note").unwrap();
    core.regenerate_report("pub").unwrap();
    let jobs = run_jobs(&core);
    let _first = agent.run().await;
    core.set_meeting_project("pub", Some(other)).unwrap();
    let again = agent.run().await;
    assert!(again.req.prompt.contains("Contexte d'Orion"));
    again.answer("# Comité\n\n## En bref\nFait\n");
    ended(jobs).await;
}

/// A live request holds what its project's meetings decided: it stops with the project, and with
/// any of them.
#[tokio::test]
async fn live_request_stops_with_its_project() {
    let changes: [(&str, Change); 3] = [
        ("project confidential", |core, p| drop(core.set_project_settings(p, &confidential_project()).unwrap())),
        ("project deleted", |core, p| core.delete_project(p, false).unwrap()),
        ("another meeting confidential", |core, _| core.set_confidential("rh", true).unwrap()),
    ];
    for (how, change) in changes {
        let core = core();
        let mut agent = FakeAgent::install_deaf(&core);
        let db = core.db();
        let p = project_with_two_meetings(&core);
        db.insert_meeting(&Meeting { status: "live".into(), ..meeting("now", 30, Some(p)) }).unwrap();
        let r = core.ask("où en est-on ?", Some("now"), "text").unwrap();
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        assert!(run.req.prompt.contains(SECRET), "{how}: the project's block is in the prompt");
        change(&core, p);
        run.answer(&format!("TL;DR: {SECRET}"));
        ended(jobs).await;
        let r = db.get_request(&r.id).unwrap().unwrap();
        assert_eq!((r.status.as_str(), r.answer_md), ("cancelled", None), "{how}");
        assert_eq!(get(&core, "now").agent_session_id, None, "{how}: its session is not resumed");
        assert!(crate::jobs::live_project_block(&core.inner, &get(&core, "now")).unwrap().is_none_or(|b| !b.contains(SECRET)), "{how}");
    }
    // A confidential meeting gets no block, whatever its project.
    let core = core();
    let p = project_with_two_meetings(&core);
    let m = Meeting { confidential: true, ..meeting("now", 30, Some(p)) };
    assert_eq!(crate::jobs::live_project_block(&core.inner, &m).unwrap(), None);
}

/// The gate itself: a run is refused when its meeting, its project or a source cannot be read.
#[tokio::test]
async fn run_gate_fails_closed() {
    use crate::core::AgentCall;
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let db = core.db();
    let p = project_with_two_meetings(&core);
    let pub_ = get(&core, "pub");
    let run = async |call: AgentCall<'_>| {
        let refused = tokio::time::timeout(Duration::from_secs(5), core.inner.run_agent(call)).await.expect("the run reached the agent");
        refused.unwrap_err().to_string()
    };
    let for_project = |project: i64| AgentCall { project: Some(project), ..AgentCall::new(None, Tier::Summary, "x".into()) };

    assert_eq!(run(AgentCall::new(Some(&meeting("absente", 1, None)), Tier::Summary, "x".into())).await, "réunion introuvable");
    assert_eq!(run(for_project(9999)).await, "projet introuvable");
    let changed = "les réunions utilisées ont changé entre-temps";
    assert_eq!(run(AgentCall { sources: vec!["absente".into()], ..for_project(p) }).await, changed);
    assert_eq!(run(AgentCall { project_rev: Some(-1), ..for_project(p) }).await, changed);
    core.set_meeting_project("rh", None).unwrap();
    assert_eq!(run(AgentCall { sources: vec!["rh".into()], ..for_project(p) }).await, changed, "no longer in the project");
    assert_eq!(
        run(AgentCall::new(Some(&Meeting { project_id: Some(p), ..meeting("rh", 18, None) }), Tier::Summary, "x".into())).await,
        changed,
        "the prompt was built for another project"
    );
    // A confidential project is enough, whatever its meeting's flag says.
    db.with(|c| c.execute("UPDATE projects SET confidential=1 WHERE id=?1", [p])).unwrap();
    assert!(!get(&core, "pub").confidential);
    let secret = "projet confidentiel : aucun appel IA";
    assert_eq!(run(for_project(p)).await, secret);
    assert_eq!(run(AgentCall::new(Some(&pub_), Tier::Summary, "x".into())).await, secret);
    db.with(|c| c.execute("UPDATE meetings SET confidential=1 WHERE id='pub'", [])).unwrap();
    assert_eq!(run(AgentCall::new(Some(&pub_), Tier::Summary, "x".into())).await, "réunion confidentielle : aucun appel IA");
    assert_eq!(agent.pending(), 0);
}

/// Every failure after a request was started ends it, and frees its cancellation token.
#[tokio::test]
async fn request_refused_before_its_run_ends() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let db = core.db();
    let p = project_with_two_meetings(&core);
    // Without the cancellation that comes with the settings: the check before the run decides.
    let r = core.ask_history_in("Publier la note ?", "text", RequestScope::Project(p)).unwrap();
    db.with(|c| c.execute("UPDATE projects SET confidential=1 WHERE id=?1", [p])).unwrap();
    let other = core.create_project("Orion").unwrap().project.id;
    db.insert_meeting(&Meeting { status: "live".into(), ..meeting("now", 30, Some(other)) }).unwrap();
    let unreadable = core.ask("où en est-on ?", Some("now"), "text").unwrap();
    db.with(|c| c.execute("UPDATE projects SET connectors='{' WHERE id=?1", [other])).unwrap();
    let mut events = core.subscribe();
    ended(run_jobs(&core)).await;
    assert_eq!(agent.pending(), 0);
    let status = |id: &str| db.get_request(id).unwrap().unwrap().status;
    assert_eq!((status(&r.id).as_str(), status(&unreadable.id).as_str()), ("error", "error"));
    assert_eq!(db.get_request(&r.id).unwrap().unwrap().error.as_deref(), Some("projet confidentiel : aucun appel IA"));
    assert!(core.inner.cancels.lock().unwrap().is_empty());
    let seen: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|e| if let CoreEvent::Request(r) = e { Some((r.id, r.status)) } else { None })
        .collect();
    for id in [&r.id, &unreadable.id] {
        assert!(seen.contains(&(id.clone(), "error".into())), "{seen:?}");
    }
}

/// Everything that decides what the AI may read is an error when it cannot be read.
#[test]
fn unreadable_project_settings_never_widen() {
    for column in ["repo_ids", "connectors", "agent"] {
        let core = core();
        let db = core.db();
        let p = project_with_two_meetings(&core);
        db.with(|c| c.execute(&format!("UPDATE projects SET {column}='pas du JSON' WHERE id=?1"), [p])).unwrap();
        let m = get(&core, "pub");
        assert!(db.get_project(p).is_err(), "{column}");
        assert!(core.inner.sources_for(true, Some(&m)).is_err());
        assert!(core.inner.settings_for(Some(&m)).is_err());
        assert!(crate::report::meeting_language(&core.inner, &m).is_err());
        assert!(crate::report::report_context(&core.inner, &m).is_err());
        assert!(crate::jobs::live_project_block(&core.inner, &m).is_err());
        assert_eq!(crate::correlate::blocked_reason(&core.inner, &m).as_deref(), Some("projet illisible"));
        let mut s = core.settings();
        s.correlation.mode = CorrelationMode::Auto;
        core.save_settings(s).unwrap();
        assert!(!crate::correlate::should_auto(&core.inner, &Meeting { correlation: Some(CorrelationMode::Auto), ..m }));
        // Deletions still happen, and saving the settings again repairs it.
        db.with(|c| c.execute("UPDATE projects SET retention_days=7 WHERE id=?1", [p])).unwrap();
        assert_eq!(db.project_retentions().unwrap(), [(p, 7)]);
        core.set_project_settings(p, &ProjectSettings::default()).unwrap();
        assert!(db.get_project(p).is_ok() && db.project_retentions().unwrap().is_empty());
    }
    // A project that is gone is not "no project".
    let core = core();
    let lost = meeting("perdue", 1, Some(9999));
    assert!(core.inner.sources_for(true, Some(&lost)).is_err() && core.inner.settings_for(Some(&lost)).is_err());
    assert_eq!(crate::correlate::blocked_reason(&core.inner, &lost).as_deref(), Some("projet illisible"));
}

#[test]
fn project_settings_reject_unknown_fields() {
    let parse = |v: serde_json::Value| serde_json::from_value::<ProjectSettings>(v);
    let full = serde_json::json!({
        "repoIds": [1], "connectors": null, "correlation": "off", "confidential": true, "retentionDays": 7,
        "agent": {
            "search": { "agent": "codex", "model": "", "effort": "" },
            "summary": { "agent": "", "model": "", "effort": "" },
            "quick": { "agent": "", "model": "", "effort": "" }
        }
    });
    assert_eq!(parse(full.clone()).unwrap().repo_ids, Some(vec![1]));
    let without = |path: &[&str], key: &str| {
        let mut v = full.clone();
        path.iter().fold(&mut v, |v, k| &mut v[k]).as_object_mut().unwrap().remove(key).unwrap();
        v
    };
    let with = |path: &[&str], key: &str| {
        let mut v = full.clone();
        path.iter().fold(&mut v, |v, k| &mut v[k])[key] = serde_json::Value::Null;
        v
    };
    for key in ["repoIds", "connectors", "correlation", "confidential", "retentionDays"] {
        assert!(parse(without(&[], key)).is_err(), "{key} left out");
    }
    for key in ["repo_ids", "connector", "retention_days"] {
        assert!(parse(with(&[], key)).is_err(), "{key}");
    }
    for key in ["search", "summary", "quick"] {
        assert!(parse(without(&["agent"], key)).is_err(), "{key} left out");
    }
    assert!(parse(with(&["agent"], "serch")).is_err());
    for key in ["agent", "model", "effort"] {
        assert!(parse(without(&["agent", "search"], key)).is_err(), "{key} left out");
    }
    assert!(parse(with(&["agent", "search"], "modele")).is_err());
    // No agent at all is the settings' agent.
    assert_eq!(parse(without(&[], "agent")).unwrap().agent, None);
}

/// `set_project_settings` without its settings is refused: it would reset them all to "everything".
#[tokio::test]
async fn api_requires_the_project_settings() {
    let core = core();
    let p = core.create_project("Nova").unwrap().project.id;
    core.set_project_settings(p, &ProjectSettings { connectors: Some(vec![]), ..confidential_project() }).unwrap();
    let settings = |s: serde_json::Value| serde_json::json!({ "id": p, "settings": s });
    for args in [
        serde_json::json!({ "id": p }),
        settings(serde_json::Value::Null),
        settings(serde_json::json!({})),
        settings(serde_json::json!({ "repoIds": [1] })),
        settings(
            serde_json::json!({ "repoIds": null, "connectors": null, "correlation": null, "confidential": false, "retentionDays": null, "agent": { "serch": {} } }),
        ),
    ] {
        let err = crate::api::dispatch(&core, "set_project_settings", args).await.unwrap_err();
        assert!(matches!(err, crate::api::ApiError::InvalidArgument(_)), "{err:?}");
    }
    let project = core.project_detail(p).unwrap().project;
    assert!(project.confidential && project.connectors == Some(vec![]));

    // A context left out is kept.
    core.update_project(p, "Nova", "Refonte de l'export.", None, None).unwrap();
    crate::api::dispatch(&core, "update_project", serde_json::json!({ "id": p, "name": "Nova 2" })).await.unwrap();
    let project = core.project_detail(p).unwrap().project;
    assert_eq!((project.name.as_str(), project.context.as_str()), ("Nova 2", "Refonte de l'export."));
}

/// Whatever the order two processes work in, a meeting of a confidential project is confidential.
#[test]
fn a_confidential_project_never_has_a_public_meeting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("steno.db");
    let a = Core::new(Db::open(&path).unwrap(), Default::default()).unwrap();
    let b = Core::new(Db::open(&path).unwrap(), Default::default()).unwrap();
    for i in 0..40 {
        let p = a.create_project("Nova").unwrap().project.id;
        let id = |n: &str| format!("{n}-{i}");
        a.db().insert_meeting(&Meeting { confidential: true, ..meeting(&id("toggled"), 1, Some(p)) }).unwrap();
        a.db().insert_meeting(&meeting(&id("joining"), 2, None)).unwrap();
        a.db().insert_meeting(&Meeting { status: "planned".into(), ..meeting(&id("planned"), 3, None) }).unwrap();
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            s.spawn(|| {
                barrier.wait();
                a.set_project_settings(p, &confidential_project()).unwrap();
            });
            s.spawn(|| {
                barrier.wait();
                // Refused or not, depending on which comes first.
                let _ = b.set_confidential(&id("toggled"), false);
                b.set_meeting_project(&id("joining"), Some(p)).unwrap();
                b.db().insert_meeting(&meeting(&id("new"), 4, Some(p))).unwrap();
                let w = b.db().activate_planned(&id("planned"), "2026-11-30T09:30:00+01:00", None, Some(p), false).unwrap();
                b.inner.settle(&w);
            });
        });
        for n in ["toggled", "joining", "new", "planned"] {
            let m = get(&a, &id(n));
            assert!(m.confidential && m.project_id == Some(p), "{n}, round {i}");
        }
    }
}

/// The end of work that was cancelled meanwhile changes nothing, and neither does its session.
#[test]
fn a_late_end_changes_nothing() {
    let core = core();
    let db = core.db();
    let p = project_with_two_meetings(&core);
    let job = db.enqueue_job(JobKind::Report, Some("rh"), &serde_json::json!({})).unwrap();
    let claimed = db.claim_job(&[JobKind::Report]).unwrap().unwrap();
    assert_eq!(claimed.id, job);
    let r = core.ask("où en est-on ?", Some("rh"), "text").unwrap();
    assert!(db.set_request_running(&r.id).unwrap());
    let scope = |project_rev| RunScope { meeting: Some("pub".into()), project: Some(p), project_rev, ..Default::default() };
    let before = scope(db.project_source_rev(p).unwrap());
    core.set_confidential("rh", true).unwrap();
    assert!(!db.finish_job(&claimed, "error", Some("trop tard")).unwrap());
    assert!(!db.restart_job(&claimed, &claimed.payload, "trop tard").unwrap() && db.pending_jobs().unwrap().is_empty());
    assert!(!db.finish_request(&r.id, "done", Some("trop tard"), Some("trop tard"), &[], None).unwrap());
    assert!(!db.set_request_running(&r.id).unwrap());
    let job = db.get_job(job).unwrap().unwrap();
    assert_eq!((job.status.as_str(), job.error), ("cancelled", None));
    let r = db.get_request(&r.id).unwrap().unwrap();
    assert_eq!((r.status.as_str(), r.summary.as_deref(), r.answer_md), ("cancelled", Some("Demande annulée."), None));

    assert!(db.set_agent_session("pub", &before, "fake", "ancienne").is_err());
    assert_eq!(get(&core, "pub").agent_session_id, None, "its project withdrew a meeting since");
    db.set_agent_session("pub", &scope(db.project_source_rev(p).unwrap()), "fake", "nouvelle").unwrap();
    assert_eq!(get(&core, "pub").agent_session_id.as_deref(), Some("nouvelle"));
}

/// A meeting that joins a confidential project through its calendar series: its work stops too.
#[test]
fn joining_a_confidential_project_stops_the_meetings_work() {
    let core = core();
    let db = core.db();
    let rh = core.create_project("RH").unwrap().project.id;
    core.set_project_settings(rh, &confidential_project()).unwrap();
    db.insert_meeting(&Meeting { status: "live".into(), ..meeting("now", 30, None) }).unwrap();
    db.set_meeting_event("now", Some("e1"), Some("daily-1"), Some("Daily")).unwrap();
    db.link_series("daily-1", rh, "Daily").unwrap();
    core.inner.set_live_state(|s| s.meeting = db.get_meeting("now").unwrap());
    let r = core.ask("où en est-on ?", Some("now"), "text").unwrap();
    let cancel = tokio_util::sync::CancellationToken::new();
    let run = core.inner.register_run(RunScope { meeting: Some("now".into()), ..Default::default() }, cancel.clone());
    assert_eq!(super::join_series_project(&core.inner, "now").unwrap(), Some(rh));
    assert!(cancel.is_cancelled() && run.withdrawn());
    assert_eq!(db.get_request(&r.id).unwrap().unwrap().status, "cancelled");
    assert!(db.pending_jobs().unwrap().is_empty());
    let live = core.inner.live_state.lock().unwrap().meeting.clone().unwrap();
    assert_eq!((live.project_id, live.confidential), (Some(rh), true));
}

/// What a meeting is created with: its project's confidentiality, read in the same transaction.
#[test]
fn new_meetings_take_their_projects_confidentiality() {
    let core = core();
    let db = core.db();
    let rh = core.create_project("RH").unwrap().project.id;
    core.set_project_settings(rh, &confidential_project()).unwrap();
    db.insert_meeting(&meeting("m1", 1, Some(rh))).unwrap();
    assert!(get(&core, "m1").confidential);
    assert_eq!(core.set_confidential("m1", false).unwrap_err().to_string(), "le projet de cette réunion est confidentiel");
    assert_eq!(db.set_confidential("m1", false).unwrap_err().to_string(), "le projet de cette réunion est confidentiel");
    // A planned meeting made confidential before it starts.
    db.insert_meeting(&Meeting { status: "planned".into(), ..meeting("plan", 2, None) }).unwrap();
    core.inner.settle(&db.activate_planned("plan", "2026-11-30T09:30:00+01:00", Some("zoom"), None, true).unwrap());
    let m = get(&core, "plan");
    assert_eq!((m.status.as_str(), m.confidential, m.project_id), ("live", true, None));
}

/// Everything a merge may change, to compare before and after.
fn snapshot(db: &Db) -> Vec<String> {
    db.with(|c| {
        let mut out = vec![];
        for sql in [
            "SELECT id || '|' || COALESCE(project_id, '') || '|' || confidential FROM meetings ORDER BY id",
            "SELECT id || '|' || name || '|' || context || '|' || confidential || '|' || source_rev FROM projects ORDER BY id",
            "SELECT id || '|' || project_id FROM project_files ORDER BY id",
            "SELECT series || '|' || project_id FROM project_series ORDER BY series",
            "SELECT id || '|' || project_id || '|' || status FROM requests ORDER BY id",
            "SELECT id || '|' || status FROM jobs ORDER BY id",
            "SELECT project_id || '|' || markdown || '|' || COALESCE(context_proposal, '') FROM project_status ORDER BY project_id",
        ] {
            let mut st = c.prepare(sql)?;
            for row in st.query_map([], |r| r.get::<_, String>(0))? {
                out.push(row?);
            }
        }
        Ok(out)
    })
    .unwrap()
}

#[test]
fn refused_merge_changes_nothing() {
    let core = core();
    let db = core.db();
    let into = core.create_project("Orion").unwrap().project.id;
    let from = project_with_two_meetings(&core);
    core.ask_history_in("Publier la note ?", "text", RequestScope::Project(from)).unwrap();
    db.link_series("daily-1", from, "Daily").unwrap();
    db.add_project_file(from, "cadrage.md", "texte", 12, "Taux de TVA", false).unwrap();
    db.save_project_status(into, "## État", Some("Contexte")).unwrap();
    let refused = |expected: &str| {
        let before = snapshot(db);
        assert_eq!(core.merge_projects(from, into).unwrap_err().to_string(), expected);
        assert_eq!(snapshot(db), before, "{expected}");
    };

    // Context: the limit counts characters, with the blank line between the two.
    core.update_project(into, "Orion", "é".repeat(40_000).as_str(), None, None).unwrap();
    core.update_project(from, "Nova", "à".repeat(19_999).as_str(), None, None).unwrap();
    refused("le contexte fusionné dépasserait 60000 caractères");
    core.update_project(from, "Nova", "à".repeat(19_998).as_str(), None, None).unwrap();

    // Documents.
    let big = db.add_project_file(into, "gros.md", "texte", 1, &"x".repeat(crate::context::MAX_PROJECT_CHARS - 10), false).unwrap();
    refused("les documents fusionnés dépasseraient 100000 caractères");
    db.delete_project_file(big).unwrap();

    // Out of a confidential project.
    core.set_project_settings(from, &confidential_project()).unwrap();
    refused("un projet confidentiel ne peut pas être fusionné dans un projet qui ne l'est pas");
    core.set_project_settings(into, &confidential_project()).unwrap();
    core.merge_projects(from, into).unwrap();
    assert_eq!(core.project_detail(into).unwrap().project.context.chars().count(), 60_000);
}

/// A failure in the middle of a merge leaves both projects as they were.
#[test]
fn merge_is_all_or_nothing() {
    let core = core();
    let db = core.db();
    let into = core.create_project("Orion").unwrap().project.id;
    let from = project_with_two_meetings(&core);
    db.add_project_file(from, "cadrage.md", "texte", 12, "Taux de TVA", false).unwrap();
    db.with(|c| c.execute_batch("CREATE TRIGGER no_delete BEFORE DELETE ON projects BEGIN SELECT RAISE(ABORT, 'disque plein'); END;"))
        .unwrap();
    let before = snapshot(db);
    assert!(core.merge_projects(from, into).is_err());
    assert_eq!(snapshot(db), before);
}

#[test]
fn public_project_merges_into_a_confidential_one() {
    let core = core();
    let db = core.db();
    let secret = core.create_project("RH").unwrap().project.id;
    core.update_project(secret, "RH", "Entretiens.", None, None).unwrap();
    core.set_project_settings(secret, &confidential_project()).unwrap();
    let from = project_with_two_meetings(&core);
    db.add_project_file(from, "cadrage.md", "texte", 12, "Taux de TVA", false).unwrap();
    db.link_series("daily-1", from, "Daily").unwrap();
    let r = core.ask_history_in("Publier la note ?", "text", RequestScope::Project(from)).unwrap();
    core.refresh_project_status(from).unwrap();
    let d = core.merge_projects(from, secret).unwrap();
    assert_eq!((d.project.name.as_str(), d.files.len(), d.series.len()), ("RH", 1, 1));
    for id in ["pub", "rh"] {
        let m = get(&core, id);
        assert!(m.confidential && m.project_id == Some(secret));
    }
    assert!(db.get_project(from).unwrap().is_none());
    // Its question and its jobs never run: the project is confidential now.
    let r = db.get_request(&r.id).unwrap().unwrap();
    assert_eq!((r.status.as_str(), r.project_id), ("cancelled", Some(secret)));
    assert!(db.pending_jobs().unwrap().is_empty());
}

/// A merge forgets the status of the project that grows, and stops what was writing it.
#[tokio::test]
async fn merge_invalidates_the_target_status() {
    let core = core();
    let mut agent = FakeAgent::install_deaf(&core);
    let db = core.db();
    let into = project_with_two_meetings(&core);
    let from = core.create_project("Orion").unwrap().project.id;
    db.insert_meeting(&meeting("o", 20, Some(from))).unwrap();
    db.save_report("o", "# Comité Orion\n\nBascule prévue mardi\n", None, None, false).unwrap();
    db.save_project_status(into, "## État\n- avant", Some("Contexte")).unwrap();
    core.refresh_project_status(into).unwrap();
    let jobs = run_jobs(&core);
    let run = agent.run().await;
    let d = core.merge_projects(from, into).unwrap();
    assert!(d.status.is_none());
    run.answer("## État\n- trop tard");
    let again = agent.run().await;
    assert!(again.req.prompt.contains("Bascule prévue mardi"));
    again.answer("## État\n- après");
    ended(jobs).await;
    assert!(core.project_detail(into).unwrap().status.unwrap().markdown.contains("après"));
}

/// A summary that ends while the status is being written is not in it: the status is stale, and
/// written again.
#[tokio::test]
async fn status_is_written_again_after_a_summary_it_missed() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let db = core.db();
    let p = project_with_two_meetings(&core);
    let missed = db.status_inputs(p).unwrap().unwrap();
    core.refresh_project_status(p).unwrap();
    let jobs = run_jobs(&core);
    let run = agent.run().await;
    db.insert_meeting(&meeting("next", 25, Some(p))).unwrap();
    db.save_report("next", "# Comité\n\nBascule prévue mardi\n", None, None, false).unwrap();
    crate::project_status::after_report(&core.inner, p).unwrap();
    assert_eq!(db.pending_jobs().unwrap().len(), 1, "the one running");
    run.answer("## État\n- Note publiée");

    let again = agent.run().await;
    assert!(again.req.prompt.contains("Bascule prévue mardi"));
    assert!(core.project_detail(p).unwrap().status.unwrap().stale, "until it is written again");
    again.answer("## État\n- Bascule mardi");
    assert_eq!(ended(jobs).await, 2, "once is enough");
    let st = core.project_detail(p).unwrap().status.unwrap();
    assert!(!st.stale && st.markdown.contains("Bascule mardi"));

    // A new version of a summary, or a meeting that joins with an old one, makes it stale too.
    assert!(db.save_project_status_from(p, &missed, "x", None).unwrap());
    assert!(core.project_detail(p).unwrap().status.unwrap().stale);
    db.save_project_status(p, "x", None).unwrap();
    assert!(!core.project_detail(p).unwrap().status.unwrap().stale);
    db.save_report("pub", "# Comité\n\nCorrigé\n", None, None, false).unwrap();
    assert!(core.project_detail(p).unwrap().status.unwrap().stale);
}

/// Project jobs queued twice at once.
#[test]
fn project_jobs_are_not_queued_twice() {
    let core = core();
    let p = project_with_two_meetings(&core);
    let q = core.create_project("Orion").unwrap().project.id;
    assert!(crate::project_status::enqueue(&core.inner, p).unwrap());
    assert!(!crate::project_status::enqueue(&core.inner, p).unwrap());
    assert!(crate::action_check::enqueue(&core.inner, p).unwrap() && crate::project_status::enqueue(&core.inner, q).unwrap());
}

/// An unreadable answer is a failure, not "0 action(s) look done", and changes no check.
#[tokio::test]
async fn unreadable_action_check_fails() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let db = core.db();
    let p = project_with_two_meetings(&core);
    let a = db.actions("pub").unwrap()[0].id;
    db.set_action_check(a, Some((CheckStatus::InProgress, "Branche ouverte", None))).unwrap();
    core.check_project_actions(p).unwrap();
    let job = db.pending_jobs().unwrap()[0].id;
    let mut events = core.subscribe();
    let jobs = run_jobs(&core);
    agent.run().await.answer("Tout est fait.");
    ended(jobs).await;
    let job = db.get_job(job).unwrap().unwrap();
    assert_eq!((job.status.as_str(), job.error.as_deref()), ("error", Some("l'agent n'a pas renvoyé de vérification lisible")));
    assert_eq!(db.actions("pub").unwrap()[0].check.as_ref().unwrap().status, CheckStatus::InProgress);
    let notes: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|e| if let CoreEvent::Notify { title, route, .. } = e { Some((title, route)) } else { None })
        .collect();
    assert_eq!(notes, [("⚠️ Vérification des actions en échec".to_string(), Some(format!("/projects/{p}")))]);
}

/// The summary written again while the actions are checked gives their ids to other actions: the
/// answer is about the former ones.
#[tokio::test]
async fn action_check_never_lands_on_another_action() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let db = core.db();
    let p = project_with_two_meetings(&core);
    let sent = db.actions("rh").unwrap().remove(0);
    let kept = db.actions("pub").unwrap().remove(0);
    core.check_project_actions(p).unwrap();
    let mut events = core.subscribe();
    let jobs = run_jobs(&core);
    let run = agent.run().await;
    db.replace_decisions_actions("rh", &[], &[NewAction { text: "Préparer la démo".into(), ..Default::default() }]).unwrap();
    let reused = db.actions("rh").unwrap().remove(0);
    assert_eq!(reused.id, sent.id, "the id now names another action");
    run.answer(&format!(
        "```json\n{{\"checks\": [{{\"id\": {}, \"status\": \"done\"}}, {{\"id\": {}, \"status\": \"done\"}}]}}\n```",
        sent.id, kept.id
    ));
    ended(jobs).await;
    assert!(db.actions("rh").unwrap()[0].check.is_none());
    assert!(db.actions("pub").unwrap()[0].check.is_some());
    let body =
        std::iter::from_fn(|| events.try_recv().ok()).find_map(|e| if let CoreEvent::Notify { body, .. } = e { Some(body) } else { None });
    assert_eq!(body.as_deref(), Some("Nova : 1 action(s) sur 2 semblent faites"));
    // Not for an action that is not the project's, nor in a confidential meeting.
    let other = core.create_project("Orion").unwrap().project.id;
    let done = crate::action_check::Check { id: kept.id, status: CheckStatus::Done, evidence: String::new(), url: None };
    let save = |project| db.save_action_checks(project, &RunScope::default(), &[(&kept, &done)]).unwrap();
    assert_eq!(save(p), 1);
    assert_eq!(save(other), 0);
    core.set_confidential("pub", true).unwrap();
    assert_eq!(save(p), 0);
}

/// The cap on what one check sends does not hide an older overdue action from the reminder.
#[test]
fn overdue_actions_are_found_before_any_cap() {
    let core = core();
    let db = core.db();
    let p = core.create_project("Nova").unwrap().project.id;
    db.insert_meeting(&meeting("old", 1, Some(p))).unwrap();
    db.add_action("old", None, "Relire le contrat", Some("2000-01-10")).unwrap();
    db.insert_meeting(&meeting("new", 20, Some(p))).unwrap();
    for i in 0..30 {
        db.add_action("new", None, &format!("Action {i}"), None).unwrap();
    }
    assert_eq!(crate::action_check::open_actions(&core.inner, p).unwrap().len(), 30);
    let late = crate::action_check::overdue_actions(&core.inner, p, "2026-11-30").unwrap();
    assert_eq!(late.iter().map(|a| a.text.as_str()).collect::<Vec<_>>(), ["Relire le contrat"]);
}

/// Regenerating a summary keeps the decisions it replaced while it still says so, and restores
/// them when it no longer does.
#[tokio::test]
async fn regenerated_summary_keeps_its_replacements() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let db = core.db();
    let p = core.create_project("Nova").unwrap().project.id;
    db.insert_meeting(&meeting("w1", 10, Some(p))).unwrap();
    db.replace_decisions_actions("w1", &["Livrer le 12 mars".into()], &[]).unwrap();
    db.insert_meeting(&meeting("w2", 17, Some(p))).unwrap();
    core.add_note("w2", "Date revue").unwrap();
    let id = db.decisions("w1").unwrap()[0].id;
    let replaced = || db.decisions("w1").unwrap()[0].replaced_in.clone();
    for round in 0..3 {
        core.regenerate_report("w2").unwrap();
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        assert!(run.req.prompt.contains("Livrer le 12 mars"), "round {round}");
        let replaces = if round < 2 { format!("{{\"id\": {id}, \"by\": \"Livrer le 19 mars\"}}") } else { String::new() };
        run.answer(&format!("# Comité\n\n```json\n{{\"decisions\": [\"Livrer le 19 mars\"], \"replaces\": [{replaces}]}}\n```"));
        ended(jobs).await;
        assert_eq!(replaced().as_deref(), (round < 2).then_some("w2"), "round {round}");
    }
    // Replaced by another meeting: no longer sent.
    db.insert_meeting(&meeting("w3", 24, Some(p))).unwrap();
    db.set_replaced_decisions("w3", &[ReplacedDecision { id, by: "Annuler".into() }]).unwrap();
    assert!(db.standing_decisions_before(p, "w2").unwrap().is_empty());
}

/// A carried action is recognized by what it says: closed while the summary is written, it is not
/// created again; an id that names another action since does not count.
#[tokio::test]
async fn carried_actions_are_recognized_by_their_text() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let db = core.db();
    let p = project_with_two_meetings(&core);
    let closed = db.actions("pub").unwrap().remove(0);
    let reused = db.actions("rh").unwrap().remove(0);
    db.insert_meeting(&meeting("next", 25, Some(p))).unwrap();
    core.add_note("next", "Point sur la note").unwrap();
    core.regenerate_report("next").unwrap();
    let jobs = run_jobs(&core);
    let run = agent.run().await;
    db.set_action_status(closed.id, "done").unwrap();
    db.replace_decisions_actions(
        "rh",
        &[],
        &[NewAction { text: "Préparer la démo".into(), due: Some("mardi".into()), ..Default::default() }],
    )
    .unwrap();
    assert_eq!(db.actions("rh").unwrap()[0].id, reused.id);
    run.answer(&format!(
        "# Comité\n\n```json\n{{\"actions\": [{{\"text\": \"Publier la note\", \"continues\": {}}}, \
         {{\"text\": \"Reprendre le dossier\", \"due\": \"jeudi\", \"continues\": {}}}]}}\n```",
        closed.id, reused.id
    ));
    ended(jobs).await;
    let created: Vec<String> = db.actions("next").unwrap().into_iter().map(|a| a.text).collect();
    assert_eq!(created, ["Reprendre le dossier"]);
    assert_eq!(db.actions("rh").unwrap()[0].due.as_deref(), Some("mardi"), "the other action keeps its date");
}

/// A summary that cannot even be prepared ends in error: the meeting does not stay "in progress".
#[tokio::test]
async fn summary_that_cannot_be_prepared_ends_in_error() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let p = project_with_two_meetings(&core);
    core.add_note("pub", "Point sur la note").unwrap();
    core.regenerate_report("pub").unwrap();
    core.db().with(|c| c.execute("UPDATE projects SET connectors='{' WHERE id=?1", [p])).unwrap();
    ended(run_jobs(&core)).await;
    assert_eq!((get(&core, "pub").status.as_str(), agent.pending()), ("error", 0));
}

/// A panicking project job tells the user, as a failing one does.
#[tokio::test]
async fn panicking_project_job_notifies() {
    for (kind, title) in
        [(JobKind::CheckActions, "⚠️ Vérification des actions en échec"), (JobKind::ProjectStatus, "⚠️ État du projet en échec")]
    {
        let core = core();
        let job = core.db().enqueue_job(kind, None, &serde_json::json!({ "project_id": 7, "test_panic": true })).unwrap();
        let mut events = core.subscribe();
        ended(run_jobs(&core)).await;
        assert_eq!(core.db().get_job(job).unwrap().unwrap().status, "error");
        let notes: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|e| if let CoreEvent::Notify { title, route, .. } = e { Some((title, route)) } else { None })
            .collect();
        assert_eq!(notes, [(title.to_string(), Some("/projects/7".to_string()))]);
    }
}

/// Accepting a proposal: only the one the user read, whatever became of the project's format.
#[test]
fn context_proposal_is_the_one_the_user_read() {
    let core = core();
    let db = core.db();
    let p = project_with_two_meetings(&core);
    db.with(|c| c.execute("UPDATE projects SET template='format-supprime' WHERE id=?1", [p])).unwrap();
    db.save_project_status(p, "## État", Some("Livraison le 19 mars.")).unwrap();
    let err = core.apply_context_proposal(p, Some("Livraison le 12 mars.")).unwrap_err().to_string();
    assert_eq!(err, "la proposition de contexte a changé : relisez-la avant de l'accepter");
    assert_eq!(core.project_detail(p).unwrap().project.context, "");
    let d = core.apply_context_proposal(p, Some("Livraison le 19 mars.")).unwrap();
    assert_eq!((d.project.context.as_str(), d.status.unwrap().context_proposal), ("Livraison le 19 mars.", None));
    assert_eq!(d.project.template.as_deref(), Some("format-supprime"));
}

/// The meeting is attached even if the reminder that follows fails.
#[test]
fn a_failed_reminder_does_not_fail_the_attachment() {
    let core = core();
    let db = core.db();
    let p = project_with_two_meetings(&core);
    db.insert_meeting(&Meeting { status: "live".into(), ..meeting("now", 30, None) }).unwrap();
    db.with(|c| c.execute_batch("ALTER TABLE actions RENAME TO actions_away")).unwrap();
    core.set_meeting_project("now", Some(p)).unwrap();
    assert_eq!(get(&core, "now").project_id, Some(p));
}

/// Unreadable dismissed suggestions are not overwritten by the next one.
#[test]
fn unreadable_dismissed_suggestions_are_kept() {
    let core = core();
    core.db().set_runtime("project_suggestions_dismissed", "pas du JSON").unwrap();
    assert!(core.dismiss_project_suggestion("Daily").is_err());
    assert_eq!(core.db().get_runtime("project_suggestions_dismissed").unwrap().unwrap().0, "pas du JSON");
}

/// Answers Sténo gives by itself are in the language of the settings.
#[test]
fn direct_answers_follow_the_language() {
    for (lang, expected) in [
        (
            "fr",
            [
                "✅ Action notée : Relire",
                "Je ne publie rien à l'extérieur.",
                "Réunion confidentielle : aucune recherche.",
                "Demande annulée : où en est-on ?",
                "Aucune demande en cours.",
                "Aucune écoute en cours.",
            ],
        ),
        (
            "en",
            [
                "✅ Action noted: Relire",
                "I never publish anything outside.",
                "Confidential meeting: no search.",
                "Request cancelled: où en est-on ?",
                "No request in progress.",
                "Not listening.",
            ],
        ),
    ] {
        let core = core();
        let mut s = core.settings();
        s.profile.language = lang.into();
        core.save_settings(s).unwrap();
        core.db().insert_meeting(&meeting("m", 1, None)).unwrap();
        core.db().insert_meeting(&Meeting { confidential: true, ..meeting("rh", 2, None) }).unwrap();
        let summary = |r: Request| r.summary.unwrap();
        let note = super::create_request(&core.inner, Some("m"), "text", Intent::Note, "relire", Some("action"), &[]).unwrap();
        let publish = core.ask("poste ça sur Slack", Some("m"), "text").unwrap();
        assert!(publish.answer_md.as_deref().unwrap().starts_with(expected[1].trim_end_matches('.')), "{publish:?}");
        let refused = core.ask("où en est-on ?", Some("rh"), "text").unwrap();
        core.ask("où en est-on ?", Some("m"), "text").unwrap();
        let cancelled = core.ask_history("annule", "text").unwrap();
        let none = core.ask_history("annule", "text").unwrap();
        let stop = core.ask_history("arrête l'écoute", "text").unwrap();
        let error = if lang == "fr" { "réunion confidentielle : aucun appel IA" } else { "confidential meeting: no AI calls" };
        assert_eq!(refused.error.as_deref(), Some(error));
        assert_eq!(core.db().get_request(&refused.id).unwrap().unwrap().error.as_deref(), Some(error));
        assert_eq!([note, publish, refused, cancelled, none, stop].map(summary), expected);
    }
}

/// Deleting all the data stops what is being read from it.
#[tokio::test]
async fn deleting_everything_stops_the_runs() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    project_with_two_meetings(&core);
    core.ask_history("Publier la note ?", "text").unwrap();
    let jobs = run_jobs(&core);
    let _run = agent.run().await;
    core.delete_all_data().unwrap();
    ended(jobs).await;
    assert!(core.db().get_report("pub").unwrap().is_none());
}

/// Deleting a meeting, a project with its meetings, or everything, removes what the agent CLIs kept
/// of their runs in their own history, and nothing else.
#[test]
fn deleted_meetings_leave_the_agents_history() {
    let core = core();
    let p = project_with_two_meetings(&core);
    let solo = Meeting { agent_provider: Some("claude-code".into()), agent_session_id: Some("s-solo".into()), ..meeting("solo", 3, None) };
    core.db().insert_meeting(&solo).unwrap();
    let run = |id: &str| {
        let dir = crate::paths::runs_dir().join(id);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    };
    // Claude Code: the session recorded for the meeting, in the folder named after its run folder.
    let claude = |dir: &std::path::Path| {
        let name: String = dir.to_str().unwrap().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        crate::paths::home().join("claude-config/projects").join(name)
    };
    let solo_dir = run("solo");
    std::fs::create_dir_all(claude(&solo_dir)).unwrap();
    std::fs::write(claude(&solo_dir).join("s-solo.jsonl"), "{}\n").unwrap();
    // Codex: logs found by the run folder they record (a project forgets its meetings' sessions).
    let day = crate::paths::home().join("codex-home/sessions/2026/11/02");
    std::fs::create_dir_all(&day).unwrap();
    let log = |thread: &str, cwd: &std::path::Path| {
        let path = day.join(format!("rollout-2026-11-02T09-30-00-{thread}.jsonl"));
        let meta = serde_json::json!({ "type": "session_meta", "payload": { "id": thread, "cwd": cwd } });
        std::fs::write(&path, format!("{meta}\n")).unwrap();
        path
    };
    let rh = log("t-rh", &run("rh"));
    let global = log("t-global", &run("_global"));
    let own = log("t-own", &crate::paths::home().join("projets/nova"));

    core.delete_meeting("solo").unwrap();
    assert!(!claude(&solo_dir).exists(), "its session, then the emptied folder");
    assert!(rh.exists() && global.exists());
    core.delete_project(p, true).unwrap();
    assert!(!rh.exists());
    assert!(global.exists(), "questions about past meetings stay until everything is deleted");
    core.delete_all_data().unwrap();
    assert!(!global.exists());
    assert!(own.exists(), "the user's own sessions are never touched");
}

/// "Delete everything" leaves no copy of a transcript behind: not in the backups, the logs, or the
/// free pages of the database and its write-ahead log; the saved repositories and connectors go too.
#[test]
fn deleting_everything_leaves_no_copy_behind() {
    use std::io::Write;
    const SENTENCE: &str = "Le verger de Montclair ouvrira ses portes au printemps";
    let found =
        |p: &std::path::Path, needle: &str| std::fs::read(p).is_ok_and(|bytes| bytes.windows(needle.len()).any(|w| w == needle.as_bytes()));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("steno.db");
    let wal = dir.path().join("steno.db-wal");
    let core = Core::new(Db::open(&path).unwrap(), Default::default()).unwrap();
    core.db().insert_meeting(&meeting("verger", 1, None)).unwrap();
    for _ in 0..200 {
        let segment = crate::db::NewSegment {
            meeting_id: "verger".into(),
            ts: crate::now_iso(),
            t0: None,
            t1: None,
            channel: "me".into(),
            speaker: "Moi".into(),
            text: SENTENCE.into(),
            private: false,
            is_echo: false,
        };
        core.db().insert_segment(&segment).unwrap();
    }
    core.db().add_repo("/srv/depots/verger-montclair", "verger-montclair").unwrap();
    core.db().sync_connectors("claude", &[("Agenda Montclair".into(), "connected".into())], true).unwrap();
    core.dismiss_project_suggestion("Point Montclair").unwrap();
    // A daily backup, a backup made before a migration, and the logs (one held open in append
    // mode, as the app's own log).
    crate::maintenance::daily_backup(&core.inner).unwrap();
    let backups = crate::paths::backups_dir();
    std::fs::copy(backups.read_dir().unwrap().next().unwrap().unwrap().path(), backups.join("avant-migration-v3-20261101-090000.db"))
        .unwrap();
    let logs = crate::paths::logs_dir();
    crate::paths::create_private_dir(&logs.join("old")).unwrap();
    std::fs::write(logs.join("old").join("steno.log.1"), SENTENCE).unwrap();
    std::fs::write(logs.join("update.log"), SENTENCE).unwrap();
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open(logs.join("steno.log")).unwrap();
    writeln!(log, "scheduled meeting « {SENTENCE} » resumed").unwrap();
    assert!(found(&path, SENTENCE) || found(&wal, SENTENCE));
    assert!(backups.read_dir().unwrap().all(|e| found(&e.unwrap().path(), SENTENCE)));

    core.delete_all_data().unwrap();

    assert_eq!(backups.read_dir().unwrap().count(), 0);
    assert!(core.db().list_repos().unwrap().is_empty());
    assert!(core.db().list_connectors(None).unwrap().is_empty());
    assert!(core.inner.db.get_runtime(super::projects::DISMISSED_KEY).unwrap().is_none());
    for file in [&path, &wal] {
        for needle in [SENTENCE, "Montclair", "Comité verger"] {
            assert!(!found(file, needle), "{needle} in {}", file.display());
        }
    }
    let names: Vec<_> = logs.read_dir().unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert_eq!(std::fs::metadata(logs.join("update.log")).unwrap().len(), 0);
    // The log still being written goes on from its new, empty start.
    writeln!(log, "after").unwrap();
    assert_eq!(std::fs::read_to_string(logs.join("steno.log")).unwrap(), "after\n");
}

// ------------------------------------------------------------------ what may start again

/// A repository, checked in the settings.
fn repo(core: &Core, dir: &std::path::Path, name: &str) -> i64 {
    let path = dir.join(name);
    std::fs::create_dir_all(&path).unwrap();
    core.db().add_repo(&path.display().to_string(), name).unwrap().id
}

/// The failure notifications received.
fn failures(events: &mut tokio::sync::broadcast::Receiver<CoreEvent>) -> Vec<(String, Option<String>)> {
    std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|e| match e {
            CoreEvent::Notify { title, route, .. } if title.contains("échec") => Some((title, route)),
            _ => None,
        })
        .collect()
}

/// The ways the project `p` of the meeting `pub` stops being its project.
fn departures() -> [(&'static str, Change); 3] {
    [
        ("detached", |core, _| core.set_meeting_project("pub", None).unwrap()),
        ("project deleted", |core, p| core.delete_project(p, false).unwrap()),
        ("merged", |core, p| {
            let other = core.create_project("Orion").unwrap().project.id;
            core.merge_projects(p, other).unwrap();
        }),
    ]
}

/// A correlation started for a project that only lets one repository be read never starts again by
/// itself with the others.
#[tokio::test]
async fn correlation_never_restarts_with_wider_sources() {
    for (how, change) in departures() {
        for deaf in [false, true] {
            let core = core();
            let dir = tempfile::tempdir().unwrap();
            let mut agent = FakeAgent::install_with(&core, Behaviour { deaf, resume: true });
            let mut s = core.settings();
            s.correlation.mode = CorrelationMode::OnDemand;
            core.save_settings(s).unwrap();
            let p = core.create_project("Nova").unwrap().project.id;
            let kept = repo(&core, dir.path(), "front");
            repo(&core, dir.path(), "back");
            let settings = ProjectSettings { repo_ids: Some(vec![kept]), correlation: Some(CorrelationMode::Auto), ..Default::default() };
            core.set_project_settings(p, &settings).unwrap();
            core.db().insert_meeting(&Meeting { correlation: Some(CorrelationMode::OnDemand), ..meeting("pub", 16, Some(p)) }).unwrap();
            core.db().save_report("pub", "# Comité", None, None, false).unwrap();
            core.correlate("pub").unwrap();
            let job = core.db().pending_jobs().unwrap()[0].id;
            let jobs = run_jobs(&core);
            let run = agent.run().await;
            assert_eq!(run.req.repos.len(), 1);
            let mut events = core.subscribe();
            change(&core, p);
            run.answer("## Liens avec le code et les outils\n\n- trop tard");
            assert_eq!(ended(jobs).await, 1, "{how}, deaf = {deaf}");
            assert_eq!(agent.pending(), 0, "{how}: nobody asked for a second run");
            assert!(!core.db().get_report("pub").unwrap().unwrap().correlated);
            assert_eq!(core.db().get_job(job).unwrap().unwrap().status, "error");
            assert_eq!(failures(&mut events), [("⚠️ Corrélation en échec".to_string(), Some("/meetings/pub".to_string()))], "{how}");
        }
    }
}

/// It does start again in the same project, or where it is automatic and reads nothing more.
#[tokio::test]
async fn correlation_restarts_with_what_it_already_had() {
    let other_agent = FakeAgent::new(Behaviour { deaf: false, resume: true });
    // (repositories of the new project, its search agent, whether it starts again)
    let cases = [
        ("same", "", true),
        ("narrower", "", true),
        ("wider", "", false),
        ("narrower", other_agent.id.as_str(), false),
        ("not automatic", "", false),
        ("another model", "", false),
    ];
    for (case, search_agent, again) in cases {
        let core = core();
        let dir = tempfile::tempdir().unwrap();
        let mut agent = FakeAgent::install(&core);
        let (front, back, infra) = (repo(&core, dir.path(), "front"), repo(&core, dir.path(), "back"), repo(&core, dir.path(), "infra"));
        let p = core.create_project("Nova").unwrap().project.id;
        let narrowed = |ids: Vec<i64>, agent: &str| ProjectSettings {
            repo_ids: Some(ids),
            correlation: Some(CorrelationMode::Auto),
            agent: Some(crate::settings::TierChoices {
                search: crate::settings::TierChoice { agent: agent.into(), ..Default::default() },
                ..Default::default()
            }),
            ..Default::default()
        };
        core.set_project_settings(p, &narrowed(vec![front, back], "")).unwrap();
        let q = core.create_project("Orion").unwrap().project.id;
        let ids = if case == "wider" { vec![front, infra] } else { vec![front] };
        let mut settings = narrowed(ids, search_agent);
        if case == "not automatic" {
            settings.correlation = Some(CorrelationMode::OnDemand);
        }
        if case == "another model" {
            settings.agent.as_mut().unwrap().search.model = "anthropic/cloud".into();
        }
        core.set_project_settings(q, &settings).unwrap();
        core.db().insert_meeting(&meeting("pub", 16, Some(p))).unwrap();
        core.db().save_report("pub", "# Comité", None, None, false).unwrap();
        core.correlate("pub").unwrap();
        let jobs = run_jobs(&core);
        let _first = agent.run().await;
        core.set_meeting_project("pub", Some(q)).unwrap();
        if case == "same" {
            core.set_meeting_project("pub", Some(p)).unwrap();
        }
        if again {
            let second = agent.run().await;
            assert_eq!(second.req.repos.len(), if case == "same" { 2 } else { 1 }, "{case}");
            second.answer("## Liens avec le code et les outils\n\n- front");
        }
        ended(jobs).await;
        assert_eq!(agent.pending(), 0);
        assert_eq!(core.db().get_report("pub").unwrap().unwrap().correlated, again, "{case} {search_agent}");
    }
}

/// Settings whose summaries are written with this model.
fn set_summary_model(core: &Core, model: &str) {
    let mut s = core.settings();
    s.agent.tiers.summary.model = model.into();
    core.save_settings(s).unwrap();
}

/// A summary written by the agent its project chose is never written again by another one, nor by
/// another model of the same one (which may be another vendor's): the user decides.
#[tokio::test]
async fn summary_never_restarts_with_another_agent() {
    for (how, change) in departures() {
        for (deaf, global_model, model) in
            [(false, "", ""), (true, "", ""), (false, "anthropic/cloud", "ollama/local"), (true, "", "ollama/local")]
        {
            let core = core();
            let mut default_agent = FakeAgent::install_with(&core, Behaviour { deaf, resume: true });
            let mut chosen = FakeAgent::new(Behaviour { deaf, resume: true });
            set_summary_model(&core, global_model);
            let same_agent = !model.is_empty();
            if same_agent {
                std::mem::swap(&mut default_agent, &mut chosen);
            }
            let p = core.create_project("Nova").unwrap().project.id;
            let agent = crate::settings::TierChoices {
                summary: crate::settings::TierChoice {
                    agent: if same_agent { String::new() } else { chosen.id.clone() },
                    model: model.into(),
                    ..Default::default()
                },
                ..Default::default()
            };
            core.set_project_settings(p, &ProjectSettings { agent: Some(agent), ..Default::default() }).unwrap();
            core.db().insert_meeting(&meeting("pub", 16, Some(p))).unwrap();
            core.add_note("pub", "Point sur la note").unwrap();
            core.regenerate_report("pub").unwrap();
            let job = core.db().pending_jobs().unwrap()[0].id;
            let jobs = run_jobs(&core);
            let run = chosen.run().await;
            assert_eq!(run.req.model.as_deref().unwrap_or_default(), model);
            let mut events = core.subscribe();
            change(&core, p);
            run.answer("# Comité\n\n## En bref\nTrop tard\n");
            assert_eq!(ended(jobs).await, 1, "{how}, deaf = {deaf}, model = {model}");
            assert_eq!((default_agent.pending(), chosen.pending()), (0, 0), "{how}: nobody asked for a second run");
            assert_eq!(get(&core, "pub").status, "error");
            assert!(core.db().get_report("pub").unwrap().is_none());
            assert_eq!(core.db().get_job(job).unwrap().unwrap().status, "error");
            assert_eq!(failures(&mut events), [("⚠️ Compte rendu en échec".to_string(), Some("/meetings/pub".to_string()))], "{how}");
            // The user's choice.
            core.regenerate_report("pub").unwrap();
            let jobs = run_jobs(&core);
            let asked = if same_agent { &mut chosen } else { &mut default_agent };
            asked.run().await.answer("# Comité\n\n## En bref\nFait\n");
            ended(jobs).await;
            assert_eq!(get(&core, "pub").status, "done");
        }
    }
}

/// In the same project, a summary that starts again follows what its settings say now: the user
/// changed them on purpose.
#[tokio::test]
async fn summary_restarted_in_its_project_follows_its_settings() {
    let core = core();
    let mut first = FakeAgent::install(&core);
    set_summary_model(&core, "ollama/local");
    let p = project_with_two_meetings(&core);
    core.db().insert_meeting(&meeting("next", 25, Some(p))).unwrap();
    core.add_note("next", "Point sur la note").unwrap();
    core.regenerate_report("next").unwrap();
    let jobs = run_jobs(&core);
    let _sent = first.run().await;
    let mut other = FakeAgent::install(&core);
    set_summary_model(&core, "anthropic/cloud");
    core.set_confidential("rh", true).unwrap();
    let again = other.run().await;
    assert_eq!(again.req.model.as_deref(), Some("anthropic/cloud"));
    assert!(!again.req.prompt.contains(SECRET));
    again.answer("# Comité\n\n## En bref\nFait\n");
    ended(jobs).await;
    assert_eq!(get(&core, "next").status, "done");
}

/// A job that should start again but cannot be queued ends in error, with its meeting.
#[tokio::test]
async fn a_restart_that_fails_ends_in_error() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    project_with_two_meetings(&core);
    core.add_note("pub", "Point sur la note").unwrap();
    core.regenerate_report("pub").unwrap();
    let job = core.db().pending_jobs().unwrap()[0].id;
    let jobs = run_jobs(&core);
    let _run = agent.run().await;
    core.db()
        .with(|c| c.execute_batch("CREATE TRIGGER full BEFORE INSERT ON jobs BEGIN SELECT RAISE(ABORT, 'disque plein'); END;"))
        .unwrap();
    let mut events = core.subscribe();
    core.set_meeting_project("pub", None).unwrap();
    ended(jobs).await;
    assert_eq!(get(&core, "pub").status, "error");
    assert_eq!(core.db().get_job(job).unwrap().unwrap().status, "error");
    assert_eq!(failures(&mut events).len(), 1);
}

/// Work already queued is not queued twice.
#[test]
fn a_restart_does_not_duplicate_queued_work() {
    let core = core();
    let db = core.db();
    let p = project_with_two_meetings(&core);
    let queue = |kind: JobKind, m: Option<&str>, payload: serde_json::Value| db.enqueue_job(kind, m, &payload).unwrap();
    let count = |kind: JobKind| db.pending_jobs().unwrap().iter().filter(|j| j.kind == kind).count();
    queue(JobKind::Report, Some("pub"), serde_json::json!({}));
    let report = db.claim_job(&[JobKind::Report]).unwrap().unwrap();
    queue(JobKind::Report, Some("rh"), serde_json::json!({}));
    assert!(db.restart_job(&report, &report.payload, "x").unwrap());
    assert_eq!(count(JobKind::Report), 2, "another meeting's summary does not count");
    let report = db.claim_job(&[JobKind::Report]).unwrap().unwrap();
    assert_eq!(report.meeting_id.as_deref(), Some("rh"));
    queue(JobKind::Report, Some("rh"), serde_json::json!({}));
    assert!(db.restart_job(&report, &report.payload, "x").unwrap());
    assert_eq!(count(JobKind::Report), 2, "already queued");

    let kind = JobKind::ProjectStatus;
    queue(kind, None, serde_json::json!({ "project_id": p }));
    let status = db.claim_job(&[kind]).unwrap().unwrap();
    queue(kind, None, serde_json::json!({ "project_id": p + 1 }));
    assert!(db.restart_job(&status, &status.payload, "x").unwrap());
    assert_eq!(count(kind), 2, "another project's status does not count");
}

/// The end of a job whose row is gone says nothing about the job that was given its id.
#[test]
fn a_late_end_never_touches_the_job_that_reused_its_id() {
    let core = core();
    let db = core.db();
    project_with_two_meetings(&core);
    let gone = db.enqueue_job(JobKind::Report, Some("rh"), &serde_json::json!({})).unwrap();
    let late = db.claim_job(&[JobKind::Report]).unwrap().unwrap();
    core.delete_meeting("rh").unwrap();
    let reused = db.enqueue_job(JobKind::Report, Some("pub"), &serde_json::json!({})).unwrap();
    assert_eq!(reused, gone, "SQLite gives the id again");
    let status = || db.get_job(reused).unwrap().unwrap().status;
    // Queued, then running under its own claim.
    for expected in ["pending", "running"] {
        for end in ["done", "cancelled", "error"] {
            assert!(!db.finish_job(&late, end, Some("trop tard")).unwrap());
        }
        assert!(!db.restart_job(&late, &late.payload, "trop tard").unwrap());
        assert_eq!(status(), expected);
        if expected == "pending" {
            assert_eq!(db.claim_job(&[JobKind::Report]).unwrap().unwrap().id, reused);
        }
    }
    assert_eq!(db.pending_jobs().unwrap().len(), 1);
    // Interrupted, recovered and claimed again: the first run no longer speaks for it.
    let first = db.get_job(reused).unwrap().unwrap();
    db.recover_jobs("x").unwrap();
    let second = db.claim_job(&[JobKind::Report]).unwrap().unwrap();
    assert!(!db.finish_job(&first, "error", None).unwrap() && db.finish_job(&second, "done", None).unwrap());
}

// ------------------------------------------------------------------ answers given earlier

/// An answer that quotes a withdrawn meeting is not sent again: neither to an agent that cannot
/// resume its session, nor for the summary. It stays visible to the user.
#[tokio::test]
async fn answers_quoting_a_withdrawn_meeting_are_not_replayed() {
    for (how, withdraw) in withdrawals() {
        let core = core();
        let mut agent = FakeAgent::install_with(&core, Behaviour { deaf: false, resume: false });
        let db = core.db();
        let p = project_with_two_meetings(&core);
        db.insert_meeting(&Meeting { status: "live".into(), ..meeting("now", 30, Some(p)) }).unwrap();
        let ask = async |agent: &mut FakeAgent, question: &str, answer: &str| {
            let r = core.ask(question, Some("now"), "text").unwrap();
            let jobs = run_jobs(&core);
            let run = agent.run().await;
            let prompt = run.req.prompt.clone();
            run.answer(answer);
            ended(jobs).await;
            (r.id, prompt)
        };
        let (first, _) = ask(&mut agent, "où en est-on ?", &format!("TL;DR: décidé : {SECRET}")).await;
        let (_, prompt) = ask(&mut agent, "et ensuite ?", "TL;DR: rien").await;
        assert!(prompt.contains(&format!("décidé : {SECRET}")), "{how}: replayed while it may be read");

        withdraw(&core, p);
        assert!(db.get_request(&first).unwrap().unwrap().summary.unwrap().contains(SECRET), "the user keeps it");
        let (_, prompt) = ask(&mut agent, "et après ?", "TL;DR: fin").await;
        assert!(!prompt.contains(SECRET), "{how}: {prompt}");
        db.set_meeting_status("now", "ended").unwrap();
        core.add_note("now", "Point sur la note").unwrap();
        core.regenerate_report("now").unwrap();
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        assert!(!run.req.prompt.contains(SECRET), "{how}: {}", run.req.prompt);
        assert!(run.req.prompt.contains("où en est-on ?") && run.req.prompt.contains("→ fin"), "{how}: {}", run.req.prompt);
        run.answer("# Comité");
        ended(jobs).await;
    }
}

/// Nor is it once its own meeting belongs to another project, or its project is gone.
#[test]
fn answers_do_not_follow_their_meeting_to_another_project() {
    let core = core();
    let db = core.db();
    let p = project_with_two_meetings(&core);
    let q = core.create_project("Orion").unwrap().project.id;
    let r = core.ask("où en est-on ?", Some("pub"), "text").unwrap();
    db.set_request_context(&r.id, p, db.project_source_rev(p).unwrap().unwrap()).unwrap();
    assert!(db.finish_answered(&r.id, &RunScope::default(), "réponse", "réponse", &[]).unwrap());
    let replayed = || db.replayable_requests("pub").unwrap()[0].summary.is_some();
    assert!(replayed());
    // Confidential first: leaving takes nothing more away from the project, whose revision stays.
    core.set_confidential("pub", true).unwrap();
    db.set_request_context(&r.id, p, db.project_source_rev(p).unwrap().unwrap()).unwrap();
    core.set_meeting_project("pub", Some(q)).unwrap();
    core.set_confidential("pub", false).unwrap();
    assert!(!replayed());
    core.set_meeting_project("pub", Some(p)).unwrap();
    assert!(replayed());
    core.delete_project(p, false).unwrap();
    assert!(!replayed());
}

// ------------------------------------------------------------------ what a withdrawal forgets

/// A meeting in which nothing happened, planned or recorded, contributed nothing: it takes nothing
/// away.
#[test]
fn an_empty_meeting_takes_nothing_away() {
    // The meeting being listened to cannot be deleted (issue #190).
    let cases = withdrawals()
        .into_iter()
        .flat_map(|(how, w)| ["planned", "done", "live"].map(|status| (how, status, w)))
        .filter(|&(how, status, _)| (how, status) != ("deleted", "live"));
    for (how, status, withdraw) in cases {
        let core = core();
        let db = core.db();
        let p = project_with_two_meetings(&core);
        core.db().delete_meeting("rh").map(drop).unwrap();
        db.insert_meeting(&Meeting { status: status.into(), ..meeting("rh", 28, Some(p)) }).unwrap();
        // Asked, but not answered.
        core.ask("où en est-on ?", Some("rh"), "text").unwrap();
        db.set_agent_session("pub", &RunScope::default(), "fake", "s").unwrap();
        db.save_project_status(p, "## État", Some("Contexte")).unwrap();
        let rev = db.project_source_rev(p).unwrap();
        withdraw(&core, p);
        let st = core.project_detail(p).unwrap().status.unwrap_or_else(|| panic!("{how}, {status}: status lost"));
        assert_eq!((st.context_proposal.as_deref(), db.project_source_rev(p).unwrap()), (Some("Contexte"), rev), "{how}");
        assert!(get(&core, "pub").agent_session_id.is_some(), "{how}");
    }
    // Anything said, written or answered counts.
    let contributions: [(&str, Change); 6] = [
        ("note", |core, _| drop(core.add_note("plan", "x").unwrap())),
        ("action", |core, _| assert!(core.db().add_action("plan", None, "x", None).unwrap() > 0)),
        ("decision", |core, _| core.db().replace_decisions_actions("plan", &["x".into()], &[]).unwrap()),
        ("report", |core, _| assert_eq!(core.db().save_report("plan", "x", None, None, false).unwrap(), 1)),
        ("request", |core, _| {
            let r = core.ask("où en est-on ?", Some("plan"), "text").unwrap();
            assert!(core.db().finish_answered(&r.id, &RunScope::default(), "x", "x", &[]).unwrap());
        }),
        ("segment", |core, _| {
            let segment = crate::db::NewSegment {
                meeting_id: "plan".into(),
                ts: crate::now_iso(),
                t0: None,
                t1: None,
                channel: "me".into(),
                speaker: "Moi".into(),
                text: "x".into(),
                private: false,
                is_echo: false,
            };
            drop(core.db().insert_segment(&segment).unwrap());
        }),
    ];
    for (what, contribute) in contributions {
        let core = core();
        let p = project_with_two_meetings(&core);
        core.db().insert_meeting(&Meeting { status: "planned".into(), ..meeting("plan", 28, Some(p)) }).unwrap();
        contribute(&core, p);
        core.db().save_project_status(p, "## État", None).unwrap();
        core.set_confidential("plan", true).unwrap();
        assert!(core.project_detail(p).unwrap().status.is_none(), "{what}");
    }
}

/// Action checks were made with what other meetings of the project said: they go with it.
#[test]
fn action_checks_are_forgotten_with_a_withdrawn_meeting() {
    let after: [(&str, Change); 4] = [
        ("sibling confidential", |core, _| core.set_confidential("rh", true).unwrap()),
        ("sibling deleted", |core, _| core.delete_meeting("rh").unwrap()),
        ("moved itself", |core, _| core.set_meeting_project("pub", None).unwrap()),
        ("project deleted", |core, p| core.delete_project(p, false).unwrap()),
    ];
    for (how, change) in after {
        let core = core();
        let db = core.db();
        let p = project_with_two_meetings(&core);
        let free = core.create_project("Orion").unwrap().project.id;
        db.insert_meeting(&meeting("o", 20, Some(free))).unwrap();
        let mut ids = vec![db.add_action("o", None, "Autre", None).unwrap()];
        ids.push(db.actions("pub").unwrap()[0].id);
        for id in ids {
            db.set_action_check(id, Some((CheckStatus::Done, SECRET, Some("https://wiki.example.test/1")))).unwrap();
        }
        // A session too, in both the meeting and its project's others.
        for m in ["pub", "o"] {
            db.set_agent_session(m, &RunScope::default(), "fake", "s").unwrap();
        }
        change(&core, p);
        let a = db.actions("pub").unwrap().remove(0);
        assert!(a.check.is_none() && a.status == "open", "{how}");
        assert_eq!(get(&core, "pub").agent_session_id, None, "{how}");
        assert!(db.actions("o").unwrap()[0].check.is_some(), "{how}: another project");
        assert!(get(&core, "o").agent_session_id.is_some(), "{how}: another project");
    }
}

/// However many meetings a change withdraws, their project forgets once.
#[test]
fn a_project_forgets_once_per_change() {
    let core = core();
    let db = core.db();
    let p = project_with_two_meetings(&core);
    for i in 0..5 {
        db.insert_meeting(&meeting(&format!("m{i}"), 20, Some(p))).unwrap();
    }
    let rev = |p| db.project_source_rev(p).unwrap().unwrap();
    assert_eq!(rev(p), 0);
    core.set_project_settings(p, &confidential_project()).unwrap();
    assert_eq!(rev(p), 1);
    let into = core.create_project("RH").unwrap().project.id;
    core.set_project_settings(into, &confidential_project()).unwrap();
    let before = rev(into);
    core.merge_projects(p, into).unwrap();
    assert_eq!(rev(into), before + 1);
}

/// A status queued when its only source was withdrawn has nothing to say: not a failure.
#[tokio::test]
async fn queued_status_with_nothing_left_to_read_ends_quietly() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let p = project_with_two_meetings(&core);
    core.refresh_project_status(p).unwrap();
    let job = core.db().pending_jobs().unwrap()[0].id;
    core.set_confidential("pub", true).unwrap();
    core.delete_meeting("rh").unwrap();
    let mut events = core.subscribe();
    ended(run_jobs(&core)).await;
    assert_eq!(agent.pending(), 0);
    assert_eq!(core.db().get_job(job).unwrap().unwrap().status, "done");
    assert!(failures(&mut events).is_empty());
}

// ------------------------------------------------------------------ the gates, one by one

/// A withdrawal committed elsewhere (another process: nothing stops the run) while the run is
/// prepared is seen by the check that follows its registration: nothing reaches the agent.
#[tokio::test]
async fn withdrawn_while_preparing_never_reaches_the_agent() {
    use crate::core::AgentCall;
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let p = project_with_two_meetings(&core);
    let m = get(&core, "rh");
    let db = core.db().clone();
    agent.while_preparing(move || db.set_confidential("rh", true).unwrap());
    let refused = async |call: AgentCall<'_>| {
        tokio::time::timeout(Duration::from_secs(5), core.inner.run_agent(call)).await.expect("the run reached the agent").unwrap_err()
    };
    let err = refused(AgentCall::new(Some(&m), Tier::Summary, SECRET.into())).await;
    assert_eq!(err.to_string(), "réunion confidentielle : aucun appel IA");
    let rev = core.db().project_source_rev(p).unwrap();
    let db = core.db().clone();
    agent.while_preparing(move || db.set_confidential("pub", true).unwrap());
    let call = AgentCall { project: Some(p), project_rev: rev, ..AgentCall::new(None, Tier::Summary, SECRET.into()) };
    let err = refused(call).await;
    assert!(super::SourcesChanged::find(&err).is_some(), "{err:#}");
    assert_eq!(agent.pending(), 0);
}

/// Same, while the agent answers: the answer is not used.
#[tokio::test]
async fn withdrawn_elsewhere_while_running_drops_the_answer() {
    use crate::core::AgentCall;
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let p = project_with_two_meetings(&core);
    let c = core.clone();
    let run = tokio::spawn(async move {
        let call = AgentCall { project: Some(p), sources: vec!["rh".into()], ..AgentCall::new(None, Tier::Summary, SECRET.into()) };
        c.inner.run_agent(call).await
    });
    let sent = agent.run().await;
    core.db().set_confidential("rh", true).unwrap();
    sent.answer(SECRET);
    let err = run.await.unwrap().unwrap_err();
    assert!(super::SourcesChanged::find(&err).is_some(), "{err:#}");
}

/// Same, between the last check and the moment something is saved: each write checks again.
#[tokio::test]
async fn withdrawn_elsewhere_just_before_saving_is_not_saved() {
    // The session of a live request.
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let db = core.db().clone();
    let p = project_with_two_meetings(&core);
    db.insert_meeting(&Meeting { status: "live".into(), ..meeting("now", 30, Some(p)) }).unwrap();
    for (point, sql) in [
        ("session", "UPDATE projects SET source_rev = source_rev + 1"),
        // A move to a project that happens to be at the same revision.
        (
            "session",
            "INSERT INTO projects (id, name, created_at, source_rev) VALUES (77, 'Jumeau', '', 1); UPDATE meetings SET project_id=77 WHERE id='now'",
        ),
    ] {
        let r = core.ask("où en est-on ?", Some("now"), "text").unwrap();
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        let other = db.clone();
        pause::at(point, move || other.with(|c| c.execute_batch(sql)).unwrap());
        run.answer("TL;DR: réponse");
        ended(jobs).await;
        assert_eq!(get(&core, "now").agent_session_id, None, "{sql}");
        let r = db.get_request(&r.id).unwrap().unwrap();
        assert_eq!((r.status.as_str(), r.answer_md), ("cancelled", None), "{sql}");
    }

    // The answer to a question, over every meeting.
    let r = core.ask_history("Publier la note ou geler les salaires ?", "text").unwrap();
    let jobs = run_jobs(&core);
    let run = agent.run().await;
    let other = db.clone();
    pause::at("answer", move || other.set_confidential("rh", true).unwrap());
    run.answer(&format!("TL;DR: {SECRET}"));
    ended(jobs).await;
    let r = db.get_request(&r.id).unwrap().unwrap();
    assert_eq!((r.status.as_str(), r.summary.as_deref(), r.answer_md), ("cancelled", Some("Demande annulée."), None));

    // A check of the actions of two meetings: nothing of either is stored.
    let check = project_with_two_meetings_named(&core, "c1", "c2");
    core.check_project_actions(check).unwrap();
    let jobs = run_jobs(&core);
    let run = agent.run().await;
    let ids: Vec<i64> = ["c1", "c2"].iter().map(|m| db.actions(m).unwrap()[0].id).collect();
    let other = db.clone();
    pause::at("checks", move || other.set_confidential("c2", true).unwrap());
    run.answer(&format!("```json\n{{\"checks\": [{{\"id\": {}, \"status\": \"done\", \"evidence\": \"{SECRET}\"}}]}}\n```", ids[0]));
    // Started again without it.
    let again = agent.run().await;
    assert!(db.actions("c1").unwrap()[0].check.is_none());
    again.answer("```json\n{\"checks\": []}\n```");
    ended(jobs).await;

    // A summary, then a correlation.
    let p = core.create_project("Orion").unwrap().project.id;
    for (id, point) in [("summary", "summary"), ("links", "correlation")] {
        db.insert_meeting(&meeting(id, 20, Some(p))).unwrap();
        core.add_note(id, "Point sur la note").unwrap();
        db.save_report(id, "# Avant", None, None, false).unwrap();
        if point == "summary" {
            core.regenerate_report(id).unwrap();
        } else {
            core.correlate(id).unwrap();
        }
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        let other = db.clone();
        pause::at(point, move || other.set_confidential(id, true).unwrap());
        run.answer("# Trop tard\n\n```json\n{\"decisions\": [\"trop tard\"]}\n```");
        ended(jobs).await;
        let report = db.get_report(id).unwrap().unwrap();
        assert_eq!((report.version, report.markdown.as_str()), (1, "# Avant"), "{point}");
        assert!(db.decisions(id).unwrap().is_empty());
    }
    assert_eq!(agent.pending(), 0);
}

/// A run prepared without a project does not start once its meeting has one, whose settings it
/// would ignore.
#[tokio::test]
async fn a_run_prepared_without_a_project_does_not_ignore_a_new_one() {
    use crate::core::AgentCall;
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let p = project_with_two_meetings(&core);
    core.db().insert_meeting(&meeting("free", 20, None)).unwrap();
    let m = get(&core, "free");
    core.set_meeting_project("free", Some(p)).unwrap();
    let call = AgentCall::new(Some(&m), Tier::Search, "x".into());
    let err = tokio::time::timeout(Duration::from_secs(5), core.inner.run_agent(call)).await.unwrap().unwrap_err();
    assert!(super::SourcesChanged::find(&err).is_some(), "{err:#}");
    assert_eq!(agent.pending(), 0);
}

/// A summary is saved with everything it says, or not at all.
#[test]
fn a_summary_is_saved_whole() {
    let core = core();
    let db = core.db();
    project_with_two_meetings(&core);
    let before = db.decisions("pub").unwrap().remove(0);
    let save = |scope: &RunScope, replaced: &[ReplacedDecision]| {
        db.save_summary(&crate::db::NewSummary {
            meeting_id: "rh",
            scope,
            markdown: "# Après",
            provider: None,
            model: None,
            decisions: &["nouvelle".into()],
            actions: &[NewAction { text: "nouvelle".into(), ..Default::default() }],
            continued: &[],
            replaced,
        })
    };
    let state = || {
        let report = db.get_report("rh").unwrap().unwrap();
        (report.version, db.decisions("rh").unwrap()[0].text.clone(), db.actions("rh").unwrap()[0].text.clone())
    };
    let first = (1, SECRET.to_string(), SECRET.to_string());
    let withdrawn = RunScope { sources: vec!["absente".into()], ..Default::default() };
    assert!(save(&withdrawn, &[]).is_err());
    assert_eq!(state(), first);
    db.with(|c| {
        c.execute_batch("CREATE TRIGGER full BEFORE UPDATE OF replaced_in ON decisions BEGIN SELECT RAISE(ABORT, 'disque plein'); END;")
    })
    .unwrap();
    assert!(save(&RunScope::default(), &[ReplacedDecision { id: before.id, by: "nouvelle".into() }]).is_err());
    assert_eq!(state(), first, "the last step failed: no version without it");
    db.with(|c| c.execute_batch("DROP TRIGGER full")).unwrap();
    assert_eq!(save(&RunScope::default(), &[ReplacedDecision { id: before.id, by: "nouvelle".into() }]).unwrap(), 2);
    assert_eq!(state(), (2, "nouvelle".into(), "nouvelle".into()));
}

/// A decision of an earlier summary written again meanwhile: its id now names another one, which
/// the answer is not about.
#[tokio::test]
async fn replaced_decisions_are_recognized_by_their_text() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let db = core.db();
    let p = project_with_two_meetings(&core);
    db.insert_meeting(&meeting("next", 25, Some(p))).unwrap();
    core.add_note("next", "Date revue").unwrap();
    core.regenerate_report("next").unwrap();
    let jobs = run_jobs(&core);
    let run = agent.run().await;
    let sent = db.decisions("rh").unwrap().remove(0);
    db.replace_decisions_actions("rh", &["Autre décision".into()], &[]).unwrap();
    assert_eq!(db.decisions("rh").unwrap()[0].id, sent.id);
    run.answer(&format!("# Comité\n\n```json\n{{\"replaces\": [{{\"id\": {}, \"by\": \"Dégeler\"}}]}}\n```", sent.id));
    ended(jobs).await;
    assert_eq!(db.decisions("rh").unwrap()[0].replaced_in, None);
}

/// The proposal the user read goes through the API.
#[tokio::test]
async fn api_forwards_the_proposal_the_user_read() {
    let core = core();
    let p = project_with_two_meetings(&core);
    core.db().save_project_status(p, "## État", Some("Livraison le 19 mars.")).unwrap();
    let apply = async |proposal: &str| {
        crate::api::dispatch(&core, "apply_context_proposal", serde_json::json!({ "id": p, "proposal": proposal })).await
    };
    assert!(apply("Livraison le 12 mars.").await.is_err());
    assert_eq!(core.project_detail(p).unwrap().project.context, "");
    assert!(apply("Livraison le 19 mars.").await.is_ok());
}

/// Document limits count characters: accents do not weigh more.
#[test]
fn merged_documents_are_counted_in_characters() {
    let core = core();
    let db = core.db();
    let into = core.create_project("Orion").unwrap().project.id;
    let from = core.create_project("Nova").unwrap().project.id;
    let max = crate::context::MAX_PROJECT_CHARS;
    db.add_project_file(into, "a.md", "texte", 1, &"é".repeat(max - 10), false).unwrap();
    db.add_project_file(from, "b.md", "texte", 1, &"é".repeat(11), false).unwrap();
    assert!(core.merge_projects(from, into).is_err());
    let file = db.project_files(from).unwrap()[0].id;
    db.delete_project_file(file).unwrap();
    db.add_project_file(from, "b.md", "texte", 1, &"é".repeat(10), false).unwrap();
    assert_eq!(core.merge_projects(from, into).unwrap().doc_chars, i64::try_from(max).unwrap());
}

/// The error says which project cannot be read, in the user's language.
#[test]
fn unreadable_settings_name_their_project() {
    let core = core();
    let p = core.create_project("Nova").unwrap().project.id;
    core.db().with(|c| c.execute("UPDATE projects SET repo_ids='{' WHERE id=?1", [p])).unwrap();
    for err in [core.project_detail(p).map(drop), core.list_projects(true).map(drop)] {
        let err = format!("{:#}", err.unwrap_err());
        assert!(err.starts_with(&format!("réglages du projet {p} illisibles")), "{err}");
        assert!(crate::i18n_messages::localize("en", &err).starts_with(&format!("unreadable settings of project {p}")), "{err}");
    }
}

/// A request stopped by a withdrawal reads as any other cancellation, and one that fails says why,
/// in the language of the settings.
#[tokio::test]
async fn request_ends_follow_the_language() {
    for (lang, cancelled, missing, panicked) in [
        ("fr", "Demande annulée.", "projet introuvable", "tâche interrompue par une erreur interne"),
        ("en", "Request cancelled.", "project not found", "job interrupted by an internal error"),
    ] {
        let core = core();
        let mut agent = FakeAgent::install(&core);
        let mut s = core.settings();
        s.profile.language = lang.into();
        core.save_settings(s).unwrap();
        let db = core.db();
        let p = project_with_two_meetings(&core);
        let stopped = core.ask_history("Publier la note ou geler les salaires ?", "text").unwrap();
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        core.set_confidential("rh", true).unwrap();
        run.answer("x");
        ended(jobs).await;
        let r = db.get_request(&stopped.id).unwrap().unwrap();
        assert_eq!((r.status.as_str(), r.summary.as_deref(), r.error), ("cancelled", Some(cancelled), None));

        let lost = core.ask_history_in("Publier la note ?", "text", RequestScope::Project(p)).unwrap();
        db.with(|c| c.execute("DELETE FROM projects WHERE id=?1", [p])).unwrap();
        let broken = core.ask("où en est-on ?", None, "text").unwrap();
        db.with(|c| {
            c.execute(
                "UPDATE jobs SET payload=json_set(payload, '$.test_panic', 1) WHERE json_extract(payload, '$.request_id')=?1",
                [&broken.id],
            )
        })
        .unwrap();
        ended(run_jobs(&core)).await;
        let error = |id: &str| db.get_request(id).unwrap().unwrap().error;
        assert_eq!((error(&lost.id).as_deref(), error(&broken.id).as_deref()), (Some(missing), Some(panicked)));
    }
}

// ------------------------------------------------------------------ while a job waits

/// A correlation asked for or queued in a project does not read more because the meeting left it
/// before its turn came.
#[tokio::test]
async fn queued_correlation_never_reads_more() {
    for (how, change) in departures() {
        let core = core();
        let dir = tempfile::tempdir().unwrap();
        let mut agent = FakeAgent::install(&core);
        let p = core.create_project("Nova").unwrap().project.id;
        let kept = repo(&core, dir.path(), "front");
        repo(&core, dir.path(), "back");
        core.set_project_settings(p, &ProjectSettings { repo_ids: Some(vec![kept]), ..Default::default() }).unwrap();
        core.db().insert_meeting(&Meeting { correlation: Some(CorrelationMode::OnDemand), ..meeting("pub", 16, Some(p)) }).unwrap();
        core.db().save_report("pub", "# Comité", None, None, false).unwrap();
        core.correlate("pub").unwrap();
        change(&core, p);
        let mut events = core.subscribe();
        ended(run_jobs(&core)).await;
        assert_eq!(agent.pending(), 0, "{how}");
        assert_eq!(failures(&mut events).len(), 1, "{how}: the user is told");
        // Still there: it runs, with the project's own sources, even changed meanwhile.
        let p = core.create_project("Orion").unwrap().project.id;
        core.db().insert_meeting(&meeting("o", 17, Some(p))).unwrap();
        core.db().save_report("o", "# Comité", None, None, false).unwrap();
        core.correlate("o").unwrap();
        core.set_project_settings(p, &ProjectSettings { repo_ids: Some(vec![kept]), ..Default::default() }).unwrap();
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        assert_eq!(run.req.repos.len(), 1);
        run.answer("## Liens avec le code et les outils\n\n- front");
        ended(jobs).await;
    }
}

/// A meeting filed in its first project while a correlation waits: it runs if it reads nothing more.
#[tokio::test]
async fn queued_correlation_follows_its_meeting_into_a_first_project() {
    for (case, runs) in [("narrower", true), ("another agent", false), ("another model", false), ("off", false)] {
        let core = core();
        let dir = tempfile::tempdir().unwrap();
        let mut agent = FakeAgent::install(&core);
        let mut other = FakeAgent::new(Behaviour { deaf: false, resume: true });
        let front = repo(&core, dir.path(), "front");
        repo(&core, dir.path(), "back");
        let p = core.create_project("Nova").unwrap().project.id;
        let search = if case == "another agent" { other.id.clone() } else { String::new() };
        let settings = ProjectSettings {
            repo_ids: Some(vec![front]),
            correlation: Some(if case == "off" { CorrelationMode::Off } else { CorrelationMode::OnDemand }),
            agent: Some(crate::settings::TierChoices {
                search: crate::settings::TierChoice {
                    agent: search,
                    model: if case == "another model" { "anthropic/cloud".into() } else { String::new() },
                    ..Default::default()
                },
                ..Default::default()
            }),
            ..Default::default()
        };
        core.set_project_settings(p, &settings).unwrap();
        core.db().insert_meeting(&meeting("free", 16, None)).unwrap();
        core.db().save_report("free", "# Comité", None, None, false).unwrap();
        core.correlate("free").unwrap();
        core.set_meeting_project("free", Some(p)).unwrap();
        let mut events = core.subscribe();
        let jobs = run_jobs(&core);
        if runs {
            let run = agent.run().await;
            assert_eq!(run.req.repos.len(), 1);
            run.answer("## Liens avec le code et les outils\n\n- front");
        }
        ended(jobs).await;
        assert_eq!((agent.pending(), other.pending()), (0, 0), "{case}");
        assert_eq!(failures(&mut events).len(), usize::from(case.starts_with("another")), "{case}");
    }
}

/// A saved summary does not fail because its correlation cannot be queued.
#[tokio::test]
async fn summary_survives_a_correlation_that_cannot_be_queued() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let mut s = core.settings();
    s.correlation.mode = CorrelationMode::Auto;
    s.agent.tiers.search.agent = "disparu".into();
    core.save_settings(s).unwrap();
    let p = project_with_two_meetings(&core);
    core.db().save_project_status(p, "## État", None).unwrap();
    core.add_note("pub", "Point sur la note").unwrap();
    core.regenerate_report("pub").unwrap();
    let job = core.db().pending_jobs().unwrap()[0].id;
    let mut events = core.subscribe();
    let jobs = run_jobs(&core);
    agent.run().await.answer("# Comité\n\n## En bref\nFait\n");
    agent.run().await.answer("## État\n- fait");
    ended(jobs).await;
    assert_eq!((core.db().get_job(job).unwrap().unwrap().status.as_str(), get(&core, "pub").status.as_str()), ("done", "done"));
    assert_eq!(failures(&mut events), [("⚠️ Corrélation en échec".to_string(), Some("/meetings/pub".to_string()))]);
}

/// The job and the meeting whose summary will not come end together.
#[test]
fn a_failed_summary_ends_with_its_meeting() {
    let core = core();
    let db = core.db();
    project_with_two_meetings(&core);
    db.set_meeting_status("pub", "processing").unwrap();
    db.enqueue_job(JobKind::Report, Some("pub"), &serde_json::json!({})).unwrap();
    let job = db.claim_job(&[JobKind::Report]).unwrap().unwrap();
    db.with(|c| c.execute_batch("CREATE TRIGGER full BEFORE UPDATE OF status ON meetings BEGIN SELECT RAISE(ABORT, 'disque plein'); END;"))
        .unwrap();
    assert!(db.finish_job(&job, "error", Some("x")).is_err());
    assert_eq!(db.get_job(job.id).unwrap().unwrap().status, "running", "picked up again at the next start");
    db.with(|c| c.execute_batch("DROP TRIGGER full")).unwrap();
    assert!(db.finish_job(&job, "error", Some("x")).unwrap());
    assert_eq!(get(&core, "pub").status, "error");
}

/// A summary queued again after a withdrawal keeps the agent it was written by, whatever its meeting
/// becomes before its turn.
#[tokio::test]
async fn restarted_summary_keeps_its_agent_while_it_waits() {
    let core = core();
    let mut default_agent = FakeAgent::install(&core);
    let mut chosen = FakeAgent::new(Behaviour { deaf: false, resume: true });
    let p = project_with_two_meetings(&core);
    let agent = crate::settings::TierChoices {
        summary: crate::settings::TierChoice { agent: chosen.id.clone(), ..Default::default() },
        ..Default::default()
    };
    core.set_project_settings(p, &ProjectSettings { agent: Some(agent), ..Default::default() }).unwrap();
    core.db().insert_meeting(&meeting("next", 25, Some(p))).unwrap();
    core.add_note("next", "Point sur la note").unwrap();
    core.regenerate_report("next").unwrap();
    // One run only: the job queued again waits.
    let job = core.db().claim_job(&[JobKind::Report]).unwrap().unwrap();
    let inner = core.inner.clone();
    let run = tokio::spawn(async move { crate::jobs::execute(&inner, job).await });
    let _sent = chosen.run().await;
    core.set_confidential("rh", true).unwrap();
    run.await.unwrap();
    assert_eq!(core.db().pending_jobs().unwrap().len(), 1, "queued again");
    core.delete_project(p, false).unwrap();
    ended(run_jobs(&core)).await;
    assert_eq!((default_agent.pending(), chosen.pending()), (0, 0));
    assert_eq!(get(&core, "next").status, "error");
}

/// What a run may go on with: the same agent, and nothing more to read.
#[test]
fn origins_only_narrow() {
    let with_model = |agent: &str, model: Option<&str>, repos: &[&str], connectors: &[&str]| super::RunOrigin {
        project: None,
        agent: agent.into(),
        model: model.map(Into::into),
        repos: repos.iter().map(|r| r.to_string()).collect(),
        connectors: connectors.iter().map(|c| c.to_string()).collect(),
    };
    let origin = |agent: &str, repos: &[&str], connectors: &[&str]| with_model(agent, Some("local"), repos, connectors);
    let before = origin("a", &["front", "back"], &["jira"]);
    for (now, within) in [
        (origin("a", &["back", "front"], &["jira"]), true),
        (origin("a", &[], &[]), true),
        (origin("b", &["front"], &["jira"]), false),
        (with_model("a", Some("cloud"), &["front"], &["jira"]), false),
        (with_model("a", None, &["front"], &["jira"]), false),
        (origin("a", &["front", "infra"], &["jira"]), false),
        (origin("a", &["front"], &["jira", "wiki"]), false),
    ] {
        assert_eq!(now.within(&before), within, "{now:?}");
    }
}

/// The end of a summary that was cancelled says nothing about the one that replaced it.
#[tokio::test]
async fn a_cancelled_summary_does_not_end_its_replacement() {
    let core = core();
    let mut agent = FakeAgent::install_deaf(&core);
    project_with_two_meetings(&core);
    core.db().with(|c| c.execute("DELETE FROM reports WHERE meeting_id='pub'", [])).unwrap();
    core.add_note("pub", "Point sur la note").unwrap();
    core.regenerate_report("pub").unwrap();
    let first = core.db().claim_job(&[JobKind::Report]).unwrap().unwrap();
    let inner = core.inner.clone();
    let late = tokio::spawn(async move { crate::jobs::execute(&inner, first).await });
    let sent = agent.run().await;
    // Ticked by mistake, then unticked: the summary is queued again, for another project and agent.
    core.set_confidential("pub", true).unwrap();
    core.set_confidential("pub", false).unwrap();
    let mut other = FakeAgent::new(Behaviour { deaf: false, resume: true });
    let choice = crate::settings::TierChoice { agent: other.id.clone(), ..Default::default() };
    let settings =
        ProjectSettings { agent: Some(crate::settings::TierChoices { summary: choice, ..Default::default() }), ..Default::default() };
    let q = core.create_project("Orion").unwrap().project.id;
    core.set_project_settings(q, &settings).unwrap();
    core.set_meeting_project("pub", Some(q)).unwrap();
    let jobs = run_jobs(&core);
    let second = other.run().await;
    assert_eq!(get(&core, "pub").status, "processing");
    let mut events = core.subscribe();
    sent.answer("# Trop tard");
    late.await.unwrap();
    assert_eq!(get(&core, "pub").status, "processing", "still being written");
    assert!(failures(&mut events).is_empty());
    second.answer("# Comité\n\n## En bref\nFait\n");
    ended(jobs).await;
    assert_eq!(get(&core, "pub").status, "done");
}

// ------------------------------------------------------------------ joining a project

/// Joining a first project takes nothing away: what was already sent is answered, whatever comes
/// next. Only a confidential one does.
#[tokio::test]
async fn joining_a_project_keeps_what_was_already_asked() {
    for (secret, expected) in [(false, "done"), (true, "cancelled")] {
        let core = core();
        let mut agent = FakeAgent::install_deaf(&core);
        let db = core.db();
        let p = project_with_two_meetings(&core);
        if secret {
            core.set_project_settings(p, &confidential_project()).unwrap();
        }
        db.insert_meeting(&Meeting { status: "live".into(), ..meeting("now", 30, None) }).unwrap();
        let r = core.ask("où en est-on ?", Some("now"), "text").unwrap();
        let jobs = run_jobs(&core);
        let run = agent.run().await;
        core.set_meeting_project("now", Some(p)).unwrap();
        run.answer("TL;DR: réponse");
        ended(jobs).await;
        assert_eq!(db.get_request(&r.id).unwrap().unwrap().status, expected);

        // A correlation and a summary.
        for id in ["links", "summary"] {
            db.insert_meeting(&meeting(id, 20, None)).unwrap();
            core.add_note(id, "Point sur la note").unwrap();
            db.save_report(id, "# Avant", None, None, false).unwrap();
            if id == "summary" {
                core.regenerate_report(id).unwrap();
            } else {
                core.correlate(id).unwrap();
            }
            let jobs = run_jobs(&core);
            let run = agent.run().await;
            core.set_meeting_project(id, Some(p)).unwrap();
            run.answer("# Après");
            assert_eq!(ended(jobs).await, 1, "{id}: not sent again");
            assert_eq!(db.get_report(id).unwrap().unwrap().version, if secret { 1 } else { 2 }, "{id}");
        }
    }
}

/// Joined while a request is prepared: nothing was sent yet, so it is prepared again for the
/// project, whose settings apply.
#[tokio::test]
async fn request_is_prepared_again_for_the_project_its_meeting_joins() {
    let core = core();
    let mut agent = FakeAgent::install(&core);
    let db = core.db().clone();
    let p = project_with_two_meetings(&core);
    core.set_project_settings(p, &ProjectSettings { repo_ids: Some(vec![]), ..Default::default() }).unwrap();
    db.insert_meeting(&Meeting { status: "live".into(), ..meeting("now", 30, None) }).unwrap();
    let r = core.ask("où en est-on ?", Some("now"), "text").unwrap();
    let c = core.clone();
    agent.while_preparing(move || c.set_meeting_project("now", Some(p)).unwrap());
    let jobs = run_jobs(&core);
    let run = agent.run().await;
    assert!(run.req.prompt.contains("Publier la note") && run.req.repos.is_empty(), "the project's block and sources");
    run.answer("TL;DR: réponse");
    ended(jobs).await;
    assert_eq!(db.get_request(&r.id).unwrap().unwrap().status, "done");
}

/// A planned meeting made confidential as it starts in another project: that project never read it.
#[test]
fn starting_confidential_elsewhere_takes_nothing_from_the_new_project() {
    let core = core();
    let db = core.db();
    let (a, b) = (project_with_two_meetings(&core), project_with_two_meetings_named(&core, "o1", "o2"));
    db.insert_meeting(&Meeting { status: "planned".into(), ..meeting("plan", 28, Some(a)) }).unwrap();
    core.add_note("plan", "x").unwrap();
    for p in [a, b] {
        db.save_project_status(p, "## État", None).unwrap();
    }
    core.inner.settle(&db.activate_planned("plan", "2026-11-30T09:30:00+01:00", None, Some(b), true).unwrap());
    let m = get(&core, "plan");
    assert_eq!((m.project_id, m.confidential, m.status.as_str()), (Some(b), true, "live"));
    assert!(core.project_detail(a).unwrap().status.is_none() && core.project_detail(b).unwrap().status.is_some());
}
