//! Adaptateur générique : modèle de commande saisi dans les réglages.
//!
//! Variables : `{prompt_file}` (fichier contenant l'invite complète), `{run_dir}`, `{model}`,
//! `{effort}`. Sans `{prompt_file}`, l'invite est envoyée sur l'entrée standard. La sortie
//! standard est la réponse. Aucun contrôle des outils : ne pas y brancher de connecteurs.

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

/// Each placeholder and the environment variable of `sh -c` that carries its value.
const PLACEHOLDERS: [(&str, &str); 4] = [
    ("{prompt_file}", "STENO_CMD_PROMPT_FILE"),
    ("{run_dir}", "STENO_CMD_RUN_DIR"),
    ("{model}", "STENO_CMD_MODEL"),
    ("{effort}", "STENO_CMD_EFFORT"),
];

/// Command line for `sh -c`, and the variables it reads the placeholders' values from.
pub(crate) struct Rendered {
    pub(crate) line: String,
    pub(crate) env: Vec<(&'static str, String)>,
}

#[cfg(test)]
pub(crate) fn render(template: &str, prompt_file: &Path, run_dir: &Path, model: Option<&str>) -> Rendered {
    render_full(template, prompt_file, run_dir, model, None)
}

/// Replaces each placeholder by a reference to its variable (`${STENO_CMD_MODEL}`), quoted for
/// where it stands: `"${…}"` outside quotes, bare inside double quotes, `'"${…}"'` inside single
/// quotes. The values never become shell code, and `my-ai --input "{prompt_file}"` works like
/// `my-ai --input {prompt_file}`. The template's own quotes are followed through `$( … )` and
/// backquotes; a quoting this misreads can only give the program a wrong argument.
pub(crate) fn render_full(template: &str, prompt_file: &Path, run_dir: &Path, model: Option<&str>, effort: Option<&str>) -> Rendered {
    #[derive(PartialEq)]
    enum Frame {
        Double,
        Paren,
        Backquote,
    }
    let mut line = String::with_capacity(template.len());
    let mut stack: Vec<Frame> = vec![];
    let mut single = false;
    let mut rest = template;
    'scan: while let Some(c) = rest.chars().next() {
        for (placeholder, var) in PLACEHOLDERS {
            if let Some(after) = rest.strip_prefix(placeholder) {
                if single {
                    line.push_str(&format!("'\"${{{var}}}\"'"));
                } else if stack.last() == Some(&Frame::Double) {
                    line.push_str(&format!("${{{var}}}"));
                } else {
                    line.push_str(&format!("\"${{{var}}}\""));
                }
                rest = after;
                continue 'scan;
            }
        }
        rest = &rest[c.len_utf8()..];
        line.push(c);
        let in_double = stack.last() == Some(&Frame::Double);
        match c {
            '\'' if single => single = false,
            _ if single => {}
            '\\' => {
                if let Some(n) = rest.chars().next() {
                    rest = &rest[n.len_utf8()..];
                    line.push(n);
                }
            }
            '"' if in_double => {
                stack.pop();
            }
            '"' => stack.push(Frame::Double),
            '$' if rest.starts_with('(') => {
                rest = &rest[1..];
                line.push('(');
                stack.push(Frame::Paren);
            }
            '`' if stack.last() == Some(&Frame::Backquote) => {
                stack.pop();
            }
            '`' => stack.push(Frame::Backquote),
            _ if in_double => {}
            '\'' => single = true,
            '(' => stack.push(Frame::Paren),
            ')' if stack.last() == Some(&Frame::Paren) => {
                stack.pop();
            }
            _ => {}
        }
    }
    let values = [
        prompt_file.display().to_string(),
        run_dir.display().to_string(),
        model.unwrap_or("").to_string(),
        effort.unwrap_or("").to_string(),
    ];
    let env = PLACEHOLDERS.iter().zip(values).map(|((_, var), value)| (*var, value)).collect();
    Rendered { line, env }
}

/// Is `word` a shell variable assignment (`NAME=value`)?
fn is_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else { return false };
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c == '_' || c.is_ascii_alphabetic()) && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

/// Words of the template's first simple command, quotes and backslashes removed, up to the
/// first unquoted operator (`;`, `&`, `|`, `<`, `>`, parentheses, newline, `#`).
fn leading_words(template: &str) -> Vec<String> {
    let mut words = vec![];
    let mut w = String::new();
    let mut started = false;
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => {
                if std::mem::take(&mut started) {
                    words.push(std::mem::take(&mut w));
                }
            }
            ';' | '&' | '|' | '<' | '>' | '(' | ')' | '\n' | '\r' => break,
            '#' if !started => break,
            '\'' => {
                started = true;
                for n in chars.by_ref() {
                    if n == '\'' {
                        break;
                    }
                    w.push(n);
                }
            }
            '"' => {
                started = true;
                while let Some(n) = chars.next() {
                    match n {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some(e @ ('$' | '`' | '"' | '\\')) => w.push(e),
                            Some(e) => {
                                w.push('\\');
                                w.push(e);
                            }
                            None => {}
                        },
                        _ => w.push(n),
                    }
                }
            }
            '\\' => {
                started = true;
                w.extend(chars.next());
            }
            _ => {
                started = true;
                w.push(c);
            }
        }
    }
    if started {
        words.push(w);
    }
    words
}

/// Program the template starts, past leading `NAME=value` assignments and `exec` or `env` (with
/// its options): `OLLAMA_HOST=127.0.0.1 my-ai …`, `"/opt/My AI/bin/ai" …`, `env -u HOME my-ai`.
fn program(template: &str) -> Option<String> {
    let mut words = leading_words(template).into_iter();
    let mut env = false;
    while let Some(w) = words.next() {
        if is_assignment(&w) || (!env && w == "exec") {
            continue;
        }
        if !env && w == "env" {
            env = true;
            continue;
        }
        if env && w.starts_with('-') {
            if matches!(w.as_str(), "-u" | "--unset" | "-C" | "--chdir") {
                words.next();
            }
            continue;
        }
        return Some(w);
    }
    None
}

/// Why the custom command is off on Windows: it runs through `sh -c`, which Windows does not
/// have, and Sténo cannot check what the command it starts may do there (`docs/spikes.md`, S6).
const UNAVAILABLE_ON_WINDOWS: &str = "la commande personnalisée n'est pas disponible sous Windows (elle passe par sh -c) : choisissez un autre agent dans Réglages → Agent IA";

/// `sh -c <line>` command started in the run folder, with the whole environment: the user
/// wrote the command, which may call a tool that reads its own API key. The placeholders'
/// values are added to it.
fn command(rendered: &Rendered, req: &RunRequest) -> tokio::process::Command {
    let mut cmd = crate::paths::async_command("sh");
    cmd.arg("-c").arg(&rendered.line).envs(rendered.env.iter().map(|(k, v)| (k, v))).current_dir(&req.run_dir);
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
        if cfg!(windows) {
            return Detection { installed: false, error: Some(UNAVAILABLE_ON_WINDOWS.into()), ..Default::default() };
        }
        if self.template.is_empty() {
            return Detection { installed: false, error: Some("aucune commande saisie".into()), ..Default::default() };
        }
        let Some(first) = program(&self.template) else {
            return Detection { installed: false, error: Some("aucun programme dans la commande".into()), ..Default::default() };
        };
        match crate::paths::resolve_program(&first) {
            Ok(p) => Detection { installed: true, version: None, path: Some(p.display().to_string()), error: None },
            Err(_) => Detection { installed: false, error: Some(format!("« {first} » introuvable")), ..Default::default() },
        }
    }
    fn api_keys(&self) -> ApiKeys {
        ApiKeys::Passed
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            resume_session: false,
            stream_json: false,
            read_only_files: false,
            tool_deny_list: false,
            extra_dirs: false,
            reads_any_file: true,
            may_write_files: false,
        }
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
        if cfg!(windows) {
            anyhow::bail!(UNAVAILABLE_ON_WINDOWS);
        }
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
        let rendered = render_full(&self.template, &pf, &req.run_dir, req.model_arg(), req.effort_arg());
        let stdin = (!self.template.contains("{prompt_file}")).then(|| full.clone());
        let cmd = command(&rendered, &req);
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
        let r = render("mon-ia --model {model} --input {prompt_file}", Path::new("/tmp/p.md"), Path::new("/r"), Some("x"));
        assert_eq!(r.line, "mon-ia --model \"${STENO_CMD_MODEL}\" --input \"${STENO_CMD_PROMPT_FILE}\"");
        assert!(r.env.contains(&("STENO_CMD_MODEL", "x".into())) && r.env.contains(&("STENO_CMD_PROMPT_FILE", "/tmp/p.md".into())));
    }

    /// Arguments the program receives for `template`, run by `sh -c` as `run` does (the program
    /// is replaced by `printf`, so its name comes first).
    fn shell_args(template: &str, prompt_file: &str, run_dir: &str, model: Option<&str>, effort: Option<&str>) -> Vec<String> {
        let r = render_full(&format!("printf '%s\\0' {template}"), Path::new(prompt_file), Path::new(run_dir), model, effort);
        let out = std::process::Command::new("sh").arg("-c").arg(&r.line).envs(r.env.iter().map(|(k, v)| (k, v))).output().unwrap();
        assert!(out.status.success(), "{template}: {}", String::from_utf8_lossy(&out.stderr));
        let mut args: Vec<String> = String::from_utf8(out.stdout).unwrap().split('\0').map(String::from).collect();
        args.pop();
        args
    }

    /// `"{prompt_file}"` is the usual shell-safe way to write a path: it must reach the program
    /// as the bare path, like the unquoted and single-quoted forms.
    #[test]
    fn quoted_placeholders_reach_the_program_unchanged() {
        let pf = "/tmp/Mon dossier/l'équipe $HOME `id` \\ \"x\"/prompt-1.md";
        for template in [
            "ia --in {prompt_file}",
            "ia --in \"{prompt_file}\"",
            "ia --in '{prompt_file}'",
            "ia --in \"$(printf %s {prompt_file})\"",
            "ia --in \"$(printf %s \"{prompt_file}\")\"",
        ] {
            assert_eq!(shell_args(template, pf, "/r", None, None), ["ia", "--in", pf].map(String::from), "{template}");
        }
        assert_eq!(shell_args("ia --in=\"{prompt_file}\"", pf, "/r", None, None)[1], format!("--in={pf}"));
        assert_eq!(
            shell_args("ia \"-m {model}\" '{effort}' \"{run_dir}/x\"", "/p", "/r d", Some("m-1"), Some("high")),
            ["ia", "-m m-1", "high", "/r d/x"].map(String::from)
        );
    }

    /// Templates written before quoted placeholders worked keep giving the same arguments.
    #[test]
    fn unquoted_placeholders_keep_their_meaning() {
        assert_eq!(
            shell_args("ia --model {model} --effort={effort} {prompt_file} {run_dir}", "/p q.md", "/r", Some("x"), None),
            ["ia", "--model", "x", "--effort=", "/p q.md", "/r"].map(String::from)
        );
        assert_eq!(shell_args("ia '{model}'x", "/p", "/r", Some("m"), None), ["ia", "mx"].map(String::from));
    }

    /// A value is never read as shell code, whatever quotes surround its placeholder.
    #[test]
    fn values_never_become_shell_code() {
        let d = tempfile::tempdir().unwrap();
        let marker = d.path().join("pwned");
        let m = marker.display();
        for value in [format!("'; touch '{m}'; '"), format!("\"; touch \"{m}\"; \""), format!("$(touch '{m}')"), format!("`touch '{m}'`")] {
            for template in ["ia {run_dir}", "ia \"{run_dir}\"", "ia '{run_dir}'", "ia \"$(printf %s {run_dir})\""] {
                assert_eq!(shell_args(template, "/p", &value, None, None), ["ia".to_string(), value.clone()], "{template} {value}");
                assert!(!marker.exists(), "{template} ran {value}");
            }
        }
    }

    /// Windows has no `sh`: the custom command is reported unavailable, in both languages.
    #[tokio::test]
    async fn the_custom_command_is_off_on_windows_only() {
        let det = Custom::new("sh -c true").detect().await;
        assert_eq!(det.installed, !cfg!(windows), "{det:?}");
        assert_eq!(det.error.as_deref() == Some(UNAVAILABLE_ON_WINDOWS), cfg!(windows), "{det:?}");
        let en = crate::i18n_messages::localize("en", UNAVAILABLE_ON_WINDOWS);
        assert!(en.starts_with("the custom command is not available on Windows"), "{en}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn program_after_assignments_and_quotes_is_detected() {
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("Mon IA").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let ai = bin.join("ia");
        std::fs::write(&ai, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&ai, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let quoted = format!("\"{}\" --in {{prompt_file}}", ai.display());
        let escaped = format!("{} --in {{prompt_file}}", ai.display().to_string().replace(' ', "\\ "));
        for template in [
            "A=1 sh -c true",
            "OLLAMA_HOST=127.0.0.1 B_2='x y' sh -c true",
            "exec sh -c true",
            "env A=1 sh -c true",
            "env -i -u HOME A=1 sh",
            "'sh' -c true",
            quoted.as_str(),
            escaped.as_str(),
        ] {
            let det = Custom::new(template).detect().await;
            assert!(det.installed, "{template}: {:?}", det.error);
        }
        let det = Custom::new(&quoted).detect().await;
        assert_eq!(det.path.as_deref(), Some(ai.display().to_string().as_str()));
    }

    #[tokio::test]
    async fn missing_program_is_named_without_its_assignments() {
        let det = Custom::new("A=1 programme-absent-xyz --in {prompt_file}").detect().await;
        assert!(!det.installed);
        assert_eq!(det.error.as_deref(), Some("« programme-absent-xyz » introuvable"));
        let det = Custom::new("A=1").detect().await;
        assert!(!det.installed);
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
        let c = command(&render("mon-ia", Path::new("/p"), Path::new("/r"), None), &req);
        assert_eq!(c.as_std().get_envs().filter(|(_, v)| v.is_none()).count(), 0, "no variable removed");
    }

    /// The custom command's output cannot be read: a failure mentioning a quota stays a failure.
    #[test]
    fn failure_stays_generic() {
        let out = process::ProcOutput { code: Some(1), stderr_tail: "429 Too Many Requests".into(), ..Default::default() };
        assert!(matches!(out.generic_failure("La commande personnalisée"), AgentError::Exited { code: Some(1), .. }));
    }
}
