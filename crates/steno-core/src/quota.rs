//! When the agent's quota is used up (issue #506): background jobs (summary, correlation, project
//! status, action check) wait for it to come back instead of failing, and the user reads a clear
//! message instead of the CLI's raw text. A live request fails at once: an answer an hour later is
//! useless.
//!
//! A deferred job goes back to `pending` with a `not_before` time: the reset time the CLI gave, or
//! an increasing backoff. Its payload keeps `quota: {agent, tries, since}`.
//!
//! Text only goes to the agent the user picked (`AGENTS.md` rule 3), so another agent is never
//! chosen behind their back: a job is handed to another one (payload `agent`) only when the user
//! picks it for this summary (`Core::retry_with_agent`), or when they turned on a backup agent in
//! Settings (`agent.quota_backup`, off by default). Never for a confidential meeting or project, and
//! under the same read-only policy as any run.

use crate::agents::AgentError;
use crate::core::Inner;
use crate::events::CoreEvent;
use crate::model::{Job, JobKind};
use anyhow::Result;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

/// Jobs that wait for the quota instead of failing. A live request never waits.
pub(crate) const fn waits_for_quota(kind: JobKind) -> bool {
    match kind {
        JobKind::Report | JobKind::Correlate | JobKind::CheckActions | JobKind::ProjectStatus => true,
        JobKind::Request | JobKind::Diarize | JobKind::Control | JobKind::Export => false,
    }
}

/// Waits, in minutes, before the next try when the CLI gave no reset time: 15 min, 30 min, 1 h,
/// then every 2 h.
const BACKOFF_MIN: [i64; 4] = [15, 30, 60, 120];

/// A job still waiting after this long fails: the quota is not what blocks it (the longest limit
/// the CLIs announce is weekly).
const GIVE_UP_AFTER: SignedDuration = SignedDuration::from_hours(8 * 24);

/// Margin after the announced reset time, so that the next try does not come a moment too early.
const RESET_MARGIN: SignedDuration = SignedDuration::from_secs(60);

/// A meeting's summary or correlation waiting for the agent's quota (`MeetingContext.quota`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuotaWait {
    /// `report` or `correlate`.
    pub kind: JobKind,
    /// Display name of the agent whose quota is used up.
    pub agent: String,
    /// Next try (UTC, RFC 3339).
    pub until: String,
}

/// The agent whose quota is used up behind `err`, and when it resets if the CLI said so.
pub(crate) fn exhausted(err: &anyhow::Error) -> Option<(&'static str, Option<Timestamp>)> {
    match AgentError::find(err) {
        Some(AgentError::QuotaExhausted { agent, resets_at }) => Some((agent, *resets_at)),
        _ => None,
    }
}

tokio::task_local! {
    /// Agent the running job was handed to (payload `agent`).
    static JOB_AGENT: String;
}

/// Runs `job` with the agent it was handed to, if any: every settings read of the job (which agent
/// runs it, which agent its summary is credited to) sees that agent for every use.
pub(crate) async fn with_job_agent<F: Future>(job: &Job, run: F) -> F::Output {
    match job.payload.get("agent").and_then(|a| a.as_str()).filter(|a| !a.is_empty()) {
        Some(agent) => JOB_AGENT.scope(agent.to_string(), run).await,
        None => run.await,
    }
}

/// The agent the running job was handed to (see [`with_job_agent`]).
pub(crate) fn job_agent() -> Option<String> {
    JOB_AGENT.try_with(Clone::clone).ok()
}

/// Whether the job works on a confidential meeting or project. Fails closed: what cannot be read
/// counts as confidential.
fn confidential(inner: &Inner, job: &Job) -> bool {
    let read = || -> Result<bool> {
        let meeting = job.meeting_id.as_deref().map(|m| inner.db.get_meeting(m)).transpose()?.flatten();
        if meeting.as_ref().is_some_and(|m| m.confidential) {
            return Ok(true);
        }
        let project = meeting.as_ref().and_then(|m| m.project_id).or_else(|| job.payload.get("project_id").and_then(|v| v.as_i64()));
        Ok(match project {
            Some(p) => inner.db.get_project(p)?.is_none_or(|p| p.confidential),
            None => false,
        })
    };
    read().unwrap_or(true)
}

/// Whether a waiting job may be handed to `agent` (id): a known agent, installed, not `custom` (its
/// output cannot be read, nor its tools held to the read-only policy), and not the one out of quota
/// (`failing`, display name).
pub(crate) async fn usable_agent(agent: &str, failing: &str) -> bool {
    if agent == "custom" {
        return false;
    }
    let Some(adapter) = crate::agents::adapter_for(agent, "") else { return false };
    if adapter.display_name() == failing {
        return false;
    }
    let found = adapter.detect().await;
    found.installed && found.error.is_none()
}

/// The backup agent the job goes to now that `failing` (display name) is out of quota: the one set
/// in Settings, when it is on, installed and another agent, the job was not already handed to
/// another agent, and nothing confidential is involved. The local AI only takes summaries.
pub(crate) async fn backup_for(inner: &Inner, job: &Job, failing: &str) -> Option<String> {
    let backup = inner.settings().agent.quota_backup.trim().to_string();
    if backup.is_empty() || !backup_takes(&backup, job.kind) || job.payload.get("agent").is_some() || confidential(inner, job) {
        return None;
    }
    // The local AI: the model chosen in the settings must be there, not just any model.
    if backup == crate::local_model::AGENT_ID && !inner.local_ready() {
        return None;
    }
    usable_agent(&backup, failing).await.then_some(backup)
}

/// The backup agent takes jobs of this kind: the deferred ones, and only summaries for the local
/// AI (the other jobs wait for the quota).
pub(crate) fn backup_takes(backup: &str, kind: JobKind) -> bool {
    waits_for_quota(kind) && (backup != crate::local_model::AGENT_ID || kind == JobKind::Report)
}

/// Hands the job waiting for the quota to `agent`, which runs it now: the backup agent set in
/// Settings, after the first agent ran out of quota.
pub(crate) fn hand_over(inner: &Inner, job: &Job, failing: &str, agent: &str, error: &str) -> Result<()> {
    let mut payload = job.payload.clone();
    if let Some(fields) = payload.as_object_mut() {
        fields.insert("agent".into(), agent.into());
    }
    if inner.db.defer_job(job, &payload, &crate::db::utc_in(0), error)? {
        tracing::info!(job = job.id, kind = %job.kind, agent, "job handed to the backup agent");
        let name = crate::agents::adapter_for(agent, "").map_or_else(|| agent.to_string(), |a| a.display_name().to_string());
        let body = inner.tr(
            &format!("Quota de {failing} épuisé : confié à {name}, l'agent de secours choisi dans les réglages."),
            &format!("{failing} quota exhausted: handed to {name}, the backup agent chosen in Settings."),
        );
        notify(inner, job, Notice::HandedOver, &body);
        if job.meeting_id.is_some() {
            inner.emit(CoreEvent::MeetingsChanged);
        }
        inner.jobs_notify.notify_one();
    }
    Ok(())
}

/// `t` plus `d`, saturating at the last representable time.
fn plus(t: Timestamp, d: SignedDuration) -> Timestamp {
    t.saturating_add(d).unwrap_or(Timestamp::MAX)
}

/// When to try again: just after the reset time when it is known and to come, else after the
/// backoff for the `tries`-th deferral (0 for the first one).
pub(crate) fn retry_at(now: Timestamp, resets_at: Option<Timestamp>, tries: u64) -> Timestamp {
    let soonest = plus(now, RESET_MARGIN);
    if let Some(reset) = resets_at.filter(|r| *r > now) {
        return plus(reset, RESET_MARGIN).max(soonest);
    }
    let minutes = BACKOFF_MIN[usize::try_from(tries).unwrap_or(usize::MAX).min(BACKOFF_MIN.len() - 1)];
    plus(now, SignedDuration::from_mins(minutes))
}

/// "à 15 h 00" / "at 3:00 PM", with the day when it is not today in `tz`.
fn when(lang: &str, t: Timestamp, now: Timestamp, tz: &TimeZone) -> String {
    let local = t.to_zoned_datetime(tz.clone());
    let today = local.date() == now.to_zoned_datetime(tz.clone()).date();
    match (lang == "en", today) {
        (true, true) => local.strftime("at %-I:%M %p").to_string(),
        (true, false) => local.strftime("on %b %-d at %-I:%M %p").to_string(),
        (false, true) => local.strftime("à %-H h %M").to_string(),
        (false, false) => local.strftime("le %d/%m à %-H h %M").to_string(),
    }
}

/// "30 min", "2 h".
fn wait_text(minutes: i64) -> String {
    if minutes < 60 { format!("{minutes} min") } else { format!("{} h", minutes / 60) }
}

/// What the user reads when a background job waits for the quota.
pub(crate) fn deferred_notice(lang: &str, agent: &str, at: Timestamp, reset_known: bool, now: Timestamp, tz: &TimeZone) -> String {
    if reset_known {
        let w = when(lang, at, now, tz);
        crate::i18n::tr(
            lang,
            &format!("Quota de {agent} épuisé : nouvel essai automatique {w}."),
            &format!("{agent} quota exhausted: automatic retry {w}."),
        )
    } else {
        let w = wait_text((at.duration_since(now).as_secs() + 30) / 60);
        crate::i18n::tr(
            lang,
            &format!("Quota de {agent} épuisé : nouvel essai dans {w}."),
            &format!("{agent} quota exhausted: next try in {w}."),
        )
    }
}

/// What the user reads when a live request hits the quota.
pub(crate) fn request_notice(lang: &str, agent: &str, resets_at: Option<Timestamp>, now: Timestamp, tz: &TimeZone) -> String {
    let (fr_reset, en_reset) = match resets_at {
        Some(t) => (format!(" (réinitialisation {})", when("fr", t, now, tz)), format!(" (resets {})", when("en", t, now, tz))),
        None => (String::new(), String::new()),
    };
    crate::i18n::tr(
        lang,
        &format!("Quota de {agent} épuisé{fr_reset}. Réessayez plus tard ou choisissez un autre agent dans les réglages."),
        &format!("{agent} quota exhausted{en_reset}. Try again later or pick another agent in Settings."),
    )
}

/// What becomes of a background job whose agent ran out of quota.
pub(crate) enum Deferral {
    /// Queued again for later, or its run was over meanwhile: nothing more to do.
    Done,
    /// It waited too long already: it fails as any other job.
    GiveUp,
}

/// Puts `job` back in the queue until the quota comes back, and tells the user the first time.
pub(crate) fn defer(inner: &Inner, job: &Job, agent: &'static str, resets_at: Option<Timestamp>, error: &str) -> Result<Deferral> {
    let now = Timestamp::now();
    let previous = job.payload.get("quota");
    let tries = previous.and_then(|q| q.get("tries")).and_then(|t| t.as_u64()).unwrap_or(0);
    let since = previous
        .and_then(|q| q.get("since"))
        .and_then(|s| s.as_str())
        .and_then(steno_protocol::parse_rfc3339)
        .map_or(now, |d| d.timestamp());
    if now.duration_since(since) > GIVE_UP_AFTER {
        return Ok(Deferral::GiveUp);
    }
    let at = retry_at(now, resets_at, tries);
    let mut payload = job.payload.clone();
    if let Some(fields) = payload.as_object_mut() {
        fields.insert("quota".into(), serde_json::json!({ "agent": agent, "tries": tries + 1, "since": crate::db::utc_rfc3339(since) }));
        // Once the quota is back, the job goes to the agent the user chose again.
        fields.remove("agent");
    }
    let until = crate::db::utc_rfc3339(at);
    if !inner.db.defer_job(job, &payload, &until, error)? {
        return Ok(Deferral::Done);
    }
    tracing::info!(job = job.id, kind = %job.kind, until = %until, tries = tries + 1, "job waits for the agent's quota");
    if job.meeting_id.is_some() {
        inner.emit(CoreEvent::MeetingsChanged);
    }
    if tries == 0 {
        let mut body = deferred_notice(inner.lang(), agent, at, resets_at.is_some_and(|r| r > now), now, &TimeZone::system());
        if job.meeting_id.is_some() {
            body.push(' ');
            body.push_str(
                &inner.tr(
                    "Ouvrez la réunion pour réessayer ou choisir un autre agent.",
                    "Open the meeting to try again or pick another agent.",
                ),
            );
        }
        notify(inner, job, Notice::Waiting, &body);
    }
    Ok(Deferral::Done)
}

/// What a quota notification tells.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Notice {
    /// The job waits for the quota.
    Waiting,
    /// The job went to the backup agent.
    HandedOver,
}

fn notify(inner: &Inner, job: &Job, notice: Notice, body: &str) {
    let title = match (job.kind, notice) {
        (JobKind::Request | JobKind::Diarize | JobKind::Control | JobKind::Export, _) => return,
        (JobKind::Report | JobKind::Correlate | JobKind::CheckActions | JobKind::ProjectStatus, Notice::HandedOver) => {
            inner.tr("🔁 Agent de secours", "🔁 Backup agent")
        }
        (JobKind::Report, Notice::Waiting) => inner.tr("⏳ Compte rendu en attente de quota", "⏳ Summary waiting for quota"),
        (JobKind::Correlate, Notice::Waiting) => inner.tr("⏳ Corrélation en attente de quota", "⏳ Correlation waiting for quota"),
        (JobKind::CheckActions, Notice::Waiting) => {
            inner.tr("⏳ Vérification des actions en attente de quota", "⏳ Action check waiting for quota")
        }
        (JobKind::ProjectStatus, Notice::Waiting) => {
            inner.tr("⏳ État du projet en attente de quota", "⏳ Project status waiting for quota")
        }
    };
    let project = job.payload.get("project_id").and_then(|v| v.as_i64());
    inner.emit(CoreEvent::Notify {
        title,
        body: body.to_string(),
        route: match (&job.meeting_id, project) {
            (Some(m), _) => Some(format!("/meetings/{m}")),
            (None, Some(p)) => Some(format!("/projects/{p}")),
            (None, None) => None,
        },
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_local_ai_backs_up_summaries_only() {
        assert!(backup_takes("local", JobKind::Report));
        for kind in [JobKind::Correlate, JobKind::CheckActions, JobKind::ProjectStatus, JobKind::Request] {
            assert!(!backup_takes("local", kind), "{kind}");
        }
        assert!(backup_takes("codex", JobKind::Correlate));
        assert!(!backup_takes("codex", JobKind::Request), "live requests never wait");
    }

    use super::*;

    fn t(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn retry_follows_the_reset_time_else_the_backoff() {
        let now = t("2026-12-04T13:00:00Z");
        assert_eq!(retry_at(now, Some(t("2026-12-04T14:00:00Z")), 0), t("2026-12-04T14:01:00Z"));
        // A reset time already past or just now: not before a minute.
        assert_eq!(retry_at(now, Some(t("2026-12-04T12:00:00Z")), 0), t("2026-12-04T13:15:00Z"));
        assert_eq!(retry_at(now, Some(t("2026-12-04T13:00:10Z")), 0), t("2026-12-04T13:01:10Z"));
        let backoff: Vec<_> = (0..6).map(|n| retry_at(now, None, n).duration_since(now).as_mins()).collect();
        assert_eq!(backoff, [15, 30, 60, 120, 120, 120]);
    }

    #[test]
    fn notices_in_both_languages() {
        let tz = TimeZone::get("Europe/Paris").unwrap();
        let now = t("2026-12-04T13:00:00Z");
        let at = t("2026-12-04T14:00:00Z");
        assert_eq!(
            deferred_notice("fr", "Claude Code", at, true, now, &tz),
            "Quota de Claude Code épuisé : nouvel essai automatique à 15 h 00."
        );
        assert_eq!(deferred_notice("en", "Claude Code", at, true, now, &tz), "Claude Code quota exhausted: automatic retry at 3:00 PM.");
        let later = t("2026-12-07T08:30:00Z");
        assert_eq!(deferred_notice("en", "Codex", later, true, now, &tz), "Codex quota exhausted: automatic retry on Dec 7 at 9:30 AM.");
        assert_eq!(
            deferred_notice("fr", "Codex", later, true, now, &tz),
            "Quota de Codex épuisé : nouvel essai automatique le 07/12 à 9 h 30."
        );
        let backoff = t("2026-12-04T13:30:00Z");
        assert_eq!(deferred_notice("fr", "Gemini CLI", backoff, false, now, &tz), "Quota de Gemini CLI épuisé : nouvel essai dans 30 min.");
        assert_eq!(
            deferred_notice("en", "Gemini CLI", t("2026-12-04T15:00:00Z"), false, now, &tz),
            "Gemini CLI quota exhausted: next try in 2 h."
        );
        assert_eq!(
            request_notice("fr", "Codex", Some(at), now, &tz),
            "Quota de Codex épuisé (réinitialisation à 15 h 00). Réessayez plus tard ou choisissez un autre agent dans les réglages."
        );
        assert_eq!(
            request_notice("en", "Codex", None, now, &tz),
            "Codex quota exhausted. Try again later or pick another agent in Settings."
        );
    }
}
