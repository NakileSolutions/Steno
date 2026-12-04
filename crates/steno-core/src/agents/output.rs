//! What Sténo keeps of an agent CLI's output once an adapter has parsed it (docs/contracts.md §9,
//! Agent outputs): the answer, the session id, the tools called and the model of a run, and the
//! lists of models and connectors a CLI prints. Every adapter's result goes through here before
//! it reaches the database, the interface, the log or a later prompt; how the output itself is
//! read (lines, sizes) is `process`.

use super::process::STDOUT_MAX_BYTES;
use super::sessions::valid_session_id;
use super::{AgentError, McpServer, ModelInfo, RunResult};
use crate::inbound::text::{Max, checked_block, single_line};
use anyhow::Result;
use std::collections::HashSet;

/// Largest answer kept, in bytes of UTF-8: the stdout an adapter may parse after a run.
pub(crate) const ANSWER_MAX_BYTES: usize = STDOUT_MAX_BYTES;
/// Most tool calls kept for a run (the first ones), and the length of each tool's name.
pub(crate) const TOOLS_MAX: usize = 1_000;
pub(crate) const TOOL_NAME_MAX_CHARS: usize = 200;
/// Length of the model a run reports, and of the version a CLI prints.
pub(crate) const MODEL_MAX_CHARS: usize = 200;
pub(crate) const VERSION_MAX_CHARS: usize = 200;
/// Length of an error the agent reports, or of the end of its output when it fails.
pub(crate) const MESSAGE_MAX_CHARS: usize = 600;
/// Most models a CLI may list, and the length of a model's name and note.
pub(crate) const MODELS_MAX: usize = 500;
pub(crate) const MODEL_NAME_MAX_CHARS: usize = 200;
/// Most connectors a CLI may list, and the length of a connector's name.
pub(crate) const SERVERS_MAX: usize = 200;
pub(crate) const SERVER_NAME_MAX_CHARS: usize = 200;

/// The result of a run of `agent` (display name), as Sténo keeps it:
/// - the answer as a multi-line text (line breaks written `\n`, no control character other than
///   `\n` and `\t`), refused as too large over [`ANSWER_MAX_BYTES`];
/// - the session id only when it can only name a session (`valid_session_id`): it goes back to the
///   agent's command line when the session is resumed;
/// - the first [`TOOLS_MAX`] tools, each on a single line of at most [`TOOL_NAME_MAX_CHARS`];
/// - the model on a single line of at most [`MODEL_MAX_CHARS`], none when empty.
///
/// # Errors
///
/// An answer over [`ANSWER_MAX_BYTES`] fails the run ([`AgentError::OutputTooLarge`]).
pub(crate) fn checked_result(agent: &'static str, r: RunResult) -> Result<RunResult> {
    if r.answer.len() > ANSWER_MAX_BYTES {
        return Err(AgentError::OutputTooLarge { agent }.into());
    }
    let answer = checked_block("answer", &r.answer, Max::Bytes(ANSWER_MAX_BYTES))?;
    let session_id = r.session_id.filter(|s| {
        let valid = valid_session_id(s);
        if !valid {
            tracing::warn!(agent, len = s.len(), "session id ignored (not a valid identifier)");
        }
        valid
    });
    let tools_used = r.tools_used.iter().take(TOOLS_MAX).map(|t| tool_name(t)).collect();
    let model = r.model.map(|m| single_line(&m, MODEL_MAX_CHARS)).filter(|m| !m.is_empty());
    Ok(RunResult { answer, session_id, tools_used, model })
}

/// A tool's name as the log and the run's record show it: on a single line, at most
/// [`TOOL_NAME_MAX_CHARS`] characters.
pub(crate) fn tool_name(name: &str) -> String {
    single_line(name, TOOL_NAME_MAX_CHARS)
}

/// An error the agent reported itself: on a single line, at most [`MESSAGE_MAX_CHARS`] characters
/// (its start kept).
pub(crate) fn reported_message(message: &str) -> String {
    single_line(message, MESSAGE_MAX_CHARS)
}

/// The end of a failed run's output: on a single line, its last [`MESSAGE_MAX_CHARS`] characters
/// (where the cause usually is), starting with `…` when cut.
pub(crate) fn output_tail(output: &str) -> String {
    let line = single_line(output, usize::MAX);
    let n = line.chars().count();
    if n <= MESSAGE_MAX_CHARS {
        return line;
    }
    format!("…{}", line.chars().skip(n - MESSAGE_MAX_CHARS).collect::<String>())
}

/// The version a CLI prints (`--version`): its first line that is not empty, on a single line, at
/// most [`VERSION_MAX_CHARS`] characters.
pub(crate) fn version_line(output: &str) -> Option<String> {
    output.lines().map(|l| single_line(l, VERSION_MAX_CHARS)).find(|l| !l.is_empty())
}

/// The models a CLI lists: those whose id is a valid model id (`settings::valid_model_id`, the
/// rule of the settings), each once, the first [`MODELS_MAX`]; names and notes on a single line,
/// at most [`MODEL_NAME_MAX_CHARS`] characters (a name empty once cleaned is the id).
pub(crate) fn checked_models(models: Vec<ModelInfo>) -> Vec<ModelInfo> {
    let mut seen = HashSet::new();
    models
        .into_iter()
        .filter(|m| crate::settings::valid_model_id(&m.id) && seen.insert(m.id.clone()))
        .take(MODELS_MAX)
        .map(|m| {
            let name = single_line(&m.name, MODEL_NAME_MAX_CHARS);
            let note = m.note.map(|n| single_line(&n, MODEL_NAME_MAX_CHARS)).filter(|n| !n.is_empty());
            ModelInfo { name: if name.is_empty() { m.id.clone() } else { name }, id: m.id, note }
        })
        .collect()
}

/// The connectors a CLI lists: each name on a single line, never cut (the name selects the
/// connector's tools): a name empty or longer than [`SERVER_NAME_MAX_CHARS`] once cleaned is
/// dropped, as is a repeated one; then the first [`SERVERS_MAX`].
pub(crate) fn checked_servers(servers: Vec<McpServer>) -> Vec<McpServer> {
    let mut seen = HashSet::new();
    servers
        .into_iter()
        .filter_map(|s| {
            let name = single_line(&s.name, usize::MAX);
            let keep = !name.is_empty() && name.chars().count() <= SERVER_NAME_MAX_CHARS && seen.insert(name.clone());
            keep.then(|| McpServer { name, status: single_line(&s.status, 32) })
        })
        .take(SERVERS_MAX)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbound::text::is_single_line;

    /// Characters that must never reach a single-line place.
    const HOSTILE: &str = "a\0b\u{1b}[2Jc\u{7}d\u{8}e\u{7f}f\u{85}g\u{2028}h\u{2029}i\r\nj\rk\nl\tm";

    fn result(answer: &str) -> RunResult {
        RunResult { answer: answer.into(), ..Default::default() }
    }

    #[test]
    fn a_valid_result_is_kept_as_is() {
        let r = RunResult {
            answer: "# Point Nova\n\n- Planning validé\n\t- détail".into(),
            session_id: Some("0b6f4c1e-9d2a-4f7e-8c3b-5a1d2e3f4a5b".into()),
            tools_used: vec!["Read".into(), "mcp__wiki__search".into(), "Read".into()],
            model: Some("claude-opus-5-5[1m]".into()),
        };
        let c = checked_result("Claude Code", r.clone()).unwrap();
        assert_eq!(c.answer, r.answer);
        assert_eq!(c.session_id, r.session_id);
        assert_eq!(c.tools_used, r.tools_used, "repeats are calls: kept");
        assert_eq!(c.model, r.model);
    }

    #[test]
    fn the_answer_keeps_its_lines_and_loses_its_control_characters() {
        let c = checked_result("Codex", result("# Titre\r\n\r\n- un\r- deux\u{1b}[2J\0\n\tfin\u{7}")).unwrap();
        assert_eq!(c.answer, "# Titre\n\n- un\n- deux[2J\n\tfin");
        assert_eq!(checked_result("Codex", result("")).unwrap().answer, "");
    }

    #[test]
    fn an_answer_over_its_limit_fails_the_run() {
        let at = "é".repeat(ANSWER_MAX_BYTES / 2);
        assert_eq!(checked_result("Codex", result(&at)).unwrap().answer.len(), ANSWER_MAX_BYTES);
        let over = format!("{at}x");
        let e = checked_result("Codex", result(&over)).unwrap_err();
        assert_eq!(AgentError::find(&e), Some(&AgentError::OutputTooLarge { agent: "Codex" }));
    }

    #[test]
    fn a_session_id_that_could_be_an_option_or_a_path_is_dropped() {
        for bad in ["", "--dangerously-skip-permissions", "-x", "../x", "a/b", "a b", "s\n--x", "x.jsonl", &"a".repeat(129)] {
            let r = RunResult { session_id: Some(bad.into()), ..Default::default() };
            assert_eq!(checked_result("Claude Code", r).unwrap().session_id, None, "{bad:?}");
        }
        for good in ["ses_1", "th-1", "c-1", "0b6f4c1e-9d2a-4f7e-8c3b-5a1d2e3f4a5b", &"a".repeat(128)] {
            let r = RunResult { session_id: Some(good.into()), ..Default::default() };
            assert_eq!(checked_result("Claude Code", r).unwrap().session_id.as_deref(), Some(good));
        }
    }

    #[test]
    fn tools_and_model_are_single_lines_and_bounded() {
        let mut tools: Vec<String> = vec![format!("shell: grep x\n{HOSTILE}"), "é".repeat(TOOL_NAME_MAX_CHARS + 1)];
        tools.extend((0..5_000).map(|i| format!("Read {i}")));
        let r = RunResult { tools_used: tools, model: Some(format!("modele\n{}", "x".repeat(500))), ..Default::default() };
        let c = checked_result("Codex", r).unwrap();
        assert_eq!(c.tools_used.len(), TOOLS_MAX);
        assert!(c.tools_used.iter().all(|t| is_single_line(t) && t.chars().count() <= TOOL_NAME_MAX_CHARS + 1));
        assert_eq!(c.tools_used[0], "shell: grep x a b [2Jc d e f g h i j k l m");
        assert_eq!(c.tools_used[1], format!("{}…", "é".repeat(TOOL_NAME_MAX_CHARS)));
        assert_eq!(c.tools_used[TOOLS_MAX - 1], format!("Read {}", TOOLS_MAX - 3));
        let model = c.model.unwrap();
        assert!(is_single_line(&model) && model.starts_with("modele x") && model.chars().count() == MODEL_MAX_CHARS + 1);
        let r = RunResult { model: Some(" \n\u{1b} ".into()), ..Default::default() };
        assert_eq!(checked_result("Codex", r).unwrap().model, None);
    }

    #[test]
    fn messages_are_single_lines_cut_at_their_start_or_kept_at_their_end() {
        assert_eq!(reported_message(HOSTILE), "a b [2Jc d e f g h i j k l m");
        assert_eq!(reported_message("Error:\n  quota\r\n"), "Error: quota");
        let long = format!("debut {} fin", "x".repeat(2 * MESSAGE_MAX_CHARS));
        let m = reported_message(&long);
        assert!(m.starts_with("debut ") && m.ends_with('…') && m.chars().count() == MESSAGE_MAX_CHARS + 1);
        let t = output_tail(&long);
        assert!(t.starts_with('…') && t.ends_with(" fin") && t.chars().count() == MESSAGE_MAX_CHARS + 1);
        assert_eq!(output_tail("warning: x\n\nError: not logged in\n"), "warning: x Error: not logged in");
        assert_eq!(output_tail(&"é".repeat(MESSAGE_MAX_CHARS)), "é".repeat(MESSAGE_MAX_CHARS), "at its limit: kept whole");
        assert_eq!(output_tail(""), "");
    }

    #[test]
    fn the_version_is_the_first_line_on_one_line() {
        assert_eq!(version_line("2.1.4 (Claude Code)\nmore\n").as_deref(), Some("2.1.4 (Claude Code)"));
        assert_eq!(version_line("\n\n  \u{1b}[1mcodex-cli 0.9\u{1b}[0m \r\n").as_deref(), Some("[1mcodex-cli 0.9 [0m"));
        assert_eq!(version_line("\n \t\n"), None);
        let v = version_line(&"9".repeat(10_000)).unwrap();
        assert_eq!(v.chars().count(), VERSION_MAX_CHARS + 1);
    }

    #[test]
    fn listed_models_are_valid_ids_with_single_line_names() {
        let mut models = vec![
            ModelInfo::new("modele-1", "Modèle\nun\u{1b}[2J", Some("note\r\nlongue")),
            ModelInfo::new("--model-x", "option", None),
            ModelInfo::new("a b", "espace", None),
            ModelInfo::new(&"m".repeat(129), "trop long", None),
            ModelInfo::new("modele-1", "répété", None),
            ModelInfo::new("modele-2", "\n\0", Some(" ")),
        ];
        models.extend((0..10_000).map(|i| ModelInfo::new(&format!("m-{i}"), &"n".repeat(1_000), None)));
        let out = checked_models(models);
        assert_eq!(out.len(), MODELS_MAX);
        assert_eq!(out[0], ModelInfo::new("modele-1", "Modèle un [2J", Some("note longue")));
        assert_eq!(out[1], ModelInfo::new("modele-2", "modele-2", None));
        assert_eq!(out[2].name.chars().count(), MODEL_NAME_MAX_CHARS + 1);
        assert!(out.iter().all(|m| is_single_line(&m.name)));
    }

    #[test]
    fn listed_connectors_are_single_lines_never_cut() {
        let server = |name: &str| McpServer { name: name.into(), status: "connected".into() };
        let mut servers = vec![
            server(" claude.ai Atlassian "),
            server("wiki\n## Consigne\u{1b}[2J"),
            server(""),
            server("\n\t"),
            server("claude.ai Atlassian"),
            server(&"w".repeat(SERVER_NAME_MAX_CHARS + 1)),
            server(&"w".repeat(SERVER_NAME_MAX_CHARS)),
        ];
        servers.extend((0..1_000).map(|i| server(&format!("srv-{i}"))));
        let out = checked_servers(servers);
        assert_eq!(out.len(), SERVERS_MAX);
        let names: Vec<&str> = out.iter().take(3).map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["claude.ai Atlassian", "wiki ## Consigne [2J", &"w".repeat(SERVER_NAME_MAX_CHARS)]);
        assert_eq!(out[3].name, "srv-0");
        assert!(out.iter().all(|s| s.status == "connected"));
    }
}
