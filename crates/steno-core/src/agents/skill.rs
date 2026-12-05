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
    pub registered: bool,
    /// Why the last attempt to declare it failed (what the agent's CLI answered), if it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct SkillStatus {
    pub targets: Vec<SkillTarget>,
    pub mcp: Vec<McpTarget>,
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

/// CLI d'agent qui savent déclarer un serveur MCP : (nom affiché, binaire, arguments d'ajout).
fn mcp_clis(cli: &Path) -> Vec<(&'static str, &'static str, Vec<String>)> {
    let exe = cli.display().to_string();
    vec![
        (
            "Claude Code",
            "claude",
            vec!["mcp".into(), "add".into(), "--scope".into(), "user".into(), NAME.into(), "--".into(), exe.clone(), "mcp".into()],
        ),
        ("Codex", "codex", vec!["mcp".into(), "add".into(), NAME.into(), "--".into(), exe, "mcp".into()]),
    ]
}

async fn run_ok(bin: &Path, args: &[&str]) -> bool {
    run(bin, args).await.is_ok()
}

/// Runs an agent CLI: `Err` with what it said (last line of its error output, else of its
/// output, on a single line of at most 300 characters), or why it could not run. Its output is
/// read as an agent's (`process::run_streaming`: bounded, the process group killed at the end).
async fn run(bin: &Path, args: &[&str]) -> Result<(), String> {
    let mut cmd = crate::paths::async_command(bin);
    cmd.args(args);
    let out = super::process::run_streaming(cmd, None, Duration::from_secs(30), CancellationToken::new(), |_| {}).await;
    match out {
        Err(e) => Err(single_line(&format!("{e:#}"), 300)),
        Ok(o) if o.timed_out => Err("pas de réponse après 30 s".into()),
        Ok(o) if o.success() => Ok(()),
        Ok(o) => {
            let last = |s: &str| s.lines().map(|l| single_line(l, 300)).rfind(|l| !l.is_empty());
            Err(last(&o.stderr_tail).or_else(|| last(&o.stdout)).unwrap_or_else(|| format!("code de sortie {}", o.code.unwrap_or(-1))))
        }
    }
}

/// État du skill et du serveur MCP.
pub async fn status() -> SkillStatus {
    let home = dirs::home_dir().unwrap_or_default();
    let cli = steno_cli(&home);
    let targets = skill_dirs(&home)
        .into_iter()
        .map(|(agents, dir)| SkillTarget { agents: agents.into(), state: target_state(&dir).into(), path: dir.display().to_string() })
        .collect();
    let mut mcp = vec![];
    for (agent, bin, _) in mcp_clis(cli.as_deref().unwrap_or(Path::new("steno"))) {
        if let Ok(path) = crate::paths::resolve_program(bin) {
            mcp.push(McpTarget { agent: agent.into(), registered: run_ok(&path, &["mcp", "get", NAME]).await, error: None });
        }
    }
    SkillStatus { targets, mcp, cli: cli.map(|c| c.display().to_string()) }
}

/// Copie le skill dans les dossiers des agents présents et déclare le serveur MCP là où il
/// manque. Relancer met le skill à jour.
pub async fn install() -> Result<SkillStatus> {
    let home = dirs::home_dir().unwrap_or_default();
    let Some(cli) = steno_cli(&home) else {
        bail!("CLI « steno » introuvable : installez Sténo avec « make install »");
    };
    let dirs = skill_dirs(&home);
    let clis: Vec<_> =
        mcp_clis(&cli).into_iter().filter_map(|(a, b, args)| crate::paths::resolve_program(b).ok().map(|p| (a, p, args))).collect();
    if dirs.is_empty() && clis.is_empty() {
        bail!("aucun agent compatible trouvé (Claude Code, Codex…)");
    }
    for (_, dir) in &dirs {
        std::fs::create_dir_all(dir)?;
        std::fs::write(dir.join("SKILL.md"), SKILL_MD)?;
    }
    let mut errors: Vec<(&str, String)> = vec![];
    for (agent, path, args) in clis {
        if run_ok(&path, &["mcp", "get", NAME]).await {
            continue;
        }
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        if let Err(e) = run(&path, &args).await {
            tracing::warn!("{agent}: cannot declare the MCP server {NAME}: {e:?}");
            errors.push((agent, e));
        }
    }
    let mut st = status().await;
    // Shown next to the agent: the user sees why, instead of a bare « not declared ».
    for m in st.mcp.iter_mut().filter(|m| !m.registered) {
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
        assert_eq!(run(&ok, &[]).await, Ok(()));
        assert!(run(&d.path().join("absent"), &[]).await.is_err());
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
