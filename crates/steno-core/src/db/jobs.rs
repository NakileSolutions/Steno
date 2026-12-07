//! Job queue.

use super::Db;
use super::domain::kind_list;
use super::drain::{CLAIM_PREFIX, Drainer, claimer_runs};
use super::rows::{JOB_COLS, job_row, utc_now};
use crate::model::*;
use crate::now_iso;
use anyhow::{Result, bail};
use rusqlite::{OptionalExtension, Transaction, params};

/// What asking for a meeting's summary again did ([`Db::queue_report_again`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReportQueueOutcome {
    /// A new summary job was queued.
    Enqueued,
    /// The summary job already waiting (context delay, agent quota, local AI) starts now.
    Promoted,
    /// The meeting is still being diarized: the summary is queued as soon as that ends.
    AfterDiarization,
}

/// Payload field of a `diarize` job: the user asked for the summary while it was waiting or
/// running, so the summary follows it, whatever `report.auto_summary` says.
const SUMMARY_ASKED: &str = "summary";

/// Queues the summary the user asked for during the diarization, or starts at once the one that
/// is already waiting.
fn queue_asked_summary(t: &Transaction<'_>, meeting_id: &str) -> rusqlite::Result<()> {
    t.execute(
        "UPDATE jobs SET not_before=NULL WHERE type=?1 AND meeting_id=?2 AND status='pending'",
        params![JobKind::Report, meeting_id],
    )?;
    t.execute(
        "INSERT INTO jobs (type, meeting_id, payload, status, attempts, created_at) \
         SELECT ?1, ?2, '{}', 'pending', 0, ?3 \
         WHERE EXISTS (SELECT 1 FROM meetings WHERE id=?2) \
         AND NOT EXISTS (SELECT 1 FROM jobs WHERE type=?1 AND meeting_id=?2 AND status IN ('pending','running'))",
        params![JobKind::Report, meeting_id, now_iso()],
    )?;
    Ok(())
}

/// Jobs left `running` by a process that stopped ([`Db::recover_jobs`]).
#[derive(Debug, Default)]
pub(crate) struct RecoveredJobs {
    /// Interrupted jobs (`attempts < 3`) put back to `pending`.
    pub requeued: usize,
    /// Jobs abandoned after 3 interrupted attempts, with what changed with them.
    pub abandoned: Vec<AbandonedJob>,
}

/// A job given up after 3 interrupted attempts, and what giving it up settled in the same
/// transaction.
#[derive(Debug)]
pub(crate) struct AbandonedJob {
    pub job: Job,
    /// Its meeting no longer waits for a summary: it moved from `ended` or `processing` to `error`
    /// (`done` when confidential).
    pub meeting_settled: bool,
    /// The request it answered (a `request` or `control` job), moved from `queued` or `running`
    /// to `error`.
    pub request_failed: Option<String>,
}

/// Running jobs claimed by a drain of the queue: id and claim.
fn running_drain_claims(c: &rusqlite::Connection) -> rusqlite::Result<Vec<(i64, String)>> {
    let mut st = c.prepare(&format!("SELECT id, claim FROM jobs WHERE status='running' AND claim LIKE '{CLAIM_PREFIX}%'"))?;
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
}

/// Ends a claimed job. A meeting waiting for a summary that will not come ends in error with it, or
/// done when it was switched to confidential in the meantime.
fn end_claim(t: &Transaction<'_>, job: &Job, status: &str, error: Option<&str>) -> rusqlite::Result<bool> {
    let n = t.execute(
        "UPDATE jobs SET status=?3, finished_at=?4, error=?5 WHERE id=?1 AND claim=?2 AND status='running'",
        params![job.id, job.claim, status, now_iso(), error],
    )?;
    if n > 0 && status == "error" && job.kind == JobKind::Report {
        settle_summary_wait(t, job.meeting_id.as_deref())?;
    }
    // Read from the row, not from the claimed job: asked while it was running.
    if n > 0
        && status != "cancelled"
        && job.kind == JobKind::Diarize
        && let Some(mid) = job.meeting_id.as_deref()
        && t.query_row(&format!("SELECT 1 FROM jobs WHERE id=?1 AND json_extract(payload, '$.{SUMMARY_ASKED}')"), [job.id], |_| Ok(()))
            .optional()?
            .is_some()
    {
        queue_asked_summary(t, mid)?;
    }
    Ok(n > 0)
}

/// The meeting no longer waits for a summary: from `ended` or `processing` to `error`, or `done`
/// when it was switched to confidential in the meantime. `true` when its status changed.
fn settle_summary_wait(t: &Transaction<'_>, meeting_id: Option<&str>) -> rusqlite::Result<bool> {
    let n = t.execute(
        "UPDATE meetings SET status=CASE WHEN confidential <> 0 THEN 'done' ELSE 'error' END \
         WHERE id=?1 AND status IN ('ended','processing')",
        [meeting_id],
    )?;
    Ok(n > 0)
}

fn summary_asked(c: &rusqlite::Connection, meeting_id: &str) -> rusqlite::Result<bool> {
    c.query_row(
        &format!(
            "SELECT 1 FROM jobs WHERE type=?1 AND meeting_id=?2 AND status IN ('pending','running') \
             AND json_extract(payload, '$.{SUMMARY_ASKED}') LIMIT 1"
        ),
        params![JobKind::Diarize, meeting_id],
        |_| Ok(()),
    )
    .optional()
    .map(|o| o.is_some())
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

    /// Claims the next pending job among `kinds` whose start time has come: a `request` before any
    /// other kind (someone is waiting for its answer), else the oldest one.
    pub(crate) fn claim_job(&self, kinds: &[JobKind]) -> Result<Option<Job>> {
        self.claim_job_by(kinds, None)
    }

    /// [`Db::claim_job`] for a drain of the queue: the claim names it ([`Drainer`]).
    pub(crate) fn claim_job_for(&self, kinds: &[JobKind], drainer: &Drainer) -> Result<Option<Job>> {
        self.claim_job_by(kinds, Some(drainer))
    }

    fn claim_job_by(&self, kinds: &[JobKind], drainer: Option<&Drainer>) -> Result<Option<Job>> {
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
                         AND (not_before IS NULL OR not_before <= ?1) ORDER BY type <> ?2, id LIMIT 1"
                    ),
                    params![utc_now(), JobKind::Request],
                    job_row,
                )
                .optional()?;
            if let Some(j) = &mut job {
                let claim = drainer.map_or_else(|| uuid::Uuid::new_v4().to_string(), Drainer::claim);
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

    /// The meeting's summary and correlation running or queued to start now (not waiting for a
    /// later `not_before`: the delay to add context, the agent's quota, the local AI).
    pub(crate) fn jobs_in_progress(&self, meeting_id: &str) -> Result<Vec<JobKind>> {
        let kinds = kind_list([JobKind::Report, JobKind::Correlate]);
        self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT DISTINCT type FROM jobs WHERE meeting_id=?1 AND type IN ({kinds}) \
                 AND (status='running' OR (status='pending' AND (not_before IS NULL OR not_before <= ?2))) ORDER BY type"
            ))?;
            let rows = st.query_map(params![meeting_id, utc_now()], |r| r.get(0))?;
            let mut running: Vec<JobKind> = rows.collect::<rusqlite::Result<_>>()?;
            // Asked during the diarization: in preparation too.
            if !running.contains(&JobKind::Report) && summary_asked(c, meeting_id)? {
                running.push(JobKind::Report);
            }
            Ok(running)
        })
    }

    /// The user asked for the summary of a meeting still being diarized.
    /// Removes the processing of a meeting that is listened to again, waiting or running: it is
    /// queued anew at the next stop. Removed, not cancelled: a cancelled summary would count as one
    /// to bring back.
    pub(crate) fn delete_post_meeting_jobs(&self, meeting_id: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "DELETE FROM jobs WHERE meeting_id=?1 AND type IN (?2, ?3, ?4) AND status IN ('pending','running')",
                params![meeting_id, JobKind::Report, JobKind::Correlate, JobKind::Diarize],
            )
        })?;
        Ok(())
    }

    pub(crate) fn summary_asked(&self, meeting_id: &str) -> Result<bool> {
        self.with(|c| summary_asked(c, meeting_id))
    }

    /// No summary is to come for an ended meeting: it is done. `true` when its status changed.
    pub(crate) fn settle_without_summary(&self, meeting_id: &str) -> Result<bool> {
        let n = self.with(|c| c.execute("UPDATE meetings SET status='done' WHERE id=?1 AND status='ended'", [meeting_id]))?;
        Ok(n > 0)
    }

    /// The meeting's last summary or correlation, with its error as recorded, when it failed.
    pub(crate) fn last_job_failure(&self, meeting_id: &str) -> Result<Option<(JobKind, String)>> {
        let kinds = kind_list([JobKind::Report, JobKind::Correlate]);
        let last = self.with(|c| {
            c.query_row(
                &format!("SELECT type, status, error FROM jobs WHERE meeting_id=?1 AND type IN ({kinds}) ORDER BY id DESC LIMIT 1"),
                [meeting_id],
                |r| Ok((r.get::<_, JobKind>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?)),
            )
            .optional()
        })?;
        Ok(last.filter(|(_, status, _)| status.as_deref() == Some("error")).map(|(kind, _, error)| (kind, error.unwrap_or_default())))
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

    /// Jobs left `running` by a process that stopped, in one transaction: those interrupted fewer
    /// than 3 times go back to `pending`, the others end in `error`. A given-up `report` ends the
    /// wait of its meeting (as a failed one does) unless another summary of it, or a diarization
    /// that queues one, is still to come; a given-up `request` or `control` job fails its request
    /// with `abandoned` (shown to the user). A job of a kind this version does not know is given up
    /// or put back, but never read. The job of a drain still running is left to it ([`Drainer`]).
    pub(crate) fn recover_jobs(&self, abandoned: &str) -> Result<RecoveredJobs> {
        self.recover(abandoned, false)
    }

    /// [`Db::recover_jobs`] for the jobs of drains that ended without finishing them only: the
    /// others may be running in this process.
    pub(crate) fn recover_drained_jobs(&self, abandoned: &str) -> Result<RecoveredJobs> {
        // Read first: this runs on every pass of the runner, and almost always finds nothing.
        let claims = self.with(running_drain_claims)?;
        if claims.iter().all(|(_, claim)| claimer_runs(self, claim)) {
            return Ok(RecoveredJobs::default());
        }
        self.recover(abandoned, true)
    }

    fn recover(&self, abandoned: &str, drained_only: bool) -> Result<RecoveredJobs> {
        let kinds = kind_list(JobKind::ALL);
        let answering = kind_list([JobKind::Request, JobKind::Control]);
        let summary = kind_list([JobKind::Report, JobKind::Diarize]);
        self.tx(|t| {
            let now = now_iso();
            // Read inside the transaction: no drain can claim a job until it ends.
            let (running, gone): (Vec<_>, Vec<_>) = running_drain_claims(t)?.into_iter().partition(|(_, c)| claimer_runs(self, c));
            let ids = |jobs: Vec<(i64, String)>| jobs.iter().map(|(id, _)| id.to_string()).collect::<Vec<_>>().join(",");
            let interrupted = if drained_only {
                format!("status='running' AND id IN ({})", ids(gone))
            } else {
                format!("status='running' AND id NOT IN ({})", ids(running))
            };
            let given_up = {
                let mut st = t.prepare(&format!(
                    "SELECT {JOB_COLS} FROM jobs WHERE {interrupted} AND attempts>=3 AND type IN ({kinds}) ORDER BY id"
                ))?;
                st.query_map([], job_row)?.collect::<rusqlite::Result<Vec<_>>>()?
            };
            t.execute(
                &format!("UPDATE jobs SET status='error', finished_at=?1, error=?2, claim=NULL WHERE {interrupted} AND attempts>=3"),
                params![now, crate::jobs::ABANDONED],
            )?;
            let requeued = t.execute(&format!("UPDATE jobs SET status='pending', claim=NULL WHERE {interrupted}"), [])?;
            // A diarization given up here still queues the summary (`jobs::recover_jobs`).
            let diarized: Vec<String> =
                given_up.iter().filter(|j| j.kind == JobKind::Diarize).filter_map(|j| j.meeting_id.clone()).collect();
            let mut out = Vec::with_capacity(given_up.len());
            for job in given_up {
                if job.kind == JobKind::Diarize
                    && job.payload.get(SUMMARY_ASKED).and_then(serde_json::Value::as_bool) == Some(true)
                    && let Some(mid) = job.meeting_id.as_deref()
                {
                    queue_asked_summary(t, mid)?;
                }
                let meeting_settled = match (job.kind, job.meeting_id.as_deref()) {
                    (JobKind::Report, Some(mid)) => {
                        let queued = t
                            .query_row(
                                &format!(
                                    "SELECT 1 FROM jobs WHERE type IN ({summary}) AND meeting_id=?1 \
                                     AND status IN ('pending','running') LIMIT 1"
                                ),
                                [mid],
                                |_| Ok(()),
                            )
                            .optional()?
                            .is_some();
                        !queued && !diarized.iter().any(|m| m == mid) && settle_summary_wait(t, Some(mid))?
                    }
                    _ => false,
                };
                // A `request` job, or a `control` one (« annule » typed in another process).
                let request_failed = match job.payload.get("request_id").and_then(|v| v.as_str()) {
                    Some(rid) => {
                        let n = t.execute(
                            "UPDATE requests SET status='error', finished_at=?1, error=?2 WHERE id=?3 AND status IN ('queued','running')",
                            params![now, abandoned, rid],
                        )?;
                        (n > 0).then(|| rid.to_string())
                    }
                    None => None,
                };
                out.push(AbandonedJob { job, meeting_settled, request_failed });
            }
            // A request whose job ended in error without it would stay queued or running forever.
            t.execute(
                &format!(
                    "UPDATE requests SET status='error', finished_at=?1, error=?2 \
                     WHERE status IN ('queued','running') AND id IN \
                     (SELECT json_extract(payload, '$.request_id') FROM jobs WHERE type IN ({answering}) AND status='error')"
                ),
                params![now, abandoned],
            )?;
            Ok(RecoveredJobs { requeued, abandoned: out })
        })
    }

    /// Queues the meeting's summary again (« Régénérer »), in one transaction: never for a meeting
    /// missing, still listened to or not yet held, nor for a confidential one unless
    /// `allow_confidential` (D-001: the local AI writes it). A summary already being written is
    /// refused; one waiting (context delay, agent quota, local AI) starts at once instead of being
    /// queued twice, without the limits a restart after a withdrawal gave it (`origin`).
    pub(crate) fn queue_report_again(&self, meeting_id: &str, allow_confidential: bool) -> Result<ReportQueueOutcome> {
        self.try_tx(|t| {
            let meeting = t
                .query_row("SELECT status, confidential FROM meetings WHERE id=?1", [meeting_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
                })
                .optional()?;
            let Some((status, confidential)) = meeting else { bail!("réunion introuvable") };
            if confidential && !allow_confidential {
                bail!("réunion confidentielle : aucun appel IA");
            }
            match status.as_str() {
                "live" => bail!("la réunion est encore en cours"),
                "planned" => bail!("cette réunion n'a pas encore eu lieu"),
                _ => {}
            }
            let job_status = |status: &str| {
                t.query_row(
                    "SELECT 1 FROM jobs WHERE type=?1 AND meeting_id=?2 AND status=?3 LIMIT 1",
                    params![JobKind::Report, meeting_id, status],
                    |_| Ok(()),
                )
                .optional()
                .map(|o| o.is_some())
            };
            if job_status("running")? {
                bail!("un compte rendu est déjà en cours de rédaction");
            }
            // Asked by the user: it runs with what the settings say now, as a new one would.
            if job_status("pending")? {
                t.execute(
                    "UPDATE jobs SET not_before=NULL, payload=json_remove(payload, '$.origin', '$.restarts') \
                     WHERE type=?1 AND meeting_id=?2 AND status='pending'",
                    params![JobKind::Report, meeting_id],
                )?;
                return Ok(ReportQueueOutcome::Promoted);
            }
            // Written from the final transcript and speakers: after the diarization.
            let diarizing = t.execute(
                &format!(
                    "UPDATE jobs SET payload=json_set(payload, '$.{SUMMARY_ASKED}', json('true')) \
                     WHERE type=?1 AND meeting_id=?2 AND status IN ('pending','running')"
                ),
                params![JobKind::Diarize, meeting_id],
            )?;
            if diarizing > 0 {
                return Ok(ReportQueueOutcome::AfterDiarization);
            }
            t.execute(
                "INSERT INTO jobs (type, meeting_id, payload, status, attempts, created_at) VALUES (?1,?2,'{}','pending',0,?3)",
                params![JobKind::Report, meeting_id, now_iso()],
            )?;
            Ok(ReportQueueOutcome::Enqueued)
        })
    }

    /// Queues the meeting's summary, to start at `not_before` (UTC, RFC 3339), unless one is
    /// already pending or running (`false` then), in one statement.
    pub(crate) fn enqueue_report_once(&self, meeting_id: &str, not_before: Option<&str>) -> Result<bool> {
        let n = self.with(|c| {
            c.execute(
                "INSERT INTO jobs (type, meeting_id, payload, status, attempts, created_at, not_before) \
                 SELECT ?1, ?2, '{}', 'pending', 0, ?3, ?4 \
                 WHERE NOT EXISTS (SELECT 1 FROM jobs WHERE type=?1 AND meeting_id=?2 AND status IN ('pending','running'))",
                params![JobKind::Report, meeting_id, now_iso(), not_before],
            )
        })?;
        Ok(n > 0)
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

    /// The project's last `kind` job while it waits or runs, or when it failed; `None` when it
    /// ended well, was cancelled, or there is none.
    pub(crate) fn last_project_job(&self, kind: JobKind, project_id: i64) -> Result<Option<ProjectJob>> {
        let last = self.with(|c| {
            c.query_row(
                "SELECT status, error, finished_at FROM jobs \
                 WHERE type=?1 AND meeting_id IS NULL AND json_extract(payload, '$.project_id')=?2 \
                 ORDER BY id DESC LIMIT 1",
                params![kind, project_id],
                |r| Ok(ProjectJob { state: r.get(0)?, error: r.get(1)?, finished_at: r.get(2)? }),
            )
            .optional()
        })?;
        Ok(last.and_then(|j| match j.state.as_str() {
            "error" => Some(j),
            // A job waiting for its agent's quota keeps why.
            "pending" => Some(ProjectJob { finished_at: None, ..j }),
            "running" => Some(ProjectJob { error: None, finished_at: None, ..j }),
            _ => None,
        }))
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
