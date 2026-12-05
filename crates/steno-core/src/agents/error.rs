//! Typed failures of an agent run. The job queue tells a cancelled run from a failed one, defers a
//! job whose agent ran out of quota, and the core recovers from a lost session, by matching the
//! variant, never the message text. `Display` keeps the French messages that
//! `i18n_messages::localize` translates.
//!
//! What each agent CLI prints when it runs out of quota is recognised here, and only here
//! ([`quota_exhausted`], [`quota_reset`]): see docs/adapters.md for the wording of each CLI.

use super::process::STDOUT_MAX_BYTES;
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ZonedDateTime};
use regex::Regex;
use std::fmt;
use std::sync::OnceLock;

/// Failure of an agent run that callers tell apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AgentError {
    /// The run was cancelled: by the user, because the meeting turned confidential, or at
    /// shutdown.
    Cancelled,
    /// The session the run resumed no longer exists in the agent CLI (purged); `message` is the
    /// failure as the agent reported it.
    SessionNotFound { message: String },
    /// The agent CLI is not installed: `agent` is its display name, `bin` its executable.
    NotFound { agent: &'static str, bin: &'static str },
    /// The run went over its time limit.
    TimedOut { agent: &'static str },
    /// The agent wrote more than the output limit, or one of its output lines was dropped:
    /// parsing what is left could give a wrong answer.
    OutputTooLarge { agent: &'static str },
    /// The agent exited with a failure: exit code (`None`: stopped by a signal) and the end of its
    /// stderr (`ProcOutput::failure`), empty when there was nothing usable.
    Exited { agent: &'static str, code: Option<i32>, output: String },
    /// The agent ran but reported an error itself (error result or error event).
    Reported { message: String },
    /// The user's plan or API quota is used up (usage limit, rate limit, credits): the agent will
    /// answer again later. `resets_at`: when, if the CLI said so.
    QuotaExhausted { agent: &'static str, resets_at: Option<Timestamp> },
}

impl AgentError {
    /// An error `agent` (display name) reported itself, a lost session and an exhausted quota
    /// told apart. The message is kept on a single line, cut at its limit
    /// (`output::reported_message`): it reaches the log, the interface and the database.
    pub(crate) fn reported(agent: &'static str, message: String) -> AgentError {
        AgentError::Reported { message: super::output::reported_message(&message) }.classified(agent)
    }

    /// An exit with a failure, a lost session and an exhausted quota told apart.
    pub(crate) fn exited(agent: &'static str, code: Option<i32>, output: String) -> AgentError {
        AgentError::Exited { agent, code, output }.classified(agent)
    }

    /// Agent CLIs report a session they cannot resume ("No conversation found with session ID …",
    /// "session … not found") and a used-up quota ("usage limit reached", 429…) as ordinary
    /// failures: they become [`AgentError::SessionNotFound`], with the same message, and
    /// [`AgentError::QuotaExhausted`], with the reset time when the CLI gave one.
    fn classified(self, agent: &'static str) -> AgentError {
        match self {
            e @ (AgentError::Exited { .. } | AgentError::Reported { .. }) => {
                let message = e.to_string();
                if session_lost(&message) {
                    AgentError::SessionNotFound { message }
                } else if quota_exhausted(&message) {
                    let resets_at = quota_reset(&message, &ZonedDateTime::now());
                    tracing::warn!(agent, resets_at = ?resets_at, "agent quota exhausted: {message}");
                    AgentError::QuotaExhausted { agent, resets_at }
                } else {
                    e
                }
            }
            e => e,
        }
    }

    /// The agent failure behind `err`, if any (context layers added on the way are skipped).
    pub(crate) fn find(err: &anyhow::Error) -> Option<&AgentError> {
        err.chain().find_map(|cause| cause.downcast_ref::<AgentError>())
    }

    /// `err` comes from a cancelled agent run.
    pub(crate) fn is_cancelled(err: &anyhow::Error) -> bool {
        matches!(AgentError::find(err), Some(AgentError::Cancelled))
    }
}

fn session_lost(message: &str) -> bool {
    let m = message.to_lowercase();
    m.contains("session") && (m.contains("not found") || m.contains("introuvable") || m.contains("no conversation"))
}

/// A constant pattern, compiled once.
fn pattern(cell: &'static OnceLock<Regex>, re: &str) -> &'static Regex {
    cell.get_or_init(|| {
        #[expect(clippy::expect_used, reason = "constant patterns, each one compiled by the unit tests below")]
        Regex::new(re).expect("invalid quota pattern")
    })
}

/// What the agent CLIs print when the user's plan or API quota is used up, lowercased:
/// - Claude Code: "Claude AI usage limit reached|<reset>", "You've hit your session limit ·
///   resets 3:45pm", "Credit balance is too low", "Request rejected (429)", "rate_limit_error";
/// - Codex: "You've hit your usage limit. … Try again at 3:05 PM.", "Quota exceeded. Check your plan
///   and billing details.", "rate limit exceeded", "Your workspace is out of credits";
/// - Gemini CLI (and Antigravity, on the same API): "You have exhausted your daily quota on this
///   model.", "RESOURCE_EXHAUSTED", "Please retry in 23.5s", 429;
/// - OpenCode and Grok Build pass their provider's error through: 429, "Too Many Requests",
///   "rate limit", "insufficient_quota", "exceeded your current quota".
///
/// Conservative on purpose: a context window that is too small or a server overload (529) is not a
/// quota.
const QUOTA_PHRASES: &[&str] = &[
    "usage limit",
    "limit reached",
    "rate limit",
    "rate_limit",
    "ratelimit",
    "quota",
    "resource_exhausted",
    "resource exhausted",
    "too many requests",
    "credit balance is too low",
    "out of credits",
    "credits ran out",
    "insufficient credits",
    "credits_balance",
    "spend cap",
    "spending cap",
    "spend limit",
    "exhausted your",
];

/// `message` says that the agent's quota is used up (see [`QUOTA_PHRASES`]).
pub(crate) fn quota_exhausted(message: &str) -> bool {
    static STATUS_429: OnceLock<Regex> = OnceLock::new();
    let m = message.to_lowercase().replace('\u{2019}', "'");
    QUOTA_PHRASES.iter().any(|p| m.contains(p))
        // "You've hit your session limit", "You've hit your weekly limit".
        || (m.contains("hit your") && m.contains("limit"))
        || pattern(&STATUS_429, r"(?:status|code|error|http|rejected)\W{0,4}429\b|\b429\W{0,3}(?:too many|rate)|\(429\)").is_match(&m)
}

/// Longest wait an agent CLI announces (a weekly limit), with a margin: a reset time further away
/// is misread.
const MAX_RESET_WAIT: SignedDuration = SignedDuration::from_hours(8 * 24);

/// When the quota resets, if the CLI said so: a Unix time ("usage limit reached|1764943200"), a
/// delay ("Please retry in 23.5s", "try again in 2 hours 5 minutes") or a clock time ("resets
/// 3:45pm", "resets Mon 12:00am", "reset at 3pm (Europe/Paris)", "Try again at 3:05 PM", "try
/// again at Sep 12th, 2026 3:05 PM"). A clock time without a time zone is read in `now`'s, and the
/// next such time is taken. `None` for a time already past or more than 8 days away.
pub(crate) fn quota_reset(message: &str, now: &ZonedDateTime) -> Option<Timestamp> {
    let t = unix_reset(message).or_else(|| delay_reset(message, now)).or_else(|| clock_reset(message, now))?;
    let wait = t.duration_since(now.timestamp());
    (wait > SignedDuration::ZERO && wait <= MAX_RESET_WAIT).then_some(t)
}

fn unix_reset(message: &str) -> Option<Timestamp> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let c = pattern(&RE, r"(?i)limit reached\|(\d{9,11})\b").captures(message)?;
    Timestamp::from_second(c[1].parse().ok()?).ok()
}

/// Units of a delay, longest spelling first.
const UNIT: &str = r"(?:ms|milliseconds?|seconds?|secs?|s|minutes?|mins?|m|hours?|hrs?|h|days?|d)\b";

fn delay_reset(message: &str, now: &ZonedDateTime) -> Option<Timestamp> {
    static DELAY: OnceLock<Regex> = OnceLock::new();
    static PART: OnceLock<Regex> = OnceLock::new();
    let delay = pattern(&DELAY, &format!(r"(?i)(?:retry|try again)\s+(?:in|after)\s+((?:\d+(?:\.\d+)?\s*{UNIT}[\s,]*(?:and\s+)?)+)"));
    let part = pattern(&PART, &format!(r"(?i)(\d+(?:\.\d+)?)\s*({UNIT})"));
    let c = delay.captures(message)?;
    let mut ms = 0f64;
    for p in part.captures_iter(&c[1]) {
        let n: f64 = p[1].parse().ok()?;
        let factor = match p[2].to_lowercase().as_str() {
            "ms" | "millisecond" | "milliseconds" => 1.0,
            u if u.starts_with('s') => 1_000.0,
            u if u.starts_with('m') => 60_000.0,
            u if u.starts_with('h') => 3_600_000.0,
            _ => 86_400_000.0,
        };
        ms += n * factor;
    }
    // Whole seconds, rounded up. Bounded by `MAX_RESET_WAIT` in `quota_reset`; a huge delay
    // saturates instead of wrapping.
    #[expect(clippy::cast_possible_truncation, reason = "a float-to-integer `as` saturates, and the value is capped at i64::MAX")]
    let secs = (ms / 1_000.0).ceil().min(i64::MAX as f64) as i64;
    now.timestamp().checked_add(SignedDuration::from_secs(secs)).ok()
}

fn clock_reset(message: &str, now: &ZonedDateTime) -> Option<Timestamp> {
    static CODEX: OnceLock<Regex> = OnceLock::new();
    static CLAUDE: OnceLock<Regex> = OnceLock::new();
    let codex = pattern(
        &CODEX,
        r"(?i)try again at\s+(?:([a-z]{3})[a-z]*\.?\s+(\d{1,2})(?:st|nd|rd|th)?,?\s+(\d{4})\s+)?(\d{1,2}):(\d{2})\s*([ap]\.?m\.?)",
    );
    if let Some(c) = codex.captures(message) {
        let hour = hour24(c[4].parse().ok()?, Some(&c[6]))?;
        let minute: i8 = c[5].parse().ok()?;
        if let (Some(month), Some(day), Some(year)) = (c.get(1), c.get(2), c.get(3)) {
            let date = Date::new(year.as_str().parse().ok()?, month_number(month.as_str())?, day.as_str().parse().ok()?).ok()?;
            return date.at(hour, minute, 0, 0).to_zoned_datetime(now.time_zone().clone()).ok().map(|z| z.timestamp());
        }
        return next_clock_time(now, now.time_zone().clone(), None, hour, minute);
    }
    let claude = pattern(
        &CLAUDE,
        r"(?i)\bresets?\s+(?:at\s+)?(?:(mon|tue|wed|thu|fri|sat|sun)[a-z]*\.?\s+)?(\d{1,2})(?::(\d{2}))?\s*([ap]\.?m\.?)?(?:\s*\(([a-z_]+(?:/[a-z0-9_+-]+)+)\))?",
    );
    let c = claude.captures(message)?;
    // A bare number ("resets 5 hours from now") is no clock time.
    if c.get(3).is_none() && c.get(4).is_none() {
        return None;
    }
    let hour = hour24(c[2].parse().ok()?, c.get(4).map(|m| m.as_str()))?;
    let minute: i8 = c.get(3).map_or(Some(0), |m| m.as_str().parse().ok())?;
    let tz = c.get(5).and_then(|z| TimeZone::get(z.as_str()).ok()).unwrap_or_else(|| now.time_zone().clone());
    next_clock_time(now, tz, c.get(1).and_then(|d| weekday(d.as_str())), hour, minute)
}

/// 24-hour clock hour of `hour` read with its "am" / "pm" (none: already 24-hour).
fn hour24(hour: i8, meridiem: Option<&str>) -> Option<i8> {
    let Some(m) = meridiem else { return (0..24).contains(&hour).then_some(hour) };
    if !(1..=12).contains(&hour) {
        return None;
    }
    let pm = m.to_lowercase().starts_with('p');
    Some(hour % 12 + if pm { 12 } else { 0 })
}

fn month_number(name: &str) -> Option<i8> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let name = name.to_lowercase();
    MONTHS.iter().position(|m| *m == name).and_then(|i| i8::try_from(i + 1).ok())
}

fn weekday(name: &str) -> Option<Weekday> {
    Some(match name.to_lowercase().get(..3)? {
        "mon" => Weekday::Monday,
        "tue" => Weekday::Tuesday,
        "wed" => Weekday::Wednesday,
        "thu" => Weekday::Thursday,
        "fri" => Weekday::Friday,
        "sat" => Weekday::Saturday,
        "sun" => Weekday::Sunday,
        _ => return None,
    })
}

/// The next `hour:minute` in `tz` after `now`, on `day` if given.
fn next_clock_time(now: &ZonedDateTime, tz: TimeZone, day: Option<Weekday>, hour: i8, minute: i8) -> Option<Timestamp> {
    let today = now.timestamp().to_zoned_datetime(tz.clone()).date();
    (0..=7).find_map(|offset: i64| {
        let date = today.checked_add(jiff::Span::new().days(offset)).ok()?;
        if day.is_some_and(|d| d != date.weekday()) {
            return None;
        }
        let t = date.at(hour, minute, 0, 0).to_zoned_datetime(tz.clone()).ok()?.timestamp();
        (t > now.timestamp()).then_some(t)
    })
}

impl fmt::Display for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AgentError::Cancelled => f.write_str("annulée"),
            AgentError::SessionNotFound { message } | AgentError::Reported { message } => f.write_str(message),
            AgentError::NotFound { agent, bin } => write!(f, "{agent} (« {bin} ») introuvable"),
            AgentError::TimedOut { agent } => write!(f, "{agent} : délai dépassé"),
            AgentError::OutputTooLarge { agent } => {
                write!(f, "{agent} : sortie trop volumineuse (plus de {} Mio)", STDOUT_MAX_BYTES / (1024 * 1024))
            }
            AgentError::Exited { agent, code, output } => {
                let output = if output.is_empty() { "aucun message d'erreur" } else { output };
                match code {
                    Some(code) => write!(f, "{agent} a échoué (code {code}) : {output}"),
                    None => write!(f, "{agent} a échoué (arrêt par un signal) : {output}"),
                }
            }
            AgentError::QuotaExhausted { agent, .. } => write!(f, "{agent} : quota épuisé"),
        }
    }
}

impl std::error::Error for AgentError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_unchanged() {
        assert_eq!(AgentError::Cancelled.to_string(), "annulée");
        assert_eq!(AgentError::NotFound { agent: "Claude Code", bin: "claude" }.to_string(), "Claude Code (« claude ») introuvable");
        assert_eq!(AgentError::TimedOut { agent: "Codex" }.to_string(), "Codex : délai dépassé");
        assert_eq!(AgentError::OutputTooLarge { agent: "Codex" }.to_string(), "Codex : sortie trop volumineuse (plus de 16 Mio)");
        assert_eq!(AgentError::exited("Gemini CLI", Some(2), "boom".into()).to_string(), "Gemini CLI a échoué (code 2) : boom");
        assert_eq!(AgentError::exited("Codex", Some(1), "x".into()).to_string(), "Codex a échoué (code 1) : x");
        // Killed by a signal (no exit code), with nothing on stderr.
        assert_eq!(
            AgentError::exited("Codex", None, String::new()).to_string(),
            "Codex a échoué (arrêt par un signal) : aucun message d'erreur"
        );
    }

    #[test]
    fn lost_session_is_told_apart() {
        let e = AgentError::exited("Claude Code", Some(1), "No conversation found with session ID: 42".into());
        assert!(matches!(e, AgentError::SessionNotFound { .. }));
        assert_eq!(e.to_string(), "Claude Code a échoué (code 1) : No conversation found with session ID: 42");
        assert!(matches!(AgentError::reported("Codex", "Session abc not found".into()), AgentError::SessionNotFound { .. }));
        assert!(matches!(AgentError::reported("Codex", "model not supported".into()), AgentError::Reported { .. }));
    }

    /// Thursday 3 December 2026, 10:00 in Paris (09:00 UTC).
    fn paris_morning() -> ZonedDateTime {
        "2026-12-03T10:00:00[Europe/Paris]".parse().unwrap()
    }

    fn at(s: &str) -> Timestamp {
        s.parse::<ZonedDateTime>().unwrap().timestamp()
    }

    #[test]
    fn quota_patterns_compile_and_stay_conservative() {
        for quota in [
            "Claude AI usage limit reached|1764943200",
            "You’ve hit your weekly limit · resets Mon 12:00am",
            "Credit balance is too low",
            "Request rejected (429)",
            "API Error: 429 {\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\"}}",
            "Quota exceeded. Check your plan and billing details.",
            "status: 429 Too Many Requests",
            "[API Error: RESOURCE_EXHAUSTED]",
            "Your workspace is out of credits. Add credits to continue.",
        ] {
            assert!(quota_exhausted(quota), "{quota}");
        }
        for other in [
            "prompt is too long: context window exceeded",
            "API Error: Repeated 529 Overloaded errors",
            "not logged in",
            "ticket NOVA-429 not found",
            "boom",
        ] {
            assert!(!quota_exhausted(other), "{other}");
        }
        // Every pattern compiles (they are only built on first use).
        let now = paris_morning();
        for m in ["limit reached|1", "retry in 1s", "try again at 1:00 PM", "resets 1pm"] {
            let _ = quota_reset(m, &now);
        }
    }

    #[test]
    fn reset_time_read_from_each_wording() {
        let now = paris_morning();
        // Claude Code, Unix time.
        assert_eq!(quota_reset("Claude AI usage limit reached|1796374800", &now), Some(Timestamp::from_second(1796374800).unwrap()));
        // Claude Code, clock time: later today, tomorrow once past, a weekday, a named time zone.
        assert_eq!(quota_reset("You've hit your session limit · resets 3:45pm", &now), Some(at("2026-12-03T15:45:00[Europe/Paris]")));
        assert_eq!(quota_reset("You've hit your session limit · resets 9am", &now), Some(at("2026-12-04T09:00:00[Europe/Paris]")));
        assert_eq!(quota_reset("You've hit your weekly limit · resets Mon 12:00am", &now), Some(at("2026-12-07T00:00:00[Europe/Paris]")));
        assert_eq!(
            quota_reset("Claude usage limit reached. Your limit will reset at 3pm (America/New_York).", &now),
            Some(at("2026-12-03T15:00:00[America/New_York]"))
        );
        // Codex: today's time, or a full date.
        assert_eq!(quota_reset("You've hit your usage limit. Try again at 3:05 PM.", &now), Some(at("2026-12-03T15:05:00[Europe/Paris]")));
        assert_eq!(
            quota_reset("You've hit your usage limit. Upgrade to Plus, or try again at Dec 5th, 2026 1:30 AM.", &now),
            Some(at("2026-12-05T01:30:00[Europe/Paris]"))
        );
        // Gemini CLI and generic delays.
        assert_eq!(
            quota_reset("Quota exceeded for quota metric. Please retry in 23.5s.", &now),
            Some(at("2026-12-03T10:00:24[Europe/Paris]"))
        );
        assert_eq!(quota_reset("rate limit exceeded, try again in 2 hours 5 minutes", &now), Some(at("2026-12-03T12:05:00[Europe/Paris]")));
        // Nothing usable: none, past, too far away, or no clock time.
        for none in [
            "You have exhausted your daily quota on this model.",
            "Claude AI usage limit reached|1600000000",
            "rate limit, retry in 30 days",
            "resets 5 hours from now",
            "resets 13pm",
        ] {
            assert_eq!(quota_reset(none, &now), None, "{none}");
        }
    }

    #[test]
    fn quota_is_told_apart_with_its_reset_time() {
        let e = AgentError::exited("Gemini CLI", Some(1), "Error: You have exhausted your daily quota on this model.".into());
        assert_eq!(e, AgentError::QuotaExhausted { agent: "Gemini CLI", resets_at: None });
        assert_eq!(e.to_string(), "Gemini CLI : quota épuisé");
        let e = AgentError::reported("Claude Code", "Claude AI usage limit reached|4102444800".into());
        assert!(matches!(e, AgentError::QuotaExhausted { agent: "Claude Code", .. }));
        // A lost session stays a lost session.
        assert!(matches!(AgentError::reported("Codex", "session s-1 not found (rate limit)".into()), AgentError::SessionNotFound { .. }));
    }

    #[test]
    fn a_reported_error_is_one_bounded_line() {
        let e = AgentError::reported("Codex", format!("stream error:\n\u{1b}[2J{}\r\nend", "x".repeat(5_000)));
        let AgentError::Reported { message } = &e else { panic!("a reported error: {e:?}") };
        assert!(crate::inbound::text::is_single_line(message), "{message:?}");
        assert!(message.starts_with("stream error: [2Jxxx") && message.ends_with('…'));
        assert_eq!(message.chars().count(), super::super::output::MESSAGE_MAX_CHARS + 1);
        // Still told apart once cleaned.
        let e = AgentError::reported("Claude Code", "Claude AI usage limit reached|4102444800\n".into());
        assert!(matches!(e, AgentError::QuotaExhausted { agent: "Claude Code", .. }));
        let e = AgentError::reported("Codex", "session\nth-1 not found".into());
        assert_eq!(e, AgentError::SessionNotFound { message: "session th-1 not found".into() });
    }

    #[test]
    fn cancellation_is_read_from_the_type_not_the_text() {
        let cancelled = anyhow::Error::new(AgentError::Cancelled).context("compte rendu");
        assert!(AgentError::is_cancelled(&cancelled));
        // An agent whose own output mentions "annulée" failed: it was not cancelled.
        let failed = anyhow::Error::new(AgentError::exited("Codex", Some(1), "réunion annulée par l'organisateur".into()));
        assert!(!AgentError::is_cancelled(&failed));
        assert!(!AgentError::is_cancelled(&anyhow::anyhow!("annulée")));
    }
}
