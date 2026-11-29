//! Politique lecture seule commune (PLAN §5.4) et crochet de contrôle des outils.
//!
//! La politique est décrite dans `agent/policy.toml` (intégré au binaire ; un fichier
//! `policy.toml` dans le dossier des données le remplace). Chaque adaptateur la traduit
//! dans le mécanisme de son CLI ; quand le CLI sait appeler un crochet avant chaque outil,
//! ce crochet est `<exécutable steno> policy-hook <fichier de politique>` (voir `hook_main`).

mod hook;
mod paths;
mod patterns;
mod shell;
#[cfg(test)]
mod tests;

pub use hook::hook_entry;
use patterns::word_hits;
pub(crate) use patterns::{exclude_match, glob_match, in_skill_dir, mcp_server_id, tool_words};

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

const DEFAULT_POLICY: &str = include_str!("../../../../agent/policy.toml");

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub(crate) struct PolicyFile {
    pub writable_dirs: Vec<String>,
    pub allowed_commands: Vec<String>,
    pub pipe_commands: Vec<String>,
    pub denied_arguments: Vec<String>,
    pub builtin_read_tools: Vec<String>,
    pub denied_tool_patterns: Vec<String>,
    pub denied_tool_words: Vec<String>,
    pub allowed_tool_exceptions: Vec<String>,
}

impl PolicyFile {
    #[expect(clippy::expect_used, reason = "`DEFAULT_POLICY` is compiled in and parsed by the unit tests")]
    pub(crate) fn builtin() -> PolicyFile {
        toml::from_str(DEFAULT_POLICY).expect("agent/policy.toml invalide")
    }

    /// Politique de base : fichier utilisateur s'il existe et est valide, sinon intégrée.
    pub(crate) fn load() -> PolicyFile {
        let p = crate::paths::home().join("policy.toml");
        if let Ok(s) = std::fs::read_to_string(&p) {
            match toml::from_str::<PolicyFile>(&s) {
                Ok(f) => return f,
                Err(e) => tracing::warn!("policy.toml ignoré ({e})"),
            }
        }
        PolicyFile::builtin()
    }
}

/// Politique appliquée à une exécution d'agent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ReadOnlyPolicy {
    pub base: PolicyFile,
    /// Dossiers lisibles (dépôts cochés + dossier d'exécution).
    pub readable_dirs: Vec<PathBuf>,
    /// `false` : aucun outil (compte rendu, note, récap).
    pub tools_enabled: bool,
    /// Serveurs MCP autorisés pour cette exécution (noms tels que listés par l'agent).
    pub allowed_mcp_servers: Vec<String>,
    /// Nombre maximal d'appels d'outils (0 = illimité).
    pub max_tool_calls: u32,
    /// Fichier compteur d'appels (tenu par le crochet).
    pub counter_file: Option<PathBuf>,
    /// Skills de l'utilisateur autorisés : outil `Skill` et lecture des fichiers d'un skill
    /// ou d'un plugin (consignes et références, jamais d'écriture).
    #[serde(default)]
    pub allow_skills: bool,
    /// Patterns excluded from the repositories (`Repo.exclude_globs`): a filter on direct file reads
    /// (path read, file named in a command, file name pattern).
    #[serde(default)]
    pub exclude_globs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Decision {
    Allow,
    Deny(String),
}

impl ReadOnlyPolicy {
    /// Politique sans aucun outil.
    pub(crate) fn no_tools() -> ReadOnlyPolicy {
        ReadOnlyPolicy {
            base: PolicyFile::load(),
            readable_dirs: vec![],
            tools_enabled: false,
            allowed_mcp_servers: vec![],
            max_tool_calls: 0,
            counter_file: None,
            allow_skills: false,
            exclude_globs: vec![],
        }
    }

    /// Raison du refus d'un outil MCP (nom de l'outil sans le préfixe du serveur), ou `None`.
    pub(crate) fn mcp_tool_denied(&self, tool: &str) -> Option<String> {
        for p in &self.base.denied_tool_patterns {
            if glob_match(p, tool) {
                return Some(format!("outil d'écriture interdit (motif {p})"));
            }
        }
        if self.base.allowed_tool_exceptions.iter().any(|p| glob_match(p, tool)) {
            return None;
        }
        let words = tool_words(tool);
        for d in &self.base.denied_tool_words {
            if words.iter().any(|w| word_hits(w, &d.to_lowercase())) {
                return Some(format!("outil d'écriture interdit (mot « {d} »)"));
            }
        }
        None
    }

    /// Décision pour un appel d'outil (`tool_name` au format de l'agent, `input` JSON).
    pub(crate) fn decide(&self, tool_name: &str, input: &serde_json::Value, cwd: &Path) -> Decision {
        if !self.tools_enabled {
            return Decision::Deny("aucun outil n'est autorisé pour cette tâche".into());
        }
        if let Some(rest) = tool_name.strip_prefix("mcp__") {
            let (server, tool) = rest.split_once("__").unwrap_or((rest, ""));
            if server.is_empty() || !self.allowed_mcp_servers.iter().any(|s| mcp_server_id(s) == server) {
                return Decision::Deny(format!("connecteur « {server} » non activé dans Sténo"));
            }
            if let Some(r) = self.mcp_tool_denied(tool) {
                return Decision::Deny(r);
            }
            return Decision::Allow;
        }
        let verdict = |r: Result<(), String>| match r {
            Ok(()) => Decision::Allow,
            Err(e) => Decision::Deny(e),
        };
        match tool_name {
            "Bash" => match input.get("command").and_then(|v| v.as_str()) {
                Some(c) => verdict(self.check_command(c, cwd)),
                None => Decision::Deny("commande absente".into()),
            },
            t if self.base.builtin_read_tools.iter().any(|b| b == t) => verdict(self.check_read_tool(t, input, cwd)),
            // Charger un skill ne fait que lire ses consignes ; ce qu'il fait ensuite passe
            // par les mêmes contrôles que le reste.
            "Skill" if self.allow_skills => Decision::Allow,
            other => Decision::Deny(format!("outil « {other} » non autorisé (lecture seule)")),
        }
    }
    pub(crate) fn write_to(&self, path: &Path) -> std::io::Result<()> {
        crate::paths::write_private(path, &serde_json::to_vec_pretty(self).unwrap_or_default())
    }

    pub(crate) fn read_from(path: &Path) -> anyhow::Result<ReadOnlyPolicy> {
        Ok(serde_json::from_slice(&std::fs::read(path)?)?)
    }
}
