//! What follows the end of a meeting: whether a summary is written on its own, and the window
//! asked for after a stop by the user.

use super::*;
use crate::core::{Core, CoreOptions};
use crate::model::JobKind;

fn core(report: impl Fn(&mut crate::settings::ReportSettings)) -> Core {
    let core = Core::new(crate::db::Db::open_in_memory().unwrap(), CoreOptions::default()).unwrap();
    let mut s = core.settings();
    s.profile.language = "fr".into();
    report(&mut s.report);
    core.save_settings(s).unwrap();
    core
}

fn automatic(delay: u32) -> impl Fn(&mut crate::settings::ReportSettings) {
    move |r| (r.auto_summary, r.context_delay_s) = (true, delay)
}

fn live_meeting(core: &Core, confidential: bool) -> Meeting {
    let m = Meeting {
        id: format!("stop-{}", uuid::Uuid::new_v4()),
        title: Some("Revue Nova".into()),
        title_source: Some("user".into()),
        started_at: now_iso(),
        ended_at: None,
        status: "live".into(),
        confidential,
        agent_provider: None,
        agent_session_id: None,
        correlation: None,
        call_app: None,
        project_id: None,
    };
    core.db().insert_meeting(&m).unwrap();
    m
}

fn session_with(core: &Core, m: &Meeting) -> Session {
    let mut session = Session::new(core.inner.clone(), false);
    session.meeting = Some(m.clone());
    session
}

fn status(core: &Core, id: &str) -> String {
    core.db().get_meeting(id).unwrap().unwrap().status
}

fn has_summary_job(core: &Core, id: &str) -> bool {
    core.db().has_job(JobKind::Report, id, &["pending", "running"]).unwrap()
}

/// Bodies of the notifications and number of stop windows asked for.
fn emitted(events: &mut tokio::sync::broadcast::Receiver<CoreEvent>) -> (Vec<String>, usize) {
    let (mut bodies, mut prompts) = (vec![], 0);
    while let Ok(e) = events.try_recv() {
        match e {
            CoreEvent::Notify { body, .. } => bodies.push(body),
            CoreEvent::StopPrompt => prompts += 1,
            _ => {}
        }
    }
    (bodies, prompts)
}

/// By default nothing writes a summary: the meeting is done, not "in preparation", and the
/// notification promises nothing. Asking for it queues it.
#[tokio::test]
async fn manual_writing_queues_nothing_until_asked() {
    let core = core(|_| {});
    let m = live_meeting(&core, false);
    let mut events = core.subscribe();
    session_with(&core, &m).stop_by_user().await.unwrap();
    assert!(core.db().pending_jobs().unwrap().is_empty());
    assert_eq!(status(&core, &m.id), "done");
    let (bodies, prompts) = emitted(&mut events);
    assert_eq!(bodies, ["Cliquez pour rédiger le compte rendu ou ajouter du contexte."]);
    assert_eq!(prompts, 1);
    assert!(core.meeting_context(&m.id).unwrap().report_at.is_none(), "no countdown");

    core.report_now(&m.id).unwrap();
    assert_eq!(core.db().pending_job_start(JobKind::Report, &m.id).unwrap(), Some(None));
}

/// Automatic writing is unchanged: queued after the delay.
#[tokio::test]
async fn automatic_writing_waits_for_the_delay() {
    let core = core(automatic(300));
    let m = live_meeting(&core, false);
    session_with(&core, &m).stop_by_user().await.unwrap();
    assert!(core.db().pending_job_start(JobKind::Report, &m.id).unwrap().flatten().is_some_and(|t| t > crate::db::utc_in(200)));
}

/// Only a stop by the user asks for the window: not a shutdown or quit (which end the meeting with
/// `end_meeting`), not a recovery, not a confidential meeting, not with the setting off.
#[tokio::test]
async fn stop_window_only_after_a_stop_by_the_user() {
    let on = core(|_| {});
    let m = live_meeting(&on, false);
    let mut events = on.subscribe();
    session_with(&on, &m).end_meeting().await.unwrap();
    assert_eq!(emitted(&mut events).1, 0, "shutdown");
    assert_eq!(on.take_stop_prompt().unwrap(), None);

    let m = live_meeting(&on, false);
    Session::new(on.inner.clone(), true).close_stale_if_idle().await;
    assert_eq!(status(&on, &m.id), "done");
    assert_eq!(emitted(&mut events).1, 0, "recovery");

    let m = live_meeting(&on, true);
    session_with(&on, &m).stop_by_user().await.unwrap();
    assert_eq!(emitted(&mut events).1, 0, "confidential");

    let off = core(|r| r.ask_context_on_stop = false);
    let m = live_meeting(&off, false);
    session_with(&off, &m).stop_by_user().await.unwrap();
    assert_eq!(off.take_stop_prompt().unwrap(), None, "setting off");

    // A stop with nothing to stop leaves no mark on the next end.
    let mut session = Session::new(on.inner.clone(), false);
    session.stop_by_user().await.unwrap();
    session.meeting = Some(live_meeting(&on, false));
    session.end_meeting().await.unwrap();
    assert_eq!(on.take_stop_prompt().unwrap(), None);
}

/// The request waits for the interface (the main window may not exist yet), is taken once, and is
/// dropped when another meeting starts.
#[tokio::test]
async fn stop_window_request_waits_to_be_taken_once() {
    let core = core(|_| {});
    let m = live_meeting(&core, false);
    session_with(&core, &m).stop_by_user().await.unwrap();
    assert_eq!(core.take_stop_prompt().unwrap(), Some(m.id.clone()));
    assert_eq!(core.take_stop_prompt().unwrap(), None);

    let m = live_meeting(&core, false);
    let mut session = session_with(&core, &m);
    session.stop_by_user().await.unwrap();
    session.create_meeting(None, "user", None, None).await.unwrap();
    assert_eq!(core.take_stop_prompt().unwrap(), None);
}

/// Immediate automatic writing waits for the window the stop opens, until "Write now" (or ten
/// minutes). Without the window it stays immediate.
#[tokio::test]
async fn immediate_writing_waits_for_the_stop_window() {
    let held = core(automatic(0));
    let m = live_meeting(&held, false);
    session_with(&held, &m).stop_by_user().await.unwrap();
    assert!(held.db().pending_job_start(JobKind::Report, &m.id).unwrap().flatten().is_some_and(|t| t > crate::db::utc_in(500)));
    assert!(held.meeting_context(&m.id).unwrap().report_at.is_some(), "countdown on the meeting page");
    held.report_now(&m.id).unwrap();
    assert_eq!(held.db().pending_job_start(JobKind::Report, &m.id).unwrap(), Some(None));

    let m = live_meeting(&held, false);
    session_with(&held, &m).end_meeting().await.unwrap();
    assert_eq!(held.db().pending_job_start(JobKind::Report, &m.id).unwrap(), Some(None), "not a stop by the user");
    assert!(has_summary_job(&held, &m.id));
}
