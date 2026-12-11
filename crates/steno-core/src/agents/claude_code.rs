//! Adaptateur Claude Code (`claude -p`), référence. Options vérifiées sur la v2.1.x
//! (voir docs/adapters.md).
//!
//! Read-only: `dontAsk` permission mode, no pre-approved tool or command, explicit denials of
//! the writing tools, and a `PreToolUse` hook that applies `ReadOnlyPolicy` (MCP tools, shell
//! commands, paths, call budget) and is the one that approves a call. A hook that cannot run or
//! answer approves nothing and blocks the call. Without a hook executable, Claude Code is not
//! started.

use super::*;
use crate::agents::process::{ProcOutput, run_streaming};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Checks a finished run, in order: cancellation, failure (timeout, exit code or an error
/// result), then a dropped stream event. Everything Claude Code reports arrives as stream-json
/// events parsed in `on_line`, so a dropped one (the result, a tool call or a denial) makes the
/// run unreliable even when it succeeded.
fn check_outcome(out: &ProcOutput, parser: &StreamParser) -> Result<()> {
    if out.cancelled {
        return Err(AgentError::Cancelled.into());
    }
    if !out.success() || parser.is_error {
        let err = match parser.result.clone().filter(|r| !r.is_empty()) {
            Some(msg) => AgentError::reported("Claude Code", msg),
            None => out.failure("Claude Code"),
        };
        return Err(err.into());
    }
    out.ensure_every_line_streamed("Claude Code")
}

const BIN: &str = "claude";
const API_KEY_ENV: &[&str] = &["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"];

#[derive(Default)]
pub(crate) struct ClaudeCode;

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// `--settings` of a run: explicit denials + policy hook. Without a hook executable, the run
/// is refused: the policy (commands, paths, budget, MCP tools) would not be
/// enforced.
///
/// Claude Code lets a call go on when its hook fails, unless told otherwise: `onFailure: "block"`
/// (v2.1.295) blocks it when the hook cannot start, crashes or times out, and the shell form adds
/// `|| exit 2` for a missing executable (an update replacing it) on any version.
/// `disableAllHooks` keeps a user's or a repository's settings from switching the hook off.
pub(crate) fn run_settings(req: &RunRequest) -> Result<Value> {
    run_settings_for(req, cfg!(windows))
}

/// [`run_settings`] with the hook in exec form or in shell form ([`hook_handler`]).
fn run_settings_for(req: &RunRequest, exec_form: bool) -> Result<Value> {
    let Some(exe) = &req.hook_exe else {
        anyhow::bail!("crochet de politique indisponible : exécution de Claude Code refusée");
    };
    Ok(json!({
        "permissions": {
            "deny": ["Write", "Edit", "MultiEdit", "NotebookEdit", "WebFetch", "WebSearch", "Task"],
        },
        "disableAllHooks": false,
        "hooks": {
            "PreToolUse": [{
                "matcher": "*",
                "hooks": [hook_handler(exe, &policy_file(&req.run_dir, &req.run_id), exec_form)],
            }]
        },
    }))
}

/// The `PreToolUse` handler that runs `<exe> policy-hook <policy file>`.
///
/// - **Exec form** (Windows): `command` is the executable and `args` its arguments, started
///   without a shell (Claude Code 2.1.139). Windows has no `sh`: Claude Code would run a shell
///   form in Git Bash, or in PowerShell without it, and Windows PowerShell 5.1 cannot even parse
///   `|| exit 2`. Only `onFailure` then blocks a hook that cannot start, so the run first checks
///   that the installed Claude Code has it ([`check_exec_hook_support`]).
/// - **Shell form** (macOS, Linux): `'<exe>' policy-hook '<file>' || exit 2`, run by `sh -c`.
///   Exec form works there too, but the shell's `|| exit 2` also blocks a missing executable on a
///   Claude Code older than `onFailure`, without a version check before each run.
fn hook_handler(exe: &Path, policy: &Path, exec_form: bool) -> Value {
    if exec_form {
        return json!({
            "type": "command",
            "command": exe.display().to_string(),
            "args": ["policy-hook", policy.display().to_string()],
            "timeout": 30,
            "onFailure": "block",
        });
    }
    let cmd = format!("{} policy-hook {} || exit 2", shell_quote(&exe.display().to_string()), shell_quote(&policy.display().to_string()));
    json!({ "type": "command", "command": cmd, "timeout": 30, "onFailure": "block" })
}

/// Oldest Claude Code that starts an exec-form hook (`args`, 2.1.139) and blocks the call when
/// that hook cannot start (`onFailure`, 2.1.295).
const EXEC_HOOK_MIN_VERSION: (u64, u64, u64) = (2, 1, 295);

/// Refuses a Claude Code whose `--version` answer (`version`) is older than
/// [`EXEC_HOOK_MIN_VERSION`], or unreadable: it would ignore `args` or `onFailure`, and a hook
/// that cannot start would let every call through.
fn check_exec_hook_support(version: Option<&str>) -> Result<()> {
    let (major, minor, patch) = EXEC_HOOK_MIN_VERSION;
    match version.and_then(semver) {
        Some(v) if v >= EXEC_HOOK_MIN_VERSION => Ok(()),
        Some((a, b, c)) => anyhow::bail!(
            "Claude Code {a}.{b}.{c} est trop ancien pour appliquer la politique de Sténo sous Windows : installez la version {major}.{minor}.{patch} ou plus récente"
        ),
        None => anyhow::bail!(
            "version de Claude Code illisible : sous Windows, Sténo a besoin de la version {major}.{minor}.{patch} ou plus récente pour appliquer sa politique"
        ),
    }
}

/// `(major, minor, patch)` of the first `X.Y.Z` word of a `--version` answer
/// (`2.1.332 (Claude Code)`).
fn semver(version: &str) -> Option<(u64, u64, u64)> {
    version.split_whitespace().find_map(|word| {
        let mut parts = word.trim_start_matches('v').splitn(3, '.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
        Some((major, minor, patch))
    })
}

/// Where Claude Code finds Git Bash on Windows, which runs its `Bash` tool.
#[derive(Debug, PartialEq)]
pub(crate) enum GitBash {
    Found(PathBuf),
    /// `CLAUDE_CODE_GIT_BASH_PATH` names a file that does not exist: Claude Code ignores it.
    BadOverride(PathBuf),
    Missing,
}

/// [`GitBash`] on this machine: `CLAUDE_CODE_GIT_BASH_PATH`, else `bin\bash.exe` of the Git for
/// Windows that `git` comes from, else of its usual install folders.
pub(crate) fn git_bash() -> GitBash {
    let env_dir = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let roots: Vec<PathBuf> = [env_dir("ProgramFiles"), env_dir("ProgramW6432"), env_dir("LOCALAPPDATA").map(|d| d.join("Programs"))]
        .into_iter()
        .flatten()
        .map(|d| d.join("Git"))
        .collect();
    git_bash_in(env_dir("CLAUDE_CODE_GIT_BASH_PATH"), crate::paths::resolve_program("git").ok(), &roots, |p| p.is_file())
}

fn git_bash_in(over: Option<PathBuf>, git: Option<PathBuf>, roots: &[PathBuf], exists: impl Fn(&Path) -> bool) -> GitBash {
    if let Some(p) = over {
        return if exists(&p) { GitBash::Found(p) } else { GitBash::BadOverride(p) };
    }
    // `git.exe` is in `<root>\cmd`, `<root>\bin` or `<root>\mingw64\bin`.
    let from_git: Vec<PathBuf> = git.iter().flat_map(|g| g.ancestors().skip(2).take(2)).map(Path::to_path_buf).collect();
    from_git
        .into_iter()
        .chain(roots.iter().cloned())
        .map(|root| root.join("bin").join("bash.exe"))
        .find(|p| exists(p))
        .map_or(GitBash::Missing, GitBash::Found)
}

/// `steno doctor` row for Git Bash (Windows): without it, Claude Code has no shell to search
/// with, since Sténo turns its PowerShell tool off.
pub(crate) fn git_bash_item(lang: &str) -> crate::doctor::DoctorItem {
    let tr = |fr: &str, en: &str| crate::i18n::tr(lang, fr, en);
    let fix = tr(
        "Installer Git for Windows, ou indiquer le chemin de bash.exe dans la variable CLAUDE_CODE_GIT_BASH_PATH, puis relancer Sténo.",
        "Install Git for Windows, or set the CLAUDE_CODE_GIT_BASH_PATH variable to the path of bash.exe, then restart Sténo.",
    );
    let (status, message, fix) = match git_bash() {
        GitBash::Found(p) => ("ok", format!("Git Bash — {}", p.display()), None),
        GitBash::BadOverride(p) => (
            "warn",
            tr(
                &format!("CLAUDE_CODE_GIT_BASH_PATH désigne {}, introuvable : Claude Code l'ignore", p.display()),
                &format!("CLAUDE_CODE_GIT_BASH_PATH names {}, which does not exist: Claude Code ignores it", p.display()),
            ),
            Some(fix),
        ),
        GitBash::Missing => (
            "warn",
            tr(
                "Git Bash introuvable : Claude Code ne pourra pas lancer de commande de recherche (rg, git log) ; ses outils Read, Grep et Glob restent disponibles",
                "Git Bash not found: Claude Code cannot run search commands (rg, git log); its Read, Grep and Glob tools still work",
            ),
            Some(fix),
        ),
    };
    crate::doctor::DoctorItem { name: GIT_BASH_ROW.into(), status: status.into(), message, fix }
}

/// Name of the [`git_bash_item`] row (once per report, however many uses Claude Code has).
pub(crate) const GIT_BASH_ROW: &str = "Git Bash (Claude Code)";

/// Arguments de la ligne de commande pour une exécution.
pub(crate) fn build_args(req: &RunRequest, settings_path: &Path, policy: &ReadOnlyPolicy) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "-p".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--permission-mode".into(),
        "dontAsk".into(),
        "--settings".into(),
        settings_path.display().to_string(),
    ];
    if let Some(m) = req.model_arg() {
        a.push("--model".into());
        a.push(m.into());
    }
    if let Some(e) = req.effort_arg() {
        a.push("--effort".into());
        a.push(e.into());
    }
    match &req.session {
        SessionMode::None => a.push("--no-session-persistence".into()),
        SessionMode::New(id) => {
            a.push("--session-id".into());
            a.push(id.clone());
        }
        SessionMode::Resume(id) => {
            a.push("--resume".into());
            a.push(id.clone());
        }
    }
    match &req.tools {
        ToolAccess::None => {
            a.push("--tools".into());
            a.push(String::new());
            a.push("--strict-mcp-config".into());
            a.push("--mcp-config".into());
            a.push(r#"{"mcpServers":{}}"#.into());
        }
        ToolAccess::ReadOnly { connectors } => {
            let mut builtins = policy.base.builtin_read_tools.clone();
            builtins.retain(|t| t != "LS");
            builtins.push("Bash".into());
            if policy.allow_skills {
                builtins.push("Skill".into());
            }
            a.push("--tools".into());
            a.push(builtins.join(","));
            // No `--allowedTools`: the policy hook approves each call, so that without it
            // commands and connector tools stay refused by `dontAsk`.
            a.push("--disallowedTools".into());
            a.extend(["Write", "Edit", "MultiEdit", "NotebookEdit", "WebFetch", "WebSearch", "Task"].map(String::from));
            if connectors.is_empty() {
                a.push("--strict-mcp-config".into());
                a.push("--mcp-config".into());
                a.push(r#"{"mcpServers":{}}"#.into());
            }
            for r in &req.repos {
                a.push("--add-dir".into());
                a.push(r.display().to_string());
            }
        }
    }
    a
}

/// État d'analyse de la sortie `stream-json`.
#[derive(Default)]
pub(crate) struct StreamParser {
    pub result: Option<String>,
    pub is_error: bool,
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub tools_used: Vec<String>,
    pub denied: Vec<String>,
    pub texts: Vec<String>,
    tool_ids: HashMap<String, String>,
}

impl StreamParser {
    /// Analyse une ligne ; renvoie un événement éventuel.
    pub(super) fn line(&mut self, line: &str) -> Option<AgentEvent> {
        let v: Value = serde_json::from_str(line.trim()).ok()?;
        if let Some(s) = v.get("session_id").and_then(|s| s.as_str()) {
            self.session_id = Some(s.to_string());
        }
        match v.get("type").and_then(|t| t.as_str())? {
            "system" if v.get("subtype").and_then(|s| s.as_str()) == Some("init") => {
                self.model = v.get("model").and_then(|m| m.as_str()).map(String::from);
                Some(AgentEvent::Started)
            }
            "assistant" => {
                let mut ev = None;
                for c in v.pointer("/message/content").and_then(|c| c.as_array()).into_iter().flatten() {
                    match c.get("type").and_then(|t| t.as_str()) {
                        Some("tool_use") => {
                            let name = c.get("name").and_then(|n| n.as_str()).unwrap_or("?").to_string();
                            if let Some(id) = c.get("id").and_then(|i| i.as_str()) {
                                self.tool_ids.insert(id.to_string(), name.clone());
                            }
                            self.tools_used.push(name.clone());
                            ev = Some(AgentEvent::ToolCall { name });
                        }
                        Some("text") => {
                            if let Some(t) = c.get("text").and_then(|t| t.as_str()) {
                                self.texts.push(t.to_string());
                                ev = Some(AgentEvent::Text);
                            }
                        }
                        _ => {}
                    }
                }
                ev
            }
            "user" => {
                for c in v.pointer("/message/content").and_then(|c| c.as_array()).into_iter().flatten() {
                    if c.get("type").and_then(|t| t.as_str()) == Some("tool_result")
                        && c.get("is_error").and_then(|e| e.as_bool()) == Some(true)
                    {
                        let content = c.get("content").map(|x| x.to_string()).unwrap_or_default();
                        if (content.contains("Sténo") || content.to_lowercase().contains("permission") || content.contains("denied"))
                            && let Some(name) = c.get("tool_use_id").and_then(|i| i.as_str()).and_then(|i| self.tool_ids.get(i))
                        {
                            self.denied.push(name.clone());
                        }
                    }
                }
                None
            }
            "result" => {
                self.is_error = v.get("is_error").and_then(|e| e.as_bool()).unwrap_or(false)
                    || v.get("subtype").and_then(|s| s.as_str()).map(|s| s.starts_with("error")).unwrap_or(false);
                self.result = v.get("result").and_then(|r| r.as_str()).map(String::from);
                if self.denied.is_empty() {
                    for d in v.get("permission_denials").and_then(|d| d.as_array()).into_iter().flatten() {
                        if let Some(n) = d.get("tool_name").and_then(|n| n.as_str()) {
                            self.denied.push(n.to_string());
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// Outils réellement exécutés (les refusés sont retirés).
    pub(super) fn executed_tools(&self) -> Vec<String> {
        let mut denied = self.denied.clone();
        let mut out = vec![];
        for t in &self.tools_used {
            if let Some(p) = denied.iter().position(|d| d == t) {
                denied.remove(p);
            } else {
                out.push(t.clone());
            }
        }
        out
    }
}

/// Claude Code's folder (`CLAUDE_CONFIG_DIR`, else `~/.claude`). Unit tests use their own.
fn config_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(crate::paths::home().join("claude-config"));
    }
    match std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from) {
        Some(d) if d.is_absolute() => Some(d),
        _ => dirs::home_dir().map(|h| h.join(".claude")),
    }
}

/// Name of the folder where Claude Code keeps the sessions started in `cwd`
/// (`projects/<name>`): every UTF-16 unit other than an ASCII letter or digit becomes `-`.
/// `None` for a path long enough for Claude Code to shorten it with a hash.
fn project_folder_name(cwd: &str) -> Option<String> {
    let name: String =
        cwd.encode_utf16().map(|u| char::from_u32(u32::from(u)).filter(char::is_ascii_alphanumeric).unwrap_or('-')).collect();
    (name.len() <= 200).then_some(name)
}

/// Removes the sessions Claude Code kept of these runs under `config/projects/<run folder>/`:
/// `<session>.jsonl` and its `<session>/` folder (subagents, tool results), when the session is
/// the one Sténo recorded, or when the file records the run folder as its working directory
/// (sessions Sténo no longer knows the id of). Runs without a session pass
/// `--no-session-persistence` and leave nothing.
pub(crate) fn forget_sessions_in(config: &Path, runs: &[RunTrace]) -> usize {
    let mut removed = 0;
    for run in runs {
        let forms = run.dir_forms();
        let known = run.session_of("claude-code");
        let mut folders: Vec<String> = forms.iter().filter_map(|f| project_folder_name(f)).collect();
        folders.dedup();
        for folder in folders {
            let dir = config.join("projects").join(&folder);
            if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            for (name, path) in sessions::entries(&dir, true) {
                let Some(id) = name.strip_suffix(".jsonl").filter(|id| valid_session_id(id)) else { continue };
                let ours = known == Some(id)
                    || sessions::first_json_lines(&path, 50)
                        .iter()
                        .find_map(|v| v.get("cwd").and_then(Value::as_str).map(String::from))
                        .is_some_and(|cwd| forms.contains(&cwd));
                if ours && sessions::remove_file(&path) {
                    sessions::remove_dir(&dir.join(id));
                    removed += 1;
                }
            }
            // Only once empty: anything left is not known to be ours.
            let _ = std::fs::remove_dir(&dir);
        }
    }
    removed
}

#[async_trait]
impl AgentAdapter for ClaudeCode {
    fn id(&self) -> &'static str {
        "claude-code"
    }
    fn display_name(&self) -> &'static str {
        "Claude Code"
    }
    fn support(&self) -> Support {
        Support::Supported
    }
    async fn detect(&self) -> Detection {
        detect_binary(BIN).await
    }
    fn checked_version(&self) -> Option<(u64, u64)> {
        Some((2, 1))
    }
    fn api_keys(&self) -> ApiKeys {
        ApiKeys::Removed(API_KEY_ENV)
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            resume_session: true,
            stream_json: true,
            read_only_files: true,
            tool_deny_list: true,
            extra_dirs: true,
            reads_any_file: false,
            may_write_files: false,
        }
    }
    fn efforts(&self) -> Vec<&'static str> {
        // `claude --help` (v2.1.x) : --effort <level> (low, medium, high, xhigh, max).
        vec!["low", "medium", "high", "xhigh", "max"]
    }
    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        // Pas de commande de liste : alias (toujours la dernière version) et identifiants connus.
        let alias = Some("alias : dernière version");
        Ok(vec![
            ModelInfo::new("fable", "Fable", alias),
            ModelInfo::new("opus", "Opus", alias),
            ModelInfo::new("sonnet", "Sonnet", alias),
            ModelInfo::new("haiku", "Haiku", alias),
            ModelInfo::new("claude-fable-5-2", "Claude Fable 5.2", None),
            ModelInfo::new("claude-opus-5-5", "Claude Opus 5.5", None),
            ModelInfo::new("claude-sonnet-5-5", "Claude Sonnet 5.5", None),
            ModelInfo::new("claude-haiku-5-5", "Claude Haiku 5.5", None),
        ])
    }
    async fn list_mcp(&self) -> Result<Vec<McpServer>> {
        run_mcp_list(BIN, &["mcp", "list"]).await
    }
    async fn sync_instructions(&self, run_dir: &Path, instructions: &Instructions) -> Result<()> {
        std::fs::create_dir_all(run_dir)?;
        std::fs::write(run_dir.join("CLAUDE.md"), &instructions.markdown)?;
        Ok(())
    }
    async fn apply_policy(&self, _policy: &ReadOnlyPolicy, run_dir: &Path) -> Result<()> {
        // Réglages de projet : refus de base, même si `--settings` était ignoré.
        let dir = run_dir.join(".claude");
        std::fs::create_dir_all(&dir)?;
        let s = json!({
            "permissions": {
                "deny": ["Write", "Edit", "MultiEdit", "NotebookEdit", "WebFetch", "WebSearch", "Task"],
                "defaultMode": "dontAsk"
            }
        });
        std::fs::write(dir.join("settings.json"), serde_json::to_vec_pretty(&s)?)?;
        Ok(())
    }
    async fn run(&self, req: RunRequest, events: mpsc::Sender<AgentEvent>, cancel: CancellationToken) -> Result<RunResult> {
        let bin = installed(BIN).ok_or(AgentError::NotFound { agent: "Claude Code", bin: BIN })?;
        let settings = run_settings(&req)?;
        let policy = write_run_policy(&req)?;
        let settings_path = req.run_dir.join(".steno").join(format!("settings-{}.json", req.run_id));
        crate::paths::write_private(&settings_path, &serde_json::to_vec_pretty(&settings)?)?;
        let args = build_args(&req, &settings_path, &policy);
        if cfg!(windows) {
            check_exec_hook_support(detect_binary(BIN).await.version.as_deref())?;
        }
        let mut cmd = crate::paths::async_command(bin);
        cmd.args(&args).current_dir(&req.run_dir);
        // No PowerShell tool (on by default on Windows for some sign-ins): it is outside the
        // `--tools` allowlist anyway, so this only makes the refusal explicit. Set on every
        // system: a user's `CLAUDE_CODE_USE_POWERSHELL_TOOL=1` turns it on elsewhere too.
        cmd.env("CLAUDE_CODE_USE_POWERSHELL_TOOL", "0");
        strip_env(&mut cmd, req.allow_api_key, self.api_keys());
        let mut parser = StreamParser::default();
        let ev = events.clone();
        let out = run_streaming(cmd, Some(req.prompt.clone()), req.timeout, cancel, |line| {
            if let Some(e) = parser.line(line) {
                let _ = ev.try_send(e);
            }
        })
        .await;
        cleanup_run(&req);
        let out = out?;
        check_outcome(&out, &parser)?;
        let answer = parser.result.clone().unwrap_or_else(|| parser.texts.join("\n"));
        Ok(RunResult { answer, session_id: parser.session_id.clone(), tools_used: parser.executed_tools(), model: parser.model.clone() })
    }
    fn forget_sessions(&self, runs: &[RunTrace]) -> usize {
        config_dir().map_or(0, |c| forget_sessions_in(&c, runs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(tools: ToolAccess) -> RunRequest {
        RunRequest {
            run_dir: PathBuf::from("/tmp/run"),
            prompt: "x".into(),
            model: Some("modele-x".into()),
            effort: Some("high".into()),
            session: SessionMode::Resume("abc".into()),
            repos: vec![PathBuf::from("/src/app")],
            exclude_globs: vec![],
            tools,
            max_tool_calls: 15,
            timeout: Duration::from_secs(10),
            allow_api_key: false,
            run_id: "r1".into(),
            hook_exe: Some(PathBuf::from("/usr/local/bin/steno")),
            skills: false,
            json_schema: None,
        }
    }

    #[test]
    fn arguments() {
        let r = req(ToolAccess::ReadOnly { connectors: vec!["claude.ai Atlassian".into()] });
        let p = ReadOnlyPolicy::no_tools();
        let a = build_args(&r, Path::new("/tmp/s.json"), &p);
        let s = a.join(" ");
        assert!(s.contains("--permission-mode dontAsk"));
        assert!(s.contains("--resume abc"));
        assert!(s.contains("--model modele-x"));
        assert!(s.contains("--effort high"));
        assert!(!s.contains("--allowedTools") && !s.contains("mcp__") && !s.contains("Bash("), "the hook approves, not the arguments");
        assert!(s.contains("--add-dir /src/app"));
        assert!(!s.contains("--strict-mcp-config"));
        assert!(!a.iter().any(|x| x == "Skill" || x.contains(",Skill")));
        let mut ps = ReadOnlyPolicy::no_tools();
        ps.allow_skills = true;
        let a = build_args(&r, Path::new("/tmp/s.json"), &ps);
        assert!(a.windows(2).any(|w| w[0] == "--tools" && w[1].ends_with(",Skill")));
        let a = build_args(&req(ToolAccess::None), Path::new("/tmp/s.json"), &p);
        assert!(a.windows(2).any(|w| w[0] == "--tools" && w[1].is_empty()));
        assert!(a.contains(&"--strict-mcp-config".to_string()));
        let st = run_settings_for(&r, false).unwrap();
        assert!(st["hooks"]["PreToolUse"][0]["hooks"][0]["command"].as_str().unwrap().contains("policy-hook"));
    }

    /// Claude Code goes on with a call when its hook fails, unless the hook says otherwise.
    #[test]
    fn a_failing_hook_blocks_the_call() {
        let mut r = req(ToolAccess::ReadOnly { connectors: vec![] });
        r.hook_exe = Some(PathBuf::from("/nowhere/steno's app/steno"));
        for exec_form in [false, true] {
            let st = run_settings_for(&r, exec_form).unwrap();
            assert_eq!(st["disableAllHooks"], false);
            assert_eq!(st["hooks"]["PreToolUse"][0]["hooks"][0]["onFailure"], "block", "exec form: {exec_form}");
        }
        let st = run_settings_for(&r, false).unwrap();
        let hook = &st["hooks"]["PreToolUse"][0]["hooks"][0];
        assert!(hook.get("args").is_none());
        // The executable is gone: the shell's 127 would let the call go on.
        #[cfg(unix)]
        {
            let status = std::process::Command::new("/bin/sh").args(["-c", hook["command"].as_str().unwrap()]).status().unwrap();
            assert_eq!(status.code(), Some(2));
        }
    }

    /// Windows: no shell between Claude Code and the hook, the policy file one argument whatever
    /// its characters; elsewhere the shell form.
    #[test]
    fn exec_form_on_windows_shell_form_elsewhere() {
        let mut r = req(ToolAccess::ReadOnly { connectors: vec![] });
        r.hook_exe = Some(PathBuf::from(r"C:\Program Files\Steno's app\steno.exe"));
        r.run_dir = PathBuf::from(r"C:\Users\ada\AppData\Local\Steno\runs\m 1");
        let st = run_settings_for(&r, true).unwrap();
        let hook = &st["hooks"]["PreToolUse"][0]["hooks"][0];
        assert_eq!(hook["type"], "command");
        assert_eq!(hook["command"], r"C:\Program Files\Steno's app\steno.exe", "the executable alone, unquoted");
        let file = policy_file(&r.run_dir, &r.run_id).display().to_string();
        assert_eq!(hook["args"], json!(["policy-hook", file]));
        assert!(hook.get("shell").is_none());
        assert_eq!(hook["timeout"], 30);

        let current = run_settings(&r).unwrap();
        let has_args = current["hooks"]["PreToolUse"][0]["hooks"][0].get("args").is_some();
        assert_eq!(has_args, cfg!(windows));
    }

    /// The exec form, started as Claude Code starts it (no shell): the executable gets exactly
    /// the two arguments, a space or a quote in a path included.
    #[cfg(unix)]
    #[test]
    fn exec_form_hook_gets_its_arguments_unchanged() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("Steno's app").join("steno");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        let log = d.path().join("args.log");
        std::fs::write(&exe, format!("#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{}'\nexit 2\n", log.display()))
            .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut r = req(ToolAccess::ReadOnly { connectors: vec![] });
        r.hook_exe = Some(exe);
        r.run_dir = d.path().join("run $HOME; m 1");
        let st = run_settings_for(&r, true).unwrap();
        let hook = &st["hooks"]["PreToolUse"][0]["hooks"][0];
        let args: Vec<&str> = hook["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect();
        let status = std::process::Command::new(hook["command"].as_str().unwrap()).args(&args).status().unwrap();
        assert_eq!(status.code(), Some(2), "the hook's own answer");
        let file = policy_file(&r.run_dir, &r.run_id).display().to_string();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), format!("policy-hook\n{file}\n"));
    }

    /// Windows runs need a Claude Code that knows `args` and `onFailure`.
    #[test]
    fn exec_form_needs_a_recent_claude_code() {
        assert!(check_exec_hook_support(Some("2.1.295 (Claude Code)")).is_ok());
        assert!(check_exec_hook_support(Some("2.1.332 (Claude Code)")).is_ok());
        assert!(check_exec_hook_support(Some("2.2.0")).is_ok());
        assert!(check_exec_hook_support(Some("3.0.1")).is_ok());
        let old = check_exec_hook_support(Some("2.1.294 (Claude Code)")).unwrap_err().to_string();
        assert!(old.starts_with("Claude Code 2.1.294 est trop ancien"), "{old}");
        assert!(old.contains("2.1.295"), "{old}");
        assert_eq!(
            crate::i18n_messages::localize("en", &old),
            "Claude Code 2.1.294 is too old to enforce Sténo's policy on Windows: install version 2.1.295 or later"
        );
        assert!(check_exec_hook_support(Some("2.0.99")).is_err());
        for unreadable in [None, Some(""), Some("Claude Code"), Some("2.1")] {
            let e = check_exec_hook_support(unreadable).unwrap_err().to_string();
            assert!(crate::i18n_messages::localize("en", &e).starts_with("unreadable Claude Code version"), "{unreadable:?}: {e}");
        }
        assert_eq!(semver("v2.1.300-beta.1"), Some((2, 1, 300)));
    }

    /// Git Bash as Claude Code looks it up: the override first, then next to `git`, then the
    /// usual folders.
    #[test]
    fn git_bash_lookup() {
        let on_disk = |files: &'static [&'static str]| move |p: &Path| files.iter().any(|f| Path::new(f) == p);
        let root = PathBuf::from("/pf/Git");
        let bash = root.join("bin").join("bash.exe");
        let roots = [PathBuf::from("/other/Git"), root.clone()];
        assert_eq!(git_bash_in(None, None, &roots, on_disk(&["/pf/Git/bin/bash.exe"])), GitBash::Found(bash.clone()));
        assert_eq!(git_bash_in(None, None, &roots[..1], on_disk(&["/pf/Git/bin/bash.exe"])), GitBash::Missing);
        // Next to `git`, wherever Git for Windows is: `cmd\git.exe` or `mingw64\bin\git.exe`.
        for git in ["/opt/Git/cmd/git.exe", "/opt/Git/mingw64/bin/git.exe", "/opt/Git/bin/git.exe"] {
            let found = git_bash_in(None, Some(PathBuf::from(git)), &[], on_disk(&["/opt/Git/bin/bash.exe"]));
            assert_eq!(found, GitBash::Found(PathBuf::from("/opt/Git/bin/bash.exe")), "{git}");
        }
        // The override wins, and one that names nothing is reported, not replaced.
        let over = PathBuf::from("/tools/bash.exe");
        assert_eq!(git_bash_in(Some(over.clone()), None, &roots, on_disk(&["/tools/bash.exe"])), GitBash::Found(over.clone()));
        assert_eq!(git_bash_in(Some(over.clone()), None, &roots, on_disk(&["/pf/Git/bin/bash.exe"])), GitBash::BadOverride(over));
        // The doctor's row, in both languages.
        for lang in ["fr", "en"] {
            let row = git_bash_item(lang);
            assert_eq!(row.name, GIT_BASH_ROW);
            assert!(["ok", "warn"].contains(&row.status.as_str()), "{row:?}");
            assert_eq!(row.fix.is_some(), row.status == "warn");
        }
    }

    #[test]
    fn project_folder_of_a_run() {
        assert_eq!(
            project_folder_name("/Users/ada/Library/Application Support/Steno/runs/m_1").unwrap(),
            "-Users-ada-Library-Application-Support-Steno-runs-m-1"
        );
        assert_eq!(project_folder_name("/home/zoé/runs/🎙").unwrap(), "-home-zo--runs---", "one dash per UTF-16 unit");
        assert_eq!(project_folder_name(&format!("/{}", "a".repeat(250))), None, "shortened with a hash by Claude Code");
    }

    /// Session lines as Claude Code writes them: the working directory is not on the first one.
    fn session_lines(cwd: &Path, id: &str) -> String {
        format!("{}\n{}\n", json!({ "type": "queue-operation", "sessionId": id }), json!({ "type": "user", "cwd": cwd, "sessionId": id }))
    }

    #[test]
    fn deleted_meeting_sessions_leave_claude_code_history() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".claude");
        let run = home.path().join("Steno/runs/m1");
        let other_run = home.path().join("Steno/runs/m2");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::create_dir_all(&other_run).unwrap();
        let folder = config.join("projects").join(project_folder_name(run.to_str().unwrap()).unwrap());
        let other_folder = config.join("projects").join(project_folder_name(other_run.to_str().unwrap()).unwrap());
        std::fs::create_dir_all(folder.join("s-known/subagents")).unwrap();
        std::fs::create_dir_all(&other_folder).unwrap();
        // The session Sténo recorded, with its folder, and an older one it no longer knows.
        std::fs::write(folder.join("s-known.jsonl"), "{}\n").unwrap();
        std::fs::write(folder.join("s-known/subagents/a.jsonl"), "{}\n").unwrap();
        std::fs::write(folder.join("s-older.jsonl"), session_lines(&run, "s-older")).unwrap();
        // Same folder name, another working directory: not ours.
        std::fs::write(folder.join("s-elsewhere.jsonl"), session_lines(Path::new("/home/ada/runs-m1"), "s-elsewhere")).unwrap();
        std::fs::write(folder.join("notes.txt"), session_lines(&run, "x")).unwrap();
        // Another meeting's session, even with the same id.
        std::fs::write(other_folder.join("s-known.jsonl"), session_lines(&other_run, "s-known")).unwrap();
        // A link to a session kept elsewhere: neither removed nor followed.
        let outside = home.path().join("kept.jsonl");
        std::fs::write(&outside, session_lines(&run, "s-link")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, folder.join("s-link.jsonl")).unwrap();

        let trace = RunTrace::new(run.clone(), Some("claude-code"), Some("s-known"));
        assert_eq!(forget_sessions_in(&config, &[trace]), 2);
        assert!(!folder.join("s-known.jsonl").exists());
        assert!(!folder.join("s-known").exists(), "its subagents and tool results");
        assert!(!folder.join("s-older.jsonl").exists(), "recorded in the run folder");
        assert!(folder.join("s-elsewhere.jsonl").exists());
        assert!(folder.join("notes.txt").exists());
        assert!(other_folder.join("s-known.jsonl").exists());
        assert!(outside.exists());
        #[cfg(unix)]
        assert!(std::fs::symlink_metadata(folder.join("s-link.jsonl")).is_ok());

        // A session id recorded for another agent does not count: only the working directory does.
        std::fs::write(folder.join("s-known.jsonl"), "{}\n").unwrap();
        assert_eq!(forget_sessions_in(&config, &[RunTrace::new(run.clone(), Some("codex"), Some("s-known"))]), 0);
        assert!(folder.join("s-known.jsonl").exists());
        // No Claude Code folder at all: nothing to do.
        assert_eq!(forget_sessions_in(&home.path().join("absent"), &[RunTrace::new(run, None, None)]), 0);
    }

    #[test]
    fn no_run_without_hook() {
        let mut r = req(ToolAccess::ReadOnly { connectors: vec![] });
        r.hook_exe = None;
        assert!(run_settings(&r).is_err(), "the policy would not be enforced");
    }

    #[test]
    fn analyse_stream_json() {
        let mut p = StreamParser::default();
        let lines = [
            r#"{"type":"system","subtype":"init","session_id":"s-1","model":"m-1","tools":["Read"]}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"mcp__claude_ai_Atlassian__searchJiraIssuesUsingJql","input":{}}]},"session_id":"s-1"}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"mcp__slack__send_message","input":{}}]},"session_id":"s-1"}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","is_error":true,"content":"Refusé par Sténo (lecture seule)"}]}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"TL;DR: trouvé.","session_id":"s-1"}"#,
        ];
        for l in lines {
            p.line(l);
        }
        assert_eq!(p.session_id.as_deref(), Some("s-1"));
        assert_eq!(p.result.as_deref(), Some("TL;DR: trouvé."));
        assert_eq!(p.executed_tools(), vec!["mcp__claude_ai_Atlassian__searchJiraIssuesUsingJql"]);
        assert_eq!(p.denied, vec!["mcp__slack__send_message"]);
    }

    #[test]
    fn dropped_stream_event_fails_a_successful_run() {
        let parser = StreamParser { result: Some("TL;DR: partial".into()), ..Default::default() };
        let dropped = ProcOutput { code: Some(0), stdout_line_dropped: true, ..Default::default() };
        assert!(check_outcome(&dropped, &parser).unwrap_err().to_string().contains("trop volumineuse"));
        let truncated_only = ProcOutput { code: Some(0), stdout_truncated: true, ..Default::default() };
        assert!(check_outcome(&truncated_only, &parser).is_ok(), "every event reached the parser");
        let timed_out = ProcOutput { timed_out: true, stdout_line_dropped: true, ..Default::default() };
        assert_eq!(check_outcome(&timed_out, &StreamParser::default()).unwrap_err().to_string(), "Claude Code : délai dépassé");
    }

    /// Made-up output: Claude Code ends a run at the plan's limit with an error result, sometimes
    /// with exit code 0.
    #[test]
    fn usage_limit_is_an_exhausted_quota() {
        let mut p = StreamParser::default();
        p.line(r#"{"type":"result","subtype":"success","is_error":true,"result":"You've hit your session limit · resets 3:45pm","session_id":"s-1"}"#);
        let err = check_outcome(&ProcOutput { code: Some(0), ..Default::default() }, &p).unwrap_err();
        assert!(matches!(AgentError::find(&err), Some(AgentError::QuotaExhausted { agent: "Claude Code", resets_at: Some(_) })), "{err:?}");
        let crashed = ProcOutput { code: Some(1), stderr_tail: "API Error: 429 rate_limit_error".into(), ..Default::default() };
        let err = check_outcome(&crashed, &StreamParser::default()).unwrap_err();
        assert!(matches!(AgentError::find(&err), Some(AgentError::QuotaExhausted { resets_at: None, .. })), "{err:?}");
    }
}
