//! Adaptateur Gemini CLI (`gemini -p`), expérimental.
//!
//! Lecture seule : mode d'approbation par défaut (en mode non interactif, les outils qui
//! demandent une approbation — écriture, shell — sont refusés) et aucun serveur MCP
//! autorisé (`--allowed-mcp-server-names` avec un nom inexistant). À VÉRIFIER (S3).

use super::*;
use crate::agents::process::run_streaming;
use serde_json::Value;

const BIN: &str = "gemini";
const API_KEY_ENV: &[&str] = &["GEMINI_API_KEY", "GOOGLE_API_KEY"];

#[derive(Default)]
pub(crate) struct Gemini;

pub(crate) fn build_args(req: &RunRequest) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "--output-format".into(),
        "json".into(),
        "--approval-mode".into(),
        "default".into(),
        "--allowed-mcp-server-names".into(),
        "steno-aucun-serveur".into(),
    ];
    if let Some(m) = req.model_arg() {
        a.push("-m".into());
        a.push(m.into());
    }
    if req.tools != ToolAccess::None {
        for r in &req.repos {
            a.push("--include-directories".into());
            a.push(r.display().to_string());
        }
    }
    a.push("-p".into());
    a.push("Réponds à la demande ci-dessus en suivant GEMINI.md.".into());
    a
}

/// The last top-level JSON object of `stdout` that `accept` takes, for the CLIs that answer in
/// JSON (Gemini CLI, Antigravity, Grok Build). The object may span several lines and may be
/// preceded or followed by other text (an update or credentials notice, a warning): each line
/// that starts with `{` is tried as the start of one JSON value, and the text after that value
/// is ignored. An object nested in another one is never a candidate.
pub(crate) fn find_json_object(stdout: &str, accept: impl Fn(&Value) -> bool) -> Option<Value> {
    let mut found = None;
    let mut pos = 0;
    while pos < stdout.len() {
        let line_end = stdout[pos..].find('\n').map_or(stdout.len(), |i| pos + i + 1);
        let start = line_end - stdout[pos..line_end].trim_start().len();
        let mut next = line_end;
        if stdout[start..].starts_with('{') {
            let mut values = serde_json::Deserializer::from_str(&stdout[start..]).into_iter::<Value>();
            if let Some(Ok(v)) = values.next() {
                // Go on after the line where the value ends: the lines inside it are not
                // candidates.
                let end = start + values.byte_offset();
                next = stdout[end..].find('\n').map_or(stdout.len(), |i| end + i + 1);
                if v.is_object() && accept(&v) {
                    found = Some(v);
                }
            }
        }
        pos = next;
    }
    found
}

pub(crate) fn parse_output(stdout: &str) -> (String, Option<String>) {
    let shape = |v: &Value| ["response", "stats", "error"].iter().any(|k| v.get(*k).is_some());
    if let Some(v) = find_json_object(stdout, shape) {
        let answer = v.get("response").and_then(|r| r.as_str()).unwrap_or_default().to_string();
        let model = v.pointer("/stats/models").and_then(|m| m.as_object()).and_then(|m| m.keys().next().cloned());
        return (answer, model);
    }
    (stdout.trim().to_string(), None)
}

#[async_trait]
impl AgentAdapter for Gemini {
    fn id(&self) -> &'static str {
        "gemini"
    }
    fn display_name(&self) -> &'static str {
        "Gemini CLI"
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
            resume_session: false,
            stream_json: false,
            read_only_files: true,
            tool_deny_list: false,
            extra_dirs: true,
            reads_any_file: true,
            may_write_files: false,
        }
    }
    async fn list_mcp(&self) -> Result<Vec<McpServer>> {
        run_mcp_list(BIN, &["mcp", "list"]).await
    }
    async fn sync_instructions(&self, run_dir: &Path, instructions: &Instructions) -> Result<()> {
        std::fs::create_dir_all(run_dir)?;
        std::fs::write(run_dir.join("GEMINI.md"), &instructions.markdown)?;
        Ok(())
    }
    async fn apply_policy(&self, _policy: &ReadOnlyPolicy, _run_dir: &Path) -> Result<()> {
        Ok(())
    }
    async fn run(&self, req: RunRequest, _events: mpsc::Sender<AgentEvent>, cancel: CancellationToken) -> Result<RunResult> {
        if matches!(&req.tools, ToolAccess::ReadOnly { connectors } if !connectors.is_empty()) {
            anyhow::bail!("Gemini CLI ne sait pas bloquer les outils MCP en écriture : connecteurs refusés");
        }
        let bin = installed(BIN).ok_or(AgentError::NotFound { agent: "Gemini CLI", bin: BIN })?;
        let mut cmd = crate::paths::async_command(bin);
        cmd.args(build_args(&req)).current_dir(&req.run_dir);
        strip_env(&mut cmd, req.allow_api_key, self.api_keys());
        let out = run_streaming(cmd, Some(req.prompt.clone()), req.timeout, cancel, |_| {}).await?;
        if out.cancelled {
            return Err(AgentError::Cancelled.into());
        }
        if !out.success() {
            return Err(out.failure("Gemini CLI").into());
        }
        let (answer, model) = parse_output(out.complete_stdout("Gemini CLI")?);
        Ok(RunResult { answer, session_id: None, tools_used: vec![], model: model.or_else(|| req.model_arg().map(String::from)) })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sortie_json() {
        let (a, m) = super::parse_output(r#"{"response":"TL;DR: ok","stats":{"models":{"m-1":{}}}}"#);
        assert_eq!(a, "TL;DR: ok");
        assert_eq!(m.as_deref(), Some("m-1"));
        assert_eq!(super::parse_output("texte brut\n").0, "texte brut");
    }

    /// Made-up outputs: a notice printed before the JSON, pretty-printed JSON, a JSON notice
    /// after the result, and garbage.
    #[test]
    fn json_is_found_wherever_it_sits_in_stdout() {
        let notice = "Loaded cached credentials.\n{\"response\":\"TL;DR: ok\",\"stats\":{\"models\":{\"m-1\":{}}}}\n";
        assert_eq!(super::parse_output(notice), ("TL;DR: ok".to_string(), Some("m-1".to_string())));
        let pretty = "{\n  \"response\": \"TL;DR: ok\",\n  \"stats\": {\n    \"models\": {\n      \"m-1\": {}\n    }\n  }\n}\n";
        assert_eq!(super::parse_output(pretty), ("TL;DR: ok".to_string(), Some("m-1".to_string())));
        let both = format!("Warning: a newer version is available.\n{pretty}{{\"update\":\"1.2.3\"}}\n");
        assert_eq!(super::parse_output(&both).0, "TL;DR: ok", "a JSON notice of another shape is not the result");
        let garbage = "Loaded cached credentials.\n{ not json\n";
        assert_eq!(super::parse_output(garbage).0, garbage.trim(), "no JSON of the expected shape: the text as is");
    }

    #[test]
    fn find_json_object_takes_top_level_objects_only() {
        use serde_json::json;
        let any = |_: &serde_json::Value| true;
        assert_eq!(super::find_json_object("{\"a\":1}", any), Some(json!({"a": 1})));
        assert_eq!(super::find_json_object("  {\"a\":1}  \n", any), Some(json!({"a": 1})));
        let nested = "{\n  \"a\": [\n    {\"b\": 1}\n  ]\n}";
        let has_b = |v: &serde_json::Value| v.get("b").is_some();
        assert_eq!(super::find_json_object(nested, has_b), None, "an object nested in another is not a candidate");
        assert_eq!(super::find_json_object("[1, 2]", any), None, "only an object counts");
        assert_eq!(super::find_json_object("{\"a\":1}\n{\"a\":2}", any), Some(json!({"a": 2})), "the last one wins");
        assert_eq!(super::find_json_object("", any), None);
        assert_eq!(super::find_json_object("note: {\"a\":1}", any), None, "an object starts a line");
    }

    /// Made-up output: Gemini CLI exits with the API's 429 on stderr.
    #[test]
    fn exhausted_quota_is_told_apart() {
        use crate::agents::AgentError;
        use crate::agents::process::ProcOutput;
        let daily =
            ProcOutput { code: Some(1), stderr_tail: "You have exhausted your daily quota on this model.".into(), ..Default::default() };
        assert_eq!(daily.failure("Gemini CLI"), AgentError::QuotaExhausted { agent: "Gemini CLI", resets_at: None });
        let per_minute = ProcOutput {
            code: Some(1),
            stderr_tail: r#"[API Error: {"error":{"code":429,"message":"Quota exceeded for quota metric. Please retry in 23.5s.","status":"RESOURCE_EXHAUSTED"}}]"#.into(),
            ..Default::default()
        };
        assert!(matches!(per_minute.failure("Gemini CLI"), AgentError::QuotaExhausted { resets_at: Some(_), .. }));
    }
}
