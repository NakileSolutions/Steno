//! Adaptateur OpenCode (`opencode run`), expérimental.
//!
//! Lecture seule : `opencode.json` dans le dossier d'exécution refuse l'édition, le web et
//! the shell, and turns off every other tool (including those of MCP servers, `"*": false`).
//! The shell stays off even for allowlisted commands: OpenCode matches its permissions on the
//! command text (`"find *"` would allow `find . -delete`, `rg --pre`), and only the
//! `policy-hook` of Claude Code checks options, paths and the call budget. Searches use
//! OpenCode's own `read`, `grep`, `glob` and `list` tools. Two agents are defined there: `steno-lecture`
//! (reads the repositories) and `steno-sans-outil` (no tool), picked from `ToolAccess` with
//! `--agent`. MCP tools cannot be filtered by pattern: connectors cannot be enabled. The
//! prompt goes through standard input (`opencode run` appends it to the message), never the
//! command line. TO CHECK (S3).

use super::*;
use crate::agents::process::run_streaming;
use serde_json::{Value, json};

const BIN: &str = "opencode";
const API_KEY_ENV: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "OPENROUTER_API_KEY",
    "GOOGLE_GENERATIVE_AI_API_KEY",
    "AZURE_API_KEY",
    "MISTRAL_API_KEY",
    "GROQ_API_KEY",
    "DEEPSEEK_API_KEY",
];

#[derive(Default)]
pub(crate) struct OpenCode;

const AGENT_READ: &str = "steno-lecture";
const AGENT_NO_TOOLS: &str = "steno-sans-outil";

/// OpenCode read tools allowed for a search. Not `bash`: see the module documentation.
const READ_TOOLS: &[&str] = &["read", "grep", "glob", "list"];

/// Tools always turned off: writing, the web, sub-agents and the shell.
const DENIED_TOOLS: &[&str] = &["write", "edit", "patch", "webfetch", "todowrite", "task", "bash"];

pub(crate) fn config() -> Value {
    // Patterns from the most general to the most specific: `*` turns everything off (MCP tools
    // included), then the read tools are turned back on.
    let mut read = serde_json::Map::new();
    read.insert("*".into(), json!(false));
    for t in DENIED_TOOLS {
        read.insert((*t).into(), json!(false));
    }
    for t in READ_TOOLS {
        read.insert((*t).into(), json!(true));
    }
    let mut none = serde_json::Map::new();
    none.insert("*".into(), json!(false));
    for t in READ_TOOLS.iter().chain(DENIED_TOOLS) {
        none.insert((*t).into(), json!(false));
    }
    let permission = json!({ "edit": "deny", "webfetch": "deny", "bash": "deny" });
    json!({
        "$schema": "https://opencode.ai/config.json",
        "permission": permission,
        "tools": read,
        "mcp": {},
        "agent": {
            AGENT_READ: {
                "mode": "primary",
                "description": "Sténo : lecture seule des dépôts",
                "tools": read,
                "permission": permission,
            },
            AGENT_NO_TOOLS: {
                "mode": "primary",
                "description": "Sténo : aucun outil",
                "tools": none,
                "permission": permission,
            },
        }
    })
}

/// `opencode run` arguments (the prompt is sent separately, on standard input).
pub(crate) fn build_args(req: &RunRequest) -> Vec<String> {
    let agent = if req.tools == ToolAccess::None { AGENT_NO_TOOLS } else { AGENT_READ };
    let mut a: Vec<String> = vec!["run".into(), "--format".into(), "json".into(), "--agent".into(), agent.into()];
    if let Some(m) = req.model_arg() {
        a.push("-m".into());
        a.push(m.into());
    }
    if let SessionMode::Resume(id) = &req.session {
        a.push("--session".into());
        a.push(id.clone());
    }
    a.push("Réponds à la demande transmise sur l'entrée standard, en suivant AGENTS.md.".into());
    a
}

/// Extrait la réponse : JSON en flux (parties `text`) ou texte brut.
pub(crate) fn parse_output(stdout: &str) -> (String, Option<String>, Vec<String>) {
    let mut texts = vec![];
    let mut session = None;
    let mut tools = vec![];
    let mut json_seen = false;
    for line in stdout.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { continue };
        json_seen = true;
        if let Some(s) = v.get("sessionID").or_else(|| v.get("session_id")).and_then(|s| s.as_str()) {
            session = Some(s.to_string());
        }
        let part = v.get("part").unwrap_or(&v);
        match part.get("type").and_then(|t| t.as_str()) {
            Some("text") => {
                if let Some(t) = part.get("text").and_then(|t| t.as_str()) {
                    texts.push(t.to_string());
                }
            }
            Some("tool") => {
                if let Some(t) = part.get("tool").and_then(|t| t.as_str()) {
                    tools.push(t.to_string());
                }
            }
            _ => {}
        }
    }
    if !json_seen {
        return (stdout.trim().to_string(), None, vec![]);
    }
    (texts.join("\n"), session, tools)
}

#[async_trait]
impl AgentAdapter for OpenCode {
    fn id(&self) -> &'static str {
        "opencode"
    }
    fn display_name(&self) -> &'static str {
        "OpenCode"
    }
    fn support(&self) -> Support {
        // On every system; on Windows also until a live refusal test there (#967).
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
            stream_json: true,
            read_only_files: true,
            tool_deny_list: false,
            extra_dirs: false,
            reads_any_file: true,
            may_write_files: false,
        }
    }
    async fn list_mcp(&self) -> Result<Vec<McpServer>> {
        run_mcp_list(BIN, &["mcp", "list"]).await
    }
    async fn sync_instructions(&self, run_dir: &Path, instructions: &Instructions) -> Result<()> {
        std::fs::create_dir_all(run_dir)?;
        std::fs::write(run_dir.join("AGENTS.md"), &instructions.markdown)?;
        Ok(())
    }
    async fn apply_policy(&self, _policy: &ReadOnlyPolicy, run_dir: &Path) -> Result<()> {
        std::fs::write(run_dir.join("opencode.json"), serde_json::to_vec_pretty(&config())?)?;
        Ok(())
    }
    async fn run(&self, req: RunRequest, events: mpsc::Sender<AgentEvent>, cancel: CancellationToken) -> Result<RunResult> {
        if matches!(&req.tools, ToolAccess::ReadOnly { connectors } if !connectors.is_empty()) {
            anyhow::bail!("OpenCode ne sait pas bloquer les outils MCP en écriture : connecteurs refusés");
        }
        let bin = installed(BIN).ok_or(AgentError::NotFound { agent: "OpenCode", bin: BIN })?;
        let mut prompt = req.prompt.clone();
        if req.tools == ToolAccess::None {
            prompt.push_str("\n\nN'utilise aucun outil : réponds directement.");
        } else if !req.repos.is_empty() {
            prompt.push_str("\n\nDépôts lisibles :\n");
            for r in &req.repos {
                prompt.push_str(&format!("- {}\n", crate::prompts::code_span(&r.display().to_string(), 1000)));
            }
        }
        let mut cmd = crate::paths::async_command(bin);
        cmd.args(build_args(&req)).current_dir(&req.run_dir);
        strip_env(&mut cmd, req.allow_api_key, self.api_keys());
        let ev = events.clone();
        let out = run_streaming(cmd, Some(prompt), req.timeout, cancel, |l| {
            if l.contains("\"tool\"") {
                let _ = ev.try_send(AgentEvent::ToolCall { name: "outil".into() });
            }
        })
        .await?;
        if out.cancelled {
            return Err(AgentError::Cancelled.into());
        }
        if !out.success() {
            return Err(out.failure("OpenCode").into());
        }
        let (answer, session, tools) = parse_output(out.complete_stdout("OpenCode")?);
        Ok(RunResult { answer, session_id: session, tools_used: tools, model: req.model_arg().map(String::from) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(tools: ToolAccess) -> RunRequest {
        RunRequest {
            run_dir: PathBuf::from("/tmp"),
            prompt: "Transcription confidentielle".into(),
            model: Some("fournisseur/modele".into()),
            effort: None,
            session: SessionMode::Resume("ses_1".into()),
            repos: vec![],
            exclude_globs: vec![],
            tools,
            max_tool_calls: 0,
            timeout: Duration::from_secs(5),
            allow_api_key: false,
            run_id: "x".into(),
            hook_exe: None,
            skills: false,
            json_schema: None,
        }
    }

    #[test]
    fn configuration_by_tool_access() {
        let c = config();
        assert_eq!(c["tools"]["*"], false, "MCP and unknown tools turned off");
        assert_eq!(c["tools"]["read"], true);
        // No shell at all: OpenCode would allow `find . -delete` or `rg --pre x` for `find *`.
        for agent in [&c, &c["agent"][AGENT_READ], &c["agent"][AGENT_NO_TOOLS]] {
            assert_eq!(agent["tools"]["bash"], false, "{agent}");
            assert_eq!(agent["permission"]["bash"], "deny", "{agent}");
        }
        assert_eq!(c["agent"][AGENT_READ]["tools"]["grep"], true);
        let none = &c["agent"][AGENT_NO_TOOLS];
        for t in ["*", "bash", "read", "grep", "glob", "list", "write", "webfetch"] {
            assert_eq!(none["tools"][t], false, "{t} turned off without tools");
        }
        assert_eq!(none["permission"]["bash"], "deny");
        let a = build_args(&req(ToolAccess::None));
        assert!(a.windows(2).any(|w| w[0] == "--agent" && w[1] == AGENT_NO_TOOLS));
        assert!(!a.join(" ").contains("Transcription"), "the prompt does not go through the command line");
        let a = build_args(&req(ToolAccess::ReadOnly { connectors: vec![] }));
        assert!(a.windows(2).any(|w| w[0] == "--agent" && w[1] == AGENT_READ));
        assert!(a.join(" ").contains("--session ses_1") && a.join(" ").contains("-m fournisseur/modele"));
    }

    #[test]
    fn sortie() {
        let (a, s, t) = parse_output(
            "{\"type\":\"text\",\"sessionID\":\"ses_1\",\"part\":{\"type\":\"text\",\"text\":\"Bonjour\"}}\n{\"type\":\"tool_use\",\"part\":{\"type\":\"tool\",\"tool\":\"grep\"}}\n",
        );
        assert_eq!(a, "Bonjour");
        assert_eq!(s.as_deref(), Some("ses_1"));
        assert_eq!(t, vec!["grep"]);
        assert_eq!(parse_output("brut").0, "brut");
    }

    /// Made-up output: OpenCode exits with its provider's rate-limit error.
    #[test]
    fn exhausted_quota_is_told_apart() {
        use crate::agents::process::ProcOutput;
        let out = ProcOutput {
            code: Some(1),
            stderr_tail: "AI_APICallError: 429 Too Many Requests: You exceeded your current quota (insufficient_quota)".into(),
            ..Default::default()
        };
        assert_eq!(out.failure("OpenCode"), AgentError::QuotaExhausted { agent: "OpenCode", resets_at: None });
    }
}
