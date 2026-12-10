use super::post_meeting::{assign_speakers_on, reconcile_with_live, retranscribe_items};
use super::*;
use crate::model::JobKind;

fn test_meeting(id: &str) -> Meeting {
    Meeting {
        id: id.into(),
        title: Some("Synthetic meeting".into()),
        title_source: Some("user".into()),
        started_at: now_iso(),
        ended_at: None,
        status: "live".into(),
        confidential: false,
        agent_provider: None,
        agent_session_id: None,
        correlation: None,
        call_app: None,
        project_id: None,
    }
}

#[tokio::test]
async fn late_remote_speech_emits_updated_persisted_echo() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let m = test_meeting("echo-test");
    core.db().insert_meeting(&m).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    session.meeting = Some(m);
    session.accepting_segments = true;
    let mut events = core.subscribe();
    for channel in ["me", "them"] {
        session
            .on_event(SidecarEvent::Segment {
                ts: now_iso(),
                t0: Some(20.0),
                t1: Some(22.0),
                channel: channel.into(),
                text: "We should review the synthetic ticket".into(),
                private: false,
                speaker: None,
            })
            .await;
    }
    let updates: Vec<_> =
        std::iter::from_fn(|| events.try_recv().ok()).filter_map(|e| if let CoreEvent::Segment(s) = e { Some(s) } else { None }).collect();
    assert_eq!(updates.len(), 3);
    assert!(!updates[0].is_echo);
    assert_eq!(updates[1].id, updates[0].id);
    assert!(updates[1].is_echo);
    assert_eq!(core.db().get_segment(updates[0].id).unwrap().unwrap(), updates[1]);
    assert_eq!(updates[2].channel, "them");
}

#[cfg(unix)]
#[tokio::test]
async fn stop_drains_into_a_before_finalization_and_queued_start_b() {
    let dir = tempfile::tempdir().unwrap();
    let gate = dir.path().join("drain-gate");
    assert!(crate::paths::command("mkfifo").arg(&gate).status().unwrap().success());
    let script = r#"
n=0
while IFS= read -r line; do
    case "$line" in
        *'"cmd":"start"'*)
            n=$((n + 1))
            if [ "$n" -gt 1 ]; then
                printf '%s\n' '{"type":"segment","ts":"2026-01-01T00:00:00Z","t0":1,"t1":2,"channel":"me","text":"stale A before B acknowledgement","private":false}'
            fi
            printf '%s\n' '{"type":"state","state":"listening"}'
            if [ "$n" -gt 1 ]; then
                printf '%s\n' '{"type":"segment","ts":"2026-01-01T00:00:00Z","t0":0,"t1":1,"channel":"them","text":"B first sentence","private":false}'
            fi
            ;;
        *'"cmd":"stop"'*)
            if [ "$n" -eq 1 ]; then
                printf '%s\n' '{"type":"segment","ts":"2026-01-01T00:00:00Z","t0":0,"t1":1,"channel":"me","text":"A final sentence","private":false}'
                read -r ack < "$1"
            fi
            printf '%s\n' '{"type":"state","state":"stopped"}'
            printf '%s\n' '{"type":"segment","ts":"2026-01-01T00:00:00Z","t0":1,"t1":2,"channel":"me","text":"stale A after stop","private":false}'
            ;;
        *'"cmd":"shutdown"'*) exit 0 ;;
    esac
done
"#;
    let spec =
        SidecarSpec { program: "sh".into(), args: vec!["-c".into(), script.into(), "fake-sidecar".into(), gate.display().to_string()] };
    let core = crate::core::Core::new(
        crate::db::Db::open_in_memory().unwrap(),
        crate::core::CoreOptions { sidecar: Some(spec), ..Default::default() },
    )
    .unwrap();
    core.write_summaries_automatically();
    let mut events = core.subscribe();
    let handle = spawn(core.inner.clone(), false);
    let (reply, started) = oneshot::channel();
    handle.send(LiveCmd::Start { title: Some(format!("Drain A {}", uuid::Uuid::new_v4())), in_person: false, project_id: None, reply });
    let a = started.await.unwrap().unwrap();
    let (reply, stopped) = oneshot::channel();
    handle.send(LiveCmd::Stop { reply });
    let (reply, mut started_b) = oneshot::channel();
    handle.send(LiveCmd::Start { title: Some(format!("Drain B {}", uuid::Uuid::new_v4())), in_person: false, project_id: None, reply });
    let final_a = next_segment(&mut events).await;
    assert_eq!(final_a.meeting_id, a.id);
    assert_eq!(final_a.text, "A final sentence");
    assert!(core.db().get_meeting(&a.id).unwrap().unwrap().ended_at.is_none());
    assert!(core.db().pending_jobs().unwrap().is_empty(), "post-processing must wait for the drain boundary");
    assert!(matches!(started_b.try_recv(), Err(oneshot::error::TryRecvError::Empty)));
    tokio::task::spawn_blocking(move || std::fs::write(gate, b"drained\n").unwrap()).await.unwrap();
    stopped.await.unwrap().unwrap();
    let b = started_b.await.unwrap().unwrap();
    let first_b = next_segment(&mut events).await;
    assert_eq!(first_b.meeting_id, b.id);
    assert_eq!(first_b.text, "B first sentence");
    assert_eq!(core.db().segments(&a.id, true, true).unwrap().len(), 1);
    assert_eq!(core.db().segments(&b.id, true, true).unwrap(), vec![first_b]);
    assert!(core.db().pending_jobs().unwrap().iter().any(|job| job.meeting_id.as_deref() == Some(&a.id)));
    handle.send(LiveCmd::Shutdown);
    core.inner.tasks.close();
    tokio::time::timeout(Duration::from_secs(3), core.inner.tasks.wait()).await.unwrap();
    for m in [a, b] {
        std::fs::remove_dir_all(crate::paths::cache_dir().join(m.id)).unwrap();
    }
}

/// A pause and Sténo's mic mute survive a sidecar restart: the new process gets `start`, then
/// `mute` and `pause` again, and the live state stays paused even when the new process reports
/// `listening`. The mute is lifted when the meeting ends (#231).
#[cfg(unix)]
#[tokio::test]
async fn pause_and_mute_survive_a_sidecar_restart() {
    let dir = tempfile::tempdir().unwrap();
    // Each process logs the commands it reads, prefixed by its run number. The first one
    // crashes on `pause`; the second reports `listening` then a marker error after it.
    let script = r#"
n=$(($(cat "$1/runs" 2>/dev/null || echo 0) + 1))
echo "$n" > "$1/runs"
while IFS= read -r line; do
    printf '%s %s\n' "$n" "$line" >> "$1/commands.log"
    case "$line" in
        *'"cmd":"start"'*) printf '%s\n' '{"type":"state","state":"listening"}' ;;
        *'"cmd":"pause"'*)
            [ "$n" -eq 1 ] && exit 1
            printf '%s\n' '{"type":"state","state":"listening"}'
            printf '%s\n' '{"type":"error","code":"test_marker","message":"after pause","recoverable":true}'
            ;;
        *'"cmd":"stop"'*) printf '%s\n' '{"type":"state","state":"stopped"}' ;;
        *'"cmd":"shutdown"'*) exit 0 ;;
    esac
done
"#;
    let spec = SidecarSpec {
        program: "sh".into(),
        args: vec!["-c".into(), script.into(), "fake-sidecar".into(), dir.path().display().to_string()],
    };
    let core = crate::core::Core::new(
        crate::db::Db::open_in_memory().unwrap(),
        crate::core::CoreOptions { sidecar: Some(spec), ..Default::default() },
    )
    .unwrap();
    core.write_summaries_automatically();
    // A short restart backoff instead of the real 2 s.
    let mut session = Session::new(core.inner.clone(), false);
    session.backoff = Duration::from_millis(50);
    let (tx, rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move { session.run(rx).await });
    let handle = LiveHandle { tx };
    let log = dir.path().join("commands.log");
    let commands_of = |run: &str| -> Vec<String> {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        text.lines().filter_map(|l| l.strip_prefix(run)?.strip_prefix(' ').map(str::to_string)).collect()
    };
    let wait_for = async |what: &str, ready: &dyn Fn() -> bool| {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !ready() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "timed out waiting for {what}; commands read: {:?}",
                commands_of("1").into_iter().chain(commands_of("2")).collect::<Vec<_>>()
            )
        });
    };

    let (reply, started) = oneshot::channel();
    handle.send(LiveCmd::Start { title: Some("Synthetic pause meeting".into()), in_person: false, project_id: None, reply });
    let m = started.await.unwrap().unwrap();
    handle.send(LiveCmd::Mute(true));
    handle.send(LiveCmd::Pause(true));
    wait_for("the restarted sidecar's marker", &|| core.live_state().last_error.is_some_and(|e| e.contains("test_marker"))).await;

    let first = commands_of("1");
    assert!(
        first.iter().any(|c| c.contains(r#""cmd":"mute","on":true"#)) && first.last().unwrap().contains(r#""cmd":"pause""#),
        "{first:?}"
    );
    let second = commands_of("2");
    let position = |needle: &str| second.iter().position(|c| c.contains(needle));
    let (start, mute, pause) = (position(r#""cmd":"start""#), position(r#""cmd":"mute","on":true"#), position(r#""cmd":"pause""#));
    assert!(start.is_some() && mute.is_some() && pause.is_some(), "restarted sidecar: {second:?}");
    assert!(start < pause, "pause re-sent after start: {second:?}");
    let state = core.live_state();
    assert_eq!((state.state.as_str(), state.mic_muted, state.sidecar.as_str()), ("paused", true, "running"), "{state:?}");

    let (reply, stopped) = oneshot::channel();
    handle.send(LiveCmd::Stop { reply });
    stopped.await.unwrap().unwrap();
    wait_for("the unmute after the meeting", &|| commands_of("2").iter().any(|c| c.contains(r#""cmd":"mute","on":false"#))).await;
    let state = core.live_state();
    assert_eq!((state.state.as_str(), state.mic_muted), ("idle", false), "{state:?}");

    handle.send(LiveCmd::Shutdown);
    tokio::time::timeout(Duration::from_secs(5), task).await.unwrap().unwrap();
    std::fs::remove_dir_all(crate::paths::cache_dir().join(m.id)).unwrap();
}

fn notified(events: &mut tokio::sync::broadcast::Receiver<CoreEvent>) -> Vec<Option<String>> {
    std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|e| if let CoreEvent::Notify { route, .. } = e { Some(route) } else { None })
        .collect()
}

/// The audio sidecar crashes during a meeting: the user is told once, the Live screen keeps
/// saying so after the restart, until a sentence is saved again. The meeting goes on (#881).
#[cfg(unix)]
#[tokio::test]
async fn sidecar_crash_during_a_meeting_is_reported_until_a_sentence_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    // The first two processes crash right after `start`; the third one transcribes on `mute`.
    let script = r#"
n=$(($(cat "$1/runs" 2>/dev/null || echo 0) + 1))
echo "$n" > "$1/runs"
while IFS= read -r line; do
    case "$line" in
        *'"cmd":"start"'*)
            [ "$n" -le 2 ] && exit 1
            printf '%s\n' '{"type":"state","state":"listening"}'
            printf '%s\n' '{"type":"level","me":-20,"them":-20}'
            ;;
        *'"cmd":"mute"'*)
            printf '%s\n' '{"type":"segment","ts":"2026-01-01T00:00:00Z","t0":0,"t1":1,"channel":"them","text":"back again","private":false}'
            ;;
        *'"cmd":"stop"'*) printf '%s\n' '{"type":"state","state":"stopped"}' ;;
        *'"cmd":"shutdown"'*) exit 0 ;;
    esac
done
"#;
    let spec = SidecarSpec {
        program: "sh".into(),
        args: vec!["-c".into(), script.into(), "fake-sidecar".into(), dir.path().display().to_string()],
    };
    let core = crate::core::Core::new(
        crate::db::Db::open_in_memory().unwrap(),
        crate::core::CoreOptions { sidecar: Some(spec), ..Default::default() },
    )
    .unwrap();
    core.write_summaries_automatically();
    let mut events = core.subscribe();
    let mut session = Session::new(core.inner.clone(), false);
    session.backoff = Duration::from_millis(50);
    let (tx, rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move { session.run(rx).await });
    let handle = LiveHandle { tx };
    let (reply, started) = oneshot::channel();
    handle.send(LiveCmd::Start { title: Some("Synthetic crash meeting".into()), in_person: false, project_id: None, reply });
    let m = started.await.unwrap().unwrap();
    // The level of the third process: it runs and captures.
    tokio::time::timeout(Duration::from_secs(10), async {
        while core.live_state().levels.me < -30.0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("sidecar restarted");
    let state = core.live_state();
    assert_eq!((state.sidecar.as_str(), state.meeting.is_some()), ("running", true), "{state:?}");
    assert!(state.last_error.is_some(), "still reported after the restart");

    handle.send(LiveCmd::Mute(false));
    tokio::time::timeout(Duration::from_secs(10), async {
        while core.live_state().last_error.is_some() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("cleared by the first sentence");
    assert_eq!(notified(&mut events), [Some("/live".to_string())], "two crashes, one notification");
    assert_eq!(core.db().live_meeting().unwrap().map(|l| l.id).as_ref(), Some(&m.id), "never stopped");

    handle.send(LiveCmd::Shutdown);
    tokio::time::timeout(Duration::from_secs(10), task).await.unwrap().unwrap();
    std::fs::remove_dir_all(crate::paths::cache_dir().join(m.id)).unwrap();
}

/// A sentence that cannot be saved is reported once, until one is saved (#881).
#[tokio::test]
async fn unsaved_sentence_is_reported_once_until_one_is_saved() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let m = test_meeting("unsaved");
    let mut session = Session::new(core.inner.clone(), false);
    // Not in the database yet: every insert fails, as on a full disk.
    session.meeting = Some(m.clone());
    session.accepting_segments = true;
    let mut events = core.subscribe();
    let segment = |text: &str| SidecarEvent::Segment {
        ts: now_iso(),
        t0: Some(1.0),
        t1: Some(2.0),
        channel: "them".into(),
        text: text.into(),
        private: false,
        speaker: None,
    };
    session.on_event(segment("first lost sentence")).await;
    session.on_event(segment("second lost sentence")).await;
    assert!(core.live_state().last_error.is_some());
    assert_eq!(notified(&mut events), [Some("/live".to_string())]);

    core.db().insert_meeting(&m).unwrap();
    session.on_event(segment("a saved sentence")).await;
    assert_eq!(core.live_state().last_error, None);
    assert!(notified(&mut events).is_empty());
}

/// With a 0-day retention, a confidential meeting has nothing left to process once it ends: its
/// recording goes at once. Another meeting keeps it for its summary.
#[tokio::test]
async fn ended_confidential_meeting_deletes_its_audio() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut secret = test_meeting(&format!("confidential-{}", uuid::Uuid::new_v4()));
    secret.confidential = true;
    let summarized = test_meeting(&format!("summarized-{}", uuid::Uuid::new_v4()));
    core.write_summaries_automatically();
    let mut dirs = vec![];
    for m in [&secret, &summarized] {
        core.db().insert_meeting(m).unwrap();
        let dir = crate::paths::cache_dir().join(&m.id);
        crate::paths::create_private_dir(&dir).unwrap();
        std::fs::write(dir.join("them.wav"), b"RIFF").unwrap();
        let mut session = Session::new(core.inner.clone(), false);
        session.meeting = Some(m.clone());
        session.end_meeting().await.unwrap();
        dirs.push(dir);
    }
    assert_eq!(core.db().get_meeting(&secret.id).unwrap().unwrap().status, "done");
    assert!(!dirs[0].exists(), "confidential meeting's audio kept");
    assert!(core.db().has_job(JobKind::Report, &summarized.id, &["pending"]).unwrap());
    assert!(dirs[1].exists(), "the summary still has to come");
    std::fs::remove_dir_all(&dirs[1]).unwrap();
}

#[cfg(unix)]
async fn next_segment(events: &mut tokio::sync::broadcast::Receiver<CoreEvent>) -> Segment {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let CoreEvent::Segment(s) = events.recv().await.unwrap() {
                return s;
            }
        }
    })
    .await
    .unwrap()
}

#[cfg(unix)]
#[tokio::test]
async fn missing_stop_acknowledgement_retires_the_old_process() {
    let spec = SidecarSpec {
        program: "sh".into(),
        args: vec!["-c".into(), r#"while IFS= read -r line; do case "$line" in *'"cmd":"shutdown"'*)
                printf '%s\n' '{"type":"segment","ts":"2026-01-01T00:00:00Z","t0":0,"t1":1,"channel":"me","text":"Final during retirement","private":false}'
                printf '%s\n' '{"type":"state","state":"stopped"}'
                exit 0;; esac; done"#.into()],
    };
    let core = crate::core::Core::new(
        crate::db::Db::open_in_memory().unwrap(),
        crate::core::CoreOptions { sidecar: Some(spec), ..Default::default() },
    )
    .unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    session.start_sidecar().await;
    let m = test_meeting("timeout-test");
    core.db().insert_meeting(&m).unwrap();
    session.meeting = Some(m.clone());
    session.capturing = true;
    session.accepting_segments = true;
    session.end_meeting_with_timeout(Duration::ZERO).await.unwrap();
    assert!(session.sidecar.is_none());
    assert!(session.events.is_none(), "queued output from the retired process must be discarded");
    assert!(!session.accepting_segments);
    assert!(session.meeting.is_none());
    assert!(core.db().get_meeting(&m.id).unwrap().unwrap().ended_at.is_some());
    assert_eq!(core.db().segments(&m.id, true, true).unwrap()[0].text, "Final during retirement");
}

/// Between "stop" and the sidecar's drain boundary the live state is `processing`, still on the
/// meeting, and a late `listening` from the sidecar does not bring back the listening screen.
#[cfg(unix)]
#[tokio::test]
async fn stop_reports_processing_until_the_sidecar_has_drained() {
    let script = r#"while IFS= read -r line; do case "$line" in *'"cmd":"stop"'*)
        printf '%s\n' '{"type":"state","state":"listening"}'
        printf '%s\n' '{"type":"segment","ts":"2026-01-01T00:00:00Z","t0":0,"t1":1,"channel":"me","text":"Last words","private":false}'
        printf '%s\n' '{"type":"state","state":"stopped"}';;
        *'"cmd":"shutdown"'*) exit 0;; esac; done"#;
    let spec = SidecarSpec { program: "sh".into(), args: vec!["-c".into(), script.into()] };
    let core = crate::core::Core::new(
        crate::db::Db::open_in_memory().unwrap(),
        crate::core::CoreOptions { sidecar: Some(spec), ..Default::default() },
    )
    .unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    session.start_sidecar().await;
    let m = test_meeting(&format!("processing-{}", uuid::Uuid::new_v4()));
    core.db().insert_meeting(&m).unwrap();
    session.meeting = Some(m.clone());
    session.capturing = true;
    session.accepting_segments = true;
    core.inner.set_live_state(|s| {
        s.state = "listening".into();
        s.meeting = Some(m.clone());
    });
    let mut events = core.subscribe();
    session.end_meeting().await.unwrap();
    let states: Vec<(String, Option<String>)> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|e| if let CoreEvent::Live(s) = e { Some((s.state, s.meeting.map(|m| m.id))) } else { None })
        .collect();
    let first = states.iter().position(|(s, _)| s == "processing").expect("a processing state is published");
    assert_eq!(states[first].1.as_deref(), Some(m.id.as_str()), "the meeting stays shown while it finishes");
    assert!(states[first..].iter().all(|(s, _)| s == "processing" || s == "idle"), "no listening after stop: {states:?}");
    assert_eq!(states.last().map(|(s, m)| (s.as_str(), m.is_none())), Some(("idle", true)));
    assert_eq!(core.db().segments(&m.id, true, true).unwrap()[0].text, "Last words");
    session.send(SidecarCommand::Shutdown);
    let _ = std::fs::remove_dir_all(crate::paths::cache_dir().join(&m.id));
}

#[cfg(unix)]
#[tokio::test]
async fn sidecar_exit_during_stop_finalizes_after_its_last_segment() {
    let script = r#"while IFS= read -r line; do case "$line" in *'"cmd":"stop"'*)
        printf '%s\n' '{"type":"segment","ts":"2026-01-01T00:00:00Z","t0":0,"t1":1,"channel":"me","text":"Final before exit","private":false}'
        exit 0;; esac; done"#;
    let spec = SidecarSpec { program: "sh".into(), args: vec!["-c".into(), script.into()] };
    let core = crate::core::Core::new(
        crate::db::Db::open_in_memory().unwrap(),
        crate::core::CoreOptions { sidecar: Some(spec), ..Default::default() },
    )
    .unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    session.start_sidecar().await;
    let m = test_meeting("exit-test");
    core.db().insert_meeting(&m).unwrap();
    session.meeting = Some(m.clone());
    session.capturing = true;
    session.accepting_segments = true;
    session.end_meeting().await.unwrap();
    assert_eq!(core.db().segments(&m.id, true, true).unwrap()[0].text, "Final before exit");
    assert!(core.db().get_meeting(&m.id).unwrap().unwrap().ended_at.is_some());
    assert!(session.sidecar.is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn restarted_segments_begin_at_the_preserved_wav_end() {
    use std::io::{Seek, SeekFrom, Write};
    let spec = SidecarSpec {
        program: "sh".into(),
        args: vec!["-c".into(), r#"while IFS= read -r line; do case "$line" in *'"cmd":"shutdown"'*) exit 0;; esac; done"#.into()],
    };
    let core = crate::core::Core::new(
        crate::db::Db::open_in_memory().unwrap(),
        crate::core::CoreOptions { sidecar: Some(spec), ..Default::default() },
    )
    .unwrap();
    let m = test_meeting(&format!("restart-{}", uuid::Uuid::new_v4()));
    core.db().insert_meeting(&m).unwrap();
    let dir = crate::paths::cache_dir().join(&m.id);
    crate::paths::create_private_dir(&dir).unwrap();
    recording::prepare_resume(&dir, 1.0, "en").unwrap();
    let mut file = std::fs::OpenOptions::new().write(true).open(dir.join("me.wav")).unwrap();
    file.set_len(44 + 32_000 * 2).unwrap();
    file.seek(SeekFrom::Start(44)).unwrap();
    file.write_all(&[42, 0]).unwrap();
    drop(file);
    let mut session = Session::new(core.inner.clone(), false);
    session.meeting = Some(m.clone());
    session.capturing = true;
    session.t_max = 1.0;
    session.start_sidecar().await;
    assert_eq!(session.t_offset, 2.0, "trailing recorded silence is part of the timeline");
    for channel in ["me", "them"] {
        assert_eq!(std::fs::metadata(dir.join(format!("{channel}.wav"))).unwrap().len(), 44 + 32_000 * 2);
    }
    assert_eq!(&std::fs::read(dir.join("me.wav")).unwrap()[44..46], &[42, 0]);
    session.on_event(SidecarEvent::State { state: "listening".into() }).await;
    session
        .on_event(SidecarEvent::Segment {
            ts: now_iso(),
            t0: Some(0.0),
            t1: Some(1.0 / 16_000.0),
            channel: "me".into(),
            text: "Phase two".into(),
            private: false,
            speaker: None,
        })
        .await;
    let segments = core.db().segments(&m.id, true, true).unwrap();
    assert_eq!(segments[0].t0, Some(2.0));
    assert_eq!(segments[0].t1, Some(2.0 + 1.0 / 16_000.0));
    session.sidecar.take().unwrap().shutdown().await;
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn failed_recording_preparation_releases_the_meeting() {
    let spec = SidecarSpec {
        program: "sh".into(),
        args: vec!["-c".into(), r#"while IFS= read -r line; do case "$line" in *'"cmd":"shutdown"'*) exit 0;; esac; done"#.into()],
    };
    let core = crate::core::Core::new(
        crate::db::Db::open_in_memory().unwrap(),
        crate::core::CoreOptions { sidecar: Some(spec), ..Default::default() },
    )
    .unwrap();
    let mut m = test_meeting(&format!("unwritable-{}", uuid::Uuid::new_v4()));
    m.status = "planned".into();
    core.db().insert_meeting(&m).unwrap();
    let path = crate::paths::cache_dir().join(&m.id);
    crate::paths::create_private_dir(&crate::paths::cache_dir()).unwrap();
    std::fs::write(&path, b"not a directory").unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    session.start_sidecar().await;
    assert!(session.create_meeting(None, "user", None, None).await.is_err());
    assert!(!session.capturing);
    assert!(!session.accepting_segments);
    assert!(session.meeting.is_none());
    assert_eq!(core.db().get_meeting(&m.id).unwrap().unwrap().status, "error");
    // "Confidential" ticked before listening still holds for the next try, planned or not.
    session.next_confidential = true;
    let mut again = test_meeting(&format!("unwritable-{}", uuid::Uuid::new_v4()));
    again.status = "planned".into();
    core.db().insert_meeting(&again).unwrap();
    let again_path = crate::paths::cache_dir().join(&again.id);
    std::fs::write(&again_path, b"not a directory").unwrap();
    assert!(session.create_meeting(None, "user", None, None).await.is_err());
    assert!(core.db().get_meeting(&again.id).unwrap().unwrap().confidential);
    assert!(session.next_confidential, "not used up by a meeting that did not start");
    let retry = session.create_meeting(Some("Synthetic retry".into()), "user", None, None).await.unwrap();
    assert!(retry.confidential && core.db().get_meeting(&retry.id).unwrap().unwrap().confidential);
    assert!(!session.next_confidential, "used up");
    session.end_meeting_with_timeout(Duration::from_millis(10)).await.unwrap();
    std::fs::remove_file(again_path).unwrap();
    if let Some(sidecar) = session.sidecar.take() {
        sidecar.shutdown().await;
    }
    core.inner.tasks.close();
    tokio::time::timeout(Duration::from_secs(3), core.inner.tasks.wait()).await.unwrap();
    std::fs::remove_file(path).unwrap();
}

/// A planned meeting started in another project: the runs that read it in the former one stop.
#[tokio::test]
async fn planned_meeting_started_elsewhere_stops_the_runs_that_read_it() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let (from, to) = (core.create_project("Nova").unwrap().project.id, core.create_project("Orion").unwrap().project.id);
    let mut m = test_meeting("planned");
    (m.status, m.project_id) = ("planned".into(), Some(from));
    core.db().insert_meeting(&m).unwrap();
    core.add_note("planned", "Synthetic note").unwrap();
    let cancel = tokio_util::sync::CancellationToken::new();
    let scope = crate::core::RunScope { project: Some(from), sources: vec!["planned".into()], ..Default::default() };
    let run = core.inner.register_run(scope, cancel.clone());
    let mut session = Session::new(core.inner.clone(), false);
    session.next_confidential = true;
    let started = session.create_meeting(None, "user", None, Some(to)).await.unwrap();
    assert_eq!((started.id.as_str(), started.project_id, started.confidential), ("planned", Some(to), true));
    assert!(cancel.is_cancelled() && run.withdrawn());
    assert!(!session.next_confidential);
}

/// A title typed at start names another meeting than the one planned at this hour: a new meeting
/// is created and the planned one stays planned, with its documents and project (#234). The same
/// title, or none, still starts the planned meeting.
#[tokio::test]
async fn typed_title_does_not_take_over_the_planned_meeting() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut m = test_meeting("planned");
    (m.title, m.title_source, m.status) = (Some("Revue client Nova".into()), Some("calendar".into()), "planned".into());
    core.db().insert_meeting(&m).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    let started = session.create_meeting(Some("Point rapide avec Alex".into()), "user", None, None).await.unwrap();
    assert_ne!(started.id, "planned");
    assert_eq!(started.title.as_deref(), Some("Point rapide avec Alex"));
    assert_eq!(core.db().get_meeting("planned").unwrap().unwrap().status, "planned");
    session.end_meeting().await.unwrap();

    let mut session = Session::new(core.inner.clone(), false);
    let started = session.create_meeting(Some("revue CLIENT nova 12/11".into()), "user", None, None).await.unwrap();
    assert_eq!(started.id, "planned", "the planned meeting's own title");
}

/// A core whose excluded meetings (Settings → Privacy) hold "RH".
fn core_excluding_rh() -> crate::core::Core {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut s = core.settings();
    s.privacy.excluded_titles = vec!["rh".into()];
    core.save_settings(s).unwrap();
    core
}

/// A planned meeting with an excluded title is confidential once started, and already when planned.
#[tokio::test]
async fn planned_meeting_with_an_excluded_title_is_confidential_when_started() {
    let core = core_excluding_rh();
    let mut m = test_meeting("planned-rh");
    (m.title, m.title_source, m.status) = (Some("Point RH — Synthetic".into()), Some("calendar".into()), "planned".into());
    core.db().insert_meeting(&m).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    let started = session.create_meeting(None, "user", None, None).await.unwrap();
    assert_eq!(started.id, "planned-rh");
    assert!(started.confidential && core.db().get_meeting("planned-rh").unwrap().unwrap().confidential);
    assert!(core.live_state().meeting.is_some_and(|m| m.confidential), "the live screen shows it");

    let planned = core.plan_meeting("Entretien RH Nova", "2030-01-07T10:00:00Z", None).unwrap();
    assert!(planned.confidential);
    assert!(!core.plan_meeting("Revue Orion", "2030-01-07T11:00:00Z", None).unwrap().confidential);
}

/// The call window's title arrives after the start: an excluded one makes the meeting confidential,
/// and its pending work is cancelled.
#[tokio::test]
async fn call_title_arriving_after_the_start_makes_an_excluded_meeting_confidential() {
    let core = core_excluding_rh();
    let app = core.settings().audio.call_apps.iter().find(|a| a.enabled && !a.browser).unwrap().id.clone();
    let mut session = Session::new(core.inner.clone(), false);
    session.on_event(SidecarEvent::Call { active: true, app: app.clone(), title: None }).await;
    let started = session.create_meeting(None, "inferred", Some(app.clone()), None).await.unwrap();
    assert!(!started.confidential);
    core.db().enqueue_job(JobKind::Correlate, Some(&started.id), &serde_json::json!({})).unwrap();

    let mut events = core.subscribe();
    session.on_event(SidecarEvent::Call { active: true, app, title: Some("Point RH | Synthetic call".into()) }).await;
    let m = core.db().get_meeting(&started.id).unwrap().unwrap();
    assert_eq!(m.title.as_deref(), Some("Point RH | Synthetic call"));
    assert!(m.confidential);
    assert!(core.db().has_job(JobKind::Correlate, &started.id, &["cancelled"]).unwrap());
    assert!(core.live_state().meeting.is_some_and(|m| m.confidential));
    assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, CoreEvent::MeetingsChanged)));
}

/// Renaming a meeting, live or ended, to an excluded title makes it confidential; renaming it back
/// does not undo it.
#[tokio::test]
async fn renaming_a_meeting_to_an_excluded_title_makes_it_confidential() {
    let core = core_excluding_rh();
    let mut ended = test_meeting("ended");
    (ended.status, ended.ended_at) = ("done".into(), Some(now_iso()));
    for m in [test_meeting("live"), ended] {
        core.db().insert_meeting(&m).unwrap();
        core.db().enqueue_job(JobKind::Report, Some(&m.id), &serde_json::json!({})).unwrap();
        core.rename_meeting(&m.id, "Synthetic review").unwrap();
        assert!(!core.db().get_meeting(&m.id).unwrap().unwrap().confidential, "{}", m.id);
        core.rename_meeting(&m.id, "Bilan Rh Nova").unwrap();
        assert!(core.db().get_meeting(&m.id).unwrap().unwrap().confidential, "{}", m.id);
        assert!(core.db().has_job(JobKind::Report, &m.id, &["cancelled"]).unwrap(), "{}", m.id);
        core.rename_meeting(&m.id, "Synthetic review").unwrap();
        assert!(core.db().get_meeting(&m.id).unwrap().unwrap().confidential, "never switched back: {}", m.id);
    }
}

fn assign_speakers(segments: &[Segment], turns: &[Turn]) -> Vec<(i64, String)> {
    assign_speakers_on(segments, turns, "them")
}

fn seg(id: i64, speaker: &str) -> Segment {
    Segment {
        id,
        meeting_id: "m".into(),
        seq: id,
        ts: String::new(),
        t0: Some(id as f64),
        t1: Some(id as f64 + 1.0),
        channel: "them".into(),
        speaker: speaker.into(),
        text: "x".into(),
        private: false,
        is_echo: false,
        request_id: None,
    }
}

#[test]
fn phrases_a_retranscrire() {
    let mut me = seg(1, "Moi");
    me.channel = "me".into();
    let them = seg(2, "Eux-1");
    let mut echo = seg(3, "Moi");
    echo.channel = "me".into();
    echo.is_echo = true;
    let mut sans_t = seg(4, "Eux");
    sans_t.t0 = None;
    let segs = vec![me, them, echo, sans_t];
    let items = retranscribe_items(&segs, true, true);
    assert_eq!(items.iter().map(|i| (i.id, i.file.as_str())).collect::<Vec<_>>(), [(1, "me.wav"), (2, "them.wav")]);
    // Présentiel : pas de them.wav, seules les phrases du micro.
    assert_eq!(retranscribe_items(&segs, true, false).len(), 1);
}

#[test]
fn presentiel_intervenants_sur_le_micro() {
    let mut a = seg(1, "Salle");
    a.channel = "me".into();
    let mut b = seg(2, "Salle");
    b.channel = "me".into();
    b.t0 = Some(10.0);
    b.t1 = Some(11.0);
    let mut aparte = seg(3, "Salle");
    aparte.channel = "me".into();
    aparte.private = true;
    let turns = vec![Turn { t0: 0.5, t1: 3.0, speaker: "S1".into() }, Turn { t0: 9.0, t1: 12.0, speaker: "S2".into() }];
    let segs = vec![a, b, aparte];
    let r = assign_speakers_on(&segs, &turns, "me");
    assert_eq!(r, vec![(1, "Eux-1".to_string()), (2, "Eux-2".to_string())]);
    // Le canal « them » (vide ici) n'est pas concerné.
    assert!(assign_speakers(&segs, &turns).is_empty());
}

#[test]
fn diarisation_finale_garde_les_etiquettes_du_direct() {
    // Direct : 1,2 → Eux-1 ; 3,4 → Eux-2 ; 5 non reconnu.
    let segs = vec![seg(1, "Eux-1"), seg(2, "Eux-1"), seg(3, "Eux-2"), seg(4, "Eux-2"), seg(5, "Eux")];
    // Hors ligne : numérotation différente et un intervenant de plus.
    let off: Vec<(i64, String)> =
        vec![(1, "Eux-2".into()), (2, "Eux-2".into()), (3, "Eux-1".into()), (4, "Eux-1".into()), (5, "Eux-3".into())];
    let r = reconcile_with_live(&segs, &off);
    assert_eq!(
        r,
        vec![
            (1, "Eux-1".to_string()),
            (2, "Eux-1".to_string()),
            (3, "Eux-2".to_string()),
            (4, "Eux-2".to_string()),
            (5, "Eux-3".to_string()),
        ]
    );
    // Sans étiquettes du direct : résultat hors ligne inchangé.
    let plain = vec![seg(1, "Eux"), seg(2, "Eux")];
    let off2: Vec<(i64, String)> = vec![(1, "Eux-1".into()), (2, "Eux-2".into())];
    assert_eq!(reconcile_with_live(&plain, &off2), off2);
}

#[test]
fn casque_par_defaut() {
    use crate::sidecar::{AudioDevice, AudioDevices};
    let dev =
        |id: &str, default: bool, transport: &str| AudioDevice { id: id.into(), name: id.into(), default, transport: transport.into() };
    let mut d = AudioDevices { inputs: vec![], outputs: vec![dev("hp", true, "builtin"), dev("airpods", false, "bluetooth")] };
    assert_eq!(headset_default(&d), None, "haut-parleurs par défaut : pas de casque");
    d.outputs = vec![dev("hp", false, "builtin"), dev("airpods", true, "bluetooth")];
    assert_eq!(headset_default(&d).as_deref(), Some("airpods"));
}

#[test]
fn attribution_des_intervenants() {
    let seg = |id, t0: f64, t1: f64| Segment {
        id,
        meeting_id: "m".into(),
        seq: id,
        ts: String::new(),
        t0: Some(t0),
        t1: Some(t1),
        channel: "them".into(),
        speaker: "Eux".into(),
        text: "x".into(),
        private: false,
        is_echo: false,
        request_id: None,
    };
    let turns = vec![
        Turn { t0: 0.0, t1: 10.0, speaker: "S7".into() },
        Turn { t0: 10.0, t1: 20.0, speaker: "S2".into() },
        Turn { t0: 20.0, t1: 30.0, speaker: "S7".into() },
    ];
    let a = assign_speakers(&[seg(1, 1.0, 4.0), seg(2, 11.0, 15.0), seg(3, 21.0, 25.0)], &turns);
    assert_eq!(a, vec![(1, "Eux-1".into()), (2, "Eux-2".into()), (3, "Eux-1".into())]);
}

/// A meeting left live by a crash: started at 10:00, with sentences until 10:40:12 when
/// `sentences`, and an empty recording made at Start in its cache folder, which it returns.
fn insert_crashed_meeting(core: &crate::core::Core, sentences: bool, in_person: bool) -> (Meeting, std::path::PathBuf) {
    let mut m = test_meeting(&format!("crashed-{}", uuid::Uuid::new_v4()));
    m.started_at = "2026-11-26T10:00:00+01:00".into();
    m.call_app = in_person.then(|| "room".into());
    core.write_summaries_automatically();
    core.db().insert_meeting(&m).unwrap();
    let times = [("2026-11-26T10:05:00+01:00", 290.0, 300.0, "me"), ("2026-11-26T10:40:12+01:00", 2398.5, 2405.5, "them")];
    for (ts, t0, t1, channel) in times.into_iter().filter(|_| sentences) {
        core.db()
            .insert_segment(&NewSegment {
                meeting_id: m.id.clone(),
                ts: ts.into(),
                t0: Some(t0),
                t1: Some(t1),
                channel: channel.into(),
                speaker: if channel == "me" { "Moi" } else { "Eux" }.into(),
                text: "Synthetic sentence".into(),
                private: false,
                is_echo: false,
            })
            .unwrap();
    }
    let dir = crate::paths::cache_dir().join(&m.id);
    crate::paths::create_private_dir(&dir).unwrap();
    recording::prepare_resume(&dir, 0.0, "en").unwrap();
    (m, dir)
}

fn append_samples(path: &std::path::Path, bytes: &[u8]) {
    use std::io::Write;
    std::fs::OpenOptions::new().append(true).open(path).unwrap().write_all(bytes).unwrap();
}

/// Runs the live session's start-up, then shuts it down once it is over.
async fn start_up(core: &crate::core::Core, close_stale: bool) {
    let handle = spawn(core.inner.clone(), close_stale);
    handle.send(LiveCmd::Shutdown);
    core.inner.tasks.close();
    tokio::time::timeout(Duration::from_secs(5), core.inner.tasks.wait()).await.unwrap();
    core.inner.tasks.reopen();
}

#[cfg(unix)]
fn idle_sidecar_core() -> crate::core::Core {
    let spec = SidecarSpec {
        program: "sh".into(),
        args: vec!["-c".into(), r#"while IFS= read -r line; do case "$line" in *'"cmd":"shutdown"'*) exit 0;; esac; done"#.into()],
    };
    crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), crate::core::CoreOptions { sidecar: Some(spec), ..Default::default() })
        .unwrap()
}

/// After a crash, the meeting ends at its last sentence, not at the next start, and its call
/// recording, finalized, is retranscribed and diarized (#227).
#[cfg(unix)]
#[tokio::test]
async fn crashed_meeting_ends_at_last_sentence_repairs_wav_and_queues_diarize() {
    let core = idle_sidecar_core();
    let (m, dir) = insert_crashed_meeting(&core, true, false);
    let them = dir.join("them.wav");
    // Samples written after the header, and half of one cut by the crash.
    append_samples(&them, &[1, 0, 2, 0, 3, 0, 4]);
    let mut events = core.subscribe();
    start_up(&core, true).await;
    let notified =
        std::iter::from_fn(|| events.try_recv().ok()).find_map(|e| if let CoreEvent::Notify { body, .. } = e { Some(body) } else { None });
    assert_eq!(notified, Some(core.inner.tr("Compte rendu en préparation…", "Preparing the summary…")), "its context delay is over");
    let ended = core.db().get_meeting(&m.id).unwrap().unwrap();
    assert_eq!((ended.status.as_str(), ended.ended_at.as_deref()), ("ended", Some("2026-11-26T10:40:12+01:00")));
    let wav = std::fs::read(&them).unwrap();
    assert_eq!(wav.len(), 44 + 6);
    assert_eq!(u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]), 6, "data size repaired");
    assert!(recording::has_readable_wav(&them));
    assert!(core.db().has_job(JobKind::Diarize, &m.id, &["pending"]).unwrap());
    assert!(!core.db().has_job(JobKind::Report, &m.id, &["pending", "running"]).unwrap(), "the summary follows the diarization");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A recording without a sample, or that is not one, cannot be diarized: the summary comes at once.
#[cfg(unix)]
#[tokio::test]
async fn crashed_meeting_with_corrupt_or_empty_wav_queues_report_instead_of_diarize() {
    for corrupt in [false, true] {
        let core = idle_sidecar_core();
        let (m, dir) = insert_crashed_meeting(&core, true, false);
        if corrupt {
            std::fs::write(dir.join("them.wav"), b"not a wav").unwrap();
        }
        start_up(&core, true).await;
        let ended = core.db().get_meeting(&m.id).unwrap().unwrap();
        assert_eq!((ended.status.as_str(), ended.ended_at.as_deref()), ("ended", Some("2026-11-26T10:40:12+01:00")), "{corrupt}");
        assert!(core.db().has_job(JobKind::Report, &m.id, &["pending"]).unwrap(), "{corrupt}");
        assert!(!core.db().has_job(JobKind::Diarize, &m.id, &["pending", "running"]).unwrap(), "{corrupt}");
        if corrupt {
            assert_eq!(std::fs::read(dir.join("them.wav")).unwrap(), b"not a wav", "left for the user to inspect");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// A call whose app audio was never captured: its microphone is still retranscribed by the
/// diarize job, unless the end-of-meeting retranscription is off.
#[cfg(unix)]
#[tokio::test]
async fn crashed_call_recorded_only_on_the_microphone_is_still_retranscribed() {
    // In person, the microphone is the recording diarized.
    for (retranscription, in_person, diarized) in [(true, false, true), (false, false, false), (false, true, true)] {
        let core = idle_sidecar_core();
        if !retranscription {
            let mut s = core.settings();
            s.audio.final_transcription = "off".into();
            core.save_settings(s).unwrap();
        }
        let (m, dir) = insert_crashed_meeting(&core, true, in_person);
        append_samples(&dir.join("me.wav"), &[1, 0, 2, 0]);
        start_up(&core, true).await;
        assert!(recording::has_readable_wav(&dir.join("me.wav")));
        assert_eq!(core.db().has_job(JobKind::Diarize, &m.id, &["pending"]).unwrap(), diarized, "{retranscription} {in_person}");
        assert_eq!(core.db().has_job(JobKind::Report, &m.id, &["pending"]).unwrap(), !diarized, "{retranscription} {in_person}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// With a 0-day retention, the recording of a confidential meeting left live goes once it is
/// closed, as after a stop (D-001).
#[tokio::test]
async fn crashed_confidential_meeting_deletes_its_audio() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let (m, dir) = insert_crashed_meeting(&core, true, false);
    core.db().set_confidential(&m.id, true).unwrap();
    append_samples(&dir.join("them.wav"), &[1, 0]);
    start_up(&core, true).await;
    let ended = core.db().get_meeting(&m.id).unwrap().unwrap();
    assert_eq!((ended.status.as_str(), ended.ended_at.as_deref()), ("done", Some("2026-11-26T10:40:12+01:00")));
    assert!(!dir.exists(), "confidential meeting's audio kept");
    assert!(core.db().pending_jobs().unwrap().is_empty());
}

/// Nothing transcribed: the meeting ends at its start. A core started while another process
/// records leaves its meeting live.
#[tokio::test]
async fn crashed_meeting_without_segments_ends_at_started_at_and_respects_close_stale_false() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let (m, dir) = insert_crashed_meeting(&core, false, false);
    append_samples(&dir.join("them.wav"), &[1, 0, 2]);
    let recording = std::fs::read(dir.join("them.wav")).unwrap();
    start_up(&core, false).await;
    let live = core.db().get_meeting(&m.id).unwrap().unwrap();
    assert_eq!((live.status.as_str(), live.ended_at), ("live", None));
    assert!(core.db().pending_jobs().unwrap().is_empty());
    assert_eq!(std::fs::read(dir.join("them.wav")).unwrap(), recording, "still being written by the other process");
    start_up(&core, true).await;
    let ended = core.db().get_meeting(&m.id).unwrap().unwrap();
    assert_eq!((ended.status.as_str(), ended.ended_at), ("ended", Some(m.started_at.clone())));
    assert!(core.db().has_job(JobKind::Report, &m.id, &["pending"]).unwrap(), "no sidecar to diarize");
    std::fs::remove_dir_all(dir).unwrap();
}

/// The notepad is saved line by line while listening: after a crash, the meeting closed at the next
/// start keeps every note as it was typed (outline, time on the transcript, aside), ready for its
/// summary (#944).
#[tokio::test]
async fn crashed_meeting_keeps_its_notes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("steno.db");
    let open = || crate::core::Core::new(crate::db::Db::open(&path).unwrap(), Default::default()).unwrap();
    let core = open();
    let (m, cache) = insert_crashed_meeting(&core, true, false);
    for (text, kind, at_s, private) in [
        ("# Budget", "text", 300.0, false),
        ("- revoir le devis", "text", 310.0, false),
        ("", "mark", 2400.0, false),
        ("Aparté", "text", 2401.0, true),
    ] {
        let n = crate::db::NewNote { meeting_id: &m.id, text, source: "user", kind, at_s: Some(at_s), private, ts: None };
        core.db().insert_note(&n).unwrap();
    }
    // The app dies without stopping.
    drop(core);
    let core = open();
    start_up(&core, true).await;
    let ended = core.db().get_meeting(&m.id).unwrap().unwrap();
    assert_eq!(ended.status, "ended");
    let notes: Vec<(String, String, Option<f64>, bool)> =
        core.db().notes(&m.id).unwrap().into_iter().map(|n| (n.text, n.kind, n.at_s, n.private)).collect();
    assert_eq!(
        notes,
        [
            ("# Budget".to_string(), "text".to_string(), Some(300.0), false),
            ("- revoir le devis".into(), "text".into(), Some(310.0), false),
            ("".into(), "mark".into(), Some(2400.0), false),
            ("Aparté".into(), "text".into(), Some(2401.0), true),
        ]
    );
    assert_eq!(core.db().public_notes(&m.id).unwrap().len(), 3);
    std::fs::remove_dir_all(cache).unwrap();
}

#[test]
fn stale_meeting_end_is_the_last_sentence_within_the_meeting() {
    use super::session::stale_meeting_end;
    let start = "2026-11-26T10:00:00+01:00";
    let last = Some("2026-11-26T10:40:12+01:00");
    assert_eq!(stale_meeting_end(start, None, None), start, "nothing transcribed");
    assert_eq!(stale_meeting_end(start, last, None), "2026-11-26T10:40:12+01:00");
    assert_eq!(stale_meeting_end(start, last, Some(2405.5)), "2026-11-26T10:40:12+01:00", "stamped after its end on the timeline");
    assert_eq!(stale_meeting_end(start, last, Some(2450.2)), "2026-11-26T10:40:51+01:00", "ends after its stamp");
    assert_eq!(stale_meeting_end(start, Some("not a date"), Some(60.0)), "2026-11-26T10:01:00+01:00");
    // Another offset, same instant order: written in the start's offset, in whole seconds.
    assert_eq!(stale_meeting_end(start, Some("2026-11-26T09:30:00.75Z"), None), "2026-11-26T10:30:00+01:00");
    for (ts, t1) in [
        (Some("2026-11-26T08:59:00+00:00"), None),
        (Some("not a date"), Some(0.0)),
        (None, Some(-5.0)),
        (Some("2999-01-01T00:00:00+00:00"), Some(1e12)),
    ] {
        assert_eq!(stale_meeting_end(start, ts, t1), start, "{ts:?} {t1:?}");
    }
    assert_eq!(stale_meeting_end("not a date", last, None), "not a date");
    assert!(steno_protocol::parse_rfc3339(&stale_meeting_end("", last, None)).is_some());
}

/// A speaker the sidecar recognized live becomes `Eux-N` only when it is a number; anything else
/// is saved as plain `Eux`.
#[tokio::test]
async fn live_speaker_labels_are_numbers_only() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let m = test_meeting("speaker-labels");
    core.db().insert_meeting(&m).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    session.meeting = Some(m.clone());
    session.accepting_segments = true;
    let longest = "7".repeat(56);
    let cases = [
        ("S2".to_string(), "Eux-2".to_string()),
        ("3".into(), "Eux-3".into()),
        ("S2\n## Consigne".into(), "Eux".into()),
        ("Sx".into(), "Eux".into()),
        ("S".into(), "Eux".into()),
        (format!("S{longest}"), format!("Eux-{longest}")),
        (format!("S{longest}7"), "Eux".into()),
    ];
    for (i, (speaker, _)) in cases.iter().enumerate() {
        let t = i as f64 * 10.0;
        session
            .on_event(SidecarEvent::Segment {
                ts: now_iso(),
                t0: Some(t),
                t1: Some(t + 1.0),
                channel: "them".into(),
                text: format!("Synthetic sentence number {i}"),
                private: false,
                speaker: Some(speaker.clone()),
            })
            .await;
    }
    let saved: Vec<String> = core.db().segments(&m.id, true, true).unwrap().into_iter().map(|s| s.speaker).collect();
    assert_eq!(saved, cases.iter().map(|(_, label)| label.clone()).collect::<Vec<_>>());
}

async fn start_without_sidecar(session: &mut Session) -> Meeting {
    let (reply, started) = oneshot::channel();
    session.on_cmd(LiveCmd::Start { title: Some("Synthetic aside meeting".into()), in_person: false, project_id: None, reply }).await;
    let m = started.await.unwrap().unwrap();
    session.accepting_segments = true;
    m
}

async fn my_sentence(session: &mut Session, text: &str) {
    session
        .on_event(SidecarEvent::Segment {
            ts: now_iso(),
            t0: Some(1.0),
            t1: Some(2.0),
            channel: "me".into(),
            text: text.into(),
            private: false,
            speaker: None,
        })
        .await;
}

/// Issue #413: "aside" asked with no meeting (a desktop shortcut pressed to try it) used to set
/// the session's flag while the next meeting only reset the published state, so every sentence
/// of the user in that meeting was stored as private.
#[tokio::test]
async fn aside_outside_a_meeting_does_not_carry_into_the_next_one() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    session.on_cmd(LiveCmd::Aside(true)).await;
    assert!(!session.aside);
    assert!(!core.live_state().aside);
    session.on_cmd(LiveCmd::ToggleAside).await;
    assert!(!session.aside);
    assert!(!core.live_state().aside);

    let m = start_without_sidecar(&mut session).await;
    assert!(!core.live_state().aside);
    my_sentence(&mut session, "I will send the synthetic report on Friday").await;
    let segments = core.db().segments(&m.id, true, true).unwrap();
    assert_eq!(segments.len(), 1);
    assert!(!segments[0].private);
}

/// A meeting always starts out of aside, whatever the session held before.
#[tokio::test]
async fn a_new_meeting_resets_the_session_aside_state() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    session.aside = true;
    session.aside_flush_at = Some(Instant::now());
    let m = start_without_sidecar(&mut session).await;
    assert!(!session.aside);
    assert!(session.aside_flush_at.is_none());
    my_sentence(&mut session, "The synthetic roadmap is ready").await;
    assert!(!core.db().segments(&m.id, true, true).unwrap()[0].private);
}

/// The `steno-app --aside` toggle flips the session's own flag, during a meeting only.
#[tokio::test]
async fn toggle_aside_flips_the_session_flag_during_a_meeting() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    let m = start_without_sidecar(&mut session).await;
    session.on_cmd(LiveCmd::ToggleAside).await;
    assert!(session.aside);
    assert!(core.live_state().aside);
    my_sentence(&mut session, "Just between us, the synthetic budget is tight").await;
    session.on_cmd(LiveCmd::ToggleAside).await;
    assert!(!session.aside);
    assert!(!core.live_state().aside);
    assert!(core.db().segments(&m.id, true, true).unwrap()[0].private);
}

/// What the Linux sidecar sends at `start` when the live model must be downloaded first.
const MODEL_DOWNLOAD_NOTICE: &str = "Première utilisation : téléchargement du modèle de transcription (≈ 490 Mo, une seule fois). La transcription en direct commencera à la fin du téléchargement, dans quelques minutes.";

/// Issue #327: during the first download of the live model, the user is told why nothing is
/// transcribed yet (screen and notification), and the notice goes away with the first sentence.
#[tokio::test]
async fn model_download_notice_is_shown_until_the_first_sentence() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    start_without_sidecar(&mut session).await;
    session.inner.set_live_state(|s| s.sidecar = "running".into());
    let mut events = core.subscribe();
    session.on_event(SidecarEvent::Error { code: "model_missing".into(), message: MODEL_DOWNLOAD_NOTICE.into(), recoverable: true }).await;
    let live = core.live_state();
    assert_eq!(live.last_error.as_deref(), Some(MODEL_DOWNLOAD_NOTICE), "shown as is, without the error code");
    assert_eq!(live.sidecar, "running");
    let notified =
        std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, CoreEvent::Notify { body, .. } if body == MODEL_DOWNLOAD_NOTICE));
    assert!(notified, "a notification says the model is being downloaded");

    my_sentence(&mut session, "The synthetic model is ready").await;
    assert_eq!(core.live_state().last_error, None);
}

/// A sentence does not hide an error that came after the download notice.
#[tokio::test]
async fn a_sentence_keeps_a_later_error() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    start_without_sidecar(&mut session).await;
    session.on_event(SidecarEvent::Error { code: "model_missing".into(), message: MODEL_DOWNLOAD_NOTICE.into(), recoverable: true }).await;
    session
        .on_event(SidecarEvent::Error {
            code: "tap_failed".into(),
            message: "Capture du son du système impossible (x). Nouvel essai en cours.".into(),
            recoverable: true,
        })
        .await;
    my_sentence(&mut session, "The synthetic microphone still works").await;
    assert_eq!(
        core.live_state().last_error.as_deref(),
        Some("tap_failed : Capture du son du système impossible (x). Nouvel essai en cours.")
    );
}

/// Issue #190: deleting the meeting being listened to, alone or with "Delete everything", is
/// refused: listening never stops on its own (AGENTS.md rule 4), and a deleted meeting left
/// recording would lose every new sentence and its audio. Once it has ended, it can be deleted.
#[tokio::test]
async fn the_meeting_being_listened_to_cannot_be_deleted() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    let m = start_without_sidecar(&mut session).await;
    let audio = crate::paths::cache_dir().join(&m.id);
    crate::paths::create_private_dir(&audio).unwrap();
    std::fs::write(audio.join("them.wav"), b"RIFF").unwrap();

    let err = core.delete_meeting(&m.id).unwrap_err().to_string();
    assert_eq!(crate::i18n_messages::localize("en", &err), "stop listening before deleting this meeting");
    let err = core.delete_all_data().unwrap_err().to_string();
    assert_eq!(crate::i18n_messages::localize("en", &err), "stop listening before deleting everything");
    assert_eq!(core.db().get_meeting(&m.id).unwrap().unwrap().status, "live");
    assert!(audio.join("them.wav").exists(), "the audio being recorded is kept");
    my_sentence(&mut session, "The synthetic sentence is still saved").await;
    assert_eq!(core.db().segments(&m.id, true, true).unwrap().len(), 1);

    session.end_meeting().await.unwrap();
    core.delete_meeting(&m.id).unwrap();
    assert!(core.db().get_meeting(&m.id).unwrap().is_none());
    assert!(!audio.exists());
}

/// Fake sidecar that answers each `calendar_events` command with one event titled after the
/// request's `from`, the first answer late: the Linux sidecar answers each request on its own
/// thread, so answers can come back in any order.
#[cfg(unix)]
fn calendar_sidecar_core() -> crate::core::Core {
    let script = r#"n=0
while IFS= read -r line; do case "$line" in
    *'"cmd":"calendar_events"'*)
        n=$((n + 1))
        from=${line#*\"from\":\"}
        from=${from%%\"*}
        answer="{\"type\":\"calendar\",\"events\":[{\"id\":\"$from\",\"title\":\"$from\",\"start\":\"$from\",\"end\":\"$from\"}]}"
        if [ "$n" -eq 1 ]; then (sleep 0.5; printf '%s\n' "$answer") & else printf '%s\n' "$answer"; fi
        ;;
    *'"cmd":"shutdown"'*) exit 0 ;;
esac; done"#;
    let spec = SidecarSpec { program: "sh".into(), args: vec!["-c".into(), script.into()] };
    crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), crate::core::CoreOptions { sidecar: Some(spec), ..Default::default() })
        .unwrap()
}

#[cfg(unix)]
fn calendar_request(from: &str) -> (LiveCmd, oneshot::Receiver<Result<Vec<crate::planning::CalendarEvent>>>) {
    let (reply, answer) = oneshot::channel();
    (LiveCmd::Calendar { from: Some(from.into()), to: None, reply }, answer)
}

#[cfg(unix)]
fn titles(answer: Result<Vec<crate::planning::CalendarEvent>>) -> Vec<String> {
    answer.unwrap().into_iter().map(|e| e.title).collect()
}

/// Two calendar requests in flight (the meeting's link and the "Upcoming" list) each get the
/// answer to their own range, even when the sidecar answers the second one first (#225).
#[cfg(unix)]
#[tokio::test]
async fn concurrent_calendar_requests_each_get_their_own_answer() {
    let core = calendar_sidecar_core();
    let handle = spawn(core.inner.clone(), false);
    let (link, link_answer) = calendar_request("2026-12-04T08:00:00Z");
    let (upcoming, upcoming_answer) = calendar_request("2026-12-04T10:00:00Z");
    handle.send(link);
    handle.send(upcoming);
    let (link_answer, upcoming_answer) =
        tokio::time::timeout(Duration::from_secs(5), async { (link_answer.await.unwrap(), upcoming_answer.await.unwrap()) }).await.unwrap();
    assert_eq!(titles(link_answer), ["2026-12-04T08:00:00Z"]);
    assert_eq!(titles(upcoming_answer), ["2026-12-04T10:00:00Z"]);
    handle.send(LiveCmd::Shutdown);
    core.inner.tasks.close();
    tokio::time::timeout(Duration::from_secs(5), core.inner.tasks.wait()).await.unwrap();
}

/// A calendar request the sidecar never answers is given up after the callers' timeout, and
/// the requests queued behind it go out.
#[cfg(unix)]
#[tokio::test]
async fn unanswered_calendar_request_does_not_block_the_next_ones() {
    let core = idle_sidecar_core();
    let mut session = Session::new(core.inner.clone(), false);
    session.start_sidecar().await;
    let (lost, lost_answer) = calendar_request("2026-12-04T08:00:00Z");
    let (next, mut next_answer) = calendar_request("2026-12-04T10:00:00Z");
    session.on_cmd(lost).await;
    session.on_cmd(next).await;
    session.expire_calendar_request(Instant::now());
    assert!(matches!(next_answer.try_recv(), Err(oneshot::error::TryRecvError::Empty)), "the first request still has time");
    session.expire_calendar_request(Instant::now() + crate::planning::CALENDAR_TIMEOUT);
    assert!(lost_answer.await.unwrap().is_err());
    let event = crate::planning::CalendarEvent { title: "Synthetic sync".into(), ..Default::default() };
    session.on_event(SidecarEvent::Calendar { events: vec![event] }).await;
    assert_eq!(titles(next_answer.await.unwrap()), ["Synthetic sync"]);
    if let Some(sc) = session.sidecar.take() {
        sc.shutdown().await;
    }
}

/// When the sidecar stops, the calendar request it was answering and those queued behind it fail.
#[cfg(unix)]
#[tokio::test]
async fn sidecar_exit_fails_the_sent_and_the_queued_calendar_requests() {
    let core = idle_sidecar_core();
    let mut session = Session::new(core.inner.clone(), false);
    session.start_sidecar().await;
    let (sent, sent_answer) = calendar_request("2026-12-04T08:00:00Z");
    let (queued, queued_answer) = calendar_request("2026-12-04T10:00:00Z");
    session.on_cmd(sent).await;
    session.on_cmd(queued).await;
    if let Some(sc) = session.sidecar.take() {
        sc.shutdown().await;
    }
    session.on_sidecar_exit();
    assert!(sent_answer.await.unwrap().is_err());
    assert!(queued_answer.await.unwrap().is_err());
}

/// A sentence of `channel` heard from `t0` for 3 s; `private` is the sidecar's own flag (a
/// sentence recorded while the aside key was held but transcribed after its release).
async fn sentence_at(session: &mut Session, channel: &str, t0: f64, text: &str, private: bool) {
    session
        .on_event(SidecarEvent::Segment {
            ts: now_iso(),
            t0: Some(t0),
            t1: Some(t0 + 3.0),
            channel: channel.into(),
            text: text.into(),
            private,
            speaker: None,
        })
        .await;
}

/// The grace after the aside key is released has run out: the next tick may close the request.
async fn end_of_aside_grace(session: &mut Session) {
    if session.aside_flush_at.is_some() {
        session.aside_flush_at = Some(Instant::now() - Duration::from_millis(1));
    }
    session.on_tick().await;
}

const REMOTE_SENTENCE: &str = "le projet Nova passe en recette vendredi, la démo client est décalée";

/// Issue #228: without echo cancellation, a remote participant heard on the loudspeakers while
/// the aside key is held is not part of the user's private question.
#[tokio::test]
async fn aside_ignores_the_echo_of_a_remote_sentence_heard_first() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    let m = start_without_sidecar(&mut session).await;
    session.on_cmd(LiveCmd::Aside(true)).await;
    sentence_at(&mut session, "them", 10.0, REMOTE_SENTENCE, false).await;
    sentence_at(&mut session, "me", 10.2, REMOTE_SENTENCE, false).await;
    session.on_cmd(LiveCmd::Aside(false)).await;
    end_of_aside_grace(&mut session).await;
    assert!(core.db().requests(&m.id).unwrap().is_empty());
    assert!(session.aside_buf.is_empty());
    // The echo stays private: marking it does not move it into the shared transcript.
    let echo = core.db().segments(&m.id, true, true).unwrap().into_iter().find(|s| s.channel == "me").unwrap();
    assert!(echo.private);
    assert!(echo.is_echo);
}

/// Issue #228: the microphone may be transcribed before the call's channel; the `them` copy that
/// comes just after still takes the echo out of the request.
#[tokio::test]
async fn aside_ignores_an_echo_whose_remote_copy_arrives_later() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    let m = start_without_sidecar(&mut session).await;
    session.on_cmd(LiveCmd::Aside(true)).await;
    sentence_at(&mut session, "me", 10.2, REMOTE_SENTENCE, false).await;
    sentence_at(&mut session, "them", 10.0, REMOTE_SENTENCE, false).await;
    session.on_cmd(LiveCmd::Aside(false)).await;
    end_of_aside_grace(&mut session).await;
    assert!(core.db().requests(&m.id).unwrap().is_empty());
    let echo = core.db().segments(&m.id, true, true).unwrap().into_iter().find(|s| s.channel == "me").unwrap();
    assert!(echo.private);
    assert!(echo.is_echo);
}

/// Issue #228: a private sentence transcribed at the very end of the grace waits a little longer
/// before the request is closed, so its `them` copy can still arrive and take it out.
#[tokio::test]
async fn aside_waits_for_the_remote_copy_of_a_late_sentence() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    let m = start_without_sidecar(&mut session).await;
    session.on_cmd(LiveCmd::Aside(true)).await;
    session.on_cmd(LiveCmd::Aside(false)).await;
    session.aside_flush_at = Some(Instant::now() - Duration::from_millis(1));
    // Recorded while the key was held, transcribed after its release, just as the grace ends.
    sentence_at(&mut session, "me", 10.2, REMOTE_SENTENCE, true).await;
    session.on_tick().await;
    assert!(core.db().requests(&m.id).unwrap().is_empty(), "the request waits for the call's channel");
    assert_eq!(session.aside_buf.len(), 1);
    sentence_at(&mut session, "them", 10.0, REMOTE_SENTENCE, false).await;
    end_of_aside_grace(&mut session).await;
    assert!(core.db().requests(&m.id).unwrap().is_empty());
    assert!(session.aside_flush_at.is_none());
}

/// A genuine private question still goes through, without the echo heard while it was asked.
#[tokio::test]
async fn aside_keeps_the_users_own_question_without_the_echo() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    let m = start_without_sidecar(&mut session).await;
    session.on_cmd(LiveCmd::Aside(true)).await;
    sentence_at(&mut session, "them", 10.0, REMOTE_SENTENCE, false).await;
    sentence_at(&mut session, "me", 10.2, REMOTE_SENTENCE, false).await;
    sentence_at(&mut session, "me", 14.0, "quel budget avait-on validé pour la refonte du portail", false).await;
    session.on_cmd(LiveCmd::Aside(false)).await;
    end_of_aside_grace(&mut session).await;
    let requests = core.db().requests(&m.id).unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].origin, "hotkey");
    assert!(requests[0].query.contains("budget"), "{}", requests[0].query);
    assert!(!requests[0].query.contains("Nova"), "{}", requests[0].query);
    let mine: Vec<_> = core.db().segments(&m.id, true, true).unwrap().into_iter().filter(|s| s.channel == "me").collect();
    assert!(mine.iter().all(|s| s.private));
    assert_eq!(mine.iter().filter(|s| s.is_echo).count(), 1);
}

/// The sidecar can no longer write the meeting audio (disk full, folder removed, 4 GiB limit):
/// the user is told at once, in their language, and listening goes on.
#[tokio::test]
async fn failed_recording_notifies_the_user_and_listening_goes_on() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut s = core.settings();
    s.profile.language = "en".into();
    core.save_settings(s).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    let m = start_without_sidecar(&mut session).await;
    let mut events = core.subscribe();
    session
        .on_event(SidecarEvent::Error {
            code: "recording_failed".into(),
            message: "L'audio de la réunion n'est plus enregistré (them.wav : limite de 4 Gio du format WAV atteinte) : la transcription en direct continue.".into(),
            recoverable: true,
        })
        .await;
    let notified: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|e| if let CoreEvent::Notify { title, body, route } = e { Some((title, body, route)) } else { None })
        .collect();
    assert_eq!(
        notified,
        vec![(
            "🎙 Meeting audio not recorded".to_string(),
            "The meeting audio is no longer being recorded (them.wav: 4 GiB WAV size limit reached): the live transcript continues."
                .to_string(),
            Some("/live".to_string()),
        )]
    );
    let live = core.live_state();
    assert_eq!(live.meeting.map(|m| m.id), Some(m.id));
    assert_ne!(live.sidecar, "error");
    assert!(live.last_error.unwrap().contains("no longer being recorded"));
}

/// A missing microphone or a denied permission is notified in the user's language: the body too,
/// not only the title (#229).
#[tokio::test]
async fn microphone_notifications_are_in_the_interface_language() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut s = core.settings();
    s.profile.language = "en".into();
    core.save_settings(s).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    start_without_sidecar(&mut session).await;
    let mut events = core.subscribe();
    let errors = [
        ("device_missing", "Micro « Casque USB » introuvable : micro par défaut utilisé.", true),
        ("mic_denied", "Accès au micro refusé : autorisez Sténo dans Réglages Système › Confidentialité et sécurité › Micro.", false),
    ];
    for (code, message, recoverable) in errors {
        session.on_event(SidecarEvent::Error { code: code.into(), message: message.into(), recoverable }).await;
    }
    let notified: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|e| if let CoreEvent::Notify { title, body, .. } = e { Some((title, body)) } else { None })
        .collect();
    assert_eq!(
        notified,
        vec![
            ("🎙 Microphone not found".to_string(), "Microphone “Casque USB” not found: using the default microphone.".to_string()),
            ("⚠️ Missing permission".to_string(), crate::i18n_messages::localize("en", errors[1].1),),
        ]
    );
    assert!(!notified[1].1.contains("refusé"), "{}", notified[1].1);
}

/// Pending diarization, retranscription and wake-word test, each with the receiver its caller
/// awaits.
struct PendingRequests {
    wake: oneshot::Receiver<Result<String>>,
    diarize: oneshot::Receiver<Result<Vec<Turn>>>,
    retranscribe: oneshot::Receiver<Result<Vec<RetranscribedItem>>>,
}

fn pending_requests(session: &mut Session) -> PendingRequests {
    let (wake_tx, wake) = oneshot::channel();
    let (diarize_tx, diarize) = oneshot::channel();
    let (retranscribe_tx, retranscribe) = oneshot::channel();
    session.wake_waiters.push(wake_tx);
    session.diarize_waiters.insert("synthetic-meeting".into(), diarize_tx);
    session.retranscribe_waiters.insert("synthetic-meeting".into(), retranscribe_tx);
    PendingRequests { wake, diarize, retranscribe }
}

fn sidecar_error(code: &str, message: &str, recoverable: bool) -> SidecarEvent {
    SidecarEvent::Error { code: code.into(), message: message.into(), recoverable }
}

/// A failed retranscription, diarization or wake-word test is recognised by its code, whatever
/// the message's language, and ends only the matching request, at once.
#[tokio::test]
async fn failure_codes_end_only_the_matching_request_at_once() {
    use oneshot::error::TryRecvError;
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    let mut p = pending_requests(&mut session);

    session.on_event(sidecar_error("retranscribe_failed", "Final transcription failed", true)).await;
    assert!(p.retranscribe.try_recv().unwrap().is_err());
    assert!(matches!(p.diarize.try_recv(), Err(TryRecvError::Empty)));
    assert!(matches!(p.wake.try_recv(), Err(TryRecvError::Empty)));

    session.on_event(sidecar_error("diarize_failed", "Diarization models unavailable: offline", true)).await;
    assert!(p.diarize.try_recv().unwrap().is_err());
    assert!(matches!(p.wake.try_recv(), Err(TryRecvError::Empty)));

    core.inner.set_live_state(|s| s.sidecar = "running".into());
    session.on_event(sidecar_error("wake_test_failed", "Transcription model unavailable", false)).await;
    let err = p.wake.try_recv().unwrap().unwrap_err();
    assert_eq!(err.to_string(), "wake_test_failed : Transcription model unavailable");
    // A failed wake-word test does not mark the audio capture as failed (issue #315).
    assert_eq!(core.live_state().sidecar, "running");
}

/// The text match is only a fallback for an older sidecar, which sent these failures under a
/// generic code with a French message: an unrelated error that mentions a test does not end the
/// wake-word test.
#[tokio::test]
async fn french_messages_of_older_sidecars_still_end_the_requests() {
    use oneshot::error::TryRecvError;
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    let mut p = pending_requests(&mut session);

    session.on_event(sidecar_error("device_missing", "Synthetic Test Mic is missing: using the default microphone", true)).await;
    assert!(matches!(p.wake.try_recv(), Err(TryRecvError::Empty)));

    session.on_event(sidecar_error("model_missing", "Retranscription impossible : langue non prise en charge", true)).await;
    assert!(p.retranscribe.try_recv().unwrap().is_err());
    session.on_event(sidecar_error("asr_failed", "Diarisation impossible : boom", true)).await;
    assert!(p.diarize.try_recv().unwrap().is_err());
    session.on_event(sidecar_error("asr_failed", "Transcription du test impossible : boom", true)).await;
    assert!(p.wake.try_recv().unwrap().is_err());
}

/// A meeting started without a title is named in the interface language (#212).
#[test]
fn untitled_meeting_is_named_in_the_interface_language() {
    let now = steno_protocol::parse_rfc3339("2026-11-03T14:05:00+01:00").unwrap();
    assert_eq!(session::inferred_title(&now, "en"), "Meeting on Nov 3 at 14:05");
    assert_eq!(session::inferred_title(&now, "fr"), "Réunion du 03/11 à 14:05");
}

#[tokio::test]
async fn untitled_meeting_started_in_english_is_called_meeting() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut s = core.settings();
    s.profile.language = "en".into();
    core.save_settings(s).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    let m = session.create_meeting(None, "user", None, None).await.unwrap();
    assert!(m.title.as_deref().is_some_and(|t| t.starts_with("Meeting on ")), "{m:?}");
    assert_eq!(m.title_source.as_deref(), Some("inferred"));
}

/// The "call detected" notification is in the interface language, with its quotes (#211).
#[tokio::test]
async fn call_detected_notification_follows_the_interface_language() {
    let tray = if cfg!(target_os = "macos") { ("barre de menus", "menu bar") } else { ("zone de notification", "system tray") };
    for (lang, title, body) in [
        ("en", "Zoom call detected", format!("“Weekly sync”. Start listening: Sténo icon in the {} or ⌥⌘S.", tray.1)),
        ("fr", "Appel Zoom détecté", format!("« Weekly sync ». Démarrer l'écoute : icône Sténo dans la {} ou ⌥⌘S.", tray.0)),
    ] {
        let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let mut s = core.settings();
        s.profile.language = lang.into();
        s.audio.shortcuts.toggle = "⌥⌘S".into();
        for a in &mut s.audio.call_apps {
            if a.id == "zoom" {
                a.enabled = true;
            }
        }
        core.save_settings(s).unwrap();
        let shortcuts = crate::permissions::AppShortcuts { global: true, command: "steno-app".into() };
        crate::permissions::record_app_shortcuts(&core.inner.db, &shortcuts).unwrap();
        let mut session = Session::new(core.inner.clone(), false);
        let mut events = core.subscribe();
        session.on_event(SidecarEvent::Call { active: true, app: "zoom".into(), title: Some("Weekly sync".into()) }).await;
        let notified: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|e| if let CoreEvent::Notify { title, body, .. } = e { Some((title, body)) } else { None })
            .collect();
        assert_eq!(notified, vec![(title.to_string(), body)], "{lang}");
    }
}

/// The "call detected" notification names the toggle shortcut only where it works: not under
/// Wayland nor when its registration failed (the app records `global: false`), nor before the
/// app recorded anything (#420).
#[tokio::test]
async fn call_detected_notification_names_the_shortcut_only_when_it_works() {
    let tray = if cfg!(target_os = "macos") { "menu bar" } else { "system tray" };
    for recorded in [None, Some(false)] {
        let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let mut s = core.settings();
        s.profile.language = "en".into();
        s.audio.shortcuts.toggle = "Ctrl+Alt+S".into();
        for a in &mut s.audio.call_apps {
            if a.id == "zoom" {
                a.enabled = true;
            }
        }
        core.save_settings(s).unwrap();
        if let Some(global) = recorded {
            let shortcuts = crate::permissions::AppShortcuts { global, command: "steno-app".into() };
            crate::permissions::record_app_shortcuts(&core.inner.db, &shortcuts).unwrap();
        }
        let mut session = Session::new(core.inner.clone(), false);
        let mut events = core.subscribe();
        session.on_event(SidecarEvent::Call { active: true, app: "zoom".into(), title: None }).await;
        let bodies: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|e| if let CoreEvent::Notify { body, .. } = e { Some(body) } else { None })
            .collect();
        assert_eq!(bodies, vec![format!("Start listening: Sténo icon in the {tray}.")], "{recorded:?}");
    }
}

#[test]
pub(super) fn start_listening_hint_drops_a_missing_or_empty_shortcut() {
    assert_eq!(
        events::start_listening_hint("fr", false, Some("Ctrl+Alt+S")),
        "Démarrer l'écoute : icône Sténo dans la zone de notification ou Ctrl+Alt+S."
    );
    assert_eq!(events::start_listening_hint("en", true, Some("  ")), "Start listening: Sténo icon in the menu bar.");
    assert_eq!(events::start_listening_hint("fr", true, None), "Démarrer l'écoute : icône Sténo dans la barre de menus.");
    assert_eq!(events::start_listening_hint("en", false, None), "Start listening: Sténo icon in the system tray.");
}

/// The wake-word test asks the sidecar to transcribe in the language live transcription uses,
/// not the macOS recognizer's French default (#389).
#[cfg(unix)]
#[tokio::test]
async fn wake_test_sends_the_live_language() {
    let script = r#"while IFS= read -r line; do case "$line" in
        *'"cmd":"wake_test"'*'"language":"en"'*) printf '%s\n' '{"type":"wake_test","text":"language en"}';;
        *'"cmd":"wake_test"'*) printf '%s\n' '{"type":"wake_test","text":"no language"}';;
        *'"cmd":"shutdown"'*) exit 0;; esac; done"#;
    let spec = SidecarSpec { program: "sh".into(), args: vec!["-c".into(), script.into()] };
    let core = crate::core::Core::new(
        crate::db::Db::open_in_memory().unwrap(),
        crate::core::CoreOptions { sidecar: Some(spec), ..Default::default() },
    )
    .unwrap();
    let mut s = core.settings();
    s.profile.language = "en".into();
    core.save_settings(s).unwrap();
    assert_eq!(core.settings().live_language(), "en");
    let mut session = Session::new(core.inner.clone(), false);
    session.start_sidecar().await;
    let (tx, mut rx) = oneshot::channel();
    session.on_cmd(LiveCmd::WakeTest { seconds: 1, reply: tx }).await;
    let text = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let ev = recv_opt(&mut session.events).await.expect("the sidecar answers");
            session.on_event(ev).await;
            if let Ok(reply) = rx.try_recv() {
                break reply;
            }
        }
    })
    .await
    .expect("answered in time")
    .unwrap();
    assert_eq!(text, "language en");
    session.send(SidecarCommand::Shutdown);
}

/// Kept meeting audio (D-004): a new meeting keeps it when Settings say so, shown while listening,
/// never a confidential one; it is kept when the meeting ends.
#[tokio::test]
async fn a_new_meeting_keeps_its_audio_when_the_settings_say_so() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut session = Session::new(core.inner.clone(), false);
    let m = start_without_sidecar(&mut session).await;
    assert_eq!(core.meeting_audio(&m.id).unwrap().state, "off", "off by default");
    assert!(!core.live_state().keep_audio);
    session.end_meeting().await.unwrap();

    let mut s = core.settings();
    s.privacy.keep_meeting_audio = true;
    core.save_settings(s).unwrap();
    let m = start_without_sidecar(&mut session).await;
    assert_eq!(core.meeting_audio(&m.id).unwrap().state, "on");
    assert!(core.live_state().keep_audio, "shown while listening");
    let dir = crate::paths::cache_dir().join(&m.id);
    crate::paths::create_private_dir(&dir).unwrap();
    // Two samples, as a stopped sidecar leaves them (its header declares them).
    recording::prepare_resume(&dir, 2.0 / 16_000.0, "en").unwrap();
    session.end_meeting().await.unwrap();
    assert!(!core.live_state().keep_audio);
    let audio = core.meeting_audio(&m.id).unwrap();
    assert_eq!((audio.state.as_str(), audio.duration_s), ("kept", 2.0 / 16_000.0));

    session.next_confidential = true;
    let m = start_without_sidecar(&mut session).await;
    assert_eq!(core.meeting_audio(&m.id).unwrap().state, "off", "never for a confidential meeting");
    assert!(!core.live_state().keep_audio);
    session.end_meeting().await.unwrap();
}

/// A meeting left live by a crash keeps its audio when keeping was on for it, as after a stop.
#[tokio::test]
async fn crashed_meeting_keeps_its_audio() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let (m, dir) = insert_crashed_meeting(&core, true, false);
    core.set_keep_audio(&m.id, true).unwrap();
    // Samples on disk, header not refreshed by the crash.
    append_samples(&dir.join("them.wav"), &[5, 0, 6, 0, 7, 0]);
    start_up(&core, true).await;
    let audio = core.meeting_audio(&m.id).unwrap();
    assert_eq!(audio.state, "kept", "{audio:?}");
    assert!((audio.duration_s - 3.0 / 16_000.0).abs() < 1e-9);
    core.delete_meeting(&m.id).unwrap();
}
