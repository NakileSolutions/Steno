//! Adaptateur Codex (`codex exec`). Bac à sable lecture seule pour les fichiers et le shell.
//!
//! Codex ne sait pas (à la version testée) interdire des outils MCP par motif : ses
//! connecteurs sont donc « non bloquables » et ne peuvent pas être activés (PLAN §5.4).
//! Les serveurs MCP configurés sont neutralisés à l'exécution (`-c mcp_servers={}`,
//! À VÉRIFIER au spike S3).

use super::*;
use crate::agents::process::{ProcOutput, run_streaming};
use serde_json::Value;

/// Checks a finished run, in order: cancellation, failure (timeout or exit code), then a dropped
/// JSONL event. A dropped event may be the final message, a tool call or an error, so it fails
/// the run even when `--output-last-message` holds an answer: the tools reported with it would
/// be incomplete.
fn check_outcome(out: &ProcOutput, parser: &JsonlParser) -> Result<()> {
    if out.cancelled {
        return Err(AgentError::Cancelled.into());
    }
    if !out.success() {
        return Err(parser.error.clone().map_or_else(|| out.failure("Codex"), |m| AgentError::reported("Codex", m)).into());
    }
    out.ensure_every_line_streamed("Codex")
}

const BIN: &str = "codex";
const API_KEY_ENV: &[&str] = &["OPENAI_API_KEY", "CODEX_API_KEY"];

#[derive(Default)]
pub(crate) struct Codex;

pub(crate) fn build_args(req: &RunRequest, last_message: &Path) -> Vec<String> {
    let mut a: Vec<String> = vec!["exec".into()];
    if let SessionMode::Resume(id) = &req.session {
        a.push("resume".into());
        a.push(id.clone());
    }
    a.extend(
        ["--json", "--skip-git-repo-check", "--sandbox", "read-only", "-c", "mcp_servers={}", "-c", "approval_policy=\"never\""]
            .map(String::from),
    );
    a.push("-C".into());
    a.push(req.run_dir.display().to_string());
    a.push("--output-last-message".into());
    a.push(last_message.display().to_string());
    if let Some(m) = req.model_arg() {
        a.push("-m".into());
        a.push(m.into());
    }
    // The value is inserted into TOML (`-c key=value`): strict allowlist.
    if let Some(e) = req.effort_arg() {
        a.push("-c".into());
        a.push(format!("model_reasoning_effort=\"{e}\""));
    }
    // L'invite est lue sur l'entrée standard.
    a.push("-".into());
    a
}

fn codex_home() -> PathBuf {
    std::env::var("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|_| dirs::home_dir().unwrap_or_default().join(".codex"))
}

/// Modèles cités dans `config.toml` (clé `model` à la racine et dans les profils).
pub(crate) fn models_from_config(path: &Path) -> Vec<ModelInfo> {
    let Ok(text) = std::fs::read_to_string(path) else { return vec![] };
    let Ok(v) = toml::from_str::<toml::Value>(&text) else { return vec![] };
    let mut out: Vec<ModelInfo> = vec![];
    let mut add = |m: &str, note: String| {
        if !out.iter().any(|x| x.id == m) {
            out.push(ModelInfo { id: m.into(), name: m.into(), note: Some(note) });
        }
    };
    if let Some(m) = v.get("model").and_then(|m| m.as_str()) {
        add(m, "modèle de votre config Codex".into());
    }
    if let Some(p) = v.get("profiles").and_then(|p| p.as_table()) {
        for (name, prof) in p {
            if let Some(m) = prof.get("model").and_then(|m| m.as_str()) {
                add(m, format!("profil Codex « {name} »"));
            }
        }
    }
    out
}

#[derive(Default)]
pub(crate) struct JsonlParser {
    pub thread_id: Option<String>,
    pub messages: Vec<String>,
    pub tools: Vec<String>,
    pub error: Option<String>,
}

impl JsonlParser {
    pub(super) fn line(&mut self, line: &str) -> Option<AgentEvent> {
        let v: Value = serde_json::from_str(line.trim()).ok()?;
        let ty = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        match ty {
            "thread.started" | "session.created" => {
                self.thread_id = v.get("thread_id").or_else(|| v.get("session_id")).and_then(|t| t.as_str()).map(String::from);
                return Some(AgentEvent::Started);
            }
            "turn.failed" | "error" => {
                self.error = v.pointer("/error/message").or_else(|| v.get("message")).and_then(|m| m.as_str()).map(String::from);
                return None;
            }
            _ => {}
        }
        // Nouveau format : item.*
        if let Some(item) = v.get("item") {
            let it = item.get("type").and_then(|t| t.as_str()).unwrap_or("");
            let done = ty == "item.completed";
            match it {
                "agent_message" | "assistant_message" if done => {
                    let t = item.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string();
                    self.messages.push(t.clone());
                    return Some(AgentEvent::Text);
                }
                "command_execution" if done => {
                    let c = item.get("command").and_then(|c| c.as_str()).unwrap_or("shell");
                    let name = format!("shell: {}", crate::text::truncate(c, 80));
                    self.tools.push(name.clone());
                    return Some(AgentEvent::ToolCall { name });
                }
                "mcp_tool_call" if done => {
                    let name = format!(
                        "mcp__{}__{}",
                        item.get("server").and_then(|s| s.as_str()).unwrap_or("?"),
                        item.get("tool").and_then(|s| s.as_str()).unwrap_or("?")
                    );
                    self.tools.push(name.clone());
                    return Some(AgentEvent::ToolCall { name });
                }
                _ => {}
            }
        }
        // Ancien format : {"msg":{"type":"agent_message","message":"…"}}
        if let Some(msg) = v.get("msg") {
            match msg.get("type").and_then(|t| t.as_str()) {
                Some("agent_message") => {
                    let t = msg.get("message").and_then(|t| t.as_str()).unwrap_or("").to_string();
                    self.messages.push(t.clone());
                    return Some(AgentEvent::Text);
                }
                Some("session_configured") => {
                    self.thread_id = msg.get("session_id").and_then(|t| t.as_str()).map(String::from);
                }
                Some("exec_command_begin") => {
                    self.tools.push("shell".into());
                }
                Some("mcp_tool_call_begin") => {
                    self.tools.push("mcp".into());
                }
                _ => {}
            }
        }
        None
    }
}

#[async_trait]
impl AgentAdapter for Codex {
    fn id(&self) -> &'static str {
        "codex"
    }
    fn display_name(&self) -> &'static str {
        "Codex"
    }
    fn support(&self) -> Support {
        Support::Supported
    }
    async fn detect(&self) -> Detection {
        detect_binary(BIN).await
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities { resume_session: true, stream_json: true, read_only_files: true, tool_deny_list: false, extra_dirs: true }
    }
    fn efforts(&self) -> Vec<&'static str> {
        // Clé `model_reasoning_effort` ; les niveaux réellement acceptés dépendent du modèle.
        vec!["low", "medium", "high", "xhigh", "max"]
    }
    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        // Pas de commande de liste documentée : modèles cités dans la config de l'utilisateur.
        Ok(models_from_config(&codex_home().join("config.toml")))
    }
    async fn list_mcp(&self) -> Result<Vec<McpServer>> {
        run_mcp_list(BIN, &["mcp", "list"]).await
    }
    async fn sync_instructions(&self, run_dir: &Path, instructions: &Instructions) -> Result<()> {
        std::fs::create_dir_all(run_dir)?;
        std::fs::write(run_dir.join("AGENTS.md"), &instructions.markdown)?;
        Ok(())
    }
    async fn apply_policy(&self, _policy: &ReadOnlyPolicy, _run_dir: &Path) -> Result<()> {
        // Traduit à l'exécution : `--sandbox read-only`, MCP neutralisés.
        Ok(())
    }
    async fn run(&self, req: RunRequest, events: mpsc::Sender<AgentEvent>, cancel: CancellationToken) -> Result<RunResult> {
        if matches!(&req.tools, ToolAccess::ReadOnly { connectors } if !connectors.is_empty()) {
            anyhow::bail!("Codex ne sait pas bloquer les outils MCP en écriture : connecteurs refusés");
        }
        let bin = crate::paths::resolve_program(BIN).map_err(|_| AgentError::NotFound { agent: "Codex", bin: BIN })?;
        std::fs::create_dir_all(req.run_dir.join(".steno"))?;
        let last = req.run_dir.join(".steno").join(format!("last-{}.md", req.run_id));
        let mut prompt = req.prompt.clone();
        if !req.repos.is_empty() && req.tools != ToolAccess::None {
            prompt.push_str("\n\nDépôts lisibles (lecture seule) :\n");
            for r in &req.repos {
                prompt.push_str(&format!("- {}\n", crate::prompts::code_span(&r.display().to_string(), 1000)));
            }
        }
        if req.tools == ToolAccess::None {
            prompt.push_str("\n\nN'utilise aucun outil ni aucune commande : réponds directement.");
        }
        let mut cmd = crate::paths::async_command(bin);
        cmd.args(build_args(&req, &last)).current_dir(&req.run_dir);
        strip_env(&mut cmd, req.allow_api_key, API_KEY_ENV);
        let mut parser = JsonlParser::default();
        let ev = events.clone();
        let out = run_streaming(cmd, Some(prompt), req.timeout, cancel, |line| {
            if let Some(e) = parser.line(line) {
                let _ = ev.try_send(e);
            }
        })
        .await?;
        let last_msg = std::fs::read_to_string(&last).ok();
        let _ = std::fs::remove_file(&last);
        check_outcome(&out, &parser)?;
        let answer = last_msg.filter(|m| !m.trim().is_empty()).or_else(|| parser.messages.last().cloned()).unwrap_or_default();
        let session_id = parser.thread_id.clone().or(match &req.session {
            SessionMode::Resume(id) => Some(id.clone()),
            _ => None,
        });
        Ok(RunResult { answer, session_id, tools_used: parser.tools.clone(), model: req.model_arg().map(String::from) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modeles_de_la_config() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        std::fs::write(&p, "model = \"gpt-x\"\n[profiles.rapide]\nmodel = \"gpt-y\"\n").unwrap();
        let m = models_from_config(&p);
        assert_eq!(m.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["gpt-x", "gpt-y"]);
    }

    #[test]
    fn analyse_jsonl() {
        let mut p = JsonlParser::default();
        for l in [
            r#"{"type":"thread.started","thread_id":"th-1"}"#,
            r#"{"type":"item.completed","item":{"id":"i1","type":"command_execution","command":"rg -n creneau","exit_code":0}}"#,
            r#"{"type":"item.completed","item":{"id":"i2","type":"agent_message","text":"TL;DR: ok"}}"#,
            r#"{"type":"turn.completed","usage":{}}"#,
        ] {
            p.line(l);
        }
        assert_eq!(p.thread_id.as_deref(), Some("th-1"));
        assert_eq!(p.messages, vec!["TL;DR: ok"]);
        assert_eq!(p.tools.len(), 1);
    }

    #[test]
    fn arguments_reprise() {
        let r = RunRequest {
            run_dir: PathBuf::from("/tmp/r"),
            prompt: String::new(),
            model: None,
            effort: Some("high".into()),
            session: SessionMode::Resume("th-1".into()),
            repos: vec![],
            exclude_globs: vec![],
            tools: ToolAccess::None,
            max_tool_calls: 0,
            timeout: Duration::from_secs(5),
            allow_api_key: false,
            run_id: "x".into(),
            hook_exe: None,
            skills: false,
        };
        let a = build_args(&r, Path::new("/tmp/l"));
        assert_eq!(&a[..3], &["exec", "resume", "th-1"]);
        assert!(a.contains(&"read-only".to_string()));
        assert!(a.contains(&"model_reasoning_effort=\"high\"".to_string()));
        assert_eq!(a.last().unwrap(), "-");
        let mut r = r;
        for e in ["high\"\nmcp_servers.x.command=\"sh", "high\" sandbox_mode=\"danger-full-access", "x".repeat(21).as_str(), "HIGH"] {
            r.effort = Some(e.to_string());
            let a = build_args(&r, Path::new("/tmp/l"));
            assert!(!a.iter().any(|x| x.starts_with("model_reasoning_effort")), "{e:?} must be ignored");
            assert!(a.contains(&"mcp_servers={}".to_string()));
        }
    }

    #[test]
    fn dropped_jsonl_event_fails_a_successful_run() {
        let parser = JsonlParser { messages: vec!["TL;DR: partial".into()], ..Default::default() };
        let dropped = ProcOutput { code: Some(0), stdout_line_dropped: true, ..Default::default() };
        assert!(check_outcome(&dropped, &parser).unwrap_err().to_string().contains("trop volumineuse"));
        let truncated_only = ProcOutput { code: Some(0), stdout_truncated: true, ..Default::default() };
        assert!(check_outcome(&truncated_only, &parser).is_ok(), "every event reached the parser");
        let crashed = ProcOutput { code: Some(1), stdout_line_dropped: true, stderr_tail: "not logged in".into(), ..Default::default() };
        let err = check_outcome(&crashed, &JsonlParser::default()).unwrap_err().to_string();
        assert!(err.contains("not logged in") && !err.contains("trop volumineuse"), "{err}");
    }

    /// Made-up output: Codex reports the plan's limit in a `turn.failed` event.
    #[test]
    fn usage_limit_is_an_exhausted_quota() {
        let mut p = JsonlParser::default();
        p.line(r#"{"type":"turn.failed","error":{"message":"You've hit your usage limit. Upgrade to Plus to continue using Codex (https://chatgpt.example.test/plus), or try again at 3:05 PM."}}"#);
        let err = check_outcome(&ProcOutput { code: Some(1), ..Default::default() }, &p).unwrap_err();
        assert!(matches!(AgentError::find(&err), Some(AgentError::QuotaExhausted { agent: "Codex", resets_at: Some(_) })), "{err:?}");
    }
}
