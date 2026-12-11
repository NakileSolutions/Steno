//! Note-vault format of the automatic export (#942), in a made-up world.

use super::*;
use crate::core::Core;
use crate::model::{JobKind, ProjectSettings};

fn meeting(id: &str, title: &str, project_id: Option<i64>) -> Meeting {
    Meeting {
        id: id.into(),
        title: Some(title.into()),
        title_source: Some("user".into()),
        started_at: "2026-12-04T09:30:00+01:00".into(),
        ended_at: Some("2026-12-04T10:15:00+01:00".into()),
        status: "done".into(),
        confidential: false,
        agent_provider: None,
        agent_session_id: None,
        correlation: None,
        call_app: None,
        project_id,
    }
}

fn say(db: &Db, id: &str, t0: f64, speaker: &str, text: &str, private: bool) {
    db.insert_segment(&crate::db::NewSegment {
        meeting_id: id.into(),
        ts: "2026-12-04T09:30:01+01:00".into(),
        t0: Some(t0),
        t1: Some(t0 + 2.0),
        channel: if speaker == "Moi" { "me".into() } else { "them".into() },
        speaker: speaker.into(),
        text: text.into(),
        private,
        is_echo: false,
    })
    .unwrap();
}

fn style(wikilinks: bool) -> AutoExportStyle {
    AutoExportStyle { vault: true, wikilinks, me: Some("Alex Martin".into()) }
}

/// A core whose automatic export folder is `dir`, in the note-vault format.
fn vault_core(dir: &Path) -> Core {
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut s = core.settings();
    s.privacy.auto_export_dir = Some(dir.display().to_string());
    s.privacy.auto_export_vault = true;
    s.profile.name = "Alex Martin".into();
    core.save_settings(s).unwrap();
    core
}

/// Inserts a summarized meeting and writes its export as the export job does.
fn exported(core: &Core, dir: &Path, id: &str, title: &str, project_id: Option<i64>) -> PathBuf {
    core.db().insert_meeting(&meeting(id, title, project_id)).unwrap();
    core.db().save_report(id, &format!("# {title}\n\n## En bref\nLe lot 2 avance.\n"), None, None, false).unwrap();
    export(core, dir, id).unwrap()
}

fn export(core: &Core, dir: &Path, id: &str) -> Option<PathBuf> {
    super::super::auto_export_as(core.db(), id, dir, "fr", &AutoExportStyle::from_settings(&core.settings())).unwrap()
}

/// Names of the files in the export folder, sorted.
fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn name(id: &str, base: &str) -> String {
    format!("{base} [{}].md", short_id(id))
}

#[test]
fn short_id_is_six_stable_hex_digits() {
    let a = short_id("2026-12-04-0930-weekly-committee");
    assert_eq!(a.len(), 6);
    assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(a, short_id("2026-12-04-0930-weekly-committee"));
    assert_ne!(a, short_id("2026-12-04-1400-weekly-committee"));
}

/// File names are safe on macOS, Linux and Windows, and in a wikilink.
#[test]
fn file_name_is_safe_everywhere() {
    assert_eq!(safe_title("Weekly committee"), "Weekly committee");
    assert_eq!(safe_title("R&D: plan/budget? <v2> \"final\" | [draft] #3 ^x"), "R&D plan budget v2 final draft 3 x");
    assert_eq!(safe_title("..\\..\\etc"), "etc");
    assert_eq!(safe_title("  line\none\ttwo.  "), "line one two");
    assert_eq!(safe_title("con"), "_con");
    assert_eq!(safe_title("LPT1"), "_LPT1");
    assert_eq!(safe_title("..."), "");
    let long = safe_title(&"é".repeat(400));
    assert!(long.len() <= MAX_TITLE_BYTES && !long.is_empty(), "{}", long.len());

    let mut m = meeting("2026-12-04-0930-x", "Point / budget", None);
    assert_eq!(base_name(&m, "en"), "2026-12-04 Point budget");
    m.title = Some("///".into());
    assert_eq!(base_name(&m, "en"), "2026-12-04 Meeting");
    assert_eq!(base_name(&m, "fr"), "2026-12-04 Réunion");
}

#[test]
fn header_id_reads_only_the_yaml_header() {
    assert_eq!(header_id("---\ndate: 2026-12-04\nsteno_id: \"m1\"\n---\n").as_deref(), Some("m1"));
    assert_eq!(header_id("---\r\nsteno_id: m1\r\n---\r\n").as_deref(), Some("m1"));
    assert_eq!(header_id("# Title\nsteno_id: \"m1\"\n"), None);
    assert_eq!(header_id("---\ndate: x\n---\nsteno_id: \"m1\"\n"), None);
}

/// Readable name, YAML header, wikilinks, tasks, no aside, in the user's language.
#[test]
fn note_vault_export_has_name_header_links_and_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let core = vault_core(dir.path());
    let db = core.db();
    let p = core.create_project("Nova").unwrap().project.id;
    db.insert_meeting(&meeting("2026-12-04-0930-weekly-committee", "Weekly committee", Some(p))).unwrap();
    let id = "2026-12-04-0930-weekly-committee";
    say(db, id, 1.0, "Moi", "On garde le planning.", false);
    say(db, id, 5.0, "Eux-1", "D'accord pour vendredi.", false);
    say(db, id, 9.0, "Eux-2", "Je relance le support.", false);
    say(db, id, 12.0, "Moi", "Note secrète pour moi.", true);
    db.upsert_speaker(id, "Eux-1", Some("Lina Duval")).unwrap();
    db.save_report(
        id,
        "# Weekly committee\n\n## En bref\nLe lot 2 avance.\n\n## Actions — qui / quoi / échéance\n- **Lina** — écrire la note — vendredi\n\n## Questions ouvertes\n- Le budget ?\n",
        None,
        None,
        false,
    )
    .unwrap();
    db.add_action(id, Some("Eux-1"), "Écrire la note", Some("2026-12-11")).unwrap();
    let done = db.add_action(id, Some("Moi"), "Réserver la salle", None).unwrap();
    db.set_action_status(done, "done").unwrap();
    db.add_action(id, Some("Eux-2"), "Relancer le support", None).unwrap();
    db.add_action(id, None, "Mettre à jour le wiki", None).unwrap();

    let path = super::super::auto_export_as(db, id, dir.path(), "fr", &style(true)).unwrap().unwrap();
    assert_eq!(path, dir.path().join(name(id, "2026-12-04 Weekly committee")));
    assert_eq!(files(dir.path()), [name(id, "2026-12-04 Weekly committee")]);
    let md = std::fs::read_to_string(&path).unwrap();
    let header = format!(
        "---\ndate: 2026-12-04\nproject: \"[[Nova]]\"\nparticipants:\n  - \"[[Alex Martin]]\"\n  - \"[[Lina Duval]]\"\ntags:\n  - steno\n  - nova\nduration: 45\nsteno_id: \"{id}\"\n---\n\n# Weekly committee\n"
    );
    assert!(md.starts_with(&header), "{md}");
    for expected in [
        "## Actions — qui / quoi / échéance\n- [ ] [[Lina Duval]]: Écrire la note (2026-12-11)\n- [x] [[Alex Martin]]: Réserver la salle\n- [ ] Intervenant 2: Relancer le support\n- [ ] Mettre à jour le wiki\n\n## Questions ouvertes\n",
        "## Transcription\n",
        "Moi : On garde le planning.",
    ] {
        assert!(md.contains(expected), "{expected:?} missing from {md}");
    }
    assert!(!md.contains("**Lina** — écrire la note"), "the summary's own action list is replaced: {md}");
    assert!(!md.contains("secrète"), "an aside is never exported: {md}");

    // Without wikilinks, in English.
    let path = super::super::auto_export_as(db, id, dir.path(), "en", &style(false)).unwrap().unwrap();
    let md = std::fs::read_to_string(&path).unwrap();
    assert!(md.contains("project: \"Nova\"\nparticipants:\n  - \"Alex Martin\"\n  - \"Lina Duval\"\n"), "{md}");
    assert!(
        md.contains("- [ ] Lina Duval: Écrire la note (2026-12-11)\n- [x] Alex Martin: Réserver la salle\n- [ ] Speaker 2: Relancer"),
        "{md}"
    );
    assert!(md.contains("## Transcript\n") && !md.contains("[["), "{md}");
    assert_eq!(files(dir.path()), [name(id, "2026-12-04 Weekly committee")]);
}

/// A decision that replaces an earlier one says so; one replaced since says so too; a decision of a
/// meeting now confidential is never quoted.
#[test]
fn replaced_decisions_are_said_in_the_text() {
    let db = Db::open_in_memory().unwrap();
    let mut old = meeting("old", "Kick-off", None);
    old.started_at = "2026-11-20T09:30:00+01:00".into();
    db.insert_meeting(&old).unwrap();
    db.insert_meeting(&meeting("new", "Weekly committee", None)).unwrap();
    let mut secret = meeting("secret", "Budget review", None);
    secret.started_at = "2026-11-27T09:30:00+01:00".into();
    db.insert_meeting(&secret).unwrap();
    let decide = |mid: &str, text: &str| -> i64 {
        db.with(|c| {
            c.execute("INSERT INTO decisions (meeting_id, text, created_at) VALUES (?1, ?2, '2026-12-04T10:00:00+01:00')", [mid, text])?;
            Ok(c.last_insert_rowid())
        })
        .unwrap()
    };
    let postgres = decide("old", "Garder Postgres");
    let friday = decide("secret", "Livrer vendredi");
    decide("new", "Passer à SQLite");
    db.set_replaced_decisions("new", &[crate::model::ReplacedDecision { id: postgres, by: "Passer à SQLite".into() }]).unwrap();
    db.set_replaced_decisions("secret", &[]).unwrap();
    db.with(|c| c.execute("UPDATE decisions SET replaced_in='new', replaced_by='Livrer lundi' WHERE id=?1", [friday])).unwrap();
    db.with(|c| c.execute("UPDATE meetings SET confidential=1 WHERE id='secret'", [])).unwrap();
    db.save_report("new", "# Weekly committee\n\n## Décisions\n- Passer à SQLite\n", None, None, false).unwrap();
    db.save_report("old", "# Kick-off\n\n## En bref\nDémarrage.\n", None, None, false).unwrap();

    let d = db.meeting_detail("new").unwrap().unwrap();
    let md = markdown(&db, &d, "fr", &style(true)).unwrap();
    assert!(md.contains("## Décisions\n- Passer à SQLite — remplace « Garder Postgres » (Kick-off, 20/11/2026 09:30)\n"), "{md}");
    assert!(!md.contains("Livrer"), "{md}");

    // The earlier meeting says its decision was replaced, and by what, under a heading of its own.
    let d = db.meeting_detail("old").unwrap().unwrap();
    let md = markdown(&db, &d, "en", &style(true)).unwrap();
    assert!(
        md.contains("## Decisions\n- ~~Garder Postgres~~ — replaced by “Passer à SQLite” (Weekly committee, 2026-12-04 09:30)\n"),
        "{md}"
    );
}

/// Confidential and deleted meetings lose their note-vault file, never another file: a copy, a
/// file of another meeting with the same short id, a folder.
#[tokio::test]
async fn removal_on_confidential_and_delete() {
    let dir = tempfile::tempdir().unwrap();
    let core = vault_core(dir.path());
    let a = exported(&core, dir.path(), "m1", "Weekly committee", None);
    let b = exported(&core, dir.path(), "m2", "Design review", None);
    // A header edited away still counts as the meeting's file.
    std::fs::write(&b, "My own notes about the review").unwrap();
    // The user's files: a copy, a file of another meeting under m1's short id, a plain note.
    let copy = format!("{} copy.md", a.file_stem().unwrap().to_string_lossy());
    std::fs::write(dir.path().join(&copy), "---\nsteno_id: \"m1\"\n---\n").unwrap();
    let other = name("m1", "2026-12-01 Other");
    std::fs::write(dir.path().join(&other), "---\nsteno_id: \"m9\"\n---\n").unwrap();
    std::fs::write(dir.path().join("notes.md"), "Mes notes").unwrap();
    std::fs::create_dir(dir.path().join(name("m2", "2026-12-04 Folder"))).unwrap();

    core.set_confidential("m1", true).unwrap();
    assert!(!a.exists());
    assert!(dir.path().join(&copy).exists() && dir.path().join(&other).exists());
    assert_eq!(export(&core, dir.path(), "m1"), None, "never a confidential meeting");
    assert!(!a.exists());
    // Back (misclick): written again.
    core.set_confidential("m1", false).unwrap();
    core.run_pending_jobs().await.unwrap();
    assert!(a.exists());

    core.delete_meeting("m2").unwrap();
    assert!(!b.exists());
    assert!(dir.path().join(name("m2", "2026-12-04 Folder")).is_dir());
    core.delete_meeting("m1").unwrap();
    assert!(!a.exists());
    let mut left = vec![copy, other, name("m2", "2026-12-04 Folder"), "notes.md".to_string()];
    left.sort();
    assert_eq!(files(dir.path()), left);
}

/// Renaming a meeting or its project rewrites the file under its new name: no orphan file.
#[tokio::test]
async fn rename_of_meeting_or_project_leaves_no_orphan() {
    let dir = tempfile::tempdir().unwrap();
    let core = vault_core(dir.path());
    let p = core.create_project("Nova").unwrap().project.id;
    exported(&core, dir.path(), "m1", "Weekly committee", Some(p));

    core.rename_meeting("m1", "Steering committee").unwrap();
    assert!(core.db().has_job(JobKind::Export, "m1", &["pending"]).unwrap());
    core.run_pending_jobs().await.unwrap();
    assert_eq!(files(dir.path()), [name("m1", "2026-12-04 Steering committee")]);

    core.update_project(p, "Nova Next", None, None, None).unwrap();
    core.run_pending_jobs().await.unwrap();
    assert_eq!(files(dir.path()), [name("m1", "2026-12-04 Steering committee")]);
    let md = std::fs::read_to_string(dir.path().join(name("m1", "2026-12-04 Steering committee"))).unwrap();
    assert!(md.contains("project: \"[[Nova Next]]\"") && md.contains("  - nova-next\n"), "{md}");

    // Detached by deleting the project: the header no longer names it.
    core.delete_project(p, false).unwrap();
    core.run_pending_jobs().await.unwrap();
    let md = std::fs::read_to_string(dir.path().join(name("m1", "2026-12-04 Steering committee"))).unwrap();
    assert!(!md.contains("project:"), "{md}");

    // A confidential project's meetings are not written again.
    let q = core.create_project("Orion").unwrap().project.id;
    core.set_meeting_project("m1", Some(q)).unwrap();
    core.run_pending_jobs().await.unwrap();
    core.set_project_settings(q, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    core.update_project(q, "Orion 2", None, None, None).unwrap();
    assert!(!core.db().has_job(JobKind::Export, "m1", &["pending"]).unwrap());
    assert!(files(dir.path()).is_empty());
}

/// Two meetings with the same day and title get two files; a user's file is never overwritten.
#[test]
fn name_collisions_keep_every_file() {
    let dir = tempfile::tempdir().unwrap();
    let core = vault_core(dir.path());
    let a = exported(&core, dir.path(), "m1", "Weekly committee", None);
    let b = exported(&core, dir.path(), "m2", "Weekly committee", None);
    assert_ne!(a, b);
    // Same short id, same day and title (forced here): the second takes ` (2)`.
    let m = meeting("m1", "Weekly committee", None);
    std::fs::remove_file(&a).unwrap();
    std::fs::write(dir.path().join(name("m1", "2026-12-04 Weekly committee")), "---\nsteno_id: \"other\"\n---\nTheirs\n").unwrap();
    let p = target(dir.path(), &m, "fr").unwrap();
    assert_eq!(p, dir.path().join(name("m1", "2026-12-04 Weekly committee (2)")));
    let p = export(&core, dir.path(), "m1").unwrap();
    assert_eq!(p, dir.path().join(name("m1", "2026-12-04 Weekly committee (2)")));
    assert!(std::fs::read_to_string(dir.path().join(name("m1", "2026-12-04 Weekly committee"))).unwrap().contains("Theirs"));
    // Exported again: the same file, not a third one.
    assert_eq!(export(&core, dir.path(), "m1").unwrap(), p);
    assert_eq!(files(dir.path()).len(), 3);
}

/// Switching the format rewrites the files already written in the other format, and removes them.
#[tokio::test]
async fn switching_format_rewrites_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let mut s = core.settings();
    s.privacy.auto_export_dir = Some(dir.path().display().to_string());
    core.save_settings(s).unwrap();
    exported(&core, dir.path(), "m1", "Weekly committee", None);
    assert_eq!(files(dir.path()), ["m1.md"]);

    let mut s = core.settings();
    s.privacy.auto_export_vault = true;
    core.save_settings(s).unwrap();
    core.run_pending_jobs().await.unwrap();
    assert_eq!(files(dir.path()), [name("m1", "2026-12-04 Weekly committee")]);

    let mut s = core.settings();
    s.privacy.auto_export_vault = false;
    core.save_settings(s).unwrap();
    core.run_pending_jobs().await.unwrap();
    assert_eq!(files(dir.path()), ["m1.md"]);
}

/// Two meeting ids whose short ids are the same, found by a bounded, deterministic search (a
/// 24-bit short id gives a pair within a few thousand ids).
fn same_short_id_pair() -> (String, String) {
    let mut seen = std::collections::HashMap::new();
    for n in 0..100_000 {
        let id = format!("2026-12-04-0930-meeting-{n}");
        if let Some(first) = seen.insert(short_id(&id), id.clone()) {
            return (first, id);
        }
    }
    panic!("no short-id collision in 100000 ids");
}

/// Two real meetings with the same short id, day and title keep a file each, through export,
/// export again, confidentiality and deletion.
#[tokio::test]
async fn real_short_id_collision_keeps_each_meetings_file() {
    let (a_id, b_id) = same_short_id_pair();
    assert_ne!(a_id, b_id);
    assert_eq!(short_id(&a_id), short_id(&b_id));
    let dir = tempfile::tempdir().unwrap();
    let core = vault_core(dir.path());
    let a = exported(&core, dir.path(), &a_id, "Weekly committee", None);
    let b = exported(&core, dir.path(), &b_id, "Weekly committee", None);
    assert_eq!(a, dir.path().join(name(&a_id, "2026-12-04 Weekly committee")));
    assert_eq!(b, dir.path().join(name(&b_id, "2026-12-04 Weekly committee (2)")));
    let owner_of = |p: &Path| header_id(&std::fs::read_to_string(p).unwrap());
    assert_eq!(owner_of(&a).as_deref(), Some(a_id.as_str()));
    assert_eq!(owner_of(&b).as_deref(), Some(b_id.as_str()));

    // Exported again, in either order: the same two files.
    assert_eq!(export(&core, dir.path(), &b_id).unwrap(), b);
    assert_eq!(export(&core, dir.path(), &a_id).unwrap(), a);
    assert_eq!(files(dir.path()).len(), 2);
    assert_eq!(owner_of(&a).as_deref(), Some(a_id.as_str()));
    assert_eq!(owner_of(&b).as_deref(), Some(b_id.as_str()));

    // Confidential: only its own file goes, and comes back under the same name.
    core.set_confidential(&a_id, true).unwrap();
    assert!(!a.exists());
    assert_eq!(owner_of(&b).as_deref(), Some(b_id.as_str()));
    core.set_confidential(&a_id, false).unwrap();
    core.run_pending_jobs().await.unwrap();
    assert_eq!(owner_of(&a).as_deref(), Some(a_id.as_str()));
    assert_eq!(files(dir.path()).len(), 2);

    // Deleted: only its own file goes.
    core.delete_meeting(&b_id).unwrap();
    assert!(!b.exists());
    assert_eq!(owner_of(&a).as_deref(), Some(a_id.as_str()));
    core.delete_meeting(&a_id).unwrap();
    assert!(files(dir.path()).is_empty());
}

/// Every candidate name taken (files of other meetings, a user's folders): the export fails with
/// an error, touches nothing, and other meetings still export.
#[test]
fn no_free_name_is_an_error_and_overwrites_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let core = vault_core(dir.path());
    let id = "2026-12-04-0930-weekly-committee";
    let m = meeting(id, "Weekly committee", None);
    let base = "2026-12-04 Weekly committee";
    let mut taken = vec![];
    for n in 1..=100 {
        let p = dir.path().join(candidate(base, id, n));
        if n % 10 == 0 {
            std::fs::create_dir(&p).unwrap();
        } else {
            std::fs::write(&p, format!("---\nsteno_id: \"other-{n}\"\n---\nTheirs {n}\n")).unwrap();
        }
        taken.push(p);
    }
    let before = files(dir.path());
    let content = |p: &Path| if p.is_dir() { None } else { Some(std::fs::read(p).unwrap()) };
    let contents: Vec<_> = taken.iter().map(|p| content(p)).collect();

    let err = target(dir.path(), &m, "fr").unwrap_err();
    assert!(err.to_string().contains("aucun nom de fichier libre") && err.to_string().contains(id), "{err}");
    core.db().insert_meeting(&m).unwrap();
    core.db().save_report(id, "# Weekly committee\n\n## En bref\nLe lot 2 avance.\n", None, None, false).unwrap();
    assert!(super::super::auto_export_as(core.db(), id, dir.path(), "fr", &AutoExportStyle::from_settings(&core.settings())).is_err());
    assert_eq!(files(dir.path()), before, "no file added or removed, no temporary file left");
    assert_eq!(taken.iter().map(|p| content(p)).collect::<Vec<_>>(), contents, "no file changed");

    // Another meeting, even with the same title and day, is not affected.
    let other = exported(&core, dir.path(), "m2", "Weekly committee", None);
    assert_eq!(other, dir.path().join(name("m2", base)));
    assert_eq!(files(dir.path()).len(), 101);
}
