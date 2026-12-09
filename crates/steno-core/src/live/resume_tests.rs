//! Resuming a meeting stopped by mistake: who may be resumed, that the same meeting goes on, and
//! that what its end had queued or started leaves it alone.

use super::*;
use crate::agents::fake::FakeAgent;
use crate::core::{Core, CoreOptions};
use crate::model::JobKind;

fn core() -> Core {
    let core = Core::new(crate::db::Db::open_in_memory().unwrap(), CoreOptions::default()).unwrap();
    let mut s = core.settings();
    s.profile.language = "fr".into();
    core.save_settings(s).unwrap();
    core
}

fn automatic(core: &Core) {
    let mut s = core.settings();
    (s.report.auto_summary, s.report.context_delay_s) = (true, 300);
    core.save_settings(s).unwrap();
}

/// A listened meeting with one sentence ending at `t1` seconds, stopped by the user.
async fn stopped(session: &mut Session, title: &str, t1: f64) -> Meeting {
    let m = session.create_meeting(Some(title.into()), "user", None, None).await.unwrap();
    say(session, "them", Some("S1"), 0.0, t1, "On gèle le périmètre Nova.");
    session.stop_by_user().await.unwrap();
    m
}

fn say(session: &mut Session, channel: &str, speaker: Option<&str>, t0: f64, t1: f64, text: &str) {
    let segment = NewSegment {
        meeting_id: session.meeting.as_ref().unwrap().id.clone(),
        ts: now_iso(),
        t0: Some(t0 + session.t_offset),
        t1: Some(t1 + session.t_offset),
        channel: channel.into(),
        speaker: String::new(),
        text: text.into(),
        private: false,
        is_echo: false,
    };
    let m = session.meeting.clone().unwrap();
    session.t_max = session.t_max.max(t1 + session.t_offset);
    session.save_segment(&m, segment, speaker).unwrap();
}

fn get(core: &Core, id: &str) -> Meeting {
    core.db().get_meeting(id).unwrap().unwrap()
}

fn resumable(core: &Core, id: &str) -> bool {
    core.meeting_context(id).unwrap().resumable_until.is_some()
}

fn queued(core: &Core, kind: JobKind, id: &str) -> bool {
    core.db().has_job(kind, id, &["pending", "running"]).unwrap()
}

fn ended_minutes_ago(core: &Core, id: &str, minutes: i64) {
    let at = jiff::ZonedDateTime::now().checked_sub(jiff::SignedDuration::from_mins(minutes)).unwrap();
    let at = steno_protocol::iso8601(&at);
    core.db().with(|c| c.execute("UPDATE meetings SET ended_at=?2 WHERE id=?1", rusqlite::params![id, at])).unwrap();
}

#[tokio::test]
async fn only_the_last_stopped_meeting_within_15_minutes() {
    let core = core();
    let mut session = Session::new(core.inner.clone(), false);
    let first = stopped(&mut session, "Revue Nova", 4.0).await;
    assert!(resumable(&core, &first.id));
    ended_minutes_ago(&core, &first.id, 14);
    assert!(resumable(&core, &first.id));
    ended_minutes_ago(&core, &first.id, 16);
    assert!(!resumable(&core, &first.id));
    assert!(session.resume_meeting(&first.id).await.is_err());
    assert_eq!(get(&core, &first.id).status, "done", "left as it was");

    ended_minutes_ago(&core, &first.id, 1);
    let second = session.create_meeting(Some("Point Atlas".into()), "user", None, None).await.unwrap();
    assert!(!resumable(&core, &first.id), "another meeting has started");
    assert!(session.resume_meeting(&first.id).await.is_err(), "not while listening");
    session.stop_by_user().await.unwrap();
    assert!(!resumable(&core, &first.id));
    assert!(session.resume_meeting(&first.id).await.is_err());
    assert!(resumable(&core, &second.id));
}

/// The same meeting goes on: no new entry, its sentences kept, the new ones after them on its
/// timeline, speakers recognised live never taking an earlier label. Once stopped again it can be
/// resumed again.
#[tokio::test]
async fn resuming_continues_the_same_meeting() {
    let core = core();
    let mut session = Session::new(core.inner.clone(), false);
    let m = stopped(&mut session, "Revue Nova", 4.0).await;
    let count = core.db().list_meetings(&Default::default()).unwrap().len();

    let resumed = session.resume_meeting(&m.id).await.unwrap();
    assert_eq!((resumed.id.as_str(), resumed.status.as_str(), resumed.ended_at.as_deref()), (m.id.as_str(), "live", None));
    assert_eq!(resumed.started_at, m.started_at);
    assert_eq!(core.db().list_meetings(&Default::default()).unwrap().len(), count);
    assert_eq!(core.live_state().meeting.map(|x| x.id), Some(m.id.clone()));
    assert!(core.take_stop_prompt().unwrap().is_none(), "the window of the stop is dropped");
    assert!(!resumable(&core, &m.id), "it is live");

    assert!((session.t_max - 4.0).abs() < 1e-6, "the timeline goes on");
    say(&mut session, "them", Some("S1"), 5.0, 7.0, "Et on reprend le budget.");
    let segments = core.db().segments(&m.id, true, true).unwrap();
    assert_eq!(segments.iter().map(|s| s.speaker.as_str()).collect::<Vec<_>>(), ["Eux-1", "Eux-2"]);

    session.stop_by_user().await.unwrap();
    assert_eq!(get(&core, &m.id).status, "done");
    assert!(resumable(&core, &m.id));
}

/// What the end had queued is withdrawn, and queued again over the whole meeting at the next stop.
/// A summary already written stays as an earlier version.
#[tokio::test]
async fn resuming_withdraws_the_queued_processing() {
    let core = core();
    automatic(&core);
    let mut session = Session::new(core.inner.clone(), false);
    let m = stopped(&mut session, "Revue Nova", 4.0).await;
    assert!(queued(&core, JobKind::Report, &m.id));
    core.db().save_report(&m.id, "# Avant", None, None, false).unwrap();
    core.db().enqueue_job(JobKind::Diarize, Some(&m.id), &serde_json::json!({})).unwrap();
    core.db().enqueue_job(JobKind::Correlate, Some(&m.id), &serde_json::json!({})).unwrap();

    session.resume_meeting(&m.id).await.unwrap();
    for kind in [JobKind::Report, JobKind::Diarize, JobKind::Correlate] {
        assert!(!queued(&core, kind, &m.id), "{kind}");
    }
    // Turning confidentiality off while listening again queues nothing either.
    core.set_confidential(&m.id, true).unwrap();
    core.set_confidential(&m.id, false).unwrap();
    assert!(!queued(&core, JobKind::Report, &m.id));
    assert_eq!(core.db().get_report(&m.id).unwrap().unwrap().markdown, "# Avant");
    assert!(core.regenerate_report(&m.id).is_err(), "no summary of a meeting being listened to");

    session.stop_by_user().await.unwrap();
    assert!(queued(&core, JobKind::Report, &m.id));
}

/// A summary being written when the meeting is resumed is not saved, and does not touch the
/// meeting, whether the answer arrives while it is listened to again or after the next stop.
#[tokio::test]
async fn summary_in_flight_is_dropped() {
    for stop_again in [false, true] {
        let core = core();
        let mut agent = FakeAgent::install_deaf(&core);
        let mut session = Session::new(core.inner.clone(), false);
        let m = stopped(&mut session, "Revue Nova", 4.0).await;
        core.report_now(&m.id).unwrap();
        let jobs = tokio::spawn({
            let core = core.clone();
            async move { core.run_pending_jobs().await.unwrap() }
        });
        let run = agent.run().await;
        session.resume_meeting(&m.id).await.unwrap();
        if stop_again {
            session.stop_by_user().await.unwrap();
        }
        run.answer("# Trop tôt");
        tokio::time::timeout(Duration::from_secs(10), jobs).await.unwrap().unwrap();
        assert!(core.db().get_report(&m.id).unwrap().is_none(), "stop again: {stop_again}");
        assert_eq!(get(&core, &m.id).status, if stop_again { "done" } else { "live" });
    }
}

/// A diarization running when the meeting is resumed queues no summary.
#[tokio::test]
async fn diarization_in_flight_queues_nothing() {
    let core = core();
    automatic(&core);
    let mut session = Session::new(core.inner.clone(), false);
    let m = stopped(&mut session, "Revue Nova", 4.0).await;
    core.db().with(|c| c.execute("DELETE FROM jobs", [])).unwrap();
    core.db().enqueue_job(JobKind::Diarize, Some(&m.id), &serde_json::json!({})).unwrap();
    let job = core.db().claim_job(&[JobKind::Diarize]).unwrap().unwrap();
    session.resume_meeting(&m.id).await.unwrap();
    crate::jobs::execute(&core.inner, job).await;
    assert!(!queued(&core, JobKind::Report, &m.id));
    assert_eq!(get(&core, &m.id).status, "live");
}

/// Once the capture runs, a database failure while clearing the resumable meeting or withdrawing
/// the queued processing is not reported as a failed start: the meeting is live, the live state
/// says so, and what was running for it is still stopped.
#[tokio::test]
async fn database_failure_after_the_capture_started() {
    let core = core();
    automatic(&core);
    let mut session = Session::new(core.inner.clone(), false);
    let m = stopped(&mut session, "Revue Nova", 4.0).await;
    assert!(queued(&core, JobKind::Report, &m.id));
    let running = core.inner.post_meeting_work(&m.id);
    core.db()
        .with(|c| {
            c.execute_batch(
                "CREATE TRIGGER full_runtime BEFORE DELETE ON runtime BEGIN SELECT RAISE(ABORT, 'disque plein'); END;
                 CREATE TRIGGER full_jobs BEFORE DELETE ON jobs BEGIN SELECT RAISE(ABORT, 'disque plein'); END;",
            )
        })
        .unwrap();

    let resumed = session.resume_meeting(&m.id).await.unwrap();
    assert_eq!(resumed.status, "live");
    assert!(session.capturing);
    let live = core.live_state();
    assert_eq!((live.state.as_str(), live.meeting.map(|x| x.id)), ("listening", Some(m.id.clone())));
    assert!(running.is_cancelled(), "what ran for the meeting is stopped");
    assert!(!resumable(&core, &m.id), "it is live");
    session.stop_by_user().await.unwrap();

    // A new meeting too.
    let other = session.create_meeting(Some("Point Atlas".into()), "user", None, None).await.unwrap();
    assert!(session.capturing);
    assert_eq!(core.live_state().meeting.map(|x| x.id), Some(other.id));
}

/// A confidential meeting stays so, and "confidential" ticked before listening again applies.
#[tokio::test]
async fn confidentiality_is_kept_or_added() {
    let core = core();
    let mut session = Session::new(core.inner.clone(), false);
    let m = stopped(&mut session, "Revue Nova", 4.0).await;
    session.next_confidential = true;
    assert!(session.resume_meeting(&m.id).await.unwrap().confidential);
    assert!(!session.next_confidential);
    session.stop_by_user().await.unwrap();
    assert!(session.resume_meeting(&m.id).await.unwrap().confidential);
}

/// With the recording gone (retention), the meeting resumes, and the sentences from before are not
/// transcribed again from the silence that replaces them. With the recording there, it is appended
/// to and all of it is transcribed again.
#[tokio::test]
async fn resuming_with_or_without_the_recording() {
    for deleted in [true, false] {
        let core = core();
        let mut session = Session::new(core.inner.clone(), false);
        let m = stopped(&mut session, "Revue Nova", 4.0).await;
        let dir = crate::paths::cache_dir().join(&m.id);
        if deleted {
            let _ = std::fs::remove_dir_all(&dir);
        } else {
            crate::paths::create_private_dir(&dir).unwrap();
            recording::prepare_resume(&dir, 4.0, "en").unwrap();
        }
        session.resume_meeting(&m.id).await.unwrap();
        assert!((recording::recorded_from(&dir) - if deleted { 4.0 } else { 0.0 }).abs() < 1e-6, "deleted: {deleted}");
    }
}

/// The token of what follows a meeting's end is forgotten once the meeting can no longer be
/// resumed, without cancelling the work holding it; within the window it is kept, and resuming
/// still cancels it.
#[tokio::test]
async fn post_meeting_tokens_are_dropped_after_the_window() {
    let core = core();
    let mut session = Session::new(core.inner.clone(), false);
    let old = stopped(&mut session, "Revue Nova", 4.0).await;
    let gone = stopped(&mut session, "Point Atlas", 4.0).await;
    let recent = stopped(&mut session, "Revue Orion", 4.0).await;
    let old_work = core.inner.post_meeting_work(&old.id);
    core.inner.post_meeting_work(&gone.id);
    let recent_work = core.inner.post_meeting_work(&recent.id);
    let mut all = vec![old.id.clone(), gone.id.clone(), recent.id.clone()];
    all.sort();
    assert_eq!(core.inner.post_meeting_tokens(), all, "all within the window");

    ended_minutes_ago(&core, &old.id, 16);
    core.db().with(|c| c.execute("DELETE FROM meetings WHERE id=?1", [&gone.id])).unwrap();
    ended_minutes_ago(&core, &recent.id, 14);
    core.inner.post_meeting_work(&recent.id);
    assert_eq!(core.inner.post_meeting_tokens(), std::slice::from_ref(&recent.id));
    assert!(!old_work.is_cancelled(), "a job still holding it is not stopped");

    session.resume_meeting(&recent.id).await.unwrap();
    assert!(recent_work.is_cancelled(), "resumed within the window");
    assert!(core.inner.post_meeting_tokens().is_empty());
}
