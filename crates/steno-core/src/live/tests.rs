use super::post_meeting::{assign_speakers_on, reconcile_with_live, retranscribe_items};
use super::*;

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

/// With a 0-day retention, a confidential meeting has nothing left to process once it ends: its
/// recording goes at once. Another meeting keeps it for its summary.
#[tokio::test]
async fn ended_confidential_meeting_deletes_its_audio() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut secret = test_meeting(&format!("confidential-{}", uuid::Uuid::new_v4()));
    secret.confidential = true;
    let summarized = test_meeting(&format!("summarized-{}", uuid::Uuid::new_v4()));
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
    assert!(core.db().has_job("report", &summarized.id, &["pending"]).unwrap());
    assert!(dirs[1].exists(), "the summary still has to come");
    std::fs::remove_dir_all(&dirs[1]).unwrap();
}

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
    core.db().enqueue_job("correlate", Some(&started.id), &serde_json::json!({})).unwrap();

    let mut events = core.subscribe();
    session.on_event(SidecarEvent::Call { active: true, app, title: Some("Point RH | Synthetic call".into()) }).await;
    let m = core.db().get_meeting(&started.id).unwrap().unwrap();
    assert_eq!(m.title.as_deref(), Some("Point RH | Synthetic call"));
    assert!(m.confidential);
    assert!(core.db().has_job("correlate", &started.id, &["cancelled"]).unwrap());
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
        core.db().enqueue_job("report", Some(&m.id), &serde_json::json!({})).unwrap();
        core.rename_meeting(&m.id, "Synthetic review").unwrap();
        assert!(!core.db().get_meeting(&m.id).unwrap().unwrap().confidential, "{}", m.id);
        core.rename_meeting(&m.id, "Bilan Rh Nova").unwrap();
        assert!(core.db().get_meeting(&m.id).unwrap().unwrap().confidential, "{}", m.id);
        assert!(core.db().has_job("report", &m.id, &["cancelled"]).unwrap(), "{}", m.id);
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

/// A meeting left live by a crash or a forced quit ends with its last sentence, not at the
/// next start (#409).
#[tokio::test]
async fn stale_meeting_ends_at_its_last_sentence() {
    let core = crate::core::Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut m = test_meeting("m1");
    m.started_at = "2026-11-26T10:00:00+01:00".into();
    core.db().insert_meeting(&m).unwrap();
    for ts in ["2026-11-26T10:05:00+01:00", "2026-11-26T10:10:00+01:00"] {
        core.db()
            .insert_segment(&NewSegment {
                meeting_id: "m1".into(),
                ts: ts.into(),
                t0: None,
                t1: None,
                channel: "me".into(),
                speaker: "me".into(),
                text: "Synthetic sentence".into(),
                private: false,
                is_echo: false,
            })
            .unwrap();
    }
    let h = spawn(core.inner.clone(), true);
    tokio::time::sleep(Duration::from_millis(300)).await;
    h.send(LiveCmd::Shutdown);
    let m = core.db().get_meeting("m1").unwrap().unwrap();
    assert_eq!((m.status.as_str(), m.ended_at.as_deref()), ("ended", Some("2026-11-26T10:10:00+01:00")));
}

#[test]
fn stale_meeting_end_falls_back_to_the_start() {
    use super::session::stale_meeting_end;
    let start = "2026-11-26T10:00:00+01:00";
    assert_eq!(stale_meeting_end(start, None), start, "nothing transcribed");
    assert_eq!(stale_meeting_end(start, Some("2026-11-26T08:59:00+00:00".into())), start, "before the start");
    assert_eq!(stale_meeting_end(start, Some("not a date".into())), start);
    // Another offset, same instant order.
    assert_eq!(stale_meeting_end(start, Some("2026-11-26T09:30:00+00:00".into())), "2026-11-26T09:30:00+00:00");
}
