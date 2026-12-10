#![cfg(test)]
//! Evaluation of the local AI's summaries (#507, `docs/local-model.md`): the 45-minute synthetic
//! daily (`fixtures/daily-45min.jsonl`, made-up meeting) goes through the whole pipeline (replay,
//! asides, notes, summary job) with the local AI as the main engine, and the summary is scored
//! against `fixtures/daily-45min-reference.json`.
//!
//! Ignored: it needs the real helper and a downloaded model, and takes minutes. Run it with:
//!
//! ```text
//! make llm   # or: GGML_AVX2=ON … cargo build --release -p steno-llm
//! STENO_LLM=$PWD/target/release/steno-llm-runner STENO_EVAL_MODEL=ministral-3-8b \
//!   STENO_EVAL_MODELS=<folder holding the .gguf files> \
//!   cargo test -p steno-cli --test local_eval -- --ignored --nocapture
//! ```
//!
//! The test itself runs in a debug build (`STENO_LLM` is only read with debug assertions); the
//! helper it points to is the release build, which does the work.
//!
//! The scores are written to `STENO_EVAL_OUT` (default `target/local-eval-<model>.json`).
//! `STENO_EVAL_DB=<eval.db>` scores the summary of an earlier run again, without the model.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use steno_core::core::{Core, CoreOptions};
use steno_core::db::Db;
use steno_core::live::SidecarSpec;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

/// Accents, case and punctuation ignored.
fn norm(s: &str) -> String {
    let folded: String = s
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c if c.is_alphanumeric() => c,
            _ => ' ',
        })
        .collect();
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the summary produced: its Markdown, decisions and actions (owner, text, due).
#[derive(Debug, Default, Clone, serde::Serialize)]
struct Produced {
    markdown: String,
    decisions: Vec<String>,
    actions: Vec<(Option<String>, String, Option<String>)>,
}

/// Scores of one summary; `passed` applies the threshold of `docs/local-model.md`.
#[derive(Debug, Clone, serde::Serialize)]
struct Score {
    sections: f64,
    decision_recall: f64,
    action_recall: f64,
    owner_accuracy: f64,
    due_accuracy: f64,
    action_precision: f64,
    invented_owners: usize,
    forbidden_found: Vec<String>,
    language_ok: bool,
    structured: bool,
    score: f64,
    passed: bool,
}

/// Minimum score, out of 100, with no forbidden fact, no invented owner, a structured block and
/// the right language.
const THRESHOLD: f64 = 70.0;

fn matches(text: &str, all: &[serde_json::Value]) -> bool {
    let t = norm(text);
    all.iter().filter_map(|w| w.as_str()).all(|w| t.contains(&norm(w)))
}

fn same(a: Option<&str>, b: Option<&str>) -> bool {
    let n = |x: Option<&str>| x.map(norm).filter(|x| !x.is_empty() && x != "null").map(|x| if x == "me" { "moi".to_string() } else { x });
    match (n(a), n(b)) {
        (None, None) => true,
        (Some(a), Some(b)) => a.contains(&b) || b.contains(&a),
        _ => false,
    }
}

fn score(reference: &serde_json::Value, p: &Produced) -> Score {
    let md = norm(&p.markdown);
    let list = |k: &str| reference[k].as_array().cloned().unwrap_or_default();
    let sections = list("sections");
    let sections_found = sections.iter().filter_map(|s| s.as_str()).filter(|s| md.contains(&norm(s))).count();
    let sections = if sections.is_empty() { 1.0 } else { sections_found as f64 / sections.len() as f64 };
    let decisions = list("decisions");
    let found =
        decisions.iter().filter(|d| p.decisions.iter().any(|x| matches(x, d["all"].as_array().map(Vec::as_slice).unwrap_or(&[])))).count();
    let decision_recall = if decisions.is_empty() { 1.0 } else { found as f64 / decisions.len() as f64 };
    let actions = list("actions");
    let (mut hit, mut owner_ok, mut due_ok) = (0usize, 0usize, 0usize);
    let mut used = vec![false; p.actions.len()];
    for a in &actions {
        let all = a["all"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        if let Some(i) = p.actions.iter().enumerate().position(|(i, x)| !used[i] && matches(&x.1, all)) {
            used[i] = true;
            hit += 1;
            owner_ok += usize::from(same(p.actions[i].0.as_deref(), a["owner"].as_str()));
            due_ok += usize::from(same(p.actions[i].2.as_deref(), a["due"].as_str()));
        }
    }
    let action_recall = if actions.is_empty() { 1.0 } else { hit as f64 / actions.len() as f64 };
    let owner_accuracy = if hit == 0 { 0.0 } else { owner_ok as f64 / hit as f64 };
    let due_accuracy = if hit == 0 { 0.0 } else { due_ok as f64 / hit as f64 };
    let action_precision = if p.actions.is_empty() { 0.0 } else { hit as f64 / p.actions.len() as f64 };
    let people: Vec<String> = list("known_people").iter().filter_map(|x| x.as_str()).map(norm).collect();
    let invented_owners = p
        .actions
        .iter()
        .filter_map(|a| a.0.as_deref())
        .map(norm)
        .filter(|o| !o.is_empty() && o != "me" && !people.iter().any(|k| o.split(' ').any(|w| w == k)))
        .count();
    let everything =
        format!("{} {} {}", md, norm(&p.decisions.join(" ")), norm(&p.actions.iter().map(|a| a.1.clone()).collect::<Vec<_>>().join(" ")));
    let forbidden_found: Vec<String> =
        list("forbidden").iter().filter_map(|x| x.as_str()).filter(|f| everything.contains(&norm(f))).map(String::from).collect();
    let lang = reference["language"].as_str().unwrap_or("fr");
    let words: Vec<&str> = md.split(' ').collect();
    // Function words of the expected language only: a summary in the other one fails.
    let (fr, en): (&[&str], &[&str]) = (&["le", "la", "les", "des", "et", "pour", "sur", "est"], &["the", "and", "of", "to", "for", "is"]);
    let (mine, other) = if lang == "fr" { (fr, en) } else { (en, fr) };
    let count = |m: &[&str]| words.iter().filter(|w| m.contains(w)).count();
    let language_ok = count(mine) as f64 / words.len().max(1) as f64 > 0.04 && count(mine) > 2 * count(other);
    let structured = !p.markdown.contains("```json") && (!p.decisions.is_empty() || !p.actions.is_empty());
    let score = 100.0
        * (0.15 * sections
            + 0.20 * decision_recall
            + 0.30 * action_recall
            + 0.15 * owner_accuracy
            + 0.10 * due_accuracy
            + 0.10 * action_precision);
    let passed = score >= THRESHOLD && invented_owners == 0 && forbidden_found.is_empty() && language_ok && structured;
    Score {
        sections,
        decision_recall,
        action_recall,
        owner_accuracy,
        due_accuracy,
        action_precision,
        invented_owners,
        forbidden_found,
        language_ok,
        structured,
        score: (score * 10.0).round() / 10.0,
        passed,
    }
}

/// The reference, in the language of the evaluation (`STENO_EVAL_LANG`: `fr`, the default, or
/// `en`: the same French meeting summarized in English).
fn reference_in(lang: &str) -> serde_json::Value {
    let mut r: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root().join("fixtures/daily-45min-reference.json")).unwrap()).unwrap();
    if let Some(over) = r.get(lang).cloned().and_then(|o| o.as_object().cloned()) {
        for (k, v) in over {
            r[k] = v;
        }
    }
    r
}

fn eval_lang() -> String {
    std::env::var("STENO_EVAL_LANG").unwrap_or_else(|_| "fr".into())
}

fn reference() -> serde_json::Value {
    reference_in(&eval_lang())
}

#[test]
fn scoring_follows_the_reference() {
    let r = reference();
    let perfect = Produced {
        markdown: "# Daily ORION\n## En bref\nPoint sur le verrou de créneau et l'export.\n## Décisions\n- x\n## Actions\n- y\n## Questions ouvertes\n- Aucune".into(),
        decisions: vec!["On garde le verrou de créneau dans ms-booking jusqu'à la v2".into()],
        actions: vec![
            (Some("Marie".into()), "Corriger APP-1234".into(), Some("vendredi".into())),
            (Some("Moi".into()), "Mettre à jour la page Confluence de l'export Brindille".into(), Some("jeudi".into())),
            (Some("Marie".into()), "Relancer le support Brindille".into(), Some("cet après-midi".into())),
        ],
    };
    let s = score(&r, &perfect);
    assert!(s.passed && s.score > 99.0, "{s:?}");
    // In English, the same meeting.
    let en = reference_in("en");
    let english = Produced {
        markdown: "# Daily ORION\n## Summary\nThe slot lock and the export.\n## Decisions\n- x\n## Actions\n- y\n## Open questions\n- None"
            .into(),
        decisions: vec!["Keep the slot lock in ms-booking until v2".into()],
        actions: vec![
            (Some("Marie".into()), "Fix APP-1234".into(), Some("Friday".into())),
            (Some("Me".into()), "Update the Confluence page on the Brindille export".into(), Some("by Thursday".into())),
            (Some("Marie".into()), "Follow up with Brindille support".into(), Some("this afternoon".into())),
        ],
    };
    let s = score(&en, &english);
    assert!(s.passed && s.score > 99.0, "{s:?}");
    assert!(!score(&en, &perfect).passed, "a French summary when English was asked fails");
    let mut bad = perfect.clone();
    bad.actions[0].0 = Some("Lucas".into());
    bad.markdown.push_str("\n- Réserver la salle pour vendredi");
    let s = score(&r, &bad);
    assert!(!s.passed, "{s:?}");
    assert_eq!((s.invented_owners, s.forbidden_found.len()), (1, 1));
    let s = score(&r, &Produced { markdown: "# Daily\nRien.".into(), ..Default::default() });
    assert!(!s.passed && s.score < 10.0, "{s:?}");
}

const CHILD: &str = "STENO_LOCAL_EVAL_CHILD";

#[test]
#[ignore = "needs the steno-llm helper and a downloaded model; takes minutes"]
fn local_summary_meets_the_threshold() {
    let model = std::env::var("STENO_EVAL_MODEL").unwrap_or_else(|_| "ministral-3-8b".into());
    if let Some(db) = std::env::var_os("STENO_EVAL_DB") {
        let db = Db::open(Path::new(&db)).unwrap();
        let id = db.list_meetings(&Default::default()).unwrap().into_iter().next().expect("a meeting").meeting.id;
        report(&model, &db, &id, None);
        return;
    }
    if std::env::var_os(CHILD).is_none() {
        // The core reads its data folder and the helper from the environment: run in a child.
        let helper = std::env::var_os("STENO_LLM").expect("STENO_LLM: path of the steno-llm helper");
        let models = PathBuf::from(std::env::var_os("STENO_EVAL_MODELS").expect("STENO_EVAL_MODELS: folder of the .gguf files"));
        let home = std::env::temp_dir().join(format!("steno-local-eval-{model}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("models/llm")).unwrap();
        for e in std::fs::read_dir(&models).unwrap().flatten() {
            if e.path().extension().is_some_and(|x| x == "gguf") {
                let link = home.join("models/llm").join(e.file_name());
                #[cfg(unix)]
                std::os::unix::fs::symlink(e.path(), link).unwrap();
                // Windows: a symbolic link needs a privilege; a hard link, else a copy (another drive).
                #[cfg(not(unix))]
                std::fs::hard_link(e.path(), &link).or_else(|_| std::fs::copy(e.path(), &link).map(drop)).unwrap();
            }
        }
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let path =
            std::env::join_paths(std::iter::once(root().join("fixtures/fake-bin")).chain(std::env::split_paths(&inherited))).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["local_summary_meets_the_threshold", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .env("STENO_HOME", &home)
            .env("STENO_LLM", helper)
            .env("PATH", path)
            .status()
            .unwrap();
        assert!(status.success(), "the evaluation failed (see above)");
        return;
    }
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    rt.block_on(evaluate(&model));
}

async fn evaluate(model: &str) {
    let home = PathBuf::from(std::env::var_os("STENO_HOME").unwrap());
    let sidecar = SidecarSpec {
        program: env!("CARGO_BIN_EXE_steno").into(),
        args: vec!["replay".into(), root().join("fixtures/daily-45min.jsonl").display().to_string(), "--speed".into(), "0".into()],
    };
    let c = Core::new(Db::open(&home.join("eval.db")).unwrap(), CoreOptions { hook_exe: None, sidecar: Some(sidecar) }).unwrap();
    let mut s = c.settings();
    (s.report.auto_summary, s.report.context_delay_s, s.report.ask_context_on_stop) = (true, 0, false);
    s.profile.language = eval_lang();
    s.agent.provider = "local".into();
    s.agent.local_model = model.into();
    s.audio.vocabulary = vec!["ms-booking".into(), "ORION".into(), "Brindille".into(), "Confluence".into()];
    c.save_settings(s).unwrap();
    // The model files are linked in by hand: checked once, as after a download.
    assert!(steno_core::local_model::verify_installed(model).unwrap(), "{model}: checksum differs from the catalogue");
    c.start_background();
    let started = Instant::now();
    while !c.live_state().call.active {
        assert!(started.elapsed() < Duration::from_secs(30), "the replayed call never started");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let id = c.start_meeting(None).await.unwrap().id;
    let segments = 488;
    while c.db().segments(&id, true, true).unwrap().len() < segments {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    c.stop_meeting().await.unwrap();
    let t = Instant::now();
    loop {
        let m = c.db().get_meeting(&id).unwrap().unwrap();
        if m.status == "done" || m.status == "error" {
            assert_eq!(m.status, "done", "the summary failed");
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(4 * 3600), "no summary after 4 hours");
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    let minutes = t.elapsed().as_secs_f64() / 60.0;
    let passed = report(model, c.db(), &id, Some(minutes));
    c.shutdown();
    assert!(passed, "below the threshold of docs/local-model.md");
}

/// Scores the summary of meeting `id`, prints and writes the results; `true` when it passes.
fn report(model: &str, db: &Db, id: &str, minutes: Option<f64>) -> bool {
    let report = db.get_report(id).unwrap().unwrap();
    let produced = Produced {
        markdown: report.markdown.clone(),
        decisions: db.decisions(id).unwrap().into_iter().map(|d| d.text).collect(),
        actions: db.actions(id).unwrap().into_iter().map(|a| (a.owner, a.text, a.due)).collect(),
    };
    let s = score(&reference(), &produced);
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let out = serde_json::json!({
        "model": model,
        "language": eval_lang(),
        "minutes": minutes.map(|m| (m * 10.0).round() / 10.0),
        "machine": format!("{} {}, {cores} cores", std::env::consts::OS, std::env::consts::ARCH),
        "score": s,
        "produced": produced,
    });
    let file = std::env::var_os("STENO_EVAL_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("target").join(format!("local-eval-{model}-{}.json", eval_lang())));
    let _ = std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")));
    std::fs::write(&file, serde_json::to_string_pretty(&out).unwrap()).unwrap();
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
    s.passed
}
