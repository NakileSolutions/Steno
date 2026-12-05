//! Several meetings or projects deleted at once (issue #552): the app, the web version and the CLI
//! share this one implementation. Each item goes through the same deletion as when it is deleted
//! alone, checked just before; what cannot be deleted is left out and named, never skipped
//! silently; the windows are told once, at the end. A preview gives the same answer without
//! deleting anything, for the confirmation.

use super::Core;
use crate::events::CoreEvent;
use crate::inbound;
use anyhow::Result;
use serde::Serialize;

/// Most ids one bulk deletion, or its preview, takes, counted as given (`docs/contracts.md` §9).
pub const MAX_BULK_IDS: usize = 1000;

/// Why an item of a bulk deletion is left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    /// A meeting being listened to; a project with a meeting being listened to, when its meetings
    /// would be deleted too.
    Live,
    /// A meeting that has not taken place yet.
    Planned,
    /// No such meeting or project: an unknown id, or one deleted in the meantime.
    NotFound,
    /// Its deletion failed; the cause is in steno.log.
    Failed,
}

/// An item left out of a bulk deletion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Skipped<Id> {
    pub id: Id,
    /// The meeting's title or the project's name; `None` for a meeting without a title, or an item
    /// not found.
    pub title: Option<String>,
    pub reason: SkipReason,
}

/// What a bulk deletion did, or what it would do (preview).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BulkOutcome<Id> {
    /// Deleted (for a preview: that would be), in the order given, each id once.
    pub deleted: Vec<Id>,
    /// Left out, with the reason, in the order given.
    pub skipped: Vec<Skipped<Id>>,
    /// Projects only: how many meetings the projects in `deleted` had (planned ones included),
    /// deleted with them or detached.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meetings: Option<usize>,
}

impl<Id> BulkOutcome<Id> {
    fn new() -> Self {
        Self { deleted: Vec::new(), skipped: Vec::new(), meetings: None }
    }
}

/// Whether an item may be deleted now (`Ok`, with what the caller needs of it), or why it is left out.
type Verdict<T, Id> = Result<T, Skipped<Id>>;

/// The ids of a bulk meeting deletion: at most [`MAX_BULK_IDS`], each a meeting id (the
/// characters a folder name takes), repeats dropped. Also checked by the API as it reads them.
pub(crate) fn checked_meeting_ids(ids: &[String]) -> Result<Vec<String>> {
    inbound::list::checked_ids("ids", ids, MAX_BULK_IDS, |id| crate::paths::valid_meeting_id(id))
}

/// The ids of a bulk project deletion: at most [`MAX_BULK_IDS`], each positive, repeats dropped.
/// Also checked by the API as it reads them.
pub(crate) fn checked_project_ids(ids: &[i64]) -> Result<Vec<i64>> {
    inbound::list::checked_ids("ids", ids, MAX_BULK_IDS, |id| *id > 0)
}

/// An item whose deletion failed: left out, the cause logged.
fn failed<Id: std::fmt::Display>(id: Id, title: Option<String>, err: &anyhow::Error) -> Skipped<Id> {
    tracing::warn!("bulk deletion: {id} not deleted: {err:#}");
    Skipped { id, title, reason: SkipReason::Failed }
}

impl Core {
    /// What [`Core::delete_meetings`] would delete and leave out now; nothing is deleted.
    ///
    /// # Errors
    ///
    /// Refused, before anything is read, over [`MAX_BULK_IDS`] ids or with an id that cannot be a
    /// meeting's; fails when the database cannot be read.
    pub fn preview_delete_meetings(&self, ids: &[String]) -> Result<BulkOutcome<String>> {
        let mut out = BulkOutcome::new();
        for id in checked_meeting_ids(ids)? {
            match self.meeting_verdict(&id)? {
                Ok(_) => out.deleted.push(id),
                Err(skip) => out.skipped.push(skip),
            }
        }
        Ok(out)
    }

    /// Deletes these meetings, each one as [`Core::delete_meeting`] does (run and cache folders,
    /// the agent's session, its automatic export, backups marked outdated). A meeting being
    /// listened to, a planned one and an unknown id are left out, with the reason; so is one whose
    /// deletion fails, the others still being deleted. One `MeetingsChanged` at the end, when
    /// something was deleted.
    ///
    /// # Errors
    ///
    /// Refused, before anything is deleted, over [`MAX_BULK_IDS`] ids or with an id that cannot be
    /// a meeting's.
    pub fn delete_meetings(&self, ids: &[String]) -> Result<BulkOutcome<String>> {
        let ids = checked_meeting_ids(ids)?;
        let mut out = BulkOutcome::new();
        for id in ids {
            // Checked again here: a meeting may have started since the preview.
            let title = match self.meeting_verdict(&id) {
                Ok(Ok(title)) => title,
                Ok(Err(skip)) => {
                    out.skipped.push(skip);
                    continue;
                }
                Err(e) => {
                    out.skipped.push(failed(id, None, &e));
                    continue;
                }
            };
            match self.remove_meeting(&id) {
                Ok(()) => out.deleted.push(id),
                Err(e) => out.skipped.push(failed(id, title, &e)),
            }
        }
        if !out.deleted.is_empty() {
            self.inner.emit(CoreEvent::MeetingsChanged);
        }
        Ok(out)
    }

    /// Whether the meeting may be deleted: its title, or why it is left out.
    fn meeting_verdict(&self, id: &str) -> Result<Verdict<Option<String>, String>> {
        let Some(m) = self.inner.db.get_meeting(id)? else {
            return Ok(Err(Skipped { id: id.to_string(), title: None, reason: SkipReason::NotFound }));
        };
        let reason = match m.status.as_str() {
            "live" => SkipReason::Live,
            "planned" => SkipReason::Planned,
            _ => return Ok(Ok(m.title)),
        };
        Ok(Err(Skipped { id: id.to_string(), title: m.title, reason }))
    }

    /// What [`Core::delete_projects`] would delete and leave out now, with the number of meetings
    /// the deleted projects have; nothing is deleted.
    ///
    /// # Errors
    ///
    /// Refused, before anything is read, over [`MAX_BULK_IDS`] ids or with an id that is not
    /// positive; fails when the database cannot be read.
    pub fn preview_delete_projects(&self, ids: &[i64], delete_meetings: bool) -> Result<BulkOutcome<i64>> {
        let mut out = BulkOutcome::new();
        let mut meetings = 0;
        for id in checked_project_ids(ids)? {
            match self.project_verdict(id, delete_meetings)? {
                Ok((_, n)) => {
                    out.deleted.push(id);
                    meetings += n;
                }
                Err(skip) => out.skipped.push(skip),
            }
        }
        out.meetings = Some(meetings);
        Ok(out)
    }

    /// Deletes these projects, each one as [`Core::delete_project`] does: their meetings are
    /// detached, or deleted with `delete_meetings`. A project with a meeting being listened to is
    /// left out when its meetings would be deleted, and so is an unknown id, with the reason; so is
    /// one whose deletion fails, the others still being deleted. One `MeetingsChanged` at the end,
    /// when something was deleted.
    ///
    /// # Errors
    ///
    /// Refused, before anything is deleted, over [`MAX_BULK_IDS`] ids or with an id that is not
    /// positive.
    pub fn delete_projects(&self, ids: &[i64], delete_meetings: bool) -> Result<BulkOutcome<i64>> {
        let ids = checked_project_ids(ids)?;
        let mut out = BulkOutcome::new();
        let mut meetings = 0;
        for id in ids {
            let name = match self.project_verdict(id, delete_meetings) {
                Ok(Ok((name, _))) => name,
                Ok(Err(skip)) => {
                    out.skipped.push(skip);
                    continue;
                }
                Err(e) => {
                    out.skipped.push(failed(id, None, &e));
                    continue;
                }
            };
            match self.remove_project(id, delete_meetings) {
                Ok(n) => {
                    out.deleted.push(id);
                    meetings += n;
                }
                Err(e) => out.skipped.push(failed(id, Some(name), &e)),
            }
        }
        out.meetings = Some(meetings);
        if !out.deleted.is_empty() {
            self.inner.emit(CoreEvent::MeetingsChanged);
        }
        Ok(out)
    }

    /// Whether the project may be deleted: its name and how many meetings it has, or why it is
    /// left out.
    fn project_verdict(&self, id: i64, delete_meetings: bool) -> Result<Verdict<(String, usize), i64>> {
        let Some(p) = self.inner.db.get_project(id)? else {
            return Ok(Err(Skipped { id, title: None, reason: SkipReason::NotFound }));
        };
        // As for one project: its meetings are never deleted while one of them is listened to.
        if delete_meetings && self.inner.db.project_has_live_meeting(id)? {
            return Ok(Err(Skipped { id, title: Some(p.name), reason: SkipReason::Live }));
        }
        Ok(Ok((p.name, self.inner.db.project_meeting_ids(id)?.len())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Db;
    use crate::model::Meeting;
    use std::path::{Path, PathBuf};

    fn core() -> Core {
        Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap()
    }

    fn meeting(id: &str, status: &str, project_id: Option<i64>) -> Meeting {
        Meeting {
            id: id.into(),
            title: Some(format!("Revue {id}")),
            title_source: Some("user".into()),
            started_at: "2026-11-24T10:00:00+01:00".into(),
            ended_at: None,
            status: status.into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id,
        }
    }

    fn add(core: &Core, id: &str, status: &str, project_id: Option<i64>) {
        core.db().insert_meeting(&meeting(id, status, project_id)).unwrap();
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn skip<Id>(id: Id, title: Option<&str>, reason: SkipReason) -> Skipped<Id> {
        Skipped { id, title: title.map(String::from), reason }
    }

    /// `MeetingsChanged` events received since `events` was subscribed.
    fn refreshes(events: &mut tokio::sync::broadcast::Receiver<CoreEvent>) -> usize {
        std::iter::from_fn(|| events.try_recv().ok()).filter(|e| matches!(e, CoreEvent::MeetingsChanged)).count()
    }

    /// A folder of the meeting under `root` (`runs` or `cache`), with a file in it.
    fn folder(root: &Path, id: &str) -> PathBuf {
        let dir = root.join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("me.wav"), b"RIFF").unwrap();
        dir
    }

    /// Where Claude Code keeps the session of a run in `dir` (see `privacy_tests`).
    fn claude_session(dir: &Path, session: &str) -> PathBuf {
        let name: String = dir.to_str().unwrap().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let folder = crate::paths::home().join("claude-config/projects").join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(format!("{session}.jsonl"));
        std::fs::write(&file, "{}\n").unwrap();
        file
    }

    #[test]
    fn several_meetings_are_deleted_with_what_was_kept_of_them_and_one_refresh() {
        let exports = tempfile::tempdir().unwrap();
        let core = core();
        let mut s = core.settings();
        s.privacy.auto_export_dir = Some(exports.path().display().to_string());
        core.save_settings(s).unwrap();
        let mut sessions = vec![];
        let mut folders = vec![];
        for id in ["m1", "m2", "kept"] {
            let m = Meeting {
                agent_provider: Some("claude-code".into()),
                agent_session_id: Some(format!("s-{id}")),
                ..meeting(id, "done", None)
            };
            core.db().insert_meeting(&m).unwrap();
            core.db().save_report(id, "# Revue\n\n## En bref\nGeler les dépenses\n", None, None, false).unwrap();
            crate::export::auto_export(core.db(), id, exports.path(), "fr").unwrap().unwrap();
            let run = folder(&crate::paths::runs_dir(), id);
            sessions.push(claude_session(&run, &format!("s-{id}")));
            folders.push((run, folder(&crate::paths::cache_dir(), id)));
        }
        assert!(core.db().get_runtime("backups_outdated").unwrap().is_none());
        let mut events = core.subscribe();

        let out = core.delete_meetings(&ids(&["m1", "m2", "m1"])).unwrap();
        assert_eq!(out, BulkOutcome { deleted: ids(&["m1", "m2"]), skipped: vec![], meetings: None }, "each id once");
        assert_eq!(refreshes(&mut events), 1, "the windows are told once");
        for (i, id) in ["m1", "m2"].iter().enumerate() {
            assert!(core.db().get_meeting(id).unwrap().is_none(), "{id}");
            assert!(!folders[i].0.exists() && !folders[i].1.exists(), "{id}: run and cache folders");
            assert!(!sessions[i].exists(), "{id}: the agent's session");
            assert!(!exports.path().join(format!("{id}.md")).exists(), "{id}: its automatic export");
        }
        assert!(core.db().get_meeting("kept").unwrap().is_some());
        assert!(folders[2].0.exists() && folders[2].1.exists() && sessions[2].exists());
        assert!(exports.path().join("kept.md").exists());
        assert!(core.db().get_runtime("backups_outdated").unwrap().is_some(), "backups marked outdated");
    }

    #[test]
    fn live_planned_and_unknown_meetings_are_left_out_and_named() {
        let core = core();
        add(&core, "done", "done", None);
        add(&core, "processing", "processing", None);
        add(&core, "listening", "live", None);
        add(&core, "tomorrow", "planned", None);
        let mut untitled = meeting("untitled-live", "live", None);
        untitled.title = None;
        core.db().insert_meeting(&untitled).unwrap();
        let asked = ids(&["listening", "done", "gone", "tomorrow", "processing", "untitled-live"]);
        let expected = BulkOutcome {
            deleted: ids(&["done", "processing"]),
            skipped: vec![
                skip("listening".to_string(), Some("Revue listening"), SkipReason::Live),
                skip("gone".to_string(), None, SkipReason::NotFound),
                skip("tomorrow".to_string(), Some("Revue tomorrow"), SkipReason::Planned),
                skip("untitled-live".to_string(), None, SkipReason::Live),
            ],
            meetings: None,
        };
        let mut events = core.subscribe();
        // The preview gives the same answer and deletes nothing.
        assert_eq!(core.preview_delete_meetings(&asked).unwrap(), expected);
        assert_eq!(refreshes(&mut events), 0);
        for id in ["done", "processing", "listening", "tomorrow", "untitled-live"] {
            assert!(core.db().get_meeting(id).unwrap().is_some(), "{id}: nothing deleted by the preview");
        }
        assert_eq!(core.delete_meetings(&asked).unwrap(), expected);
        assert_eq!(refreshes(&mut events), 1);
        for (id, kept) in [("done", false), ("processing", false), ("listening", true), ("tomorrow", true), ("untitled-live", true)] {
            assert_eq!(core.db().get_meeting(id).unwrap().is_some(), kept, "{id}");
        }
        assert_eq!(core.db().get_meeting("tomorrow").unwrap().unwrap().status, "planned");
        // As JSON: what the interface and the CLI read.
        let json = serde_json::to_value(core.preview_delete_meetings(&ids(&["listening", "gone"])).unwrap()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "deleted": [], "skipped": [
                { "id": "listening", "title": "Revue listening", "reason": "live" },
                { "id": "gone", "title": null, "reason": "not_found" },
            ] })
        );
    }

    #[test]
    fn an_empty_list_deletes_nothing_and_tells_no_one() {
        let core = core();
        add(&core, "m1", "done", None);
        let mut events = core.subscribe();
        assert_eq!(core.delete_meetings(&[]).unwrap(), BulkOutcome::new());
        assert_eq!(core.delete_projects(&[], true).unwrap(), BulkOutcome { meetings: Some(0), ..BulkOutcome::new() });
        // Nothing deletable: no refresh either.
        assert_eq!(core.delete_meetings(&ids(&["gone"])).unwrap().skipped, [skip("gone".to_string(), None, SkipReason::NotFound)]);
        assert_eq!(refreshes(&mut events), 0);
        assert!(core.db().get_meeting("m1").unwrap().is_some());
    }

    #[test]
    fn lists_over_the_limit_or_with_an_invalid_id_are_refused_before_anything_is_deleted() {
        let core = core();
        add(&core, "m1", "done", None);
        let p = core.create_project("Nova").unwrap().project.id;
        let mut over: Vec<String> = (0..MAX_BULK_IDS).map(|i| format!("absent-{i}")).collect();
        over.insert(0, "m1".into());
        for (i, list) in [over.clone(), ids(&["m1", "../m1"]), ids(&["m1", ""]), ids(&["m1", "a/b"])].iter().enumerate() {
            assert!(core.preview_delete_meetings(list).is_err(), "case {i}");
            assert!(core.delete_meetings(list).is_err(), "case {i}");
        }
        let e = core.delete_meetings(&over).unwrap_err().to_string();
        assert_eq!(e, "trop d'éléments dans ids (plus de 1000)");
        assert_eq!(crate::i18n_messages::localize("en", &e), "too many items in ids (over 1000)");
        // At the limit, every id is read.
        over.pop();
        assert_eq!(core.preview_delete_meetings(&over).unwrap().skipped.len(), MAX_BULK_IDS - 1);
        let mut projects: Vec<i64> = vec![p; MAX_BULK_IDS + 1];
        assert!(core.delete_projects(&projects, false).is_err(), "repeats count");
        projects.truncate(1);
        projects.push(0);
        assert!(core.delete_projects(&projects, false).is_err());
        assert!(core.delete_projects(&[p, -3], true).is_err());
        assert!(core.db().get_meeting("m1").unwrap().is_some());
        assert!(core.db().get_project(p).unwrap().is_some());
    }

    #[test]
    fn projects_have_their_meetings_detached_or_deleted_with_them() {
        let core = core();
        let nova = core.create_project("Nova").unwrap().project.id;
        let orion = core.create_project("Orion").unwrap().project.id;
        let lyra = core.create_project("Lyra").unwrap().project.id;
        add(&core, "n1", "done", Some(nova));
        add(&core, "n2", "planned", Some(nova));
        add(&core, "o1", "done", Some(orion));
        add(&core, "free", "done", None);
        let run = folder(&crate::paths::runs_dir(), "o1");
        let mut events = core.subscribe();

        // Detached: the meetings stay, without a project; a planned one too.
        let preview = core.preview_delete_projects(&[nova, lyra, 999], false).unwrap();
        let expected = BulkOutcome { deleted: vec![nova, lyra], skipped: vec![skip(999, None, SkipReason::NotFound)], meetings: Some(2) };
        assert_eq!(preview, expected);
        assert!(core.db().get_project(nova).unwrap().is_some(), "the preview deletes nothing");
        assert_eq!(core.delete_projects(&[nova, lyra, 999], false).unwrap(), expected);
        assert_eq!(refreshes(&mut events), 1);
        assert!(core.db().get_project(nova).unwrap().is_none() && core.db().get_project(lyra).unwrap().is_none());
        for id in ["n1", "n2"] {
            assert_eq!(core.db().get_meeting(id).unwrap().unwrap().project_id, None, "{id}");
        }

        // Deleted with their meetings, and what was kept of them.
        let out = core.delete_projects(&[orion], true).unwrap();
        assert_eq!(out, BulkOutcome { deleted: vec![orion], skipped: vec![], meetings: Some(1) });
        assert!(core.db().get_meeting("o1").unwrap().is_none());
        assert!(!run.exists(), "its run folder");
        assert!(core.db().get_meeting("free").unwrap().is_some() && core.db().get_meeting("n1").unwrap().is_some());
        assert_eq!(refreshes(&mut events), 1);
        assert_eq!(
            serde_json::to_value(&out).unwrap(),
            serde_json::json!({ "deleted": [orion], "skipped": [], "meetings": 1 }),
            "`meetings` for projects"
        );
    }

    #[test]
    fn a_project_with_a_live_meeting_is_left_out_only_when_its_meetings_would_be_deleted() {
        let core = core();
        let live = core.create_project("Comité").unwrap().project.id;
        let other = core.create_project("Orion").unwrap().project.id;
        add(&core, "listening", "live", Some(live));
        add(&core, "past", "done", Some(live));
        add(&core, "o1", "done", Some(other));

        let expected =
            BulkOutcome { deleted: vec![other], skipped: vec![skip(live, Some("Comité"), SkipReason::Live)], meetings: Some(1) };
        assert_eq!(core.preview_delete_projects(&[live, other], true).unwrap(), expected);
        assert_eq!(core.delete_projects(&[live, other], true).unwrap(), expected);
        assert!(core.db().get_project(live).unwrap().is_some());
        for id in ["listening", "past"] {
            assert_eq!(core.db().get_meeting(id).unwrap().unwrap().project_id, Some(live), "{id}: untouched");
        }
        assert!(core.db().get_meeting("o1").unwrap().is_none());

        // Detaching its meetings is allowed while one is listened to, as for one project.
        let out = core.delete_projects(&[live], false).unwrap();
        assert_eq!(out, BulkOutcome { deleted: vec![live], skipped: vec![], meetings: Some(2) });
        assert_eq!(core.db().get_meeting("listening").unwrap().unwrap().project_id, None);
    }
}
