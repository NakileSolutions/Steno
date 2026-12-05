//! Adaptateur générique : modèle de commande saisi dans les réglages.
//!
//! Variables : `{prompt_file}` (fichier contenant l'invite complète), `{run_dir}`, `{model}`.
//! Sans `{prompt_file}`, l'invite est envoyée sur l'entrée standard. La sortie standard est
//! la réponse. Aucun contrôle des outils : ne pas y brancher de connecteurs.

use super::*;
use crate::agents::process::run_streaming;

pub(crate) struct Custom {
    template: String,
}

impl Custom {
    pub(crate) fn new(template: &str) -> Custom {
        Custom { template: template.trim().to_string() }
    }
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

#[cfg(test)]
pub(crate) fn render(template: &str, prompt_file: &Path, run_dir: &Path, model: Option<&str>) -> String {
    render_full(template, prompt_file, run_dir, model, None)
}

pub(crate) fn render_full(template: &str, prompt_file: &Path, run_dir: &Path, model: Option<&str>, effort: Option<&str>) -> String {
    template
        .replace("{effort}", &sh_quote(effort.unwrap_or("")))
        .replace("{prompt_file}", &sh_quote(&prompt_file.display().to_string()))
        .replace("{run_dir}", &sh_quote(&run_dir.display().to_string()))
        .replace("{model}", &sh_quote(model.unwrap_or("")))
}

/// `sh -c <line>` command started in the run folder, with the whole environment: the user
/// wrote the command, which may call a tool that reads its own API key.
fn command(line: &str, req: &RunRequest) -> tokio::process::Command {
    let mut cmd = crate::paths::async_command("sh");
    cmd.arg("-c").arg(line).current_dir(&req.run_dir);
    cmd
}

#[async_trait]
impl AgentAdapter for Custom {
    fn id(&self) -> &'static str {
        "custom"
    }
    fn display_name(&self) -> &'static str {
        "Commande personnalisée"
    }
    fn support(&self) -> Support {
        Support::Generic
    }
    async fn detect(&self) -> Detection {
        if self.template.is_empty() {
            return Detection { installed: false, error: Some("aucune commande saisie".into()), ..Default::default() };
        }
        let first = self.template.split_whitespace().next().unwrap_or("");
        match crate::paths::resolve_program(first) {
            Ok(p) => Detection { installed: true, version: None, path: Some(p.display().to_string()), error: None },
            Err(_) => Detection { installed: false, error: Some(format!("« {first} » introuvable")), ..Default::default() },
        }
    }
    fn api_keys(&self) -> ApiKeys {
        ApiKeys::Passed
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities { resume_session: false, stream_json: false, read_only_files: false, tool_deny_list: false, extra_dirs: false }
    }
    async fn list_mcp(&self) -> Result<Vec<McpServer>> {
        Ok(vec![])
    }
    async fn sync_instructions(&self, run_dir: &Path, instructions: &Instructions) -> Result<()> {
        std::fs::create_dir_all(run_dir)?;
        std::fs::write(run_dir.join("INSTRUCTIONS.md"), &instructions.markdown)?;
        Ok(())
    }
    async fn apply_policy(&self, _policy: &ReadOnlyPolicy, _run_dir: &Path) -> Result<()> {
        Ok(())
    }
    async fn run(&self, req: RunRequest, _events: mpsc::Sender<AgentEvent>, cancel: CancellationToken) -> Result<RunResult> {
        if self.template.is_empty() {
            anyhow::bail!("aucune commande personnalisée n'est configurée");
        }
        if matches!(&req.tools, ToolAccess::ReadOnly { connectors } if !connectors.is_empty()) {
            anyhow::bail!("la commande personnalisée ne peut pas utiliser de connecteurs");
        }
        std::fs::create_dir_all(req.run_dir.join(".steno"))?;
        let instructions = std::fs::read_to_string(req.run_dir.join("INSTRUCTIONS.md")).unwrap_or_default();
        let full = format!("{instructions}\n\n---\n\n{}", req.prompt);
        let pf = req.run_dir.join(".steno").join(format!("prompt-{}.md", req.run_id));
        crate::paths::write_private(&pf, full.as_bytes())?;
        let line = render_full(&self.template, &pf, &req.run_dir, req.model_arg(), req.effort_arg());
        let stdin = (!self.template.contains("{prompt_file}")).then(|| full.clone());
        let cmd = command(&line, &req);
        let out = run_streaming(cmd, stdin, req.timeout, cancel, |_| {}).await;
        let _ = std::fs::remove_file(&pf);
        let out = out?;
        if out.cancelled {
            return Err(AgentError::Cancelled.into());
        }
        if !out.success() {
            return Err(out.generic_failure("La commande personnalisée").into());
        }
        let answer = out.complete_stdout("La commande personnalisée")?.trim().to_string();
        Ok(RunResult { answer, model: req.model_arg().map(String::from), ..Default::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modele_de_commande() {
        let s = render("mon-ia --model {model} --input {prompt_file}", Path::new("/tmp/p.md"), Path::new("/r"), Some("x"));
        assert_eq!(s, "mon-ia --model 'x' --input '/tmp/p.md'");
    }

    #[tokio::test]
    async fn execution() {
        let d = tempfile::tempdir().unwrap();
        let c = Custom::new("sed -n 's/^DEMANDE: //p'");
        c.sync_instructions(d.path(), &Instructions { markdown: "# Consignes".into() }).await.unwrap();
        let (tx, _rx) = mpsc::channel(8);
        let r = c
            .run(
                RunRequest {
                    run_dir: d.path().to_path_buf(),
                    prompt: "DEMANDE: bonjour".into(),
                    model: None,
                    effort: None,
                    session: SessionMode::None,
                    repos: vec![],
                    exclude_globs: vec![],
                    tools: ToolAccess::None,
                    max_tool_calls: 0,
                    timeout: Duration::from_secs(5),
                    allow_api_key: false,
                    run_id: "t".into(),
                    hook_exe: None,
                    skills: false,
                    json_schema: None,
                },
                tx,
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(r.answer, "bonjour");
    }

    #[test]
    fn full_environment() {
        let req = RunRequest {
            run_dir: PathBuf::from("/tmp"),
            prompt: String::new(),
            model: None,
            effort: None,
            session: SessionMode::None,
            repos: vec![],
            exclude_globs: vec![],
            tools: ToolAccess::None,
            max_tool_calls: 0,
            timeout: Duration::from_secs(5),
            allow_api_key: false,
            run_id: "t".into(),
            hook_exe: None,
            skills: false,
            json_schema: None,
        };
        let c = command("mon-ia", &req);
        assert_eq!(c.as_std().get_envs().filter(|(_, v)| v.is_none()).count(), 0, "no variable removed");
    }

    /// The custom command's output cannot be read: a failure mentioning a quota stays a failure.
    #[test]
    fn failure_stays_generic() {
        let out = process::ProcOutput { code: Some(1), stderr_tail: "429 Too Many Requests".into(), ..Default::default() };
        assert!(matches!(out.generic_failure("La commande personnalisée"), AgentError::Exited { code: Some(1), .. }));
    }
}
