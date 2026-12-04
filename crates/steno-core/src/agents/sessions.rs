//! What the agent CLIs keep of a meeting's runs in their own session history, and how it is
//! removed when the meeting is deleted (`AgentAdapter::forget_sessions`).
//!
//! Best effort and conservative: an adapter only removes, inside its CLI's own session folder,
//! regular files that are unambiguously one of these runs (the session id Sténo recorded, or the
//! run folder the CLI itself recorded as its working directory). Symbolic links are neither
//! followed nor removed, and a failure is logged, never returned: deleting a meeting does not
//! depend on it.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

/// A run folder whose agent sessions are forgotten.
#[derive(Debug, Clone)]
pub(crate) struct RunTrace {
    /// The run folder (`runs/<meeting>`), still on disk: its resolved path is read too.
    pub run_dir: PathBuf,
    /// Session Sténo recorded for it: agent id, session id.
    pub session: Option<(String, String)>,
}

impl RunTrace {
    pub(crate) fn new(run_dir: PathBuf, provider: Option<&str>, session_id: Option<&str>) -> RunTrace {
        let session = provider.zip(session_id).map(|(p, s)| (p.to_string(), s.to_string()));
        RunTrace { run_dir, session }
    }

    /// The recorded session id, when it was made by `agent` and can only name a file (never a
    /// path).
    pub(crate) fn session_of(&self, agent: &str) -> Option<&str> {
        self.session.as_ref().filter(|(p, s)| p == agent && valid_session_id(s)).map(|(_, s)| s.as_str())
    }

    /// Paths of the run folder an agent may have recorded as its working directory: as given,
    /// and resolved (symbolic links in a parent folder).
    pub(crate) fn dir_forms(&self) -> Vec<String> {
        let mut v: Vec<String> = self.run_dir.to_str().map(String::from).into_iter().collect();
        if let Some(real) = std::fs::canonicalize(&self.run_dir).ok().and_then(|p| p.to_str().map(String::from))
            && !v.contains(&real)
        {
            v.push(real);
        }
        v
    }
}

/// A session id that can only name a file, and never be read as an option once on an agent's
/// command line: 1 to 128 characters among `A-Z a-z 0-9 _ -`, starting with a letter or a digit.
pub(crate) fn valid_session_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Removes `path` if it is a regular file (never a link). Returns whether it was removed.
pub(crate) fn remove_file(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_file() => match std::fs::remove_file(path) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("agent session file not removed ({}): {e}", path.display());
                false
            }
        },
        _ => false,
    }
}

/// Removes `path` and its content if it is a directory (never a link: `remove_dir_all` does not
/// follow the links it meets inside either).
pub(crate) fn remove_dir(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_dir() => match std::fs::remove_dir_all(path) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("agent session folder not removed ({}): {e}", path.display());
                false
            }
        },
        _ => false,
    }
}

/// Entries of `dir` that are themselves directories (links skipped), or files when `files`.
pub(crate) fn entries(dir: &Path, files: bool) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    rd.flatten()
        .filter(|e| e.file_type().is_ok_and(|t| if files { t.is_file() } else { t.is_dir() }))
        .filter_map(|e| Some((e.file_name().to_str()?.to_string(), e.path())))
        .collect()
}

/// The first JSON lines of a session file (at most `max_lines`, within the first 4 MiB).
pub(crate) fn first_json_lines(path: &Path, max_lines: usize) -> Vec<serde_json::Value> {
    let Ok(f) = std::fs::File::open(path) else { return vec![] };
    BufReader::new(f.take(4 << 20))
        .lines()
        .take(max_lines)
        .map_while(Result::ok)
        .filter_map(|l| serde_json::from_str(l.trim()).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_id_never_names_a_path() {
        for bad in ["", "..", "../x", "a/b", "a\\b", "x.jsonl", "a b", "-x", "--resume", "_x", &"a".repeat(129)] {
            assert!(!valid_session_id(bad), "{bad:?}");
        }
        assert!(valid_session_id("0b6f4c1e-9d2a-4f7e-8c3b-5a1d2e3f4a5b"));
        let t = RunTrace::new(PathBuf::from("/r"), Some("codex"), Some("../x"));
        assert_eq!(t.session_of("codex"), None);
        let t = RunTrace::new(PathBuf::from("/r"), Some("codex"), Some("abc"));
        assert_eq!(t.session_of("codex"), Some("abc"));
        assert_eq!(t.session_of("claude-code"), None, "made by another agent");
    }

    #[cfg(unix)]
    #[test]
    fn links_are_never_removed_nor_followed() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("target.jsonl");
        std::fs::write(&target, "x").unwrap();
        let link = d.path().join("link.jsonl");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(!remove_file(&link));
        assert!(!remove_dir(&link));
        assert!(link.exists() && target.exists());
        assert!(entries(d.path(), true).iter().all(|(n, _)| n != "link.jsonl"));
    }
}
