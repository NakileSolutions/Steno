#![cfg(test)]
//! `.steno` project files: round trips between two installs, the template's narrowing, the target
//! project, meetings already there, newer exports, passwords, and files that must be refused.

use super::tests::{ID, PASSWORD, core, core_of, count, edited, english, error, meeting, protected, sample, unzip, written_at, zip_of};
use super::*;
use crate::core::Core;
use crate::model::{CorrelationMode, ProjectSettings};
use crate::settings::{TierChoice, TierChoices};

/// A second finished meeting of the project: a summary, no transcript.
const SECOND: &str = "2026-11-26-1400-atelier-nova";
/// A confidential meeting of the project: never in its file.
const SECRET: &str = "2026-11-27-0900-budget-nova";
/// A planned meeting of the project: not taken place, neither in the file nor listed.
const PLANNED: &str = "2026-12-10-1000-revue-nova";

/// The project « Nova » (base context, client format, English, automatic correlation) holding the
/// sample meeting (transcript with an aside and an echo, summary, decisions, actions), a second
/// finished meeting, a confidential one and a planned one.
fn project_sample(core: &Core) -> i64 {
    sample(core);
    let p = core.create_project("Nova").unwrap().project.id;
    core.update_project(p, "Nova", "Refonte du catalogue Nova : sortie le 15 décembre.", Some("client"), Some("en")).unwrap();
    core.set_project_settings(p, &ProjectSettings { correlation: Some(CorrelationMode::Auto), ..Default::default() }).unwrap();
    core.set_meeting_project(ID, Some(p)).unwrap();
    let db = core.db();
    let mut second = meeting(SECOND, "Atelier Nova", "done");
    second.started_at = "2026-11-26T14:00:00+01:00".into();
    second.ended_at = Some("2026-11-26T15:00:00+01:00".into());
    second.project_id = Some(p);
    db.insert_meeting(&second).unwrap();
    db.save_report(SECOND, "# Atelier Nova\n\nMaquettes du catalogue validées.", Some("fake"), None, false).unwrap();
    let mut secret = meeting(SECRET, "Budget Nova", "done");
    secret.started_at = "2026-11-27T09:00:00+01:00".into();
    secret.ended_at = Some("2026-11-27T09:30:00+01:00".into());
    secret.confidential = true;
    secret.project_id = Some(p);
    db.insert_meeting(&secret).unwrap();
    db.save_report(SECRET, "# Budget Nova\n\nEnveloppe de 40 000 euros.", Some("local"), None, false).unwrap();
    let mut planned = meeting(PLANNED, "Revue Nova de décembre", "planned");
    planned.started_at = "2026-12-10T10:00:00+01:00".into();
    planned.ended_at = None;
    planned.project_id = Some(p);
    db.insert_meeting(&planned).unwrap();
    p
}

fn project_file(core: &Core, id: i64, transcript: bool) -> Vec<u8> {
    core.export_project_file(id, transcript, None).unwrap().bytes
}

/// Imports into a new project.
fn import_new(core: &Core, bytes: &[u8]) -> ProjectImportOutcome {
    core.import_project_file(bytes, None, &ProjectImportOptions::default()).unwrap()
}

fn statuses(out: &ProjectImportOutcome) -> Vec<ImportStatus> {
    out.meetings.iter().map(|m| m.status).collect()
}

/// The file with `project.json` changed by `edit`.
fn with_project(bytes: &[u8], edit: impl Fn(&mut serde_json::Value)) -> Vec<u8> {
    edited(bytes, |name, json| {
        if name == "project.json" {
            edit(json);
        }
    })
}

/// The file with `manifest.json` changed by `edit`.
fn with_manifest(bytes: &[u8], edit: impl Fn(&mut serde_json::Value)) -> Vec<u8> {
    edited(bytes, |name, json| {
        if name == "manifest.json" {
            edit(json);
        }
    })
}

/// A small valid project file: the project « Nova » with one meeting.
fn small_project_file() -> Vec<u8> {
    let core = core_of("Camille Durand");
    core.db().insert_meeting(&meeting(ID, "Revue Nova", "done")).unwrap();
    let p = core.create_project("Nova").unwrap().project.id;
    core.set_meeting_project(ID, Some(p)).unwrap();
    project_file(&core, p, false)
}

#[test]
fn project_round_trip_between_two_installs() {
    let sender = core_of("Camille Durand");
    let p = project_sample(&sender);
    let secret = LeftOutMeeting {
        meeting_id: SECRET.into(),
        title: Some("Budget Nova".into()),
        started_at: "2026-11-27T09:00:00+01:00".into(),
        reason: LeftOutReason::Confidential,
    };
    // Named before anything is written: the confidential meeting, never the planned one.
    assert_eq!(sender.preview_project_file(p).unwrap(), ProjectFilePreview { meetings: 2, left_out: vec![secret.clone()] });
    assert_eq!(count(sender.db(), "project_shares"), 0, "the preview writes nothing");
    let file = sender.export_project_file(p, true, None).unwrap();
    assert_eq!(file.left_out, [secret]);
    let entries = unzip(&file.bytes);
    let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
    let manifest: Manifest = serde_json::from_str(&entries[0].1).unwrap();
    assert_eq!((manifest.kind.as_str(), manifest.version, manifest.transcript), ("project", 1, true));
    assert_eq!(manifest.sender.as_deref(), Some("Camille Durand"));
    assert_eq!(names[..2], ["manifest.json", "project.json"]);
    let own_ids: Vec<String> = [ID, SECOND].iter().map(|m| sender.db().meeting_share_id(m).unwrap()).collect();
    assert_eq!(manifest.meetings, own_ids, "the meetings that took place, oldest first");
    assert_eq!(names[2..], [format!("meetings/{}.json", own_ids[0]), format!("meetings/{}.json", own_ids[1])]);
    let project: SharedProject = serde_json::from_str(&entries[1].1).unwrap();
    assert!(uuid::Uuid::parse_str(&project.share_id).is_ok());
    assert_eq!(sender.db().project_share_id(p).unwrap(), project.share_id, "kept from one export to the next");
    let t = &project.template;
    assert_eq!((t.name.as_str(), t.template.as_deref(), t.language.as_deref()), ("Nova", Some("client"), Some("en")));
    assert_eq!(
        (t.context.as_str(), t.correlation.as_deref(), t.confidential),
        ("Refonte du catalogue Nova : sortie le 15 décembre.", Some("auto"), false)
    );
    // Nothing of the confidential meeting, nor of the aside, the echo, an email or what stays on
    // this computer.
    let all: String = entries.iter().map(|(_, text)| text.as_str()).collect();
    for private in
        ["Budget Nova", "40 000", SECRET, "budget confidentiel", "salle voisine", "@example.test", "repo_ids", "connectors", PLANNED]
    {
        assert!(!all.contains(private), "{private}");
    }

    let recipient = core_of("Hugo Petit");
    let preview = recipient.inspect_meeting_file(&file.bytes, None).unwrap();
    assert_eq!((preview.kind.as_str(), preview.sender.as_deref(), preview.transcript), ("project", Some("Camille Durand"), true));
    assert_eq!(preview.project, Some(SharedProjectPreview { share_id: project.share_id.clone(), name: "Nova".into(), existing: None }));
    assert_eq!(preview.existing, None, "a project file says it per meeting");
    let shown: Vec<(&str, usize, Option<&ExistingMeeting>)> =
        preview.meetings.iter().map(|m| (m.title.as_str(), m.segments, m.existing.as_ref())).collect();
    assert_eq!(shown, [("Revue Nova", 4, None), ("Atelier Nova", 0, None)]);
    assert_eq!(count(recipient.db(), "projects"), 0, "the preview writes nothing");

    let out = import_new(&recipient, &file.bytes);
    assert!(out.project_created);
    assert_eq!(statuses(&out), [ImportStatus::Created, ImportStatus::Created]);
    let got = recipient.db().get_project(out.project_id).unwrap().unwrap();
    assert_eq!((got.name.as_str(), got.context.as_str()), ("Nova", "Refonte du catalogue Nova : sortie le 15 décembre."));
    assert_eq!((got.template.as_deref(), got.language.as_deref(), got.confidential), (Some("client"), Some("en"), false));
    assert_eq!(got.correlation, Some(CorrelationMode::OnDemand), "automatic correlation is never turned on by an import");
    for m in &out.meetings {
        let local = recipient.db().get_meeting(&m.meeting_id).unwrap().unwrap();
        assert_eq!((local.project_id, local.confidential, local.status.as_str()), (Some(out.project_id), false, "done"));
        assert_eq!(recipient.db().meeting_import(&m.meeting_id).unwrap().unwrap().from.as_deref(), Some("Camille Durand"));
    }
    let first = &out.meetings[0].meeting_id;
    let texts: Vec<String> = recipient.db().segments(first, true, true).unwrap().into_iter().map(|s| s.text).collect();
    assert_eq!(texts.len(), 4, "the transcript, without the aside and the echo: {texts:?}");
    assert!(recipient.export_meeting_as(&out.meetings[1].meeting_id, "markdown").unwrap().contains("Maquettes du catalogue validées."));
    assert_eq!(count(recipient.db(), "meetings"), 2);
}

/// Exported without the transcripts: the summaries, decisions and actions still go.
#[test]
fn transcripts_go_only_when_asked() {
    let sender = core_of("Camille Durand");
    let p = project_sample(&sender);
    let file = read(&project_file(&sender, p, false)).unwrap();
    assert!(!file.manifest.transcript);
    assert!(file.meetings.iter().all(|m| m.segments.is_empty()));
    assert_eq!(file.meetings[0].decisions.len(), 1, "the decision that stands");
    assert_eq!(file.meetings[0].actions.len(), 2);
}

/// What the template says is narrowed as `import_project` narrows it: automatic correlation becomes
/// on demand, the agent of a use is never imported (nor a model chosen for another agent), unknown
/// formats and languages are dropped, a retention only applies within the settings' own.
#[test]
fn the_template_never_widens_the_recipient_s_choices() {
    let hostile = with_project(&small_project_file(), |p| {
        p["template"] = serde_json::json!({
            "name": " Nova\n\tQ4 ",
            "context": "Contexte\r\nsur deux lignes\u{1b}[2J",
            "template": "format-inconnu",
            "language": "xx",
            "correlation": "auto",
            "confidential": false,
            "retention_days": 9999,
            "agent": { "search": { "agent": "codex", "model": "gpt-x", "effort": "high" },
                       "summary": { "agent": "claude-code", "model": "--yolo", "effort": "max" } },
            "repo_ids": [1, 2],
            "connectors": ["slack"],
        });
    });
    let keeps_all = core();
    let out = import_new(&keeps_all, &hostile);
    let got = keeps_all.db().get_project(out.project_id).unwrap().unwrap();
    assert_eq!((got.name.as_str(), got.context.as_str()), ("Nova Q4", "Contexte\nsur deux lignes[2J"));
    assert_eq!((got.template, got.language), (None, None), "unknown format and language dropped");
    assert_eq!(got.correlation, Some(CorrelationMode::OnDemand));
    assert_eq!(got.retention_days, None, "the settings keep everything: nothing deleted");
    assert_eq!((got.repo_ids, got.connectors), (None, None));
    // The agents stay the user's (Claude Code here): nothing chosen for Codex is kept; for the
    // summary, chosen for the user's own agent, an invalid model is dropped and the effort kept.
    let summary_only =
        TierChoices { summary: TierChoice { agent: String::new(), model: String::new(), effort: "max".into() }, ..Default::default() };
    assert_eq!(got.agent, Some(summary_only));

    let short = core();
    let mut s = short.settings();
    s.privacy.transcript_retention_days = Some(30);
    s.agent.provider = "codex".into();
    short.save_settings(s).unwrap();
    let out = import_new(&short, &hostile);
    let got = short.db().get_project(out.project_id).unwrap().unwrap();
    assert_eq!(got.retention_days, Some(30), "capped to the settings' own");
    let search_only =
        TierChoices { search: TierChoice { agent: String::new(), model: "gpt-x".into(), effort: "high".into() }, ..Default::default() };
    assert_eq!(got.agent, Some(search_only), "only what was chosen for the user's own agent");
}

/// The meetings go into a new project (the default) or an existing one, whose settings stay as
/// they are; an unknown or archived project is refused and nothing is written.
#[test]
fn new_or_existing_project() {
    let sender = core_of("Camille Durand");
    let bytes = project_file(&sender, project_sample(&sender), false);

    let recipient = core_of("Hugo Petit");
    let mine = recipient.create_project("Catalogue").unwrap().project.id;
    recipient.update_project(mine, "Catalogue", "Mon contexte.", None, None).unwrap();
    let into = |target: ProjectTarget| ProjectImportOptions { target, ..Default::default() };
    assert_eq!(error(recipient.import_project_file(&bytes, None, &into(ProjectTarget::Existing(4242)))), "projet introuvable");
    let old = recipient.create_project("Ancien").unwrap().project.id;
    recipient.set_project_archived(old, true).unwrap();
    assert_eq!(error(recipient.import_project_file(&bytes, None, &into(ProjectTarget::Existing(old)))), "ce projet est archivé");
    for table in ["meetings", "meeting_shares", "project_shares"] {
        assert_eq!(count(recipient.db(), table), 0, "{table}: nothing written");
    }
    assert_eq!(count(recipient.db(), "projects"), 2);

    let out = recipient.import_project_file(&bytes, None, &into(ProjectTarget::Existing(mine))).unwrap();
    assert_eq!((out.project_id, out.project_created), (mine, false));
    assert_eq!(statuses(&out), [ImportStatus::Created, ImportStatus::Created]);
    let got = recipient.db().get_project(mine).unwrap().unwrap();
    assert_eq!((got.name.as_str(), got.context.as_str(), got.template), ("Catalogue", "Mon contexte.", None), "its settings stay");
    assert_eq!(recipient.db().project_meeting_ids(mine).unwrap().len(), 2);
    assert_eq!(count(recipient.db(), "projects"), 2, "no project created");
    // Taken in first by this project: a later file of the same project goes to it by default.
    let preview = recipient.inspect_meeting_file(&bytes, None).unwrap();
    assert_eq!(
        preview.project.and_then(|p| p.existing),
        Some(ExistingProject { project_id: mine, name: "Catalogue".into(), archived: false })
    );

    // Confidential when asked: the new project and its meetings.
    let careful = core();
    let out = careful.import_project_file(&bytes, None, &ProjectImportOptions { confidential: true, ..Default::default() }).unwrap();
    assert!(careful.db().get_project(out.project_id).unwrap().unwrap().confidential);
    assert!(out.meetings.iter().all(|m| careful.db().get_meeting(&m.meeting_id).unwrap().unwrap().confidential));
    // A title with an excluded word (Settings → Privacy): that meeting only.
    let strict = core();
    let mut s = strict.settings();
    s.privacy.excluded_titles = vec!["atelier".into()];
    strict.save_settings(s).unwrap();
    let out = import_new(&strict, &bytes);
    let confidential: Vec<bool> =
        out.meetings.iter().map(|m| strict.db().get_meeting(&m.meeting_id).unwrap().unwrap().confidential).collect();
    assert_eq!(confidential, [false, true]);
}

/// A meeting already there (imported before from a meeting file, or the user's own) is neither
/// duplicated nor moved; the same file twice changes nothing, and is recognised by its share id.
#[test]
fn meetings_already_there_are_not_duplicated() {
    let sender = core_of("Camille Durand");
    let p = project_sample(&sender);
    let bytes = project_file(&sender, p, false);
    // Written after the project file: the project file is not a newer export of it.
    let meeting_file = sender.export_meeting_file(ID, false, None).unwrap();

    let recipient = core_of("Hugo Petit");
    let alone = recipient.import_meeting_file(&meeting_file, None, &ImportOptions::default()).unwrap().meeting_id;
    let preview = recipient.inspect_meeting_file(&bytes, None).unwrap();
    assert_eq!(
        preview.meetings[0].existing,
        Some(ExistingMeeting { meeting_id: alone.clone(), newer: false, from: Some("Camille Durand".into()), merged: false })
    );
    assert_eq!(preview.meetings[1].existing, None);
    let out = import_new(&recipient, &bytes);
    assert_eq!(statuses(&out), [ImportStatus::Existing, ImportStatus::Created]);
    assert_eq!(out.meetings[0].meeting_id, alone);
    assert_eq!(recipient.db().get_meeting(&alone).unwrap().unwrap().project_id, None, "its project stays the recipient's");
    assert_eq!(count(recipient.db(), "meetings"), 2);

    // The same file again: recognised, into the project it made; nothing written.
    let preview = recipient.inspect_meeting_file(&bytes, None).unwrap();
    let existing = preview.project.and_then(|p| p.existing).unwrap();
    assert_eq!((existing.project_id, existing.name.as_str()), (out.project_id, "Nova"));
    assert!(preview.meetings.iter().all(|m| m.existing.as_ref().is_some_and(|e| !e.newer)));
    let again = recipient
        .import_project_file(&bytes, None, &ProjectImportOptions { target: ProjectTarget::Existing(out.project_id), ..Default::default() })
        .unwrap();
    assert_eq!((again.project_id, again.project_created), (out.project_id, false));
    assert_eq!(statuses(&again), [ImportStatus::Existing, ImportStatus::Existing]);
    assert_eq!((count(recipient.db(), "meetings"), count(recipient.db(), "projects")), (2, 1));
    // A new project asked anyway: its meetings are not duplicated, the share id stays with the
    // project it first made.
    let other = import_new(&recipient, &bytes);
    assert!(other.project_created && other.project_id != out.project_id);
    assert_eq!(statuses(&other), [ImportStatus::Existing, ImportStatus::Existing]);
    assert_eq!(recipient.db().project_by_share_id(&preview_share_id(&bytes)).unwrap(), Some(out.project_id));

    // The sender's own project and meetings.
    let own = sender.inspect_meeting_file(&bytes, None).unwrap();
    assert_eq!(own.project.and_then(|p| p.existing).map(|e| e.project_id), Some(p));
    assert!(own.meetings.iter().all(|m| m.existing.as_ref().is_some_and(|e| e.from.is_none() && !e.newer)));
    let back = sender
        .import_project_file(&bytes, None, &ProjectImportOptions { target: ProjectTarget::Existing(p), update: true, ..Default::default() })
        .unwrap();
    assert_eq!(statuses(&back), [ImportStatus::Existing, ImportStatus::Existing], "never an update of the user's own meetings");
}

fn preview_share_id(bytes: &[u8]) -> String {
    read(bytes).unwrap().project.unwrap().share_id
}

/// A newer export of a meeting imported before is offered as an update: imported without
/// `update`, nothing changes; with it, its content is replaced and it stays where it is.
#[test]
fn a_newer_export_updates_imported_meetings_when_asked() {
    let sender = core_of("Camille Durand");
    let p = project_sample(&sender);
    let first = written_at(&project_file(&sender, p, false), "2020-01-01T12:00:00Z");
    let recipient = core_of("Hugo Petit");
    let out = import_new(&recipient, &first);
    let atelier = out.meetings[1].meeting_id.clone();

    sender.db().save_report(SECOND, "# Atelier Nova\n\nMaquettes validées, couleurs à revoir.", Some("fake"), None, false).unwrap();
    let newer = written_at(&project_file(&sender, p, false), "2020-01-02T12:00:00Z");
    let preview = recipient.inspect_meeting_file(&newer, None).unwrap();
    assert!(preview.meetings.iter().all(|m| m.existing.as_ref().is_some_and(|e| e.newer && e.from.as_deref() == Some("Camille Durand"))));
    let summary = |core: &Core| core.export_meeting_as(&atelier, "markdown").unwrap();
    let target = ProjectTarget::Existing(out.project_id);
    let kept = recipient.import_project_file(&newer, None, &ProjectImportOptions { target, ..Default::default() }).unwrap();
    assert_eq!(statuses(&kept), [ImportStatus::Existing, ImportStatus::Existing]);
    assert!(!summary(&recipient).contains("couleurs à revoir"), "not without `update`");
    let updated =
        recipient.import_project_file(&newer, None, &ProjectImportOptions { target, update: true, ..Default::default() }).unwrap();
    assert_eq!(statuses(&updated), [ImportStatus::Updated, ImportStatus::Updated]);
    assert!(summary(&recipient).contains("couleurs à revoir"));
    assert_eq!(recipient.db().get_meeting(&atelier).unwrap().unwrap().project_id, Some(out.project_id));
    // The older file again: never newer.
    let older = recipient.import_project_file(&first, None, &ProjectImportOptions { target, update: true, ..Default::default() }).unwrap();
    assert_eq!(statuses(&older), [ImportStatus::Existing, ImportStatus::Existing]);
    assert_eq!(count(recipient.db(), "meetings"), 2);
}

/// A protected project file opens only with its password; a password the export refuses is refused
/// first, and nothing gets a share id.
#[test]
fn a_protected_project_file() {
    let sender = core_of("Camille Durand");
    let p = project_sample(&sender);
    assert_eq!(error(sender.export_project_file(p, true, Some("court"))), "mot de passe trop court (au moins 8 caractères)");
    assert_eq!(count(sender.db(), "project_shares"), 0, "no share id given");
    let plain = project_file(&sender, p, true);
    let locked = protected(&plain, PASSWORD);
    let recipient = core_of("Hugo Petit");
    assert!(PasswordRequired::find(&recipient.inspect_meeting_file(&locked, None).unwrap_err()));
    assert!(PasswordRequired::find(&recipient.import_project_file(&locked, None, &ProjectImportOptions::default()).unwrap_err()));
    assert_eq!(
        error(recipient.import_project_file(&locked, Some("pas le bon mot"), &ProjectImportOptions::default())),
        "mot de passe incorrect ou fichier endommagé"
    );
    assert_eq!((count(recipient.db(), "projects"), count(recipient.db(), "meetings")), (0, 0), "nothing written");
    assert_eq!(recipient.inspect_meeting_file(&locked, Some(PASSWORD)).unwrap(), recipient.inspect_meeting_file(&plain, None).unwrap());
    let out = recipient.import_project_file(&locked, Some(PASSWORD), &ProjectImportOptions::default()).unwrap();
    assert_eq!(statuses(&out), [ImportStatus::Created, ImportStatus::Created]);
}

/// A confidential project is never shared; a project whose meetings are all left out is shared
/// with its template only; a meeting being listened to is left out and named.
#[test]
fn what_a_project_file_leaves_out() {
    let core = core_of("Camille Durand");
    let p = project_sample(&core);
    core.set_project_settings(p, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    for refused in [error(core.export_project_file(p, false, None)), error(core.preview_project_file(p))] {
        assert_eq!(refused, "projet confidentiel : partage impossible");
    }
    assert_eq!(
        crate::i18n_messages::localize("en", "projet confidentiel : partage impossible"),
        "confidential project: it cannot be shared"
    );
    assert_eq!(count(core.db(), "project_shares"), 0);
    assert_eq!(error(core.export_project_file(4242, false, None)), "projet introuvable");

    let empty = core.create_project("Vide").unwrap().project.id;
    let mut live = meeting("2026-11-28-1000-live", "Point en cours", "live");
    live.project_id = Some(empty);
    core.db().insert_meeting(&live).unwrap();
    let file = core.export_project_file(empty, true, None).unwrap();
    assert_eq!(
        file.left_out.iter().map(|m| (m.meeting_id.as_str(), m.reason)).collect::<Vec<_>>(),
        [(live.id.as_str(), LeftOutReason::Live)]
    );
    let shared = read(&file.bytes).unwrap();
    assert!(shared.manifest.meetings.is_empty() && shared.meetings.is_empty());
    let recipient = core_of("Hugo Petit");
    let out = import_new(&recipient, &file.bytes);
    assert!(out.project_created && out.meetings.is_empty());
    assert_eq!(recipient.db().get_project(out.project_id).unwrap().unwrap().name, "Vide");
    assert_eq!(core.project_file_name(empty).unwrap(), "vide.steno");
    assert_eq!(
        project_file_name(&Project { name: "« »".into(), ..recipient.db().get_project(out.project_id).unwrap().unwrap() }),
        format!("projet-{}.steno", out.project_id)
    );
}

/// Each kind is imported by its own command: a project file is not a meeting, nor the reverse.
#[test]
fn each_kind_by_its_own_import() {
    let sender = core_of("Camille Durand");
    let p = project_sample(&sender);
    let project = project_file(&sender, p, false);
    let meeting = sender.export_meeting_file(ID, false, None).unwrap();
    let recipient = core();
    assert_eq!(
        error(recipient.import_meeting_file(&project, None, &ImportOptions::default())),
        "ce fichier Sténo contient un projet, pas une réunion"
    );
    assert_eq!(
        error(recipient.import_project_file(&meeting, None, &ProjectImportOptions::default())),
        "ce fichier Sténo contient une réunion, pas un projet"
    );
    assert_eq!(count(recipient.db(), "meetings"), 0);
    let preview = recipient.inspect_meeting_file(&meeting, None).unwrap();
    assert_eq!((preview.kind.as_str(), preview.project), ("meeting", None));
    // A meeting file that also holds a `project.json`: still a meeting file.
    let mut entries: Vec<(String, Vec<u8>)> = unzip(&meeting).into_iter().map(|(n, t)| (n, t.into_bytes())).collect();
    entries.push(("project.json".into(), unzip(&project)[1].1.clone().into_bytes()));
    let both = zip_of(&entries.iter().map(|(n, d)| (n.as_str(), d.clone())).collect::<Vec<_>>());
    assert_eq!(read(&both).unwrap().project, None);
    let localize = |fr: &str| crate::i18n_messages::localize("en", fr);
    assert_eq!(localize("ce fichier Sténo contient un projet, pas une réunion"), "this Sténo file holds a project, not a meeting");
}

#[test]
fn hostile_project_files_are_refused() {
    let valid = small_project_file();
    assert!(read(&valid).is_ok());
    let id = read(&valid).unwrap().manifest.meetings[0].clone();
    let invalid = |bytes: &[u8]| error(read(bytes));
    // `project.json` missing, or not what it should be.
    let without: Vec<(String, Vec<u8>)> =
        unzip(&valid).into_iter().filter(|(n, _)| n != "project.json").map(|(n, t)| (n, t.into_bytes())).collect();
    let without = zip_of(&without.iter().map(|(n, d)| (n.as_str(), d.clone())).collect::<Vec<_>>());
    assert_eq!(invalid(&without), "fichier Sténo invalide : project.json absent");
    assert_eq!(crate::i18n_messages::localize("en", &invalid(&without)), "invalid Sténo file: project.json missing");
    assert_eq!(
        invalid(&with_project(&valid, |p| p["share_id"] = "../projet".into())),
        "fichier Sténo invalide : identifiant de partage invalide"
    );
    assert_eq!(invalid(&with_project(&valid, |p| p["template"]["name"] = " \n\t ".into())), "fichier Sténo invalide : nom du projet vide");
    assert_eq!(
        invalid(&with_project(&valid, |p| p["template"]["name"] = "x".repeat(121).into())),
        "fichier Sténo invalide : name trop long (plus de 120 caractères)"
    );
    assert_eq!(
        invalid(&with_project(&valid, |p| p["template"]["context"] = "x".repeat(60_001).into())),
        "fichier Sténo invalide : context trop long (plus de 60000 caractères)"
    );
    assert_eq!(
        invalid(&with_project(&valid, |p| p["template"]["agent"] = serde_json::json!({ "search": { "model": "m".repeat(201) } }))),
        "fichier Sténo invalide : model trop long (plus de 200 caractères)"
    );
    assert!(
        invalid(&with_project(&valid, |p| p["template"] = serde_json::json!("Nova")))
            .starts_with("fichier Sténo invalide : contenu de project.json illisible")
    );
    assert!(
        invalid(&with_project(&valid, |p| *p = serde_json::json!({ "share_id": uuid::Uuid::new_v4().to_string() })))
            .contains("project.json")
    );
    // A template of an unknown version-1 writer: unknown fields ignored.
    let later = with_project(&valid, |p| p["template"]["future_field"] = serde_json::json!([1, 2]));
    assert_eq!(read(&later).unwrap().project, read(&valid).unwrap().project);

    // The meeting list: too many meetings, one listed twice, one missing, one that is another.
    let too_many: Vec<String> = (0..=MAX_PROJECT_MEETINGS).map(|_| uuid::Uuid::new_v4().to_string()).collect();
    assert_eq!(
        invalid(&with_manifest(&valid, |m| m["meetings"] = serde_json::json!(too_many))),
        "fichier Sténo invalide : trop d'éléments dans meetings (plus de 2000)"
    );
    assert_eq!(
        invalid(&with_manifest(&valid, |m| m["meetings"] = serde_json::json!([id, id]))),
        format!("fichier Sténo invalide : réunion {id} listée deux fois")
    );
    assert_eq!(crate::i18n_messages::localize("en", "réunion x listée deux fois"), "meeting x listed twice");
    let missing = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        invalid(&with_manifest(&valid, |m| m["meetings"] = serde_json::json!([id, missing]))),
        format!("fichier Sténo invalide : réunion {missing} absente")
    );
    let renamed = edited(&valid, |name, json| {
        if name.starts_with("meetings/") {
            json["share_id"] = uuid::Uuid::new_v4().to_string().into();
        }
    });
    assert_eq!(invalid(&renamed), "fichier Sténo invalide : identifiant de partage invalide");
    assert_eq!(
        invalid(&with_manifest(&valid, |m| m["meetings"] = serde_json::json!(["x"]))),
        "fichier Sténo invalide : identifiant de partage invalide"
    );
    // Entries the manifest does not list are never read.
    let mut extra: Vec<(String, Vec<u8>)> = unzip(&valid).into_iter().map(|(n, t)| (n, t.into_bytes())).collect();
    extra.push((format!("meetings/{}.json", uuid::Uuid::new_v4()), b"not json".to_vec()));
    let extra = zip_of(&extra.iter().map(|(n, d)| (n.as_str(), d.clone())).collect::<Vec<_>>());
    assert_eq!(read(&extra).unwrap(), read(&valid).unwrap());
    // Refused files write nothing.
    let recipient = core();
    assert!(recipient.import_project_file(&renamed, None, &ProjectImportOptions::default()).is_err());
    assert_eq!((count(recipient.db(), "projects"), count(recipient.db(), "meetings")), (0, 0));
}

/// The largest project file (the manifest, `project.json` and 2,000 meetings: 2,002 entries) is
/// read; the entry limit, raised for it, still refuses an archive with more entries than that.
#[test]
fn the_entry_limit_holds_the_largest_project_file() {
    let valid = small_project_file();
    let entries = unzip(&valid);
    let meeting: serde_json::Value = serde_json::from_str(&entries[2].1).unwrap();
    let ids: Vec<String> = (0..MAX_PROJECT_MEETINGS).map(|_| uuid::Uuid::new_v4().to_string()).collect();
    let mut manifest: serde_json::Value = serde_json::from_str(&entries[0].1).unwrap();
    manifest["meetings"] = serde_json::json!(ids);
    let mut files = vec![
        ("manifest.json".to_string(), serde_json::to_vec(&manifest).unwrap()),
        ("project.json".into(), entries[1].1.clone().into_bytes()),
    ];
    for id in &ids {
        let mut m = meeting.clone();
        m["share_id"] = id.as_str().into();
        files.push((format!("meetings/{id}.json"), serde_json::to_vec(&m).unwrap()));
    }
    let largest = zip_of(&files.iter().map(|(n, d)| (n.as_str(), d.clone())).collect::<Vec<_>>());
    assert_eq!(read(&largest).unwrap().meetings.len(), MAX_PROJECT_MEETINGS);
    let preview = core().inspect_meeting_file(&largest, None).unwrap();
    assert_eq!(preview.meetings.len(), MAX_PROJECT_MEETINGS);
    files.extend((files.len()..=MAX_ENTRIES).map(|i| (format!("x/{i}"), vec![])));
    let crowded = zip_of(&files.iter().map(|(n, d)| (n.as_str(), d.clone())).collect::<Vec<_>>());
    assert_eq!(error(read(&crowded)), format!("fichier Sténo trop complexe ({} fichiers internes)", MAX_ENTRIES + 1));
}

/// Through the API, as the interface and `steno serve` call it: the preview, the export (base64 and
/// the meetings left out), the inspection and the import with camelCase options.
#[tokio::test]
async fn api_project_round_trip() {
    use crate::api::{ApiError, dispatch};
    use serde_json::json;
    let sender = core_of("Camille Durand");
    let p = project_sample(&sender);
    let plan = dispatch(&sender, "preview_project_file", json!({ "id": p })).await.unwrap();
    assert_eq!(plan["meetings"], 2);
    assert_eq!(
        plan["left_out"],
        json!([{ "meeting_id": SECRET, "title": "Budget Nova", "started_at": "2026-11-27T09:00:00+01:00", "reason": "confidential" }])
    );
    let exported = dispatch(&sender, "export_project_file", json!({ "id": p, "transcript": true })).await.unwrap();
    assert_eq!(exported["left_out"], plan["left_out"]);
    let data = exported["data"].as_str().unwrap().to_string();
    assert!(decode_base64(&data).unwrap().starts_with(b"PK"));
    assert_eq!(dispatch(&sender, "save_project_file", json!({ "id": p })).await.unwrap(), json!(null));

    let recipient = english(core_of("Hugo Petit"));
    let preview = dispatch(&recipient, "inspect_meeting_file", json!({ "data": data })).await.unwrap();
    assert_eq!((preview["kind"].as_str(), preview["project"]["name"].as_str()), (Some("project"), Some("Nova")));
    assert_eq!((&preview["project"]["existing"], &preview["existing"]), (&json!(null), &json!(null)));
    assert_eq!(preview["meetings"][0]["existing"], json!(null));
    let mine = recipient.create_project("Catalogue").unwrap().project.id;
    let out = dispatch(&recipient, "import_project_file", json!({ "data": data, "projectId": mine, "confidential": true })).await.unwrap();
    assert_eq!((out["project_id"].as_i64(), out["project_created"].as_bool()), (Some(mine), Some(false)));
    assert_eq!(
        out["meetings"].as_array().map(|m| m.iter().map(|x| x["status"].clone()).collect::<Vec<_>>()),
        Some(vec![json!("created"); 2])
    );
    let first = out["meetings"][0]["meeting_id"].as_str().unwrap();
    assert!(recipient.db().get_meeting(first).unwrap().unwrap().confidential);
    let again = dispatch(&recipient, "import_project_file", json!({ "data": data })).await.unwrap();
    assert_eq!(again["project_created"], true, "without `projectId`: a new project");
    // Each kind by its own import, refused in the interface language; a protected file is typed.
    let err = dispatch(&recipient, "import_meeting_file", json!({ "data": data })).await.unwrap_err();
    assert_eq!(err, ApiError::Failed("this Sténo file holds a project, not a meeting".into()));
    let locked = encode_base64(&protected(&decode_base64(&data).unwrap(), PASSWORD));
    let err = dispatch(&recipient, "import_project_file", json!({ "data": locked })).await.unwrap_err();
    assert_eq!(err.code(), Some("password_required"));
    let out = dispatch(&recipient, "import_project_file", json!({ "data": locked, "password": PASSWORD, "update": true })).await.unwrap();
    assert_eq!(out["project_created"], true);
    let err = dispatch(&sender, "export_project_file", json!({ "id": p, "password": "court" })).await.unwrap_err();
    assert_eq!(err, ApiError::Failed("mot de passe trop court (au moins 8 caractères)".into()));
    assert!(matches!(dispatch(&sender, "import_project_file", json!({})).await, Err(ApiError::InvalidArgument(_))));
}

/// A project file saved by the sender (the app's save window) and opened by the recipient from its
/// path (a double-click): the same flow as a meeting file, `open_meeting_file` whatever the kind.
#[test]
fn a_saved_project_file_is_opened_from_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let sender = core_of("Camille Durand");
    let p = project_sample(&sender);
    let path = dir.path().join(sender.project_file_name(p).unwrap());
    assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("nova.steno"));
    let left_out = sender.write_project_file(p, false, None, &path).unwrap();
    assert_eq!(left_out.len(), 1);
    let recipient = core_of("Hugo Petit");
    let opened = recipient.open_meeting_file(&path, None).unwrap();
    assert_eq!(opened.preview.project.as_ref().map(|p| p.name.as_str()), Some("Nova"));
    let out = recipient.import_project_file(&decode_base64(&opened.data).unwrap(), None, &ProjectImportOptions::default()).unwrap();
    assert_eq!(out.meetings.len(), 2);
    // A confidential project: nothing written.
    sender.set_project_settings(p, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    let refused = dir.path().join("refused.steno");
    assert!(sender.write_project_file(p, false, None, &refused).is_err());
    assert!(!refused.exists());
}

/// The agent choices of a template travel as `export_project` writes them: a model or an effort
/// comes with the agent it was chosen for.
#[test]
fn the_template_carries_the_agent_choices_as_export_project_does() {
    let core = core_of("Camille Durand");
    let p = core.create_project("Nova").unwrap().project.id;
    let agent =
        TierChoices { summary: TierChoice { agent: String::new(), model: "gpt-x".into(), effort: String::new() }, ..Default::default() };
    core.set_project_settings(p, &ProjectSettings { agent: Some(agent), ..Default::default() }).unwrap();
    let template = read(&project_file(&core, p, false)).unwrap().project.unwrap().template;
    let named = template.agent.map(|a| a.summary);
    assert_eq!(named.as_ref().map(|c| c.model.as_str()), Some("gpt-x"));
    assert!(named.is_some_and(|c| !c.agent.is_empty()), "the agent the model was chosen for is named");
}
