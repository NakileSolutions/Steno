#![cfg(test)]
//! Archives of `.steno` files (issue #552): several meetings or projects shared at once, then
//! opened and imported on another install; and archives that must be refused.

use super::archive::decode_base64 as decode_archive;
use super::archive::*;
use super::tests::{ID, PASSWORD, core_of, count, english, error, meeting, protected, sample, say, unzip, written_at, zip_of};
use super::*;
use crate::core::Core;
use crate::events::CoreEvent;
use crate::model::ProjectSettings;
use std::io::Read as _;

/// The later meeting of `sample` (it replaced one of the sample's decisions).
const LATER: &str = "2026-11-26-1000-revue-nova";
/// A confidential meeting: never shared.
const SECRET: &str = "2026-11-27-0900-budget-nova";
/// A planned meeting: not taken place yet.
const PLANNED: &str = "2026-12-10-1000-revue-nova";
/// No such meeting.
const GONE: &str = "2026-01-05-0900-deleted";

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// Every entry of an archive: its name, how it is compressed, its content.
fn entries(bytes: &[u8]) -> Vec<(String, zip::CompressionMethod, Vec<u8>)> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut f = zip.by_index(i).unwrap();
            let mut data = vec![];
            f.read_to_end(&mut data).unwrap();
            (f.name().unwrap().to_string(), f.compression(), data)
        })
        .collect()
}

/// The sample meeting and its later one (both finished), a confidential meeting and a planned one.
fn meetings_sample(core: &Core) {
    sample(core);
    let db = core.db();
    let mut secret = meeting(SECRET, "Budget Nova", "done");
    secret.started_at = "2026-11-27T09:00:00+01:00".into();
    secret.ended_at = Some("2026-11-27T09:30:00+01:00".into());
    secret.confidential = true;
    db.insert_meeting(&secret).unwrap();
    db.save_report(SECRET, "# Budget Nova\n\nEnveloppe de 40 000 euros.", Some("local"), None, false).unwrap();
    let mut planned = meeting(PLANNED, "Revue Nova de décembre", "planned");
    planned.started_at = "2026-12-10T10:00:00+01:00".into();
    planned.ended_at = None;
    db.insert_meeting(&planned).unwrap();
}

fn left(id: SelectedId, title: Option<&str>, reason: SelectionLeftOutReason) -> SelectionLeftOut {
    SelectionLeftOut { id, title: title.map(String::from), reason }
}

/// A small valid meeting file (one sentence), written by another install.
fn small_meeting_file() -> Vec<u8> {
    let core = core_of("Camille Durand");
    core.db().insert_meeting(&meeting(ID, "Revue Nova", "done")).unwrap();
    say(core.db(), ID, "them", "Eux-1", 1.0, "Bonjour.");
    core.export_meeting_file(ID, true, None).unwrap()
}

/// An archive written by Sténo holding `files` (name, content).
fn archive_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = Writer::new();
    for (name, data) in files {
        w.add(name, data).unwrap();
    }
    w.finish().unwrap()
}

/// `MeetingsChanged` events received since `events` was subscribed.
fn refreshes(events: &mut tokio::sync::broadcast::Receiver<CoreEvent>) -> usize {
    std::iter::from_fn(|| events.try_recv().ok()).filter(|e| matches!(e, CoreEvent::MeetingsChanged)).count()
}

#[test]
fn three_meetings_shared_at_once_the_confidential_one_left_out_and_named() {
    let sender = core_of("Camille Durand");
    meetings_sample(&sender);
    let selection = Selection::Meetings(ids(&[ID, SECRET, LATER, PLANNED, GONE, ID]));
    let expected = SelectionShare {
        files: 2,
        left_out: vec![
            left(SelectedId::Meeting(SECRET.into()), Some("Budget Nova"), SelectionLeftOutReason::Confidential),
            left(SelectedId::Meeting(PLANNED.into()), Some("Revue Nova de décembre"), SelectionLeftOutReason::Planned),
            left(SelectedId::Meeting(GONE.into()), None, SelectionLeftOutReason::NotFound),
        ],
        meetings_left_out: vec![],
    };
    // Named before anything is written.
    assert_eq!(sender.preview_share_selection(&selection).unwrap(), expected);
    assert_eq!(count(sender.db(), "meeting_shares"), 0, "the preview writes nothing");

    let archive = sender.export_selection_archive(&selection, true, None).unwrap();
    assert_eq!(archive.share, expected, "the same answer once written");
    assert!(archive.name.starts_with("steno-reunions-") && archive.name.ends_with(".zip"), "{}", archive.name);
    let files = entries(&archive.bytes);
    let names: Vec<&str> = files.iter().map(|(n, _, _)| n.as_str()).collect();
    assert_eq!(names, [format!("{ID}.steno"), format!("{LATER}.steno")], "one file per meeting, in the order given, each once");
    for (name, method, data) in &files {
        assert_eq!(*method, zip::CompressionMethod::Stored, "{name}: stored as it is");
        // Each one is a `.steno` file, read as one received alone.
        let file = read(data).unwrap();
        assert_eq!((file.manifest.kind.as_str(), file.manifest.transcript), (KIND_MEETING, true), "{name}");
        assert_eq!(file.manifest.sender.as_deref(), Some("Camille Durand"));
    }
    assert_eq!(read(&files[0].2).unwrap().meetings[0].segments.len(), 4, "its public transcript, as the file alone holds it");
    let all: String = files.iter().flat_map(|(_, _, d)| unzip(d)).map(|(_, text)| text).collect();
    for private in [SECRET, "Budget Nova", "40 000", PLANNED, "budget confidentiel", "salle voisine"] {
        assert!(!all.contains(private), "{private}");
    }
    assert_eq!(count(sender.db(), "meeting_shares"), 2, "the meetings shared got their share id");

    // Nothing that can be shared: refused, nothing written.
    let e = error(sender.export_selection_archive(&Selection::Meetings(ids(&[SECRET, PLANNED])), false, None));
    assert_eq!(e, "aucun élément à partager");
    assert_eq!(crate::i18n_messages::localize("en", &e), "nothing to share");
}

#[test]
fn two_projects_shared_at_once_each_with_its_meetings() {
    let sender = core_of("Camille Durand");
    meetings_sample(&sender);
    let nova = sender.create_project("Nova").unwrap().project.id;
    for m in [ID, SECRET] {
        sender.set_meeting_project(m, Some(nova)).unwrap();
    }
    let orion = sender.create_project("Orion").unwrap().project.id;
    sender.set_meeting_project(LATER, Some(orion)).unwrap();
    let hidden = sender.create_project("Projet secret").unwrap().project.id;
    sender.set_project_settings(hidden, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    let selection = Selection::Projects(vec![nova, hidden, orion, 999]);
    let expected = SelectionShare {
        files: 2,
        left_out: vec![
            left(SelectedId::Project(hidden), Some("Projet secret"), SelectionLeftOutReason::Confidential),
            left(SelectedId::Project(999), None, SelectionLeftOutReason::NotFound),
        ],
        meetings_left_out: vec![LeftOutMeeting {
            meeting_id: SECRET.into(),
            title: Some("Budget Nova".into()),
            started_at: "2026-11-27T09:00:00+01:00".into(),
            reason: LeftOutReason::Confidential,
        }],
    };
    assert_eq!(sender.preview_share_selection(&selection).unwrap(), expected);
    assert_eq!(count(sender.db(), "project_shares"), 0, "the preview writes nothing");

    let archive = sender.export_selection_archive(&selection, false, None).unwrap();
    assert_eq!(archive.share, expected);
    assert!(archive.name.starts_with("steno-projets-"), "{}", archive.name);
    let files = entries(&archive.bytes);
    let names: Vec<&str> = files.iter().map(|(n, _, _)| n.as_str()).collect();
    assert_eq!(names, ["nova.steno", "orion.steno"]);
    let shown: Vec<(String, Vec<String>, bool)> = files
        .iter()
        .map(|(_, _, d)| {
            let f = read(d).unwrap();
            assert_eq!(f.manifest.kind, KIND_PROJECT);
            (f.project.unwrap().template.name, f.meetings.iter().map(|m| m.started_at.clone()).collect(), f.manifest.transcript)
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("Nova".to_string(), vec!["2026-11-24T10:00:00+01:00".to_string()], false),
            ("Orion".to_string(), vec!["2026-11-26T10:00:00+01:00".to_string()], false),
        ]
    );
    let all: String = files.iter().flat_map(|(_, _, d)| unzip(d)).map(|(_, text)| text).collect();
    for private in [SECRET, "Budget Nova", "Projet secret"] {
        assert!(!all.contains(private), "{private}");
    }
}

#[test]
fn file_names_are_given_once_whatever_their_case() {
    let sender = core_of("Camille Durand");
    let projects: Vec<i64> = ["Nova", "NOVA !", "Nova"].iter().map(|n| sender.create_project(n).unwrap().project.id).collect();
    let archive = sender.export_selection_archive(&Selection::Projects(projects), false, None).unwrap();
    let files = entries(&archive.bytes);
    let names: Vec<&str> = files.iter().map(|(n, _, _)| n.as_str()).collect();
    assert_eq!(names, ["nova.steno", "nova-2.steno", "nova-3.steno"]);
    let projects: Vec<String> = files.iter().map(|(_, _, d)| read(d).unwrap().project.unwrap().template.name).collect();
    assert_eq!(projects, ["Nova", "NOVA !", "Nova"], "each file its own project");

    let mut w = Writer::new();
    assert_eq!(w.add("Revue.steno", b"a").unwrap(), "Revue.steno");
    assert_eq!(w.add("revue.STENO", b"b").unwrap(), "revue-2.STENO", "the same name in another case");
    assert_eq!(w.add("revue-2.steno", b"c").unwrap(), "revue-2-2.steno");
    assert_eq!(w.add("notes", b"d").unwrap(), "notes");
    assert_eq!(w.add("NOTES", b"e").unwrap(), "NOTES-2");
    let names: Vec<String> = entries(&w.finish().unwrap()).into_iter().map(|(n, _, _)| n).collect();
    assert_eq!(names, ["Revue.steno", "revue-2.STENO", "revue-2-2.steno", "notes", "NOTES-2"]);
}

/// The password protects each file on its own, with the export costs: each one opens alone once
/// the archive is unzipped, and the archive as a whole asks for it.
#[test]
fn a_password_protects_each_file_which_then_opens_alone() {
    let sender = core_of("Camille Durand");
    meetings_sample(&sender);
    let selection = Selection::Meetings(ids(&[ID, LATER]));
    // Refused before anything: no meeting gets a share id.
    let e = error(sender.export_selection_archive(&selection, false, Some("short")));
    assert_eq!(e, "mot de passe trop court (au moins 8 caractères)");
    assert_eq!(count(sender.db(), "meeting_shares"), 0);

    let archive = sender.export_selection_archive(&selection, false, Some(PASSWORD)).unwrap();
    let costs: Vec<u8> = [64 * 1024u32, 3, 1].iter().flat_map(|c| c.to_le_bytes()).collect();
    for (name, _, data) in entries(&archive.bytes) {
        assert!(crypt::is_protected(&data), "{name}");
        assert_eq!(&data[9..21], costs.as_slice(), "{name}: the export costs");
        assert!(!data.windows(10).any(|w| w == b"Revue Nova"), "{name}: nothing readable");
        let file = read(&unlock(&data, Some(PASSWORD)).unwrap()).unwrap();
        assert_eq!(file.meetings[0].title, "Revue Nova", "{name} opens alone with the password");
    }
    let recipient = core_of("Hugo Petit");
    assert!(PasswordRequired::find(&recipient.inspect_archive(&archive.bytes, None).unwrap_err()));
    let preview = recipient.inspect_archive(&archive.bytes, Some(PASSWORD)).unwrap();
    assert_eq!(preview.files.iter().filter(|f| f.preview.is_some() && f.error.is_none()).count(), 2);
}

/// The archive's password must open its first protected file (otherwise the archive is refused, as
/// a single file with a wrong password is); a later file it does not open is listed as such.
#[test]
fn the_password_of_an_archive_opens_its_first_protected_file_or_refuses_it() {
    let sender = core_of("Camille Durand");
    meetings_sample(&sender);
    let a = sender.export_meeting_file(ID, false, None).unwrap();
    let b = sender.export_meeting_file(LATER, false, None).unwrap();
    let mixed = archive_of(&[("a.steno", &protected(&a, PASSWORD)), ("b.steno", &protected(&b, "un autre mot de passe"))]);
    let recipient = core_of("Hugo Petit");

    // No password: asked for before anything is decrypted.
    let e = recipient.inspect_archive(&mixed, None).unwrap_err();
    assert!(PasswordRequired::find(&e), "{e:#}");
    assert!(PasswordRequired::find(&recipient.import_archive(&mixed, None, &ImportOptions::default()).unwrap_err()));
    assert_eq!(error(recipient.inspect_archive(&mixed, Some("short"))), "mot de passe trop court (au moins 8 caractères)");

    // The first protected file opens: the other one is listed with its reason.
    let preview = recipient.inspect_archive(&mixed, Some(PASSWORD)).unwrap();
    assert_eq!(preview.files[0].preview.as_ref().map(|p| p.meetings[0].title.as_str()), Some("Revue Nova"));
    assert_eq!(
        (preview.files[1].preview.is_none(), preview.files[1].error.as_deref()),
        (true, Some("mot de passe incorrect ou fichier endommagé"))
    );

    // The first protected file does not open: the archive is refused as a whole.
    let swapped = archive_of(&[("b.steno", &protected(&b, "un autre mot de passe")), ("a.steno", &protected(&a, PASSWORD))]);
    let e = recipient.inspect_archive(&swapped, Some(PASSWORD)).unwrap_err();
    assert!(WrongPassword::find(&e));
    assert_eq!(format!("{e:#}"), "mot de passe incorrect ou fichier endommagé");
    // A plain file before it changes nothing: the first *protected* file decides.
    let plain_first = archive_of(&[("a.steno", &a), ("b.steno", &protected(&b, "un autre mot de passe"))]);
    assert!(WrongPassword::find(&recipient.inspect_archive(&plain_first, Some(PASSWORD)).unwrap_err()));
    assert_eq!(count(recipient.db(), "meetings"), 0, "nothing written");

    // Imported: the file that opens, the other one named with its reason; nothing of it written.
    let mut events = recipient.subscribe();
    let out = recipient.import_archive(&mixed, Some(PASSWORD), &ImportOptions::default()).unwrap();
    assert_eq!(out.files[0].meeting.as_ref().map(|m| m.status), Some(ImportStatus::Created));
    assert_eq!(
        (out.files[1].meeting.is_none(), out.files[1].error.as_deref()),
        (true, Some("mot de passe incorrect ou fichier endommagé"))
    );
    assert_eq!(count(recipient.db(), "meetings"), 1);
    assert_eq!(refreshes(&mut events), 1);
}

#[test]
fn an_archive_imported_on_another_install_skips_what_is_already_there() {
    let sender = core_of("Camille Durand");
    meetings_sample(&sender);
    let recipient = core_of("Hugo Petit");
    // One of the meetings was received alone before.
    let alone =
        recipient.import_meeting_file(&sender.export_meeting_file(ID, false, None).unwrap(), None, &ImportOptions::default()).unwrap();
    let archive = sender.export_selection_archive(&Selection::Meetings(ids(&[ID, LATER])), true, None).unwrap();

    let preview = recipient.inspect_archive(&archive.bytes, None).unwrap();
    let names: Vec<&str> = preview.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, [format!("{ID}.steno"), format!("{LATER}.steno")]);
    let p0 = preview.files[0].preview.as_ref().unwrap();
    assert_eq!(p0.existing.as_ref().map(|e| e.meeting_id.as_str()), Some(alone.meeting_id.as_str()), "already here");
    let p1 = preview.files[1].preview.as_ref().unwrap();
    assert_eq!((p1.kind.as_str(), p1.existing.is_none(), p1.merge_candidates.is_empty()), (KIND_MEETING, true, true));
    assert_eq!(count(recipient.db(), "meetings"), 1, "the preview writes nothing");

    // An unknown or archived project: refused before anything is written.
    let options = |project_id| ImportOptions { project_id: Some(project_id), ..Default::default() };
    assert_eq!(error(recipient.import_archive(&archive.bytes, None, &options(4242))), "projet introuvable");
    let archived = recipient.create_project("Ancien").unwrap().project.id;
    recipient.set_project_archived(archived, true).unwrap();
    assert_eq!(error(recipient.import_archive(&archive.bytes, None, &options(archived))), "ce projet est archivé");
    assert_eq!(count(recipient.db(), "meetings"), 1);

    let target = recipient.create_project("Réceptions").unwrap().project.id;
    let mut events = recipient.subscribe();
    let out = recipient.import_archive(&archive.bytes, None, &options(target)).unwrap();
    let statuses: Vec<Option<ImportStatus>> = out.files.iter().map(|f| f.meeting.as_ref().map(|m| m.status)).collect();
    assert_eq!(statuses, [Some(ImportStatus::Existing), Some(ImportStatus::Created)]);
    assert!(out.files.iter().all(|f| f.project.is_none() && f.error.is_none()));
    assert_eq!(refreshes(&mut events), 1, "the windows are told once");
    let created = out.files[1].meeting.as_ref().unwrap().meeting_id.clone();
    assert_eq!(recipient.db().get_meeting(&created).unwrap().unwrap().project_id, Some(target), "into the project chosen");
    assert_eq!(recipient.db().get_meeting(&alone.meeting_id).unwrap().unwrap().project_id, None, "the one already here is not moved");

    // Again: nothing written, no one told.
    let again = recipient.import_archive(&archive.bytes, None, &options(target)).unwrap();
    assert!(again.files.iter().all(|f| f.meeting.as_ref().is_some_and(|m| m.status == ImportStatus::Existing)));
    assert_eq!(refreshes(&mut events), 0);
    assert_eq!(count(recipient.db(), "meetings"), 2);

    // A newer export of a meeting imported before: updated only when asked.
    let later = (jiff::Timestamp::now() + jiff::SignedDuration::from_hours(1)).to_string();
    let newer = written_at(&sender.export_meeting_file(LATER, false, None).unwrap(), &later);
    let newer = archive_of(&[("later.steno", &newer)]);
    let kept = recipient.import_archive(&newer, None, &ImportOptions::default()).unwrap();
    assert_eq!(kept.files[0].meeting.as_ref().map(|m| m.status), Some(ImportStatus::Existing));
    let updated = recipient.import_archive(&newer, None, &ImportOptions { update: true, ..Default::default() }).unwrap();
    assert_eq!(
        updated.files[0].meeting.as_ref().map(|m| (m.meeting_id.as_str(), m.status)),
        Some((created.as_str(), ImportStatus::Updated))
    );
}

#[test]
fn projects_of_an_archive_go_to_new_projects_then_to_those_they_made() {
    let sender = core_of("Camille Durand");
    meetings_sample(&sender);
    let nova = sender.create_project("Nova").unwrap().project.id;
    sender.set_meeting_project(ID, Some(nova)).unwrap();
    let orion = sender.create_project("Orion").unwrap().project.id;
    sender.set_meeting_project(LATER, Some(orion)).unwrap();
    let archive = sender.export_selection_archive(&Selection::Projects(vec![nova, orion]), true, None).unwrap();

    let recipient = core_of("Hugo Petit");
    let preview = recipient.inspect_archive(&archive.bytes, None).unwrap();
    let projects: Vec<(&str, bool)> = preview
        .files
        .iter()
        .map(|f| f.preview.as_ref().and_then(|p| p.project.as_ref()).map(|p| (p.name.as_str(), p.existing.is_none())).unwrap())
        .collect();
    assert_eq!(projects, [("Nova", true), ("Orion", true)]);
    // `projectId` is for meeting files: projects go to their own.
    let out = recipient.import_archive(&archive.bytes, None, &ImportOptions { confidential: true, ..Default::default() }).unwrap();
    let made: Vec<(bool, Vec<ImportStatus>)> = out
        .files
        .iter()
        .map(|f| f.project.as_ref().map(|p| (p.project_created, p.meetings.iter().map(|m| m.status).collect())).unwrap())
        .collect();
    assert_eq!(made, [(true, vec![ImportStatus::Created]), (true, vec![ImportStatus::Created])]);
    let first = out.files[0].project.as_ref().unwrap();
    let project = recipient.db().get_project(first.project_id).unwrap().unwrap();
    assert_eq!((project.name.as_str(), project.confidential), ("Nova", true), "confidential when asked");
    assert!(recipient.db().get_meeting(&first.meetings[0].meeting_id).unwrap().unwrap().confidential);

    // Again: into the projects they made, nothing duplicated.
    let again = recipient.import_archive(&archive.bytes, None, &ImportOptions::default()).unwrap();
    let into: Vec<(i64, bool, ImportStatus)> =
        again.files.iter().map(|f| f.project.as_ref().map(|p| (p.project_id, p.project_created, p.meetings[0].status)).unwrap()).collect();
    let made: Vec<i64> = out.files.iter().map(|f| f.project.as_ref().unwrap().project_id).collect();
    assert_eq!(into, [(made[0], false, ImportStatus::Existing), (made[1], false, ImportStatus::Existing)]);
    assert_eq!((count(recipient.db(), "projects"), count(recipient.db(), "meetings")), (2, 2));
}

#[test]
fn hostile_archives_are_refused_or_their_bad_files_listed() {
    let file = small_meeting_file();
    let recipient = core_of("Hugo Petit");
    let inspect = |bytes: &[u8]| recipient.inspect_archive(bytes, None);

    // Too many entries: refused before anything is decompressed.
    let many: Vec<(String, Vec<u8>)> = (0..=MAX_ARCHIVE_ENTRIES).map(|i| (format!("notes/{i}.txt"), vec![])).collect();
    let many = zip_of(&many.iter().map(|(n, d)| (n.as_str(), d.clone())).collect::<Vec<_>>());
    assert_eq!(error(inspect(&many)), format!("archive trop complexe ({} fichiers internes)", MAX_ARCHIVE_ENTRIES + 1));
    // Too many Sténo files, within the entries.
    let files: Vec<(String, Vec<u8>)> = (0..=MAX_ARCHIVE_FILES).map(|i| (format!("{i}.steno"), b"x".to_vec())).collect();
    let files = zip_of(&files.iter().map(|(n, d)| (n.as_str(), d.clone())).collect::<Vec<_>>());
    assert_eq!(error(inspect(&files)), "trop de fichiers Sténo dans l'archive (plus de 500)");
    // An archive inside the archive.
    let nested = zip_of(&[("a.steno", file.clone()), ("dossier/plus.ZIP", zip_of(&[("b.steno", file.clone())]))]);
    assert_eq!(error(inspect(&nested)), "archive dans l'archive : décompressez-la, puis ouvrez ses fichiers Sténo");

    // What is not a Sténo file is ignored: a note, a folder, the copies macOS adds.
    let others = zip_of(&[
        ("lisez-moi.txt", b"Ouvrez les fichiers dans Steno.".to_vec()),
        ("dossier/", vec![]),
        ("__MACOSX/dossier/._a.steno", b"\0\x05\x16\x07".to_vec()),
        ("__MACOSX/c.steno", b"\0\x05\x16\x07".to_vec()),
        ("dossier/._b.steno", b"\0\x05\x16\x07".to_vec()),
        (".steno", b"x".to_vec()),
        ("dossier/a.steno", file.clone()),
    ]);
    let preview = inspect(&others).unwrap();
    let shown: Vec<(&str, bool)> = preview.files.iter().map(|f| (f.name.as_str(), f.preview.is_some())).collect();
    assert_eq!(shown, [("a.steno", true)]);

    // A broken file, one too large once decompressed, a damaged one: each listed with its reason,
    // the good one read.
    let mut damaged = archive_of(&[("damaged.steno", &file)]);
    // A byte of the stored entry's content changed: its checksum no longer matches.
    let at = damaged.windows(file.len()).position(|w| w == file.as_slice()).unwrap() + 20;
    damaged[at] ^= 0xff;
    let damaged = entries_raw(&damaged);
    let bad = zip_of(&[
        ("broken.steno", b"not a Steno file".to_vec()),
        ("big.steno", vec![0; MAX_INPUT_BYTES + 1]),
        ("good.steno", file.clone()),
    ]);
    let preview = inspect(&bad).unwrap();
    let shown: Vec<(&str, Option<&str>, bool)> =
        preview.files.iter().map(|f| (f.name.as_str(), f.error.as_deref(), f.preview.is_some())).collect();
    assert_eq!(
        shown,
        [
            ("broken.steno", Some("ce fichier n'est pas un fichier Sténo"), false),
            ("big.steno", Some("fichier Sténo trop volumineux (plus de 32 Mo)"), false),
            ("good.steno", None, true),
        ]
    );
    assert_eq!(damaged, Some("fichier endommagé dans l'archive".to_string()));
    let out = recipient.import_archive(&bad, None, &ImportOptions::default()).unwrap();
    let done: Vec<(bool, bool)> = out.files.iter().map(|f| (f.meeting.is_some(), f.error.is_some())).collect();
    assert_eq!(done, [(false, true), (false, true), (true, false)]);
    assert_eq!(count(recipient.db(), "meetings"), 1, "only the good file");

    // Not an archive, an empty one, a Sténo file given as an archive, one too large: refused.
    assert_eq!(error(inspect(b"not a zip archive")), "ce fichier n'est pas une archive de fichiers Sténo");
    assert_eq!(error(inspect(&zip_of(&[]))), "aucun fichier Sténo dans cette archive");
    assert_eq!(error(inspect(&file)), "ce fichier est un fichier Sténo, pas une archive : renommez-le en .steno pour l'ouvrir");
    assert_eq!(error(inspect(&vec![0; MAX_ARCHIVE_BYTES + 1])), "archive trop volumineuse (plus de 32 Mo)");
    assert_eq!(error(decode_archive(&"A".repeat(MAX_ARCHIVE_BYTES / 3 * 4 + 100))), "archive trop volumineuse (plus de 32 Mo)");
    assert_eq!(count(recipient.db(), "meetings"), 1);
}

/// The error of the one entry of `archive`, read on its own.
fn entries_raw(archive: &[u8]) -> Option<String> {
    let read = read_within(archive, BOUNDS).unwrap();
    read.into_iter().next().and_then(|e| e.data.err()).map(|e| format!("{e:#}"))
}

/// What the entries of an archive decompress, and what their files' contents decompress, is bounded
/// in all; a file whose reading fails counts too.
#[test]
fn what_the_files_of_an_archive_decompress_is_bounded_in_all() {
    let file = small_meeting_file();
    let archive = zip_of(&[("a.steno", file.clone()), ("b.steno", file.clone()), ("c.steno", file.clone())]);
    let now = jiff::Timestamp::now();
    let unlimited = Bounds { unzipped: u64::MAX, content: u64::MAX };
    let one = file.len() as u64;
    assert_eq!(open_within(&archive, None, now, Bounds { unzipped: 3 * one, ..unlimited }).unwrap().len(), 3, "exactly the bound");
    let e = error(open_within(&archive, None, now, Bounds { unzipped: 3 * one - 1, ..unlimited }));
    assert!(e.starts_with("archive trop volumineuse une fois décompressée"), "{e}");
    // An entry over its own bound (32 MB + 77 bytes) is refused on its own, before anything of it
    // is decompressed: it takes nothing from the total.
    let big = zip_of(&[("big.steno", vec![0; MAX_INPUT_BYTES + 1]), ("a.steno", file.clone())]);
    let read = read_within(&big, Bounds { unzipped: one, ..unlimited }).unwrap();
    assert_eq!((read[0].data.is_err(), read[1].data.as_deref().ok()), (true, Some(file.as_slice())));

    let (read_one, content) = read_counted(&file, now);
    assert!(read_one.is_ok() && content > 0);
    assert_eq!(open_within(&archive, None, now, Bounds { content: 3 * content, ..unlimited }).unwrap().len(), 3);
    let e = error(open_within(&archive, None, now, Bounds { content: 3 * content - 1, ..unlimited }));
    assert!(e.starts_with("fichiers de l'archive trop volumineux une fois décompressés"), "{e}");
    assert_eq!(crate::i18n_messages::localize("en", &e), "files of the archive too large once decompressed (over 0 MB)");

    // A file whose meeting does not read: what was decompressed of it counts all the same.
    let entries = unzip(&file);
    let garbage = "x".repeat(50_000);
    let broken =
        zip_of(&[(entries[0].0.as_str(), entries[0].1.clone().into_bytes()), (entries[1].0.as_str(), garbage.clone().into_bytes())]);
    let (failed, counted) = read_counted(&broken, now);
    assert!(failed.is_err());
    assert!(counted >= garbage.len() as u64, "{counted}");
    let three = zip_of(&[("a.steno", broken.clone()), ("b.steno", broken.clone()), ("c.steno", broken)]);
    let opened = open_within(&three, None, now, Bounds { content: 3 * counted, ..unlimited }).unwrap();
    assert!(opened.iter().all(|e| e.file.is_err()), "listed, each with its reason");
    assert!(open_within(&three, None, now, Bounds { content: 2 * counted, ..unlimited }).is_err());
}

/// Through the API, as the interface calls it: the ids bounded and checked as they are read, the
/// archive in base64, the protected archive's typed error, the messages in the interface's language.
#[tokio::test]
async fn api_shares_a_selection_and_opens_its_archive() {
    use crate::api::{ApiError, dispatch};
    use serde_json::json;
    let sender = core_of("Camille Durand");
    meetings_sample(&sender);
    let too_many: Vec<String> = (0..=MAX_ARCHIVE_FILES).map(|i| format!("m{i}")).collect();
    for args in [
        json!({}),
        json!({ "meetingIds": [ID], "projectIds": [1] }),
        json!({ "meetingIds": [ID, "../x"] }),
        json!({ "meetingIds": too_many }),
        json!({ "meetingIds": ID }),
        json!({ "projectIds": [0] }),
        json!({ "projectIds": ["1"] }),
    ] {
        for cmd in ["preview_share_selection", "export_selection_archive"] {
            let err = dispatch(&sender, cmd, args.clone()).await.unwrap_err();
            assert!(matches!(err, ApiError::InvalidArgument(_)), "{cmd} {args}: {err:?}");
        }
    }
    let err = dispatch(&sender, "export_selection_archive", json!({ "meetingIds": too_many })).await.unwrap_err().to_string();
    assert_eq!(err, "argument « meetingIds » invalide : trop d'éléments dans meetingIds (plus de 500)");
    assert_eq!(count(sender.db(), "meeting_shares"), 0, "nothing exported");

    let asked = json!({ "meetingIds": [ID, SECRET, LATER], "transcript": true });
    let preview = dispatch(&sender, "preview_share_selection", asked.clone()).await.unwrap();
    assert_eq!(
        preview,
        json!({ "files": 2, "left_out": [{ "id": SECRET, "title": "Budget Nova", "reason": "confidential" }], "meetings_left_out": [] })
    );
    let out = dispatch(&sender, "export_selection_archive", asked).await.unwrap();
    assert_eq!((&out["files"], &out["left_out"]), (&preview["files"], &preview["left_out"]));
    assert!(out["name"].as_str().unwrap().starts_with("steno-reunions-"));
    let data = out["data"].as_str().unwrap().to_string();
    assert_eq!(dispatch(&sender, "save_selection_archive", json!({ "meetingIds": [ID] })).await.unwrap(), json!(null), "app only");
    let nova = sender.create_project("Nova").unwrap().project.id;
    let projects = dispatch(&sender, "preview_share_selection", json!({ "projectIds": [nova, 404] })).await.unwrap();
    assert_eq!(projects["left_out"], json!([{ "id": 404, "title": null, "reason": "not_found" }]), "a project's id is a number");

    let recipient = english(core_of("Hugo Petit"));
    let preview = dispatch(&recipient, "inspect_archive", json!({ "data": data })).await.unwrap();
    assert_eq!(preview["files"][0]["name"], format!("{ID}.steno"));
    assert_eq!((preview["files"][1]["preview"]["kind"].as_str(), &preview["files"][1]["error"]), (Some("meeting"), &json!(null)));
    let out = dispatch(&recipient, "import_archive", json!({ "data": data, "confidential": true })).await.unwrap();
    for f in out["files"].as_array().unwrap() {
        assert_eq!(f["meeting"]["status"], "created");
        assert!(recipient.db().get_meeting(f["meeting"]["meeting_id"].as_str().unwrap()).unwrap().unwrap().confidential);
    }

    // Protected: the typed error the interface asks the password for, translated.
    let locked = encode_base64(&archive_of(&[("a.steno", &protected(&small_meeting_file(), PASSWORD))]));
    for cmd in ["inspect_archive", "import_archive"] {
        let err = dispatch(&recipient, cmd, json!({ "data": locked })).await.unwrap_err();
        assert_eq!(err, ApiError::PasswordRequired("this Sténo file is protected by a password".into()), "{cmd}");
        assert_eq!(err.code(), Some("password_required"));
    }
    let err = dispatch(&recipient, "inspect_archive", json!({ "data": locked, "password": "another password" })).await.unwrap_err();
    assert_eq!(err, ApiError::Failed("wrong password or damaged file".into()));
    let preview = dispatch(&recipient, "inspect_archive", json!({ "data": locked, "password": PASSWORD })).await.unwrap();
    assert_eq!(preview["files"][0]["preview"]["meetings"][0]["title"], "Revue Nova");
    // A file that cannot be read is named in the interface's language too.
    let broken = encode_base64(&zip_of(&[("broken.steno", b"nope".to_vec())]));
    let preview = dispatch(&recipient, "inspect_archive", json!({ "data": broken })).await.unwrap();
    assert_eq!(preview["files"][0]["error"], "this file is not a Sténo file");
    let err = dispatch(&recipient, "inspect_archive", json!({ "data": encode_base64(&zip_of(&[])) })).await.unwrap_err();
    assert_eq!(err, ApiError::Failed("no Sténo file in this archive".into()));
    let err = dispatch(&recipient, "import_archive", json!({ "data": data, "projectId": 4242 })).await.unwrap_err();
    assert_eq!(err, ApiError::Failed("project not found".into()));
}
