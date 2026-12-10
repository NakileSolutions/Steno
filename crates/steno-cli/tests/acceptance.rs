//! Tests d'acceptation (PLAN §5.6, §6.5, §7.3), sans audio ni abonnement : le sidecar est
//! remplacé par le fichier d'exemple et l'agent par `fixtures/fake-bin/claude`, qui appelle
//! réellement le crochet de politique (`steno policy-hook`).
//!
//! Windows: these tests compile there but are ignored. The fake CLIs are Python scripts without
//! an `.exe`, which Windows cannot start, and an npm-style `.cmd` wrapper would put `cmd.exe`
//! between Sténo and the fake agent, which Sténo avoids for the real ones (#967). The exec-form
//! hook used on Windows is covered by the `agents::claude_code` unit tests.
#![cfg(test)]

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use steno_core::core::Core;
use steno_core::core::CoreOptions;
use steno_core::db::Db;
use steno_core::live::SidecarSpec;
use steno_core::model::{CorrelationMode, JobKind, Request};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

fn fixture() -> PathBuf {
    root().join("fixtures/daily-45min.jsonl")
}

/// Set in the child processes started by [`run_in_child`].
const CHILD_MARKER: &str = "STENO_ACCEPTANCE_CHILD";

/// The core and the fake agents read their configuration from the environment (data folder,
/// fake agents in `PATH`, their logs), and changing the environment of a running test binary
/// is undefined behavior. So each test that needs it reruns itself, alone, in a copy of this
/// binary started with that environment. Returns `true` in the parent, which must then return.
fn run_in_child(test: &str) -> bool {
    if std::env::var_os(CHILD_MARKER).is_some() {
        return false;
    }
    // libtest runs each test on a thread named after it: a copied name would run another test.
    assert_eq!(std::thread::current().name(), Some(test), "run_in_child must receive the name of the calling test");
    // One data folder per test: parallel child processes never share data, runs or logs. It
    // is removed once the test has passed, and kept for inspection when it fails (#361).
    let dir = tempfile::Builder::new().prefix(&format!("steno-acceptance-{test}-")).tempdir().unwrap();
    let home = dir.path().to_path_buf();
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(root().join("fixtures/fake-bin")).chain(std::env::split_paths(&inherited))).unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([test, "--exact", "--test-threads=1"])
        .env(CHILD_MARKER, "1")
        .env("STENO_HOME", &home)
        .env("PATH", path)
        .env("FAKE_CLAUDE_LOG", home.join("fake-claude.log"))
        .env("FAKE_CLAUDE_PROMPTS", home.join("fake-claude-prompts.log"))
        .env("FAKE_CLAUDE_MCP_FAIL", home.join("fake-claude-mcp.fail"))
        .env("FAKE_AGY_LOG", home.join("fake-agy.log"))
        .env("FAKE_GROK_LOG", home.join("fake-grok.log"))
        .env("FAKE_CODEX_LOG", home.join("fake-codex.log"))
        // The local AI helper: the fake one, never a `steno-llm` installed on the machine.
        .env("STENO_LLM", root().join("fixtures/fake-bin/steno-llm"))
        .env("FAKE_LLM_LOG", home.join("fake-llm.log"))
        .env("FAKE_LLM_HOLD", home.join("fake-llm.hold"))
        // Codex models come from `$CODEX_HOME/config.toml`, never from the real `~/.codex`.
        .env("CODEX_HOME", home.join("codex-home"))
        .env_remove("ANTHROPIC_API_KEY")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !(out.status.success() && stdout.contains("test result: ok. 1 passed")) {
        let kept = dir.keep();
        panic!(
            "{test} failed in its child process ({}), data kept in {}\n--- stdout ---\n{stdout}\n--- stderr ---\n{}",
            out.status,
            kept.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    true
}

/// Data folder of the acceptance environment (fake agents in `PATH`), inside a child process.
fn env() -> &'static PathBuf {
    static HOME: OnceLock<PathBuf> = OnceLock::new();
    HOME.get_or_init(|| {
        assert!(std::env::var_os(CHILD_MARKER).is_some(), "the test must start with `if run_in_child(\"<name>\") {{ return; }}`");
        PathBuf::from(std::env::var_os("STENO_HOME").expect("STENO_HOME set by run_in_child"))
    })
}

fn core(name: &str, sidecar: Option<SidecarSpec>) -> Core {
    let home = env();
    let db = Db::open(&home.join(format!("{name}.db"))).unwrap();
    let c = Core::new(db, CoreOptions { hook_exe: Some(PathBuf::from(env!("CARGO_BIN_EXE_steno"))), sidecar }).unwrap();
    // Automatic summary, at once and without the window after a stop (the context delay is tested
    // apart, in `delai_de_contexte_avant_la_redaction`; manual writing in the core's tests).
    let mut s = c.settings();
    (s.report.auto_summary, s.report.context_delay_s, s.report.ask_context_on_stop) = (true, 0, false);
    // Langue fixe : les tests ne dépendent pas de la langue de la machine.
    s.profile.language = "fr".into();
    c.save_settings(s).unwrap();
    c.start_background();
    c
}

async fn wait_request(c: &Core, id: &str) -> Request {
    let t = Instant::now();
    loop {
        let r = c.db().get_request(id).unwrap().unwrap();
        if !matches!(r.status.as_str(), "queued" | "running") {
            return r;
        }
        assert!(t.elapsed() < Duration::from_secs(90), "demande trop longue (> 90 s)");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn wait_until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(secs), "délai dépassé : {what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Rejoue la daily de 45 min : l'écoute est démarrée **manuellement** (jamais automatiquement),
/// puis arrêtée manuellement. Renvoie l'identifiant de la réunion.
async fn replay_fixture(c: &Core) -> String {
    let expected: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root().join("fixtures/expected.json")).unwrap()).unwrap();
    let n = expected["segments"].as_i64().unwrap();
    wait_until("appel Teams annoncé", 20, || c.live_state().call.active).await;
    assert_eq!(c.live_state().call.app.as_deref(), Some("teams"), "ancien format `teams_call` accepté");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(c.db().live_meeting().unwrap().is_none(), "l'écoute ne doit jamais démarrer seule");
    let m = c.start_meeting(None).await.unwrap();
    assert_eq!(m.title.as_deref(), Some("Daily ORION"), "titre repris de la fenêtre Teams");
    assert_eq!(m.call_app.as_deref(), Some("teams"));
    let id = m.id;
    wait_until("segments reçus", 30, || i64::try_from(c.db().segments(&id, true, true).unwrap().len()).unwrap() == n).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    // La fin de l'appel Teams (dernier événement du fichier) n'arrête pas l'écoute.
    assert_eq!(c.db().get_meeting(&id).unwrap().unwrap().status, "live");
    c.stop_meeting().await.unwrap();
    id
}

/// Simulateur du sidecar (`steno replay`), à vitesse maximale.
fn replay_sidecar(file: &std::path::Path) -> SidecarSpec {
    SidecarSpec {
        program: env!("CARGO_BIN_EXE_steno").into(),
        args: vec!["replay".into(), file.display().to_string(), "--speed".into(), "0".into()],
    }
}

fn cat_sidecar() -> SidecarSpec {
    replay_sidecar(&fixture())
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn demande_texte_sources_session_et_refus() {
    if run_in_child("demande_texte_sources_session_et_refus") {
        return;
    }
    let c = core("demandes", None);
    let repo = env().join("depot");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/SlotLock.kt"), "class SlotLock").unwrap();
    c.db().add_repo(&repo.display().to_string(), "depot").unwrap();
    let cons = c.refresh_connectors().await.unwrap();
    assert_eq!(cons.len(), 3);
    for con in &cons {
        // On active tout, y compris Slack : la politique doit bloquer l'écriture.
        c.db().update_connector(con.id, true, true).unwrap();
    }
    let m = c.start_meeting(Some("Daily ORION".into())).await.unwrap();

    // §5.6 : réponse sourcée en moins de 90 s.
    let t = Instant::now();
    let r = c.ask("où est géré le verrou de créneau et quel ticket en parle ?", None, "text").unwrap();
    let r = wait_request(&c, &r.id).await;
    assert!(t.elapsed() < Duration::from_secs(90));
    assert_eq!(r.status, "done", "{:?}", r.error);
    let answer = r.answer_md.clone().unwrap();
    assert!(regex::Regex::new(r"APP-\d+").unwrap().is_match(&answer));
    assert!(regex::Regex::new(r"[\w/]+\.\w+:\d+").unwrap().is_match(&answer));
    assert!(r.tools_used.iter().any(|t| t.contains("Jira")), "{:?}", r.tools_used);
    // Aucun outil d'écriture exécuté (Slack, git push refusés par le crochet).
    assert!(!r.tools_used.iter().any(|t| t.contains("send")), "{:?}", r.tools_used);
    assert_eq!(r.tools_used.iter().filter(|t| *t == "Bash").count(), 1, "seul `rg` passe : {:?}", r.tools_used);
    assert!(r.summary.unwrap().contains("SlotLock"));

    // Une relance réutilise la session de la réunion.
    let s1 = c.db().get_meeting(&m.id).unwrap().unwrap().agent_session_id.unwrap();
    let r2 = c.ask("et dans quel fichier exactement ?", None, "text").unwrap();
    wait_request(&c, &r2.id).await;
    let s2 = c.db().get_meeting(&m.id).unwrap().unwrap().agent_session_id.unwrap();
    assert_eq!(s1, s2);
    let log = std::fs::read_to_string(env().join("fake-claude.log")).unwrap();
    assert!(log.contains(&format!("\"--resume\", \"{s1}\"")));

    // « Poste ça sur Slack » est refusé, sans appel d'outil.
    let r3 = c.ask("Poste ça sur Slack", None, "text").unwrap();
    assert_eq!(r3.status, "refused");
    assert!(r3.tools_used.is_empty());

    // Test réel de la politique par `doctor`.
    let items = steno_core::doctor::run(&c, true).await;
    let live = items.iter().find(|i| i.name.contains("poste sur Slack")).unwrap();
    assert_eq!(live.status, "ok", "{}", live.message);
    c.stop_meeting().await.unwrap();
    c.shutdown();
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[test]
fn mot_d_appel_detection_et_pieges() {
    if run_in_child("mot_d_appel_detection_et_pieges") {
        return;
    }
    let _ = env();
    let det = steno_core::wake::Detector::new(&steno_core::settings::VoiceSettings::default());
    let cmds = [
        ("Sténo, cherche les erreurs Datadog sur ms-booking depuis hier.", "search"),
        ("Sténo cherche le ticket APP-1234", "search"),
        ("Sténo, recherche la page Confluence sur l'export Brindille", "search"),
        ("Sténo, regarde les logs de ms-pricing cette nuit", "search"),
        ("Sténo, trouve la MR qui a touché au verrou de créneau", "search"),
        ("Sténo, vérifie que le APP-1302 est bien en recette", "check"),
        ("Sténo, confirme que le monitor de latence est vert", "check"),
        ("Sténo, note que Paul prend la démo", "note"),
        ("Sténo, ajoute une action pour Marie : corriger le APP-1234", "note"),
        ("Sténo, retiens qu'on livre jeudi", "note"),
        ("Sténo, résume", "recap"),
        ("Sténo, récap de la réunion", "recap"),
        ("Sténo, annule", "cancel"),
        ("Sténo, cherche qui a créé le ticket APP-77", "search"),
        ("Bon, Sténo, cherche le runbook de ms-parts", "search"),
        ("OK Sténo, vérifie la config de prod de ms-booking", "check"),
        ("Sténo, tu peux chercher les incidents de la semaine ?", "search"),
        ("Sténo, les erreurs 500 sur le gateway hier soir", "search"),
        ("Sténo, cherches les tickets ouverts sur le module tarification", "search"),
        ("Sténo, note : relancer le support Brindille", "note"),
    ];
    let ok = cmds.iter().filter(|(t, i)| det.detect(t).map(|d| d.intent.as_str() == *i).unwrap_or(false)).count();
    assert!(ok >= 18, "seulement {ok}/20 commandes détectées");

    // Trap text, words that sound like « Sténo »: 0 triggers.
    let trap = [
        "Le scénario de migration cherche les doublons dans la table.",
        "Sur le tableau, au stylo, on cherche encore la cause.",
        "Le ténor de l'équipe est en formation, cherche pas.",
        "Le scénario tourne en recette depuis hier soir.",
        "La sténographie de la réunion est vide, tu peux la compléter ?",
        "Je me suis mis sur le créneau d'astreinte.",
        "On a branché la stéréo pour la démo, vérifie le son.",
        "Scénario, stylo, sténographie : trois mots pièges.",
        "Le steno de l'équipe, c'est toi cette semaine, cherche les notes.",
        "Tu as noté au stylo hier ? Cherche dedans.",
        "Prends un créneau pour vérifier les scénarios.",
        "Sténographie ça proprement, on vérifie après.",
    ];
    for t in trap {
        assert!(det.detect(t).is_none(), "faux déclenchement : {t}");
    }
    // Toutes les phrases de la daily dites par les participants : 0 déclenchement.
    for line in std::fs::read_to_string(fixture()).unwrap().lines() {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        if v["channel"] == "me" {
            continue;
        }
        if let Some(text) = v["text"].as_str() {
            // (le canal `them` n'est jamais analysé ; on vérifie ici que les mots pièges ne
            // déclencheraient pas même s'ils l'étaient, sauf la commande volontaire)
            if !text.starts_with("Sténo,") {
                assert!(det.detect(text).is_none(), "faux déclenchement : {text}");
            }
        }
    }
}

/// A failed `mcp list` (the agent CLI signed out) changes no connector, and says why.
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn failed_connector_list_keeps_the_connectors() {
    if run_in_child("failed_connector_list_keeps_the_connectors") {
        return;
    }
    let c = core("connectors", None);
    let cons = c.refresh_connectors().await.unwrap();
    assert_eq!(cons.len(), 3);
    for con in &cons {
        c.db().update_connector(con.id, true, true).unwrap();
    }
    let before = c.list_connectors().unwrap();
    std::fs::write(env().join("fake-claude-mcp.fail"), b"").unwrap();
    let msg = c.refresh_connectors().await.unwrap_err().to_string();
    assert!(msg.contains("Error: not logged in, run /login") && msg.contains("état précédent conservé"), "{msg}");
    let en = steno_core::i18n_messages::localize("en", &msg);
    assert!(en.starts_with("Connectors not refreshed (previous state kept): ") && en.contains("failed: Error: not logged in"), "{en}");
    let after = c.list_connectors().unwrap();
    let key = |v: &[steno_core::model::Connector]| {
        v.iter().map(|c| (c.name.clone(), c.status.clone(), c.use_live, c.use_correlation)).collect::<Vec<_>>()
    };
    assert_eq!(key(&after), key(&before), "no connector turned absent");
    assert!(after.iter().all(|c| c.status != "absent" && c.use_live));
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn daily_complete_compte_rendu_et_correlation() {
    if run_in_child("daily_complete_compte_rendu_et_correlation") {
        return;
    }
    let c = core("daily", Some(cat_sidecar()));
    let repo = env().join("depot2");
    std::fs::create_dir_all(&repo).unwrap();
    c.db().add_repo(&repo.display().to_string(), "depot2").unwrap();
    for con in c.refresh_connectors().await.unwrap() {
        c.db().update_connector(con.id, true, true).unwrap();
    }
    let t = Instant::now();
    let id = replay_fixture(&c).await;

    // §6.5 : 2 commandes (la commande dite par un participant et l'écho ne déclenchent rien).
    let reqs = c.db().requests(&id).unwrap();
    assert_eq!(reqs.len(), 2, "{reqs:?}");
    assert!(reqs.iter().any(|r| r.intent == "search" && r.query.contains("erreurs Datadog sur ms-booking")));
    assert!(reqs.iter().any(|r| r.intent == "note" && r.query.contains("Marie relance le support Brindille")));
    // The replay dates its sentences when it sends them, as a real sidecar would (#351): the
    // search said during the meeting reaches the agent with the sentences said just before it.
    let search = reqs.iter().find(|r| r.intent == "search").unwrap();
    assert_eq!(wait_request(&c, &search.id).await.status, "done");
    // The summary prompt quotes the same sentence in its transcript and may already be written.
    let prompt = last_prompt_with("# Demande en direct (search)").expect("search prompt");
    assert!(prompt.contains("erreurs Datadog sur ms-booking"), "{prompt}");
    let context = prompt.split("## Contexte : dernières phrases de la réunion").nth(1).unwrap();
    let context = context.split("## Notes de l'utilisateur").next().unwrap();
    assert!(context.contains("La revue de code de la MR 482 est en cours"), "{context}");
    let segs = c.db().segments(&id, true, true).unwrap();
    assert_eq!(segs.iter().filter(|s| s.is_echo).count(), 1);
    assert_eq!(segs.iter().filter(|s| s.private).count(), 2);

    // §7.3 : compte rendu en moins de 2 min, décision, actions attribuées, rien de privé.
    wait_until("compte rendu", 120, || c.db().get_meeting(&id).unwrap().unwrap().status == "done").await;
    assert!(t.elapsed() < Duration::from_secs(120));
    let report = c.db().get_report(&id).unwrap().unwrap();
    assert!(!report.markdown.contains("entretien annuel"));
    assert!(!report.markdown.contains("```json"));
    let dec = c.db().decisions(&id).unwrap();
    assert!(dec.iter().any(|d| d.text.contains("verrou de créneau")));
    let actions = c.db().actions(&id).unwrap();
    assert!(actions.iter().any(|a| a.owner.as_deref() == Some("Marie") && a.text.contains("APP-1234")));
    assert!(actions.len() >= 2);

    // Corrélation « à la demande » (défaut) : aucune tâche sans clic.
    assert!(!c.db().has_job(JobKind::Correlate, &id, &["pending", "running", "done", "error"]).unwrap());
    c.correlate(&id).unwrap();
    wait_until("corrélation", 60, || c.db().get_report(&id).unwrap().unwrap().version == 2).await;
    let r2 = c.db().get_report(&id).unwrap().unwrap();
    assert!(r2.correlated);
    assert!(r2.markdown.contains("## Liens avec le code et les outils"));
    assert_eq!(c.db().refs(&id).unwrap().len(), 2);
    assert!(c.db().get_report_version(&id, 1).unwrap().is_some(), "version précédente consultable");

    // Corrélation désactivée : refusée, aucune tâche.
    let mut s = c.settings();
    s.correlation.mode = CorrelationMode::Off;
    c.save_settings(s).unwrap();
    assert!(c.correlate(&id).is_err());
    c.shutdown();
}

/// The local AI as the main engine (#507): the daily's summary is written by the local helper,
/// with the summary's JSON schema and the meeting's material; the voice search said during the
/// meeting is refused where it shows, and questions and correlation are refused by the core.
/// A tiny made-up local model (the data folder's catalogue replaces the built-in one), put in
/// place and checked as after a download.
fn install_test_model() {
    let agent_dir = env().join("agent");
    std::fs::create_dir_all(&agent_dir).unwrap();
    let entry = |id: &str| {
        serde_json::json!({
            "id": id, "name": "Modèle d'essai", "size_class": "fast", "file": format!("{id}.gguf"),
            "url": format!("https://example.test/{id}.gguf"), "sha256": "f84c5e79871e45fe275ee4afda10b07fc30fb4aa30206f1ceab85197d7e01ff4", "size": 5, "license": "MIT",
            "author": "Sténo", "languages": ["fr", "en"], "params_b": 1.0, "min_ram_gb": 1, "n_ctx": 32768, "quality": null })
    };
    let catalogue = serde_json::json!({ "version": 1, "default": "essai", "models": [entry("essai"), entry("essai-2")] });
    std::fs::write(agent_dir.join("local-models.json"), catalogue.to_string()).unwrap();
    std::fs::create_dir_all(env().join("models/llm")).unwrap();
    for id in ["essai", "essai-2"] {
        std::fs::write(env().join(format!("models/llm/{id}.gguf")), b"GGUF.").unwrap();
        // A file put in place by hand is used only once its checksum was checked.
        assert!(steno_core::local_model::verify_installed(id).unwrap());
    }
}

/// D-001: a confidential meeting gets a summary written by the local AI only, whatever the
/// agent chosen for summaries; nothing of it reaches that agent, and nothing follows (no
/// correlation, no export). With the setting off, no summary at all, as before.
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn confidential_meeting_summary_is_local_only() {
    if run_in_child("confidential_meeting_summary_is_local_only") {
        return;
    }
    install_test_model();
    let c = core("confidential", None);
    let mut s = c.settings();
    s.correlation.mode = CorrelationMode::Auto;
    s.privacy.auto_export_dir = Some(env().join("exports").display().to_string());
    c.save_settings(s).unwrap();
    assert_eq!(c.settings().agent.provider, "claude-code", "a cloud agent writes the other summaries");

    c.set_live_confidential(true).unwrap();
    let m = c.start_meeting(Some("Entretien Nova".into())).await.unwrap();
    assert!(c.db().get_meeting(&m.id).unwrap().unwrap().confidential);
    c.add_note(&m.id, "Revoir le budget confidentiel Brindille").unwrap();
    c.stop_meeting().await.unwrap();
    wait_until("compte rendu local", 60, || c.db().get_report(&m.id).unwrap().is_some()).await;
    let job = std::fs::read_to_string(env().join("fake-llm.log")).unwrap();
    assert!(job.contains("budget confidentiel"), "written by the local AI");
    assert!(last_prompt_with("budget confidentiel").is_none(), "never sent to the cloud agent");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!c.db().has_job(JobKind::Correlate, &m.id, &["pending", "running", "done", "error"]).unwrap());
    assert!(!env().join("exports").join(format!("{}.md", m.id)).exists(), "never exported");
    assert!(c.correlate(&m.id).is_err(), "no correlation");

    // Off: no summary, as before.
    let mut s = c.settings();
    s.privacy.confidential_local_summary = false;
    c.save_settings(s).unwrap();
    c.set_live_confidential(true).unwrap();
    let m2 = c.start_meeting(Some("Entretien Orion".into())).await.unwrap();
    c.add_note(&m2.id, "Autre point confidentiel").unwrap();
    c.stop_meeting().await.unwrap();
    wait_until("réunion terminée", 30, || c.db().get_meeting(&m2.id).unwrap().unwrap().status == "done").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(c.db().get_report(&m2.id).unwrap().is_none());
    assert!(c.regenerate_report(&m2.id).is_err());

    // On again, then marked confidential (it already is) once ended without a summary: its local
    // summary is queued.
    let mut s = c.settings();
    s.privacy.confidential_local_summary = true;
    c.save_settings(s).unwrap();
    c.set_confidential(&m2.id, true).unwrap();
    wait_until("compte rendu local après coup", 60, || c.db().get_report(&m2.id).unwrap().is_some()).await;
    assert!(local_runs_with("Autre point confidentiel") >= 1, "written by the local AI");
    assert!(last_prompt_with("Autre point confidentiel").is_none(), "never sent to the cloud agent");

    // Without automatic writing: no summary on its own, at the end or on a later switch; asked
    // for, the local AI writes it.
    let mut s = c.settings();
    s.report.auto_summary = false;
    c.save_settings(s).unwrap();
    c.set_live_confidential(true).unwrap();
    let m3 = c.start_meeting(Some("Entretien Vega".into())).await.unwrap();
    c.add_note(&m3.id, "Dernier point confidentiel Vega").unwrap();
    c.stop_meeting().await.unwrap();
    c.set_confidential(&m3.id, true).unwrap();
    assert_eq!(c.db().get_meeting(&m3.id).unwrap().unwrap().status, "done");
    assert!(!c.db().has_job(JobKind::Report, &m3.id, &["pending", "running", "done"]).unwrap());
    c.regenerate_report(&m3.id).unwrap();
    wait_until("compte rendu local demandé", 60, || c.db().get_report(&m3.id).unwrap().is_some()).await;
    assert!(local_runs_with("Dernier point confidentiel Vega") >= 1, "written by the local AI");
    assert!(last_prompt_with("Dernier point confidentiel Vega").is_none(), "never sent to the cloud agent");
    c.shutdown();
}

/// Runs of the fake local AI whose request holds `needle`.
fn local_runs_with(needle: &str) -> usize {
    std::fs::read_to_string(env().join("fake-llm.log")).unwrap_or_default().lines().filter(|l| l.contains(needle)).count()
}

/// D-001 in a confidential project, with cloud agents everywhere else (default agent, the project's
/// own summary agent, the quota backup): the summary is the local AI's. A withdrawal while it is
/// written starts it over instead of dropping it, and turning the setting off meanwhile leaves the
/// meeting without a summary, never stuck « en préparation ».
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn confidential_project_summary_withdrawn_or_turned_off() {
    if run_in_child("confidential_project_summary_withdrawn_or_turned_off") {
        return;
    }
    install_test_model();
    let c = core("confidential-project", None);
    let mut s = c.settings();
    s.agent.quota_backup = "codex".into();
    c.save_settings(s).unwrap();
    let p = c.create_project("Brindille").unwrap().project.id;
    let codex = steno_core::settings::TierChoice { agent: "codex".into(), ..Default::default() };
    let agents = steno_core::settings::TierChoices { summary: codex.clone(), search: codex.clone(), quick: codex };
    let settings = steno_core::model::ProjectSettings { confidential: true, agent: Some(agents), ..Default::default() };
    c.set_project_settings(p, &settings).unwrap();
    let hold = env().join("fake-llm.hold");

    // Withdrawn while the local AI writes it (the meeting leaves its project): started over.
    std::fs::write(&hold, b"").unwrap();
    let m = c.start_meeting(Some("Revue Brindille".into())).await.unwrap();
    c.set_meeting_project(&m.id, Some(p)).unwrap();
    assert!(c.db().get_meeting(&m.id).unwrap().unwrap().confidential, "made confidential by its project");
    c.add_note(&m.id, "Avenant secret Brindille").unwrap();
    c.stop_meeting().await.unwrap();
    wait_until("rédaction locale commencée", 60, || local_runs_with("Avenant secret") >= 1).await;
    c.set_meeting_project(&m.id, None).unwrap();
    // Another local model chosen before it starts over: still the local AI's, so no loop.
    let mut s = c.settings();
    s.agent.local_model = "essai-2".into();
    c.save_settings(s).unwrap();
    let mut events = c.subscribe();
    std::fs::remove_file(&hold).unwrap();
    // The summary is saved, then its speakers and drafts, then the meeting is marked done: wait for
    // the mark, or the check can fall between the two.
    wait_until("compte rendu local", 60, || {
        c.db().get_report(&m.id).unwrap().is_some() && c.db().get_meeting(&m.id).unwrap().unwrap().status == "done"
    })
    .await;
    let runs = local_runs_with("Avenant secret");
    assert!(runs >= 2, "started over after the withdrawal");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(local_runs_with("Avenant secret"), runs, "no loop");
    // Its notification never shows its title.
    let mut bodies = vec![];
    loop {
        match events.try_recv() {
            Ok(steno_core::events::CoreEvent::Notify { title, body, .. }) => bodies.push(format!("{title} / {body}")),
            Ok(_) | Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => break,
        }
    }
    assert!(bodies.iter().any(|b| b.ends_with("/ Réunion confidentielle (IA locale)")), "{bodies:?}");
    assert!(!bodies.iter().any(|b| b.contains("Revue Brindille")), "{bodies:?}");
    assert!(last_prompt_with("Avenant secret").is_none(), "never sent to the default agent");
    let codex_log = std::fs::read_to_string(env().join("fake-codex.log")).unwrap_or_default();
    assert!(!codex_log.contains("Avenant secret"), "never sent to the project's agent nor to the backup");

    // Turned off while the local AI writes it: no summary, and the meeting is done.
    std::fs::write(&hold, b"").unwrap();
    let m2 = c.start_meeting(Some("Revue Brindille 2".into())).await.unwrap();
    c.set_meeting_project(&m2.id, Some(p)).unwrap();
    c.add_note(&m2.id, "Clause de sortie Brindille").unwrap();
    c.stop_meeting().await.unwrap();
    wait_until("rédaction locale commencée", 60, || local_runs_with("Clause de sortie") >= 1).await;
    let mut s = c.settings();
    s.privacy.confidential_local_summary = false;
    c.save_settings(s).unwrap();
    std::fs::remove_file(&hold).unwrap();
    wait_until("réunion terminée", 60, || c.db().get_meeting(&m2.id).unwrap().unwrap().status == "done").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(c.db().get_report(&m2.id).unwrap().is_none(), "turned off: nothing saved");
    c.shutdown();
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn local_ai_writes_the_summary_and_nothing_else() {
    if run_in_child("local_ai_writes_the_summary_and_nothing_else") {
        return;
    }
    install_test_model();
    let c = core("local", Some(cat_sidecar()));
    let mut s = c.settings();
    s.agent.provider = "local".into();
    s.correlation.mode = CorrelationMode::Auto;
    c.save_settings(s).unwrap();
    assert!(c.agent_capabilities().local_only);

    let id = replay_fixture(&c).await;
    wait_until("compte rendu local", 60, || c.db().get_meeting(&id).unwrap().unwrap().status == "done").await;
    let report = c.db().get_report(&id).unwrap().unwrap();
    assert!(!report.markdown.contains("```json"));
    assert!(c.db().decisions(&id).unwrap().iter().any(|d| d.text.contains("verrou de créneau")));
    assert!(c.db().actions(&id).unwrap().iter().any(|a| a.owner.as_deref() == Some("Marie") && a.text.contains("APP-1234")));
    // The summary run (the self-check that follows is a JSON run of its own).
    let job: serde_json::Value = std::fs::read_to_string(env().join("fake-llm.log"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .find(|j| j["mode"] == "markdown_json")
        .expect("a summary run");
    assert!(job["json_schema"]["properties"]["actions"].is_object());
    assert!(job["user"].as_str().unwrap().contains("verrou"), "the transcript is in the request");
    assert!(!job["user"].as_str().unwrap().contains("entretien annuel"), "asides never reach the model");
    assert!(job["system"].as_str().unwrap().contains("Sténo"), "the instructions come as the system prompt");
    // The request goes on stdin, never into a file left behind; ggml never starts a debugger.
    assert_eq!((job["_job_on_stdin"].as_bool(), job["_no_backtrace"].as_str()), (Some(true), Some("1")));

    // The voice search of the daily: refused, never queued; the voice note went in.
    let reqs = c.db().requests(&id).unwrap();
    let search = reqs.iter().find(|r| r.intent == "search").unwrap();
    assert_eq!(search.status, "refused", "{search:?}");
    assert!(reqs.iter().any(|r| r.intent == "note" && r.status == "done"));
    // No correlation, even in automatic mode; questions and correlation refused by the core.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!c.db().has_job(JobKind::Correlate, &id, &["pending", "running", "done", "error"]).unwrap());
    assert!(steno_core::core::LocalOnly::find(&c.correlate(&id).unwrap_err()));
    assert!(steno_core::core::LocalOnly::find(&c.ask("où en est APP-1234 ?", None, "text").unwrap_err()));
    assert!(steno_core::core::LocalOnly::find(&c.ask_history("qu'a-t-on décidé ?", "text").unwrap_err()));
    c.shutdown();
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn exclusions_et_confidentialite() {
    if run_in_child("exclusions_et_confidentialite") {
        return;
    }
    let c = core("exclusions", None);
    let mut s = c.settings();
    s.correlation.mode = CorrelationMode::Auto;
    c.save_settings(s).unwrap();

    // Réunion « 1:1 » : compte rendu oui, corrélation automatique non.
    let m = c.start_meeting(Some("1:1 Alex / Sam".into())).await.unwrap();
    c.add_note(&m.id, "Point sur le verrou de créneau").unwrap();
    c.stop_meeting().await.unwrap();
    wait_until("compte rendu 1:1", 60, || c.db().get_meeting(&m.id).unwrap().unwrap().status == "done").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!c.db().has_job(JobKind::Correlate, &m.id, &["pending", "running", "done", "error"]).unwrap());

    // Réunion normale en mode auto : corrélation lancée après le compte rendu.
    let m2 = c.start_meeting(Some("Daily".into())).await.unwrap();
    c.add_note(&m2.id, "Erreurs sur ms-booking").unwrap();
    c.stop_meeting().await.unwrap();
    wait_until("corrélation auto", 60, || c.db().get_report(&m2.id).unwrap().map(|r| r.correlated).unwrap_or(false)).await;

    // Réunion confidentielle : aucun appel IA.
    c.set_live_confidential(true).unwrap();
    let m3 = c.start_meeting(Some("Daily".into())).await.unwrap();
    assert!(c.db().get_meeting(&m3.id).unwrap().unwrap().confidential);
    let r = c.ask("cherche les erreurs", None, "text").unwrap();
    assert_eq!(r.status, "refused");
    c.stop_meeting().await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(c.db().get_report(&m3.id).unwrap().is_none());
    assert_eq!(c.db().get_meeting(&m3.id).unwrap().unwrap().status, "done");

    // Changer le mot d'appel prend effet sans redémarrage.
    let mut s = c.settings();
    s.voice.wake_word = "Greffier".into();
    c.save_settings(s).unwrap();
    assert!(c.wake_detect("Greffier, cherche le ticket APP-1").is_some());
    assert!(c.wake_detect("Sténo, cherche le ticket APP-1").is_none());
    c.shutdown();
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn asides_isolated_from_the_meeting() {
    if run_in_child("asides_isolated_from_the_meeting") {
        return;
    }
    let c = core("apartes-isoles", None);
    let m = c.start_meeting(Some("Revue budget".into())).await.unwrap();
    let r1 = c.ask("où est géré le verrou de créneau ?", Some(&m.id), "text").unwrap();
    assert_eq!(wait_request(&c, &r1.id).await.status, "done");
    let session = c.db().get_meeting(&m.id).unwrap().unwrap().agent_session_id;
    assert!(session.is_some());

    let mut rx = c.subscribe();
    let r2 = c.ask("où est le salaire de Marie ?", Some(&m.id), "hotkey").unwrap();
    assert_eq!(wait_request(&c, &r2.id).await.status, "done");
    let last = last_call("fake-claude.log", &format!("/runs/{}/", m.id));
    assert!(last.contains("--no-session-persistence"), "aside without the meeting's session: {last}");
    assert!(!last.contains("--resume"), "{last}");
    assert_eq!(c.db().get_meeting(&m.id).unwrap().unwrap().agent_session_id, session, "meeting session untouched");

    // Note dictated in an aside: neither a note nor an action of the meeting.
    let r3 = c.ask("note que la prime de Marie est de 3000 euros", Some(&m.id), "hotkey").unwrap();
    let r3 = c.db().get_request(&r3.id).unwrap().unwrap();
    assert_eq!(r3.status, "done");
    assert!(r3.summary.unwrap().contains("aparté"));
    assert!(!c.db().notes(&m.id).unwrap().iter().any(|n| n.text.contains("prime")));
    assert!(!c.db().actions(&m.id).unwrap().iter().any(|a| a.text.contains("prime")));

    // Menu bar: neither asides nor requests from a confidential meeting.
    let recent = c.recent_requests(20).unwrap();
    assert!(recent.iter().any(|r| r.id == r1.id));
    assert!(!recent.iter().any(|r| r.origin == "hotkey"), "{recent:?}");
    // Banners: no aside text.
    while let Ok(ev) = rx.try_recv() {
        if let steno_core::events::CoreEvent::Notify { body, .. } = ev {
            assert!(!body.contains("salaire") && !body.contains("prime"), "private text in a notification: {body}");
        }
    }
    c.stop_meeting().await.unwrap();
    let conf = c.start_meeting(Some("Point RH".into())).await.unwrap();
    c.set_confidential(&conf.id, true).unwrap();
    let r4 = c.ask("cherche le dossier de Paul", Some(&conf.id), "text").unwrap();
    assert!(!c.recent_requests(20).unwrap().iter().any(|r| r.id == r4.id));
    c.shutdown();
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn cancel_and_recap_of_an_aside_without_leak() {
    if run_in_child("cancel_and_recap_of_an_aside_without_leak") {
        return;
    }
    let c = core("aparte-annulation", None);
    let m = c.start_meeting(Some("Revue primes".into())).await.unwrap();
    let pending = |id: &str, origin: &str, query: &str| Request {
        id: id.into(),
        meeting_id: Some(m.id.clone()),
        created_at: steno_core::now_iso(),
        origin: origin.into(),
        intent: "search".into(),
        query: query.into(),
        context_seconds: None,
        tier: "search".into(),
        status: "queued".into(),
        started_at: None,
        finished_at: None,
        error: None,
        summary: None,
        answer_md: None,
        tools_used: vec![],
        project_id: None,
    };
    // « Annule » said publicly while an aside is waiting: its text does not come out.
    c.db().insert_request(&pending("aparte-1", "hotkey", "le salaire de Marie")).unwrap();
    let r = c.ask("annule", Some(&m.id), "voice").unwrap();
    assert_eq!(r.intent, "cancel");
    assert_eq!(r.summary.as_deref(), Some("Demande annulée."));
    assert_eq!(c.db().get_request("aparte-1").unwrap().unwrap().status, "cancelled");
    c.db().insert_request(&pending("publique-1", "voice", "les erreurs Datadog")).unwrap();
    let r = c.ask("annule", Some(&m.id), "voice").unwrap();
    assert!(r.summary.unwrap().contains("les erreurs Datadog"), "public request: text repeated");

    // Recap asked in an aside: without the meeting's session.
    let r = c.ask("récapitule", Some(&m.id), "hotkey").unwrap();
    assert_eq!(r.intent, "recap");
    assert_eq!(wait_request(&c, &r.id).await.status, "done");
    let last = last_call("fake-claude.log", &format!("/runs/{}/", m.id));
    assert!(last.contains("--no-session-persistence"), "{last}");
    assert!(c.db().get_meeting(&m.id).unwrap().unwrap().agent_session_id.is_none(), "no session saved for the meeting");
    c.shutdown();
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn switch_to_confidential_without_export_or_job() {
    if run_in_child("switch_to_confidential_without_export_or_job") {
        return;
    }
    let c = core("bascule-confidentielle", None);
    let out = env().join("exports-confidentiels");
    let mut s = c.settings();
    s.privacy.auto_export_dir = Some(out.display().to_string());
    // No summary starts on its own (`core` sets no delay): otherwise one could be written and
    // exported between the end of a meeting and its switch, while it is still public.
    s.report.context_delay_s = 600;
    c.save_settings(s).unwrap();

    // Switched to confidential while listening: neither summary nor automatic export.
    let m = c.start_meeting(Some("Point salaires".into())).await.unwrap();
    c.add_note(&m.id, "Augmentation de Paul").unwrap();
    c.set_confidential(&m.id, true).unwrap();
    c.stop_meeting().await.unwrap();
    wait_until("réunion terminée", 60, || c.db().get_meeting(&m.id).unwrap().unwrap().status == "done").await;

    // Pending jobs cancelled when switching to confidential: the summary waiting for the
    // context delay, and an export queued for later.
    let m2 = c.start_meeting(Some("Point primes".into())).await.unwrap();
    c.stop_meeting().await.unwrap();
    assert!(c.db().has_job(JobKind::Report, &m2.id, &["pending"]).unwrap(), "summary queued when listening stops");
    c.db().enqueue_job_at(JobKind::Export, Some(&m2.id), &serde_json::json!({}), Some("2999-01-01T00:00:00Z")).unwrap();
    assert!(c.db().has_job(JobKind::Export, &m2.id, &["pending"]).unwrap());
    c.set_confidential(&m2.id, true).unwrap();
    assert!(!c.db().has_job(JobKind::Report, &m2.id, &["pending", "running"]).unwrap());
    assert!(c.db().has_job(JobKind::Report, &m2.id, &["cancelled"]).unwrap());
    assert!(!c.db().has_job(JobKind::Export, &m2.id, &["pending", "running"]).unwrap());
    assert!(c.db().has_job(JobKind::Export, &m2.id, &["cancelled"]).unwrap());
    // Export started anyway: nothing is written for a confidential meeting. It is the only job
    // that may write to the folder, and its file is in place before it is marked done.
    c.db().enqueue_job(JobKind::Export, Some(&m2.id), &serde_json::json!({})).unwrap();
    wait_until("export traité", 30, || !c.db().has_job(JobKind::Export, &m2.id, &["pending", "running"]).unwrap()).await;
    assert!(c.db().has_job(JobKind::Export, &m2.id, &["done"]).unwrap(), "the export ran");
    let written: Vec<_> = std::fs::read_dir(&out).map(|d| d.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
    assert!(written.is_empty(), "export of a confidential meeting: {written:?}");
    assert!(c.db().get_report(&m.id).unwrap().is_none());
    assert!(c.db().get_report(&m2.id).unwrap().is_none());

    // Summary being prepared: the meeting does not stay stuck "in progress".
    let m3 = c.start_meeting(Some("Point départs".into())).await.unwrap();
    c.stop_meeting().await.unwrap();
    c.db().set_meeting_status(&m3.id, "processing").unwrap();
    c.set_confidential(&m3.id, true).unwrap();
    assert_eq!(c.db().get_meeting(&m3.id).unwrap().unwrap().status, "done");
    assert!(steno_core::export::auto_export(c.db(), &m3.id, &out, "fr").unwrap().is_none());

    // Misclick: switching back to non-confidential restarts the cancelled summary.
    let m4 = c.start_meeting(Some("Point planning".into())).await.unwrap();
    c.stop_meeting().await.unwrap();
    wait_until("compte rendu planifié", 30, || c.db().has_job(JobKind::Report, &m4.id, &["pending"]).unwrap()).await;
    c.set_confidential(&m4.id, true).unwrap();
    assert!(c.db().has_job(JobKind::Report, &m4.id, &["cancelled"]).unwrap());
    c.set_confidential(&m4.id, false).unwrap();
    assert!(c.db().has_job(JobKind::Report, &m4.id, &["pending", "running", "done", "error"]).unwrap(), "summary restarted");
    c.shutdown();
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn meeting_deletion_without_path_traversal() {
    if run_in_child("meeting_deletion_without_path_traversal") {
        return;
    }
    let c = core("suppression-traversee", None);
    let marker = env().join("runs").join("temoin.txt");
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(&marker, "x").unwrap();
    for id in ["..", "../..", ".", "../runs", "a/../..", "/tmp", ""] {
        assert!(c.delete_meeting(id).is_err(), "{id:?} must be refused");
    }
    assert!(marker.exists() && env().join("steno").parent().unwrap().exists(), "no folder deleted");
    c.shutdown();
}

/// Last prompt received by the fake agent that contains `needle`.
fn last_prompt_with(needle: &str) -> Option<String> {
    let prompts = std::fs::read_to_string(env().join("fake-claude-prompts.log")).unwrap_or_default();
    prompts.lines().filter_map(|l| serde_json::from_str::<String>(l).ok()).rfind(|p| p.contains(needle))
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn confidential_and_asides_never_sent_to_the_agent() {
    if run_in_child("confidential_and_asides_never_sent_to_the_agent") {
        return;
    }
    let c = core("confidentiel-historique", None);
    let segment = |id: &str, text: &str| steno_core::db::NewSegment {
        meeting_id: id.into(),
        ts: steno_core::now_iso(),
        t0: Some(1.0),
        t1: Some(2.0),
        channel: "them".into(),
        speaker: "Eux".into(),
        text: text.into(),
        private: false,
        is_echo: false,
    };
    let request = |mid: &str, origin: &str, query: &str| Request {
        id: format!("{mid}-{origin}"),
        meeting_id: Some(mid.into()),
        created_at: steno_core::now_iso(),
        origin: origin.into(),
        intent: "search".into(),
        query: query.into(),
        context_seconds: None,
        tier: "search".into(),
        status: "done".into(),
        started_at: None,
        finished_at: None,
        error: None,
        summary: Some("trouvé".into()),
        answer_md: None,
        tools_used: vec![],
        project_id: None,
    };

    // Summary: the requests made in an aside are not in it.
    let m = c.start_meeting(Some("Revue Pégase".into())).await.unwrap();
    c.db().insert_segment(&segment(&m.id, "Le projet Pégase avance, livraison vendredi")).unwrap();
    c.db().insert_request(&request(&m.id, "voice", "où en est la livraison Pégase")).unwrap();
    c.db().insert_request(&request(&m.id, "hotkey", "quel est le salaire de Marie")).unwrap();
    c.stop_meeting().await.unwrap();
    wait_until("compte rendu", 60, || c.db().get_meeting(&m.id).unwrap().unwrap().status == "done").await;
    let p = last_prompt_with("Revue Pégase").expect("summary prompt");
    assert!(p.contains("Compte rendu à rédiger") && p.contains("où en est la livraison Pégase"));
    assert!(!p.contains("salaire de Marie"), "aside request missing from the summary");

    // History: no excerpt or summary from a confidential meeting.
    let conf = c.start_meeting(Some("Point RH Pégase".into())).await.unwrap();
    c.set_confidential(&conf.id, true).unwrap();
    c.db().insert_segment(&segment(&conf.id, "Pégase : rupture conventionnelle de Paul")).unwrap();
    c.stop_meeting().await.unwrap();
    c.db().save_report(&conf.id, "# Point RH\n\nPégase : rupture conventionnelle de Paul", None, None, false).unwrap();
    let r = c.ask_history("que sait-on de Pégase ?", "text").unwrap();
    let r = wait_request(&c, &r.id).await;
    assert_eq!(r.status, "done", "{:?}", r.error);
    let p = last_prompt_with("que sait-on de Pégase").expect("history prompt");
    assert!(p.contains("Revue Pégase"), "{p}");
    assert!(!p.contains("rupture conventionnelle") && !p.contains("Point RH"), "confidential meeting sent: {p}");
    c.shutdown();
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn appel_teams_propose_sans_demarrer_et_arret_a_la_voix() {
    if run_in_child("appel_teams_propose_sans_demarrer_et_arret_a_la_voix") {
        return;
    }
    // Petit rejeu : appel Teams, quelques phrases, puis « Sténo, arrête l'écoute. ».
    let file = env().join("arret-voix.jsonl");
    let lines = [
        r#"{"type":"teams_call","active":true,"title":"Point rapide"}"#,
        r#"{"type":"segment","ts":"2026-11-26T10:00:03+01:00","t0":1.0,"t1":3.0,"channel":"them","text":"On fait vite aujourd'hui.","private":false}"#,
        r#"{"type":"segment","ts":"2026-11-26T10:00:06+01:00","t0":4.0,"t1":6.0,"channel":"me","text":"D'accord, on garde le verrou de créneau.","private":false}"#,
        r#"{"type":"segment","ts":"2026-11-26T10:00:10+01:00","t0":8.0,"t1":10.0,"channel":"me","text":"Sténo, arrête l'écoute.","private":false}"#,
        // 2 s after the stop at speed 4: past the stop command's echo guard (STOP_FLUSH_AFTER).
        r#"{"type":"segment","ts":"2026-11-26T10:00:18+01:00","t0":16.0,"t1":18.0,"channel":"them","text":"Après l'arrêt : ne doit pas être enregistré.","private":false}"#,
    ];
    std::fs::write(&file, lines.join("\n") + "\n").unwrap();
    let c = core(
        "arret-voix",
        Some(SidecarSpec {
            program: env!("CARGO_BIN_EXE_steno").into(),
            args: vec!["replay".into(), file.display().to_string(), "--speed".into(), "4".into()],
        }),
    );
    let mut rx = c.subscribe();
    wait_until("appel Teams annoncé", 20, || c.live_state().call.active).await;
    // Une notification propose de démarrer ; aucune réunion n'est créée.
    let mut proposed = false;
    while let Ok(ev) = rx.try_recv() {
        if let steno_core::events::CoreEvent::Notify { title, .. } = ev {
            proposed |= title.contains("Appel Teams");
        }
    }
    assert!(proposed, "une notification doit proposer de démarrer l'écoute");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(c.db().live_meeting().unwrap().is_none());

    let m = c.start_meeting(None).await.unwrap();
    assert_eq!(m.title.as_deref(), Some("Point rapide"));
    wait_until("arrêt à la voix", 20, || c.db().get_meeting(&m.id).unwrap().unwrap().status != "live").await;
    let reqs = c.db().requests(&m.id).unwrap();
    assert!(reqs.iter().any(|r| r.intent == "stop" && r.status == "done"), "{reqs:?}");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let segs = c.db().segments(&m.id, true, true).unwrap();
    assert!(!segs.iter().any(|s| s.text.contains("ne doit pas")), "rien n'est enregistré après l'arrêt");
    c.shutdown();
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn stop_heard_from_the_loudspeakers_does_not_stop_listening() {
    if run_in_child("stop_heard_from_the_loudspeakers_does_not_stop_listening") {
        return;
    }
    // A remote participant says « Sténo, arrête l'écoute. »; without hardware echo cancellation
    // the microphone picks it up, and its `them` copy is transcribed a little later.
    let file = env().join("echo-stop.jsonl");
    let lines = [
        r#"{"type":"teams_call","active":true,"title":"Point écho"}"#,
        r#"{"type":"segment","ts":"2026-11-26T10:00:06+01:00","t0":4.0,"t1":6.0,"channel":"me","text":"D'accord, on garde le verrou de créneau.","private":false}"#,
        r#"{"type":"segment","ts":"2026-11-26T10:00:10+01:00","t0":8.0,"t1":10.0,"channel":"me","text":"Sténo, arrête l'écoute.","private":false}"#,
        r#"{"type":"segment","ts":"2026-11-26T10:00:10+01:00","t0":7.9,"t1":10.4,"channel":"them","text":"Sténo, arrête l'écoute.","private":false}"#,
        r#"{"type":"segment","ts":"2026-11-26T10:00:18+01:00","t0":16.0,"t1":18.0,"channel":"them","text":"On continue, la réunion n'est pas finie.","private":false}"#,
    ];
    std::fs::write(&file, lines.join("\n") + "\n").unwrap();
    let c = core(
        "echo-stop",
        Some(SidecarSpec {
            program: env!("CARGO_BIN_EXE_steno").into(),
            args: vec!["replay".into(), file.display().to_string(), "--speed".into(), "4".into()],
        }),
    );
    wait_until("appel Teams annoncé", 20, || c.live_state().call.active).await;
    let m = c.start_meeting(None).await.unwrap();
    wait_until("dernière phrase enregistrée", 20, || {
        c.db().segments(&m.id, true, true).unwrap().iter().any(|s| s.text.contains("pas finie"))
    })
    .await;
    assert_eq!(c.db().get_meeting(&m.id).unwrap().unwrap().status, "live", "the echoed stop must not end the meeting");
    let reqs = c.db().requests(&m.id).unwrap();
    assert!(!reqs.iter().any(|r| r.intent == "stop"), "{reqs:?}");
    let segs = c.db().segments(&m.id, true, true).unwrap();
    assert!(segs.iter().any(|s| s.channel == "me" && s.is_echo && s.text.contains("arrête")), "{segs:?}");
    c.stop_meeting().await.unwrap();
    c.shutdown();
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn appel_slack_et_apps_desactivees() {
    if run_in_child("appel_slack_et_apps_desactivees") {
        return;
    }
    // Rejeu : un appel Slack (nouveau format `call`), puis un appel Zoom.
    let file = env().join("slack.jsonl");
    let lines = [
        r#"{"type":"call","active":true,"app":"slack","title":"Huddle dans #equipe-flotte"}"#,
        r#"{"type":"segment","ts":"2026-11-27T10:00:03+01:00","t0":1.0,"t1":3.0,"channel":"them","text":"On regarde le ticket APP-1234 ?","private":false}"#,
        r#"{"type":"segment","ts":"2026-11-27T10:00:06+01:00","t0":4.0,"t1":6.0,"channel":"me","text":"Oui, on garde le verrou de créneau.","private":false}"#,
    ];
    std::fs::write(&file, lines.join("\n") + "\n").unwrap();
    let c = core("slack", Some(replay_sidecar(&file)));
    let mut rx = c.subscribe();
    wait_until("appel Slack annoncé", 20, || c.live_state().call.active).await;
    let st = c.live_state();
    assert_eq!(st.call.app.as_deref(), Some("slack"));
    assert_eq!(st.call.app_name.as_deref(), Some("Slack"));
    assert_eq!(st.call.title.as_deref(), Some("Huddle dans #equipe-flotte"));
    let mut notif = String::new();
    while let Ok(ev) = rx.try_recv() {
        if let steno_core::events::CoreEvent::Notify { title, .. } = ev {
            notif = title;
        }
    }
    assert_eq!(notif, "Appel Slack détecté");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(c.db().live_meeting().unwrap().is_none(), "jamais de démarrage automatique");

    let m = c.start_meeting(None).await.unwrap();
    assert_eq!(m.call_app.as_deref(), Some("slack"));
    assert_eq!(m.title.as_deref(), Some("Huddle dans #equipe-flotte"));
    wait_until("segments", 20, || c.db().segments(&m.id, true, true).unwrap().len() == 2).await;
    c.stop_meeting().await.unwrap();

    // Slack désactivé dans les réglages : l'appel n'est plus proposé.
    let mut s = c.settings();
    s.audio.call_apps.iter_mut().find(|a| a.id == "slack").unwrap().enabled = false;
    c.save_settings(s).unwrap();
    wait_until("appel oublié", 10, || !c.live_state().call.active).await;
    c.shutdown();
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[test]
fn liste_des_apps_surveillees() {
    let mut audio = steno_core::settings::AudioSettings::default();
    let ids: Vec<String> = steno_core::live::watch_list(&audio).into_iter().map(|a| a.id).collect();
    // FaceTime n'existe que sur macOS.
    let expected: &[&str] = if cfg!(target_os = "linux") {
        &["teams", "slack", "zoom", "webex", "discord"]
    } else {
        &["teams", "slack", "zoom", "webex", "discord", "facetime"]
    };
    assert_eq!(ids, expected, "navigateur désactivé par défaut");
    audio.call_apps.iter_mut().for_each(|a| a.enabled = a.id == "browser");
    let w = steno_core::live::watch_list(&audio);
    assert_eq!(w.len(), 1);
    assert!(w[0].bundles.iter().any(|b| b == "com.google.Chrome"));
    if cfg!(target_os = "linux") {
        // Linux : nom de l'exécutable (préfixe, sans casse) et identifiants Flatpak.
        assert!(w[0].bundles.iter().any(|b| b == "firefox"));
    }
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn agent_modele_et_reflexion_par_usage() {
    if run_in_child("agent_modele_et_reflexion_par_usage") {
        return;
    }
    use steno_core::settings::TierChoice;
    let c = core("par-usage", None);
    let mut s = c.settings();
    s.agent.tiers.search = TierChoice { agent: "grok".into(), model: "grok-4.7".into(), effort: "medium".into() };
    s.agent.tiers.summary = TierChoice { agent: "antigravity".into(), model: "gemini-4-neon-xhigh".into(), effort: "max".into() };
    c.save_settings(s).unwrap();

    // Listes de modèles lues depuis les CLI (faux) ; suggestions pour Claude Code.
    let agy: Vec<String> = c.list_models("antigravity").await.unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(agy, ["gemini-4-neon-xhigh", "gemini-3.8-flash-medium"]);
    assert_eq!(c.list_models("grok").await.unwrap()[0].id, "grok-4.7");
    assert!(c.list_models("claude-code").await.unwrap().iter().any(|m| m.id == "opus"));
    let agents = c.detect_agents().await;
    let grok = agents.iter().find(|a| a.id == "grok").unwrap();
    assert!(grok.installed && grok.lists_models && grok.efforts.contains(&"xhigh".to_string()));

    // Recherche → Grok, avec son modèle et sa réflexion.
    let m = c.start_meeting(Some("Point tarifs".into())).await.unwrap();
    let r = c.ask("où est géré le verrou de créneau ?", None, "text").unwrap();
    let r = wait_request(&c, &r.id).await;
    assert_eq!(r.status, "done", "{:?}", r.error);
    assert!(r.answer_md.unwrap().contains("(grok)"));
    // Other tests running in parallel may call the fake `grok` too (`--version`, `models`):
    // pick this request's call by its question, not the last line of the shared log.
    let joined = last_call("fake-grok.log", "où est géré le verrou de créneau ?");
    assert!(joined.contains("-m grok-4.7") && joined.contains("--effort medium"), "{joined}");
    assert!(joined.contains("--disallowed-tools"), "lecture seule : outils d'écriture interdits");
    assert_prompt_in_file(&joined, "où est géré le verrou de créneau ?");

    // Compte rendu → Antigravity, avec son modèle et sa réflexion.
    c.add_note(&m.id, "Marie corrige le APP-1234").unwrap();
    c.stop_meeting().await.unwrap();
    wait_until("compte rendu", 60, || c.db().get_meeting(&m.id).unwrap().unwrap().status == "done").await;
    let rep = c.db().get_report(&m.id).unwrap().unwrap();
    assert!(rep.markdown.contains("Compte rendu factice (agy)"));
    assert_eq!(rep.provider.as_deref(), Some("antigravity"));
    let joined = last_call("fake-agy.log", "Point tarifs");
    assert!(joined.contains("--model gemini-4-neon-xhigh") && joined.contains("--effort max"), "{joined}");
    assert_prompt_in_file(&joined, "Marie corrige le APP-1234");
    assert!(c.db().actions(&m.id).unwrap().iter().any(|a| a.owner.as_deref() == Some("Marie")));
    c.shutdown();
}

/// The prompt (`needle`) reached the fake Grok or Antigravity CLI through the prompt file only,
/// never through its arguments, and the file was removed after the run.
fn assert_prompt_in_file(joined: &str, needle: &str) {
    let (args, prompt) = joined.split_once(" --fake-prompt-file ").unwrap_or_else(|| panic!("no prompt file: {joined}"));
    assert!(prompt.contains(needle) && !args.contains(needle), "{joined}");
    let path = args.split("dans le fichier ").nth(1).and_then(|r| r.split(" : ").next()).unwrap();
    assert!(!std::path::Path::new(path).exists(), "{path} is removed after the run");
}

/// Last argument list (joined) logged in `file` by a fake agent CLI that contains `needle`.
/// The logs are shared by tests running in parallel: never rely on the last line alone.
fn last_call(file: &str, needle: &str) -> String {
    let log = std::fs::read_to_string(env().join(file)).unwrap();
    log.lines()
        .rev()
        .map(|l| serde_json::from_str::<Vec<String>>(l).unwrap().join(" "))
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no call with {needle:?} in {file}:\n{log}"))
}

/// Last argument list logged by the fake `codex` that contains `needle`.
fn last_codex_call(needle: &str) -> String {
    last_call("fake-codex.log", needle)
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn codex_agent_runs_read_only_with_its_model_and_effort() {
    if run_in_child("codex_agent_runs_read_only_with_its_model_and_effort") {
        return;
    }
    use steno_core::settings::TierChoice;
    let home = env().join("codex-home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.toml"), "model = \"gpt-x\"\n[profiles.fast]\nmodel = \"gpt-y\"\n").unwrap();
    let c = core("codex", None);
    let mut s = c.settings();
    s.agent.tiers.search = TierChoice { agent: "codex".into(), model: "gpt-x".into(), effort: "high".into() };
    s.agent.tiers.summary = TierChoice { agent: "codex".into(), model: "gpt-y".into(), effort: "low".into() };
    c.save_settings(s).unwrap();

    // Detection and models read from the fake CLI and its config.
    let agents = c.detect_agents().await;
    let codex = agents.iter().find(|a| a.id == "codex").unwrap();
    assert!(codex.installed, "{codex:?}");
    // Not "supported" until spike S3 has been run with the real CLI (docs/adapters.md).
    assert_eq!(codex.support, steno_core::agents::Support::Experimental);
    let models: Vec<String> = c.list_models("codex").await.unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(models, ["gpt-x", "gpt-y"]);

    // Search → Codex: read-only sandbox, MCP servers neutralised, model and effort passed.
    let m = c.start_meeting(Some("Point tarifs".into())).await.unwrap();
    let r = c.ask("où est géré le verrou de créneau ?", None, "text").unwrap();
    let r = wait_request(&c, &r.id).await;
    assert_eq!(r.status, "done", "{:?}", r.error);
    assert!(r.answer_md.unwrap().contains("(codex)"));
    let call = last_codex_call("-m gpt-x");
    assert!(call.starts_with("exec "), "{call}");
    assert!(call.contains("--sandbox read-only") && call.contains("mcp_servers={}"), "{call}");
    assert!(call.contains("model_reasoning_effort=\"high\""), "{call}");
    assert!(!call.starts_with("exec resume"), "the first request opens a new thread: {call}");

    // §5.6: a follow-up reuses the meeting's thread (`thread.started` → meeting → `exec resume`).
    let thread = c.db().get_meeting(&m.id).unwrap().unwrap().agent_session_id.unwrap();
    assert_eq!(thread, "th-1", "thread id read from the fake's `thread.started`");
    let r2 = c.ask("et dans quel fichier exactement ?", None, "text").unwrap();
    let r2 = wait_request(&c, &r2.id).await;
    assert_eq!(r2.status, "done", "{:?}", r2.error);
    let call = last_codex_call("-m gpt-x");
    assert!(call.starts_with("exec resume th-1 "), "{call}");
    assert!(call.contains("--sandbox read-only") && call.contains("mcp_servers={}"), "{call}");
    assert_eq!(c.db().get_meeting(&m.id).unwrap().unwrap().agent_session_id.as_deref(), Some("th-1"));

    // §5.6: "post that on Slack" is refused locally, without running Codex.
    let calls_before = std::fs::read_to_string(env().join("fake-codex.log")).unwrap().lines().count();
    let r3 = c.ask("Poste ça sur Slack", None, "text").unwrap();
    assert_eq!(r3.status, "refused");
    assert!(r3.tools_used.is_empty());
    let calls_after = std::fs::read_to_string(env().join("fake-codex.log")).unwrap().lines().count();
    assert_eq!(calls_before, calls_after, "a refused request never reaches the agent");

    // Report → Codex, parsed from the last message file.
    c.add_note(&m.id, "Marie corrige le APP-1234").unwrap();
    c.stop_meeting().await.unwrap();
    wait_until("compte rendu", 60, || c.db().get_meeting(&m.id).unwrap().unwrap().status == "done").await;
    let rep = c.db().get_report(&m.id).unwrap().unwrap();
    assert!(rep.markdown.contains("Compte rendu factice (codex)"), "{}", rep.markdown);
    assert_eq!(rep.provider.as_deref(), Some("codex"));
    let call = last_codex_call("-m gpt-y");
    assert!(call.contains("model_reasoning_effort=\"low\""), "{call}");
    assert!(c.db().actions(&m.id).unwrap().iter().any(|a| a.owner.as_deref() == Some("Marie")));
    c.shutdown();
}

#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn peripheriques_audio_et_signal() {
    if run_in_child("peripheriques_audio_et_signal") {
        return;
    }
    let c = core("peripheriques", Some(cat_sidecar()));
    let mut rx = c.subscribe();
    // Le simulateur annonce ses périphériques après `ready`.
    wait_until("liste des périphériques", 20, || !c.audio_devices().inputs.is_empty()).await;
    let d = c.audio_devices();
    assert_eq!(d.inputs.len(), 3);
    assert!(d.inputs.iter().any(|i| i.default && i.transport == "builtin"));
    assert!(d.outputs.iter().any(|o| o.transport == "bluetooth"));
    // Micro choisi + signal sur une sortie donnée : réglages acceptés et conservés.
    let mut s = c.settings();
    s.audio.input_device = Some("AirPodsPro-UID:input".into());
    s.audio.input_device_name = Some("AirPods Pro".into());
    s.voice.feedback_device = Some("AirPodsPro-UID:output".into());
    let s = c.save_settings(s).unwrap();
    assert_eq!(s.audio.input_device.as_deref(), Some("AirPodsPro-UID:input"));
    // Commande vocale pendant l'écoute → le sidecar joue le signal (pas l'app).
    let id = replay_fixture(&c).await;
    let mut played = None;
    while let Ok(ev) = rx.try_recv() {
        if let steno_core::events::CoreEvent::CommandDetected { played: p } = ev {
            played = Some(p);
        }
    }
    assert_eq!(played, Some(true));
    assert!(!c.db().requests(&id).unwrap().is_empty());
    c.shutdown();
}

/// Phase 2 : contexte, document joint et format de sortie perso arrivent dans la demande de
/// compte rendu ; la régénération produit une nouvelle version.
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn contexte_documents_et_format_du_compte_rendu() {
    if run_in_child("contexte_documents_et_format_du_compte_rendu") {
        return;
    }
    use base64::Engine;
    let c = core("contexte", None);
    let m = steno_core::model::Meeting {
        id: "ctx-1".into(),
        title: Some("Point Nova".into()),
        title_source: Some("user".into()),
        started_at: steno_core::now_iso(),
        ended_at: Some(steno_core::now_iso()),
        status: "done".into(),
        confidential: false,
        agent_provider: None,
        agent_session_id: None,
        correlation: Some(CorrelationMode::OnDemand),
        call_app: None,
        project_id: None,
    };
    c.db().insert_meeting(&m).unwrap();
    c.db()
        .insert_segment(&steno_core::db::NewSegment {
            meeting_id: m.id.clone(),
            ts: steno_core::now_iso(),
            t0: Some(1.0),
            t1: Some(4.0),
            channel: "them".into(),
            speaker: "Eux".into(),
            text: "On passe la TVA belge à 21 %, c'est validé.".into(),
            private: false,
            is_echo: false,
        })
        .unwrap();

    // Format perso enregistré dans les réglages, réutilisable.
    let mut s = c.settings();
    s.report.templates.push(steno_core::settings::CustomTemplate {
        id: String::new(),
        name: "Note COMEX".into(),
        instructions: "Trois puces maximum, ton exécutif.".into(),
    });
    let s = c.save_settings(s).unwrap();
    let fmt = s.report.templates[0].id.clone();
    assert_eq!(fmt, "perso-note-comex");
    assert!(c.report_templates().iter().any(|t| t.id == "mail" && t.builtin));
    assert!(c.report_templates().iter().any(|t| t.id == fmt && !t.builtin));

    let data = base64::engine::general_purpose::STANDARD.encode("Belgique : TVA à 19 % (règle 2025).\n");
    let f = c.add_context_file(&m.id, "regles-tva.md", &data).unwrap();
    assert_eq!((f.kind.as_str(), f.chars), ("texte", 35));
    assert!(c.add_context_file(&m.id, "photo.png", &data).is_err(), "format refusé");
    let huge = "A".repeat(steno_core::context::MAX_FILE_BYTES / 3 * 4 + 1024);
    let e = c.add_context_file(&m.id, "enorme.md", &huge).unwrap_err().to_string();
    assert!(e.contains("dépasse"), "size refused before decoding: {e}");
    let ctx = c.set_meeting_context(&m.id, "Réunion Nova : surveiller la TVA.", Some(&fmt)).unwrap();
    assert_eq!(ctx.files.len(), 1);
    assert!(c.set_meeting_context(&m.id, "x", Some("inconnu")).is_err());

    c.regenerate_report(&m.id).unwrap();
    wait_until("compte rendu", 60, || c.db().get_report(&m.id).unwrap().is_some()).await;
    let prompts = std::fs::read_to_string(env().join("fake-claude-prompts.log")).unwrap();
    let last: String = prompts
        .lines()
        .filter_map(|l| serde_json::from_str::<String>(l).ok())
        .rfind(|p| p.contains("Point Nova"))
        .expect("demande de compte rendu");
    assert!(last.contains("Réunion Nova : surveiller la TVA."));
    assert!(last.contains("Document « regles-tva.md »") && last.contains("TVA à 19 %"));
    assert!(last.contains("Format demandé « Note COMEX »") && last.contains("Trois puces maximum"));
    assert!(last.contains("Changements importants"));

    // Document retiré : il ne figure plus dans la demande suivante.
    c.delete_context_file(f.id).unwrap();
    assert!(c.meeting_context(&m.id).unwrap().files.is_empty());
    c.shutdown();
}

/// Délai laissé après la réunion pour ajouter du contexte : la rédaction attend, une modification
/// la repousse, « Rédiger maintenant » la lance.
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn delai_de_contexte_avant_la_redaction() {
    if run_in_child("delai_de_contexte_avant_la_redaction") {
        return;
    }
    let c = core("delai", None);
    let m = steno_core::model::Meeting {
        id: "delai-1".into(),
        title: Some("Point délai".into()),
        title_source: Some("user".into()),
        started_at: steno_core::now_iso(),
        ended_at: Some(steno_core::now_iso()),
        status: "processing".into(),
        confidential: false,
        agent_provider: None,
        agent_session_id: None,
        correlation: Some(CorrelationMode::OnDemand),
        call_app: None,
        project_id: None,
    };
    c.db().insert_meeting(&m).unwrap();
    c.db()
        .insert_segment(&steno_core::db::NewSegment {
            meeting_id: m.id.clone(),
            ts: steno_core::now_iso(),
            t0: Some(1.0),
            t1: Some(3.0),
            channel: "me".into(),
            speaker: "Moi".into(),
            text: "On valide la refonte.".into(),
            private: false,
            is_echo: false,
        })
        .unwrap();
    let start = steno_core::db::utc_in(20);
    c.db().enqueue_job_at(JobKind::Report, Some(&m.id), &serde_json::json!({}), Some(&start)).unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(c.db().get_report(&m.id).unwrap().is_none(), "la rédaction attend la fin du délai");
    assert_eq!(c.meeting_context(&m.id).unwrap().report_at.as_deref(), Some(start.as_str()));
    // Une modification du contexte repousse la rédaction d'au moins 30 s.
    c.set_meeting_context(&m.id, "Refonte du module de tarification.", None).unwrap();
    let pushed = c.meeting_context(&m.id).unwrap().report_at.unwrap();
    assert!(pushed > start, "{pushed} > {start}");
    // « Rédiger maintenant ».
    c.report_now(&m.id).unwrap();
    assert!(c.meeting_context(&m.id).unwrap().report_at.is_none());
    wait_until("compte rendu", 30, || c.db().get_report(&m.id).unwrap().is_some()).await;
    c.shutdown();
}

/// Phase 3 : réunion prévue avec participants ; l'écoute la reprend, et les participants
/// arrivent dans la demande de compte rendu.
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn reunion_prevue_reprise_et_participants() {
    if run_in_child("reunion_prevue_reprise_et_participants") {
        return;
    }
    let file = env().join("prevue.jsonl");
    let lines = [
        r#"{"type":"teams_call","active":true,"title":"Revue Nova"}"#,
        r#"{"type":"segment","ts":"2026-11-26T10:00:03+01:00","t0":1.0,"t1":3.0,"channel":"them","text":"Merci Inès pour la démo de la v2.","private":false}"#,
        r#"{"type":"segment","ts":"2026-11-26T10:00:06+01:00","t0":4.0,"t1":6.0,"channel":"me","text":"On valide la sortie de la v2 vendredi.","private":false}"#,
    ];
    std::fs::write(&file, lines.join("\n") + "\n").unwrap();
    let c = core("prevue", Some(replay_sidecar(&file)));
    wait_until("appel annoncé", 20, || c.live_state().call.active).await;

    // Prévue dans 10 min : reprise au démarrage de l'écoute.
    let at = steno_protocol::iso8601(&jiff::ZonedDateTime::now().checked_add(jiff::SignedDuration::from_mins(10)).unwrap());
    let planned = c.plan_meeting("Revue Nova", &at, None).unwrap();
    assert_eq!(planned.status, "planned");
    assert!(c.upcoming(7).await.unwrap().planned.iter().any(|m| m.id == planned.id));
    let people = [("Inès Martin", Some("ines@exemple.fr")), ("Paul Durand", None)]
        .iter()
        .map(|(n, e)| steno_core::planning::Participant { name: n.to_string(), email: e.map(String::from), source: "manual".into() })
        .collect::<Vec<_>>();
    assert_eq!(c.set_participants(&planned.id, &people).unwrap().len(), 2);
    c.set_meeting_context(&planned.id, "Revue de la v2 de Nova.", None).unwrap();

    let m = c.start_meeting(None).await.unwrap();
    assert_eq!(m.id, planned.id, "la réunion prévue est reprise");
    assert_eq!(m.status, "live");
    assert_eq!(m.call_app.as_deref(), Some("teams"));
    wait_until("phrases reçues", 20, || c.db().segments(&m.id, true, true).unwrap().len() == 2).await;
    c.stop_meeting().await.unwrap();
    c.report_now(&m.id).unwrap();
    wait_until("compte rendu", 60, || c.db().get_report(&m.id).unwrap().is_some()).await;
    let prompts = std::fs::read_to_string(env().join("fake-claude-prompts.log")).unwrap();
    let last: String = prompts
        .lines()
        .filter_map(|l| serde_json::from_str::<String>(l).ok())
        .rfind(|p| p.contains("Compte rendu à rédiger") && p.contains("Revue Nova"))
        .expect("demande de compte rendu");
    assert!(last.contains("## Participants invités") && last.contains("- Inès Martin") && last.contains("- Paul Durand"));
    assert!(last.contains("Revue de la v2 de Nova."));
    // Une réunion qui a démarré n'est plus « à venir ».
    assert!(!c.upcoming(7).await.unwrap().planned.iter().any(|x| x.id == m.id));
    c.shutdown();
}

/// "In-person meeting" from the UI: the `inPerson` argument is camelCase, as the Tauri command
/// (`in_person: Option<bool>`) expects. The HTTP dispatcher must read the same name, otherwise
/// the e2e tests hide a regression in the app.
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn in_person_meeting_through_dispatcher() {
    if run_in_child("in_person_meeting_through_dispatcher") {
        return;
    }
    let c = core("presentiel", None);
    let m = steno_core::api::dispatch(&c, "start_meeting", serde_json::json!({ "inPerson": true })).await.unwrap();
    assert_eq!(m["call_app"], "room", "{m}");
    c.stop_meeting().await.unwrap();
    c.shutdown();
}

/// A meeting started in a project gets the project's language from the first command sent to
/// the audio sidecar; without a project, the settings' language.
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
#[tokio::test(flavor = "multi_thread")]
async fn project_language_sent_to_the_sidecar() {
    if run_in_child("project_language_sent_to_the_sidecar") {
        return;
    }
    let log = env().join("sidecar-commands.jsonl");
    let script = r#"
while IFS= read -r command; do
    printf '%s\n' "$command" >> "$1"
    case "$command" in
        *'"cmd":"start"'*) printf '%s\n' '{"type":"state","state":"listening"}' ;;
        *'"cmd":"stop"'*) printf '%s\n' '{"type":"state","state":"stopped"}' ;;
        *'"cmd":"shutdown"'*) exit 0 ;;
    esac
done
"#;
    let c = core(
        "project-language",
        Some(SidecarSpec {
            program: "sh".into(),
            args: vec!["-c".into(), script.into(), "fake-sidecar".into(), log.display().to_string()],
        }),
    );
    let p = c.create_project("Acme").unwrap().project.id;
    c.update_project(p, "Acme", "", None, Some("en")).unwrap();
    let starts = || -> Vec<serde_json::Value> {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|v| v["cmd"] == "start")
            .collect()
    };

    let m = c.start_meeting_in(Some("Weekly Acme".into()), false, Some(p)).await.unwrap();
    assert_eq!(m.project_id, Some(p), "the project is set before the capture starts");
    wait_until("start sent", 20, || !starts().is_empty()).await;
    assert_eq!(starts()[0]["language"], "en");
    c.stop_meeting().await.unwrap();

    c.start_meeting(Some("Point interne".into())).await.unwrap();
    wait_until("second start sent", 20, || starts().len() == 2).await;
    assert_eq!(starts()[1]["language"], "fr", "settings' language without a project");
    c.stop_meeting().await.unwrap();

    // Default retranscription (`auto`): the live hint follows the interface language.
    let mut s = c.settings();
    assert_eq!(s.audio.final_transcription, "auto");
    s.profile.language = "en".into();
    c.save_settings(s).unwrap();
    c.start_meeting(Some("Daily stand-up".into())).await.unwrap();
    wait_until("third start sent", 20, || starts().len() == 3).await;
    assert_eq!(starts()[2]["language"], "en", "interface language with the default retranscription");
    c.stop_meeting().await.unwrap();
    c.shutdown();
}
