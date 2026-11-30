//! Reports, references, decisions, actions and drafts.

use super::Db;
use super::rows::{action_row, b, report_row};
use crate::model::*;
use crate::now_iso;
use anyhow::Result;
use rusqlite::{OptionalExtension, params};

impl Db {
    // ---------------------------------------------------------------- comptes rendus

    /// Enregistre une nouvelle version du compte rendu et renvoie son numéro.
    pub fn save_report(
        &self,
        meeting_id: &str,
        markdown: &str,
        provider: Option<&str>,
        model: Option<&str>,
        correlated: bool,
    ) -> Result<i64> {
        let now = now_iso();
        self.tx(|t| {
            let version: i64 =
                t.query_row("SELECT COALESCE(MAX(version),0)+1 FROM report_versions WHERE meeting_id=?1", [meeting_id], |r| r.get(0))?;
            t.execute(
                "INSERT INTO report_versions (meeting_id, version, markdown, generated_at, provider, model, correlated) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![meeting_id, version, markdown, now, provider, model, correlated as i64],
            )?;
            t.execute(
                "INSERT INTO reports (meeting_id, markdown, generated_at, provider, model, correlated, version) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7) \
                 ON CONFLICT(meeting_id) DO UPDATE SET markdown=excluded.markdown, generated_at=excluded.generated_at, \
                 provider=excluded.provider, model=excluded.model, correlated=excluded.correlated, version=excluded.version",
                params![meeting_id, markdown, now, provider, model, correlated as i64, version],
            )?;
            Ok(version)
        })
    }

    pub fn get_report(&self, meeting_id: &str) -> Result<Option<Report>> {
        self.with(|c| {
            c.query_row(
                "SELECT meeting_id, markdown, generated_at, provider, model, correlated, version FROM reports WHERE meeting_id=?1",
                [meeting_id],
                report_row,
            )
            .optional()
        })
    }

    pub fn get_report_version(&self, meeting_id: &str, version: i64) -> Result<Option<Report>> {
        self.with(|c| {
            c.query_row(
                "SELECT meeting_id, markdown, generated_at, provider, model, correlated, version \
                 FROM report_versions WHERE meeting_id=?1 AND version=?2",
                params![meeting_id, version],
                report_row,
            )
            .optional()
        })
    }

    pub(crate) fn report_versions(&self, meeting_id: &str) -> Result<Vec<ReportVersion>> {
        self.with(|c| {
            let mut st =
                c.prepare("SELECT version, generated_at, correlated FROM report_versions WHERE meeting_id=?1 ORDER BY version DESC")?;
            let rows = st.query_map([meeting_id], |r| {
                Ok(ReportVersion {
                    version: r.get(0)?,
                    generated_at: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    correlated: b(r.get(2)?),
                })
            })?;
            rows.collect()
        })
    }

    pub(crate) fn replace_refs(&self, meeting_id: &str, refs: &[ReportRef]) -> Result<()> {
        self.tx(|t| {
            t.execute("DELETE FROM report_refs WHERE meeting_id=?1", [meeting_id])?;
            for r in refs {
                t.execute(
                    "INSERT INTO report_refs (meeting_id, kind, ref, title, url, verified, note) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                    params![meeting_id, r.kind, r.reference, r.title, r.url, r.verified as i64, r.note],
                )?;
            }
            Ok(())
        })
    }

    pub fn refs(&self, meeting_id: &str) -> Result<Vec<ReportRef>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT id, kind, ref, title, url, verified, note FROM report_refs WHERE meeting_id=?1 ORDER BY id")?;
            let rows = st.query_map([meeting_id], |r| {
                Ok(ReportRef {
                    id: r.get(0)?,
                    kind: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    reference: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    title: r.get(3)?,
                    url: r.get(4)?,
                    verified: b(r.get::<_, Option<i64>>(5)?.unwrap_or(0)),
                    note: r.get(6)?,
                })
            })?;
            rows.collect()
        })
    }

    // ---------------------------------------------------------------- décisions et actions

    /// Remplace décisions et actions d'une réunion en conservant l'état « fait »
    /// des actions dont le texte n'a pas changé.
    pub fn replace_decisions_actions(
        &self,
        meeting_id: &str,
        decisions: &[String],
        actions: &[(Option<String>, String, Option<String>)],
    ) -> Result<()> {
        let now = now_iso();
        self.tx(|t| {
            let done: Vec<String> = {
                let mut st = t.prepare("SELECT text FROM actions WHERE meeting_id=?1 AND status='done'")?;
                let rows = st.query_map([meeting_id], |r| r.get::<_, String>(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            t.execute("DELETE FROM decisions WHERE meeting_id=?1", [meeting_id])?;
            t.execute("DELETE FROM actions WHERE meeting_id=?1", [meeting_id])?;
            for d in decisions {
                t.execute("INSERT INTO decisions (meeting_id, text, created_at) VALUES (?1,?2,?3)", params![meeting_id, d, now])?;
            }
            for (owner, text, due) in actions {
                let status = if done.iter().any(|d| d == text) { "done" } else { "open" };
                t.execute(
                    "INSERT INTO actions (meeting_id, owner, text, due, status) VALUES (?1,?2,?3,?4,?5)",
                    params![meeting_id, owner, text, due, status],
                )?;
            }
            Ok(())
        })
    }

    pub(crate) fn add_action(&self, meeting_id: &str, owner: Option<&str>, text: &str, due: Option<&str>) -> Result<i64> {
        self.with(|c| {
            c.execute(
                "INSERT INTO actions (meeting_id, owner, text, due, status) VALUES (?1,?2,?3,?4,'open')",
                params![meeting_id, owner, text, due],
            )?;
            Ok(c.last_insert_rowid())
        })
    }

    pub fn decisions(&self, meeting_id: &str) -> Result<Vec<Decision>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id, meeting_id, text, created_at, replaced_in, replaced_by FROM decisions WHERE meeting_id=?1 ORDER BY id",
            )?;
            let rows = st.query_map([meeting_id], |r| {
                Ok(Decision {
                    id: r.get(0)?,
                    meeting_id: r.get(1)?,
                    text: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    created_at: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    replaced_in: r.get(4)?,
                    replaced_by: r.get::<_, Option<String>>(4)?.and(r.get(5)?),
                })
            })?;
            rows.collect()
        })
    }

    /// Decisions since a date, of one project's meetings when `project_id` is given.
    pub fn list_decisions(&self, since: Option<&str>, project_id: Option<i64>) -> Result<Vec<Decision>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT d.id, d.meeting_id, d.text, m.started_at, d.replaced_in, d.replaced_by FROM decisions d JOIN meetings m ON m.id=d.meeting_id \
                 WHERE (?1 IS NULL OR m.started_at >= ?1) AND (?2 IS NULL OR m.project_id = ?2) \
                 ORDER BY m.started_at DESC, d.id",
            )?;
            let rows = st.query_map(params![since, project_id], |r| {
                Ok(Decision {
                    id: r.get(0)?,
                    meeting_id: r.get(1)?,
                    text: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    created_at: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    replaced_in: r.get(4)?,
                    replaced_by: r.get::<_, Option<String>>(4)?.and(r.get(5)?),
                })
            })?;
            rows.collect()
        })
    }

    /// Standing decisions of the project's earlier meetings (not replaced, not confidential),
    /// most recent first: (id, text, meeting start).
    pub(crate) fn standing_decisions_before(&self, project_id: i64, meeting_id: &str) -> Result<Vec<(i64, String, String)>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT d.id, d.text, m.started_at FROM decisions d JOIN meetings m ON m.id = d.meeting_id \
                 WHERE m.project_id = ?1 AND m.id <> ?2 AND m.confidential = 0 AND d.replaced_in IS NULL \
                   AND COALESCE(d.text, '') <> '' \
                   AND m.started_at < (SELECT started_at FROM meetings WHERE id = ?2) \
                 ORDER BY m.started_at DESC, d.id LIMIT 30",
            )?;
            let rows = st.query_map(params![project_id, meeting_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect()
        })
    }

    /// Marks the decisions a meeting replaced, after first restoring those it had marked (its
    /// summary is being written again). `replaced`: (decision id, text of the new decision).
    pub(crate) fn set_replaced_decisions(&self, meeting_id: &str, replaced: &[(i64, String)]) -> Result<()> {
        let now = now_iso();
        self.tx(|t| {
            t.execute("UPDATE decisions SET replaced_in=NULL, replaced_by=NULL, replaced_at=NULL WHERE replaced_in=?1", [meeting_id])?;
            for (id, by) in replaced {
                t.execute(
                    "UPDATE decisions SET replaced_in=?2, replaced_by=?3, replaced_at=?4 WHERE id=?1 AND meeting_id<>?2",
                    params![id, meeting_id, by, now],
                )?;
            }
            Ok(())
        })
    }

    /// The decision stands again (the user says it was not replaced). `false` if it does not exist.
    pub(crate) fn restore_decision(&self, id: i64) -> Result<bool> {
        let n = self.with(|c| c.execute("UPDATE decisions SET replaced_in=NULL, replaced_by=NULL, replaced_at=NULL WHERE id=?1", [id]))?;
        Ok(n > 0)
    }

    pub fn actions(&self, meeting_id: &str) -> Result<Vec<Action>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id, meeting_id, owner, text, due, status, check_status, check_evidence, check_url, checked_at \
                 FROM actions WHERE meeting_id=?1 ORDER BY id",
            )?;
            let rows = st.query_map([meeting_id], action_row)?;
            rows.collect()
        })
    }

    pub fn list_actions(&self, f: &ActionFilter) -> Result<Vec<Action>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT a.id, a.meeting_id, a.owner, a.text, a.due, a.status, a.check_status, a.check_evidence, a.check_url, a.checked_at, \
                 m.title, m.started_at \
                 FROM actions a JOIN meetings m ON m.id=a.meeting_id \
                 WHERE (?1 IS NULL OR a.status=?1) \
                   AND (?2 IS NULL OR a.owner LIKE '%' || ?2 || '%') \
                   AND (?3 IS NULL OR m.started_at >= ?3) \
                   AND (?4 IS NULL OR substr(m.started_at,1,10) <= ?4) \
                   AND (?5 IS NULL OR m.project_id = ?5) \
                 ORDER BY a.status='done', m.started_at DESC, a.id",
            )?;
            let rows = st.query_map(params![f.status, f.owner, f.from, f.to, f.project_id], |r| {
                let mut a = action_row(r)?;
                a.meeting_title = r.get(10)?;
                a.meeting_started_at = r.get(11)?;
                Ok(a)
            })?;
            rows.collect()
        })
    }

    /// An action restated in a later meeting keeps its row; a due date given again replaces
    /// the old one.
    pub(crate) fn refresh_action_due(&self, id: i64, due: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE actions SET due=?2 WHERE id=?1 AND status='open'", params![id, due]))?;
        Ok(())
    }

    /// Stores the agent's check of an action (status, evidence, link), or clears it (`None`).
    /// `false` when the action does not exist.
    pub(crate) fn set_action_check(&self, id: i64, check: Option<(&str, &str, Option<&str>)>) -> Result<bool> {
        let (status, evidence, url, at) = match check {
            Some((s, e, u)) => (Some(s), Some(e), u, Some(now_iso())),
            None => (None, None, None, None),
        };
        let n = self.with(|c| {
            c.execute(
                "UPDATE actions SET check_status=?2, check_evidence=?3, check_url=?4, checked_at=?5 WHERE id=?1",
                params![id, status, evidence, url, at],
            )
        })?;
        Ok(n > 0)
    }

    pub fn set_action_status(&self, id: i64, status: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE actions SET status=?2 WHERE id=?1", params![id, status]))?;
        Ok(())
    }

    // ---------------------------------------------------------------- brouillons

    pub(crate) fn add_draft(&self, meeting_id: &str, kind: &str, target: Option<&str>, body: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO drafts (meeting_id, kind, target, body, created_at) VALUES (?1,?2,?3,?4,?5)",
                params![meeting_id, kind, target, body, now_iso()],
            )
        })?;
        Ok(())
    }

    pub(crate) fn clear_drafts(&self, meeting_id: &str) -> Result<()> {
        self.with(|c| c.execute("DELETE FROM drafts WHERE meeting_id=?1", [meeting_id]))?;
        Ok(())
    }

    pub(crate) fn drafts(&self, meeting_id: &str) -> Result<Vec<Draft>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT id, kind, target, body, created_at FROM drafts WHERE meeting_id=?1 ORDER BY id")?;
            let rows = st.query_map([meeting_id], |r| {
                Ok(Draft {
                    id: r.get(0)?,
                    kind: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    target: r.get(2)?,
                    body: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    created_at: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                })
            })?;
            rows.collect()
        })
    }

    pub fn meeting_detail(&self, id: &str) -> Result<Option<MeetingDetail>> {
        let Some(meeting) = self.get_meeting(id)? else { return Ok(None) };
        Ok(Some(MeetingDetail {
            speakers: self.speakers(id)?,
            notes: self.notes(id)?,
            requests: self.requests(id)?,
            report: self.get_report(id)?,
            report_versions: self.report_versions(id)?,
            refs: self.refs(id)?,
            decisions: self.decisions(id)?,
            actions: self.actions(id)?,
            drafts: self.drafts(id)?,
            meeting,
        }))
    }
}
