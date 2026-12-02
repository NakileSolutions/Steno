//! Job queue.

use super::Db;
use super::domain::kind_list;
use super::rows::{JOB_COLS, job_row, utc_now};
use crate::model::*;
use crate::now_iso;
use anyhow::Result;
use rusqlite::{OptionalExtension, Transaction, params};

/// Ends a claimed job. A meeting waiting for a summary that will not come ends in error with it, or
/// done when it was switched to confidential in the meantime.
fn end_claim(t: &Transaction<'_>, job: &Job, status: &str, error: Option<&str>) -> rusqlite::Result<bool> {
    let n = t.execute(
        "UPDATE jobs SET status=?3, finished_at=?4, error=?5 WHERE id=?1 AND claim=?2 AND status='running'",
        params![job.id, job.claim, status, now_iso(), error],
    )?;
    if n > 0 && status == "error" && job.kind == JobKind::Report {
        t.execute(
            "UPDATE meetings SET status=CASE WHEN confidential <> 0 THEN 'done' ELSE 'error' END \
             WHERE id=?1 AND status IN ('ended','processing')",
            [&job.meeting_id],
        )?;
    }
    Ok(n > 0)
}

impl Db {
    // ---------------------------------------------------------------- tâches

    pub fn enqueue_job(&self, kind: JobKind, meeting_id: Option<&str>, payload: &serde_json::Value) -> Result<i64> {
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
        kind: JobKind,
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
    pub(crate) fn pending_job_start(&self, kind: JobKind, meeting_id: &str) -> Result<Option<Option<String>>> {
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
    pub(crate) fn set_job_start(&self, kind: JobKind, meeting_id: &str, not_before: Option<&str>) -> Result<usize> {
        self.with(|c| {
            c.execute(
                "UPDATE jobs SET not_before=?3 WHERE type=?1 AND meeting_id=?2 AND status='pending'",
                params![kind, meeting_id, not_before],
            )
        })
    }

    /// Réserve la plus ancienne tâche en attente parmi les types donnés (et dont l'heure est venue).
    pub(crate) fn claim_job(&self, kinds: &[JobKind]) -> Result<Option<Job>> {
        if kinds.is_empty() {
            return Ok(None);
        }
        let kinds = kind_list(kinds.iter().copied());
        self.tx(|t| {
            let mut job = t
                .query_row(
                    &format!(
                        "SELECT {JOB_COLS} FROM jobs \
                         WHERE status='pending' AND type IN ({kinds}) \
                         AND (not_before IS NULL OR not_before <= ?1) ORDER BY id LIMIT 1"
                    ),
                    [utc_now()],
                    job_row,
                )
                .optional()?;
            if let Some(j) = &mut job {
                let claim = uuid::Uuid::new_v4().to_string();
                t.execute(
                    "UPDATE jobs SET status='running', started_at=?2, attempts=attempts+1, claim=?3 WHERE id=?1",
                    params![j.id, now_iso(), claim],
                )?;
                j.claim = Some(claim);
            }
            Ok(job)
        })
    }

    /// Records how a claimed job ended. `false` when this run of it is over: cancelled, deleted, or
    /// its row or id now belongs to another run. What ended it stands.
    pub(crate) fn finish_job(&self, job: &Job, status: &str, error: Option<&str>) -> Result<bool> {
        self.tx(|t| end_claim(t, job, status, error))
    }

    /// Puts a claimed job back in the queue, with `payload`, to start at `not_before` (UTC, RFC
    /// 3339): its agent ran out of quota. Its attempts start over, so that the runs it waits
    /// through never count as interrupted ones. `false` when this run of it is over (see
    /// [`Db::finish_job`]).
    pub(crate) fn defer_job(&self, job: &Job, payload: &serde_json::Value, not_before: &str, error: &str) -> Result<bool> {
        self.with(|c| {
            let n = c.execute(
                "UPDATE jobs SET status='pending', not_before=?3, payload=?4, error=?5, attempts=0, claim=NULL \
                 WHERE id=?1 AND claim=?2 AND status='running'",
                params![job.id, job.claim, not_before, payload.to_string(), error],
            )?;
            Ok(n > 0)
        })
    }

    /// Hands the meeting's `kind` job waiting for its agent's quota to `agent`, which runs it now.
    /// `false` when no such job waits.
    pub(crate) fn hand_job_to(&self, kind: JobKind, meeting_id: &str, agent: &str) -> Result<bool> {
        self.with(|c| {
            let n = c.execute(
                "UPDATE jobs SET payload=json_set(payload, '$.agent', ?3), not_before=NULL \
                 WHERE type=?1 AND meeting_id=?2 AND status='pending' AND json_extract(payload, '$.quota') IS NOT NULL",
                params![kind, meeting_id, agent],
            )?;
            Ok(n > 0)
        })
    }

    /// The meeting's summary or correlation waiting for its agent's quota, until a time still to come.
    pub(crate) fn quota_wait(&self, meeting_id: &str) -> Result<Option<crate::quota::QuotaWait>> {
        let kinds = kind_list([JobKind::Report, JobKind::Correlate]);
        self.with(|c| {
            c.query_row(
                &format!(
                    "SELECT type, json_extract(payload, '$.quota.agent'), not_before FROM jobs \
                     WHERE meeting_id=?1 AND status='pending' AND type IN ({kinds}) \
                     AND json_extract(payload, '$.quota') IS NOT NULL AND not_before > ?2 ORDER BY id LIMIT 1"
                ),
                params![meeting_id, utc_now()],
                |r| {
                    Ok(crate::quota::QuotaWait {
                        kind: r.get(0)?,
                        agent: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        until: r.get(2)?,
                    })
                },
            )
            .optional()
        })
    }

    /// Ends a claimed job as cancelled and queues it again with `payload`, in one step, unless the
    /// same work is already queued or running. `false`, and nothing queued, when this run of it is over (see
    /// [`Db::finish_job`]).
    pub(crate) fn restart_job(&self, job: &Job, payload: &serde_json::Value, error: &str) -> Result<bool> {
        self.tx(|t| {
            if !end_claim(t, job, "cancelled", Some(error))? {
                return Ok(false);
            }
            t.execute(
                "INSERT INTO jobs (type, meeting_id, payload, status, attempts, created_at) \
                 SELECT type, meeting_id, ?3, 'pending', 0, ?2 FROM jobs j WHERE id=?1 \
                 AND NOT EXISTS (SELECT 1 FROM jobs o WHERE o.type=j.type AND o.status IN ('pending','running') \
                                 AND o.meeting_id IS j.meeting_id \
                                 AND json_extract(o.payload, '$.project_id') IS json_extract(j.payload, '$.project_id'))",
                params![job.id, now_iso(), payload.to_string()],
            )?;
            Ok(true)
        })
    }

    #[cfg(test)]
    pub(crate) fn get_job(&self, id: i64) -> Result<Option<Job>> {
        self.with(|c| c.query_row(&format!("SELECT {JOB_COLS} FROM jobs WHERE id=?1"), [id], job_row).optional())
    }

    /// Au redémarrage : les tâches interrompues repartent (3 essais au maximum). `abandoned`: error
    /// of a request given up, shown to the user.
    pub(crate) fn recover_jobs(&self, abandoned: &str) -> Result<usize> {
        self.with(|c| {
            c.execute("UPDATE jobs SET status='error', error='abandonnée après 3 essais' WHERE status='running' AND attempts>=3", [])?;
            // Their requests would otherwise stay queued or running forever.
            c.execute(
                "UPDATE requests SET status='error', finished_at=?1, error=?2 \
                 WHERE status IN ('queued','running') AND id IN \
                 (SELECT json_extract(payload, '$.request_id') FROM jobs WHERE type=?3 AND status='error')",
                params![now_iso(), abandoned, JobKind::Request],
            )?;
            c.execute("UPDATE jobs SET status='pending' WHERE status='running'", [])
        })
    }

    /// Queued and running jobs, without those of a kind this version does not know: it never runs them.
    pub fn pending_jobs(&self) -> Result<Vec<Job>> {
        let kinds = kind_list(JobKind::ALL);
        self.with(|c| {
            let mut st =
                c.prepare(&format!("SELECT {JOB_COLS} FROM jobs WHERE status IN ('pending','running') AND type IN ({kinds}) ORDER BY id"))?;
            let rows = st.query_map([], job_row)?;
            rows.collect()
        })
    }

    /// Queues a job of this kind for a project (payload `project_id`) unless one is already
    /// pending or running (`false` then).
    pub(crate) fn enqueue_project_job(&self, kind: JobKind, project_id: i64) -> Result<bool> {
        let n = self.with(|c| {
            c.execute(
                "INSERT INTO jobs (type, payload, status, attempts, created_at) SELECT ?1, json_object('project_id', ?2), 'pending', 0, ?3 \
                 WHERE NOT EXISTS (SELECT 1 FROM jobs WHERE type=?1 AND status IN ('pending','running') \
                                   AND json_extract(payload, '$.project_id')=?2)",
                params![kind, project_id, now_iso()],
            )
        })?;
        Ok(n > 0)
    }

    /// Queues a job of a meeting unless the meeting is confidential or gone (`false` then), in one
    /// statement: a switch to confidential, which cancels the meeting's queued jobs in its own
    /// transaction, either cancels this one or comes first and leaves nothing queued.
    pub(crate) fn enqueue_meeting_job(&self, kind: JobKind, meeting_id: &str, payload: &serde_json::Value) -> Result<bool> {
        let n = self.with(|c| {
            c.execute(
                "INSERT INTO jobs (type, meeting_id, payload, status, attempts, created_at) \
                 SELECT ?1, id, ?3, 'pending', 0, ?4 FROM meetings WHERE id=?2 AND confidential=0",
                params![kind, meeting_id, payload.to_string(), now_iso()],
            )
        })?;
        Ok(n > 0)
    }

    pub fn has_job(&self, kind: JobKind, meeting_id: &str, statuses: &[&str]) -> Result<bool> {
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
}
