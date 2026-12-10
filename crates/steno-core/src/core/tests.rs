use super::agent_run::is_publish_request;
use super::*;
use crate::agents::fake::{Behaviour, FakeAgent, FakeRun};
use crate::agents::{AgentError, RunRequest, SessionMode, ToolAccess};
use crate::now_iso;

#[test]
fn ui_error_text_is_cut_at_a_char_boundary() {
    assert_eq!(ui_error_text("short"), "short");
    let exact = "é".repeat(UI_ERROR_MAX_CHARS);
    assert_eq!(ui_error_text(&exact), exact);
    // Two-byte and four-byte characters: a byte-index cut would land inside one and panic.
    let long = format!("{}🎙️ tail", "é".repeat(UI_ERROR_MAX_CHARS - 1));
    let cut = ui_error_text(&long);
    assert_eq!(cut.chars().count(), UI_ERROR_MAX_CHARS);
    assert!(cut.ends_with('🎙'));
}

/// Records the fields of every event as the subscriber receives them.
struct FieldRecorder(Arc<Mutex<Vec<(String, String)>>>);

impl tracing::field::Visit for FieldRecorder {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.lock().unwrap().push((field.name().to_string(), format!("{value:?}")));
    }
}

/// Test subscriber that records the fields of every event as `(name, Debug of the value)`; the
/// text of a message is recorded under `message`.
pub(crate) struct Recorder(pub(crate) Arc<Mutex<Vec<(String, String)>>>);

impl tracing::Subscriber for Recorder {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        event.record(&mut FieldRecorder(self.0.clone()));
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[test]
fn ui_error_control_characters_are_escaped_in_the_log() {
    let fields = Arc::new(Mutex::new(vec![]));
    tracing::subscriber::with_default(Recorder(fields.clone()), || {
        log_ui_error("boom\n2026-11-29T10:00:00Z  INFO forged line\r\x1b[2J");
    });
    let fields = fields.lock().unwrap();
    let text = &fields.iter().find(|(name, _)| name == "text").expect("text field").1;
    assert_eq!(text, r#""boom\n2026-11-29T10:00:00Z  INFO forged line\r\u{1b}[2J""#);
    assert!(!text.contains(['\n', '\r', '\x1b']));
}

/// Why an agent is not usable (not found, its `--version` failed) is shown in the settings'
/// language, like the other errors.
#[tokio::test]
async fn agent_detection_errors_follow_the_language() {
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut s = core.settings();
    s.agent.custom_command = "/nonexistent-demo/agent --prompt {prompt}".into();
    s.profile.language = "fr".into();
    core.save_settings(s.clone()).unwrap();
    let custom = |agents: Vec<agents::AgentInfo>| agents.into_iter().find(|a| a.id == "custom").unwrap().error;
    // Windows: the custom command (run through `sh -c`) is not offered, and says so.
    let (fr, en) = if cfg!(windows) {
        (
            "la commande personnalisée n'est pas disponible sous Windows (elle passe par sh -c) : choisissez un autre agent dans Réglages → Agent IA",
            "the custom command is not available on Windows (it runs through sh -c): choose another agent in Settings → AI agent",
        )
    } else {
        ("« /nonexistent-demo/agent » introuvable", "“/nonexistent-demo/agent” not found")
    };
    assert_eq!(custom(core.detect_agents().await).as_deref(), Some(fr));
    s.profile.language = "en".into();
    core.save_settings(s).unwrap();
    assert_eq!(custom(core.detect_agents().await).as_deref(), Some(en));
}

/// Quitting waits for the background loops to stop and for work still in flight when the
/// shutdown is signalled, up to the deadline.
#[tokio::test]
async fn shutdown_and_wait_drains_in_flight_work() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::new(Db::open(&dir.path().join("steno.db")).unwrap(), Default::default()).unwrap();
    core.start_background();
    let (saw_shutdown, shutdown_seen) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let inner = core.inner.clone();
    core.inner.tasks.spawn(async move {
        inner.shutdown.cancelled().await;
        saw_shutdown.send(()).unwrap();
        released.await.unwrap();
        inner.db.set_runtime("drain_test", "written").unwrap();
    });
    let c = core.clone();
    let waiting = tokio::spawn(async move { c.shutdown_and_wait(Duration::from_secs(10)).await });
    shutdown_seen.await.unwrap();
    assert!(!waiting.is_finished(), "the in-flight task is still running");
    release.send(()).unwrap();
    assert!(waiting.await.unwrap(), "everything ended before the deadline");
    assert_eq!(core.db().get_runtime("drain_test").unwrap().map(|(v, _)| v).as_deref(), Some("written"));
    assert!(core.inner.tasks.is_empty());

    let stuck = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    stuck.inner.tasks.spawn(std::future::pending::<()>());
    assert!(!stuck.shutdown_and_wait(Duration::from_millis(50)).await, "work still running at the deadline");
}

/// `steno serve` started while the app records: the meeting still marked live is not
/// closed under the app's feet; after a crash (no other process), it is.
#[tokio::test]
async fn live_meeting_closed_only_without_another_process() {
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    core.db()
        .insert_meeting(&Meeting {
            id: "m1".into(),
            title: Some("Point Nova".into()),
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
        })
        .unwrap();
    // No fixed sleep (#207): the session reads its first command only once its start-up,
    // recovery included, is over. A `Stop` outside a meeting answers at once: its reply marks
    // the end of the start-up, however slow the runner.
    let started_up = async |h: &LiveHandle| {
        let (reply, done) = tokio::sync::oneshot::channel();
        assert!(h.send(LiveCmd::Stop { reply }));
        tokio::time::timeout(Duration::from_secs(10), done).await.expect("start-up over").unwrap().unwrap();
    };
    // Each session has ended before the next one starts on the same core.
    let shut_down = async |h: LiveHandle| {
        h.send(LiveCmd::Shutdown);
        core.inner.tasks.close();
        tokio::time::timeout(Duration::from_secs(10), core.inner.tasks.wait()).await.expect("session ended");
        core.inner.tasks.reopen();
    };
    let h = crate::live::spawn(core.inner.clone(), false);
    started_up(&h).await;
    assert!(core.db().live_meeting().unwrap().is_some(), "kept: another process owns it");
    shut_down(h).await;
    assert!(core.db().live_meeting().unwrap().is_some(), "kept after the session ended");
    let h = crate::live::spawn(core.inner.clone(), true);
    started_up(&h).await;
    assert!(core.db().live_meeting().unwrap().is_none(), "closed after a crash");
    shut_down(h).await;
}

/// `steno ask "annule"` / `"arrête l'écoute"` while the app runs: the CLI queues the
/// command and the app runs it, where the agents' cancellation tokens and the live
/// session are.
#[tokio::test]
async fn control_commands_from_another_process_are_forwarded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("steno.db");
    let app = Core::new(Db::open(&path).unwrap(), Default::default()).unwrap();
    let cli = Core::new(Db::open(&path).unwrap(), Default::default()).unwrap();
    // Without the app, the CLI runs the command itself.
    let r = cli.ask_history("arrête l'écoute", "cli").unwrap();
    assert_eq!((r.intent.as_str(), r.status.as_str()), ("stop", "done"));
    // A search the app is running.
    let search = create_request(&app.inner, None, "ui", Intent::Search, "Où en est Nova ?", None, &[]).unwrap();
    let token = CancellationToken::new();
    app.inner.cancels.lock().unwrap().insert(search.id.clone(), token.clone());
    app.db().set_runtime("app_heartbeat", "1").unwrap();
    let cancel = cli.ask_history("annule", "cli").unwrap();
    assert_eq!((cancel.intent.as_str(), cancel.status.as_str()), ("cancel", "queued"), "handed over to the app");
    assert!(!token.is_cancelled());
    let job = app.db().claim_job(&[JobKind::Control]).unwrap().expect("control job");
    crate::jobs::execute(&app.inner, job).await;
    assert!(token.is_cancelled(), "the app cancelled its running agent");
    assert_eq!(app.db().get_request(&search.id).unwrap().unwrap().status, "cancelled");
    let cancel = app.db().get_request(&cancel.id).unwrap().unwrap();
    assert_eq!(cancel.status, "done");
    assert!(cancel.summary.unwrap().contains("Où en est Nova"));
}

/// `steno settings import` while the app runs: the app picks the new settings up instead
/// of overwriting them on its next save.
#[tokio::test]
async fn settings_saved_by_another_process_are_reloaded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("steno.db");
    let app = Core::new(Db::open(&path).unwrap(), Default::default()).unwrap();
    let cli = Core::new(Db::open(&path).unwrap(), Default::default()).unwrap();
    assert!(!app.inner.reload_settings_if_changed().unwrap());
    let mut rx = app.subscribe();
    let mut s = cli.settings();
    s.voice.wake_word = "Greffier".into();
    cli.save_settings(s).unwrap();
    assert!(app.inner.reload_settings_if_changed().unwrap());
    assert_eq!(app.settings().voice.wake_word, "Greffier");
    assert!(matches!(rx.try_recv(), Ok(CoreEvent::SettingsChanged(_))));
    assert!(!app.inner.reload_settings_if_changed().unwrap(), "only once");
    assert!(!cli.inner.reload_settings_if_changed().unwrap(), "its own save");
}

/// The app's own save and import emit `SettingsChanged` too: its global shortcuts and theme
/// follow that event only, whichever process saved the settings.
#[tokio::test]
async fn own_save_and_import_emit_settings_changed() {
    let dir = tempfile::tempdir().unwrap();
    let app = Core::new(Db::open(&dir.path().join("steno.db")).unwrap(), Default::default()).unwrap();
    let mut rx = app.subscribe();
    let mut s = app.settings();
    s.audio.shortcuts.toggle = "Ctrl+Alt+L".into();
    s.profile.theme = "dark".into();
    app.save_settings(s).unwrap();
    match rx.try_recv() {
        Ok(CoreEvent::SettingsChanged(s)) => assert_eq!((&*s.audio.shortcuts.toggle, &*s.profile.theme), ("Ctrl+Alt+L", "dark")),
        other => panic!("expected SettingsChanged after a save, got {other:?}"),
    }
    app.import_settings("[voice]\nwake_word = \"Greffier\"\n").unwrap();
    match rx.try_recv() {
        Ok(CoreEvent::SettingsChanged(s)) => assert_eq!(s.voice.wake_word, "Greffier"),
        other => panic!("expected SettingsChanged after an import, got {other:?}"),
    }
}

/// `steno serve` or `steno daemon` started while the app runs: the app owns the heartbeat, so
/// the new core neither puts the app's running job back in the queue nor claims new jobs, until
/// it takes the heartbeat over.
#[tokio::test]
async fn a_second_core_leaves_the_job_queue_to_the_heartbeat_owner() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::new(Db::open(&dir.path().join("steno.db")).unwrap(), Default::default()).unwrap();
    let db = core.db();
    let running = db.enqueue_job(JobKind::Export, Some("m-elsewhere"), &serde_json::json!({})).unwrap();
    assert_eq!(db.claim_job(&[JobKind::Export]).unwrap().map(|j| j.id), Some(running), "claimed by the app");
    let pending = db.enqueue_job(JobKind::Export, Some("m-later"), &serde_json::json!({})).unwrap();
    db.set_runtime("app_heartbeat", "1").unwrap();
    core.start_background();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let job = |id| db.get_job(id).unwrap().unwrap();
    assert_eq!((job(running).status.as_str(), job(running).attempts), ("running", 1), "left to the app");
    assert_eq!((job(pending).status.as_str(), job(pending).attempts), ("pending", 0), "not claimed");
    assert_eq!(db.get_runtime("app_heartbeat").unwrap().unwrap().0, "1", "the app keeps its heartbeat");

    // The app stopped without finishing its job: its heartbeat goes stale and this core takes
    // it over (what the heartbeat task does every 5 s), then recovers and runs both jobs.
    db.with(|c| c.execute("UPDATE runtime SET updated_at='1970-01-01T00:00:00+00:00' WHERE key='app_heartbeat'", [])).unwrap();
    assert!(db.beat_heartbeat(std::process::id()).unwrap());
    core.inner.set_heartbeat_owner(true);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while job(running).status != "done" || job(pending).status != "done" {
        assert!(tokio::time::Instant::now() < deadline, "jobs not run after the takeover");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!((job(running).attempts, job(pending).attempts), (2, 1), "each run once by this core");
    assert!(core.shutdown_and_wait(Duration::from_secs(10)).await);
}

/// A confidential meeting left `live`: closing it queues no job.
#[cfg(unix)]
fn leave_a_meeting_live(db: &Db) {
    db.insert_meeting(&Meeting {
        id: "m-crash".into(),
        title: Some("Point Nova".into()),
        title_source: Some("user".into()),
        started_at: now_iso(),
        ended_at: None,
        status: "live".into(),
        confidential: true,
        agent_provider: None,
        agent_session_id: None,
        correlation: None,
        call_app: None,
        project_id: None,
    })
    .unwrap();
}

#[cfg(unix)]
async fn meeting_closed(db: &Db) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while db.live_meeting().unwrap().is_some() {
        assert!(tokio::time::Instant::now() < deadline, "the meeting stays live");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The app crashes and is restarted within 15 s: the dead process's heartbeat is recent, but
/// its meeting is closed at once (#880).
#[cfg(unix)]
#[tokio::test]
async fn a_restart_right_after_a_crash_closes_the_meeting_left_live() {
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let db = core.db();
    leave_a_meeting_live(db);
    let mut dead = std::process::Command::new("true").spawn().unwrap();
    let pid = dead.id();
    dead.wait().unwrap();
    db.set_runtime("app_heartbeat", &pid.to_string()).unwrap();
    core.start_background();
    meeting_closed(db).await;
    assert!(core.shutdown_and_wait(Duration::from_secs(10)).await);
}

/// The heartbeat's owner is still there when this core starts, and goes away later: its meeting
/// is closed once its process is gone, never while it exists, even with a stale heartbeat (a
/// computer waking up, a stalled process).
#[cfg(unix)]
#[tokio::test]
async fn a_takeover_closes_the_meeting_only_once_its_process_is_gone() {
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let db = core.db();
    leave_a_meeting_live(db);
    let mut other = std::process::Command::new("sleep").arg("60").spawn().unwrap();
    db.set_runtime("app_heartbeat", &other.id().to_string()).unwrap();
    core.start_background();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(db.live_meeting().unwrap().is_some(), "the other process owns it");

    db.with(|c| c.execute("UPDATE runtime SET updated_at='1970-01-01T00:00:00+00:00' WHERE key='app_heartbeat'", [])).unwrap();
    let own = std::process::id().to_string();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while db.get_runtime("app_heartbeat").unwrap().unwrap().0 != own {
        assert!(tokio::time::Instant::now() < deadline, "heartbeat not taken over");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(db.live_meeting().unwrap().is_some(), "its process still exists");

    other.kill().unwrap();
    other.wait().unwrap();
    meeting_closed(db).await;
    assert!(core.shutdown_and_wait(Duration::from_secs(10)).await);
}

#[test]
fn refus_de_publication() {
    assert!(is_publish_request("Poste ça sur Slack"));
    assert!(is_publish_request("crée le ticket pour ce bug"));
    assert!(is_publish_request("envoie le récap par mail à Paul"));
    assert!(!is_publish_request("rédige un brouillon de message Slack"));
    assert!(!is_publish_request("qui a créé le ticket APP-1234 ?"));
    assert!(!is_publish_request("les erreurs de ms-booking depuis hier"));
}

#[test]
fn refuses_english_publish_requests() {
    assert!(is_publish_request("Post this on Slack"));
    assert!(is_publish_request("Send an email to the team"));
    assert!(is_publish_request("please create a ticket for this bug"));
    assert!(is_publish_request("Can you please share the recap with the team?"));
    assert!(is_publish_request("could you close APP-1234"));
    assert!(is_publish_request("the recap, by email to Paul"));
    assert!(is_publish_request("merge the fix branch"));
    assert!(!is_publish_request("draft a Slack message for the team"));
    assert!(!is_publish_request("who created ticket APP-1234?"));
    assert!(!is_publish_request("open issues on the booking service"));
    assert!(!is_publish_request("merge requests opened since yesterday"));
    assert!(!is_publish_request("post mortem of last week's outage"));
    assert!(!is_publish_request("what did Paul post on Slack yesterday?"));
    // French words that look like English verbs stay allowed.
    assert!(!is_publish_request("comment marche le déploiement ?"));
}

/// Regression: "Install" from a synchronous command (the app's main thread, without an async
/// runtime) stopped the app (`tokio::spawn` panic). The core must refuse cleanly.
#[test]
fn install_outside_the_async_runtime_does_not_panic() {
    let c = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    c.inner.update.lock().unwrap().available = true;
    c.inner.update.lock().unwrap().latest = Some("99.0.0".into());
    let c2 = c.clone();
    let res = std::thread::spawn(move || c2.install_update(false)).join().expect("no panic");
    assert!(res.unwrap_err().to_string().contains("hors du moteur asynchrone"));
    c.shutdown();
}

/// The sidecar process ends: its event stream closes, the pending requests fail at once and the
/// sidecar is reported in error (a restart is scheduled).
#[cfg(unix)]
#[tokio::test]
async fn sidecar_exit_fails_pending_requests() {
    // Reads the first command (`watch`), then exits a moment later without answering.
    let sidecar = SidecarSpec { program: "sh".into(), args: vec!["-c".into(), "read -r _; sleep 1".into()] };
    let core = Core::new(Db::open_in_memory().unwrap(), CoreOptions { sidecar: Some(sidecar), ..Default::default() }).unwrap();
    let h = crate::live::spawn(core.inner.clone(), false);
    *core.inner.live.lock().unwrap() = Some(h);
    let err = tokio::time::timeout(Duration::from_secs(10), core.wake_test_record(5)).await.expect("the waiter got an answer").unwrap_err();
    assert_eq!(err.to_string(), "le sidecar audio s'est arrêté");
    assert_eq!(core.live_state().sidecar, "error");
    core.shutdown();
}

/// `steno-app --toggle` on a cold start waits for the live session: it is not started until
/// the background tasks give it a handle.
#[tokio::test]
async fn live_session_started_once_the_background_tasks_run() {
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    assert!(!core.live_session_started());
    let h = crate::live::spawn(core.inner.clone(), false);
    *core.inner.live.lock().unwrap() = Some(h);
    assert!(core.live_session_started());
    core.shutdown();
}

/// The model and the reasoning level of an agent test go to a command line: an invalid one is
/// refused before any agent is looked up or started.
#[tokio::test]
async fn agent_test_refuses_invalid_model_and_reasoning_level() {
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    for model in ["--include-directories=/etc", "-m", "--attach=http://example.test", "gpt 5", "gpt-5\n--yolo"] {
        let err = core.test_agent_with("no-such-agent", Some(model.into()), None).await.unwrap_err().to_string();
        assert!(err.starts_with("modèle invalide"), "{model:?}: {err}");
        assert!(!err.contains('\n'), "{err:?}");
    }
    let too_long = "m".repeat(129);
    assert!(core.test_agent_with("no-such-agent", Some(too_long), None).await.unwrap_err().to_string().starts_with("modèle invalide"));
    for effort in ["--yolo", "high low", "x\"y"] {
        let err = core.test_agent_with("no-such-agent", Some("gpt-5.4".into()), Some(effort.into())).await.unwrap_err().to_string();
        assert!(err.starts_with("niveau de réflexion invalide"), "{effort:?}: {err}");
    }
    // Valid or blank values go on to the agent lookup.
    for (model, effort) in [(Some("claude-opus-4-6"), Some(" HIGH ")), (Some("  "), None), (None, Some(""))] {
        let err = core.test_agent_with("no-such-agent", model.map(String::from), effort.map(String::from)).await.unwrap_err();
        assert_eq!(err.to_string(), "agent inconnu");
    }
}

/// A team settings import that is refused (too large, a newer format) changes nothing; an accepted
/// one never stores the format version.
#[test]
fn a_refused_settings_import_changes_nothing() {
    const SECTIONS: [&str; 8] = ["agent", "voice", "audio", "correlation", "privacy", "profile", "report", "updates"];
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut s = core.settings();
    s.voice.wake_word = "Greffier".into();
    core.save_settings(s).unwrap();
    let stored = |core: &Core| SECTIONS.map(|s| core.db().get_setting(s).unwrap());
    let (before, rows) = (core.settings(), stored(&core));
    let max = crate::settings::MAX_TEAM_TOML_BYTES;
    let too_large = format!("[voice]\nwake_word = \"Jarvis\"\n#{}", "x".repeat(max));
    assert_eq!(core.import_settings(&too_large).unwrap_err().to_string(), "réglages trop volumineux (plus de 1 Mo)");
    let newer = "steno_format = 2\n[voice]\nwake_word = \"Jarvis\"\n";
    assert_eq!(
        core.import_settings(newer).unwrap_err().to_string(),
        "ce fichier vient d'une version plus récente de Sténo : mettez Sténo à jour"
    );
    assert_eq!((core.settings(), stored(&core)), (before, rows), "nothing changed");

    // Accepted: without a version (an older export), and an export of this version.
    assert_eq!(core.import_settings("[voice]\nwake_word = \"Jarvis\"\n").unwrap().voice.wake_word, "Jarvis");
    let export = core.export_settings().unwrap();
    assert!(export.contains("\nsteno_format = 1\n"), "{export}");
    assert_eq!(core.import_settings(&export.replace("Jarvis", "Vigie")).unwrap().voice.wake_word, "Vigie");
    for (section, row) in SECTIONS.iter().zip(stored(&core)) {
        assert!(!row.unwrap_or_default().contains("steno_format"), "{section}: the format version is never stored");
    }
}

const EXPIRED: &str = "expired-sid";

/// A live meeting of project Nova, whose agent session was saved by an earlier question and has
/// since been purged by the agent CLI. Nova also holds a past meeting, `rh`, with a summary.
fn core_with_expired_session(deaf: bool) -> (Core, FakeAgent) {
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut s = core.settings();
    s.profile.language = "fr".into();
    core.save_settings(s).unwrap();
    let agent = if deaf { FakeAgent::install_deaf(&core) } else { FakeAgent::install(&core) };
    let db = core.db();
    let p = core.create_project("Nova").unwrap().project.id;
    let meeting = |id: &str, status: &str| Meeting {
        id: id.into(),
        title: Some(format!("Point {id}")),
        title_source: Some("user".into()),
        started_at: now_iso(),
        ended_at: None,
        status: status.into(),
        confidential: false,
        agent_provider: None,
        agent_session_id: None,
        correlation: None,
        call_app: None,
        project_id: Some(p),
    };
    db.insert_meeting(&meeting("rh", "done")).unwrap();
    db.save_report("rh", "# Point rh\n\n## En bref\nRevoir le verrou de créneau\n", None, None, false).unwrap();
    db.insert_meeting(&meeting("now", "live")).unwrap();
    db.set_agent_session("now", &RunScope::default(), "fake", EXPIRED).unwrap();
    (core, agent)
}

fn session_not_found() -> AgentError {
    AgentError::SessionNotFound { message: format!("No conversation found with session ID: {EXPIRED}") }
}

fn saved_session(core: &Core) -> Option<String> {
    core.db().get_meeting("now").unwrap().unwrap().agent_session_id
}

/// Runs every queued job, in the background.
fn run_jobs(core: &Core) -> tokio::task::JoinHandle<usize> {
    let core = core.clone();
    tokio::spawn(async move { core.run_pending_jobs().await.unwrap() })
}

async fn ended(jobs: tokio::task::JoinHandle<usize>) -> usize {
    tokio::time::timeout(Duration::from_secs(10), jobs).await.expect("the jobs never ended").unwrap()
}

/// The first run resumes the purged session and fails as the agent CLI reports it. The next one,
/// returned, is the same request in a new session.
async fn session_expires(agent: &mut FakeAgent) -> FakeRun {
    let first = agent.run().await;
    assert_eq!(first.req.session, SessionMode::Resume(EXPIRED.into()));
    let sent = first.req.clone();
    first.fail(session_not_found());
    let retry = agent.run().await;
    assert!(matches!(&retry.req.session, SessionMode::New(id) if !id.is_empty() && id != EXPIRED), "{:?}", retry.req.session);
    assert_ne!(retry.req.run_id, sent.run_id, "its own temporary files");
    let same = RunRequest { session: sent.session.clone(), run_id: sent.run_id.clone(), ..retry.req.clone() };
    assert_eq!(format!("{same:?}"), format!("{sent:?}"), "the same question, sources and limits");
    retry
}

/// The agent CLI purged the session a live meeting resumes: the question is asked again once, in a
/// new session that the meeting keeps, and nobody has to ask it again out loud.
#[tokio::test]
async fn expired_meeting_session_retries_once_with_a_new_session() {
    let (core, mut agent) = core_with_expired_session(false);
    let r = core.ask("où est le verrou de créneau ?", Some("now"), "voice").unwrap();
    let mut events = core.subscribe();
    let jobs = run_jobs(&core);
    let retry = session_expires(&mut agent).await;
    let SessionMode::New(new_id) = retry.req.session.clone() else { unreachable!() };
    retry.answer("TL;DR: Le verrou est dans lock.rs");
    assert_eq!(ended(jobs).await, 1);

    assert_eq!(agent.pending(), 0, "asked again only once");
    let r = core.db().get_request(&r.id).unwrap().unwrap();
    assert_eq!((r.status.as_str(), r.summary.as_deref(), r.error), ("done", Some("Le verrou est dans lock.rs"), None));
    let notified: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|e| match e {
            CoreEvent::Notify { title, .. } => Some(title),
            _ => None,
        })
        .collect();
    assert_eq!(notified, ["✅ Sténo"], "answered, never reported as failed");
    assert_eq!(saved_session(&core), Some(new_id), "the next question resumes the new session");
}

/// An agent CLI that chooses its own session ids (Codex, OpenCode…): the meeting keeps the one it
/// reported for the retry.
#[tokio::test]
async fn expired_meeting_session_saves_adapter_returned_session_id() {
    let (core, mut agent) = core_with_expired_session(false);
    let r = core.ask("où est le verrou de créneau ?", Some("now"), "voice").unwrap();
    let jobs = run_jobs(&core);
    session_expires(&mut agent).await.answer_with_session("TL;DR: OK", "cli-new-thread-42");
    ended(jobs).await;
    assert_eq!(core.db().get_request(&r.id).unwrap().unwrap().status, "done");
    assert_eq!(saved_session(&core).as_deref(), Some("cli-new-thread-42"));
}

/// What a run gives goes through the agent output contract (docs/contracts.md §9) before it is
/// saved: the answer loses its control characters, and a session id that could be read as an
/// option on the agent's command line is neither saved nor resumed.
#[tokio::test]
async fn agent_output_is_checked_before_it_is_saved_or_resumed() {
    let (core, mut agent) = core_with_expired_session(false);
    core.db().set_agent_session("now", &RunScope::default(), "fake", "--dangerously-skip-permissions").unwrap();
    let r = core.ask("où est le verrou de créneau ?", Some("now"), "voice").unwrap();
    let jobs = run_jobs(&core);
    let run = agent.run().await;
    let SessionMode::New(new_id) = run.req.session.clone() else { panic!("never resumed: {:?}", run.req.session) };
    run.answer_with_session("TL;DR: Le verrou\u{1b}[2J est dans lock.rs\r\n\0", "--resume\nx");
    ended(jobs).await;
    let r = core.db().get_request(&r.id).unwrap().unwrap();
    assert_eq!(r.status, "done");
    assert_eq!(r.answer_md.as_deref(), Some("TL;DR: Le verrou[2J est dans lock.rs\n"));
    assert_eq!(saved_session(&core), Some(new_id), "the id the run was started with, not the one reported");
}

/// The retry fails too: the request fails, nothing is asked a third time, and the purged session
/// is not resumed again.
#[tokio::test]
async fn expired_meeting_session_fails_if_retry_also_fails() {
    for second in [AgentError::Exited { agent: "Fake", code: Some(1), output: "boom".into() }, session_not_found()] {
        let (core, mut agent) = core_with_expired_session(false);
        let r = core.ask("où est le verrou de créneau ?", Some("now"), "voice").unwrap();
        let jobs = run_jobs(&core);
        session_expires(&mut agent).await.fail(second.clone());
        ended(jobs).await;
        assert_eq!(agent.pending(), 0, "{second:?}: asked again only once");
        assert_eq!(core.db().get_request(&r.id).unwrap().unwrap().status, "error", "{second:?}");
        assert_eq!(saved_session(&core), None, "{second:?}");
    }
}

/// What a user does to a live question (its id) or to what it reads.
type Stop = fn(&Core, &str);

/// Withdrawals of what a live question reads.
const WITHDRAWALS: [(&str, Stop); 2] = [
    ("its meeting made confidential", |core, _| core.set_confidential("now", true).unwrap()),
    ("another meeting of its project made confidential", |core, _| core.set_confidential("rh", true).unwrap()),
];

/// The same withdrawals committed by another process (the `steno` CLI): nothing stops the run in
/// flight, the check before the retry sees them.
const WITHDRAWN_ELSEWHERE: [(&str, Stop); 2] = [
    ("its meeting made confidential elsewhere", |core, _| core.db().set_confidential("now", true).unwrap()),
    ("another meeting of its project made confidential elsewhere", |core, _| core.db().set_confidential("rh", true).unwrap()),
];

/// What stops a live question while it resumes the purged session (its meeting made confidential,
/// another meeting of its project withdrawn, here or elsewhere, a cancellation, the app quitting)
/// also stops it from being asked again.
#[tokio::test]
async fn expired_meeting_session_does_not_retry_after_withdrawal_or_cancellation() {
    let cancelled: [(&str, Stop); 2] =
        [("cancelled", |core, request| core.cancel_request(request).unwrap()), ("the app quitting", |core, _| core.shutdown())];
    for (how, stop) in WITHDRAWALS.into_iter().chain(WITHDRAWN_ELSEWHERE).chain(cancelled) {
        let (core, mut agent) = core_with_expired_session(true);
        let r = core.ask("où est le verrou de créneau ?", Some("now"), "voice").unwrap();
        let jobs = run_jobs(&core);
        let first = agent.run().await;
        assert_eq!(first.req.session, SessionMode::Resume(EXPIRED.into()), "{how}");
        stop(&core, &r.id);
        first.fail(session_not_found());
        ended(jobs).await;
        assert_eq!(agent.pending(), 0, "{how}: not asked again");
        let r = core.db().get_request(&r.id).unwrap().unwrap();
        assert_eq!((r.status.as_str(), r.answer_md), ("cancelled", None), "{how}");
        assert_eq!(saved_session(&core), None, "{how}");
        assert!(core.inner.cancels.lock().unwrap().is_empty(), "{how}");
    }
}

/// Withdrawn while the question is asked again: the answer is dropped and no session is kept.
#[tokio::test]
async fn expired_meeting_session_retry_withdrawn_while_running_is_dropped() {
    for (how, withdraw) in WITHDRAWALS {
        let (core, mut agent) = core_with_expired_session(true);
        let r = core.ask("où est le verrou de créneau ?", Some("now"), "voice").unwrap();
        let jobs = run_jobs(&core);
        let retry = session_expires(&mut agent).await;
        withdraw(&core, &r.id);
        retry.answer("TL;DR: Le verrou est dans lock.rs");
        ended(jobs).await;
        assert_eq!(agent.pending(), 0, "{how}");
        let r = core.db().get_request(&r.id).unwrap().unwrap();
        assert_eq!((r.status.as_str(), r.answer_md), ("cancelled", None), "{how}");
        assert_eq!(saved_session(&core), None, "{how}");
    }
}

/// The settings changed while the purged session was being resumed: the question is not asked
/// again of an agent the user no longer picked, nor sent anywhere once the local AI is the main
/// engine.
#[tokio::test]
async fn expired_meeting_session_retry_follows_the_settings() {
    for local in [false, true] {
        let (core, mut agent) = core_with_expired_session(false);
        let mut other = FakeAgent::new(Behaviour { deaf: false, resume: true });
        let r = core.ask("où est le verrou de créneau ?", Some("now"), "voice").unwrap();
        let jobs = run_jobs(&core);
        let first = agent.run().await;
        let mut s = core.settings();
        s.agent.provider = if local { "local".into() } else { other.id.clone() };
        core.save_settings(s).unwrap();
        first.fail(session_not_found());
        ended(jobs).await;
        assert_eq!((agent.pending(), other.pending()), (0, 0), "local = {local}: not asked again");
        let r = core.db().get_request(&r.id).unwrap().unwrap();
        assert_eq!((r.status.as_str(), r.answer_md), (if local { "error" } else { "cancelled" }, None), "local = {local}");
        assert_eq!(saved_session(&core), None, "local = {local}");
    }
}

/// Settings changed while the purged session was being resumed: the retry, a new agent process,
/// runs with the model, reasoning level, limits and API key choice of now. It reads no source the
/// user unchecked meanwhile, nor one added since: its prompt names those of the first run.
#[tokio::test]
async fn expired_meeting_session_retry_uses_the_settings_of_now() {
    let (core, mut agent) = core_with_expired_session(false);
    let db = core.db();
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let repo = |i: usize, label: &str| db.add_repo(&dirs[i].path().display().to_string(), label).unwrap();
    let (kept, unchecked) = (repo(0, "alpha"), repo(1, "beta"));
    let connectors = |names: &[&str]| names.iter().map(|n| (n.to_string(), "connected".to_string())).collect::<Vec<_>>();
    db.sync_connectors("fake", &connectors(&["tickets", "wiki"]), true).unwrap();
    for c in db.list_connectors(Some("fake")).unwrap() {
        db.update_connector(c.id, true, false).unwrap();
    }
    let mut s = core.settings();
    s.agent.tiers.search.model = "model-a".into();
    s.agent.allow_api_key = true;
    core.save_settings(s).unwrap();
    let r = core.ask("où est le verrou de créneau ?", Some("now"), "voice").unwrap();
    let jobs = run_jobs(&core);
    let first = agent.run().await;
    let path = |r: &Repo| PathBuf::from(&r.path);
    assert_eq!((first.req.model.as_deref(), first.req.effort.as_deref(), first.req.allow_api_key), (Some("model-a"), None, true));
    assert_eq!(first.req.repos, [path(&kept), path(&unchecked)]);
    assert!(first.req.exclude_globs.is_empty());
    assert_eq!(first.req.tools, ToolAccess::ReadOnly { connectors: vec!["tickets".into(), "wiki".into()] });
    let (first_skills, first_timeout) = (first.req.skills, first.req.timeout);

    let mut s = core.settings();
    s.agent.tiers.search.model = "model-b".into();
    s.agent.tiers.search.effort = "high".into();
    s.agent.allow_api_key = false;
    s.agent.use_skills = !s.agent.use_skills;
    s.agent.timeouts_s.search += 60;
    core.save_settings(s).unwrap();
    db.update_repo(&Repo { exclude_globs: "secrets/**".into(), ..kept.clone() }).unwrap();
    db.update_repo(&Repo { use_live: false, ..unchecked }).unwrap();
    repo(2, "gamma");
    db.sync_connectors("fake", &connectors(&["docs", "tickets", "wiki"]), true).unwrap();
    for c in db.list_connectors(Some("fake")).unwrap() {
        db.update_connector(c.id, c.name != "wiki", false).unwrap();
    }
    first.fail(session_not_found());

    let retry = agent.run().await;
    assert!(matches!(retry.req.session, SessionMode::New(_)), "{:?}", retry.req.session);
    assert_eq!((retry.req.model.as_deref(), retry.req.effort.as_deref(), retry.req.allow_api_key), (Some("model-b"), Some("high"), false));
    assert_eq!((retry.req.skills, retry.req.timeout), (!first_skills, core.settings().agent.timeout_for(Tier::Search)));
    assert_ne!(retry.req.timeout, first_timeout);
    assert_eq!(retry.req.repos, [path(&kept)], "the unchecked repository is gone, the added one is not read");
    assert_eq!(retry.req.exclude_globs, ["secrets/**"]);
    assert_eq!(retry.req.tools, ToolAccess::ReadOnly { connectors: vec!["tickets".into()] }, "the same narrowing for connectors");
    retry.answer("TL;DR: OK");
    ended(jobs).await;
    assert_eq!(core.db().get_request(&r.id).unwrap().unwrap().status, "done");
}

/// Settings → AI agent shows the notes `list_models` returns next to a model: data, not errors,
/// so the core gives them in the interface language itself (issue #363).
#[tokio::test]
async fn model_notes_follow_the_interface_language() {
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let notes = |lang: &str| {
        let mut s = core.settings();
        s.profile.language = lang.into();
        core.save_settings(s).unwrap();
        async { core.list_models("claude-code").await.unwrap().into_iter().filter_map(|m| m.note).collect::<Vec<_>>() }
    };
    let fr = notes("fr").await;
    assert!(!fr.is_empty() && fr.iter().all(|n| n == "alias : dernière version"), "{fr:?}");
    let en = notes("en").await;
    assert!(en.len() == fr.len() && en.iter().all(|n| n == "alias: latest version"), "{en:?}");
}

/// Request written in French (by an older version, or before the language changed), as it is
/// read back with the interface in English.
fn french_request(id: &str, status: &str, summary: Option<&str>, answer: Option<&str>, error: Option<&str>) -> Request {
    Request {
        id: id.into(),
        meeting_id: Some("m1".into()),
        created_at: now_iso(),
        origin: "text".into(),
        intent: "search".into(),
        query: "Où en est Nova ?".into(),
        context_seconds: None,
        tier: "fast".into(),
        status: status.into(),
        started_at: None,
        finished_at: Some(now_iso()),
        error: error.map(Into::into),
        summary: summary.map(Into::into),
        answer_md: answer.map(Into::into),
        tools_used: vec![],
        project_id: None,
    }
}

/// Errors and refusals stored in French are shown in the interface language wherever a request
/// reaches the interface: the meeting, the latest requests, the `steno://request` event. The
/// summary and answer of a done request are the agent's (or the user's) words and stay as they are.
#[tokio::test]
async fn stored_request_errors_and_refusals_are_shown_in_english() {
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut s = core.settings();
    s.profile.language = "en".into();
    core.save_settings(s).unwrap();
    let db = core.db();
    db.insert_meeting(&Meeting {
        id: "m1".into(),
        title: Some("Point Nova".into()),
        title_source: Some("user".into()),
        started_at: now_iso(),
        ended_at: Some(now_iso()),
        status: "done".into(),
        confidential: false,
        agent_provider: None,
        agent_session_id: None,
        correlation: None,
        call_app: None,
        project_id: None,
    })
    .unwrap();
    let publish = "Je ne publie rien à l'extérieur (Slack, Jira, Confluence, GitLab, Datadog…). \
                   Demandez plutôt « rédige un brouillon de … » : vous le publierez vous-même.";
    for r in [
        french_request("r1", "error", None, None, Some("« codex exec » a échoué : boom")),
        french_request("r2", "error", None, None, Some(crate::jobs::ABANDONED)),
        french_request(
            "r3",
            "refused",
            Some("Réunion confidentielle : aucune recherche."),
            None,
            Some("réunion confidentielle : aucun appel IA"),
        ),
        french_request(
            "r4",
            "refused",
            Some("Indisponible avec l'IA locale : elle ne rédige que les comptes rendus."),
            None,
            Some(LOCAL_ONLY),
        ),
        french_request("r5", "refused", Some("Je ne publie rien à l'extérieur."), Some(publish), None),
        french_request("r6", "cancelled", Some("Demande annulée."), None, None),
        french_request("r7", "done", Some("Demande annulée."), Some("réunion introuvable"), None),
    ] {
        db.insert_request(&r).unwrap();
    }
    let expected = |id: &str| -> (Option<&str>, Option<&str>, Option<&str>) {
        match id {
            "r1" => (None, None, Some("“codex exec” failed: boom")),
            "r2" => (None, None, Some("given up after 3 attempts")),
            "r3" => (Some("Confidential meeting: no search."), None, Some("confidential meeting: no AI calls")),
            "r4" => (
                Some("Unavailable with the local AI: it only writes summaries."),
                None,
                Some(
                    "unavailable with the local AI: it only writes summaries. Choose an AI agent in Settings → Agent to ask questions, correlate with the code or check actions",
                ),
            ),
            "r5" => (
                Some("I never publish anything outside."),
                Some(
                    "I never publish anything outside (Slack, Jira, Confluence, GitLab, Datadog…). \
                     Ask instead for “a draft of …”: you will publish it yourself.",
                ),
                None,
            ),
            "r6" => (Some("Request cancelled."), None, None),
            "r7" => (Some("Demande annulée."), Some("réunion introuvable"), None),
            _ => unreachable!("{id}"),
        }
    };
    let check = |r: &Request| {
        assert_eq!((r.summary.as_deref(), r.answer_md.as_deref(), r.error.as_deref()), expected(&r.id), "{}", r.id);
    };

    let detail: MeetingDetail =
        serde_json::from_value(crate::api::dispatch(&core, "get_meeting", serde_json::json!({ "id": "m1" })).await.unwrap()).unwrap();
    assert_eq!(detail.requests.len(), 7);
    detail.requests.iter().for_each(check);
    let recent: Vec<Request> =
        serde_json::from_value(crate::api::dispatch(&core, "recent_requests", serde_json::json!({ "limit": 10 })).await.unwrap()).unwrap();
    assert_eq!(recent.len(), 7);
    recent.iter().for_each(check);

    // An event about a row written in French (a request cancelled or announced again).
    let mut events = core.subscribe();
    core.inner.emit(CoreEvent::Request(db.get_request("r1").unwrap().unwrap()));
    let Ok(CoreEvent::Request(r)) = events.try_recv() else { panic!("request announced") };
    check(&r);
    core.shutdown();
}
