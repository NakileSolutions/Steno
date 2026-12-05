//! Skill « Sténo » pour l'agent de l'utilisateur, hors de l'app : `agent/skills/steno/SKILL.md`
//! copié dans les dossiers de skills des CLI, et serveur MCP `steno mcp` (lecture seule)
//! déclaré dans leur configuration. Rien n'est installé sans une action de l'utilisateur
//! (`steno skill install` ou bouton des réglages).

use crate::inbound::text::single_line;
use anyhow::{Result, bail};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Contenu du skill (intégré au binaire).
pub(crate) const SKILL_MD: &str = include_str!("../../../../agent/skills/steno/SKILL.md");
/// Nom du skill et du serveur MCP.
pub(crate) const NAME: &str = "steno";
/// Largest agent settings file read to find the `steno` server (Gemini CLI's `settings.json`).
const SETTINGS_MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Finds a program (`paths::resolve_program`; fake CLIs in tests).
type Resolve<'a> = dyn Fn(&str) -> Option<PathBuf> + Sync + 'a;

/// Un dossier de skills et l'état du skill Sténo dedans.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SkillTarget {
    /// Agents qui lisent ce dossier.
    pub agents: String,
    pub path: String,
    /// `missing`, `current` ou `outdated`.
    pub state: String,
}

/// Déclaration du serveur MCP `steno` dans un CLI d'agent.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct McpTarget {
    pub agent: String,
    /// Declared, and it runs the current CLI's `steno mcp`.
    pub registered: bool,
    /// Why the last attempt to declare it failed (what the agent's CLI answered), if it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The command the agent runs for `steno` when it is not the current CLI's `steno mcp` (a
    /// former install, a deleted binary): `registered` is then false and `install` replaces it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct SkillStatus {
    pub targets: Vec<SkillTarget>,
    pub mcp: Vec<McpTarget>,
    /// Agents present on the computer whose CLI cannot declare the server without asking
    /// questions (OpenCode): the user adds `<cli> mcp` to their configuration by hand.
    pub manual: Vec<String>,
    /// CLI `steno` utilisée par le serveur MCP (`None` : introuvable).
    pub cli: Option<String>,
}

/// Dossiers de skills des agents présents sur la machine : `~/.claude/skills` (Claude Code) et
/// `~/.agents/skills` (dossier commun lu par Codex et d'autres CLI).
pub(crate) fn skill_dirs(home: &Path) -> Vec<(&'static str, PathBuf)> {
    let mut out = vec![];
    if home.join(".claude").is_dir() {
        out.push(("Claude Code", home.join(".claude").join("skills").join(NAME)));
    }
    if [".agents", ".codex", ".gemini", ".config/opencode"].iter().any(|d| home.join(d).is_dir()) {
        out.push(("Codex, Gemini CLI, OpenCode…", home.join(".agents").join("skills").join(NAME)));
    }
    out
}

fn target_state(dir: &Path) -> &'static str {
    match std::fs::read_to_string(dir.join("SKILL.md")) {
        Ok(s) if s == SKILL_MD => "current",
        Ok(_) => "outdated",
        Err(_) => "missing",
    }
}

/// CLI `steno` installée par `make install` (`~/.local/bin/steno`), sinon celle du PATH.
pub(crate) fn steno_cli(home: &Path) -> Option<PathBuf> {
    let local = home.join(".local").join("bin").join("steno");
    if local.is_file() {
        return Some(local);
    }
    crate::paths::resolve_program("steno").ok()
}

/// How Sténo finds the command an agent runs for the `steno` server.
enum Lookup {
    /// `<cli> mcp get steno`: `Command: …` and `Args: …` (Claude Code), `command: …` and
    /// `args: …` (Codex).
    McpGet,
    /// No `mcp get`: `mcpServers.steno.command` and `args` in this settings file (Gemini CLI's
    /// user settings, the scope Sténo declares it in).
    Settings(PathBuf),
}

/// An agent CLI that declares MCP servers from the command line, without asking questions.
struct McpCli {
    agent: &'static str,
    bin: &'static str,
    add: Vec<String>,
    remove: Vec<&'static str>,
    lookup: Lookup,
}

/// CLI d'agent qui savent déclarer un serveur MCP (`docs/adapters.md`).
fn mcp_clis(home: &Path, cli: &Path) -> Vec<McpCli> {
    let exe = cli.display().to_string();
    let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    vec![
        McpCli {
            agent: "Claude Code",
            bin: "claude",
            add: args(&["mcp", "add", "--scope", "user", NAME, "--", &exe, "mcp"]),
            // Without `--scope`, from whichever scope holds it.
            remove: vec!["mcp", "remove", NAME],
            lookup: Lookup::McpGet,
        },
        McpCli {
            agent: "Codex",
            bin: "codex",
            add: args(&["mcp", "add", NAME, "--", &exe, "mcp"]),
            remove: vec!["mcp", "remove", NAME],
            lookup: Lookup::McpGet,
        },
        McpCli {
            agent: "Gemini CLI",
            bin: "gemini",
            add: args(&["mcp", "add", "--scope", "user", NAME, &exe, "mcp"]),
            remove: vec!["mcp", "remove", "--scope", "user", NAME],
            lookup: Lookup::Settings(home.join(".gemini").join("settings.json")),
        },
    ]
}

/// Agents present whose `steno` server is added by hand: OpenCode, whose `mcp add` has changed
/// form between versions (scope, configuration format) and asks questions in older ones.
fn manual_agents(home: &Path, resolve: &Resolve<'_>) -> Vec<String> {
    let mut out = vec![];
    if home.join(".config").join("opencode").is_dir() || resolve("opencode").is_some() {
        out.push("OpenCode".to_string());
    }
    out
}

/// Where an agent's `steno` server stands.
#[derive(Debug, PartialEq)]
enum Registration {
    Missing,
    /// It runs the current CLI's `steno mcp`, or its command cannot be read (left as it is).
    Current,
    /// It runs something else: the command line, to show.
    Stale(String),
}

/// The command line in an `mcp get` output (Claude Code, Codex), if there is one.
fn command_from_get(out: &str) -> Option<Vec<String>> {
    let field = |key: &str| {
        out.lines().find_map(|l| {
            let (k, v) = l.trim().split_once(':')?;
            k.eq_ignore_ascii_case(key).then(|| v.trim().to_string())
        })
    };
    let mut argv = vec![field("command").filter(|c| !c.is_empty())?];
    argv.extend(field("args").unwrap_or_default().split_whitespace().filter(|a| *a != "-").map(String::from));
    Some(argv)
}

/// The command line of `mcpServers.steno` in a Gemini CLI settings file: `None` when the file,
/// the entry or its command is missing, or the file is not JSON.
fn command_from_settings(file: &Path) -> Option<Option<Vec<String>>> {
    let bytes = crate::inbound::bytes::read_bounded_file(file, SETTINGS_MAX_BYTES).ok()?;
    let json: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let server = json.get("mcpServers")?.get(NAME)?;
    let Some(command) = server.get("command").and_then(|c| c.as_str()) else {
        return Some(None);
    };
    let mut argv = vec![single_line(command, 4096)];
    let args = server.get("args").and_then(|a| a.as_array()).map(Vec::as_slice).unwrap_or_default();
    argv.extend(args.iter().take(100).map(|a| single_line(a.as_str().unwrap_or_default(), 4096)));
    Some(Some(argv))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Whether a registered command line is the current CLI's `steno mcp` (the same file, through a
/// link or the PATH); without a current CLI, whether its program still exists.
fn judge(argv: &[String], cli: Option<&Path>, resolve: &Resolve<'_>) -> Registration {
    let program = argv.first().and_then(|c| if Path::new(c).is_absolute() { Some(PathBuf::from(c)) } else { resolve(c) });
    let same = match (program, cli) {
        (Some(p), Some(cli)) => same_file(&p, cli),
        (Some(p), None) => p.is_file(),
        (None, _) => false,
    };
    if same && argv.get(1..) == Some(&["mcp".to_string()][..]) { Registration::Current } else { Registration::Stale(argv.join(" ")) }
}

async fn registration(c: &McpCli, bin: &Path, cli: Option<&Path>, resolve: &Resolve<'_>) -> Registration {
    let argv = match &c.lookup {
        Lookup::McpGet => match run(bin, &["mcp", "get", NAME]).await {
            Err(_) => return Registration::Missing,
            Ok(out) => command_from_get(&out),
        },
        Lookup::Settings(file) => match command_from_settings(file) {
            None => return Registration::Missing,
            Some(argv) => argv,
        },
    };
    match argv {
        Some(argv) => judge(&argv, cli, resolve),
        None => Registration::Current,
    }
}

/// Runs an agent CLI: its output, or `Err` with what it said (last line of its error output,
/// else of its output, on a single line of at most 300 characters), or why it could not run.
/// Its output is read as an agent's (`process::run_streaming`: bounded, the process group killed
/// at the end).
async fn run(bin: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = crate::paths::async_command(bin);
    cmd.args(args);
    let out = super::process::run_streaming(cmd, None, Duration::from_secs(30), CancellationToken::new(), |_| {}).await;
    match out {
        Err(e) => Err(single_line(&format!("{e:#}"), 300)),
        Ok(o) if o.timed_out => Err("pas de réponse après 30 s".into()),
        Ok(o) if o.success() => Ok(o.stdout),
        Ok(o) => {
            let last = |s: &str| s.lines().map(|l| single_line(l, 300)).rfind(|l| !l.is_empty());
            Err(last(&o.stderr_tail).or_else(|| last(&o.stdout)).unwrap_or_else(|| format!("code de sortie {}", o.code.unwrap_or(-1))))
        }
    }
}

fn resolve_program(bin: &str) -> Option<PathBuf> {
    crate::paths::resolve_program(bin).ok()
}

/// État du skill et du serveur MCP.
pub async fn status() -> SkillStatus {
    let home = dirs::home_dir().unwrap_or_default();
    let cli = steno_cli(&home);
    status_in(&home, cli.as_deref(), &resolve_program).await
}

async fn status_in(home: &Path, cli: Option<&Path>, resolve: &Resolve<'_>) -> SkillStatus {
    let targets = skill_dirs(home)
        .into_iter()
        .map(|(agents, dir)| SkillTarget { agents: agents.into(), state: target_state(&dir).into(), path: dir.display().to_string() })
        .collect();
    let mut mcp = vec![];
    for c in mcp_clis(home, cli.unwrap_or(Path::new("steno"))) {
        if let Some(path) = resolve(c.bin) {
            let (registered, stale) = match registration(&c, &path, cli, resolve).await {
                Registration::Current => (true, None),
                Registration::Missing => (false, None),
                Registration::Stale(cmd) => (false, Some(single_line(&cmd, 300))),
            };
            mcp.push(McpTarget { agent: c.agent.into(), registered, error: None, stale });
        }
    }
    let manual = manual_agents(home, resolve);
    SkillStatus { targets, mcp, manual, cli: cli.map(|c| c.display().to_string()) }
}

/// Copie le skill dans les dossiers des agents présents et déclare le serveur MCP là où il
/// manque, or replaces it where it runs another command. Relancer met le skill à jour.
pub async fn install() -> Result<SkillStatus> {
    let home = dirs::home_dir().unwrap_or_default();
    let Some(cli) = steno_cli(&home) else {
        bail!(
            "CLI « steno » introuvable : réinstallez Sténo (script d'installation, ou « make install » s'il est compilé depuis les sources)"
        );
    };
    install_in(&home, &cli, &resolve_program).await
}

async fn install_in(home: &Path, cli: &Path, resolve: &Resolve<'_>) -> Result<SkillStatus> {
    let dirs = skill_dirs(home);
    let clis: Vec<_> = mcp_clis(home, cli).into_iter().filter_map(|c| resolve(c.bin).map(|p| (c, p))).collect();
    if dirs.is_empty() && clis.is_empty() {
        bail!("aucun agent compatible trouvé (Claude Code, Codex…)");
    }
    for (_, dir) in &dirs {
        std::fs::create_dir_all(dir)?;
        std::fs::write(dir.join("SKILL.md"), SKILL_MD)?;
    }
    let mut errors: Vec<(&str, String)> = vec![];
    for (c, path) in clis {
        match registration(&c, &path, Some(cli), resolve).await {
            Registration::Current => continue,
            Registration::Missing => {}
            Registration::Stale(old) => {
                tracing::info!("{}: the MCP server {NAME} runs another command, replaced", c.agent);
                tracing::debug!("{}: former MCP command: {old}", c.agent);
                if let Err(e) = run(&path, &c.remove).await {
                    tracing::warn!("{}: cannot remove the former MCP server {NAME}: {e:?}", c.agent);
                    errors.push((c.agent, e));
                    continue;
                }
            }
        }
        let args: Vec<&str> = c.add.iter().map(String::as_str).collect();
        if let Err(e) = run(&path, &args).await {
            tracing::warn!("{}: cannot declare the MCP server {NAME}: {e:?}", c.agent);
            errors.push((c.agent, e));
        }
    }
    let mut st = status_in(home, Some(cli), resolve).await;
    // Shown next to the agent: the user sees why, instead of a bare « not declared ».
    for m in st.mcp.iter_mut().filter(|m| !m.registered) {
        m.error = errors.iter().find(|(a, _)| *a == m.agent).map(|(_, e)| e.clone());
    }
    Ok(st)
}

/// Undoes [`install`]: removes the skill from both skills folders (the `SKILL.md` Sténo wrote,
/// then its folder if nothing else is in it) and the `steno` MCP server from the agent CLIs that
/// declare it, whatever command it runs. For uninstalling Sténo: otherwise each agent session
/// keeps starting a server whose binary may be gone. OpenCode's server, added by hand, is left
/// for the user to remove (`manual`).
pub async fn uninstall() -> Result<SkillStatus> {
    let home = dirs::home_dir().unwrap_or_default();
    let cli = steno_cli(&home);
    uninstall_in(&home, cli.as_deref(), &resolve_program).await
}

async fn uninstall_in(home: &Path, cli: Option<&Path>, resolve: &Resolve<'_>) -> Result<SkillStatus> {
    // Both folders, even when the agent that reads one is gone since.
    for dir in [home.join(".claude").join("skills").join(NAME), home.join(".agents").join("skills").join(NAME)] {
        match std::fs::remove_file(dir.join("SKILL.md")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        // Only when empty: a file the user put there stays.
        let _ = std::fs::remove_dir(&dir);
    }
    let mut errors: Vec<(&str, String)> = vec![];
    for c in mcp_clis(home, cli.unwrap_or(Path::new("steno"))) {
        let Some(path) = resolve(c.bin) else { continue };
        if registration(&c, &path, cli, resolve).await == Registration::Missing {
            continue;
        }
        if let Err(e) = run(&path, &c.remove).await {
            tracing::warn!("{}: cannot remove the MCP server {NAME}: {e:?}", c.agent);
            errors.push((c.agent, e));
        }
    }
    let mut st = status_in(home, cli, resolve).await;
    for m in &mut st.mcp {
        m.error = errors.iter().find(|(a, _)| *a == m.agent).map(|(_, e)| e.clone());
    }
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_valide() {
        let fm = SKILL_MD.strip_prefix("---\n").and_then(|s| s.split_once("\n---\n")).map(|(f, _)| f).unwrap();
        assert!(fm.lines().any(|l| l == "name: steno"));
        assert!(fm.lines().any(|l| l.starts_with("description: ") && l.len() < 1100));
        // Chaque outil cité existe dans le serveur MCP.
        for tool in
            ["search_meetings", "get_meeting", "get_report", "get_transcript", "list_decisions", "list_actions", "list_report_templates"]
        {
            assert!(SKILL_MD.contains(tool), "{tool}");
        }
        // Installed on macOS and Linux alike, for meetings in any call app.
        for platform in ["Teams", "Zoom", "Mac", "Linux"] {
            assert!(!SKILL_MD.contains(platform), "{platform}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cli_error_is_reported() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            let p = d.path().join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        let fails = script("fails", "echo 'starting…'; echo 'error: unknown command \"mcp\"' >&2; echo >&2; exit 2");
        assert_eq!(run(&fails, &["mcp", "add"]).await, Err("error: unknown command \"mcp\"".into()));
        let quiet = script("quiet", "exit 3");
        assert_eq!(run(&quiet, &[]).await, Err("code de sortie 3".into()));
        let ok = script("ok", "echo ok");
        assert_eq!(run(&ok, &[]).await, Ok("ok\n".to_string()));
        assert!(run(&d.path().join("absent"), &[]).await.is_err());
    }

    #[test]
    fn registered_command_is_read_from_mcp_get() {
        let claude = "steno:\n  Scope: User config (available in all your projects)\n  Status: ✗ Failed to connect\n  Type: stdio\n  Command: /old/bin/steno\n  Args: mcp\n  Environment:\n\nTo remove this server, run: claude mcp remove \"steno\" -s user\n";
        assert_eq!(command_from_get(claude), Some(vec!["/old/bin/steno".to_string(), "mcp".into()]));
        let codex = "steno\n  enabled: true\n  transport: stdio\n  command: /usr/bin/steno\n  args: mcp\n  cwd: -\n  env: -\n  remove: codex mcp remove steno\n";
        assert_eq!(command_from_get(codex), Some(vec!["/usr/bin/steno".to_string(), "mcp".into()]));
        // No command (remote server, unknown format): nothing to compare.
        assert_eq!(command_from_get("steno:\n  Type: http\n  URL: http://127.0.0.1:9/mcp\n"), None);
    }

    #[cfg(unix)]
    #[test]
    fn registration_is_judged_against_the_current_cli() {
        let d = tempfile::tempdir().unwrap();
        let cli = d.path().join("steno");
        std::fs::write(&cli, "").unwrap();
        let link = d.path().join("steno-link");
        std::os::unix::fs::symlink(&cli, &link).unwrap();
        let none = |_: &str| None;
        let argv = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let exe = cli.display().to_string();
        assert_eq!(judge(&argv(&[&exe, "mcp"]), Some(&cli), &none), Registration::Current);
        // The same file through a symbolic link, or found in the PATH.
        assert_eq!(judge(&argv(&[&link.display().to_string(), "mcp"]), Some(&cli), &none), Registration::Current);
        let found = |b: &str| (b == "steno").then(|| link.clone());
        assert_eq!(judge(&argv(&["steno", "mcp"]), Some(&cli), &found), Registration::Current);
        // Another binary (a former install), a deleted one, other arguments.
        let old = d.path().join("old").join("steno").display().to_string();
        assert_eq!(judge(&argv(&[&old, "mcp"]), Some(&cli), &none), Registration::Stale(format!("{old} mcp")));
        assert_eq!(judge(&argv(&["steno", "mcp"]), Some(&cli), &none), Registration::Stale("steno mcp".into()));
        assert_eq!(judge(&argv(&[&exe, "serve"]), Some(&cli), &none), Registration::Stale(format!("{exe} serve")));
        // No current CLI: only a command that no longer exists is stale.
        assert_eq!(judge(&argv(&[&exe, "mcp"]), None, &none), Registration::Current);
        assert_eq!(judge(&argv(&[&old, "mcp"]), None, &none), Registration::Stale(format!("{old} mcp")));
    }

    /// Fake agent CLIs in `bin/` that log their arguments to `log` and keep their `steno`
    /// registration like the real ones: Claude Code in a state file read by `mcp get`, Gemini
    /// CLI in `<home>/.gemini/settings.json`.
    #[cfg(unix)]
    struct FakeAgents {
        _dir: tempfile::TempDir,
        home: PathBuf,
        bin: PathBuf,
        log: PathBuf,
        cli: PathBuf,
    }

    #[cfg(unix)]
    impl FakeAgents {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let (home, bin) = (dir.path().join("home"), dir.path().join("bin"));
            std::fs::create_dir_all(&home).unwrap();
            std::fs::create_dir_all(&bin).unwrap();
            let cli = bin.join("steno");
            std::fs::write(&cli, "").unwrap();
            let log = dir.path().join("calls.log");
            Self { home, bin, log, cli, _dir: dir }
        }

        fn script(&self, name: &str, body: &str) {
            use std::os::unix::fs::PermissionsExt;
            let p = self.bin.join(name);
            std::fs::write(&p, format!("#!/bin/sh\necho \"{name} $*\" >> '{}'\n{body}\n", self.log.display())).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        fn claude(&self, registered: Option<&str>) {
            std::fs::create_dir_all(self.home.join(".claude")).unwrap();
            let state = self.bin.join("claude.state");
            if let Some(cmd) = registered {
                std::fs::write(&state, format!("{cmd}\nmcp\n")).unwrap();
            }
            let s = state.display();
            self.script(
                "claude",
                &format!(
                    r#"case "$1 $2" in
"mcp get") [ -f '{s}' ] || {{ echo 'No MCP server found with name: steno' >&2; exit 1; }}
  printf 'steno:\n  Scope: User config\n  Type: stdio\n  Command: %s\n  Args: %s\n' "$(sed -n 1p '{s}')" "$(sed -n 2p '{s}')" ;;
"mcp remove") rm '{s}' ;;
"mcp add") [ -f '{s}' ] && {{ echo 'MCP server steno already exists in user config' >&2; exit 1; }}
  printf '%s\n%s\n' "$7" "$8" > '{s}' ;;
esac"#
                ),
            );
        }

        fn gemini(&self, registered: Option<&str>) {
            let settings = self.home.join(".gemini").join("settings.json");
            std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
            if let Some(cmd) = registered {
                let json = serde_json::json!({"theme": "x", "mcpServers": {"steno": {"command": cmd, "args": ["mcp"]}}});
                std::fs::write(&settings, json.to_string()).unwrap();
            }
            let s = settings.display();
            self.script(
                "gemini",
                &format!(
                    r#"case "$1 $2" in
"mcp remove") echo '{{}}' > '{s}' ;;
"mcp add") printf '{{"mcpServers":{{"steno":{{"command":"%s","args":["%s"]}}}}}}' "$6" "$7" > '{s}' ;;
esac"#
                ),
            );
        }

        fn resolve(&self) -> impl Fn(&str) -> Option<PathBuf> + '_ {
            |b: &str| Some(self.bin.join(b)).filter(|p| p.is_file())
        }

        fn calls(&self) -> Vec<String> {
            std::fs::read_to_string(&self.log).unwrap_or_default().lines().map(String::from).collect()
        }

        fn exe(&self) -> String {
            self.cli.display().to_string()
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stale_claude_registration_is_replaced() {
        let f = FakeAgents::new();
        f.claude(Some("/old/bin/steno"));
        let st = status_in(&f.home, Some(&f.cli), &f.resolve()).await;
        assert_eq!(st.mcp.len(), 1);
        assert!(!st.mcp[0].registered);
        assert_eq!(st.mcp[0].stale.as_deref(), Some("/old/bin/steno mcp"));

        let st = install_in(&f.home, &f.cli, &f.resolve()).await.unwrap();
        let exe = f.exe();
        let calls = f.calls();
        assert!(calls.contains(&"claude mcp remove steno".to_string()), "{calls:?}");
        assert!(calls.contains(&format!("claude mcp add --scope user steno -- {exe} mcp")), "{calls:?}");
        assert_eq!(st.mcp[0], McpTarget { agent: "Claude Code".into(), registered: true, error: None, stale: None });
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn current_registration_is_left_alone() {
        let f = FakeAgents::new();
        f.claude(Some(&f.exe()));
        f.gemini(Some(&f.exe()));
        let st = install_in(&f.home, &f.cli, &f.resolve()).await.unwrap();
        assert!(st.mcp.iter().all(|m| m.registered && m.stale.is_none()), "{:?}", st.mcp);
        assert!(f.calls().iter().all(|c| !c.contains(" add") && !c.contains(" remove")), "{:?}", f.calls());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn gemini_cli_gets_the_mcp_server() {
        let f = FakeAgents::new();
        f.gemini(None);
        let st = status_in(&f.home, Some(&f.cli), &f.resolve()).await;
        assert_eq!(st.mcp, vec![McpTarget { agent: "Gemini CLI".into(), registered: false, error: None, stale: None }]);
        let st = install_in(&f.home, &f.cli, &f.resolve()).await.unwrap();
        let exe = f.exe();
        assert_eq!(f.calls(), vec![format!("gemini mcp add --scope user steno {exe} mcp")]);
        assert!(st.mcp[0].registered, "{:?}", st.mcp);
        assert_eq!(st.targets.len(), 1);
        assert_eq!(target_state(Path::new(&st.targets[0].path)), "current");

        // A former install: removed from the user settings, then added again.
        std::fs::write(
            f.home.join(".gemini/settings.json"),
            serde_json::json!({"mcpServers": {"steno": {"command": "/old/steno", "args": ["mcp"]}}}).to_string(),
        )
        .unwrap();
        let st = status_in(&f.home, Some(&f.cli), &f.resolve()).await;
        assert_eq!(st.mcp[0].stale.as_deref(), Some("/old/steno mcp"));
        install_in(&f.home, &f.cli, &f.resolve()).await.unwrap();
        assert_eq!(
            f.calls()[1..],
            ["gemini mcp remove --scope user steno".to_string(), format!("gemini mcp add --scope user steno {exe} mcp")]
        );
    }

    /// `steno skill uninstall` removes what `install` added, and a former install's server too,
    /// but leaves a file the user put in the skill's folder.
    #[cfg(unix)]
    #[tokio::test]
    async fn uninstall_removes_the_skill_and_the_mcp_servers() {
        let f = FakeAgents::new();
        f.claude(None);
        f.gemini(Some("/old/steno"));
        install_in(&f.home, &f.cli, &f.resolve()).await.unwrap();
        let claude_dir = f.home.join(".claude/skills/steno");
        let agents_dir = f.home.join(".agents/skills/steno");
        assert!(claude_dir.join("SKILL.md").is_file() && agents_dir.join("SKILL.md").is_file());
        std::fs::write(agents_dir.join("notes.md"), "mine").unwrap();
        let before = f.calls().len();

        let st = uninstall_in(&f.home, Some(&f.cli), &f.resolve()).await.unwrap();
        let removes: Vec<String> = f.calls()[before..].iter().filter(|c| c.contains(" remove")).cloned().collect();
        assert_eq!(removes, ["claude mcp remove steno", "gemini mcp remove --scope user steno"]);
        assert!(st.mcp.iter().all(|m| !m.registered && m.stale.is_none() && m.error.is_none()), "{:?}", st.mcp);
        assert!(st.targets.iter().all(|t| t.state == "missing"), "{:?}", st.targets);
        assert!(!claude_dir.exists(), "the skill's folder goes with it");
        assert!(!agents_dir.join("SKILL.md").exists() && agents_dir.join("notes.md").is_file(), "the user's file stays");

        // Nothing left to remove: no agent CLI is asked to remove anything.
        let before = f.calls().len();
        uninstall_in(&f.home, Some(&f.cli), &f.resolve()).await.unwrap();
        assert!(f.calls()[before..].iter().all(|c| !c.contains("remove")), "{:?}", f.calls());
    }

    #[test]
    fn opencode_mcp_server_is_added_by_hand() {
        let d = tempfile::tempdir().unwrap();
        assert!(manual_agents(d.path(), &|_| None).is_empty());
        std::fs::create_dir_all(d.path().join(".config/opencode")).unwrap();
        assert_eq!(manual_agents(d.path(), &|_| None), vec!["OpenCode".to_string()]);
    }

    #[test]
    fn dossiers_et_etat() {
        let d = tempfile::tempdir().unwrap();
        assert!(skill_dirs(d.path()).is_empty());
        std::fs::create_dir_all(d.path().join(".claude")).unwrap();
        std::fs::create_dir_all(d.path().join(".codex")).unwrap();
        let dirs = skill_dirs(d.path());
        assert_eq!(dirs.len(), 2);
        assert!(dirs[0].1.ends_with(".claude/skills/steno") && dirs[1].1.ends_with(".agents/skills/steno"));
        let dir = &dirs[0].1;
        assert_eq!(target_state(dir), "missing");
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "ancien").unwrap();
        assert_eq!(target_state(dir), "outdated");
        std::fs::write(dir.join("SKILL.md"), SKILL_MD).unwrap();
        assert_eq!(target_state(dir), "current");
    }
}
