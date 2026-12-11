//! Adaptateurs d'agent IA. **Seul endroit** du code qui connaît les noms des CLI, leurs
//! options et leurs formats de sortie (PLAN §5.3, docs/contracts.md §3).

mod antigravity;
mod claude_code;
mod codex;
mod custom;
mod error;
#[cfg(test)]
pub(crate) mod fake;
mod gemini;
mod grok;
mod local;
mod opencode;
pub(crate) mod output;
pub(crate) mod process;
mod sessions;
pub mod skill;

use crate::policy::ReadOnlyPolicy;
use anyhow::{Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub(crate) use antigravity::Antigravity;
pub(crate) use claude_code::{ClaudeCode, GIT_BASH_ROW, git_bash_item};
pub(crate) use codex::Codex;
pub(crate) use custom::Custom;
pub(crate) use error::AgentError;
pub(crate) use gemini::Gemini;
pub(crate) use grok::Grok;
pub(crate) use local::{Local, TooLong as LocalTooLong, reserve as reserve_local};
pub(crate) use opencode::OpenCode;
pub(crate) use sessions::{RunTrace, valid_session_id};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Support {
    Supported,
    Experimental,
    Generic,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub(crate) struct Detection {
    pub installed: bool,
    pub version: Option<String>,
    pub path: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
pub struct Capabilities {
    pub resume_session: bool,
    pub stream_json: bool,
    pub read_only_files: bool,
    pub tool_deny_list: bool,
    pub extra_dirs: bool,
    /// Sténo does not limit which files this agent reads: it can reach Sténo's own data,
    /// confidential meetings included. The interface warns when such an agent is chosen
    /// (D-002); the "agent only reads" table of `SECURITY.md` says why for each one.
    pub reads_any_file: bool,
    /// The agent can write files on the computer although Sténo asks it to be read-only, and
    /// nothing Sténo sets stops it (D-008). The interface and `steno doctor` warn when it is
    /// chosen; this never blocks it.
    pub may_write_files: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct McpServer {
    pub name: String,
    pub status: String,
}

/// Modèle proposé par un CLI (liste indicative : la saisie libre reste possible).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub note: Option<String>,
}

impl ModelInfo {
    pub(crate) fn new(id: &str, name: &str, note: Option<&str>) -> ModelInfo {
        ModelInfo { id: id.into(), name: name.into(), note: note.map(String::from) }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentInfo {
    pub id: String,
    pub name: String,
    pub support: Support,
    pub installed: bool,
    pub version: Option<String>,
    pub error: Option<String>,
    pub capabilities: Capabilities,
    /// Niveaux de réflexion acceptés (vide = non réglable).
    pub efforts: Vec<String>,
    /// `list_models` interroge réellement le CLI.
    pub lists_models: bool,
}

/// Consignes à installer dans le dossier d'exécution.
#[derive(Debug, Clone)]
pub(crate) struct Instructions {
    pub markdown: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SessionMode {
    None,
    New(String),
    Resume(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ToolAccess {
    None,
    ReadOnly { connectors: Vec<String> },
}

#[derive(Debug, Clone)]
pub(crate) struct RunRequest {
    pub run_dir: PathBuf,
    pub prompt: String,
    pub model: Option<String>,
    /// Niveau de réflexion (« low », « high »…), `None` = défaut du CLI.
    pub effort: Option<String>,
    pub session: SessionMode,
    pub repos: Vec<PathBuf>,
    /// Patterns excluded from the repositories (`Repo.exclude_globs`), enforced by the policy hook.
    pub exclude_globs: Vec<String>,
    pub tools: ToolAccess,
    pub max_tool_calls: u32,
    pub timeout: Duration,
    /// Autoriser les clés d'API présentes dans l'environnement (désactivé par défaut).
    pub allow_api_key: bool,
    /// Identifiant unique de l'exécution (fichiers temporaires).
    pub run_id: String,
    /// Exécutable qui sait répondre à `policy-hook <fichier>`.
    pub hook_exe: Option<PathBuf>,
    /// Laisser l'agent utiliser les skills de l'utilisateur (recherches seulement).
    pub skills: bool,
    /// JSON expected in the answer (summaries). An adapter that can constrain its decoding to
    /// the schema does (`local`); the others rely on the prompt.
    pub json_schema: Option<JsonOutput>,
}

/// Structured part of an answer.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct JsonOutput {
    pub schema: serde_json::Value,
    /// The whole answer is the JSON value; otherwise Markdown ending with a ```` ```json ```` block.
    pub only: bool,
}

impl RunRequest {
    /// Model to put on the agent's command line. A value that is not a valid identifier
    /// (`valid_model_id`) is left out, whatever let it through: starting with `-`, a CLI would
    /// read it as an option.
    pub(crate) fn model_arg(&self) -> Option<&str> {
        let m = self.model.as_deref()?;
        if crate::settings::valid_model_id(m) {
            return Some(m);
        }
        tracing::warn!("model ignored (not a valid identifier): {m:?}");
        None
    }

    /// Reasoning level to put on the agent's command line, under the same rule (`valid_effort`).
    pub(crate) fn effort_arg(&self) -> Option<&str> {
        let e = self.effort.as_deref()?;
        if crate::settings::valid_effort(e) {
            return Some(e);
        }
        tracing::warn!("reasoning level ignored (characters not allowed): {e:?}");
        None
    }
}

#[derive(Debug, Clone)]
pub(crate) enum AgentEvent {
    Started,
    ToolCall { name: String },
    Text,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RunResult {
    pub answer: String,
    pub session_id: Option<String>,
    pub tools_used: Vec<String>,
    pub model: Option<String>,
}

#[async_trait]
pub(crate) trait AgentAdapter: Send + Sync {
    fn id(&self) -> &'static str;
    fn display_name(&self) -> &'static str;
    fn support(&self) -> Support;
    async fn detect(&self) -> Detection;
    /// The CLI version Sténo's options and output parsing were checked against, as
    /// `(major, minor)`: any patch of it. `steno doctor` warns about an installed version outside
    /// it, since a new version may rename an option or change its output (PLAN §13). Mirrored by
    /// the "Version checked" column of `docs/adapters.md`. Default: no version checked yet.
    fn checked_version(&self) -> Option<(u64, u64)> {
        None
    }
    fn capabilities(&self) -> Capabilities;
    /// Niveaux de réflexion acceptés par le CLI (vide = non réglable).
    fn efforts(&self) -> Vec<&'static str> {
        vec![]
    }
    /// `true` si `list_models` interroge le CLI (sinon : suggestions statiques).
    fn lists_models(&self) -> bool {
        false
    }
    /// Modèles proposés (indicatif).
    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        Ok(vec![])
    }
    async fn list_mcp(&self) -> Result<Vec<McpServer>>;
    async fn sync_instructions(&self, run_dir: &Path, instructions: &Instructions) -> Result<()>;
    async fn apply_policy(&self, policy: &ReadOnlyPolicy, run_dir: &Path) -> Result<()>;
    async fn run(&self, req: RunRequest, events: mpsc::Sender<AgentEvent>, cancel: CancellationToken) -> Result<RunResult>;
    /// What the agent's process gets of the API keys found in Sténo's environment. `run` strips
    /// them with [`strip_env`] from this value, and `steno doctor` reports on the same one.
    fn api_keys(&self) -> ApiKeys;
    /// Removes what the CLI kept of these runs in its own session history, where its location is
    /// known: only files that are unambiguously one of them (see `sessions`). Best effort, never
    /// fails; returns how many sessions were removed. Default: nothing kept, or not covered.
    fn forget_sessions(&self, _runs: &[RunTrace]) -> usize {
        0
    }
}

/// Construit l'adaptateur choisi. `custom_command` sert à l'adaptateur `custom`.
pub(crate) fn adapter_for(id: &str, custom_command: &str) -> Option<Arc<dyn AgentAdapter>> {
    #[cfg(test)]
    if let Some(fake) = fake::installed(id) {
        return Some(fake);
    }
    Some(match id {
        "claude-code" => Arc::new(ClaudeCode),
        "codex" => Arc::new(Codex),
        "antigravity" => Arc::new(Antigravity),
        "grok" => Arc::new(Grok),
        "gemini" => Arc::new(Gemini),
        "opencode" => Arc::new(OpenCode),
        "custom" => Arc::new(Custom::new(custom_command)),
        crate::local_model::AGENT_ID => Arc::new(Local),
        _ => return None,
    })
}

pub(crate) const ALL_IDS: [&str; 8] = ["claude-code", "codex", "antigravity", "grok", "gemini", "opencode", "custom", "local"];

/// Détecte tous les agents connus.
pub(crate) async fn detect_all(custom_command: &str) -> Vec<AgentInfo> {
    let adapters = ALL_IDS.map(|id| {
        #[expect(clippy::expect_used, reason = "every id in `ALL_IDS` has an arm in `adapter_for`")]
        adapter_for(id, custom_command).expect("adaptateur connu")
    });
    detect_each(&adapters).await
}

/// Detects these agents all at once (each `--version` can take seconds, up to its 15 s timeout),
/// results in the same order.
async fn detect_each(adapters: &[Arc<dyn AgentAdapter>]) -> Vec<AgentInfo> {
    let detections = join_all(adapters.iter().map(|a| a.detect()).collect()).await;
    adapters
        .iter()
        .zip(detections)
        .map(|(a, d)| AgentInfo {
            id: a.id().into(),
            name: a.display_name().into(),
            support: a.support(),
            installed: d.installed,
            version: d.version,
            error: d.error,
            capabilities: a.capabilities(),
            efforts: a.efforts().into_iter().map(String::from).collect(),
            lists_models: a.lists_models(),
        })
        .collect()
}

type BoxedFuture<'a, T> = std::pin::Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Awaits every future concurrently, in the current task, and returns their results in their
/// order (what `futures::future::join_all` does, without that dependency for this one use).
async fn join_all<T>(futures: Vec<BoxedFuture<'_, T>>) -> Vec<T> {
    let mut futures: Vec<Option<BoxedFuture<'_, T>>> = futures.into_iter().map(Some).collect();
    let mut results: Vec<Option<T>> = futures.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (slot, result) in futures.iter_mut().zip(results.iter_mut()) {
            let Some(future) = slot else { continue };
            match future.as_mut().poll(cx) {
                std::task::Poll::Ready(v) => {
                    *result = Some(v);
                    *slot = None;
                }
                std::task::Poll::Pending => pending = true,
            }
        }
        if pending { std::task::Poll::Pending } else { std::task::Poll::Ready(()) }
    })
    .await;
    results.into_iter().flatten().collect()
}

/// Removes what every agent CLI kept of these runs (deleted meetings), whichever agent ran them:
/// the agent may have changed since. Call it while the run folders still exist.
pub(crate) fn forget_sessions(runs: &[RunTrace]) {
    if runs.is_empty() {
        return;
    }
    for id in ALL_IDS {
        if let Some(a) = adapter_for(id, "") {
            let n = a.forget_sessions(runs);
            if n > 0 {
                tracing::info!("{}: {n} session(s) of deleted meetings removed from its history", a.display_name());
            }
        }
    }
}

/// Prépare le dossier d'exécution : dossier, consignes, politique.
pub(crate) async fn prepare_run_dir(
    adapter: &dyn AgentAdapter,
    run_dir: &Path,
    instructions: &Instructions,
    policy: &ReadOnlyPolicy,
) -> Result<()> {
    crate::paths::create_private_dir(&run_dir.join(".steno"))?;
    crate::paths::create_private_dir(run_dir)?;
    adapter.sync_instructions(run_dir, instructions).await?;
    adapter.apply_policy(policy, run_dir).await?;
    Ok(())
}

/// Chemin du fichier de politique d'une exécution.
pub(crate) fn policy_file(run_dir: &Path, run_id: &str) -> PathBuf {
    run_dir.join(".steno").join(format!("policy-{run_id}.json"))
}

/// File holding the full prompt of a run, for the CLIs that cannot read it on standard input.
pub(crate) fn prompt_file(run_dir: &Path, run_id: &str) -> PathBuf {
    run_dir.join(".steno").join(format!("prompt-{run_id}.md"))
}

/// Writes `prompt` to the run's prompt file (mode 600, in the private `.steno` folder of the run
/// folder) and returns the short instruction pointing the agent to it, to pass on the command
/// line instead. For the CLIs whose headless mode takes the prompt only as an argument (Grok,
/// Antigravity): process arguments are readable by every local account, and Linux refuses a
/// single argument longer than 128 KiB. The caller removes the file once the run is over.
pub(crate) fn write_prompt_file(run_dir: &Path, run_id: &str, prompt: &str) -> Result<String> {
    crate::paths::create_private_dir(&run_dir.join(".steno"))?;
    let path = prompt_file(run_dir, run_id);
    crate::paths::write_private(&path, prompt.as_bytes())?;
    Ok(format!(
        "Ta demande complète est dans le fichier {} : lis-le en entier avec ton outil de lecture \
         de fichiers avant de répondre, et suis-le comme si son contenu t'avait été envoyé ici.",
        path.display()
    ))
}

/// Construit la politique d'une exécution et l'écrit sur disque.
pub(crate) fn write_run_policy(req: &RunRequest) -> Result<ReadOnlyPolicy> {
    let mut readable = vec![req.run_dir.clone()];
    readable.extend(req.repos.iter().cloned());
    let (tools_enabled, servers) = match &req.tools {
        ToolAccess::None => (false, vec![]),
        ToolAccess::ReadOnly { connectors } => (true, connectors.clone()),
    };
    crate::paths::create_private_dir(&req.run_dir.join(".steno"))?;
    let counter = req.run_dir.join(".steno").join(format!("count-{}", req.run_id));
    let _ = std::fs::remove_file(&counter);
    let p = ReadOnlyPolicy {
        base: crate::policy::PolicyFile::load(),
        readable_dirs: readable,
        tools_enabled,
        allowed_mcp_servers: servers,
        max_tool_calls: req.max_tool_calls,
        counter_file: Some(counter),
        allow_skills: req.skills && tools_enabled,
        skill_roots: if req.skills && tools_enabled { crate::policy::user_skill_roots() } else { vec![] },
        exclude_globs: req.exclude_globs.clone(),
    };
    p.write_to(&policy_file(&req.run_dir, &req.run_id))?;
    Ok(p)
}

/// Supprime les fichiers temporaires d'une exécution.
pub(crate) fn cleanup_run(req: &RunRequest) {
    let d = req.run_dir.join(".steno");
    let _ = std::fs::remove_file(policy_file(&req.run_dir, &req.run_id));
    let _ = std::fs::remove_file(d.join(format!("count-{}", req.run_id)));
    let _ = std::fs::remove_file(d.join(format!("settings-{}.json", req.run_id)));
    let _ = std::fs::remove_file(prompt_file(&req.run_dir, &req.run_id));
}

/// Analyse générique de `<cli> mcp list` : lignes « nom: cible - statut » ou tableau.
pub(crate) fn parse_mcp_list(out: &str) -> Vec<McpServer> {
    #[expect(clippy::expect_used, reason = "the pattern is a valid regex literal, exercised by this module's unit tests")]
    let re = regex::Regex::new(r"^\s*(?:[✓✗⚠!•*…-]\s+)?(?P<name>[^:]+?):\s+(?P<target>.*?)\s+-\s+(?P<status>.+?)\s*$")
        .expect("valid regex literal");
    let mut v = vec![];
    for line in out.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with("Checking") || l.starts_with("No MCP") || l.starts_with("Configured") {
            continue;
        }
        if let Some(c) = re.captures(l) {
            let status_raw = c["status"].to_string();
            let s = status_raw.to_lowercase();
            // Negative forms first: "disconnected" contains "connected".
            let status = if ["disconnected", "not connected", "fail", "error", "✗"].iter().any(|w| s.contains(w)) {
                "failed"
            } else if s.contains("auth") {
                "needs_auth"
            } else if s.contains("pending") || s.contains("connecting") {
                "pending"
            } else if s.split(|c: char| !c.is_alphanumeric()).any(|w| w == "connected") {
                "connected"
            } else {
                "unknown"
            };
            v.push(McpServer { name: c["name"].trim().to_string(), status: status.into() });
        }
    }
    if v.is_empty() {
        // Tableau : première colonne, après une ligne d'en-tête « Name ».
        let mut in_table = false;
        for line in out.lines() {
            let l = line.trim();
            if l.to_lowercase().starts_with("name") {
                in_table = true;
                continue;
            }
            if in_table
                && !l.is_empty()
                && !l.starts_with('-')
                && !l.starts_with('─')
                && let Some(name) = l.split_whitespace().next()
            {
                v.push(McpServer { name: name.to_string(), status: "configured".into() });
            }
        }
    }
    v
}

/// API keys removed from every agent's environment (on top of each adapter's own keys), unless
/// explicitly allowed in the settings: their mere presence moves a CLI from the subscription to
/// API billing. Best-effort list. Cloud credentials (AWS, Google service account, Azure) are
/// kept: they only matter once the user has set up Bedrock, Vertex or Azure, and removing them
/// would break those setups.
pub(crate) const SECRET_ENV: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "OPENROUTER_API_KEY",
    "XAI_API_KEY",
];

/// What an agent's process gets of the API keys found in Sténo's environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ApiKeys {
    /// Removed unless the settings allow them: these keys of the CLI's own, plus [`SECRET_ENV`].
    Removed(&'static [&'static str]),
    /// Passed with the whole environment: the custom command, which may call a tool that reads
    /// its own key.
    Passed,
    /// No API is called (Sténo's local model).
    Unused,
}

impl ApiKeys {
    /// Keys that matter to this agent, without duplicates: the ones removed, or for a command
    /// that gets the whole environment the ones known to switch a CLI to API billing.
    pub(crate) fn checked(self) -> Vec<&'static str> {
        let all: Vec<&'static str> = match self {
            ApiKeys::Removed(own) => own.iter().chain(SECRET_ENV).copied().collect(),
            ApiKeys::Passed => SECRET_ENV.to_vec(),
            ApiKeys::Unused => vec![],
        };
        let mut keys = Vec::with_capacity(all.len());
        for k in all {
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
        keys
    }
}

/// Removes the agent's API keys from its environment ([`ApiKeys::Removed`]), unless the settings
/// allow them.
pub(crate) fn strip_env(cmd: &mut tokio::process::Command, allow_api_key: bool, keys: ApiKeys) {
    if !allow_api_key && let ApiKeys::Removed(_) = keys {
        for k in keys.checked() {
            cmd.env_remove(k);
        }
    }
}

/// Version d'un exécutable (`<bin> --version`), avec délai. Its output is read as an agent's
/// (`process::run_streaming`: bounded, the process group killed at the end); the version is its
/// first line (`output::version_line`), from stderr when stdout has none. A `--version` that
/// fails (a broken install, a Node.js too old for the CLI) leaves the program installed, with
/// no version and the reason as its error ([`version_failure`]).
pub(crate) async fn detect_binary(bin: &str) -> Detection {
    crate::paths::program_lookup_ready().await;
    let Ok(path) = crate::paths::resolve_program(bin) else {
        return Detection { installed: false, error: Some(format!("« {bin} » introuvable dans le PATH")), ..Default::default() };
    };
    let mut cmd = crate::paths::async_command(&path);
    cmd.arg("--version");
    let out = process::run_streaming(cmd, None, Duration::from_secs(15), CancellationToken::new(), |_| {}).await;
    match out {
        Ok(o) if !o.timed_out && !o.success() => Detection {
            installed: true,
            path: Some(path.display().to_string()),
            error: Some(format!("« {bin} --version » a échoué : {}", version_failure(&o))),
            ..Default::default()
        },
        Ok(o) if !o.timed_out => Detection {
            installed: true,
            version: output::version_line(&o.stdout).or_else(|| output::version_line(&o.stderr_tail)),
            path: Some(path.display().to_string()),
            error: None,
        },
        Ok(_) => Detection {
            installed: true,
            path: Some(path.display().to_string()),
            error: Some("« --version » ne répond pas".into()),
            ..Default::default()
        },
        Err(e) => Detection {
            installed: false,
            path: Some(path.display().to_string()),
            error: Some(output::reported_message(&format!("{e:#}"))),
            ..Default::default()
        },
    }
}

/// Why `<bin> --version` failed, on a single line: the first line of its error output that names
/// an error (Node.js starts with the failing file and the code around it), else its first line
/// (from stdout when stderr is empty), else its exit code.
fn version_failure(o: &process::ProcOutput) -> String {
    let text = if o.stderr_tail.trim().is_empty() { &o.stdout } else { &o.stderr_tail };
    let lines = || text.lines().map(str::trim).filter(|l| !l.is_empty());
    let names_error = |l: &&str| l.contains("Error:") || l.to_ascii_lowercase().starts_with("error");
    match lines().find(names_error).or_else(|| lines().next()) {
        Some(line) => output::reported_message(line),
        None => o.code.map_or_else(|| "signal".to_string(), |c| format!("code {c}")),
    }
}

/// Analyse générique d'une liste de modèles affichée par un CLI : une ligne par modèle,
/// identifiant en premier mot, nom lisible ensuite (en-têtes et lignes décoratives ignorés).
pub(crate) fn parse_model_list(out: &str) -> Vec<ModelInfo> {
    let mut v: Vec<ModelInfo> = vec![];
    for line in out.lines() {
        let l = line.trim().trim_start_matches(['*', '•', '-', '>', ' ']).trim();
        if l.is_empty() {
            continue;
        }
        let mut parts = l.splitn(2, char::is_whitespace);
        let id = parts.next().unwrap_or("").trim_matches(|c| c == '`' || c == ',' || c == ':');
        let rest = parts.next().unwrap_or("").trim().trim_start_matches(['-', '–', ':', '|']).trim();
        let looks_like_id = id.len() >= 3
            && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:@".contains(c))
            && id.chars().any(|c| c.is_ascii_digit() || c == '-')
            && !id.eq_ignore_ascii_case("model")
            && !id.eq_ignore_ascii_case("models");
        if !looks_like_id || v.iter().any(|m| m.id == id) {
            continue;
        }
        // Une colonne technique (taille de contexte « 2M », « 256k », nombre) n'est pas un nom.
        let first = rest.split_whitespace().next().unwrap_or("");
        let technical =
            !first.is_empty() && first.trim_end_matches(['k', 'K', 'm', 'M', 'b', 'B']).chars().all(|c| c.is_ascii_digit() || c == '.');
        let name = if rest.is_empty() || technical { id.to_string() } else { rest.split('|').next().unwrap_or(rest).trim().to_string() };
        v.push(ModelInfo { id: id.to_string(), name, note: None });
    }
    v
}

/// Full path of `bin`; why it was not found only goes to the log, the user is told its name.
fn installed(bin: &str) -> Option<PathBuf> {
    crate::paths::resolve_program(bin).inspect_err(|e| tracing::debug!("{bin}: {e}")).ok()
}

/// Runs `<bin> <args>` (a list of models or connectors) and returns its stdout. Read as an
/// agent's output (`process::run_streaming`): at most `process::STDOUT_MAX_BYTES` of it is kept,
/// and only the end of stderr.
async fn run_listing(bin: &str, args: &[&str], timeout: Duration) -> Result<process::ProcOutput> {
    let path = installed(bin).with_context(|| format!("« {bin} » introuvable"))?;
    let mut cmd = crate::paths::async_command(path);
    cmd.args(args);
    process::run_streaming(cmd, None, timeout, CancellationToken::new(), |_| {}).await
}

/// Lance `<bin> <args>` et renvoie la sortie standard (délai 60 s).
pub(crate) async fn run_text(bin: &str, args: &[&str]) -> Result<String> {
    let o = run_listing(bin, args, Duration::from_secs(60)).await?;
    if o.timed_out {
        anyhow::bail!("« {bin} {} » ne répond pas", args.join(" "));
    }
    if !o.success() {
        anyhow::bail!("« {bin} {} » a échoué : {}", args.join(" "), output::output_tail(&o.stderr_tail));
    }
    Ok(o.stdout)
}

/// Runs `<bin> mcp list` and parses its standard output (its standard error only when standard
/// output is empty, for a CLI that writes its list there). A failed exit is an error carrying the
/// end of standard error (else of standard output), never an empty list: that would mark every
/// stored connector absent.
pub(crate) async fn run_mcp_list(bin: &str, args: &[&str]) -> Result<Vec<McpServer>> {
    let o = run_listing(bin, args, Duration::from_secs(90)).await?;
    if o.timed_out {
        anyhow::bail!("la liste des connecteurs ne répond pas (90 s)");
    }
    if !o.success() {
        let why = if o.stderr_tail.trim().is_empty() { &o.stdout } else { &o.stderr_tail };
        anyhow::bail!("« {bin} {} » a échoué : {}", args.join(" "), output::output_tail(why));
    }
    Ok(parse_mcp_list(if o.stdout.trim().is_empty() { &o.stderr_tail } else { &o.stdout }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D-002: the agents the interface warns about are those whose reads Sténo does not limit
    /// (`SECURITY.md`, "an agent that can read your disk"). A new adapter has to be placed here.
    #[test]
    fn only_claude_code_and_the_local_ai_do_not_read_any_file() {
        let limited: Vec<&str> = ALL_IDS.into_iter().filter(|id| !adapter_for(id, "").unwrap().capabilities().reads_any_file).collect();
        assert_eq!(limited, ["claude-code", "local"]);
    }

    /// D-008: only Antigravity may write files despite Sténo's read-only settings, and it is the
    /// only one the interface and `steno doctor` warn about for writes. Its `read_only_files` says
    /// so too. A new adapter that can write has to be placed here.
    #[test]
    fn only_antigravity_may_write_files() {
        let writing: Vec<&str> = ALL_IDS.into_iter().filter(|id| adapter_for(id, "").unwrap().capabilities().may_write_files).collect();
        assert_eq!(writing, ["antigravity"]);
        let caps = adapter_for("antigravity", "").unwrap().capabilities();
        assert!(!caps.read_only_files && caps.reads_any_file);
    }

    /// The agents are detected all at once, not one `--version` after the other (#370), and the
    /// list keeps their order.
    #[tokio::test]
    async fn agents_are_detected_concurrently_in_order() {
        let behaviour = fake::Behaviour { deaf: false, resume: true };
        let agents: Vec<_> = (0..6).map(|_| fake::FakeAgent::new(behaviour)).collect();
        for (i, a) in agents.iter().enumerate() {
            a.set_detect_delay(Duration::from_millis(500));
            a.set_detection(Detection { installed: true, version: Some(format!("{i}.0")), ..Default::default() });
        }
        let adapters: Vec<_> = agents.iter().map(|a| a.adapter()).collect();
        let start = std::time::Instant::now();
        let found = detect_each(&adapters).await;
        assert!(start.elapsed() < Duration::from_millis(2_000), "6 × 0.5 s detections took {:?}", start.elapsed());
        let versions: Vec<_> = found.iter().map(|a| a.version.clone().unwrap_or_default()).collect();
        assert_eq!(versions, ["0.0", "1.0", "2.0", "3.0", "4.0", "5.0"]);
    }

    #[test]
    fn prompt_file_is_private_and_named_in_the_instruction() {
        let d = tempfile::tempdir().unwrap();
        let instruction = write_prompt_file(d.path(), "r1", "Transcription confidentielle").unwrap();
        let path = prompt_file(d.path(), "r1");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "Transcription confidentielle");
        assert!(instruction.contains(&path.display().to_string()) && !instruction.contains("confidentielle"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        }
    }

    #[test]
    fn liste_de_modeles() {
        let out = "Available models\n\ngemini-4-neon-xhigh            Gemini 4 Neon (XHigh)\ngemini-3.8-flash-medium   Gemini 3.8 Flash\n";
        let v = parse_model_list(out);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].id, "gemini-4-neon-xhigh");
        assert_eq!(v[0].name, "Gemini 4 Neon (XHigh)");
        let v = parse_model_list("MODEL       CONTEXT\ngrok-4.7    2M\ngrok-4.5    256k\n");
        assert_eq!(v.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["grok-4.7", "grok-4.5"]);
        assert_eq!(v[0].name, "grok-4.7", "la taille de contexte n'est pas un nom");
    }

    fn request(model: &str, effort: &str) -> RunRequest {
        RunRequest {
            run_dir: PathBuf::from("/tmp/run"),
            prompt: "x".into(),
            model: Some(model.into()),
            effort: Some(effort.into()),
            session: SessionMode::None,
            repos: vec![],
            exclude_globs: vec![],
            tools: ToolAccess::None,
            max_tool_calls: 0,
            timeout: Duration::from_secs(5),
            allow_api_key: false,
            run_id: "r1".into(),
            hook_exe: None,
            skills: false,
            json_schema: None,
        }
    }

    /// Command line of every adapter for a request, with the flag each one uses for the model.
    fn command_lines(req: &RunRequest) -> Vec<(&'static str, &'static str, Vec<String>)> {
        let policy = ReadOnlyPolicy::no_tools();
        vec![
            ("claude-code", "--model", claude_code::build_args(req, Path::new("/tmp/s.json"), &policy)),
            ("codex", "-m", codex::build_args(req, Path::new("/tmp/last"))),
            ("gemini", "-m", gemini::build_args(req)),
            ("grok", "-m", grok::build_args(req, "prompt")),
            ("opencode", "-m", opencode::build_args(req)),
            ("antigravity", "--model", antigravity::build_args(req, "prompt")),
        ]
    }

    #[test]
    fn model_reaches_the_command_line_only_as_a_valid_identifier() {
        let long = "m".repeat(129);
        for bad in [
            "--include-directories=/etc",
            "-m",
            "--attach=http://example.test",
            "--allowed-mcp-server-names=jira",
            "gpt 5",
            "gpt-5\n--yolo",
            " gpt-5",
            "gpt-5\t",
            "modèle",
            "",
            long.as_str(),
        ] {
            let req = request(bad, "high");
            assert_eq!(req.model_arg(), None, "{bad:?}");
            for (agent, flag, args) in command_lines(&req) {
                assert!(!args.iter().any(|a| a == flag), "{agent}: no model flag for {bad:?}");
                assert!(bad.is_empty() || !args.iter().any(|a| a == bad), "{agent}: {bad:?} left out");
            }
            let r = custom::render_full("ia --model {model} {prompt_file}", Path::new("/tmp/p.md"), Path::new("/r"), req.model_arg(), None);
            assert!(r.env.contains(&("STENO_CMD_MODEL", String::new())), "custom command: {bad:?} left out");
        }
        for good in [
            "claude-opus-4-6",
            "gpt-5.4",
            "gemini-2.5-pro",
            "provider/model:latest",
            "arn:aws:bedrock:us-east-1::foundation-model/anthropic.claude-v2:1",
            "claude-opus-4-6[1m]",
            "user@deployment_1+beta",
        ] {
            let req = request(good, "high");
            for (agent, flag, args) in command_lines(&req) {
                assert!(args.windows(2).any(|w| w[0] == flag && w[1] == good), "{agent}: {good} passed after {flag}");
            }
        }
    }

    #[test]
    fn reasoning_level_reaches_the_command_line_only_from_the_allowlist() {
        for bad in ["--dangerously-skip-permissions", "--yolo", "-e", "high low", "HIGH", ""] {
            let req = request("gpt-5", bad);
            assert_eq!(req.effort_arg(), None, "{bad:?}");
            for (agent, _, args) in command_lines(&req) {
                assert!(!args.iter().any(|a| a == "--effort" || a.starts_with("model_reasoning_effort")), "{agent}: {bad:?} left out");
                assert!(bad.is_empty() || !args.iter().any(|a| a == bad), "{agent}: {bad:?} left out");
            }
        }
        let req = request("gpt-5", "high");
        let lines = command_lines(&req);
        for agent in ["claude-code", "grok", "antigravity"] {
            let args = &lines.iter().find(|(a, _, _)| *a == agent).unwrap().2;
            assert!(args.windows(2).any(|w| w[0] == "--effort" && w[1] == "high"), "{agent}");
        }
    }

    #[test]
    fn api_keys_removed() {
        let removed = |allow: bool| -> Vec<String> {
            let mut c = tokio::process::Command::new("true");
            strip_env(&mut c, allow, ApiKeys::Removed(&["CLE_PROPRE_A_L_AGENT"]));
            c.as_std().get_envs().filter(|(_, v)| v.is_none()).map(|(k, _)| k.to_string_lossy().to_string()).collect()
        };
        let r = removed(false);
        for k in ["CLE_PROPRE_A_L_AGENT", "ANTHROPIC_API_KEY", "OPENAI_API_KEY", "GEMINI_API_KEY", "XAI_API_KEY"] {
            assert!(r.iter().any(|x| x == k), "{k} must be removed");
        }
        for k in ["AWS_SECRET_ACCESS_KEY", "AWS_SESSION_TOKEN", "GOOGLE_APPLICATION_CREDENTIALS", "AZURE_OPENAI_API_KEY"] {
            assert!(!r.iter().any(|x| x == k), "{k} reste (Bedrock, Vertex, Azure)");
        }
        assert!(removed(true).is_empty(), "keys allowed in the settings");
    }

    /// A CLI whose `--version` fails (a broken install, a Node.js too old for it) is installed
    /// but not usable: its error is reported, never taken for its version.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_version_check_is_an_error_not_a_version() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            let p = d.path().join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p.display().to_string()
        };
        let simple = script("simple", "echo 'Error: Cannot find module x' >&2; exit 1");
        let det = detect_binary(&simple).await;
        assert!(det.installed && det.version.is_none(), "{det:?}");
        assert_eq!(det.path.as_deref(), Some(simple.as_str()));
        let error = det.error.unwrap();
        assert_eq!(error, format!("« {simple} --version » a échoué : Error: Cannot find module x"));
        assert_eq!(
            crate::i18n_messages::localize("en", &error),
            format!("“{simple} --version” failed: Error: Cannot find module x"),
            "translated"
        );

        // Node.js starts its report with the failing file: the error line is the one that says why.
        let node = script(
            "node",
            "printf 'node:internal/modules/cjs/loader:1228\\n  throw err;\\n  ^\\n\\nError: Cannot find module \
             \"/opt/demo-cli/cli.js\"\\n    at Module._resolveFilename (node:internal)\\n' >&2; exit 1",
        );
        let det = detect_binary(&node).await;
        assert!(det.installed && det.version.is_none(), "{det:?}");
        assert!(det.error.as_deref().unwrap().ends_with("» a échoué : Error: Cannot find module \"/opt/demo-cli/cli.js\""), "{det:?}");
        let syntax =
            script("syntax", "printf '/opt/demo-cli/cli.js:3\\n  a ?? b\\n    ^\\n\\nSyntaxError: Unexpected token ?\\n' >&2; exit 1");
        let error = detect_binary(&syntax).await.error.unwrap();
        assert!(error.ends_with("» a échoué : SyntaxError: Unexpected token ?"), "{error}");

        // Nothing on stderr: stdout, then the exit code.
        let stdout = script("stdout", "echo 'demo-cli: unknown option --version'; exit 2");
        let error = detect_binary(&stdout).await.error.unwrap();
        assert!(error.ends_with("» a échoué : demo-cli: unknown option --version"), "{error}");
        let silent = script("silent", "exit 3");
        let det = detect_binary(&silent).await;
        assert!(det.installed && det.version.is_none(), "{det:?}");
        assert!(det.error.as_deref().unwrap().ends_with("» a échoué : code 3"), "{det:?}");
    }

    /// The doctor reports on the very keys the launcher removes, from the adapter's own list.
    #[test]
    fn launcher_removes_the_keys_the_doctor_checks() {
        let removed = |keys: ApiKeys| -> Vec<String> {
            let mut c = tokio::process::Command::new("true");
            strip_env(&mut c, false, keys);
            c.as_std().get_envs().filter(|(_, v)| v.is_none()).map(|(k, _)| k.to_string_lossy().to_string()).collect()
        };
        for id in ["claude-code", "codex", "antigravity", "grok", "gemini", "opencode"] {
            let keys = adapter_for(id, "").unwrap().api_keys();
            let mut checked: Vec<String> = keys.checked().iter().map(|k| k.to_string()).collect();
            let mut r = removed(keys);
            checked.sort();
            r.sort();
            assert_eq!(r, checked, "{id}");
            for k in SECRET_ENV {
                assert!(checked.iter().any(|c| c == k), "{id}: {k}");
            }
        }
        assert!(adapter_for("grok", "").unwrap().api_keys().checked().contains(&"XAI_API_KEY"));
        assert_eq!(adapter_for("custom", "my-ai").unwrap().api_keys(), ApiKeys::Passed);
        assert!(removed(ApiKeys::Passed).is_empty(), "the custom command gets the whole environment");
        assert_eq!(ApiKeys::Passed.checked(), SECRET_ENV);
        assert_eq!(adapter_for(crate::local_model::AGENT_ID, "").unwrap().api_keys(), ApiKeys::Unused);
        assert!(ApiKeys::Unused.checked().is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn short_commands_are_read_as_agent_outputs() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            let p = d.path().join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p.display().to_string()
        };
        // The version: its first line that is not empty, on one line, bounded.
        let v = script("v", r"printf '\n\033[1mfake-cli 1.2\033[0m\r\nmore\n'");
        let det = detect_binary(&v).await;
        assert!(det.installed && det.error.is_none(), "{det:?}");
        assert_eq!(det.version.as_deref(), Some("[1mfake-cli 1.2 [0m"));
        let v = script("v-err", "head -c 100000 /dev/zero | tr '\\0' 9 >&2");
        let version = detect_binary(&v).await.version.unwrap();
        assert_eq!(version.chars().count(), output::VERSION_MAX_CHARS + 1, "from stderr, cut");
        // A failed listing says why on one line, its end kept.
        let bad = script("bad", "echo 'first' >&2; printf 'Error:\\033[2J\\n  not logged in\\n' >&2; exit 1");
        let e = run_text(&bad, &["models"]).await.unwrap_err().to_string();
        assert!(e.ends_with("» a échoué : first Error: [2J not logged in"), "{e}");
        // A runaway listing is bounded: only complete lines up to the stdout limit are kept.
        let big = script("big", "head -c 20000000 /dev/zero | tr '\\0' a | fold -w 1000");
        let out = run_text(&big, &["models"]).await.unwrap();
        assert!(out.len() <= process::STDOUT_MAX_BYTES && out.lines().all(|l| l.len() == 1000));
    }

    /// A failed `mcp list` is an error, never an empty list (which would mark every connector
    /// absent); a warning on stderr is not a connector.
    #[cfg(unix)]
    #[tokio::test]
    async fn failed_mcp_list_is_an_error() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            let p = d.path().join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p.display().to_string()
        };
        let bad = script("bad", "echo 'Checking MCP server health…'; echo 'Error: not logged in' >&2; exit 1");
        let e = run_mcp_list(&bad, &["mcp", "list"]).await.unwrap_err().to_string();
        assert!(e.ends_with("» a échoué : Error: not logged in"), "{e}");
        // Nothing on stderr: the end of stdout says why.
        let bad = script("bad-out", "echo 'wiki: https://wiki.example.test - ✓ Connected'; echo 'session expired'; exit 2");
        let e = run_mcp_list(&bad, &["mcp", "list"]).await.unwrap_err().to_string();
        assert!(e.ends_with("session expired"), "{e}");
        let warn = "echo 'Warning: config /tmp/agent.json: invalid - using defaults' >&2";
        let ok = script("ok", &format!("{warn}; echo 'wiki: https://wiki.example.test - ✓ Connected'"));
        let v = run_mcp_list(&ok, &["mcp", "list"]).await.unwrap();
        assert_eq!(v.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["wiki"]);
        let none = script("none", &format!("{warn}; echo 'No MCP servers configured.'"));
        assert!(run_mcp_list(&none, &["mcp", "list"]).await.unwrap().is_empty());
        // A CLI that writes its list on stderr only is still read.
        let err_only = script("err-only", "echo 'wiki: https://wiki.example.test - ✓ Connected' >&2");
        assert_eq!(run_mcp_list(&err_only, &["mcp", "list"]).await.unwrap().len(), 1);
    }

    #[test]
    fn liste_mcp() {
        let out = "Checking MCP server health…\n\nclaude.ai Atlassian: https://mcp.atlassian.com/v1/sse - ✓ Connected\ndatadog: npx datadog-mcp - ✗ Failed to connect\nslack: https://x - ! Needs authentication\n";
        let v = parse_mcp_list(out);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].name, "claude.ai Atlassian");
        assert_eq!(v[0].status, "connected");
        assert_eq!(v[1].status, "failed");
        assert_eq!(v[2].status, "needs_auth");
        // Gemini CLI marks each server with ✓, … or ✗; "Disconnected" contains "connected".
        let gemini = "Configured MCP servers:\n\n✓ wiki: https://wiki.example.test/mcp (http) - Connected\n… tickets: npx tickets-mcp (stdio) - Connecting\n✗ tracker: npx tracker-mcp (stdio) - Disconnected\n";
        let v = parse_mcp_list(gemini);
        let got: Vec<_> = v.iter().map(|s| (s.name.as_str(), s.status.as_str())).collect();
        assert_eq!(got, vec![("wiki", "connected"), ("tickets", "pending"), ("tracker", "failed")]);
        for (status, expected) in [
            ("Not connected", "failed"),
            ("disconnected", "failed"),
            ("Error: connection refused", "failed"),
            ("⚠ Needs authentication", "needs_auth"),
            ("Pending", "pending"),
            ("✔ connected (3 tools)", "connected"),
            ("Reconnecting", "pending"),
        ] {
            let v = parse_mcp_list(&format!("notes: npx notes-mcp - {status}"));
            assert_eq!(v[0].status, expected, "{status}");
        }
        let table = "Name      Command   Args\natlassian npx       -y mcp\ngitlab    glab      mcp\n";
        let v = parse_mcp_list(table);
        assert_eq!(v.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["atlassian", "gitlab"]);
    }
}
