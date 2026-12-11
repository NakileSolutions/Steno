//! `local`: Sténo's own local model (`steno-llm`, llama.cpp), for the summaries only.
//!
//! No tool, no connector, no session, no network: the request goes in, Markdown comes out. The
//! helper runs as a separate process at a lower priority, so a crash or an out-of-memory error
//! never takes the core down and a meeting that starts meanwhile keeps its transcription. When
//! the request carries the summary's JSON schema, the helper constrains the final ```` ```json ````
//! block to it: the block always parses.

use super::*;
use crate::agents::process::{ProcOutput, run_streaming};
use crate::local_model;
use anyhow::Context;

pub(crate) struct Local;

/// A summary on a CPU takes minutes: the tier's timeout (meant for cloud agents) is raised to this.
const MIN_TIMEOUT: Duration = Duration::from_secs(3 * 3600);

/// Held while the helper runs (see `run`): one model in memory at a time.
static RUNNING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Held by the job writing a summary with the local AI, from the moment it is decided that the
/// job runs until it ends (`jobs::execute`), across the several runs of one summary.
static RESERVED: std::sync::LazyLock<Arc<tokio::sync::Mutex<()>>> = std::sync::LazyLock::new(Default::default);

/// Reserves the local AI for one summary job; `None` while another job holds it.
pub(crate) fn reserve() -> Option<tokio::sync::OwnedMutexGuard<()>> {
    RESERVED.clone().try_lock_owned().ok()
}

/// Exit code of the helper when the request does not fit in the model's context window.
pub(crate) const EXIT_CONTEXT_OVERFLOW: i32 = 3;

/// The request was too long for the model's context window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TooLong;

impl std::fmt::Display for TooLong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("réunion trop longue pour le modèle local")
    }
}

impl std::error::Error for TooLong {}

/// Generation request written for the helper (`steno-llm generate --job`).
pub(crate) fn job(system: &str, prompt: &str, json: Option<&JsonOutput>, n_ctx: u32) -> serde_json::Value {
    let mode = match json {
        Some(j) if j.only => "json",
        Some(_) => "markdown_json",
        None => "text",
    };
    serde_json::json!({
        "system": system,
        "user": prompt,
        "mode": mode,
        "json_schema": json.map(|j| &j.schema),
        "n_ctx": n_ctx,
        "max_tokens": 3000,
        "max_json_tokens": 2500,
        "temperature": 0.2,
        "seed": 42,
    })
}

/// Runs the helper on a job, sent on its standard input (no file holds the request, even after a
/// crash); the answer is its standard output.
pub(crate) async fn generate(
    m: &local_model::CatalogModel,
    job: String,
    run_dir: &Path,
    timeout: Duration,
    cancel: CancellationToken,
) -> Result<String> {
    let helper = local_model::helper().context("programme steno-llm introuvable : réinstallez Sténo")?;
    if !local_model::installed(m) {
        anyhow::bail!("modèle local non téléchargé : Réglages → Agent IA → Modèle local");
    }
    if !local_model::machine().cpu_supported {
        anyhow::bail!("ce processeur ne peut pas faire tourner le modèle local (AVX2 requis)");
    }
    let model_path = local_model::model_path(m);
    // Lower priority than the app and the audio sidecar.
    #[cfg(windows)]
    let mut cmd = {
        /// `BELOW_NORMAL_PRIORITY_CLASS`, Windows' counterpart of `nice -n 10`.
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        let mut c = crate::paths::async_command(&helper);
        c.creation_flags(BELOW_NORMAL_PRIORITY_CLASS);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = match crate::paths::resolve_program("nice") {
        Ok(nice) => {
            let mut c = crate::paths::async_command(nice);
            c.args(["-n", "10"]).arg(&helper);
            c
        }
        Err(_) => crate::paths::async_command(&helper),
    };
    cmd.arg("generate").arg("--model").arg(&model_path).args(["--job", "-"]).current_dir(run_dir);
    // On an internal error, ggml would start `gdb` (looked up in the PATH) and print a backtrace,
    // fragments of the request included, to stderr, which the core keeps in its errors.
    cmd.env("GGML_NO_BACKTRACE", "1");
    let out = run_streaming(cmd, Some(job), timeout.max(MIN_TIMEOUT), cancel, |_| {}).await?;
    answer_of(out)
}

/// The helper's answer, or why there is none.
fn answer_of(out: ProcOutput) -> Result<String> {
    if out.cancelled {
        return Err(AgentError::Cancelled.into());
    }
    if out.code == Some(EXIT_CONTEXT_OVERFLOW) {
        return Err(TooLong.into());
    }
    if !out.success() {
        return Err(out.failure("Le modèle local").into());
    }
    if let Some(done) = out.stderr_tail.lines().rev().find(|l| l.contains("\"event\":\"done\"")) {
        tracing::info!("local model: {done}");
    }
    Ok(out.complete_stdout("Le modèle local")?.trim().to_string())
}

#[async_trait]
impl AgentAdapter for Local {
    fn id(&self) -> &'static str {
        local_model::AGENT_ID
    }
    fn display_name(&self) -> &'static str {
        "IA locale (comptes rendus)"
    }
    fn support(&self) -> Support {
        // Supported for the summaries in 1.0 (D-007).
        Support::Supported
    }
    async fn detect(&self) -> Detection {
        let helper = local_model::helper();
        let installed = local_model::catalog().1.into_iter().find(local_model::installed);
        let error = if helper.is_none() {
            Some("programme steno-llm introuvable : réinstallez Sténo".to_string())
        } else if installed.is_none() {
            Some("modèle local non téléchargé : Réglages → Agent IA → Modèle local".to_string())
        } else {
            None
        };
        Detection { installed: error.is_none(), version: installed.map(|m| m.name), path: helper.map(|p| p.display().to_string()), error }
    }
    fn api_keys(&self) -> ApiKeys {
        ApiKeys::Unused
    }
    fn capabilities(&self) -> Capabilities {
        // No tool at all: it cannot read or write anything.
        Capabilities {
            resume_session: false,
            stream_json: false,
            read_only_files: true,
            tool_deny_list: false,
            extra_dirs: false,
            reads_any_file: false,
            may_write_files: false,
        }
    }
    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        Ok(local_model::catalog().1.iter().map(|m| ModelInfo::new(&m.id, &m.name, Some(&m.license))).collect())
    }
    async fn list_mcp(&self) -> Result<Vec<McpServer>> {
        Ok(vec![])
    }
    async fn sync_instructions(&self, run_dir: &Path, instructions: &Instructions) -> Result<()> {
        std::fs::create_dir_all(run_dir)?;
        crate::paths::write_private(&run_dir.join("INSTRUCTIONS.md"), instructions.markdown.as_bytes())?;
        Ok(())
    }
    async fn apply_policy(&self, _policy: &ReadOnlyPolicy, _run_dir: &Path) -> Result<()> {
        Ok(())
    }
    async fn run(&self, req: RunRequest, events: mpsc::Sender<AgentEvent>, cancel: CancellationToken) -> Result<RunResult> {
        if !matches!(&req.tools, ToolAccess::None) {
            anyhow::bail!("le modèle local n'a accès à aucun outil");
        }
        let _ = events.send(AgentEvent::Started).await;
        crate::paths::create_private_dir(&req.run_dir.join(".steno"))?;
        let system = std::fs::read_to_string(req.run_dir.join("INSTRUCTIONS.md")).unwrap_or_default();
        // The settings' `agent.local_model`, passed as the model (`AgentSettings::model_for`).
        let m = local_model::model(req.model.as_deref().unwrap_or_default()).context("aucun modèle local dans le catalogue")?;
        let job = job(&system, &req.prompt, req.json_schema.as_ref(), m.n_ctx).to_string();
        // One model in memory at a time: two summaries never run side by side (several GB each).
        let answer = tokio::select! {
            guard = RUNNING.lock() => {
                let answer = generate(&m, job, &req.run_dir, req.timeout, cancel).await;
                drop(guard);
                answer
            }
            _ = cancel.cancelled() => Err(AgentError::Cancelled.into()),
        };
        Ok(RunResult { answer: answer?, model: Some(m.id), ..Default::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_job_constrains_its_json_block() {
        let schema = serde_json::json!({ "type": "object" });
        let out = JsonOutput { schema: schema.clone(), only: false };
        let j = job("consignes", "demande", Some(&out), 32_768);
        assert_eq!(j["mode"], "markdown_json");
        assert_eq!(j["json_schema"], schema);
        let j = job("consignes", "demande", Some(&JsonOutput { only: true, ..out }), 32_768);
        assert_eq!(j["mode"], "json");
        assert_eq!(j["n_ctx"], 32_768);
        let j = job("", "dis OK", None, 8192);
        assert_eq!(j["mode"], "text");
        assert!(j["json_schema"].is_null());
    }

    /// Exit code 3 of the helper: a request too long for the model, told as such (localized).
    #[test]
    fn a_request_too_long_for_the_model_is_told_apart() {
        let out = |code| ProcOutput {
            code: Some(code),
            stdout: String::new(),
            stdout_truncated: false,
            stdout_line_dropped: false,
            stderr_tail: r#"{"event":"error","code":"context_overflow"}"#.into(),
            timed_out: false,
            cancelled: false,
        };
        let err = answer_of(out(EXIT_CONTEXT_OVERFLOW)).unwrap_err();
        assert!(err.downcast_ref::<TooLong>().is_some());
        assert_eq!(err.to_string(), "réunion trop longue pour le modèle local");
        assert_eq!(crate::i18n_messages::localize("en", &err.to_string()), "meeting too long for the local model");
        let err = answer_of(out(1)).unwrap_err();
        assert!(err.downcast_ref::<TooLong>().is_none(), "{err:#}");
    }

    #[tokio::test]
    async fn the_local_model_has_no_tool() {
        let caps = Local.capabilities();
        assert!(!caps.tool_deny_list && !caps.extra_dirs && !caps.resume_session && caps.read_only_files && !caps.reads_any_file);
        assert!(Local.list_mcp().await.unwrap().is_empty());
    }
}
