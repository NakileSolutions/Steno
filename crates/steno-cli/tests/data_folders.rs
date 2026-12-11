//! Data folders written by released versions (`fixtures/data-folders/<version>/`, made by
//! `fixtures/data-folders/generate.sh`), opened with the current core: an update keeps the
//! user's meetings, transcripts, reports, actions, projects, search and settings.
//!
//! A migration's own test inserts the rows its author thought of; these folders hold what the
//! released code really wrote (defaults that changed since, NULLs no longer written, settings in
//! an older shape).
#![cfg(test)]

#[path = "support/fake_bin.rs"]
mod fake_bin;

use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const TOKEN: &str = "data-folders-0123456789abcdef0123456789";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

fn steno(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_steno"));
    c.env("STENO_HOME", home)
        .env("PATH", fake_bin::path())
        .env_remove("ANTHROPIC_API_KEY")
        .env("RUST_LOG", "warn")
        .env("STENO_SERVE_TOKEN", TOKEN)
        .env("LANGUAGE", "fr");
    c
}

/// The released versions' folders, oldest first.
fn folders() -> Vec<(String, PathBuf)> {
    let mut v: Vec<(Vec<u64>, String, PathBuf)> = std::fs::read_dir(root().join("fixtures/data-folders"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            let version = name.strip_prefix('v').unwrap_or_else(|| panic!("{name}: a folder is named after its tag (vX.Y.Z)"));
            let key = version.split('.').map(|n| n.parse().unwrap_or_else(|_| panic!("{name}: not a version"))).collect();
            (key, name, p)
        })
        .collect();
    v.sort();
    assert!(!v.is_empty(), "no data folder in fixtures/data-folders");
    v.into_iter().map(|(_, name, p)| (name, p)).collect()
}

/// Schema version of the current core: one migration per file.
fn latest_schema() -> i64 {
    let dir = root().join("crates/steno-core/src/db/migrations");
    let n = std::fs::read_dir(dir).unwrap().filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "sql")).count();
    i64::try_from(n).unwrap()
}

fn user_version(db: &Path) -> i64 {
    rusqlite::Connection::open(db).unwrap().pragma_query_value(None, "user_version", |r| r.get(0)).unwrap()
}

/// Tables with their columns, and index names: what the core's queries rely on.
fn schema(db: &Path) -> BTreeMap<String, Vec<String>> {
    let c = rusqlite::Connection::open(db).unwrap();
    let mut out = BTreeMap::new();
    let objects: Vec<(String, String)> = c
        .prepare("SELECT type, name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for (kind, name) in objects {
        let columns: Vec<String> = if kind == "table" {
            let mut cols: Vec<String> = c
                .prepare(&format!("SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info('{name}')"))
                .unwrap()
                .query_map([], |r| {
                    Ok(format!(
                        "{} {} notnull={} default={:?} pk={}",
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, i64>(4)?
                    ))
                })
                .unwrap()
                .map(Result::unwrap)
                .collect();
            cols.sort();
            cols
        } else {
            vec![]
        };
        out.insert(format!("{kind} {name}"), columns);
    }
    out
}

struct Server(std::process::Child, u16);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Server {
    fn start(home: &Path) -> Server {
        let mut child =
            steno(home).args(["serve", "--port", "0"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        let stderr = child.stderr.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        // Keeps draining stderr so the server never blocks on a full pipe.
        std::thread::spawn(move || {
            let mut tx = Some(tx);
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let port = line
                    .split("http://127.0.0.1:")
                    .nth(1)
                    .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next()?.parse::<u16>().ok());
                if let Some(port) = port
                    && let Some(tx) = tx.take()
                {
                    let _ = tx.send(port);
                }
            }
        });
        let port = rx.recv_timeout(Duration::from_secs(30)).expect("the server did not announce its port");
        Server(child, port)
    }

    /// Calls an API command; panics unless it answers 200.
    fn call(&self, cmd: &str, args: Value) -> Value {
        let body = args.to_string();
        let mut s = std::net::TcpStream::connect(("127.0.0.1", self.1)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        write!(
            s,
            "POST /api/invoke/{cmd} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nX-Steno-Token: {TOKEN}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        let code: u16 = resp[9..12].parse().unwrap();
        let body = resp.split("\r\n\r\n").nth(1).unwrap_or("");
        assert_eq!(code, 200, "{cmd}: {body}");
        serde_json::from_str(body).unwrap_or_else(|e| panic!("{cmd}: {e}: {body}"))
    }
}

fn texts(v: &Value, field: &str) -> Vec<String> {
    v.as_array().unwrap().iter().map(|x| x[field].as_str().unwrap_or_default().to_string()).collect()
}

/// Opens one released version's folder (a copy) with the current core and reads everything back.
fn check_folder(name: &str, folder: &Path, latest: i64) {
    let dir = tempfile::Builder::new().prefix("steno-data-folder-").tempdir().unwrap();
    let home = dir.path();
    let db = home.join("steno.db");
    std::fs::copy(folder.join("steno.db"), &db).unwrap();
    let old = user_version(&db);
    assert!(old > 0 && old <= latest, "{name}: schema {old}");

    {
        let api = Server::start(home);
        let meetings = api.call("list_meetings", serde_json::json!({}));
        let titles = texts(&meetings, "title");
        assert_eq!(titles.len(), 2, "{name}: {titles:?}");
        let find = |title: &str| {
            meetings.as_array().unwrap().iter().find(|m| m["title"] == title).unwrap_or_else(|| panic!("{name}: no {title}")).clone()
        };
        let daily = find("Daily ORION");
        let secret = find("Point budget Brindille");
        assert_eq!(daily["confidential"], false, "{name}");
        assert_eq!(secret["confidential"], true, "{name}: the confidential meeting stays confidential");
        let id = daily["id"].as_str().unwrap();

        // The whole meeting: report, decisions, actions (one done), notes, named speaker.
        let m = api.call("get_meeting", serde_json::json!({ "id": id }));
        let report = m["report"]["markdown"].as_str().unwrap_or_default();
        assert!(report.contains("## Décisions") && report.contains("APP-1234"), "{name}: {report}");
        assert_eq!(texts(&m["decisions"], "text"), ["garder le verrou de créneau côté ms-booking jusqu'à la v2"], "{name}");
        let actions: Vec<(String, String)> = m["actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| (a["text"].as_str().unwrap().to_string(), a["status"].as_str().unwrap().to_string()))
            .collect();
        assert!(actions.contains(&("Corriger le APP-1234 (verrou de créneau)".into(), "done".into())), "{name}: {actions:?}");
        assert!(actions.iter().any(|(_, s)| s == "open"), "{name}: {actions:?}");
        assert!(texts(&m["notes"], "text").contains(&"Relancer Paul sur la reprise des données.".to_string()), "{name}: {}", m["notes"]);
        let marie = m["speakers"].as_array().unwrap().iter().any(|s| s["label"] == "Eux" && s["display_name"] == "Marie");
        assert!(marie, "{name}: {}", m["speakers"]);

        // The transcript, sentence by sentence.
        let transcript = api.call("get_transcript", serde_json::json!({ "id": id }));
        let sentences = texts(&transcript, "text");
        assert!(sentences.len() > 400, "{name}: {} sentences", sentences.len());
        assert_eq!(sentences[0], "Je vais pairer avec Paul sur la reprise des données clients.", "{name}");

        // Across meetings: actions, decisions, full-text search.
        let all_actions = api.call("list_actions", serde_json::json!({}));
        assert!(texts(&all_actions, "status").contains(&"done".to_string()), "{name}: {all_actions}");
        let decisions = texts(&api.call("list_decisions", serde_json::json!({})), "text");
        assert!(decisions.contains(&"décaler la refonte du portail à l'été".to_string()), "{name}: {decisions:?}");
        let hits = api.call("search", serde_json::json!({ "query": "Brindille" }));
        let hit_ids = texts(&hits, "meeting_id");
        assert!(hit_ids.iter().any(|h| h == id), "{name}: {hits}");
        assert!(texts(&hits, "snippet").iter().any(|s| s.contains("support Brindille")), "{name}: {hits}");

        // The project, from the version that brought projects.
        let projects = api.call("list_projects", serde_json::json!({}));
        let had_projects = rusqlite::Connection::open(folder.join("steno.db"))
            .unwrap()
            .query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'projects'", [], |r| r.get::<_, i64>(0))
            .unwrap()
            == 1;
        if had_projects {
            let p = &projects[0];
            assert_eq!((p["name"].as_str(), p["meeting_count"].as_i64()), (Some("Brindille"), Some(1)), "{name}: {projects}");
            assert_eq!(daily["project_id"], p["id"], "{name}");
        } else {
            assert_eq!(projects, serde_json::json!([]), "{name}");
        }

        // The user's settings (`team-settings.toml`), not today's defaults.
        let s = api.call("get_settings", serde_json::json!({}));
        assert_eq!(s["report"]["context_delay_s"], 45, "{name}: {}", s["report"]);
        assert_eq!(s["report"]["ask_context_on_stop"], false, "{name}");
        assert!(texts(&s["report"]["templates"], "id").contains(&"retro-orion".to_string()), "{name}: {}", s["report"]);
        assert_eq!(s["updates"]["check"], false, "{name}: {}", s["updates"]);
    }

    // Every migration ran, to the same schema as a new install, on a sound database.
    assert_eq!(user_version(&db), latest, "{name}");
    let fresh = tempfile::Builder::new().prefix("steno-data-folder-fresh-").tempdir().unwrap();
    assert!(steno(fresh.path()).arg("meetings").output().unwrap().status.success());
    let new_install = schema(&fresh.path().join("steno.db"));
    assert!(new_install.contains_key("table meetings"), "{new_install:?}");
    assert_eq!(schema(&db), new_install, "{name}: the migrated schema differs from a new install's");
    let c = rusqlite::Connection::open(&db).unwrap();
    let integrity: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
    assert_eq!(integrity, "ok", "{name}");
    let orphans: i64 = c.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0)).unwrap();
    assert_eq!(orphans, 0, "{name}: rows pointing to nothing");
    drop(c);

    // The copy made just before migrating, as an update makes it.
    if old < latest {
        let backups: Vec<String> =
            std::fs::read_dir(home.join("backups")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        assert!(backups.iter().any(|b| b.starts_with(&format!("avant-migration-v{old}-"))), "{name}: {backups:?}");
    }

    // `steno doctor` finds nothing wrong with the data (the audio capture is not part of these tests).
    let out = steno(home).arg("doctor").output().unwrap();
    let report = String::from_utf8_lossy(&out.stdout);
    for check in ["Base de données", "Sauvegardes"] {
        assert!(report.lines().any(|l| l.starts_with("✅") && l.contains(check)), "{name}: {check}\n{report}");
    }

    // The `.steno` file that version exported imports into a new install.
    let exported = folder.join("daily.steno");
    if exported.exists() {
        let other = tempfile::Builder::new().prefix("steno-data-folder-import-").tempdir().unwrap();
        let out = steno(other.path()).arg("import").arg(&exported).output().unwrap();
        assert!(out.status.success(), "{name}: {}", String::from_utf8_lossy(&out.stderr));
        let api = Server::start(other.path());
        let meetings = api.call("list_meetings", serde_json::json!({}));
        assert_eq!(texts(&meetings, "title"), ["Daily ORION"], "{name}");
        let id = meetings[0]["id"].as_str().unwrap();
        let sentences = texts(&api.call("get_transcript", serde_json::json!({ "id": id })), "text");
        assert!(sentences.len() > 400, "{name}: {} sentences", sentences.len());
        let m = api.call("get_meeting", serde_json::json!({ "id": id }));
        assert!(m["report"]["markdown"].as_str().unwrap_or_default().contains("## Décisions"), "{name}: {}", m["report"]);
    }
}

#[test]
fn data_folders_of_released_versions_open_with_the_current_core() {
    let latest = latest_schema();
    // One thread per folder: each runs its own servers and data folder.
    let handles: Vec<_> =
        folders().into_iter().map(|(name, folder)| std::thread::spawn(move || check_folder(&name, &folder, latest))).collect();
    let failed = handles.into_iter().filter_map(|h| h.join().err()).count();
    assert_eq!(failed, 0, "{failed} data folder(s) failed (see the messages above)");
}
