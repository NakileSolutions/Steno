//! `policy-hook`: the per-call budget and the hook entry points.

use super::*;

impl ReadOnlyPolicy {
    /// Increments the counter under an exclusive lock (parallel tool calls) and refuses beyond
    /// the budget.
    pub(super) fn count_call(&self) -> Decision {
        if self.max_tool_calls == 0 {
            return Decision::Allow;
        }
        let Some(f) = &self.counter_file else { return Decision::Allow };
        match bump_counter(f) {
            Err(e) => Decision::Deny(format!("compteur d'appels d'outils illisible ({e})")),
            Ok(n) if n > self.max_tool_calls => Decision::Deny(format!(
                "budget de {} appels d'outils atteint : réponds avec ce que tu as et propose « approfondir après la réunion »",
                self.max_tool_calls
            )),
            Ok(_) => Decision::Allow,
        }
    }
}

fn bump_counter(path: &Path) -> std::io::Result<u32> {
    use std::io::{Read, Seek};
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.lock()?;
    let mut s = String::new();
    f.read_to_string(&mut s)?;
    let n = s.trim().parse::<u32>().unwrap_or(0).saturating_add(1);
    f.seek(std::io::SeekFrom::Start(0))?;
    f.set_len(0)?;
    f.write_all(n.to_string().as_bytes())?;
    Ok(n)
}

/// Runs the hook and guarantees a denial (code 2) on error or panic: never any other code,
/// which the agent would treat as non-blocking.
pub(super) fn fail_closed(f: impl FnOnce() -> i32) -> i32 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(0) => 0,
        Ok(_) => 2,
        Err(_) => {
            let _ = writeln!(std::io::stderr(), "Refusé par Sténo (lecture seule) : erreur interne du crochet");
            2
        }
    }
}

/// Largest tool call read on the hook's standard input, in bytes.
const MAX_TOOL_CALL_BYTES: u64 = 4 * 1024 * 1024;

/// Longest the hook takes to answer, under the 30 s Claude Code waits for it: a version without
/// `onFailure` would let the call go on after its own timeout.
const ANSWER_WITHIN: std::time::Duration = std::time::Duration::from_secs(25);

/// What the hook writes on its standard output to approve a call. Nothing else approves it: the
/// run pre-approves no tool.
const APPROVAL: &str = r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"allow"}}"#;

/// Runs `f` on its own thread and denies (code 2) when it has not answered within `time`.
pub(super) fn within(time: std::time::Duration, f: impl FnOnce() -> i32 + Send + 'static) -> i32 {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().name("policy-hook".into()).spawn(move || {
        let _ = tx.send(fail_closed(f));
    });
    match spawned.ok().and_then(|_| rx.recv_timeout(time).ok()) {
        Some(code) => code,
        None => {
            let _ = writeln!(std::io::stderr(), "Refusé par Sténo (lecture seule) : le crochet n'a pas pu répondre à temps");
            2
        }
    }
}

/// Entry point of `<executable> policy-hook <file>`: reads the call on standard input
/// (4 MB at most), decides (see `hook_main`) and, when the call is allowed, says so on the
/// standard output.
pub fn hook_entry(policy_path: &Path) -> i32 {
    let policy_path = policy_path.to_path_buf();
    let code = within(ANSWER_WITHIN, move || {
        let Ok(buf) = crate::inbound::bytes::read_bounded(std::io::stdin(), MAX_TOOL_CALL_BYTES) else {
            let _ = writeln!(std::io::stderr(), "Sténo : appel d'outil illisible, refusé");
            return 2;
        };
        hook_main(&policy_path, &String::from_utf8_lossy(&buf))
    });
    // Written here, once the answer is in time: never after a denial.
    if code == 0 && writeln!(std::io::stdout(), "{APPROVAL}").is_err() {
        return 2;
    }
    code
}

/// "Before tool" hook: reads the call as JSON (`tool_name`, `tool_input`, `cwd`), returns the
/// exit code (0 = allowed, 2 = denied, reason on stderr). When in doubt, deny.
pub(crate) fn hook_main(policy_path: &Path, stdin: &str) -> i32 {
    fail_closed(|| {
        let policy = match ReadOnlyPolicy::read_from(policy_path) {
            Ok(p) => p,
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "Sténo : politique illisible ({e}), outil refusé");
                return 2;
            }
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(stdin) else {
            let _ = writeln!(std::io::stderr(), "Sténo : appel d'outil illisible, refusé");
            return 2;
        };
        let tool = v.get("tool_name").and_then(|t| t.as_str()).unwrap_or("");
        let input = v.get("tool_input").cloned().unwrap_or(serde_json::Value::Null);
        let cwd = v
            .get("cwd")
            .and_then(|c| c.as_str())
            .map(PathBuf::from)
            .or_else(|| policy.readable_dirs.first().cloned())
            .unwrap_or_else(|| PathBuf::from("/"));
        let decision = match policy.decide(tool, &input, &cwd) {
            // Charger un skill ne compte pas dans le budget d'appels.
            Decision::Allow if tool == "Skill" => Decision::Allow,
            Decision::Allow => policy.count_call(),
            d => d,
        };
        match decision {
            Decision::Allow => 0,
            Decision::Deny(reason) => {
                let _ = writeln!(std::io::stderr(), "Refusé par Sténo (lecture seule) : {reason}");
                2
            }
        }
    })
}
