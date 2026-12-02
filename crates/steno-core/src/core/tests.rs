use super::agent_run::is_publish_request;
use super::*;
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
    let wait = || tokio::time::sleep(Duration::from_millis(300));
    let h = crate::live::spawn(core.inner.clone(), false);
    wait().await;
    assert!(core.db().live_meeting().unwrap().is_some());
    h.send(LiveCmd::Shutdown);
    let h = crate::live::spawn(core.inner.clone(), true);
    wait().await;
    assert!(core.db().live_meeting().unwrap().is_none());
    h.send(LiveCmd::Shutdown);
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
    app.db().set_runtime("app_heartbeat", "999999999").unwrap();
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
    db.set_runtime("app_heartbeat", "999999999").unwrap();
    core.start_background();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let job = |id| db.get_job(id).unwrap().unwrap();
    assert_eq!((job(running).status.as_str(), job(running).attempts), ("running", 1), "left to the app");
    assert_eq!((job(pending).status.as_str(), job(pending).attempts), ("pending", 0), "not claimed");
    assert_eq!(db.get_runtime("app_heartbeat").unwrap().unwrap().0, "999999999", "the app keeps its heartbeat");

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
