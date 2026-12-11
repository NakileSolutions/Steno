//! Adaptateur Antigravity CLI (`agy -p`), expérimental. Ce CLI peut écrire des fichiers même
//! quand Sténo le demande en lecture seule (D-008) : voir `may_write_files` et l'avertissement.
//! Doc : <https://antigravity.google/docs/cli/reference/> et /docs/cli/headless/.
//!
//! - Non interactif : `agy -p "<invite>" --output-format json` → objet `{conversation_id,
//!   status, response, error, …}`. The CLI documents no other way to pass a single prompt (no
//!   standard input outside `--input-format stream-json`, no file): the full prompt,
//!   instructions included, is written to a mode 600 file of the run folder, and `-p` only
//!   points to it (`write_prompt_file`). Arguments are readable by every local account, and
//!   Linux refuses one longer than 128 KiB.
//! - Modèle : `--model <slug>` (liste : `agy models`) ; réflexion : `--effort low|…|max`.
//! - Reprise : `--conversation <conversation_id>`.
//! - Lecture seule : en mode non interactif, tout outil qui demande une approbation (écriture,
//!   commande) est refusé d'office (« soft-denied ») ; on ne passe jamais
//!   `--dangerously-skip-permissions`. Les outils MCP ne peuvent pas être filtrés par motif :
//!   connecteurs non activables. À VÉRIFIER (S3).
//! - PAS en lecture seule (1.5.29, #1015) : avec `toolPermission: "always-proceed"`, un outil
//!   d'écriture s'exécute, et `--settings '{"toolPermission":"request-review"}'` ne l'empêche pas.
//!   Accepté par le mainteneur, avec avertissement (D-008) ; aucun autre agent n'est concerné.

use super::*;
use crate::agents::process::{ProcOutput, run_streaming};
use serde_json::Value;

const BIN: &str = "agy";

/// Answer and conversation id of a finished run. A failed run reports its own cause (timeout,
/// exit code, stderr) even when its stdout is incomplete; only a successful run whose stdout is
/// incomplete reports "output too large".
fn outcome(out: &ProcOutput) -> Result<(String, Option<String>)> {
    if out.cancelled {
        return Err(AgentError::Cancelled.into());
    }
    if !out.success() && out.stdout_incomplete() {
        return Err(out.failure("Antigravity").into());
    }
    let (answer, conv, err) = parse_output(out.complete_stdout("Antigravity")?);
    if !out.success() || (answer.is_empty() && err.is_some()) {
        return Err(err.map_or_else(|| out.failure("Antigravity"), |m| AgentError::reported("Antigravity", m)).into());
    }
    Ok((answer, conv))
}
const API_KEY_ENV: &[&str] = &["GEMINI_API_KEY", "GOOGLE_API_KEY"];

#[derive(Default)]
pub(crate) struct Antigravity;

/// `agy` arguments; `instruction` is the short instruction pointing to the prompt file.
pub(crate) fn build_args(req: &RunRequest, instruction: &str) -> Vec<String> {
    let mut a: Vec<String> = vec!["-p".into(), instruction.into(), "--output-format".into(), "json".into()];
    if let Some(m) = req.model_arg() {
        a.push("--model".into());
        a.push(m.into());
    }
    if let Some(e) = req.effort_arg() {
        a.push("--effort".into());
        a.push(e.into());
    }
    if let SessionMode::Resume(id) = &req.session {
        a.push("--conversation".into());
        a.push(id.clone());
    }
    a
}

/// (réponse, identifiant de conversation, erreur).
pub(crate) fn parse_output(stdout: &str) -> (String, Option<String>, Option<String>) {
    // The JSON may span several lines, with notices before or after it.
    fn result(v: &Value) -> &Value {
        v.get("result").filter(|r| r.is_object()).unwrap_or(v)
    }
    let shape = |v: &Value| ["response", "status", "conversation_id", "error"].iter().any(|k| result(v).get(*k).is_some());
    if let Some(v) = gemini::find_json_object(stdout, shape) {
        let obj = result(&v);
        let s = |k: &str| obj.get(k).and_then(|x| x.as_str()).map(String::from);
        let status = s("status").unwrap_or_default();
        let err = s("error").or_else(|| (!status.is_empty() && status != "SUCCESS").then(|| format!("statut {status}")));
        return (s("response").unwrap_or_default(), s("conversation_id"), err);
    }
    (stdout.trim().to_string(), None, None)
}

#[async_trait]
impl AgentAdapter for Antigravity {
    fn id(&self) -> &'static str {
        "antigravity"
    }
    fn display_name(&self) -> &'static str {
        "Antigravity"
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
            read_only_files: false,
            tool_deny_list: false,
            extra_dirs: false,
            reads_any_file: true,
            may_write_files: true,
        }
    }
    fn efforts(&self) -> Vec<&'static str> {
        vec!["low", "medium", "high", "xhigh", "max"]
    }
    fn lists_models(&self) -> bool {
        true
    }
    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        Ok(parse_model_list(&run_text(BIN, &["models"]).await?))
    }
    async fn list_mcp(&self) -> Result<Vec<McpServer>> {
        // Pas de commande documentée pour lister les serveurs MCP hors mode interactif.
        Ok(vec![])
    }
    async fn sync_instructions(&self, run_dir: &Path, instructions: &Instructions) -> Result<()> {
        std::fs::create_dir_all(run_dir)?;
        // Fichier de consignes lu par Antigravity : À VÉRIFIER ; les consignes sont aussi dans l'invite.
        std::fs::write(run_dir.join("AGENTS.md"), &instructions.markdown)?;
        std::fs::write(run_dir.join("GEMINI.md"), &instructions.markdown)?;
        Ok(())
    }
    async fn apply_policy(&self, _policy: &ReadOnlyPolicy, _run_dir: &Path) -> Result<()> {
        Ok(())
    }
    async fn run(&self, req: RunRequest, _events: mpsc::Sender<AgentEvent>, cancel: CancellationToken) -> Result<RunResult> {
        if matches!(&req.tools, ToolAccess::ReadOnly { connectors } if !connectors.is_empty()) {
            anyhow::bail!("Antigravity ne sait pas bloquer les outils MCP en écriture : connecteurs refusés");
        }
        let bin = installed(BIN).ok_or(AgentError::NotFound { agent: "Antigravity", bin: BIN })?;
        let instructions = std::fs::read_to_string(req.run_dir.join("AGENTS.md")).unwrap_or_default();
        let mut prompt = format!("{instructions}\n\n---\n\n{}", req.prompt);
        match &req.tools {
            ToolAccess::None => prompt.push_str("\n\nN'utilise aucun autre outil que la lecture de ce fichier : réponds directement."),
            ToolAccess::ReadOnly { .. } if !req.repos.is_empty() => {
                prompt.push_str("\n\nDépôts lisibles (lecture seule) :\n");
                for r in &req.repos {
                    prompt.push_str(&format!("- {}\n", crate::prompts::code_span(&r.display().to_string(), 1000)));
                }
            }
            _ => {}
        }
        let instruction = write_prompt_file(&req.run_dir, &req.run_id, &prompt)?;
        let mut cmd = crate::paths::async_command(bin);
        cmd.args(build_args(&req, &instruction)).current_dir(&req.run_dir);
        strip_env(&mut cmd, req.allow_api_key, self.api_keys());
        let out = run_streaming(cmd, None, req.timeout, cancel, |_| {}).await;
        let _ = std::fs::remove_file(prompt_file(&req.run_dir, &req.run_id));
        let out = out?;
        let (answer, conv) = outcome(&out)?;
        Ok(RunResult { answer, session_id: conv, tools_used: vec![], model: req.model_arg().map(String::from) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sortie_json_et_arguments() {
        let (a, c, e) = parse_output(r#"{"conversation_id":"c-1","status":"SUCCESS","response":"TL;DR: ok","num_turns":1}"#);
        assert_eq!((a.as_str(), c.as_deref(), e), ("TL;DR: ok", Some("c-1"), None));
        let (_, _, e) = parse_output(r#"{"conversation_id":"c-1","status":"ERROR","error":"quota"}"#);
        assert_eq!(e.as_deref(), Some("quota"));
        assert_eq!(parse_output("texte brut\n").0, "texte brut");
        let r = RunRequest {
            run_dir: PathBuf::from("/tmp"),
            prompt: String::new(),
            model: Some("gemini-x".into()),
            effort: Some("max".into()),
            session: SessionMode::Resume("c-1".into()),
            repos: vec![],
            exclude_globs: vec![],
            tools: ToolAccess::None,
            max_tool_calls: 0,
            timeout: Duration::from_secs(5),
            allow_api_key: false,
            run_id: "x".into(),
            hook_exe: None,
            skills: false,
            json_schema: None,
        };
        let a = build_args(&r, "bonjour").join(" ");
        assert!(a.starts_with("-p bonjour --output-format json"));
        assert!(a.contains("--model gemini-x") && a.contains("--effort max") && a.contains("--conversation c-1"));
    }

    /// Made-up outputs: pretty-printed JSON, a notice before it, a JSON notice after it, garbage.
    #[test]
    fn json_is_found_wherever_it_sits_in_stdout() {
        let pretty = "{\n  \"conversation_id\": \"c-1\",\n  \"status\": \"SUCCESS\",\n  \"response\": \"TL;DR: ok\"\n}\n";
        assert_eq!(parse_output(pretty), ("TL;DR: ok".to_string(), Some("c-1".to_string()), None));
        let noisy = format!("Checking for updates…\n{pretty}{{\"notice\":\"a newer version is available\"}}\n");
        assert_eq!(parse_output(&noisy), ("TL;DR: ok".to_string(), Some("c-1".to_string()), None));
        let wrapped = "{\n  \"result\": {\n    \"status\": \"SUCCESS\",\n    \"response\": \"TL;DR: ok\"\n  }\n}";
        assert_eq!(parse_output(wrapped).0, "TL;DR: ok");
        let garbage = "Checking for updates…\n{ not json";
        assert_eq!(parse_output(garbage), (garbage.to_string(), None, None));
    }

    #[test]
    fn incomplete_stdout_never_hides_the_failure() {
        let timed_out = ProcOutput { timed_out: true, stdout_truncated: true, ..Default::default() };
        assert_eq!(outcome(&timed_out).unwrap_err().to_string(), "Antigravity : délai dépassé");
        let crashed = ProcOutput { code: Some(2), stdout_line_dropped: true, stderr_tail: "internal error".into(), ..Default::default() };
        let err = outcome(&crashed).unwrap_err().to_string();
        assert!(err.contains("internal error") && !err.contains("trop volumineuse"), "{err}");
        let ok_but_cut = ProcOutput { code: Some(0), stdout_truncated: true, ..Default::default() };
        assert!(outcome(&ok_but_cut).unwrap_err().to_string().contains("trop volumineuse"));
        let failed_with_json =
            ProcOutput { code: Some(1), stdout: r#"{"status":"ERROR","error":"bad model"}"#.into(), ..Default::default() };
        assert_eq!(outcome(&failed_with_json).unwrap_err().to_string(), "bad model", "the JSON error of a complete stdout");
    }

    /// Made-up output: Antigravity reports the Gemini API's exhausted quota as a JSON error.
    #[test]
    fn exhausted_quota_is_told_apart() {
        let out = ProcOutput {
            code: Some(1),
            stdout: r#"{"status":"ERROR","error":"RESOURCE_EXHAUSTED: You have exhausted your daily quota on this model."}"#.into(),
            ..Default::default()
        };
        let err = outcome(&out).unwrap_err();
        assert!(matches!(AgentError::find(&err), Some(AgentError::QuotaExhausted { agent: "Antigravity", resets_at: None })), "{err:?}");
    }
}
