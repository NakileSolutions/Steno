//! Job queue.

use super::Db;
use super::rows::{job_row, utc_now};
use crate::model::*;
use crate::now_iso;
use anyhow::Result;
use rusqlite::{OptionalExtension, params};

impl Db {
    // ---------------------------------------------------------------- tâches

    pub fn enqueue_job(&self, kind: &str, meeting_id: Option<&str>, payload: &serde_json::Value) -> Result<i64> {
        self.with(|c| {
            c.execute(
                "INSERT INTO jobs (type, meeting_id, payload, status, attempts, created_at) VALUES (?1,?2,?3,'pending',0,?4)",
                params![kind, meeting_id, payload.to_string(), now_iso()],
            )?;
            Ok(c.last_insert_rowid())
        })
    }

    /// Tâche qui ne démarrera pas avant `not_before` (UTC, RFC 3339).
    pub fn enqueue_job_at(
        &self,
        kind: &str,
        meeting_id: Option<&str>,
        payload: &serde_json::Value,
        not_before: Option<&str>,
    ) -> Result<i64> {
        self.with(|c| {
            c.execute(
                "INSERT INTO jobs (type, meeting_id, payload, status, attempts, created_at, not_before) \
                 VALUES (?1,?2,?3,'pending',0,?4,?5)",
                params![kind, meeting_id, payload.to_string(), now_iso(), not_before],
            )?;
            Ok(c.last_insert_rowid())
        })
    }

    /// Heure de départ d'une tâche en attente de ce type pour la réunion : `Some(None)` = dès que
    /// possible, `None` = aucune tâche en attente.
    pub(crate) fn pending_job_start(&self, kind: &str, meeting_id: &str) -> Result<Option<Option<String>>> {
        self.with(|c| {
            c.query_row(
                "SELECT not_before FROM jobs WHERE type=?1 AND meeting_id=?2 AND status='pending' ORDER BY id LIMIT 1",
                params![kind, meeting_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
        })
    }

    /// Change l'heure de départ des tâches en attente de ce type pour la réunion.
    pub(crate) fn set_job_start(&self, kind: &str, meeting_id: &str, not_before: Option<&str>) -> Result<usize> {
        self.with(|c| {
            c.execute(
                "UPDATE jobs SET not_before=?3 WHERE type=?1 AND meeting_id=?2 AND status='pending'",
                params![kind, meeting_id, not_before],
            )
        })
    }

    /// Réserve la plus ancienne tâche en attente parmi les types donnés (et dont l'heure est venue).
    pub(crate) fn claim_job(&self, kinds: &[&str]) -> Result<Option<Job>> {
        if kinds.is_empty() {
            return Ok(None);
        }
        let placeholders = kinds.iter().enumerate().map(|(i, _)| format!("?{}", i + 1)).collect::<Vec<_>>().join(",");
        self.tx(|t| {
            let job = t
                .query_row(
                    &format!(
                        "SELECT id, type, meeting_id, payload, status, attempts, created_at, error FROM jobs \
                         WHERE status='pending' AND type IN ({placeholders}) \
                         AND (not_before IS NULL OR not_before <= ?{n}) ORDER BY id LIMIT 1",
                        n = kinds.len() + 1
                    ),
                    rusqlite::params_from_iter(kinds.iter().map(|k| k.to_string()).chain(std::iter::once(utc_now()))),
                    job_row,
                )
                .optional()?;
            if let Some(j) = &job {
                t.execute("UPDATE jobs SET status='running', started_at=?2, attempts=attempts+1 WHERE id=?1", params![j.id, now_iso()])?;
            }
            Ok(job)
        })
    }

    pub(crate) fn finish_job(&self, id: i64, status: &str, error: Option<&str>) -> Result<()> {
        self.with(|c| c.execute("UPDATE jobs SET status=?2, finished_at=?3, error=?4 WHERE id=?1", params![id, status, now_iso(), error]))?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn get_job(&self, id: i64) -> Result<Option<Job>> {
        self.with(|c| {
            c.query_row("SELECT id, type, meeting_id, payload, status, attempts, created_at, error FROM jobs WHERE id=?1", [id], job_row)
                .optional()
        })
    }

    /// Au redémarrage : les tâches interrompues repartent (3 essais au maximum).
    pub(crate) fn recover_jobs(&self) -> Result<usize> {
        self.with(|c| {
            c.execute("UPDATE jobs SET status='error', error='abandonnée après 3 essais' WHERE status='running' AND attempts>=3", [])?;
            // Their requests would otherwise stay queued or running forever.
            c.execute(
                "UPDATE requests SET status='error', finished_at=?1, error='abandonnée après 3 essais' \
                 WHERE status IN ('queued','running') AND id IN \
                 (SELECT json_extract(payload, '$.request_id') FROM jobs WHERE type='request' AND status='error')",
                [now_iso()],
            )?;
            c.execute("UPDATE jobs SET status='pending' WHERE status='running'", [])
        })
    }

    pub fn pending_jobs(&self) -> Result<Vec<Job>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id, type, meeting_id, payload, status, attempts, created_at, error FROM jobs \
                 WHERE status IN ('pending','running') ORDER BY id",
            )?;
            let rows = st.query_map([], job_row)?;
            rows.collect()
        })
    }

    /// A pending or running job of this kind for a project (payload `project_id`).
    pub(crate) fn has_project_job(&self, kind: &str, project_id: i64) -> Result<bool> {
        self.with(|c| {
            c.query_row(
                "SELECT 1 FROM jobs WHERE type=?1 AND status IN ('pending','running') \
                 AND json_extract(payload, '$.project_id')=?2 LIMIT 1",
                params![kind, project_id],
                |_| Ok(()),
            )
            .optional()
            .map(|o| o.is_some())
        })
    }

    pub fn has_job(&self, kind: &str, meeting_id: &str, statuses: &[&str]) -> Result<bool> {
        let st_list = statuses.iter().map(|s| format!("'{}'", s.replace('\'', ""))).collect::<Vec<_>>().join(",");
        self.with(|c| {
            c.query_row(
                &format!("SELECT 1 FROM jobs WHERE type=?1 AND meeting_id=?2 AND status IN ({st_list}) LIMIT 1"),
                params![kind, meeting_id],
                |_| Ok(()),
            )
            .optional()
            .map(|o| o.is_some())
        })
    }

    /// Cancels the pending or running jobs of a meeting (given types).
    pub(crate) fn cancel_meeting_jobs(&self, meeting_id: &str, kinds: &[&str]) -> Result<usize> {
        let mut n = 0;
        for k in kinds {
            n += self.with(|c| {
                c.execute(
                    "UPDATE jobs SET status='cancelled' WHERE meeting_id=?1 AND type=?2 AND status IN ('pending','running')",
                    params![meeting_id, k],
                )
            })?;
        }
        Ok(n)
    }
}
