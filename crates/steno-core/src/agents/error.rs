//! Typed failures of an agent run. The job queue tells a cancelled run from a failed one and the
//! core recovers from a lost session by matching the variant, never the message text. `Display`
//! keeps the French messages that `i18n_messages::localize` translates.

use super::process::STDOUT_MAX_BYTES;
use std::fmt;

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
    /// The agent exited with a failure: exit code and the end of its stderr (or stdout).
    Exited { agent: &'static str, code: Option<i32>, output: String },
    /// The agent ran but reported an error itself (error result or error event).
    Reported { message: String },
}

impl AgentError {
    /// An error the agent reported itself, a lost session told apart.
    pub(crate) fn reported(message: String) -> AgentError {
        AgentError::Reported { message }.classified()
    }

    /// An exit with a failure, a lost session told apart.
    pub(crate) fn exited(agent: &'static str, code: Option<i32>, output: String) -> AgentError {
        AgentError::Exited { agent, code, output }.classified()
    }

    /// Agent CLIs report a session they cannot resume as an ordinary failure ("No conversation
    /// found with session ID …", "session … not found"): it becomes
    /// [`AgentError::SessionNotFound`], with the same message.
    fn classified(self) -> AgentError {
        match self {
            e @ (AgentError::Exited { .. } | AgentError::Reported { .. }) if session_lost(&e.to_string()) => {
                AgentError::SessionNotFound { message: e.to_string() }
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
            AgentError::Exited { agent, code, output } => write!(f, "{agent} a échoué (code {code:?}) : {output}"),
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
        assert_eq!(AgentError::exited("Gemini CLI", Some(2), "boom".into()).to_string(), "Gemini CLI a échoué (code Some(2)) : boom");
    }

    #[test]
    fn lost_session_is_told_apart() {
        let e = AgentError::exited("Claude Code", Some(1), "No conversation found with session ID: 42".into());
        assert!(matches!(e, AgentError::SessionNotFound { .. }));
        assert_eq!(e.to_string(), "Claude Code a échoué (code Some(1)) : No conversation found with session ID: 42");
        assert!(matches!(AgentError::reported("Session abc not found".into()), AgentError::SessionNotFound { .. }));
        assert!(matches!(AgentError::reported("rate limit".into()), AgentError::Reported { .. }));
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
