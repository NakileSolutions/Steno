//! Projects: meetings grouped by hand, their base context and documents.

use super::Db;
use super::rows::b;
use crate::model::{BriefMeeting, Project, ProjectFile, ProjectReport, ProjectSeries, ProjectStatus, ProjectSummary};
use crate::now_iso;
use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};

const PROJECT_COLS: &str = "p.id, p.name, p.context, p.template, p.archived, p.created_at, p.updated_at, p.language, \
     p.repo_ids, p.connectors, p.correlation, p.confidential, p.retention_days, p.agent";

fn project_row(r: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: r.get(0)?,
        name: r.get(1)?,
        context: r.get(2)?,
        template: r.get(3)?,
        archived: b(r.get(4)?),
        created_at: r.get(5)?,
        updated_at: r.get(6)?,
        language: r.get(7)?,
        repo_ids: r.get::<_, Option<String>>(8)?.and_then(|j| serde_json::from_str(&j).ok()),
        connectors: r.get::<_, Option<String>>(9)?.and_then(|j| serde_json::from_str(&j).ok()),
        correlation: r.get(10)?,
        confidential: b(r.get(11)?),
        retention_days: r.get(12)?,
        agent: r.get::<_, Option<String>>(13)?.and_then(|j| serde_json::from_str(&j).ok()),
    })
}

impl Db {
    pub(crate) fn insert_project(&self, name: &str) -> Result<i64> {
        self.with(|c| {
            c.execute("INSERT INTO projects (name, created_at, updated_at) VALUES (?1,?2,?2)", params![name, now_iso()])?;
            Ok(c.last_insert_rowid())
        })
    }

    pub fn get_project(&self, id: i64) -> Result<Option<Project>> {
        self.with(|c| c.query_row(&format!("SELECT {PROJECT_COLS} FROM projects p WHERE p.id=?1"), [id], project_row).optional())
    }

    /// Projects with their counters, most recently used first (archived ones only on request).
    pub fn list_projects(&self, include_archived: bool) -> Result<Vec<ProjectSummary>> {
        self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {PROJECT_COLS}, \
                   (SELECT COUNT(*) FROM meetings m WHERE m.project_id=p.id AND m.status <> 'planned'), \
                   (SELECT COUNT(*) FROM actions a JOIN meetings m ON m.id=a.meeting_id \
                     WHERE m.project_id=p.id AND a.status='open'), \
                   (SELECT MAX(m.started_at) FROM meetings m WHERE m.project_id=p.id AND m.status <> 'planned'), \
                   (SELECT MIN(m.started_at) FROM meetings m WHERE m.project_id=p.id AND m.status = 'planned') \
                 FROM projects p WHERE (?1 OR p.archived = 0) \
                 ORDER BY p.archived, COALESCE((SELECT MAX(m.started_at) FROM meetings m WHERE m.project_id=p.id), p.created_at) DESC, p.id DESC"
            ))?;
            let rows = st.query_map([include_archived], |r| {
                Ok(ProjectSummary {
                    project: project_row(r)?,
                    meeting_count: r.get(14)?,
                    open_actions: r.get(15)?,
                    last_meeting_at: r.get(16)?,
                    next_meeting_at: r.get(17)?,
                })
            })?;
            rows.collect()
        })
    }

    pub(crate) fn update_project(&self, id: i64, name: &str, context: &str, template: Option<&str>, language: Option<&str>) -> Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE projects SET name=?2, context=?3, template=?4, language=?5, updated_at=?6 WHERE id=?1",
                params![id, name, context, template, language, now_iso()],
            )
        })?;
        Ok(())
    }

    /// Per-project settings (see [`crate::model::ProjectSettings`]).
    pub(crate) fn set_project_settings(&self, id: i64, s: &crate::model::ProjectSettings) -> Result<()> {
        let repos = s.repo_ids.as_ref().map(|v| serde_json::to_string(v).unwrap_or_else(|_| "[]".into()));
        let connectors = s.connectors.as_ref().map(|v| serde_json::to_string(v).unwrap_or_else(|_| "[]".into()));
        let agent = s.agent.as_ref().map(|a| serde_json::to_string(a).unwrap_or_else(|_| "{}".into()));
        self.with(|c| {
            c.execute(
                "UPDATE projects SET repo_ids=?2, connectors=?3, correlation=?4, confidential=?5, retention_days=?6, agent=?7, \
                 updated_at=?8 WHERE id=?1",
                params![id, repos, connectors, s.correlation, s.confidential as i64, s.retention_days, agent, now_iso()],
            )
        })?;
        Ok(())
    }

    /// Ids of the confidential projects' meetings that are not confidential yet.
    pub(crate) fn unconfidential_meetings_of(&self, id: i64) -> Result<Vec<String>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT id FROM meetings WHERE project_id=?1 AND confidential=0")?;
            let rows = st.query_map([id], |r| r.get(0))?;
            rows.collect()
        })
    }

    /// Deletes the transcripts of a project's meetings started before `before`.
    pub(crate) fn purge_project_transcripts_before(&self, id: i64, before: &str) -> Result<usize> {
        self.with(|c| {
            c.execute(
                "DELETE FROM segments WHERE meeting_id IN (SELECT id FROM meetings WHERE project_id=?1 AND started_at < ?2)",
                params![id, before],
            )
        })
    }

    pub(crate) fn set_project_archived(&self, id: i64, on: bool) -> Result<()> {
        self.with(|c| c.execute("UPDATE projects SET archived=?2, updated_at=?3 WHERE id=?1", params![id, on as i64, now_iso()]))?;
        Ok(())
    }

    /// Deletes a project and its documents; its meetings are detached (`ON DELETE SET NULL`).
    pub(crate) fn delete_project(&self, id: i64) -> Result<()> {
        self.with(|c| c.execute("DELETE FROM projects WHERE id=?1", [id]))?;
        Ok(())
    }

    /// Ids of a project's meetings, planned ones included.
    pub(crate) fn project_meeting_ids(&self, id: i64) -> Result<Vec<String>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT id FROM meetings WHERE project_id=?1 ORDER BY started_at")?;
            let rows = st.query_map([id], |r| r.get(0))?;
            rows.collect()
        })
    }

    /// Finished meetings without a project whose title was given (by the user, the calendar or
    /// the call window, not inferred): (id, title, started_at), newest first.
    pub(crate) fn titled_meetings_without_project(&self) -> Result<Vec<(String, String, String)>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id, title, started_at FROM meetings WHERE project_id IS NULL AND title IS NOT NULL \
                 AND status NOT IN ('planned', 'live') \
                 AND COALESCE(title_source, '') IN ('user', 'calendar', 'call_window') \
                 ORDER BY started_at DESC LIMIT 2000",
            )?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect()
        })
    }

    /// Recent meetings in a non-archived project, planned ones included:
    /// (id, title, call_app, started_at, project_id, planned), newest first. Used to suggest the
    /// project of a new meeting.
    #[expect(clippy::type_complexity, reason = "one row of a private query, read once by the caller")]
    pub(crate) fn recent_project_meetings(&self) -> Result<Vec<(String, Option<String>, Option<String>, String, i64, bool)>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT m.id, m.title, m.call_app, m.started_at, m.project_id, m.status = 'planned' FROM meetings m \
                 JOIN projects p ON p.id = m.project_id WHERE p.archived = 0 \
                 ORDER BY m.started_at DESC LIMIT 500",
            )?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?;
            rows.collect()
        })
    }

    /// Open actions of the project's meetings held before `meeting_id`, newest meeting first
    /// (30 at most): (id, owner, text, due, meeting start).
    pub(crate) fn open_actions_before(&self, project_id: i64, meeting_id: &str) -> Result<Vec<crate::prompts::CarriedAction>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT a.id, a.owner, a.text, a.due, m.started_at FROM actions a JOIN meetings m ON m.id = a.meeting_id \
                 WHERE m.project_id = ?1 AND a.status = 'open' AND m.id <> ?2 \
                   AND m.started_at < (SELECT started_at FROM meetings WHERE id = ?2) \
                 ORDER BY m.started_at DESC, a.id LIMIT 30",
            )?;
            let rows = st.query_map(params![project_id, meeting_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
            rows.collect()
        })
    }

    /// Report of the project's latest meeting held before `meeting_id`, if any.
    pub(crate) fn previous_project_report(&self, project_id: i64, meeting_id: &str) -> Result<Option<String>> {
        self.with(|c| {
            c.query_row(
                "SELECT r.markdown FROM reports r JOIN meetings m ON m.id = r.meeting_id \
                 WHERE m.project_id = ?1 AND m.id <> ?2 AND m.confidential = 0 \
                   AND m.started_at < (SELECT started_at FROM meetings WHERE id = ?2) \
                 ORDER BY m.started_at DESC LIMIT 1",
                params![project_id, meeting_id],
                |r| r.get(0),
            )
            .optional()
        })
    }

    /// Current report of each of a project's meetings, newest meeting first.
    pub fn project_reports(&self, id: i64) -> Result<Vec<ProjectReport>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT m.id, m.title, m.started_at, COALESCE(r.version, 1), COALESCE(r.generated_at, ''), COALESCE(r.markdown, '') \
                 FROM reports r JOIN meetings m ON m.id = r.meeting_id \
                 WHERE m.project_id=?1 AND m.confidential = 0 ORDER BY m.started_at DESC",
            )?;
            let rows = st.query_map([id], |r| {
                Ok(ProjectReport {
                    meeting_id: r.get(0)?,
                    title: r.get(1)?,
                    started_at: r.get(2)?,
                    version: r.get(3)?,
                    generated_at: r.get(4)?,
                    markdown: r.get(5)?,
                })
            })?;
            rows.collect()
        })
    }

    /// Last meeting of the project that took place before `before` (not planned, not live, not
    /// confidential), other than `exclude`.
    pub(crate) fn last_project_meeting(&self, project_id: i64, before: &str, exclude: Option<&str>) -> Result<Option<BriefMeeting>> {
        self.with(|c| {
            c.query_row(
                "SELECT id, title, started_at FROM meetings \
                 WHERE project_id = ?1 AND status NOT IN ('planned', 'live') AND confidential = 0 \
                   AND started_at < ?2 AND (?3 IS NULL OR id <> ?3) \
                 ORDER BY started_at DESC LIMIT 1",
                params![project_id, before, exclude],
                |r| Ok(BriefMeeting { id: r.get(0)?, title: r.get(1)?, started_at: r.get(2)? }),
            )
            .optional()
        })
    }

    /// Every report of the project's meetings, confidential ones included (a local export for
    /// the user, never sent anywhere), oldest first: (title, start, markdown).
    pub(crate) fn project_reports_for_export(&self, id: i64) -> Result<Vec<(Option<String>, String, String)>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT m.title, m.started_at, COALESCE(r.markdown, '') FROM reports r JOIN meetings m ON m.id = r.meeting_id \
                 WHERE m.project_id = ?1 ORDER BY m.started_at",
            )?;
            let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect()
        })
    }

    /// Merge: the documents of the base context, the history questions and the calendar series of
    /// `from` go to `into`.
    pub(crate) fn move_project_data(&self, from: i64, into: i64) -> Result<()> {
        self.tx(|t| {
            t.execute("UPDATE project_files SET project_id=?2 WHERE project_id=?1", params![from, into])?;
            t.execute("UPDATE requests SET project_id=?2 WHERE project_id=?1", params![from, into])?;
            t.execute("UPDATE project_series SET project_id=?2 WHERE project_id=?1", params![from, into])?;
            Ok(())
        })
    }

    // ---------- Calendar series ----------

    /// Project a calendar series is linked to.
    pub(crate) fn series_project(&self, series: &str) -> Result<Option<i64>> {
        self.with(|c| c.query_row("SELECT project_id FROM project_series WHERE series=?1", [series], |r| r.get(0)).optional())
    }

    /// Links a calendar series to a project (moving it from another project if needed).
    pub(crate) fn link_series(&self, series: &str, project_id: i64, title: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO project_series (series, project_id, title, added_at) VALUES (?1,?2,?3,?4) \
                 ON CONFLICT(series) DO UPDATE SET project_id=excluded.project_id, title=excluded.title",
                params![series, project_id, title, now_iso()],
            )
        })?;
        Ok(())
    }

    /// `false` when the series was not linked.
    pub(crate) fn unlink_series(&self, series: &str) -> Result<bool> {
        Ok(self.with(|c| c.execute("DELETE FROM project_series WHERE series=?1", [series]))? > 0)
    }

    /// Calendar series linked to a project, oldest link first.
    pub(crate) fn project_series(&self, project_id: i64) -> Result<Vec<ProjectSeries>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT series, title FROM project_series WHERE project_id=?1 ORDER BY added_at, series")?;
            let rows = st.query_map([project_id], |r| Ok(ProjectSeries { series: r.get(0)?, title: r.get(1)? }))?;
            rows.collect()
        })
    }

    /// Meetings of a calendar series that have no project yet.
    pub(crate) fn series_meetings_without_project(&self, series: &str) -> Result<Vec<String>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT m.id FROM meetings m JOIN meeting_context x ON x.meeting_id = m.id \
                 WHERE x.event_series=?1 AND m.project_id IS NULL ORDER BY m.started_at",
            )?;
            let rows = st.query_map([series], |r| r.get(0))?;
            rows.collect()
        })
    }

    // ---------- Status ----------

    /// The project's status, `stale` when a summary of one of its non-confidential meetings was
    /// written after it.
    pub fn project_status(&self, id: i64) -> Result<Option<ProjectStatus>> {
        self.with(|c| {
            c.query_row(
                "SELECT s.markdown, s.updated_at, s.context_proposal, \
                   EXISTS (SELECT 1 FROM reports r JOIN meetings m ON m.id = r.meeting_id \
                           WHERE m.project_id = s.project_id AND m.confidential = 0 AND r.generated_at > s.updated_at) \
                 FROM project_status s WHERE s.project_id = ?1",
                [id],
                |r| {
                    Ok(ProjectStatus {
                        markdown: r.get(0)?,
                        updated_at: r.get(1)?,
                        context_proposal: r.get(2)?,
                        stale: r.get::<_, i64>(3)? != 0,
                    })
                },
            )
            .optional()
        })
    }

    /// Saves the status written by the agent and its base context proposal (replacing an older one).
    pub(crate) fn save_project_status(&self, id: i64, markdown: &str, proposal: Option<&str>) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO project_status (project_id, markdown, updated_at, context_proposal) VALUES (?1,?2,?3,?4) \
                 ON CONFLICT(project_id) DO UPDATE SET markdown=excluded.markdown, updated_at=excluded.updated_at, \
                 context_proposal=excluded.context_proposal",
                params![id, markdown, now_iso(), proposal],
            )
        })?;
        Ok(())
    }

    pub(crate) fn clear_context_proposal(&self, id: i64) -> Result<()> {
        self.with(|c| c.execute("UPDATE project_status SET context_proposal=NULL WHERE project_id=?1", [id]))?;
        Ok(())
    }

    // ---------- Documents of the base context ----------

    pub fn project_files(&self, project_id: i64) -> Result<Vec<ProjectFile>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id, project_id, name, kind, size, length(text), truncated, added_at FROM project_files \
                 WHERE project_id=?1 ORDER BY id",
            )?;
            let rows = st.query_map([project_id], |r| {
                Ok(ProjectFile {
                    id: r.get(0)?,
                    project_id: r.get(1)?,
                    name: r.get(2)?,
                    kind: r.get(3)?,
                    size: r.get(4)?,
                    chars: r.get(5)?,
                    truncated: b(r.get(6)?),
                    added_at: r.get(7)?,
                })
            })?;
            rows.collect()
        })
    }

    pub(crate) fn add_project_file(&self, project_id: i64, name: &str, kind: &str, size: i64, text: &str, truncated: bool) -> Result<i64> {
        self.with(|c| {
            c.execute(
                "INSERT INTO project_files (project_id, name, kind, size, text, truncated, added_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![project_id, name, kind, size, text, truncated as i64, now_iso()],
            )?;
            c.execute("UPDATE projects SET updated_at=?2 WHERE id=?1", params![project_id, now_iso()])?;
            Ok(c.last_insert_rowid())
        })
    }

    /// Deletes a document; returns its project's id.
    pub(crate) fn delete_project_file(&self, id: i64) -> Result<Option<i64>> {
        self.tx(|t| {
            let pid: Option<i64> = t.query_row("SELECT project_id FROM project_files WHERE id=?1", [id], |r| r.get(0)).optional()?;
            t.execute("DELETE FROM project_files WHERE id=?1", [id])?;
            if let Some(pid) = pid {
                t.execute("UPDATE projects SET updated_at=?2 WHERE id=?1", params![pid, now_iso()])?;
            }
            Ok(pid)
        })
    }

    /// Text of a project's documents: (name, text, truncated).
    pub(crate) fn project_texts(&self, project_id: i64) -> Result<Vec<(String, String, bool)>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT name, text, truncated FROM project_files WHERE project_id=?1 ORDER BY id")?;
            let rows = st.query_map([project_id], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)))?;
            rows.collect()
        })
    }
}
