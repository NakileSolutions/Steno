//! Changes that take meetings or projects away from the AI: confidentiality, deletion, project
//! membership. Each one commits the whole transition (flags, derived status, queued jobs and
//! requests) in a single transaction and returns what it withdrew, so that the core can stop the
//! runs in flight once it is committed (`Inner::settle`).

use super::Db;
use super::domain::kind_list;
use crate::context::{MAX_CONTEXT_CHARS, MAX_PROJECT_CHARS};
use crate::core::{RunScope, SourcesChanged};
use crate::model::JobKind;
use crate::now_iso;
use anyhow::{Context, Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

/// What a committed change took away from the AI.
#[must_use = "runs in flight are only stopped by `Inner::settle`"]
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Withdrawn {
    /// Meetings that are now confidential.
    pub confidential: Vec<String>,
    /// Meetings that no longer exist.
    pub deleted: Vec<String>,
    /// Meetings that left a project, with that project.
    pub moved: Vec<(String, i64)>,
    /// Projects that are now confidential or no longer exist.
    pub projects: Vec<i64>,
    /// Projects that lost a readable meeting: what was derived from all of them is stale.
    pub members: Vec<i64>,
    /// Requests cancelled by the change.
    pub requests: Vec<String>,
}

/// Result of attaching a meeting to a project or detaching it.
#[derive(Debug)]
pub(crate) struct Attached {
    /// `false` when the meeting already was where it was asked to go.
    pub changed: bool,
    pub withdrawn: Withdrawn,
}

impl Withdrawn {
    fn member_lost(&mut self, project_id: i64) {
        if !self.members.contains(&project_id) {
            self.members.push(project_id);
        }
    }
}

/// Why a run may not start, or its answer may not be kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    MeetingMissing,
    MeetingConfidential,
    ProjectMissing,
    ProjectConfidential,
    /// What the run reads is no longer what its prompt was built from.
    SourcesChanged,
}

impl Refusal {
    pub(crate) fn into_error(self) -> anyhow::Error {
        match self {
            Refusal::MeetingMissing => anyhow!("réunion introuvable"),
            Refusal::MeetingConfidential => anyhow!("réunion confidentielle : aucun appel IA"),
            Refusal::ProjectMissing => anyhow!("projet introuvable"),
            Refusal::ProjectConfidential => anyhow!("projet confidentiel : aucun appel IA"),
            Refusal::SourcesChanged => SourcesChanged::default().into(),
        }
    }
}

/// When a run is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moment {
    /// Before anything is sent: it must have been prepared for the meeting's project of today, whose
    /// agent and sources apply.
    Start,
    /// Once it was sent: a meeting that joined its first project since took nothing away.
    Use,
}

/// Whether everything a run reads may (still) be read, `None` when it may.
fn refusal(c: &Connection, scope: &RunScope, moment: Moment) -> rusqlite::Result<Option<Refusal>> {
    let project_refusal = |id: i64| -> rusqlite::Result<Option<Refusal>> {
        Ok(match project_flags(c, id)? {
            None => Some(Refusal::ProjectMissing),
            Some((true, _)) if !scope.local => Some(Refusal::ProjectConfidential),
            Some((true, _)) => None,
            Some((false, _)) => None,
        })
    };
    if let Some(id) = &scope.meeting {
        let (project, confidential) = match membership(c, id)? {
            None => return Ok(Some(Refusal::MeetingMissing)),
            Some(m) => m,
        };
        // Confidential: no AI call that leaves the computer; the local AI may read it (D-001).
        if confidential && !scope.local {
            return Ok(Some(Refusal::MeetingConfidential));
        }
        if let Some(r) = project.map(project_refusal).transpose()?.flatten() {
            return Ok(Some(r));
        }
        if project != scope.project && (moment == Moment::Start || scope.project.is_some()) {
            return Ok(Some(Refusal::SourcesChanged));
        }
    }
    if let Some(p) = scope.project {
        if let Some(r) = project_refusal(p)? {
            return Ok(Some(r));
        }
        if scope.project_rev.is_some() {
            let rev: Option<i64> = c.query_row("SELECT source_rev FROM projects WHERE id=?1", [p], |r| r.get(0)).optional()?;
            if rev != scope.project_rev {
                return Ok(Some(Refusal::SourcesChanged));
            }
        }
    }
    for id in &scope.sources {
        let readable = membership(c, id)?.is_some_and(|(p, confidential)| !confidential && (scope.project.is_none() || p == scope.project));
        if !readable {
            return Ok(Some(Refusal::SourcesChanged));
        }
    }
    Ok(None)
}

/// Refuses a write whose content comes from a run that may no longer be used.
pub(super) fn require_readable(c: &Connection, scope: &RunScope) -> Result<()> {
    match refusal(c, scope, Moment::Use)? {
        Some(r) => Err(r.into_error()),
        None => Ok(()),
    }
}

/// Forgets what was derived from the project's meetings: its status (the row stays, empty: it is
/// written again after the next summary), and what its meetings' runs left behind.
fn drop_derived(t: &Transaction<'_>, project_id: i64) -> rusqlite::Result<()> {
    t.execute("UPDATE projects SET source_rev = source_rev + 1 WHERE id=?1", [project_id])?;
    t.execute("UPDATE project_status SET markdown='', context_proposal=NULL, inputs=NULL WHERE project_id=?1", [project_id])?;
    forget_members_runs(t, project_id)
}

/// Forgets the agent sessions and the action checks of a project's meetings: they were made with
/// what other meetings of the project said.
fn forget_members_runs(t: &Transaction<'_>, project_id: i64) -> rusqlite::Result<()> {
    t.execute("UPDATE meetings SET agent_session_id=NULL WHERE project_id=?1", [project_id])?;
    t.execute(
        "UPDATE actions SET check_status=NULL, check_evidence=NULL, check_url=NULL, checked_at=NULL \
         WHERE check_status IS NOT NULL AND meeting_id IN (SELECT id FROM meetings WHERE project_id=?1)",
        [project_id],
    )?;
    Ok(())
}

/// Whether a meeting may have contributed to what its project derived: something was said, written
/// or answered in it.
fn contributed(t: &Transaction<'_>, meeting_id: &str) -> rusqlite::Result<bool> {
    t.query_row(
        "SELECT EXISTS (SELECT 1 FROM reports WHERE meeting_id=?1) OR EXISTS (SELECT 1 FROM decisions WHERE meeting_id=?1) \
           OR EXISTS (SELECT 1 FROM actions WHERE meeting_id=?1) OR EXISTS (SELECT 1 FROM segments WHERE meeting_id=?1) \
           OR EXISTS (SELECT 1 FROM notes WHERE meeting_id=?1) \
           OR EXISTS (SELECT 1 FROM requests WHERE meeting_id=?1 AND status='done')",
        [meeting_id],
        |r| r.get(0),
    )
}

/// Project of a meeting and whether the meeting is confidential; `None` when it does not exist.
fn membership(t: &Connection, meeting_id: &str) -> rusqlite::Result<Option<(Option<i64>, bool)>> {
    t.query_row("SELECT project_id, confidential <> 0 FROM meetings WHERE id=?1", [meeting_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()
}

/// Whether a project is confidential, and archived; `None` when it does not exist.
fn project_flags(t: &Connection, project_id: i64) -> rusqlite::Result<Option<(bool, bool)>> {
    t.query_row("SELECT confidential <> 0, archived <> 0 FROM projects WHERE id=?1", [project_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
}

/// Ids of the queued or running requests selected by `filter` on `?1`.
fn active_requests(t: &Transaction<'_>, filter: &str, value: &dyn rusqlite::ToSql) -> rusqlite::Result<Vec<String>> {
    let mut st = t.prepare(&format!("SELECT id FROM requests WHERE status IN ('queued','running') AND {filter}"))?;
    let rows = st.query_map([value], |r| r.get(0))?;
    rows.collect()
}

/// Cancels the queued or running requests selected by `filter` on `?1`, with their jobs.
fn cancel_requests(t: &Transaction<'_>, filter: &str, value: &dyn rusqlite::ToSql, w: &mut Withdrawn) -> rusqlite::Result<()> {
    for id in active_requests(t, filter, value)? {
        t.execute("UPDATE requests SET status='cancelled', finished_at=?2 WHERE id=?1", params![id, now_iso()])?;
        t.execute(
            "UPDATE jobs SET status='cancelled' WHERE type=?2 AND status IN ('pending','running') \
             AND json_extract(payload, '$.request_id')=?1",
            params![id, JobKind::Request],
        )?;
        w.requests.push(id);
    }
    Ok(())
}

/// Cancels the project's own queued or running work: jobs, and questions about its meetings.
fn cancel_project_work(t: &Transaction<'_>, project_id: i64, w: &mut Withdrawn) -> rusqlite::Result<()> {
    cancel_project_jobs(t, project_id)?;
    cancel_requests(t, "project_id=?1", &project_id, w)
}

fn cancel_project_jobs(t: &Transaction<'_>, project_id: i64) -> rusqlite::Result<usize> {
    t.execute(
        &format!(
            "UPDATE jobs SET status='cancelled' WHERE type IN ({}) AND status IN ('pending','running') \
             AND json_extract(payload, '$.project_id')=?1",
            kind_list(JobKind::ALL.into_iter().filter(|k| k.is_about_a_project()))
        ),
        [project_id],
    )
}

/// Makes a meeting confidential: its requests and AI jobs are cancelled, a summary being written
/// is dropped (the meeting does not stay "in progress"), its extracts are deleted, and its project
/// forgets what it derived.
fn make_confidential(t: &Transaction<'_>, meeting_id: &str, w: &mut Withdrawn) -> rusqlite::Result<()> {
    let Some((project, already)) = membership(t, meeting_id)? else { return Ok(()) };
    t.execute(
        "UPDATE meetings SET confidential=1, status=CASE status WHEN 'processing' THEN 'done' ELSE status END WHERE id=?1",
        [meeting_id],
    )?;
    cancel_requests(t, "meeting_id=?1", &meeting_id, w)?;
    // Its kept audio goes (D-004): the file is removed once committed (`Inner::settle`).
    t.execute("DELETE FROM meeting_audio WHERE meeting_id=?1", [meeting_id])?;
    // Its extracts go with it (issue #947): a confidential meeting has none to pass on.
    t.execute("DELETE FROM extracts WHERE meeting_id=?1", [meeting_id])?;
    t.execute(
        &format!(
            "UPDATE jobs SET status='cancelled' WHERE meeting_id=?1 AND type IN ({}) AND status IN ('pending','running')",
            kind_list(JobKind::ALL.into_iter().filter(|k| k.stops_with_a_confidential_meeting()))
        ),
        [meeting_id],
    )?;
    if let Some(p) = project
        && !already
        && contributed(t, meeting_id)?
    {
        w.member_lost(p);
    }
    w.confidential.push(meeting_id.to_string());
    Ok(())
}

/// A meeting stops belonging to its project, if any: it keeps nothing that its project's other
/// meetings contributed to.
fn leave_project(t: &Transaction<'_>, meeting_id: &str, w: &mut Withdrawn) -> rusqlite::Result<()> {
    if let Some((Some(p), confidential)) = membership(t, meeting_id)? {
        if !confidential && contributed(t, meeting_id)? {
            w.member_lost(p);
        }
        t.execute("UPDATE meetings SET agent_session_id=NULL WHERE id=?1", [meeting_id])?;
        t.execute(
            "UPDATE actions SET check_status=NULL, check_evidence=NULL, check_url=NULL, checked_at=NULL \
             WHERE meeting_id=?1 AND check_status IS NOT NULL",
            [meeting_id],
        )?;
        w.moved.push((meeting_id.to_string(), p));
    }
    Ok(())
}

/// Moves a meeting to a project (`None`: out of any). A confidential project makes it confidential.
fn attach(t: &Transaction<'_>, meeting_id: &str, project_id: Option<i64>, w: &mut Withdrawn) -> Result<bool> {
    let (current, confidential) = membership(t, meeting_id)?.context("réunion introuvable")?;
    let target = match project_id {
        Some(p) => Some(project_flags(t, p)?.context("projet introuvable")?),
        None => None,
    };
    if current != project_id {
        if target.is_some_and(|(_, archived)| archived) {
            bail!("ce projet est archivé");
        }
        leave_project(t, meeting_id, w)?;
        t.execute("UPDATE meetings SET project_id=?2 WHERE id=?1", params![meeting_id, project_id])?;
    }
    if target.is_some_and(|(secret, _)| secret) && !confidential {
        make_confidential(t, meeting_id, w)?;
    }
    Ok(current != project_id)
}

fn delete_meeting(t: &Transaction<'_>, meeting_id: &str, w: &mut Withdrawn) -> rusqlite::Result<()> {
    leave_project(t, meeting_id, w)?;
    w.requests.extend(active_requests(t, "meeting_id=?1", &meeting_id)?);
    t.execute("DELETE FROM jobs WHERE meeting_id=?1", [meeting_id])?;
    t.execute("DELETE FROM meetings WHERE id=?1", [meeting_id])?;
    w.deleted.push(meeting_id.to_string());
    Ok(())
}

fn member_ids(t: &Transaction<'_>, project_id: i64) -> rusqlite::Result<Vec<String>> {
    let mut st = t.prepare("SELECT id FROM meetings WHERE project_id=?1 ORDER BY unixepoch(started_at)")?;
    let rows = st.query_map([project_id], |r| r.get(0))?;
    rows.collect()
}

impl Db {
    /// Runs a change in one transaction, at the end of which each project that lost a readable
    /// meeting forgets what it derived, once.
    fn withdraw<R>(&self, f: impl FnOnce(&Transaction<'_>, &mut Withdrawn) -> Result<R>) -> Result<(R, Withdrawn)> {
        self.try_tx(|t| {
            let mut w = Withdrawn::default();
            let r = f(t, &mut w)?;
            for p in &w.members {
                drop_derived(t, *p)?;
            }
            Ok((r, w))
        })
    }

    /// Refuses to start a run whose meeting or project is confidential or gone, or whose prompt was
    /// not built from what may be read now.
    pub(crate) fn check_run(&self, scope: &RunScope) -> Result<()> {
        match self.with(|c| refusal(c, scope, Moment::Start))? {
            Some(r) => Err(r.into_error()),
            None => Ok(()),
        }
    }

    /// Refuses the answer of a run that read what may no longer be read.
    pub(crate) fn check_answer(&self, scope: &RunScope) -> Result<()> {
        match self.with(|c| refusal(c, scope, Moment::Use))? {
            Some(r) => Err(r.into_error()),
            None => Ok(()),
        }
    }

    /// Makes a meeting confidential, or not. A meeting of a confidential project stays so.
    pub(crate) fn change_confidentiality(&self, meeting_id: &str, on: bool) -> Result<Withdrawn> {
        let ((), withdrawn) = self.withdraw(|t, w| {
            if on {
                make_confidential(t, meeting_id, w)?;
            } else if let Some((project, _)) = membership(t, meeting_id)? {
                if let Some(p) = project
                    && project_flags(t, p)?.is_none_or(|(secret, _)| secret)
                {
                    bail!("le projet de cette réunion est confidentiel");
                }
                t.execute("UPDATE meetings SET confidential=0 WHERE id=?1", [meeting_id])?;
            }
            Ok(())
        })?;
        Ok(withdrawn)
    }

    /// Makes a meeting confidential, or not, in a database no core is running on (tests, tools):
    /// there is no run in flight to stop.
    pub fn set_confidential(&self, meeting_id: &str, on: bool) -> Result<()> {
        let _no_run_in_flight = self.change_confidentiality(meeting_id, on)?;
        Ok(())
    }

    /// Attaches a meeting to a project, or detaches it (`None`). Refused towards an archived
    /// project; joining a confidential one makes the meeting confidential.
    pub(crate) fn attach_meeting(&self, meeting_id: &str, project_id: Option<i64>) -> Result<Attached> {
        let (changed, withdrawn) = self.withdraw(|t, w| attach(t, meeting_id, project_id, w))?;
        Ok(Attached { changed, withdrawn })
    }

    /// Attaches a meeting without a project to the project its calendar series is linked to, if
    /// that project is not archived. Returns the project joined.
    pub(crate) fn join_series(&self, meeting_id: &str) -> Result<Option<(i64, Withdrawn)>> {
        let (joined, withdrawn) = self.withdraw(|t, w| {
            let project: Option<i64> = t
                .query_row(
                    "SELECT p.id FROM meetings m JOIN meeting_context x ON x.meeting_id = m.id \
                     JOIN project_series s ON s.series = x.event_series JOIN projects p ON p.id = s.project_id \
                     WHERE m.id=?1 AND m.project_id IS NULL AND p.archived = 0",
                    [meeting_id],
                    |r| r.get(0),
                )
                .optional()?;
            if project.is_some() {
                attach(t, meeting_id, project, w)?;
            }
            Ok(project)
        })?;
        Ok(joined.map(|project| (project, withdrawn)))
    }

    /// A planned meeting starts: `live` status, actual start, call app, and the project asked for
    /// when there is one. `confidential`, or a confidential project, makes it confidential.
    pub(crate) fn activate_planned(
        &self,
        meeting_id: &str,
        started_at: &str,
        call_app: Option<&str>,
        project_id: Option<i64>,
        confidential: bool,
    ) -> Result<Withdrawn> {
        let ((), withdrawn) = self.withdraw(|t, w| {
            // Still planned while it changes project: an empty one takes nothing away.
            let current = membership(t, meeting_id)?.context("réunion introuvable")?.0;
            // Confidential before it joins a project, which never read it.
            if confidential {
                make_confidential(t, meeting_id, w)?;
            }
            attach(t, meeting_id, project_id.or(current), w)?;
            t.execute(
                "UPDATE meetings SET status='live', started_at=?2, call_app=COALESCE(?3, call_app) WHERE id=?1 AND status='planned'",
                params![meeting_id, started_at, call_app],
            )?;
            Ok(())
        })?;
        Ok(withdrawn)
    }

    /// Deletes a meeting, refused while it is being listened to: listening never stops on its
    /// own, and the live session would go on recording a meeting that no longer exists.
    pub(crate) fn delete_meeting(&self, meeting_id: &str) -> Result<Withdrawn> {
        let ((), withdrawn) = self.withdraw(|t, w| {
            let status: Option<String> = t.query_row("SELECT status FROM meetings WHERE id=?1", [meeting_id], |r| r.get(0)).optional()?;
            if status.as_deref() == Some("live") {
                bail!("arrêtez l'écoute avant de supprimer cette réunion");
            }
            Ok(delete_meeting(t, meeting_id, w)?)
        })?;
        Ok(withdrawn)
    }

    /// Per-project settings (see [`crate::model::ProjectSettings`]). A confidential project makes
    /// its meetings confidential, and cancels its queued and running work.
    pub(crate) fn set_project_settings(&self, id: i64, s: &crate::model::ProjectSettings) -> Result<Withdrawn> {
        let json = super::projects::SettingsJson::new(s)?;
        let ((), withdrawn) = self.withdraw(|t, w| {
            let n = t.execute(
                "UPDATE projects SET repo_ids=?2, connectors=?3, correlation=?4, confidential=?5, retention_days=?6, agent=?7, \
                 updated_at=?8 WHERE id=?1",
                params![id, json.repo_ids, json.connectors, s.correlation, s.confidential, s.retention_days, json.agent, now_iso()],
            )?;
            if n == 0 {
                bail!("projet introuvable");
            }
            if s.confidential {
                for m in member_ids(t, id)? {
                    if membership(t, &m)?.is_some_and(|(_, confidential)| !confidential) {
                        make_confidential(t, &m, w)?;
                    }
                }
                cancel_project_work(t, id, w)?;
                w.member_lost(id);
                w.projects.push(id);
            }
            Ok(())
        })?;
        Ok(withdrawn)
    }

    /// Deletes a project and its documents. Its meetings are detached, or deleted with
    /// `delete_meetings` (refused while one of them is live); its queued and running work is
    /// cancelled first, so that losing its project never widens a question to every meeting.
    /// Returns the ids of its meetings.
    pub(crate) fn delete_project(&self, id: i64, delete_meetings: bool) -> Result<(Vec<String>, Withdrawn)> {
        self.withdraw(|t, w| {
            project_flags(t, id)?.context("projet introuvable")?;
            let live = t.query_row("SELECT EXISTS (SELECT 1 FROM meetings WHERE project_id=?1 AND status='live')", [id], |r| r.get(0))?;
            if delete_meetings && live {
                bail!("une réunion du projet est en cours");
            }
            cancel_project_work(t, id, w)?;
            let ids = member_ids(t, id)?;
            forget_members_runs(t, id)?;
            for m in &ids {
                if delete_meetings {
                    delete_meeting(t, m, w)?;
                } else {
                    w.moved.push((m.clone(), id));
                }
            }
            t.execute("DELETE FROM projects WHERE id=?1", [id])?;
            w.projects.push(id);
            Ok(ids)
        })
    }

    /// Merges `from` into `into`: its meetings, documents, history questions and calendar series
    /// move, its base context is added after `into`'s, then it is deleted. Every check comes
    /// before the first change. Returns the ids of the meetings that moved.
    pub(crate) fn merge_projects(&self, from: i64, into: i64) -> Result<(Vec<String>, Withdrawn)> {
        self.withdraw(|t, w| {
            let (src_secret, _) = project_flags(t, from)?.context("projet introuvable")?;
            let (dst_secret, dst_archived) = project_flags(t, into)?.context("projet introuvable")?;
            if dst_archived {
                bail!("ce projet est archivé");
            }
            if src_secret && !dst_secret {
                bail!("un projet confidentiel ne peut pas être fusionné dans un projet qui ne l'est pas");
            }
            let context = |id: i64| t.query_row("SELECT context FROM projects WHERE id=?1", [id], |r| r.get::<_, String>(0));
            let (a, b) = (context(into)?, context(from)?);
            let (a, b) = (a.trim(), b.trim());
            let merged = match (a.is_empty(), b.is_empty() || a == b) {
                (_, true) => None,
                (true, false) => Some(b.to_string()),
                (false, false) => Some(format!("{a}\n\n{b}")),
            };
            if merged.as_ref().is_some_and(|m| m.chars().count() > MAX_CONTEXT_CHARS) {
                bail!("le contexte fusionné dépasserait {MAX_CONTEXT_CHARS} caractères");
            }
            let doc_chars = |id: i64| {
                t.query_row("SELECT COALESCE(SUM(length(text)), 0) FROM project_files WHERE project_id=?1", [id], |r| r.get::<_, i64>(0))
            };
            let (dst_docs, src_docs) = (doc_chars(into)?, doc_chars(from)?);
            if src_docs > 0 && usize::try_from(dst_docs.saturating_add(src_docs)).is_ok_and(|n| n > MAX_PROJECT_CHARS) {
                bail!("les documents fusionnés dépasseraient {MAX_PROJECT_CHARS} caractères");
            }

            let ids = member_ids(t, from)?;
            cancel_project_jobs(t, from)?;
            if dst_secret {
                cancel_requests(t, "project_id=?1", &from, w)?;
            }
            for m in &ids {
                attach(t, m, Some(into), w)?;
            }
            t.execute("UPDATE projects SET context=COALESCE(?2, context), updated_at=?3 WHERE id=?1", params![into, merged, now_iso()])?;
            for table in ["project_files", "requests", "project_series"] {
                t.execute(&format!("UPDATE {table} SET project_id=?2 WHERE project_id=?1"), params![from, into])?;
            }
            t.execute("DELETE FROM projects WHERE id=?1", [from])?;
            w.member_lost(into);
            w.projects.push(from);
            Ok(ids)
        })
    }
}
