//! When the agent's quota is used up (issue #506): background jobs (summary, correlation, project
//! status, action check) wait for it to come back instead of failing, and the user reads a clear
//! message instead of the CLI's raw text. A live request fails at once: an answer an hour later is
//! useless.
//!
//! A deferred job goes back to `pending` with a `not_before` time: the reset time the CLI gave, or
//! an increasing backoff. Its payload keeps `quota: {agent, tries, since}`.

use crate::agents::AgentError;
use crate::core::Inner;
use crate::events::CoreEvent;
use crate::model::Job;
use anyhow::Result;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

/// Jobs that wait for the quota instead of failing.
pub(crate) const DEFERRED_KINDS: &[&str] = &["report", "correlate", crate::action_check::KIND, crate::project_status::KIND];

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
    pub kind: String,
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
        notify(inner, job, &deferred_notice(inner.lang(), agent, at, resets_at.is_some_and(|r| r > now), now, &TimeZone::system()));
    }
    Ok(Deferral::Done)
}

fn notify(inner: &Inner, job: &Job, body: &str) {
    let title = match job.kind.as_str() {
        "report" => inner.tr("⏳ Compte rendu en attente de quota", "⏳ Summary waiting for quota"),
        "correlate" => inner.tr("⏳ Corrélation en attente de quota", "⏳ Correlation waiting for quota"),
        crate::action_check::KIND => inner.tr("⏳ Vérification des actions en attente de quota", "⏳ Action check waiting for quota"),
        crate::project_status::KIND => inner.tr("⏳ État du projet en attente de quota", "⏳ Project status waiting for quota"),
        _ => return,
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
