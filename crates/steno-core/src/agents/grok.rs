//! Adaptateur Grok Build CLI (`grok -p`), expérimental.
//! Doc : <https://docs.x.ai/build/cli/reference> et /build/cli/headless-scripting.
//!
//! - Non interactif : `grok -p "<invite>" --output-format json --no-auto-update`. The CLI
//!   documents no other way to pass the prompt (no standard input, no file): the full prompt,
//!   instructions included, is written to a mode 600 file of the run folder, and `-p` only
//!   points to it (`write_prompt_file`). Arguments are readable by every local account, and Linux
//!   refuses one longer than 128 KiB. Grok reads the file with its `Read` tool, which stays
//!   allowed even when the task allows no tool.
//! - Modèle : `-m <modèle>` (liste : `grok models`) ; réflexion : `--effort <niveau>` (niveaux
//!   selon le modèle : le CLI refuse un niveau non pris en charge).
//! - Session : `-s <uuid>` crée ou reprend une session non interactive nommée.
//! - Consignes : in the prompt file, not in `--rules <texte>` (an argument as well).
//! - Lecture seule : outils intégrés d'écriture, web et MCP interdits (`--disallowed-tools`),
//!   recherche web et sous-agents désactivés. Pas de filtre fiable par motif sur les outils MCP :
//!   connecteurs non activables. Forme exacte de la sortie JSON et syntaxe de
//!   `--disallowed-tools` : À VÉRIFIER (S3).

use super::*;
use crate::agents::process::{ProcOutput, run_streaming};
use serde_json::Value;

const BIN: &str = "grok";

/// Answer and session id of a finished run. A failed run reports its own cause (timeout, exit
/// code, stderr) even when its stdout is incomplete; only a successful run whose stdout is
/// incomplete reports "output too large".
fn outcome(out: &ProcOutput) -> Result<(String, Option<String>)> {
    if out.cancelled {
        return Err(AgentError::Cancelled.into());
    }
    if !out.success() && out.stdout_incomplete() {
        return Err(out.failure("Grok Build").into());
    }
    let (answer, session, err) = parse_output(out.complete_stdout("Grok Build")?);
    if !out.success() || (answer.is_empty() && err.is_some()) {
        return Err(err.map_or_else(|| out.failure("Grok Build"), |m| AgentError::reported("Grok Build", m)).into());
    }
    Ok((answer, session))
}
const API_KEY_ENV: &[&str] = &["XAI_API_KEY"];

#[derive(Default)]
pub(crate) struct Grok;

/// `grok` arguments; `instruction` is the short instruction pointing to the prompt file.
pub(crate) fn build_args(req: &RunRequest, instruction: &str) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "-p".into(),
        instruction.into(),
        "--output-format".into(),
        "json".into(),
        "--no-auto-update".into(),
        "--disable-web-search".into(),
        "--no-subagents".into(),
        "--disallowed-tools".into(),
        match req.tools {
            // `Read` stays allowed: the prompt is in a file.
            ToolAccess::None => "Bash,Edit,Grep,MCPTool,WebFetch,WebSearch".into(),
            ToolAccess::ReadOnly { .. } => "Bash,Edit,MCPTool,WebFetch,WebSearch".into(),
        },
    ];
    if let Some(m) = req.model_arg() {
        a.push("-m".into());
        a.push(m.into());
    }
    if let Some(e) = req.effort_arg() {
        a.push("--effort".into());
        a.push(e.into());
    }
    match &req.session {
        SessionMode::New(id) | SessionMode::Resume(id) if !id.is_empty() => {
            a.push("-s".into());
            a.push(id.clone());
        }
        _ => {}
    }
    a
}

fn first_str(v: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(s) = v.get(*k).and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
            return Some(s.to_string());
        }
    }
    None
}

/// (réponse, session, erreur) depuis la sortie JSON (forme non documentée : lecture souple).
pub(crate) fn parse_output(stdout: &str) -> (String, Option<String>, Option<String>) {
    // The JSON may span several lines, with notices before or after it.
    let shape = |v: &Value| {
        ["result", "response", "text", "content", "output", "message", "session_id", "sessionId", "session", "error"]
            .iter()
            .any(|k| v.get(*k).is_some())
    };
    let Some(v) = gemini::find_json_object(stdout, shape) else { return (stdout.trim().to_string(), None, None) };
    let answer = first_str(&v, &["result", "response", "text", "content", "output", "message"])
        .or_else(|| v.get("result").and_then(|r| first_str(r, &["text", "content", "response"])))
        .unwrap_or_default();
    let session = first_str(&v, &["session_id", "sessionId", "session"]);
    let error = first_str(&v, &["error"]).or_else(|| v.get("error").and_then(|e| first_str(e, &["message"])));
    (answer, session, error)
}

#[async_trait]
impl AgentAdapter for Grok {
    fn id(&self) -> &'static str {
        "grok"
    }
    fn display_name(&self) -> &'static str {
        "Grok Build"
    }
    fn support(&self) -> Support {
        Support::Experimental
    }
    async fn detect(&self) -> Detection {
        detect_binary(BIN).await
    }
    fn api_keys(&self) -> ApiKeys {
        ApiKeys::Removed(API_KEY_ENV)
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            resume_session: true,
            stream_json: false,
            read_only_files: true,
            tool_deny_list: false,
            extra_dirs: false,
            reads_any_file: true,
            may_write_files: false,
        }
    }
    fn efforts(&self) -> Vec<&'static str> {
        vec!["low", "medium", "high", "xhigh"]
    }
    fn lists_models(&self) -> bool {
        true
    }
    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        Ok(parse_model_list(&run_text(BIN, &["models"]).await?))
    }
    async fn list_mcp(&self) -> Result<Vec<McpServer>> {
        let out = run_text(BIN, &["mcp", "list", "--json"]).await?;
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(out.trim()) {
            return Ok(items
                .iter()
                .filter_map(|i| first_str(i, &["name", "id"]))
                .map(|name| McpServer { name, status: "configured".into() })
                .collect());
        }
        Ok(parse_mcp_list(&out))
    }
    async fn sync_instructions(&self, run_dir: &Path, instructions: &Instructions) -> Result<()> {
        std::fs::create_dir_all(run_dir)?;
        std::fs::write(run_dir.join("AGENTS.md"), &instructions.markdown)?;
        Ok(())
    }
    async fn apply_policy(&self, _policy: &ReadOnlyPolicy, _run_dir: &Path) -> Result<()> {
        Ok(())
    }
    async fn run(&self, req: RunRequest, _events: mpsc::Sender<AgentEvent>, cancel: CancellationToken) -> Result<RunResult> {
        if matches!(&req.tools, ToolAccess::ReadOnly { connectors } if !connectors.is_empty()) {
            anyhow::bail!("Grok ne sait pas bloquer les outils MCP en écriture : connecteurs refusés");
        }
        let bin = installed(BIN).ok_or(AgentError::NotFound { agent: "Grok Build", bin: BIN })?;
        let rules = std::fs::read_to_string(req.run_dir.join("AGENTS.md")).unwrap_or_default();
        let mut prompt = if rules.trim().is_empty() { req.prompt.clone() } else { format!("{rules}\n\n---\n\n{}", req.prompt) };
        if req.tools == ToolAccess::None {
            prompt.push_str("\n\nN'utilise aucun autre outil que la lecture de ce fichier : réponds directement.");
        } else if !req.repos.is_empty() {
            prompt.push_str("\n\nDépôts lisibles (lecture seule, outils Read et Grep) :\n");
            for r in &req.repos {
                prompt.push_str(&format!("- {}\n", crate::prompts::code_span(&r.display().to_string(), 1000)));
            }
        }
        let instruction = write_prompt_file(&req.run_dir, &req.run_id, &prompt)?;
        let mut cmd = crate::paths::async_command(bin);
        cmd.args(build_args(&req, &instruction)).current_dir(&req.run_dir);
        strip_env(&mut cmd, req.allow_api_key, self.api_keys());
        let out = run_streaming(cmd, None, req.timeout, cancel, |_| {}).await;
        let _ = std::fs::remove_file(prompt_file(&req.run_dir, &req.run_id));
        let out = out?;
        let (answer, session) = outcome(&out)?;
        let session_id = session.or(match &req.session {
            SessionMode::New(id) | SessionMode::Resume(id) if !id.is_empty() => Some(id.clone()),
            _ => None,
        });
        Ok(RunResult { answer, session_id, tools_used: vec![], model: req.model_arg().map(String::from) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sortie_et_arguments() {
        assert_eq!(parse_output(r#"{"result":"TL;DR: ok","session_id":"s-1"}"#).0, "TL;DR: ok");
        assert_eq!(parse_output(r#"{"result":"TL;DR: ok","session_id":"s-1"}"#).1.as_deref(), Some("s-1"));
        assert_eq!(parse_output("texte brut").0, "texte brut");
        let r = RunRequest {
            run_dir: PathBuf::from("/tmp"),
            prompt: String::new(),
            model: Some("grok-4.7".into()),
            effort: Some("medium".into()),
            session: SessionMode::New("123e4567-e89b-12d3-a456-426614174000".into()),
            repos: vec![],
            exclude_globs: vec![],
            tools: ToolAccess::ReadOnly { connectors: vec![] },
            max_tool_calls: 0,
            timeout: Duration::from_secs(5),
            allow_api_key: false,
            run_id: "x".into(),
            hook_exe: None,
            skills: false,
            json_schema: None,
        };
        let a = build_args(&r, "q").join(" ");
        assert!(a.contains("-m grok-4.7") && a.contains("--effort medium") && a.contains("-s 123e4567"));
        assert!(a.contains("--disallowed-tools Bash,Edit,MCPTool,WebFetch,WebSearch"));
        assert!(!a.contains("--rules"), "the instructions do not go through the command line");
        let none = RunRequest { tools: ToolAccess::None, ..r };
        assert!(build_args(&none, "q").join(" ").contains("--disallowed-tools Bash,Edit,Grep,MCPTool,WebFetch,WebSearch"));
    }

    /// Made-up outputs: a notice before the JSON, pretty-printed JSON, a JSON notice after it,
    /// garbage.
    #[test]
    fn json_is_found_wherever_it_sits_in_stdout() {
        let ok = ("TL;DR: ok".to_string(), Some("s-1".to_string()), None);
        assert_eq!(parse_output("Update available: 1.2.3\n{\"result\":\"TL;DR: ok\",\"session_id\":\"s-1\"}\n"), ok);
        let pretty = "{\n  \"result\": \"TL;DR: ok\",\n  \"session_id\": \"s-1\",\n  \"usage\": {\n    \"tokens\": 12\n  }\n}\n";
        assert_eq!(parse_output(pretty), ok);
        assert_eq!(parse_output(&format!("Update available: 1.2.3\n{pretty}{{\"update\":\"1.2.3\"}}")), ok);
        let garbage = "Update available: 1.2.3\n{ not json";
        assert_eq!(parse_output(garbage), (garbage.to_string(), None, None));
    }

    #[test]
    fn incomplete_stdout_never_hides_the_failure() {
        let timed_out = ProcOutput { timed_out: true, stdout_line_dropped: true, ..Default::default() };
        assert_eq!(outcome(&timed_out).unwrap_err().to_string(), "Grok Build : délai dépassé");
        let crashed = ProcOutput { code: Some(1), stdout_truncated: true, stderr_tail: "invalid api key".into(), ..Default::default() };
        let err = outcome(&crashed).unwrap_err().to_string();
        assert!(err.contains("invalid api key") && !err.contains("trop volumineuse"), "{err}");
        let ok_but_cut = ProcOutput { code: Some(0), stdout_line_dropped: true, ..Default::default() };
        assert!(outcome(&ok_but_cut).unwrap_err().to_string().contains("trop volumineuse"));
        let complete = ProcOutput { code: Some(0), stdout: r#"{"result":"TL;DR: ok","session_id":"s-1"}"#.into(), ..Default::default() };
        assert_eq!(outcome(&complete).unwrap(), ("TL;DR: ok".to_string(), Some("s-1".to_string())));
    }

    /// Made-up output: Grok Build reports the API's rate limit as a JSON error.
    #[test]
    fn exhausted_quota_is_told_apart() {
        let out = ProcOutput {
            code: Some(1),
            stdout: r#"{"error":{"message":"429 Too Many Requests: rate limit exceeded, retry after 60s"}}"#.into(),
            ..Default::default()
        };
        let err = outcome(&out).unwrap_err();
        assert!(matches!(AgentError::find(&err), Some(AgentError::QuotaExhausted { agent: "Grok Build", resets_at: Some(_) })), "{err:?}");
    }
}
