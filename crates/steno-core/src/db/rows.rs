//! Shared row mappers, column lists and time helpers for the SQL queries.

use crate::model::*;
use rusqlite::Row;

/// Maintenant en UTC (RFC 3339, à la seconde) : comparable comme une chaîne.
pub(super) fn utc_now() -> String {
    utc_in(0)
}

/// Dans `secs` secondes, en UTC (RFC 3339), borné aux dates représentables.
pub fn utc_in(secs: i64) -> String {
    let bound = if secs < 0 { jiff::Timestamp::MIN } else { jiff::Timestamp::MAX };
    utc_rfc3339(jiff::Timestamp::now().checked_add(jiff::SignedDuration::from_secs(secs)).unwrap_or(bound))
}

/// `t` in UTC, RFC 3339 to the second with a `Z` (`2026-11-26T09:41:12Z`): compares as text.
pub(crate) fn utc_rfc3339(t: jiff::Timestamp) -> String {
    t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub(super) fn b(v: i64) -> bool {
    v != 0
}

pub(super) const MEETING_COLS: &str = "id, title, title_source, started_at, ended_at, status, confidential, \
     agent_provider, agent_session_id, correlation, call_app, project_id";

pub(super) fn meeting_row(r: &Row<'_>) -> rusqlite::Result<Meeting> {
    Ok(Meeting {
        id: r.get(0)?,
        title: r.get(1)?,
        title_source: r.get(2)?,
        started_at: r.get(3)?,
        ended_at: r.get(4)?,
        status: r.get(5)?,
        confidential: b(r.get(6)?),
        agent_provider: r.get(7)?,
        agent_session_id: r.get(8)?,
        correlation: r.get(9)?,
        call_app: r.get(10)?,
        project_id: r.get(11)?,
    })
}

pub(super) const SEGMENT_COLS: &str = "id, meeting_id, seq, ts, t0, t1, channel, speaker, text, private, is_echo, request_id";

pub(super) fn segment_row(r: &Row<'_>) -> rusqlite::Result<Segment> {
    Ok(Segment {
        id: r.get(0)?,
        meeting_id: r.get(1)?,
        seq: r.get(2)?,
        ts: r.get(3)?,
        t0: r.get(4)?,
        t1: r.get(5)?,
        channel: r.get(6)?,
        speaker: r.get(7)?,
        text: r.get(8)?,
        private: b(r.get(9)?),
        is_echo: b(r.get(10)?),
        request_id: r.get(11)?,
    })
}

pub(super) const REQUEST_COLS: &str = "id, meeting_id, created_at, origin, intent, query, context_seconds, tier, \
     status, started_at, finished_at, error, summary, answer_md, tools_used, project_id";

pub(super) fn request_row(r: &Row<'_>) -> rusqlite::Result<Request> {
    let tools: Option<String> = r.get(14)?;
    Ok(Request {
        id: r.get(0)?,
        meeting_id: r.get(1)?,
        created_at: r.get(2)?,
        origin: r.get(3)?,
        intent: r.get(4)?,
        query: r.get(5)?,
        context_seconds: r.get(6)?,
        tier: r.get(7)?,
        status: r.get(8)?,
        started_at: r.get(9)?,
        finished_at: r.get(10)?,
        error: r.get(11)?,
        summary: r.get(12)?,
        answer_md: r.get(13)?,
        tools_used: tools.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(),
        project_id: r.get(15)?,
    })
}

pub(super) fn report_row(r: &Row<'_>) -> rusqlite::Result<Report> {
    Ok(Report {
        meeting_id: r.get(0)?,
        markdown: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
        generated_at: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        provider: r.get(3)?,
        model: r.get(4)?,
        correlated: b(r.get::<_, Option<i64>>(5)?.unwrap_or(0)),
        version: r.get::<_, Option<i64>>(6)?.unwrap_or(1),
    })
}

pub(super) fn action_row(r: &Row<'_>) -> rusqlite::Result<Action> {
    Ok(Action {
        id: r.get(0)?,
        meeting_id: r.get(1)?,
        owner: r.get(2)?,
        text: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
        due: r.get(4)?,
        status: r.get::<_, Option<String>>(5)?.unwrap_or_else(|| "open".into()),
        meeting_title: None,
        meeting_started_at: None,
        owner_display_name: None,
        check: match r.get::<_, Option<CheckStatus>>(6)? {
            Some(status) => Some(ActionCheck {
                status,
                evidence: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                url: r.get(8)?,
                checked_at: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
            }),
            None => None,
        },
    })
}

pub(super) fn repo_row(r: &Row<'_>) -> rusqlite::Result<Repo> {
    Ok(Repo {
        id: r.get(0)?,
        label: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
        path: r.get(2)?,
        use_live: b(r.get(3)?),
        use_correlation: b(r.get(4)?),
        exclude_globs: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
    })
}

pub(super) fn connector_row(r: &Row<'_>) -> rusqlite::Result<Connector> {
    Ok(Connector {
        id: r.get(0)?,
        provider: r.get(1)?,
        name: r.get(2)?,
        status: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
        detected_at: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
        use_live: b(r.get(5)?),
        use_correlation: b(r.get(6)?),
        write_blockable: b(r.get(7)?),
    })
}

pub(super) const JOB_COLS: &str = "id, type, meeting_id, payload, status, attempts, created_at, error, claim, not_before";

pub(super) fn job_row(r: &Row<'_>) -> rusqlite::Result<Job> {
    let payload: Option<String> = r.get(3)?;
    Ok(Job {
        id: r.get(0)?,
        kind: r.get(1)?,
        meeting_id: r.get(2)?,
        payload: payload.and_then(|p| serde_json::from_str(&p).ok()).unwrap_or(serde_json::Value::Null),
        status: r.get(4)?,
        attempts: r.get(5)?,
        created_at: r.get(6)?,
        error: r.get(7)?,
        claim: r.get(8)?,
        not_before: r.get(9)?,
    })
}
