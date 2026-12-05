//! Projects: meetings grouped by hand, their base context and documents.

use super::Db;
use super::rows::b;
use crate::model::{BriefMeeting, Project, ProjectFile, ProjectReport, ProjectSeries, ProjectSettings, ProjectStatus, ProjectSummary};
use crate::now_iso;
use anyhow::{Context, Result, bail};
use rusqlite::{OptionalExtension, Row, params};

const PROJECT_COLS: &str = "p.id, p.name, p.context, p.template, p.archived, p.created_at, p.updated_at, p.language, \
     p.repo_ids, p.connectors, p.correlation, p.confidential, p.retention_days, p.agent";

/// JSON column: a value that cannot be read is an error, never the absent value (which means
/// "everything the settings allow" for repositories and connectors).
fn json_col<T: serde::de::DeserializeOwned>(r: &Row<'_>, idx: usize) -> rusqlite::Result<Option<T>> {
    let Some(json) = r.get::<_, Option<String>>(idx)? else { return Ok(None) };
    let project = r.get(0)?;
    serde_json::from_str(&json).map(Some).map_err(|cause| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(UnreadableSettings { project, cause }))
    })
}

/// Stored settings of a project that cannot be decoded.
#[derive(Debug)]
struct UnreadableSettings {
    project: i64,
    cause: serde_json::Error,
}

impl std::fmt::Display for UnreadableSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "project {}: {}", self.project, self.cause)
    }
}

impl std::error::Error for UnreadableSettings {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.cause)
    }
}

/// Says which project cannot be read.
fn name_unreadable(e: anyhow::Error) -> anyhow::Error {
    let project = match e.downcast_ref::<rusqlite::Error>() {
        Some(rusqlite::Error::FromSqlConversionFailure(_, _, cause)) => cause.downcast_ref::<UnreadableSettings>().map(|u| u.project),
        _ => None,
    };
    match project {
        Some(id) => e.context(format!("réglages du projet {id} illisibles")),
        None => e,
    }
}

/// JSON columns of a project's settings.
pub(super) struct SettingsJson {
    pub repo_ids: Option<String>,
    pub connectors: Option<String>,
    pub agent: Option<String>,
}

impl SettingsJson {
    pub(super) fn new(s: &ProjectSettings) -> serde_json::Result<SettingsJson> {
        Ok(SettingsJson {
            repo_ids: s.repo_ids.as_ref().map(serde_json::to_string).transpose()?,
            connectors: s.connectors.as_ref().map(serde_json::to_string).transpose()?,
            agent: s.agent.as_ref().map(serde_json::to_string).transpose()?,
        })
    }
}

/// A project created with everything it needs (imported template).
#[derive(Debug)]
pub(crate) struct NewProject<'a> {
    pub name: &'a str,
    pub context: &'a str,
    pub template: Option<&'a str>,
    pub language: Option<&'a str>,
    pub settings: &'a ProjectSettings,
}

/// Finished meeting whose title was given (by the user, the calendar or the call window), without a
/// project.
#[derive(Debug)]
pub(crate) struct TitledMeeting {
    pub id: String,
    pub title: String,
    pub started_at: String,
}

/// Meeting of a project, as compared with a new meeting to suggest its project.
#[derive(Debug)]
pub(crate) struct RecentProjectMeeting {
    pub id: String,
    pub title: Option<String>,
    pub call_app: Option<String>,
    pub started_at: String,
    pub project_id: i64,
    pub planned: bool,
}

/// Open action of an earlier meeting of the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CarriedAction {
    pub id: i64,
    pub owner: Option<String>,
    pub text: String,
    pub due: Option<String>,
    pub meeting_start: String,
}

/// Summary in the Markdown export of a project.
#[derive(Debug)]
pub(crate) struct ExportedReport {
    pub title: Option<String>,
    pub started_at: String,
    pub markdown: String,
}

/// What a project status is about to be written from: the project's source revision, and the
/// summaries as `<count>:<sum of versions>`. Between two revisions, a summary written, rewritten
/// or joining the project only makes the second one grow, so a different value means a summary
/// the status has not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StatusInputs {
    pub source_rev: i64,
    pub reports: String,
}

/// `<count>:<sum of versions>` of the summaries of the project `p.id`'s readable meetings.
const REPORT_INPUTS: &str = "(SELECT COUNT(*) || ':' || COALESCE(SUM(COALESCE(r.version, 1)), 0) \
     FROM reports r JOIN meetings m ON m.id = r.meeting_id WHERE m.project_id = p.id AND m.confidential = 0)";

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
        repo_ids: json_col(r, 8)?,
        connectors: json_col(r, 9)?,
        correlation: r.get(10)?,
        confidential: b(r.get(11)?),
        retention_days: r.get(12)?,
        agent: json_col(r, 13)?,
    })
}

impl Db {
    pub(crate) fn insert_project(&self, name: &str) -> Result<i64> {
        self.with(|c| {
            c.execute("INSERT INTO projects (name, created_at, updated_at) VALUES (?1,?2,?2)", params![name, now_iso()])?;
            Ok(c.last_insert_rowid())
        })
    }

    /// Creates a project with its context, format, language and settings, all at once.
    pub(crate) fn insert_project_with(&self, p: &NewProject<'_>) -> Result<i64> {
        let json = SettingsJson::new(p.settings)?;
        self.with(|c| insert_project(c, p, &json))
    }
}

/// [`Db::insert_project_with`] on a connection (a transaction that writes more with it); `json`:
/// the JSON columns of `p.settings`.
pub(super) fn insert_project(c: &rusqlite::Connection, p: &NewProject<'_>, json: &SettingsJson) -> rusqlite::Result<i64> {
    let s = p.settings;
    c.execute(
        "INSERT INTO projects (name, context, template, language, repo_ids, connectors, correlation, confidential, \
         retention_days, agent, created_at, updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11)",
        params![
            p.name,
            p.context,
            p.template,
            p.language,
            json.repo_ids,
            json.connectors,
            s.correlation,
            s.confidential,
            s.retention_days,
            json.agent,
            now_iso()
        ],
    )?;
    Ok(c.last_insert_rowid())
}

impl Db {
    pub fn get_project(&self, id: i64) -> Result<Option<Project>> {
        self.with(|c| c.query_row(&format!("SELECT {PROJECT_COLS} FROM projects p WHERE p.id=?1"), [id], project_row).optional())
            .map_err(name_unreadable)
    }

    /// The project exists and is not confidential. Reads nothing else: settings that cannot be decoded
    /// make no difference.
    pub fn is_public_project(&self, id: i64) -> Result<bool> {
        self.with(|c| c.query_row("SELECT EXISTS (SELECT 1 FROM projects WHERE id=?1 AND confidential=0)", [id], |r| r.get(0)))
    }

    /// Projects with their counters, most recently used first (archived ones only on request). A
    /// planned meeting does not count as a use: the order follows `last_meeting_at`.
    pub fn list_projects(&self, include_archived: bool) -> Result<Vec<ProjectSummary>> {
        self.list_projects_where(include_archived, true)
    }

    /// [`Db::list_projects`] for third-party tools: no confidential project, and counters, dates
    /// and order that do not depend on confidential meetings.
    pub fn list_public_projects(&self, include_archived: bool) -> Result<Vec<ProjectSummary>> {
        self.list_projects_where(include_archived, false)
    }

    fn list_projects_where(&self, include_archived: bool, include_confidential: bool) -> Result<Vec<ProjectSummary>> {
        self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {PROJECT_COLS}, \
                   (SELECT COUNT(*) FROM meetings m WHERE m.project_id=p.id AND m.status <> 'planned' AND (?2 OR m.confidential=0)), \
                   (SELECT COUNT(*) FROM actions a JOIN meetings m ON m.id=a.meeting_id \
                     WHERE m.project_id=p.id AND a.status='open' AND (?2 OR m.confidential=0)), \
                   (SELECT m.started_at FROM meetings m \
                     WHERE m.project_id=p.id AND m.status <> 'planned' AND (?2 OR m.confidential=0) \
                     ORDER BY unixepoch(m.started_at) DESC LIMIT 1), \
                   (SELECT m.started_at FROM meetings m \
                     WHERE m.project_id=p.id AND m.status = 'planned' AND (?2 OR m.confidential=0) \
                     ORDER BY unixepoch(m.started_at) LIMIT 1) \
                 FROM projects p WHERE (?1 OR p.archived = 0) AND (?2 OR p.confidential = 0) \
                 ORDER BY p.archived, COALESCE((SELECT MAX(unixepoch(m.started_at)) FROM meetings m \
                   WHERE m.project_id=p.id AND m.status <> 'planned' AND (?2 OR m.confidential=0)), \
                   unixepoch(p.created_at)) DESC, p.id DESC"
            ))?;
            let rows = st.query_map([include_archived, include_confidential], |r| {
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
        .map_err(name_unreadable)
    }

    /// `context`: `None` keeps the current one.
    pub(crate) fn update_project(
        &self,
        id: i64,
        name: &str,
        context: Option<&str>,
        template: Option<&str>,
        language: Option<&str>,
    ) -> Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE projects SET name=?2, context=COALESCE(?3, context), template=?4, language=?5, updated_at=?6 WHERE id=?1",
                params![id, name, context, template, language, now_iso()],
            )
        })?;
        Ok(())
    }

    /// Transcript retention (days) of the projects that set one. Nothing else is read: settings that
    /// cannot be decoded never hold back the deletions.
    pub(crate) fn project_retentions(&self) -> Result<Vec<(i64, i64)>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT id, retention_days FROM projects WHERE retention_days > 0 ORDER BY id")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect()
        })
    }

    /// Deletes the transcripts of a project's meetings started before `before`.
    pub(crate) fn purge_project_transcripts_before(&self, id: i64, before: &str) -> Result<usize> {
        self.with(|c| {
            c.execute(
                "DELETE FROM segments WHERE meeting_id IN (SELECT id FROM meetings WHERE project_id=?1 AND unixepoch(started_at) < unixepoch(?2))",
                params![id, before],
            )
        })
    }

    pub(crate) fn set_project_archived(&self, id: i64, on: bool) -> Result<()> {
        self.with(|c| c.execute("UPDATE projects SET archived=?2, updated_at=?3 WHERE id=?1", params![id, on as i64, now_iso()]))?;
        Ok(())
    }

    /// Ids of a project's meetings, planned ones included.
    pub(crate) fn project_meeting_ids(&self, id: i64) -> Result<Vec<String>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT id FROM meetings WHERE project_id=?1 ORDER BY unixepoch(started_at)")?;
            let rows = st.query_map([id], |r| r.get(0))?;
            rows.collect()
        })
    }

    /// Whether one of the project's meetings is being listened to (status `live`).
    pub(crate) fn project_has_live_meeting(&self, id: i64) -> Result<bool> {
        self.with(|c| c.query_row("SELECT EXISTS (SELECT 1 FROM meetings WHERE project_id=?1 AND status='live')", [id], |r| r.get(0)))
    }

    /// Finished meetings without a project whose title was given, not inferred, newest first.
    pub(crate) fn titled_meetings_without_project(&self) -> Result<Vec<TitledMeeting>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id, title, started_at FROM meetings WHERE project_id IS NULL AND title IS NOT NULL \
                 AND status NOT IN ('planned', 'live') \
                 AND COALESCE(title_source, '') IN ('user', 'calendar', 'call_window') \
                 ORDER BY unixepoch(started_at) DESC LIMIT 2000",
            )?;
            let rows = st.query_map([], |r| Ok(TitledMeeting { id: r.get(0)?, title: r.get(1)?, started_at: r.get(2)? }))?;
            rows.collect()
        })
    }

    /// Recent meetings in a non-archived project, planned ones included, newest first. Used to suggest
    /// the project of a new meeting.
    pub(crate) fn recent_project_meetings(&self) -> Result<Vec<RecentProjectMeeting>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT m.id, m.title, m.call_app, m.started_at, m.project_id, m.status = 'planned' FROM meetings m \
                 JOIN projects p ON p.id = m.project_id WHERE p.archived = 0 \
                 ORDER BY unixepoch(m.started_at) DESC LIMIT 500",
            )?;
            let rows = st.query_map([], |r| {
                Ok(RecentProjectMeeting {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    call_app: r.get(2)?,
                    started_at: r.get(3)?,
                    project_id: r.get(4)?,
                    planned: r.get(5)?,
                })
            })?;
            rows.collect()
        })
    }

    /// Open actions of the project's non-confidential meetings held before `meeting_id`, newest
    /// meeting first (30 at most).
    pub(crate) fn open_actions_before(&self, project_id: i64, meeting_id: &str) -> Result<Vec<CarriedAction>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT a.id, a.owner, a.text, a.due, m.started_at FROM actions a JOIN meetings m ON m.id = a.meeting_id \
                 WHERE m.project_id = ?1 AND a.status = 'open' AND m.id <> ?2 AND m.confidential = 0 \
                   AND unixepoch(m.started_at) < (SELECT unixepoch(started_at) FROM meetings WHERE id = ?2) \
                 ORDER BY unixepoch(m.started_at) DESC, a.id LIMIT 30",
            )?;
            let rows = st.query_map(params![project_id, meeting_id], |r| {
                Ok(CarriedAction { id: r.get(0)?, owner: r.get(1)?, text: r.get(2)?, due: r.get(3)?, meeting_start: r.get(4)? })
            })?;
            rows.collect()
        })
    }

    /// Report of the project's latest meeting held before `meeting_id`, if any.
    pub(crate) fn previous_project_report(&self, project_id: i64, meeting_id: &str) -> Result<Option<String>> {
        self.with(|c| {
            c.query_row(
                "SELECT r.markdown FROM reports r JOIN meetings m ON m.id = r.meeting_id \
                 WHERE m.project_id = ?1 AND m.id <> ?2 AND m.confidential = 0 \
                   AND unixepoch(m.started_at) < (SELECT unixepoch(started_at) FROM meetings WHERE id = ?2) \
                 ORDER BY unixepoch(m.started_at) DESC LIMIT 1",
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
                 WHERE m.project_id=?1 AND m.confidential = 0 ORDER BY unixepoch(m.started_at) DESC",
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
                   AND unixepoch(started_at) < unixepoch(?2) AND (?3 IS NULL OR id <> ?3) \
                 ORDER BY unixepoch(started_at) DESC LIMIT 1",
                params![project_id, before, exclude],
                |r| Ok(BriefMeeting { id: r.get(0)?, title: r.get(1)?, started_at: r.get(2)? }),
            )
            .optional()
        })
    }

    /// Every report of the project's meetings but the confidential ones (the export is made to be
    /// shared), oldest first.
    pub(crate) fn project_reports_for_export(&self, id: i64) -> Result<Vec<ExportedReport>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT m.title, m.started_at, COALESCE(r.markdown, '') FROM reports r JOIN meetings m ON m.id = r.meeting_id \
                 WHERE m.project_id = ?1 AND m.confidential = 0 ORDER BY unixepoch(m.started_at)",
            )?;
            let rows = st.query_map([id], |r| Ok(ExportedReport { title: r.get(0)?, started_at: r.get(1)?, markdown: r.get(2)? }))?;
            rows.collect()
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
                 WHERE x.event_series=?1 AND m.project_id IS NULL ORDER BY unixepoch(m.started_at)",
            )?;
            let rows = st.query_map([series], |r| r.get(0))?;
            rows.collect()
        })
    }

    // ---------- Status ----------

    /// The project's status (`None` while there is nothing to show), `stale` when a summary of one
    /// of its non-confidential meetings was written after what the status was written from.
    pub fn project_status(&self, id: i64) -> Result<Option<ProjectStatus>> {
        self.with(|c| {
            c.query_row(
                &format!(
                    "SELECT s.markdown, s.updated_at, s.context_proposal, \
                       COALESCE(s.inputs <> {REPORT_INPUTS}, 0) \
                       OR EXISTS (SELECT 1 FROM reports r JOIN meetings m ON m.id = r.meeting_id \
                                  WHERE m.project_id = s.project_id AND m.confidential = 0 AND unixepoch(r.generated_at) > unixepoch(s.updated_at)) \
                     FROM project_status s JOIN projects p ON p.id = s.project_id \
                     WHERE s.project_id = ?1 AND trim(s.markdown) <> ''"
                ),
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

    /// The user asked for this project's status: it is kept up to date, even while there is
    /// nothing to show (a source was withdrawn and no summary was written since).
    pub(crate) fn follows_project_status(&self, id: i64) -> Result<bool> {
        self.with(|c| c.query_row("SELECT EXISTS (SELECT 1 FROM project_status WHERE project_id=?1)", [id], |r| r.get(0)))
    }

    /// A summary was written since the one the status was last written from.
    pub(crate) fn status_missed_a_report(&self, id: i64) -> Result<bool> {
        self.with(|c| {
            c.query_row(
                &format!(
                    "SELECT EXISTS (SELECT 1 FROM project_status s JOIN projects p ON p.id = s.project_id \
                     WHERE s.project_id=?1 AND s.inputs <> {REPORT_INPUTS})"
                ),
                [id],
                |r| r.get(0),
            )
        })
    }

    /// Revision of what the project's meetings may contribute (see `projects.source_rev`).
    pub(crate) fn project_source_rev(&self, id: i64) -> Result<Option<i64>> {
        self.with(|c| c.query_row("SELECT source_rev FROM projects WHERE id=?1", [id], |r| r.get(0)).optional())
    }

    /// To be read **before** what the status is written from: a change in between then makes the
    /// status stale, or refused.
    pub(crate) fn status_inputs(&self, id: i64) -> Result<Option<StatusInputs>> {
        self.with(|c| {
            c.query_row(&format!("SELECT p.source_rev, {REPORT_INPUTS} FROM projects p WHERE p.id=?1"), [id], |r| {
                Ok(StatusInputs { source_rev: r.get(0)?, reports: r.get(1)? })
            })
            .optional()
        })
    }

    /// Saves the status written by the agent from `inputs` and its base context proposal (replacing
    /// an older one). `false`, and nothing saved, when a source was withdrawn since, or the project
    /// is confidential or gone.
    pub(crate) fn save_project_status_from(&self, id: i64, inputs: &StatusInputs, markdown: &str, proposal: Option<&str>) -> Result<bool> {
        let n = self.with(|c| {
            c.execute(
                "INSERT INTO project_status (project_id, markdown, updated_at, context_proposal, inputs) \
                 SELECT id, ?2, ?3, ?4, ?5 FROM projects WHERE id=?1 AND confidential = 0 AND source_rev=?6 \
                 ON CONFLICT(project_id) DO UPDATE SET markdown=excluded.markdown, updated_at=excluded.updated_at, \
                 context_proposal=excluded.context_proposal, inputs=excluded.inputs",
                params![id, markdown, now_iso(), proposal, inputs.reports, inputs.source_rev],
            )
        })?;
        Ok(n > 0)
    }

    /// [`Db::save_project_status_from`] everything there is now.
    #[cfg(test)]
    pub(crate) fn save_project_status(&self, id: i64, markdown: &str, proposal: Option<&str>) -> Result<()> {
        let inputs = self.status_inputs(id)?.unwrap();
        assert!(self.save_project_status_from(id, &inputs, markdown, proposal)?);
        Ok(())
    }

    /// Replaces the base context with the proposal, which is then cleared, in one step. Refused
    /// without a proposal, or when it is no longer the `expected` one.
    pub(crate) fn accept_context_proposal(&self, id: i64, expected: Option<&str>) -> Result<()> {
        self.try_tx(|t| {
            let proposal: Option<String> =
                t.query_row("SELECT context_proposal FROM project_status WHERE project_id=?1", [id], |r| r.get(0)).optional()?.flatten();
            let proposal = proposal.context("aucune proposition de contexte")?;
            if expected.is_some_and(|e| e != proposal) {
                bail!("la proposition de contexte a changé : relisez-la avant de l'accepter");
            }
            let (context, _) = crate::context::cap(proposal.trim(), crate::context::MAX_CONTEXT_CHARS);
            t.execute("UPDATE projects SET context=?2, updated_at=?3 WHERE id=?1", params![id, context, now_iso()])?;
            t.execute("UPDATE project_status SET context_proposal=NULL WHERE project_id=?1", [id])?;
            Ok(())
        })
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
