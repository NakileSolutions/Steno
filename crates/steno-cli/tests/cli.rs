//! Tests fonctionnels : le binaire `steno` lancé en sous-processus, comme par un dev.
//! Un seul dossier de données est préparé par `steno simulate` (daily de 45 min, faux agent).
#![cfg(test)]

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

/// API token of the `steno serve` instances started by these tests.
const TOKEN: &str = "cli-tests-0123456789abcdef0123456789";

/// A `PATH` without any agent CLI. The home folder is set with both `HOME` (Unix) and
/// `USERPROFILE` (Windows; `dirs::home_dir` still reads the profile folder from the system there).
const NO_AGENT_PATH: &str = if cfg!(windows) { r"C:\Windows\System32" } else { "/usr/bin:/bin" };

fn steno(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_steno"));
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(root().join("fixtures/fake-bin")).chain(std::env::split_paths(&inherited))).unwrap();
    c.env("STENO_HOME", home).env("PATH", path).env_remove("ANTHROPIC_API_KEY").env("RUST_LOG", "warn").env("STENO_SERVE_TOKEN", TOKEN);
    // French unless a test saves another language: the machine's language does not matter
    // (`LANGUAGE` comes first on Linux and macOS alike).
    c.env("LANGUAGE", "fr");
    c
}

/// Data folder with the daily replayed by `steno simulate`, removed when the test ends, even
/// on failure (#361): every `cargo test` run used to leave its shared folder in the temp
/// directory. One per test, so a test never sees another's changes.
struct Home(tempfile::TempDir);

impl std::ops::Deref for Home {
    type Target = Path;
    fn deref(&self) -> &Path {
        self.0.path()
    }
}

fn home() -> Home {
    let h = tempfile::Builder::new().prefix("steno-cli-tests-").tempdir().unwrap();
    let out = steno(h.path())
        .args(["simulate", root().join("fixtures/daily-45min.jsonl").to_str().unwrap(), "--timeout", "120"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "simulate : {}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("## Décisions"), "{stdout}");
    assert!(stdout.contains("Marie"), "{stdout}");
    Home(h)
}

fn meeting_id(h: &Path) -> String {
    let out = steno(h).args(["meetings"]).output().unwrap();
    let s = String::from_utf8_lossy(&out.stdout).to_string();
    s.lines().next().unwrap().split_whitespace().last().unwrap().to_string()
}

#[test]
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
fn simulate_puis_liste() {
    let h = &home();
    let out = steno(h).args(["meetings", "--query", "Brindille"]).output().unwrap();
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("Daily ORION"), "{s}");
}

#[test]
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
fn serveur_mcp_lecture_seule() {
    let h = &home();
    let id = meeting_id(h);
    let mut child = steno(h).arg("mcp").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut call = |msg: serde_json::Value| -> serde_json::Value {
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    let init = call(
        serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "steno");
    let tools = call(serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    let names: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "search_meetings",
            "get_meeting",
            "get_transcript",
            "get_report",
            "list_decisions",
            "list_actions",
            "list_report_templates",
            "list_projects",
            "get_project",
            "list_extracts"
        ]
    );
    let r = call(
        serde_json::json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search_meetings","arguments":{"query":"Brindille"}}}),
    );
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("Daily ORION"));
    let r =
        call(serde_json::json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"get_transcript","arguments":{"id": id}}}));
    let t = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(t.contains("verrou de créneau"));
    // The 45-minute daily comes in pages of a size an MCP client accepts.
    assert_eq!(r["result"]["structuredContent"]["next_offset"], 150, "{}", r["result"]["structuredContent"]["total"]);
    let bytes = r.to_string().len();
    assert!(bytes < 50_000, "{bytes} bytes");
    assert!(!t.contains("entretien annuel"), "les apartés ne sortent jamais");
    let r = call(
        serde_json::json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"list_actions","arguments":{"owner":"Marie"}}}),
    );
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("APP-1234"));
    drop(stdin);
    let _ = child.wait();
}

#[test]
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
fn export_markdown_sans_apartes() {
    let h = &home();
    let dir = h.join("export");
    let out = steno(h).args(["export", "--all", "--out", dir.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
    assert_eq!(files.len(), 1);
    let md = std::fs::read_to_string(files[0].path()).unwrap();
    assert!(md.starts_with("# Daily ORION"));
    assert!(md.contains("## Transcription"));
    assert!(!md.contains("entretien annuel"));
}

/// A meeting shared as a `.steno` file and imported on another install (another `STENO_HOME`): its
/// summary and public transcript arrive, its asides never; importing it again changes nothing.
#[test]
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
fn steno_file_to_another_install() {
    let h = &home();
    let id = meeting_id(h);
    let dir = h.join("export-steno");
    let out = steno(h).args(["export", &id, "--format", "steno", "--transcript", "--out", dir.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(out.stdout.is_empty(), "nothing on the standard output");
    let file = dir.join(format!("{id}.steno"));
    assert!(std::fs::read(&file).unwrap().starts_with(b"PK"), "a zip archive");

    let other = std::env::temp_dir().join(format!("steno-cli-import-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&other);
    std::fs::create_dir_all(&other).unwrap();
    let out = steno(&other).args(["import", file.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let printed = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(printed.starts_with("Réunion importée : "), "{printed}");
    let imported = printed.split_whitespace().last().unwrap().to_string();
    let list = String::from_utf8_lossy(&steno(&other).args(["meetings"]).output().unwrap().stdout).to_string();
    assert_eq!(list.lines().count(), 1, "{list}");
    assert!(list.contains("Daily ORION") && list.contains(&imported), "{list}");
    let md = steno(&other).args(["export", &imported]).output().unwrap();
    let md = String::from_utf8_lossy(&md.stdout);
    assert!(md.contains("## Décisions"), "{md}");
    assert!(md.contains("verrou de créneau"), "{md}");
    assert!(!md.contains("entretien annuel"), "asides are never shared");

    let again = steno(&other).args(["import", file.to_str().unwrap()]).output().unwrap();
    assert!(again.status.success(), "{}", String::from_utf8_lossy(&again.stderr));
    assert_eq!(String::from_utf8_lossy(&again.stdout).trim(), format!("Réunion déjà présente : {imported}"));
    let list = String::from_utf8_lossy(&steno(&other).args(["meetings"]).output().unwrap().stdout).to_string();
    assert_eq!(list.lines().count(), 1, "{list}");
    let _ = std::fs::remove_dir_all(&other);

    // One meeting at a time, and `--transcript` only goes with `--format steno`.
    assert!(!steno(h).args(["export", "--all", "--format", "steno"]).output().unwrap().status.success());
    assert!(!steno(h).args(["export", &id, "--transcript"]).output().unwrap().status.success());
}

/// A `.steno` file protected by a password (`--password-file`: never on the command line), imported
/// on another install: refused without the password file, with a missing one or with another
/// password, imported with the right one.
#[test]
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
fn protected_steno_file_to_another_install() {
    let h = &home();
    let id = meeting_id(h);
    let dir = std::env::temp_dir().join(format!("steno-cli-protected-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let password = dir.join("password.txt");
    std::fs::write(&password, "synthétique 42\nsecond line, not used\n").unwrap();
    let out_dir = dir.join("out");
    let out = steno(h)
        .args(["export", &id, "--format", "steno", "--password-file", password.to_str().unwrap(), "--out", out_dir.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let file = out_dir.join(format!("{id}.steno"));
    let bytes = std::fs::read(&file).unwrap();
    assert!(bytes.starts_with(b"STENOENC\x01"), "a protected file");
    assert!(!bytes.windows(11).any(|w| w == b"Daily ORION"), "nothing readable");

    let other = dir.join("other-home");
    std::fs::create_dir_all(&other).unwrap();
    let import = |args: &[&str]| steno(&other).args(["import", file.to_str().unwrap()]).args(args).output().unwrap();
    let out = import(&[]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--password-file") && err.contains("ce fichier Sténo est protégé par un mot de passe"), "{err}");
    let missing = dir.join("missing.txt");
    let out = import(&["--password-file", missing.to_str().unwrap()]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(&format!("impossible de lire {}", missing.display())), "{err}");
    let wrong = dir.join("wrong.txt");
    std::fs::write(&wrong, "synthétique 43\n").unwrap();
    let out = import(&["--password-file", wrong.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("mot de passe incorrect ou fichier endommagé"));
    assert!(steno(&other).args(["meetings"]).output().unwrap().stdout.is_empty(), "nothing imported");

    let out = import(&["--password-file", password.to_str().unwrap()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let printed = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(printed.starts_with("Réunion importée : "), "{printed}");
    let list = String::from_utf8_lossy(&steno(&other).args(["meetings"]).output().unwrap().stdout).to_string();
    assert!(list.contains("Daily ORION"), "{list}");

    // A missing password file is refused before anything is exported; a password file goes
    // only with `--format steno`.
    let out = steno(h)
        .args([
            "export",
            &id,
            "--format",
            "steno",
            "--password-file",
            missing.to_str().unwrap(),
            "--out",
            dir.join("none").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains(&format!("impossible de lire {}", missing.display())));
    assert!(!dir.join("none").exists(), "nothing written");
    assert!(!steno(h).args(["export", &id, "--password-file", password.to_str().unwrap()]).output().unwrap().status.success());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A project shared as a `.steno` file (`steno export-project`) and imported on another install:
/// its template and its meetings arrive, its confidential meeting never (named to the sender);
/// imported again, its meetings go to the project it made, without being duplicated.
#[test]
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
fn project_steno_file_to_another_install() {
    let h = &home();
    let id = meeting_id(h);
    let dir = std::env::temp_dir().join(format!("steno-cli-project-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // The sender: the daily (received as a meeting file) and a confidential meeting, in a project.
    let out = steno(h).args(["export", &id, "--format", "steno", "--transcript", "--out", dir.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let sender = dir.join("sender");
    std::fs::create_dir_all(&sender).unwrap();
    let out = steno(&sender).args(["import", dir.join(format!("{id}.steno")).to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let secret = "2026-11-24-1500-synthetic-budget";
    {
        let db = steno_core::db::Db::open(&sender.join("steno.db")).unwrap();
        db.insert_meeting(&steno_core::model::Meeting {
            id: secret.into(),
            title: Some("Synthetic budget review".into()),
            title_source: Some("user".into()),
            started_at: "2026-11-24T15:00:00+01:00".into(),
            ended_at: Some("2026-11-24T15:30:00+01:00".into()),
            status: "done".into(),
            confidential: true,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        })
        .unwrap();
        // The CLI makes no project: one written as the app would.
        let c = rusqlite::Connection::open(sender.join("steno.db")).unwrap();
        c.execute(
            "INSERT INTO projects (id, name, context, correlation, created_at) \
             VALUES (1, 'Synthetic project', 'Base context of the synthetic project.', 'auto', '2026-11-24T09:00:00+01:00')",
            [],
        )
        .unwrap();
        c.execute("UPDATE meetings SET project_id = 1", []).unwrap();
    }
    let out_dir = dir.join("out");
    let out = steno(&sender).args(["export-project", "1", "--transcript", "--out", out_dir.to_str().unwrap()]).output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(out.status.success(), "{stderr}");
    assert!(out.stdout.is_empty(), "nothing on the standard output");
    assert!(stderr.contains(secret) && stderr.contains("Synthetic budget review"), "the meeting left out is named: {stderr}");
    let file = out_dir.join("synthetic-project.steno");
    assert!(stderr.contains(&file.display().to_string()), "{stderr}");
    assert!(std::fs::read(&file).unwrap().starts_with(b"PK"), "a zip archive");

    let other = dir.join("recipient");
    std::fs::create_dir_all(&other).unwrap();
    let import = |args: &[&str]| steno(&other).args(["import", file.to_str().unwrap()]).args(args).output().unwrap();
    // An unknown project: refused, nothing written.
    let out = import(&["--project", "4242"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("projet introuvable"), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(steno(&other).args(["meetings"]).output().unwrap().stdout.is_empty(), "nothing imported");

    let out = import(&[]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let printed = String::from_utf8_lossy(&out.stdout).to_string();
    let project = printed.lines().next().and_then(|l| l.split_whitespace().last()).unwrap().to_string();
    let list = String::from_utf8_lossy(&steno(&other).args(["meetings"]).output().unwrap().stdout).to_string();
    assert_eq!(list.lines().count(), 1, "{list}");
    assert!(list.contains("Daily ORION") && !list.contains("Synthetic budget"), "{list}");
    let imported = list.split_whitespace().last().unwrap().to_string();
    let md = String::from_utf8_lossy(&steno(&other).args(["export", &imported]).output().unwrap().stdout).to_string();
    assert!(md.contains("verrou de créneau") && !md.contains("entretien annuel"), "transcript without the asides: {md}");
    let db = rusqlite::Connection::open(other.join("steno.db")).unwrap();
    let (name, context, correlation): (String, String, Option<String>) = db
        .query_row("SELECT name, context, correlation FROM projects WHERE id = ?1", [&project], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    assert_eq!((name.as_str(), context.as_str()), ("Synthetic project", "Base context of the synthetic project."));
    assert_eq!(correlation.as_deref(), Some("on_demand"), "automatic correlation is never imported");
    let in_project: i64 = db.query_row("SELECT COUNT(*) FROM meetings WHERE project_id = ?1", [&project], |r| r.get(0)).unwrap();
    assert_eq!(in_project, 1);

    // Again: recognised, into the project it made; nothing duplicated.
    let out = import(&[]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let printed = String::from_utf8_lossy(&out.stdout).to_string();
    assert_eq!(printed.lines().next().and_then(|l| l.split_whitespace().last()), Some(project.as_str()), "{printed}");
    let projects: i64 = db.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0)).unwrap();
    assert_eq!(projects, 1);
    assert_eq!(String::from_utf8_lossy(&steno(&other).args(["meetings"]).output().unwrap().stdout).lines().count(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A meeting file merged into the recipient's own recording of the same meeting (`--merge-into`): the
/// sentences it does not have join its transcript (the one on both sides once), a new summary is
/// queued, and the same file is then that meeting; merged again, it adds nothing.
#[test]
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
fn steno_file_merged_into_a_meeting_of_another_install() {
    let h = &home();
    let id = meeting_id(h);
    let dir = std::env::temp_dir().join(format!("steno-cli-merge-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let out = steno(h).args(["export", &id, "--format", "steno", "--transcript", "--out", dir.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let file = dir.join(format!("{id}.steno"));

    // The recipient's own recording of the daily: a sentence the daily has too, and one of its own,
    // at the times the daily was recorded (a sentence is matched by the wall clock).
    let (started_at, ended_at, said_at): (String, Option<String>, String) = {
        let db = rusqlite::Connection::open(h.join("steno.db")).unwrap();
        let (started_at, ended_at) =
            db.query_row("SELECT started_at, ended_at FROM meetings WHERE id = ?1", [&id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        let said_at = db
            .query_row("SELECT ts FROM segments WHERE meeting_id = ?1 AND text LIKE 'Bonjour à tous, on commence la daily%'", [&id], |r| {
                r.get(0)
            })
            .unwrap();
        (started_at, ended_at, said_at)
    };
    let other = dir.join("recipient");
    std::fs::create_dir_all(&other).unwrap();
    let target = "2026-11-26-1030-synthetic-daily";
    {
        let db = steno_core::db::Db::open(&other.join("steno.db")).unwrap();
        db.insert_meeting(&steno_core::model::Meeting {
            id: target.into(),
            title: Some("Synthetic daily".into()),
            title_source: Some("user".into()),
            started_at,
            ended_at,
            status: "done".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        })
        .unwrap();
        for (ts, t0, channel, text) in [
            (&said_at, 34.0, "them", "Bonjour à tous, on commence la daily ?"),
            (&said_at, 52.0, "me", "Je note les points de chacun dans le compte rendu partagé."),
        ] {
            db.insert_segment(&steno_core::db::NewSegment {
                meeting_id: target.into(),
                ts: ts.clone(),
                t0: Some(t0),
                t1: Some(t0 + 3.0),
                channel: channel.into(),
                speaker: if channel == "me" { "Moi".into() } else { "Eux".into() },
                text: text.into(),
                private: false,
                is_echo: false,
            })
            .unwrap();
        }
    }
    // A merge queues a summary only for a recipient who has them written automatically.
    let team = dir.join("team.toml");
    std::fs::write(&team, "[report]\nauto_summary = true\n").unwrap();
    let out = steno(&other).args(["settings", "import", team.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let import = |args: &[&str]| steno(&other).args(["import", file.to_str().unwrap()]).args(args).output().unwrap();
    // With a project or as confidential: not for a merge.
    assert!(!import(&["--merge-into", target, "--project", "1"]).status.success());
    let out = import(&["--merge-into", "2026-11-26-0900-unknown"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("réunion introuvable"), "{}", String::from_utf8_lossy(&out.stderr));

    let out = import(&["--merge-into", target]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let printed = String::from_utf8_lossy(&out.stdout).to_string();
    let lines: Vec<&str> = printed.lines().collect();
    assert_eq!(lines.first().copied(), Some(format!("Réunion fusionnée : {target}").as_str()), "{printed}");
    assert!(lines.get(1).is_some_and(|l| l.contains("ajoutée(s), 1 déjà présente(s)")), "{printed}");
    assert_eq!(lines.get(2).copied(), Some("Un nouveau compte rendu est en file d'attente."), "{printed}");
    let list = String::from_utf8_lossy(&steno(&other).args(["meetings"]).output().unwrap().stdout).to_string();
    assert_eq!(list.lines().count(), 1, "no new meeting: {list}");
    assert!(list.contains("Synthetic daily"), "its title stays: {list}");
    let txt = String::from_utf8_lossy(&steno(&other).args(["export", target, "--format", "txt"]).output().unwrap().stdout).to_string();
    assert!(txt.contains("verrou de créneau") && txt.contains("Je note les points de chacun"), "{txt}");
    assert_eq!(txt.matches("on commence la daily").count(), 1, "the sentence on both sides once: {txt}");
    assert!(!txt.contains("entretien annuel"), "asides are never shared");
    let db = rusqlite::Connection::open(other.join("steno.db")).unwrap();
    let queued: i64 = db
        .query_row("SELECT COUNT(*) FROM jobs WHERE type = 'report' AND meeting_id = ?1 AND status = 'pending'", [target], |r| r.get(0))
        .unwrap();
    assert_eq!(queued, 1, "a new summary is queued");

    // The same file again: it is that meeting; merged again, nothing is added.
    let out = import(&[]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), format!("Réunion déjà présente : {target}"));
    let out = import(&["--merge-into", target]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let printed = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(printed.contains("Phrases : 0 ajoutée(s)") && printed.contains("Pas de nouveau compte rendu."), "{printed}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The only file of `dir` whose name matches `prefix` and `suffix`.
fn only_file(dir: &Path, prefix: &str, suffix: &str) -> PathBuf {
    let files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(prefix) && n.ends_with(suffix)))
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    files[0].clone()
}

/// Several meetings, then several projects, shared at once (`steno export-selection`: one `.zip` of
/// `.steno` files) and imported on another install (`steno import <archive>.zip`): the confidential
/// meeting is left out and named, what is already there is not imported twice, a password protects
/// each file, a damaged file is named and the others are imported.
#[test]
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
fn selection_archive_to_another_install() {
    let h = &home();
    let id = meeting_id(h);
    let dir = std::env::temp_dir().join(format!("steno-cli-selection-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // The sender: the daily (received as a meeting file), a confidential meeting and a project
    // holding the daily.
    let out = steno(h).args(["export", &id, "--format", "steno", "--transcript", "--out", dir.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let sender = dir.join("sender");
    std::fs::create_dir_all(&sender).unwrap();
    let out = steno(&sender).args(["import", dir.join(format!("{id}.steno")).to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let daily = String::from_utf8_lossy(&out.stdout).split_whitespace().last().unwrap().to_string();
    let secret = "2026-11-24-1500-synthetic-budget";
    let retro = "2026-11-24-1600-synthetic-retro";
    {
        let db = steno_core::db::Db::open(&sender.join("steno.db")).unwrap();
        for (id, title, confidential) in [(secret, "Synthetic budget review", true), (retro, "Synthetic retro", false)] {
            db.insert_meeting(&steno_core::model::Meeting {
                id: id.into(),
                title: Some(title.into()),
                title_source: Some("user".into()),
                started_at: "2026-11-24T15:00:00+01:00".into(),
                ended_at: Some("2026-11-24T15:30:00+01:00".into()),
                status: "done".into(),
                confidential,
                agent_provider: None,
                agent_session_id: None,
                correlation: None,
                call_app: None,
                project_id: None,
            })
            .unwrap();
        }
        let c = rusqlite::Connection::open(sender.join("steno.db")).unwrap();
        c.execute(
            "INSERT INTO projects (id, name, context, created_at) VALUES (1, 'Synthetic project', '', '2026-11-24T09:00:00+01:00')",
            [],
        )
        .unwrap();
        c.execute("UPDATE meetings SET project_id = 1 WHERE id = ?1", [&daily]).unwrap();
    }
    // `--out` is required, and so is one list, not both.
    assert!(!steno(&sender).args(["export-selection", "--meetings", &daily]).output().unwrap().status.success());
    let both = steno(&sender).args(["export-selection", "--meetings", &daily, "--projects", "1", "--out", "x"]).output().unwrap();
    assert!(!both.status.success());
    assert!(!steno(&sender).args(["export-selection", "--out", "x"]).output().unwrap().status.success());

    let meetings_dir = dir.join("meetings");
    let out = steno(&sender)
        .args(["export-selection", "--meetings", &daily, secret, "--transcript", "--out", meetings_dir.to_str().unwrap()])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(out.status.success(), "{stderr}");
    assert!(out.stdout.is_empty(), "nothing on the standard output");
    assert!(stderr.contains(secret) && stderr.contains("Synthetic budget review") && stderr.contains("confidentielle"), "named: {stderr}");
    let archive = only_file(&meetings_dir, "steno-reunions-", ".zip");
    assert!(stderr.contains(&archive.display().to_string()), "{stderr}");
    let bytes = std::fs::read(&archive).unwrap();
    assert!(bytes.starts_with(b"PK"), "a zip archive");
    let inner = format!("{daily}.steno");
    assert!(bytes.windows(inner.len()).any(|w| w == inner.as_bytes()), "one file named after the meeting");
    assert!(!bytes.windows(secret.len()).any(|w| w == secret.as_bytes()), "nothing of the confidential meeting");

    let other = dir.join("recipient");
    std::fs::create_dir_all(&other).unwrap();
    let import = |file: &Path, args: &[&str]| steno(&other).args(["import", file.to_str().unwrap()]).args(args).output().unwrap();
    assert!(!import(&archive, &["--merge-into", "2026-11-26-0900-anything"]).status.success(), "never merged");
    let out = import(&archive, &[]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let printed = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(printed.starts_with("Réunion importée : ") && printed.contains(&format!("({inner})")), "{printed}");
    assert!(printed.contains("1 fichier(s) importé(s) sur 1."), "{printed}");
    let list = String::from_utf8_lossy(&steno(&other).args(["meetings"]).output().unwrap().stdout).to_string();
    assert_eq!(list.lines().count(), 1, "{list}");
    assert!(list.contains("Daily ORION") && !list.contains("Synthetic budget"), "{list}");
    let again = import(&archive, &[]);
    assert!(again.status.success());
    assert!(String::from_utf8_lossy(&again.stdout).starts_with("Réunion déjà présente : "), "not imported twice");

    // Projects: one file per project, with its meetings.
    let projects_dir = dir.join("projects");
    let out =
        steno(&sender).args(["export-selection", "--projects", "1", "404", "--out", projects_dir.to_str().unwrap()]).output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(out.status.success(), "{stderr}");
    assert!(stderr.contains("404") && stderr.contains("introuvable"), "{stderr}");
    let archive = only_file(&projects_dir, "steno-projets-", ".zip");
    let fresh = dir.join("recipient-projects");
    std::fs::create_dir_all(&fresh).unwrap();
    let out = steno(&fresh).args(["import", archive.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let printed = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(printed.starts_with("Projet importé : ") && printed.contains("(synthetic-project.steno) — 1 importée(s)"), "{printed}");

    // A password protects each file: the archive is refused without it, imported with it.
    let password = dir.join("password.txt");
    std::fs::write(&password, "synthétique 42\n").unwrap();
    let locked_dir = dir.join("locked");
    let out = steno(&sender)
        .args([
            "export-selection",
            "--meetings",
            &daily,
            "--password-file",
            password.to_str().unwrap(),
            "--out",
            locked_dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let locked = only_file(&locked_dir, "steno-reunions-", ".zip");
    assert!(std::fs::read(&locked).unwrap().windows(9).any(|w| w == b"STENOENC\x01"), "the file inside is protected");
    let third = dir.join("recipient-locked");
    std::fs::create_dir_all(&third).unwrap();
    let out = steno(&third).args(["import", locked.to_str().unwrap()]).output().unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--password-file") && err.contains("protégé par un mot de passe"), "{err}");
    let out = steno(&third).args(["import", locked.to_str().unwrap(), "--password-file", password.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("Réunion importée : "));

    // A damaged file (a byte of its stored content changed) is named, the other is imported; exit
    // code 1.
    let out = steno(&sender)
        .args(["export-selection", "--meetings", retro, &daily, "--out", dir.join("two").to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let mut damaged = std::fs::read(only_file(&dir.join("two"), "steno-reunions-", ".zip")).unwrap();
    // The first entry's local header: its name and extra field lengths, then its content.
    assert!(damaged.starts_with(b"PK\x03\x04"));
    let name_len = usize::from(u16::from_le_bytes([damaged[26], damaged[27]]));
    let extra_len = usize::from(u16::from_le_bytes([damaged[28], damaged[29]]));
    assert_eq!(&damaged[30..30 + name_len], format!("{retro}.steno").as_bytes());
    damaged[30 + name_len + extra_len + 40] ^= 0xff;
    let damaged_file = dir.join("damaged.zip");
    std::fs::write(&damaged_file, &damaged).unwrap();
    let fourth = dir.join("recipient-damaged");
    std::fs::create_dir_all(&fourth).unwrap();
    let out = steno(&fourth).args(["import", damaged_file.to_str().unwrap()]).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", String::from_utf8_lossy(&out.stderr));
    let printed = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(printed.contains(&format!("Non importé : {retro}.steno — fichier endommagé dans l'archive")), "{printed}");
    assert!(printed.contains(&format!("({inner})")) && printed.contains("1 fichier(s) importé(s) sur 2."), "{printed}");
    let list = String::from_utf8_lossy(&steno(&fourth).args(["meetings"]).output().unwrap().stdout).to_string();
    assert!(list.contains("Daily ORION") && !list.contains("Synthetic retro"), "{list}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `steno import` reads a bounded amount whatever size the file declares: a device that never ends
/// (size 0 for the file system) is refused once past the limit.
#[cfg(unix)]
#[test]
fn import_reads_a_bounded_amount() {
    let h = std::env::temp_dir().join(format!("steno-cli-import-bound-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&h);
    std::fs::create_dir_all(&h).unwrap();
    let out = steno(&h).args(["import", "/dev/zero"]).output().unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("fichier Sténo trop volumineux (plus de 32 Mo)"), "{err}");
    let _ = std::fs::remove_dir_all(&h);
}

/// Runs `steno` with `args` in a data folder of its own and returns its standard error once it
/// has failed. A command still running after `secs` seconds is stopped and the test fails: a read
/// without a bound never ends on `/dev/zero`.
#[cfg(unix)]
fn fails_within(name: &str, args: &[&str], secs: u64) -> String {
    let h = std::env::temp_dir().join(format!("steno-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&h);
    std::fs::create_dir_all(&h).unwrap();
    let mut child = steno(&h).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(secs);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("`steno {}` still running after {secs} s", args.join(" "));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut err = String::new();
    child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
    let _ = std::fs::remove_dir_all(&h);
    assert!(!status.success(), "`steno {}` succeeded: {err}", args.join(" "));
    err
}

/// `steno settings import` reads a bounded amount, the core's limit for team settings: a device
/// that never ends (size 0 for the file system) is refused once past the limit.
#[cfg(unix)]
#[test]
fn settings_import_reads_a_bounded_amount() {
    let err = fails_within("settings-bound", &["settings", "import", "/dev/zero"], 20);
    assert!(err.contains("impossible de lire /dev/zero") && err.contains("contenu trop volumineux (plus de 1 Mo)"), "{err}");
}

/// `steno replay` reads its file with a bound too.
#[cfg(unix)]
#[test]
fn replay_reads_a_bounded_amount() {
    let err = fails_within("replay-bound", &["replay", "/dev/zero", "--speed", "0", "--exit"], 20);
    assert!(err.contains("lecture de /dev/zero") && err.contains("contenu trop volumineux (plus de 16 Mo)"), "{err}");
}

/// `steno simulate` without `STENO_HOME` (unset or empty) refuses before opening the user's data
/// folder or starting their agent: the made-up meeting never lands in their real history.
#[test]
fn simulate_refuses_without_steno_home() {
    for steno_home in [None, Some("")] {
        // A stand-in for the user's own folders: nothing may be created in it.
        let user = std::env::temp_dir().join(format!("steno-cli-simulate-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&user);
        std::fs::create_dir_all(&user).unwrap();
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let path =
            std::env::join_paths(std::iter::once(root().join("fixtures/fake-bin")).chain(std::env::split_paths(&inherited))).unwrap();
        let mut c = Command::new(env!("CARGO_BIN_EXE_steno"));
        c.env("HOME", &user)
            .env("USERPROFILE", &user)
            .env("XDG_DATA_HOME", user.join("data"))
            .env("XDG_CACHE_HOME", user.join("cache"))
            .env("PATH", path)
            .env("LANG", "fr_FR.UTF-8")
            .env_remove("LANGUAGE")
            .env_remove("LC_ALL")
            .env_remove("LC_MESSAGES")
            .env_remove("ANTHROPIC_API_KEY")
            .env("RUST_LOG", "warn");
        match steno_home {
            None => c.env_remove("STENO_HOME"),
            Some(v) => c.env("STENO_HOME", v),
        };
        let out = c.args(["simulate", "x.jsonl", "--timeout", "5"]).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{steno_home:?}: {err}");
        assert!(err.contains("STENO_HOME") && err.contains("make simulate"), "{steno_home:?}: {err}");
        let created: Vec<_> = std::fs::read_dir(&user).unwrap().map(|e| e.unwrap().path()).collect();
        assert!(created.is_empty(), "{steno_home:?}: {created:?}");
        let _ = std::fs::remove_dir_all(&user);
    }
}

/// `steno meetings --limit` refuses what the core cannot honour (it lists 1 to 5,000 meetings)
/// instead of silently listing one meeting or 5,000.
#[test]
fn meetings_limit_out_of_range_is_refused() {
    let h = std::env::temp_dir().join(format!("steno-cli-meetings-limit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&h);
    std::fs::create_dir_all(&h).unwrap();
    for limit in ["0", "-5", "5001"] {
        let out = steno(&h).args(["meetings", &format!("--limit={limit}")]).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "--limit={limit}: {}", String::from_utf8_lossy(&out.stderr));
        assert!(String::from_utf8_lossy(&out.stderr).contains("--limit"), "--limit={limit}");
    }
    for limit in ["1", "5000"] {
        let out = steno(&h).args(["meetings", "--limit", limit]).output().unwrap();
        assert!(out.status.success(), "--limit {limit}: {}", String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(&h);
}

/// `steno simulate --speed N` records every segment of the file, even after a pause longer than
/// a few seconds of real time, and ends the meeting once the file is finished (#339).
#[test]
fn simulate_at_a_real_pace_records_segments_after_a_long_pause() {
    let h = std::env::temp_dir().join(format!("steno-cli-simulate-pace-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&h);
    std::fs::create_dir_all(&h).unwrap();
    // A 10 s gap in the file: 5 s of real time at speed 2.
    let file = h.join("pause.jsonl");
    std::fs::write(
        &file,
        concat!(
            r#"{"type": "teams_call", "active": true, "title": "Point Tortue"}"#,
            "\n",
            r#"{"type": "segment", "ts": "2026-11-26T09:00:01+01:00", "t0": 0.0, "t1": 1.0, "channel": "them", "text": "Le prototype du jardin partagé est prêt.", "private": false}"#,
            "\n",
            r#"{"type": "segment", "ts": "2026-11-26T09:00:11+01:00", "t0": 10.0, "t1": 11.0, "channel": "them", "text": "Les arrosoirs arrivent jeudi matin.", "private": false}"#,
            "\n",
            r#"{"type": "segment", "ts": "2026-11-26T09:00:12+01:00", "t0": 11.2, "t1": 12.0, "channel": "them", "text": "La serre ouvre lundi prochain.", "private": false}"#,
            "\n",
        ),
    )
    .unwrap();
    let out = steno(&h).args(["simulate", file.to_str().unwrap(), "--speed", "2", "--timeout", "60"]).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "simulate: {err}");
    let id = meeting_id(&h);
    let out = steno(&h).args(["export", &id, "--format", "txt"]).output().unwrap();
    let txt = String::from_utf8_lossy(&out.stdout);
    let sentences = ["Le prototype du jardin partagé est prêt.", "Les arrosoirs arrivent jeudi matin.", "La serre ouvre lundi prochain."];
    for sentence in sentences {
        assert!(txt.contains(sentence), "missing {sentence:?}: {txt}\n{err}");
    }
    let _ = std::fs::remove_dir_all(&h);
}

/// Back on an older Sténo after a migration: the CLI says, in the user's language, that the
/// database comes from a newer version and that the data is intact, not a migration library error.
#[test]
fn newer_database_is_explained_in_the_user_language() {
    let h = std::env::temp_dir().join(format!("steno-cli-newer-db-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&h);
    std::fs::create_dir_all(&h).unwrap();
    let ok = steno(&h).arg("jobs").output().unwrap();
    assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    let db = h.join("steno.db");
    rusqlite::Connection::open(&db).unwrap().pragma_update(None, "user_version", 99).unwrap();
    let before = std::fs::read(&db).unwrap();
    let out = steno(&h)
        .arg("jobs")
        .env("LANGUAGE", "en")
        .env("LANG", "en_US.UTF-8")
        .env_remove("LC_ALL")
        .env_remove("LC_MESSAGES")
        .env_remove("RUST_BACKTRACE")
        .env_remove("RUST_LIB_BACKTRACE")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err}");
    assert!(err.contains("was written by a newer version of Sténo (schema version 99"), "{err}");
    assert!(err.contains("your data is unchanged"), "{err}");
    assert!(!err.contains("rusqlite_migration") && !err.contains("version plus récente"), "{err}");
    assert_eq!(std::fs::read(&db).unwrap(), before, "the database must not be touched");
    let _ = std::fs::remove_dir_all(&h);
}

#[test]
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
fn export_transcript_formats_without_asides() {
    let h = &home();
    let id = meeting_id(h);
    let run = |format: &str| {
        let out = steno(h).args(["export", &id, "--format", format]).output().unwrap();
        assert!(out.status.success(), "{format}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    let srt = run("srt");
    assert!(srt.starts_with("1\n00:"), "{srt}");
    assert!(srt.contains(" --> "));
    let vtt = run("vtt");
    assert!(vtt.starts_with("WEBVTT\n"), "{vtt}");
    let txt = run("txt");
    assert!(txt.starts_with("Daily ORION"), "{txt}");
    for s in [&srt, &vtt, &txt] {
        assert!(s.contains("verrou de créneau"));
        assert!(!s.contains("entretien annuel"), "asides are never exported");
    }
    assert_eq!(run("markdown"), run("md"));

    let dir = h.join("export-vtt");
    let out = steno(h).args(["export", "--all", "--format", "vtt", "--out", dir.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|f| f.path()).collect();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].extension().unwrap(), "vtt");

    let out = steno(h).args(["export", &id, "--format", "pdf"]).output().unwrap();
    assert!(!out.status.success());
}

/// Output piped to a reader that already left (`steno … | head -n 1`): the command ends
/// quietly with success instead of panicking.
#[test]
fn closed_stdout_ends_the_command_quietly() {
    let h = std::env::temp_dir().join(format!("steno-cli-closed-stdout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&h);
    std::fs::create_dir_all(&h).unwrap();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let out = steno(&h).args(["settings", "show"]).stdout(writer).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{:?}: {err}", out.status);
    assert!(!err.contains("panicked"), "{err}");
    let _ = std::fs::remove_dir_all(&h);
}

/// Ids listed by `steno meetings` in the data folder `h`.
fn listed(h: &Path) -> Vec<String> {
    let out = steno(h).args(["meetings"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.split_whitespace().last().map(String::from)).collect()
}

/// `steno meetings delete`: the app's bulk deletion from the command line. It shows what it
/// deletes and leaves out, refuses without --yes when nobody can confirm, and leaves out a meeting
/// being listened to and an unknown id, naming them.
#[test]
fn meetings_delete_asks_for_yes_then_deletes() {
    let h = std::env::temp_dir().join(format!("steno-cli-meetings-delete-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&h);
    std::fs::create_dir_all(&h).unwrap();
    {
        let db = steno_core::db::Db::open(&h.join("steno.db")).unwrap();
        for (id, status) in [("review-a", "done"), ("review-b", "done"), ("kept", "done"), ("listening", "live")] {
            db.insert_meeting(&steno_core::model::Meeting {
                id: id.into(),
                title: Some(format!("Synthetic {id}")),
                title_source: Some("user".into()),
                started_at: "2026-11-24T10:00:00+01:00".into(),
                ended_at: None,
                status: status.into(),
                confidential: false,
                agent_provider: None,
                agent_session_id: None,
                correlation: None,
                call_app: None,
                project_id: None,
            })
            .unwrap();
        }
    }
    let delete = |args: &[&str]| steno(&h).args(["meetings", "delete"]).args(args).stdin(Stdio::null()).output().unwrap();

    // No terminal to confirm on, no --yes: what would be deleted is shown, nothing is deleted.
    let out = delete(&["review-a", "review-b"]);
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string());
    assert!(!out.status.success(), "{stdout}");
    assert!(stdout.contains("Synthetic review-a") && stdout.contains("Synthetic review-b"), "{stdout}");
    assert!(stderr.contains("--yes"), "{stderr}");
    assert_eq!(listed(&h).len(), 4);

    let out = delete(&["review-a", "review-b", "review-a", "--yes"]);
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let mut left = listed(&h);
    left.sort();
    assert_eq!(left, ["kept", "listening"]);

    // Left out and named, never deleted: a meeting being listened to, an unknown id (exit code 1).
    let out = delete(&["listening", "unknown-id", "kept", "--yes"]);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(!out.status.success(), "{stdout}");
    assert!(stdout.contains("Synthetic listening") && stdout.contains("unknown-id"), "{stdout}");
    assert_eq!(listed(&h), ["listening"]);

    // An id that cannot be a meeting's refuses the whole list.
    let out = delete(&["listening", "../steno", "--yes"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("../steno"), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(
        !steno(&h).args(["meetings", "--query", "x", "delete", "listening"]).output().unwrap().status.success(),
        "list options or a subcommand"
    );
    assert_eq!(listed(&h), ["listening"]);
    let _ = std::fs::remove_dir_all(&h);
}

/// `steno ask` only exits with 0 when it printed an answer, so that `steno ask … > answer.md &&
/// …` stops: an agent that fails gives 1 (the error on stderr, nothing on stdout), a request
/// refused by design (here: publishing outside) gives 3.
#[cfg(unix)]
#[test]
fn ask_exit_status_says_whether_there_is_an_answer() {
    use std::os::unix::fs::PermissionsExt;
    let h = std::env::temp_dir().join(format!("steno-cli-ask-exit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&h);
    let bin = h.join("bin");
    let data = h.join("data");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    // A `claude` that is installed (it answers `--version`) but fails every run.
    let claude = bin.join("claude");
    std::fs::write(
        &claude,
        "#!/bin/sh\nfor a in \"$@\"; do [ \"$a\" = --version ] && { echo '9.9.9 (failing Claude Code)'; exit 0; }; done\necho boom >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}:{}", bin.display(), root().join("fixtures/fake-bin").display(), std::env::var("PATH").unwrap_or_default());
    let ask = |question: &str| steno(&data).env("PATH", &path).args(["ask", "--croisee", "--timeout", "60", question]).output().unwrap();

    let out = ask("où en est le verrou de créneau ?");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("boom"), "{err}");
    assert!(out.stdout.is_empty(), "{}", String::from_utf8_lossy(&out.stdout));

    let out = ask("publie le compte rendu sur Slack");
    assert_eq!(out.status.code(), Some(3), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!out.stdout.is_empty(), "the refusal says why");
    let _ = std::fs::remove_dir_all(&h);
}

/// `steno jobs --run` has no audio sidecar: a pending diarization stays pending for the app,
/// which says so, instead of ending without speakers and queueing the summary.
#[test]
fn jobs_run_leaves_diarizations_to_the_app() {
    let h = std::env::temp_dir().join(format!("steno-cli-jobs-diarize-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&h);
    std::fs::create_dir_all(&h).unwrap();
    let db = steno_core::db::Db::open(&h.join("steno.db")).unwrap();
    db.insert_meeting(&steno_core::model::Meeting {
        id: "ended-call".into(),
        title: Some("Synthetic ended call".into()),
        title_source: Some("user".into()),
        started_at: "2026-11-24T10:00:00+01:00".into(),
        ended_at: Some("2026-11-24T10:30:00+01:00".into()),
        status: "processing".into(),
        confidential: false,
        agent_provider: None,
        agent_session_id: None,
        correlation: None,
        call_app: None,
        project_id: None,
    })
    .unwrap();
    db.enqueue_job(steno_core::model::JobKind::Diarize, Some("ended-call"), &serde_json::json!({})).unwrap();

    let out = steno(&h).args(["jobs", "--run"]).output().unwrap();
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string());
    assert!(out.status.success(), "{stderr}");
    assert!(stdout.contains("diarize ended-call") && stdout.contains("attend l'app Sténo"), "{stdout}");
    assert!(stderr.contains("0 tâche(s) exécutée(s)") && stderr.contains("1 tâche(s) laissée(s) à l'app Sténo"), "{stderr}");
    let jobs = db.pending_jobs().unwrap();
    assert_eq!(jobs.len(), 1, "no summary queued: {jobs:?}");
    assert_eq!((jobs[0].kind, jobs[0].status.as_str()), (steno_core::model::JobKind::Diarize, "pending"));
    drop(db);
    let _ = std::fs::remove_dir_all(&h);
}

/// A job waiting for its start time (a summary's context delay, an agent's quota) is listed with
/// that time, and `steno jobs --run` says it left it for later instead of only "0 run"; a project
/// job names its project.
#[test]
fn jobs_scheduled_for_later_say_when() {
    let h = std::env::temp_dir().join(format!("steno-cli-jobs-later-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&h);
    std::fs::create_dir_all(&h).unwrap();
    let db = steno_core::db::Db::open(&h.join("steno.db")).unwrap();
    let later = Some("2099-01-01T09:47:00Z");
    db.enqueue_job_at(steno_core::model::JobKind::Report, Some("m2"), &serde_json::json!({}), later).unwrap();
    db.enqueue_job_at(steno_core::model::JobKind::ProjectStatus, None, &serde_json::json!({"project_id": 7}), Some("2099-01-02T08:05:00Z"))
        .unwrap();

    let out = steno(&h).arg("jobs").env("TZ", "UTC").output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("#1 report m2 (pending, essais 0) — prévue le 01/01/2099 à 09:47"), "{stdout}");
    assert!(stdout.contains("#2 project_status projet 7 (pending, essais 0) — prévue le 02/01/2099 à 08:05"), "{stdout}");

    let out = steno(&h).args(["jobs", "--run"]).env("TZ", "UTC").output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(out.status.success(), "{stderr}");
    assert!(stderr.contains("0 tâche(s) exécutée(s)"), "{stderr}");
    assert!(stderr.contains("2 tâche(s) prévue(s) plus tard, la prochaine le 01/01/2099 à 09:47"), "{stderr}");
    assert_eq!(db.pending_jobs().unwrap().len(), 2);
    drop(db);
    let _ = std::fs::remove_dir_all(&h);
}

/// `steno ask` running the request itself (the app is not running) cancels it when its timeout
/// expires, and says so: no job is left `running` for the app to send to the agent again later.
#[cfg(unix)]
#[test]
fn ask_timeout_without_the_app_cancels_the_request() {
    use std::os::unix::fs::PermissionsExt;
    let h = std::env::temp_dir().join(format!("steno-cli-ask-timeout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&h);
    let bin = h.join("bin");
    let data = h.join("data");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    // A `claude` that is installed (it answers `--version`) but never answers a question.
    let claude = bin.join("claude");
    std::fs::write(
        &claude,
        "#!/bin/sh\nfor a in \"$@\"; do [ \"$a\" = --version ] && { echo '9.9.9 (slow Claude Code)'; exit 0; }; done\nsleep 30\n",
    )
    .unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}:{}", bin.display(), root().join("fixtures/fake-bin").display(), std::env::var("PATH").unwrap_or_default());

    let started = std::time::Instant::now();
    let out = steno(&data).env("PATH", &path).args(["ask", "--croisee", "--timeout", "2", "bonjour"]).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("délai dépassé : demande annulée"), "{err}");
    assert!(!err.contains("continue dans l'app"), "no app is running: {err}");
    assert!(started.elapsed() < Duration::from_secs(20), "the agent is not waited for: {:?}", started.elapsed());

    let db = steno_core::db::Db::open(&data.join("steno.db")).unwrap();
    assert!(db.pending_jobs().unwrap().is_empty(), "{:?}", db.pending_jobs().unwrap());
    drop(db);
    let raw = rusqlite::Connection::open(data.join("steno.db")).unwrap();
    let status: Vec<String> =
        raw.prepare("SELECT status FROM requests").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert_eq!(status, ["cancelled"]);
    drop(raw);
    let _ = std::fs::remove_dir_all(&h);
}

#[test]
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
fn ask_historique_sans_ia_puis_avec() {
    let h = &home();
    let out = steno(h).args(["ask", "--no-ai", "verrou de créneau"]).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("Daily ORION"), "{err}");
    let out = steno(h).args(["ask", "qu'a-t-on décidé sur le verrou de créneau ?"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("verrou de créneau"));
}

/// `--no-ai` never reaches the agent, and `--meeting` is never dropped silently: both
/// combinations that cannot be honoured are usage errors (code 2) before anything runs.
#[test]
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
fn ask_refuses_options_it_cannot_honour() {
    let h = &home();
    let log = h.join("fake-claude-ask-options.log");
    let _ = std::fs::remove_file(&log);
    for args in [
        &["ask", "--croisee", "--no-ai", "verrou de créneau"][..],
        &["ask", "--meeting", "some-id", "où en est Nova ?"][..],
        &["ask", "--meeting", "some-id", "--no-ai", "où en est Nova ?"][..],
    ] {
        let out = steno(h).args(args).env("FAKE_CLAUDE_LOG", &log).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {err}");
        assert!(out.stdout.is_empty(), "{args:?}: {}", String::from_utf8_lossy(&out.stdout));
        assert!(!log.exists(), "{args:?}: the agent was called");
    }
}

#[test]
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
fn crochet_de_politique() {
    let h = &home();
    let dir = h.join("pol");
    std::fs::create_dir_all(&dir).unwrap();
    let pol = serde_json::json!({
        "base": toml_policy(),
        "readable_dirs": [dir], "tools_enabled": true, "allowed_mcp_servers": ["slack", "atlassian"],
        "max_tool_calls": 0, "counter_file": null
    });
    let pf = dir.join("p.json");
    std::fs::write(&pf, pol.to_string()).unwrap();
    let run_raw = |policy: &Path, input: &str| -> (i32, String, String) {
        let mut c = steno(h)
            .args(["policy-hook", policy.to_str().unwrap()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let (mut out, mut err) = (String::new(), String::new());
        c.stdout.take().unwrap().read_to_string(&mut out).unwrap();
        c.stderr.take().unwrap().read_to_string(&mut err).unwrap();
        (c.wait().unwrap().code().unwrap(), out, err)
    };
    let run = |call: serde_json::Value| -> (i32, String) {
        let (code, _, err) = run_raw(&pf, &call.to_string());
        (code, err)
    };
    let cwd = dir.display().to_string();
    let (code, out, _) =
        run_raw(&pf, &serde_json::json!({"tool_name":"Bash","tool_input":{"command":"rg -n creneau"},"cwd":cwd}).to_string());
    assert_eq!(code, 0);
    let approval: serde_json::Value = serde_json::from_str(&out).expect("allowed: the approval Claude Code waits for");
    assert_eq!(approval["hookSpecificOutput"]["hookEventName"], "PreToolUse");
    assert_eq!(approval["hookSpecificOutput"]["permissionDecision"], "allow");
    let (code, out, _) = run_raw(&pf, &serde_json::json!({"tool_name":"Bash","tool_input":{"command":"git push"},"cwd":cwd}).to_string());
    assert_eq!((code, out.as_str()), (2, ""), "denied: nothing approves");
    for cmd in ["git log -p", "git diff", "grep -A2 -rn creneau .", "ls | grep x", "rg -o 'APP-[0-9]+'"] {
        assert_eq!(run(serde_json::json!({"tool_name":"Bash","tool_input":{"command":cmd},"cwd":cwd})).0, 0, "{cmd}");
    }
    // Any error is a blocking denial (code 2), never a code the agent would ignore.
    assert_eq!(run_raw(&dir.join("absente.json"), "{}").0, 2);
    assert_eq!(run_raw(&pf, "not json").0, 2);
    for cmd in ["git push", "rg --pre=sh x", "find . -delete", "rg x | sort -o y"] {
        assert_eq!(run(serde_json::json!({"tool_name":"Bash","tool_input":{"command":cmd},"cwd":cwd})).0, 2, "{cmd}");
    }
    let mut c = steno(h).arg("policy-hook").stdin(Stdio::null()).status().unwrap();
    assert_eq!(c.code(), Some(2), "no policy file");
    c = steno(h).args(["policy-hook", pf.to_str().unwrap()]).stdin(Stdio::null()).status().unwrap();
    assert_eq!(c.code(), Some(2), "empty input");
    assert_eq!(run(serde_json::json!({"tool_name":"mcp__atlassian__getJiraIssue","tool_input":{},"cwd":cwd})).0, 0);
    let (code, err) = run(serde_json::json!({"tool_name":"mcp__slack__slack_send_message","tool_input":{},"cwd":cwd}));
    assert_eq!(code, 2);
    assert!(err.contains("Refusé par Sténo"));
    assert_eq!(run(serde_json::json!({"tool_name":"Bash","tool_input":{"command":"git push"},"cwd":cwd})).0, 2);
    assert_eq!(run(serde_json::json!({"tool_name":"Write","tool_input":{"file_path":"/tmp/x"},"cwd":cwd})).0, 2);
}

fn toml_policy() -> serde_json::Value {
    let t: toml::Value = toml::from_str(&std::fs::read_to_string(root().join("agent/policy.toml")).unwrap()).unwrap();
    serde_json::to_value(t).unwrap()
}

#[test]
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
fn reglages_d_equipe_sans_donnees_perso() {
    let h = &home();
    let out = steno(h).args(["settings", "export"]).output().unwrap();
    let t = String::from_utf8_lossy(&out.stdout);
    assert!(t.contains("wake_word = \"Sténo\""));
    assert!(!t.contains(h.to_str().unwrap()));
    let f = h.join("equipe.toml");
    std::fs::write(&f, "[voice]\nwake_word = \"Greffier\"\n[audio]\nvocabulary = [\"ms-booking\"]\n").unwrap();
    // Dossier séparé pour ne pas changer le mot d'appel des autres tests.
    let h2 = h.join("autre");
    std::fs::create_dir_all(&h2).unwrap();
    assert!(steno(&h2).args(["settings", "import", f.to_str().unwrap()]).status().unwrap().success());
    let s = String::from_utf8_lossy(&steno(&h2).args(["settings", "show"]).output().unwrap().stdout).to_string();
    assert!(s.contains("Greffier") && s.contains("ms-booking"));
}

/// Requête HTTP minimale (pas de dépendance) sur 127.0.0.1.
fn http(port: u16, method: &str, path: &str, body: &str) -> (u16, String) {
    http_with(port, method, path, &format!("Host: localhost\r\nContent-Type: application/json\r\nX-Steno-Token: {TOKEN}\r\n"), body)
}

/// HTTP request with chosen headers (each ending with `\r\n`).
fn http_with(port: u16, method: &str, path: &str, headers: &str, body: &str) -> (u16, String) {
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(s, "{method} {path} HTTP/1.1\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    let mut resp = String::new();
    s.read_to_string(&mut resp).unwrap();
    let code = resp[9..12].parse().unwrap();
    let body = resp.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
    (code, body)
}

/// Port announced by `steno serve` on stderr ("… http://127.0.0.1:<port>/api …").
/// The rest of stderr keeps being drained so the server never blocks on a full pipe.
fn served_port(stderr: std::process::ChildStderr) -> u16 {
    let (tx, rx) = std::sync::mpsc::channel();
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
    rx.recv_timeout(Duration::from_secs(20)).expect("the server did not announce its port")
}

#[test]
fn serveur_http_de_l_api() {
    let dir = tempfile::Builder::new().prefix("steno-cli-serve-").tempdir().unwrap();
    let h = dir.path().to_path_buf();
    struct Kill(std::process::Child);
    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    // Port 0: the system picks a free port, so parallel runs and the Playwright servers
    // (fixed ports in app/ui/e2e/ports.ts) never collide. The server prints the address it
    // bound on stderr once it is listening.
    let mut child = Kill(steno(&h).args(["serve", "--port", "0"]).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap());
    let port = served_port(child.0.stderr.take().unwrap());
    // Fixed language: the messages checked below do not depend on the machine's language.
    let (_, b) = http(port, "POST", "/api/invoke/get_settings", "");
    let mut s: serde_json::Value = serde_json::from_str(&b).unwrap();
    s["profile"]["language"] = "fr".into();
    let (c, b) = http(port, "POST", "/api/invoke/save_settings", &serde_json::json!({ "settings": s }).to_string());
    assert_eq!(c, 200, "{b}");
    let (c, b) = http(port, "POST", "/api/invoke/live_state", "");
    assert_eq!(c, 200, "{b}");
    assert!(b.contains("\"call\""));
    let (c, b) = http(port, "POST", "/api/invoke/start_meeting", r#"{"title":"Essai HTTP"}"#);
    assert_eq!(c, 200, "{b}");
    let (c, b) = http(port, "POST", "/api/invoke/ask", r#"{"query":"Poste ça sur Slack"}"#);
    assert_eq!(c, 200);
    assert!(b.contains("\"refused\""), "{b}");
    let (c, _) = http(port, "POST", "/api/invoke/stop_meeting", "");
    assert_eq!(c, 200);
    let (c, b) = http(port, "POST", "/api/invoke/inconnue", "");
    assert_eq!(c, 404);
    assert!(b.contains("commande inconnue"));
    let (c, b) = http(port, "POST", "/api/invoke/get_meeting", r#"{"id":"n-existe-pas"}"#);
    assert_eq!(c, 400);
    assert!(b.contains("introuvable"));
    let (c, b) = http(port, "POST", "/api/invoke/ask", "{pas du json");
    assert_eq!(c, 400);
    assert!(b.contains("JSON invalide"));
    // The local AI as the main engine: questions are refused (409, a state of the settings), the
    // HTTP backend cannot get around the greyed-out buttons.
    s["agent"]["provider"] = "local".into();
    let (c, b) = http(port, "POST", "/api/invoke/save_settings", &serde_json::json!({ "settings": s }).to_string());
    assert_eq!(c, 200, "{b}");
    let (c, b) = http(port, "POST", "/api/invoke/agent_capabilities", "");
    assert_eq!((c, b.contains("\"local_only\":true")), (200, true), "{b}");
    for (cmd, body) in [("ask", r#"{"query":"où en est le ticket ?"}"#), ("ask_history", r#"{"query":"qu'a-t-on décidé ?"}"#)] {
        let (c, b) = http(port, "POST", &format!("/api/invoke/{cmd}"), body);
        assert_eq!(c, 409, "{cmd}: {b}");
        assert!(b.contains("IA locale"), "{cmd}: {b}");
    }
}

/// Runs `steno replay <file>`, sends `cmds` then `shutdown`, and returns every line it printed.
fn replay_session(name: &str, fixture: &str, cmds: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let dir = std::env::temp_dir().join(format!("steno-replay-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("replay.jsonl");
    std::fs::write(&file, fixture).unwrap();
    let mut child =
        steno(&dir).args(["replay", file.to_str().unwrap(), "--speed", "0"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for c in cmds.iter().chain([&serde_json::json!({"cmd": "shutdown"})]) {
        writeln!(stdin, "{c}").unwrap();
    }
    drop(stdin);
    let mut out = String::new();
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    assert!(child.wait().unwrap().success());
    let _ = std::fs::remove_dir_all(&dir);
    out.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn first_of<'a>(lines: &'a [serde_json::Value], kind: &str) -> &'a serde_json::Value {
    lines.iter().find(|l| l["type"] == kind).unwrap_or_else(|| panic!("no {kind} in {lines:?}"))
}

#[test]
fn replay_answers_calendar_events_from_the_fixture() {
    let fixture = concat!(
        r#"{"type":"calendar","events":["#,
        r#"{"id":"ev-1","title":"Revue Nova","start":"2026-11-27T10:00:00+01:00","end":"2026-11-27T11:00:00+01:00","all_day":false,"#,
        r#""attendees":[{"name":"Inès","email":"ines@exemple.fr","status":"accepted","organizer":false,"me":false}]},"#,
        r#"{"id":"ev-2","title":"Point mensuel","start":"2026-12-20T09:00:00+01:00","end":"2026-12-20T09:30:00+01:00","all_day":false,"attendees":[]}"#,
        "]}\n",
        r#"{"type":"call","active":true,"app":"teams","title":"Revue Nova"}"#,
        "\n",
    );
    let lines = replay_session(
        "calendar",
        fixture,
        &[
            serde_json::json!({"cmd": "permissions"}),
            serde_json::json!({"cmd": "calendar_events", "from": "2026-11-27T08:00:00+01:00", "to": "2026-12-04T08:00:00+01:00"}),
        ],
    );
    assert!(lines.iter().filter(|l| l["type"] == "permissions").all(|p| p["calendar"] == "granted"), "{lines:?}");
    assert!(!lines.iter().any(|l| l["type"] == "error"), "{lines:?}");
    let cal = first_of(&lines, "calendar");
    let ids: Vec<&str> = cal["events"].as_array().unwrap().iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["ev-1"], "only the events that overlap the requested window");
    assert_eq!(cal["events"][0]["attendees"][0]["name"], "Inès");
    assert_eq!(lines.iter().filter(|l| l["type"] == "calendar").count(), 1, "the fixture's calendar is not replayed as is");
}

#[test]
fn replay_without_calendar_reports_no_calendar_source() {
    let lines = replay_session(
        "no-calendar",
        "{\"type\":\"call\",\"active\":true,\"app\":\"teams\",\"title\":\"Daily\"}\n",
        &[serde_json::json!({"cmd": "calendar_events", "from": "2026-11-27T08:00:00+01:00", "to": "2026-12-04T08:00:00+01:00"})],
    );
    assert_eq!(first_of(&lines, "permissions")["calendar"], "unknown");
    assert_eq!(first_of(&lines, "calendar")["events"], serde_json::json!([]));
}

#[test]
fn http_server_refuses_foreign_requests() {
    let dir = tempfile::Builder::new().prefix("steno-cli-serve-security-").tempdir().unwrap();
    let h = dir.path().to_path_buf();
    struct Kill(std::process::Child);
    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut child = Kill(steno(&h).args(["serve", "--port", "0"]).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap());
    let port = served_port(child.0.stderr.take().unwrap());
    let local = format!("Host: 127.0.0.1:{port}\r\nX-Steno-Token: {TOKEN}\r\n");
    let json = "Content-Type: application/json\r\n";
    // Another account or program of the computer: right host, JSON body, no origin (what
    // `curl` sends), but without the token printed at start.
    let anonymous = format!("Host: 127.0.0.1:{port}\r\n{json}");
    let (c, b) = http_with(port, "POST", "/api/invoke/list_meetings", &anonymous, "{}");
    assert_eq!(c, 401, "{b}");
    let (c, _) = http_with(port, "POST", "/api/invoke/list_meetings", &format!("{anonymous}X-Steno-Token: x{}\r\n", &TOKEN[1..]), "{}");
    assert_eq!(c, 401, "wrong token");
    let (c, _) = http_with(port, "GET", "/api/events", &format!("Host: 127.0.0.1:{port}\r\n"), "");
    assert_eq!(c, 401, "event stream protected too");
    // The stream of the served page stays open: read its status line only.
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(s, "GET /api/events?token={TOKEN} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").unwrap();
    let mut status = [0u8; 12];
    s.read_exact(&mut status).unwrap();
    assert_eq!(&status, b"HTTP/1.1 200", "event stream of the served page");
    // Legitimate request from the served page.
    let (c, b) = http_with(
        port,
        "POST",
        "/api/invoke/live_state",
        &format!("{local}{json}Origin: http://127.0.0.1:{port}\r\nSec-Fetch-Site: same-origin\r\n"),
        "{}",
    );
    assert_eq!(c, 200, "{b}");
    // DNS rebinding: foreign host name resolving to 127.0.0.1.
    let (c, _) = http_with(port, "POST", "/api/invoke/live_state", &format!("Host: rebind.example:{port}\r\n{json}"), "{}");
    assert_eq!(c, 403);
    let (c, _) = http_with(port, "GET", "/api/events", &format!("Host: rebind.example:{port}\r\n"), "");
    assert_eq!(c, 403, "event stream protected too");
    // Non-JSON body (request sent without a CORS preflight).
    let (c, _) = http_with(port, "POST", "/api/invoke/start_meeting", &format!("{local}Content-Type: text/plain\r\n"), r#"{"title":"x"}"#);
    assert_eq!(c, 415);
    // Page from another origin.
    let (c, _) = http_with(port, "POST", "/api/invoke/delete_all_data", &format!("{local}{json}Origin: https://evil.example\r\n"), "{}");
    assert_eq!(c, 403);
    let (c, _) = http_with(port, "POST", "/api/invoke/delete_all_data", &format!("{local}{json}Sec-Fetch-Site: cross-site\r\n"), "{}");
    assert_eq!(c, 403);
    let (c, b) = http(port, "POST", "/api/invoke/live_state", "");
    assert_eq!(c, 200, "no meeting was started by the refused requests: {b}");
    assert!(b.contains("\"meeting\":null"), "{b}");
}

/// Runs `steno init` in a fresh data folder `h`, with `home` as the home folder and `answers` piped
/// in; returns (success, stdout, stderr). Fails after 60 s instead of hanging on a question.
fn init_with(h: &Path, home: &Path, answers: &str) -> (bool, String, String) {
    let mut child = steno(h)
        .arg("init")
        .env("HOME", home)
        .env("USERPROFILE", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(answers.as_bytes()).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while child.try_wait().unwrap().is_none() {
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            panic!("`steno init` still running after 60 s");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = child.wait_with_output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string())
}

fn settings_of(h: &Path) -> serde_json::Value {
    let out = steno(h).args(["settings", "show"]).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

/// A mistyped agent is refused and asked again (the number shown in the list is accepted), a `~/`
/// repository path is the home folder's, and the end of the input stops the wizard instead of
/// taking every default.
#[test]
fn init_asks_again_for_an_unknown_agent_and_expands_the_home_folder() {
    let base = std::env::temp_dir().join(format!("steno-cli-init-agent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (h, home) = (base.join("data"), base.join("home"));
    std::fs::create_dir_all(&h).unwrap();
    std::fs::create_dir_all(home.join("code/booking")).unwrap();
    // Agent: a typo, then the number of Codex in the list; no test call; one repository; then the
    // input ends.
    let (ok, out, err) = init_with(&h, &home, "claud\n2\nn\n~/code/booking\n\n\n");
    assert!(!ok, "the end of the input stops the wizard: {out}");
    assert!(out.contains("agent inconnu : claud"), "{out}");
    assert!(out.contains("claude-code, codex"), "the accepted ids are listed: {out}");
    assert!(out.contains("✅ ajouté"), "{out}");
    assert!(!out.contains("dossier introuvable"), "{out}");
    assert!(!out.contains("Terminé"), "{out}");
    assert!(err.contains("entrée terminée"), "{err}");
    assert_eq!(settings_of(&h)["agent"]["provider"], "codex");
    assert!(out.contains("Codex : cet agent peut lire les fichiers de votre ordinateur"), "{out}");
    let db = rusqlite::Connection::open(h.join("steno.db")).unwrap();
    let path: String = db.query_row("SELECT path FROM repos", [], |r| r.get(0)).unwrap();
    assert_eq!(PathBuf::from(path), home.join("code/booking").canonicalize().unwrap());
    let _ = std::fs::remove_dir_all(&base);
}

/// A correlation mode is read whatever its case, and an unknown one is refused and asked again.
#[test]
#[cfg_attr(windows, ignore = "the fake CLIs of fixtures/fake-bin are Python scripts Windows cannot start (#967)")]
fn init_asks_again_for_an_unknown_correlation_mode() {
    let base = std::env::temp_dir().join(format!("steno-cli-init-mode-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (h, home) = (base.join("data"), base.join("home"));
    std::fs::create_dir_all(&h).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    // Claude Code (by name), no test call, no repository, the three connectors of the fake CLI left
    // off, the default wake word and strictness, then a wrong mode and a capitalised one.
    let (ok, out, err) = init_with(&h, &home, "claude code\nn\n\n\n\n\n\n\nautomatique\nAuto\n");
    assert!(ok, "{out}\n{err}");
    assert!(out.contains("mode inconnu : automatique"), "{out}");
    assert!(out.contains("off, on_demand, auto"), "{out}");
    assert!(out.contains("Terminé"), "{out}");
    let s = settings_of(&h);
    assert_eq!(s["agent"]["provider"], "claude-code");
    assert_eq!(s["correlation"]["mode"], "auto");
    assert!(!out.contains("peut lire les fichiers de votre ordinateur"), "no warning for Claude Code: {out}");
    let _ = std::fs::remove_dir_all(&base);
}

/// A data folder of its own, for a long-running command stopped by a signal or a test that sets
/// its own settings.
fn fresh_home(name: &str) -> PathBuf {
    let h = std::env::temp_dir().join(format!("steno-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&h);
    std::fs::create_dir_all(&h).unwrap();
    h
}

/// The value of the core's heartbeat in `home`'s database (`None` before the first beat).
#[cfg(unix)]
fn heartbeat(home: &Path) -> Option<String> {
    let db = rusqlite::Connection::open(home.join("steno.db")).ok()?;
    db.query_row("SELECT value FROM runtime WHERE key='app_heartbeat'", [], |r| r.get(0)).ok()
}

/// Waits until `child` owns the heartbeat of `home`, so that a later check of its release means
/// something.
#[cfg(unix)]
fn wait_for_heartbeat(home: &Path, child: &std::process::Child) {
    let pid = child.id().to_string();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while heartbeat(home).as_deref() != Some(pid.as_str()) {
        assert!(std::time::Instant::now() < deadline, "the heartbeat never named the process: {:?}", heartbeat(home));
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Sends `signal` (`TERM`, `HUP`, `INT`) to `child`, then waits up to 30 s for it to exit.
#[cfg(unix)]
fn stop_with(child: &mut std::process::Child, signal: &str) -> std::process::ExitStatus {
    let sent = Command::new("kill").args([format!("-{signal}"), child.id().to_string()]).status().unwrap();
    assert!(sent.success(), "kill -{signal}");
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("still running 30 s after SIG{signal}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `steno serve` stopped by SIGTERM (`kill`, `systemctl stop`, `timeout`) or SIGHUP (closed
/// terminal) stops like Ctrl+C (SIGINT): the live meeting is ended, the heartbeat released, and the
/// process exits with success.
#[cfg(unix)]
#[test]
fn serve_stops_cleanly_on_stop_signals() {
    for signal in ["TERM", "HUP", "INT"] {
        let h = fresh_home(&format!("serve-sig{}", signal.to_lowercase()));
        let mut child =
            steno(&h).args(["serve", "--port", "0"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        let port = served_port(child.stderr.take().unwrap());
        let (c, b) = http(port, "POST", "/api/invoke/start_meeting", r#"{"title":"Signal test"}"#);
        assert_eq!(c, 200, "{b}");
        wait_for_heartbeat(&h, &child);
        let db = rusqlite::Connection::open(h.join("steno.db")).unwrap();
        let live: i64 = db.query_row("SELECT count(*) FROM meetings WHERE status='live'", [], |r| r.get(0)).unwrap();
        assert_eq!(live, 1, "SIG{signal}: the meeting is live before the signal");
        let status = stop_with(&mut child, signal);
        assert!(status.success(), "SIG{signal}: {status:?}");
        let (status, ended_at): (String, Option<String>) =
            db.query_row("SELECT status, ended_at FROM meetings", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert!(status != "live" && ended_at.is_some(), "SIG{signal}: meeting left {status} (ended at {ended_at:?})");
        assert_eq!(heartbeat(&h).as_deref(), Some("stopped"), "SIG{signal}: heartbeat released");
        drop(db);
        let _ = std::fs::remove_dir_all(&h);
    }
}

/// `steno daemon`, stopped by its service manager (SIGTERM), a closed terminal (SIGHUP) or Ctrl+C
/// (SIGINT), stops cleanly too: the heartbeat is released and the process exits with success.
#[cfg(unix)]
#[test]
fn daemon_stops_cleanly_on_stop_signals() {
    for signal in ["TERM", "HUP", "INT"] {
        let h = fresh_home(&format!("daemon-sig{}", signal.to_lowercase()));
        let mut child = steno(&h).arg("daemon").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        wait_for_heartbeat(&h, &child);
        let status = stop_with(&mut child, signal);
        assert!(status.success(), "SIG{signal}: {status:?}");
        assert_eq!(heartbeat(&h).as_deref(), Some("stopped"), "SIG{signal}: heartbeat released");
        let _ = std::fs::remove_dir_all(&h);
    }
}

/// `steno skill uninstall` removes the skill that `steno skill install` copied, even when the
/// agent that reads its folder is gone, and says so.
#[test]
#[cfg_attr(windows, ignore = "the skill folders are read from the user's profile, which a test cannot redirect on Windows")]
fn skill_uninstall_removes_the_skill() {
    let base = std::env::temp_dir().join(format!("steno-cli-skill-uninstall-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (h, home) = (base.join("data"), base.join("home"));
    std::fs::create_dir_all(&h).unwrap();
    let skill = home.join(".agents/skills/steno");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(skill.join("SKILL.md"), "---\nname: steno\n---\n").unwrap();
    // No agent CLI in the PATH: only the skill folders are touched.
    let out =
        steno(&h).env("HOME", &home).env("USERPROFILE", &home).env("PATH", NO_AGENT_PATH).args(["skill", "uninstall"]).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!skill.exists(), "{stdout}");
    assert!(stdout.contains("absent") && stdout.contains(".claude/skills/steno"), "{stdout}");
    let _ = std::fs::remove_dir_all(&base);
}

/// `steno ask` speaks the interface language saved in the settings (`profile.language`), not
/// French whatever the user chose: its excerpts heading, "nothing found" and request outcomes.
#[test]
fn ask_follows_the_interface_language() {
    let h = std::env::temp_dir().join(format!("steno-cli-ask-lang-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&h);
    std::fs::create_dir_all(&h).unwrap();
    assert!(steno(&h).arg("jobs").status().unwrap().success());
    let set_language = |lang: &str| {
        let db = rusqlite::Connection::open(h.join("steno.db")).unwrap();
        db.execute(
            "INSERT INTO settings (key, value) VALUES ('profile', ?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [format!(r#"{{"language":"{lang}"}}"#)],
        )
        .unwrap();
    };
    let no_excerpt = || {
        let out = steno(&h).args(["ask", "--no-ai", "zzz"]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stderr).to_string()
    };
    set_language("en");
    assert!(no_excerpt().contains("No excerpt found in the history."));
    set_language("fr");
    assert!(no_excerpt().contains("Aucun extrait trouvé dans l'historique."));
    let _ = std::fs::remove_dir_all(&h);
}

/// With `profile.language = "en"`, the wizard, the CLI's own errors and the daemon speak English;
/// with `"fr"`, French (#352).
#[test]
fn init_and_errors_follow_the_interface_language() {
    let base = fresh_home("lang-rest");
    let (h, home) = (base.join("data"), base.join("home"));
    std::fs::create_dir_all(&h).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    assert!(steno(&h).arg("jobs").status().unwrap().success());
    let set_language = |lang: &str| {
        let db = rusqlite::Connection::open(h.join("steno.db")).unwrap();
        db.execute(
            "INSERT INTO settings (key, value) VALUES ('profile', ?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [format!(r#"{{"language":"{lang}"}}"#)],
        )
        .unwrap();
    };
    let export_error = || String::from_utf8_lossy(&steno(&h).arg("export").output().unwrap().stderr).to_string();

    set_language("en");
    // A typo, then no answer: the end of the input stops the wizard.
    let (ok, out, err) = init_with(
        &h, &home, "claud
",
    );
    assert!(!ok);
    assert!(out.contains("Welcome to Sténo.") && out.contains("2/6 — AI agent"), "{out}");
    assert!(out.contains("unknown agent: claud. Accepted answers:"), "{out}");
    assert!(err.contains("Error: input ended: wizard stopped"), "{err}");
    assert_eq!(export_error().trim(), "Error: give a meeting id or --all");

    set_language("fr");
    let (_, out, err) = init_with(
        &h, &home, "claud
",
    );
    assert!(out.contains("Bienvenue dans Sténo.") && out.contains("agent inconnu : claud"), "{out}");
    assert!(err.contains("Error: entrée terminée : assistant interrompu"), "{err}");
    assert_eq!(export_error().trim(), "Error: précisez un identifiant de réunion ou --all");
    let _ = std::fs::remove_dir_all(&base);
}

/// With `profile.language = "en"`, `steno jobs` (its list and the `--run` summary) and `steno skill
/// status` speak English; with `"fr"`, French (#352).
#[test]
#[cfg_attr(windows, ignore = "the skill folders are read from the user's profile, which a test cannot redirect on Windows")]
fn jobs_and_skill_follow_the_interface_language() {
    let base = fresh_home("lang-jobs-skill");
    let (h, home) = (base.join("data"), base.join("home"));
    std::fs::create_dir_all(&h).unwrap();
    // A skills folder for Claude Code, the skill not installed yet; no agent CLI in the PATH.
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    let db = steno_core::db::Db::open(&h.join("steno.db")).unwrap();
    db.enqueue_job_at(steno_core::model::JobKind::ProjectStatus, None, &serde_json::json!({"project_id": 7}), Some("2099-01-02T08:05:00Z"))
        .unwrap();
    drop(db);
    let set_language = |lang: &str| {
        let db = rusqlite::Connection::open(h.join("steno.db")).unwrap();
        db.execute(
            "INSERT INTO settings (key, value) VALUES ('profile', ?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [format!(r#"{{"language":"{lang}"}}"#)],
        )
        .unwrap();
    };
    let run = |args: &[&str]| {
        let out =
            steno(&h).env("TZ", "UTC").env("HOME", &home).env("USERPROFILE", &home).env("PATH", NO_AGENT_PATH).args(args).output().unwrap();
        let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string());
        assert!(out.status.success(), "{args:?}: {stderr}");
        (stdout, stderr)
    };

    set_language("en");
    let (stdout, _) = run(&["jobs"]);
    assert!(stdout.contains("#1 project_status project 7 (pending, attempts 0) — scheduled on 2099-01-02 at 08:05"), "{stdout}");
    let (_, stderr) = run(&["jobs", "--run"]);
    assert!(stderr.contains("0 job(s) run."), "{stderr}");
    assert!(stderr.contains("1 job(s) scheduled for later, the next one on 2099-01-02 at 08:05."), "{stderr}");
    let (stdout, _) = run(&["skill", "status"]);
    assert!(stdout.contains("skill   missing") && stdout.contains(".claude/skills/steno (Claude Code)"), "{stdout}");

    set_language("fr");
    let (stdout, _) = run(&["jobs"]);
    assert!(stdout.contains("#1 project_status projet 7 (pending, essais 0) — prévue le 02/01/2099 à 08:05"), "{stdout}");
    let (_, stderr) = run(&["jobs", "--run"]);
    assert!(stderr.contains("1 tâche(s) prévue(s) plus tard, la prochaine le 02/01/2099 à 08:05."), "{stderr}");
    let (stdout, _) = run(&["skill", "status"]);
    assert!(stdout.contains("skill   absent") && stdout.contains(".claude/skills/steno (Claude Code)"), "{stdout}");
    let _ = std::fs::remove_dir_all(&base);
}

/// Every command and every option of `steno --help` has a help line, in English (#352): the
/// options that had none say what they take, `ask --timeout` that it counts seconds.
#[test]
fn help_is_in_english_with_a_line_for_every_option() {
    let h = fresh_home("help");
    let help = |args: &[&str]| {
        let out = steno(&h).args(args).arg("--help").output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    let main = help(&[]);
    assert!(main.contains("Sténo — local meeting assistant") && main.contains("Asks a question about past meetings"), "{main}");
    let ask = help(&["ask"]);
    assert!(ask.contains("How long to wait for the answer, in seconds") && ask.contains("Exit status: 0 answer printed"), "{ask}");
    assert!(!ask.contains("Code de sortie"), "{ask}");
    for (args, line) in [
        (&["meetings"][..], "How many meetings to list"),
        (&["meetings"][..], "Only the meetings whose title"),
        (&["jobs"][..], "Also runs them now"),
        (&["serve"][..], "Local port to listen on"),
        (&["replay"][..], "Replay speed"),
        (&["simulate"][..], "Longest wait for the meeting and its summary, in seconds"),
        (&["settings"][..], "Imports settings from a TOML file"),
        (&["settings", "export"][..], "File to write"),
    ] {
        assert!(help(args).contains(line), "steno {args:?} --help: {line}");
    }
    // Every argument and subcommand listed in every help screen has a description: clap puts it
    // on the same line, after two spaces at least, or below it (indented further).
    let mut screens: Vec<Vec<&str>> = vec![vec![]];
    let commands = [
        "ask",
        "doctor",
        "init",
        "update",
        "export",
        "export-project",
        "export-selection",
        "import",
        "mcp",
        "skill",
        "meetings",
        "settings",
        "jobs",
        "replay",
        "simulate",
        "daemon",
        "serve",
    ];
    screens.extend(commands.iter().map(|c| vec![*c]));
    screens.extend(["install", "status", "uninstall"].iter().map(|c| vec!["skill", *c]));
    screens.extend(["export", "import", "show"].iter().map(|c| vec!["settings", *c]));
    screens.push(vec!["meetings", "delete"]);
    for args in screens {
        let text = help(&args);
        let lines: Vec<&str> = text.lines().collect();
        let mut in_list = false;
        for (i, line) in lines.iter().enumerate() {
            if ["Arguments:", "Options:", "Commands:"].contains(line) {
                in_list = true;
                continue;
            }
            in_list &= !line.is_empty();
            let entry = line.trim_start();
            let listed = in_list && line.starts_with("  ") && !line.starts_with("          ");
            // Not only clap's `[default: …]`.
            let same_line = entry.split_once("  ").is_some_and(|(_, d)| !d.trim().is_empty() && !d.trim().starts_with('['));
            let described = same_line || lines.get(i + 1).is_some_and(|next| next.starts_with("          "));
            assert!(!listed || described, "steno {args:?} --help: no description for {entry:?}\n{text}");
        }
    }
    let _ = std::fs::remove_dir_all(&h);
}

/// A data folder and a `claude` that is installed (it answers `--version`) but whose runs never
/// end: each run writes its pid to `<home>/agent.pid`, then sleeps. Returns the data folder and
/// the `PATH` that puts this `claude` first.
#[cfg(unix)]
fn home_with_a_slow_agent(name: &str) -> (PathBuf, String) {
    use std::os::unix::fs::PermissionsExt;
    let h = fresh_home(name);
    let bin = h.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let claude = bin.join("claude");
    std::fs::write(
        &claude,
        format!(
            "#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in --version) echo '9.9.9 (slow Claude Code)'; exit 0;; \
             -p) echo $$ > '{}'; exec sleep 60;; esac; done\nexit 0\n",
            h.join("agent.pid").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}:{}", bin.display(), root().join("fixtures/fake-bin").display(), std::env::var("PATH").unwrap_or_default());
    (h, path)
}

/// Whether process `pid` still exists (a zombie counts until its parent reaps it).
#[cfg(unix)]
fn alive(pid: &str) -> bool {
    Command::new("kill").args(["-0", pid]).stderr(Stdio::null()).status().unwrap().success()
}

/// Starts `args` with the slow agent of `home_with_a_slow_agent`, waits until the agent runs, then
/// presses Ctrl+C (SIGINT to the CLI only: the agent runs in a process group of its own, which the
/// terminal's Ctrl+C does not reach). The CLI exits with 130 and the agent does not outlive it.
#[cfg(unix)]
fn ctrl_c_stops_the_agent(name: &str, args: &[&str]) -> PathBuf {
    let (h, path) = home_with_a_slow_agent(name);
    ctrl_c_stops_the_agent_in(&h, &path, args, "");
    h
}

/// [`ctrl_c_stops_the_agent`] in a data folder prepared by `home_with_a_slow_agent`, with `input`
/// written to the standard input, which stays open.
#[cfg(unix)]
fn ctrl_c_stops_the_agent_in(h: &Path, path: &str, args: &[&str], input: &str) {
    let pid_file = h.join("agent.pid");
    let mut child =
        steno(h).env("PATH", path).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let agent = loop {
        if let Some(pid) = std::fs::read_to_string(&pid_file).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            break pid;
        }
        if std::time::Instant::now() > deadline || child.try_wait().unwrap().is_some() {
            let _ = child.kill();
            panic!("{args:?}: the agent never started ({:?})", child.wait());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let status = stop_with(&mut child, "INT");
    assert_eq!(status.code(), Some(130), "{args:?}: {status:?}");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while alive(&agent) {
        if std::time::Instant::now() > deadline {
            let _ = Command::new("kill").args(["-KILL", &agent]).status();
            panic!("{args:?}: the agent (pid {agent}) outlived the CLI");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(stdin);
}

/// Ctrl+C on `steno ask` stops its agent and cancels the request: no job is left `running`, to be
/// sent to the agent again at the app's next start.
#[cfg(unix)]
#[test]
fn ctrl_c_on_ask_stops_the_agent_and_cancels_the_request() {
    let h = ctrl_c_stops_the_agent("ask-ctrl-c", &["ask", "--croisee", "--timeout", "60", "où en est le verrou de créneau ?"]);
    let db = rusqlite::Connection::open(h.join("steno.db")).unwrap();
    let request: String = db.query_row("SELECT status FROM requests", [], |r| r.get(0)).unwrap();
    assert_eq!(request, "cancelled");
    let running: i64 = db.query_row("SELECT count(*) FROM jobs WHERE status IN ('pending', 'running')", [], |r| r.get(0)).unwrap();
    assert_eq!(running, 0, "no job left to run again");
    drop(db);
    let _ = std::fs::remove_dir_all(&h);
}

/// Ctrl+C on `steno doctor --live` stops the agent of its live test.
#[cfg(unix)]
#[test]
fn ctrl_c_on_doctor_live_stops_the_agent() {
    let h = ctrl_c_stops_the_agent("doctor-ctrl-c", &["doctor", "--live"]);
    let _ = std::fs::remove_dir_all(&h);
}

/// Ctrl+C on `steno jobs --run` stops the agent of the job in progress; the job is not given up:
/// it runs again on the app's next start.
#[cfg(unix)]
#[test]
fn ctrl_c_on_jobs_run_stops_the_agent() {
    let (h, path) = home_with_a_slow_agent("jobs-ctrl-c");
    // A request queued while the app runs (a fresh heartbeat): `steno ask` leaves it to the app.
    assert!(steno(&h).env("PATH", &path).arg("jobs").status().unwrap().success());
    let db = rusqlite::Connection::open(h.join("steno.db")).unwrap();
    db.execute("INSERT INTO runtime (key, value, updated_at) VALUES ('app_heartbeat', '1', ?1)", [steno_core::now_iso()]).unwrap();
    let out =
        steno(&h).env("PATH", &path).args(["ask", "--croisee", "--timeout", "0", "où en est le verrou de créneau ?"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("L'app Sténo traite la demande"), "{}", String::from_utf8_lossy(&out.stderr));
    db.execute("DELETE FROM runtime WHERE key='app_heartbeat'", []).unwrap();

    ctrl_c_stops_the_agent_in(&h, &path, &["jobs", "--run"], "");
    let job: (String, String) = db.query_row("SELECT type, status FROM jobs", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(job.0, "request");
    assert!(matches!(job.1.as_str(), "pending" | "running"), "the job runs again later: {job:?}");
    drop(db);
    let _ = std::fs::remove_dir_all(&h);
}

/// Ctrl+C on `steno init` stops the agent of its test call, and stops the wizard at a question too.
#[cfg(unix)]
#[test]
fn ctrl_c_on_init_stops_the_agent_test_and_the_questions() {
    let (h, path) = home_with_a_slow_agent("init-ctrl-c");
    // The installed agent (the default answer), then the test call.
    ctrl_c_stops_the_agent_in(&h, &path, &["init"], "\n\n");

    let mut child =
        steno(&h).env("PATH", &path).arg("init").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (mut shown, mut buf) = (Vec::new(), [0u8; 512]);
    while !String::from_utf8_lossy(&shown).contains("Agent à utiliser") {
        let n = stdout.read(&mut buf).unwrap();
        assert!(n > 0, "the first question never came: {}", String::from_utf8_lossy(&shown));
        shown.extend_from_slice(&buf[..n]);
    }
    let status = stop_with(&mut child, "INT");
    assert_eq!(status.code(), Some(130), "{status:?}");
    let _ = std::fs::remove_dir_all(&h);
}

/// `steno import <recording>`: the recording is transcribed by the audio sidecar (here `steno
/// replay`, which answers `transcribe_file` with the sample meeting's sentences, a speaker per
/// channel) into a new meeting, confidential when asked; nothing is left in the cache. A file the
/// sidecar cannot read creates no meeting.
#[test]
fn a_recording_is_imported_as_a_meeting() {
    let h = tempfile::Builder::new().prefix("steno-cli-recording-").tempdir().unwrap();
    let sidecar = format!("{} replay {} --speed 0", env!("CARGO_BIN_EXE_steno"), root().join("fixtures/daily-45min.jsonl").display());
    let import = |file: &Path, args: &[&str]| {
        // The meeting id carries the local time: a fixed zone, whatever the machine's (CI runs in UTC).
        steno(h.path())
            .env("STENO_SIDECAR", &sidecar)
            .env("TZ", "Europe/Paris")
            .args(["import", file.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap()
    };
    let recording = h.path().join("Atelier_Hublot.m4a");
    std::fs::write(&recording, b"le rejeu ne lit pas le son").unwrap();
    let out = import(&recording, &["--confidential", "--date", "2026-10-05T14:00:00+02:00", "--context", "Atelier du lot deux."]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let printed = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(printed.starts_with("Réunion importée : 2026-10-05-1400-atelier-hublot"), "{printed}");
    let progress = String::from_utf8_lossy(&out.stderr);
    assert!(progress.contains("Transcription"), "{progress}");
    let list = String::from_utf8_lossy(&steno(h.path()).args(["meetings"]).output().unwrap().stdout).to_string();
    assert!(list.contains("Atelier Hublot"), "{list}");
    let db = rusqlite::Connection::open(h.path().join("steno.db")).unwrap();
    let (confidential, status): (bool, String) = db
        .query_row("SELECT confidential, status FROM meetings WHERE id='2026-10-05-1400-atelier-hublot'", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert!(confidential);
    assert_eq!(status, "done");
    let speakers: Vec<String> = db
        .prepare("SELECT DISTINCT speaker FROM segments ORDER BY speaker")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(speakers, ["Eux-1", "Eux-2"]);
    let asides: i64 = db.query_row("SELECT COUNT(*) FROM segments WHERE text LIKE '%entretien annuel%'", [], |r| r.get(0)).unwrap();
    assert_eq!(asides, 0, "the replay leaves asides out, as a recording would not have them marked");
    let context: String = db.query_row("SELECT text FROM meeting_context", [], |r| r.get(0)).unwrap();
    assert_eq!(context, "Atelier du lot deux.");
    let cache = h.path().join("cache");
    let left: Vec<_> = std::fs::read_dir(&cache).map(|d| d.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
    assert!(left.iter().all(|n| !n.to_string_lossy().starts_with("import-")), "{left:?}");

    let damaged = h.path().join("damaged.mp3");
    std::fs::write(&damaged, b"x").unwrap();
    let out = import(&damaged, &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("endommagé"), "{}", String::from_utf8_lossy(&out.stderr));
    let count: i64 = db.query_row("SELECT COUNT(*) FROM meetings", [], |r| r.get(0)).unwrap();
    assert_eq!(count, 1, "no meeting for a file that cannot be read");

    // `--project` takes a project's name as well as its id.
    db.execute("INSERT INTO projects (id, name, context, created_at) VALUES (7, 'Hublot', '', '2026-10-01T09:00:00+02:00')", []).unwrap();
    let second = h.path().join("Revue_Hublot.wav");
    std::fs::write(&second, b"le rejeu ne lit pas le son").unwrap();
    let out = import(&second, &["--project", "hublot"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let project: i64 = db.query_row("SELECT project_id FROM meetings WHERE title='Revue Hublot'", [], |r| r.get(0)).unwrap();
    assert_eq!(project, 7);
    let out = import(&second, &["--project", "Phare"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("projet introuvable"), "{}", String::from_utf8_lossy(&out.stderr));

    // The .steno options do not apply to a recording, nor the recording's to a .steno file.
    assert!(!import(&recording, &["--update"]).status.success());
    assert!(!import(&h.path().join("x.steno"), &["--title", "Point"]).status.success());
}
