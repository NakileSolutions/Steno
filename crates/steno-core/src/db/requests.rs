//! Agent requests.

use super::Db;
use super::rows::{REQUEST_COLS, request_row};
use crate::core::RunScope;
use crate::model::*;
use crate::now_iso;
use anyhow::Result;
use rusqlite::{OptionalExtension, params};

impl Db {
    // ---------------------------------------------------------------- demandes

    pub fn insert_request(&self, r: &Request) -> Result<()> {
        self.with(|c| {
            c.execute(
                &format!("INSERT INTO requests ({REQUEST_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)"),
                params![
                    r.id,
                    r.meeting_id,
                    r.created_at,
                    r.origin,
                    r.intent,
                    r.query,
                    r.context_seconds,
                    r.tier,
                    r.status,
                    r.started_at,
                    r.finished_at,
                    r.error,
                    r.summary,
                    r.answer_md,
                    serde_json::to_string(&r.tools_used).unwrap_or_else(|_| "[]".into()),
                    r.project_id
                ],
            )
        })?;
        Ok(())
    }

    pub fn get_request(&self, id: &str) -> Result<Option<Request>> {
        self.with(|c| c.query_row(&format!("SELECT {REQUEST_COLS} FROM requests WHERE id=?1"), [id], request_row).optional())
    }

    /// Marks a request as running. False if it is no longer queued or running (cancelled in
    /// the meantime): the caller must not run it.
    pub(crate) fn set_request_running(&self, id: &str) -> Result<bool> {
        self.with(|c| {
            c.execute(
                "UPDATE requests SET status='running', started_at=?2 WHERE id=?1 AND status IN ('queued','running')",
                params![id, now_iso()],
            )
        })
        .map(|n| n > 0)
    }

    /// Records how a request ended. `false` when it was no longer queued or running (cancelled in
    /// the meantime): nothing changes then.
    pub(crate) fn finish_request(
        &self,
        id: &str,
        status: &str,
        summary: Option<&str>,
        answer_md: Option<&str>,
        tools_used: &[String],
        error: Option<&str>,
    ) -> Result<bool> {
        let n = self.with(|c| {
            c.execute(
                "UPDATE requests SET status=?2, finished_at=?3, summary=?4, answer_md=?5, tools_used=?6, error=?7 \
                 WHERE id=?1 AND status IN ('queued','running')",
                params![
                    id,
                    status,
                    now_iso(),
                    summary,
                    answer_md,
                    serde_json::to_string(tools_used).unwrap_or_else(|_| "[]".into()),
                    error
                ],
            )
        })?;
        Ok(n > 0)
    }

    /// Message of a request cancelled by a change of privacy or membership.
    pub(crate) fn set_cancelled_summary(&self, id: &str, summary: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE requests SET summary=?2 WHERE id=?1 AND status='cancelled'", params![id, summary]))?;
        Ok(())
    }

    /// [`Db::finish_request`] with the agent's answer, only while everything it was written from may
    /// still be read.
    pub(crate) fn finish_answered(
        &self,
        id: &str,
        scope: &RunScope,
        summary: &str,
        answer_md: &str,
        tools_used: &[String],
    ) -> Result<bool> {
        let tools = serde_json::to_string(tools_used)?;
        self.try_tx(|t| {
            super::privacy::require_readable(t, scope)?;
            let n = t.execute(
                "UPDATE requests SET status='done', finished_at=?2, summary=?3, answer_md=?4, tools_used=?5, error=NULL \
                 WHERE id=?1 AND status IN ('queued','running')",
                params![id, now_iso(), summary, answer_md, tools],
            )?;
            Ok(n > 0)
        })
    }

    /// The answer about to be written may quote what the project's meetings contributed at that
    /// source revision (see [`Db::replayable_requests`]).
    #[doc(hidden)]
    pub fn set_request_context(&self, id: &str, project_id: i64, source_rev: i64) -> Result<()> {
        self.with(|c| {
            c.execute("UPDATE requests SET context_project=?2, context_rev=?3 WHERE id=?1", params![id, project_id, source_rev])
        })?;
        Ok(())
    }

    /// Requests of a meeting as they may be sent to an agent again: without the answers that may
    /// quote what its project withdrew since.
    pub fn replayable_requests(&self, meeting_id: &str) -> Result<Vec<Request>> {
        let stale: Vec<String> = self.with(|c| {
            let mut st = c.prepare(
                "SELECT r.id FROM requests r JOIN meetings m ON m.id = r.meeting_id \
                 WHERE r.meeting_id=?1 AND r.context_project IS NOT NULL AND NOT EXISTS (SELECT 1 FROM projects p \
                   WHERE p.id = r.context_project AND p.id = m.project_id AND p.source_rev = r.context_rev)",
            )?;
            let rows = st.query_map([meeting_id], |r| r.get(0))?;
            rows.collect()
        })?;
        let mut list = self.requests(meeting_id)?;
        for r in list.iter_mut().filter(|r| stale.contains(&r.id)) {
            r.summary = None;
            r.answer_md = None;
        }
        Ok(list)
    }

    pub fn requests(&self, meeting_id: &str) -> Result<Vec<Request>> {
        self.with(|c| {
            let mut st = c.prepare(&format!("SELECT {REQUEST_COLS} FROM requests WHERE meeting_id=?1 ORDER BY created_at, id"))?;
            let rows = st.query_map([meeting_id], request_row)?;
            rows.collect()
        })
    }

    /// Latest requests shown in the menu bar: neither asides nor requests from a confidential
    /// meeting.
    pub(crate) fn recent_requests(&self, limit: i64) -> Result<Vec<Request>> {
        self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {REQUEST_COLS} FROM requests WHERE origin <> 'hotkey' \
                 AND (meeting_id IS NULL OR meeting_id NOT IN (SELECT id FROM meetings WHERE confidential = 1)) \
                 ORDER BY created_at DESC, rowid DESC LIMIT ?1"
            ))?;
            let rows = st.query_map([limit], request_row)?;
            rows.collect()
        })
    }

    /// Dernière demande en attente ou en cours (pour « annule »).
    pub(crate) fn last_active_request(&self, meeting_id: Option<&str>) -> Result<Option<Request>> {
        self.with(|c| {
            c.query_row(
                &format!(
                    "SELECT {REQUEST_COLS} FROM requests WHERE status IN ('queued','running') \
                     AND (?1 IS NULL OR meeting_id=?1) AND intent <> 'cancel' \
                     ORDER BY created_at DESC, rowid DESC LIMIT 1"
                ),
                [meeting_id],
                request_row,
            )
            .optional()
        })
    }

    pub fn count_active_requests(&self) -> Result<i64> {
        self.with(|c| c.query_row("SELECT COUNT(*) FROM requests WHERE status IN ('queued','running')", [], |r| r.get(0)))
    }
}
