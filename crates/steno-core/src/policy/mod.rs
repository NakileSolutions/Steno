//! Politique lecture seule commune (PLAN §5.4) et crochet de contrôle des outils.
//!
//! La politique est décrite dans `agent/policy.toml` (intégré au binaire). A `policy.toml` in
//! the data folder adjusts it, within the limits of `PolicyFile::from_user_toml`. Chaque adaptateur la traduit
//! dans le mécanisme de son CLI ; quand le CLI sait appeler un crochet avant chaque outil,
//! ce crochet est `<exécutable steno> policy-hook <fichier de politique>` (voir `hook_main`).

mod hook;
mod paths;
mod patterns;
mod shell;
#[cfg(test)]
mod tests;
mod winpath;

pub use hook::hook_entry;
use patterns::word_hits;
pub(crate) use patterns::{exclude_match, glob_match, mcp_server_id, skill_dir, tool_words, user_skill_roots};

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

const DEFAULT_POLICY: &str = include_str!("../../../../agent/policy.toml");

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct PolicyFile {
    pub writable_dirs: Vec<String>,
    pub allowed_commands: Vec<String>,
    pub pipe_commands: Vec<String>,
    pub denied_arguments: Vec<String>,
    pub builtin_read_tools: Vec<String>,
    pub denied_tool_patterns: Vec<String>,
    pub denied_tool_words: Vec<String>,
    pub allowed_tool_exceptions: Vec<String>,
    pub read_tool_verbs: Vec<String>,
    pub read_tool_names: Vec<String>,
}

/// A user's `policy.toml` as written: a key left out keeps the built-in value, and an unknown
/// key (a typo, a key of a later version) refuses the file rather than being ignored.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UserPolicyFile {
    writable_dirs: Option<Vec<String>>,
    allowed_commands: Option<Vec<String>>,
    pipe_commands: Option<Vec<String>>,
    denied_arguments: Option<Vec<String>>,
    builtin_read_tools: Option<Vec<String>>,
    denied_tool_patterns: Option<Vec<String>>,
    denied_tool_words: Option<Vec<String>>,
    allowed_tool_exceptions: Option<Vec<String>>,
    read_tool_verbs: Option<Vec<String>>,
    read_tool_names: Option<Vec<String>>,
}

impl PolicyFile {
    #[expect(clippy::expect_used, reason = "`DEFAULT_POLICY` is compiled in and parsed by the unit tests")]
    pub(crate) fn builtin() -> PolicyFile {
        toml::from_str(DEFAULT_POLICY).expect("agent/policy.toml invalide")
    }

    /// Politique de base : fichier utilisateur s'il existe et est valide, sinon intégrée.
    pub(crate) fn load() -> PolicyFile {
        Self::load_from(&crate::paths::home().join("policy.toml"))
    }

    /// The policy of the user's `policy.toml` at `path` (docs/contracts.md §9, Policy file): the
    /// built-in one when there is none, or when it is refused (read with a bound, then checked by
    /// [`PolicyFile::from_user_toml`]).
    fn load_from(path: &Path) -> PolicyFile {
        let read = match crate::inbound::bytes::read_bounded_file(path, MAX_USER_POLICY_BYTES) {
            Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) => {
                return PolicyFile::builtin();
            }
            Err(e) => Err(e),
            Ok(bytes) => anyhow::Context::context(String::from_utf8(bytes), "not UTF-8 text"),
        };
        match read.and_then(|s| PolicyFile::from_user_toml(&s)) {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!("policy.toml ignored, built-in policy applied ({e:#})");
                PolicyFile::builtin()
            }
        }
    }

    /// Policy of a user's `policy.toml`, on top of the built-in one. The file chooses the
    /// commands and their refused options; it can add refused MCP tool names but never drop a
    /// built-in one (an older or partial file would otherwise let write tools through), and it
    /// can only narrow the built-in read tools, the exceptions to the refused words and what makes
    /// an MCP tool a read (`read_tool_verbs`, `read_tool_names`).
    ///
    /// Refused as a whole, the built-in policy then applying: invalid TOML, an unknown key or a
    /// value of the wrong type, a list of more than [`MAX_USER_POLICY_ENTRIES`] entries, or an entry
    /// that [`check_entry`] refuses.
    pub(crate) fn from_user_toml(text: &str) -> anyhow::Result<PolicyFile> {
        let user: UserPolicyFile = toml::from_str(text)?;
        user.check()?;
        let base = PolicyFile::builtin();
        // What the file lists among the built-in entries; anything else would widen the policy.
        let narrowed = |key: &str, user: Option<Vec<String>>, builtin: Vec<String>| match user {
            Some(list) => {
                for e in list.iter().filter(|e| !builtin.contains(e)) {
                    tracing::warn!("policy.toml: {e:?} is not a built-in entry of {key}, left out");
                }
                builtin.into_iter().filter(|b| list.contains(b)).collect()
            }
            None => builtin,
        };
        Ok(PolicyFile {
            writable_dirs: user.writable_dirs.unwrap_or(base.writable_dirs),
            allowed_commands: user.allowed_commands.unwrap_or(base.allowed_commands),
            pipe_commands: user.pipe_commands.unwrap_or(base.pipe_commands),
            denied_arguments: user.denied_arguments.unwrap_or(base.denied_arguments),
            builtin_read_tools: narrowed("builtin_read_tools", user.builtin_read_tools, base.builtin_read_tools),
            denied_tool_patterns: with_mandatory(user.denied_tool_patterns.unwrap_or_default(), base.denied_tool_patterns),
            denied_tool_words: with_mandatory(user.denied_tool_words.unwrap_or_default(), base.denied_tool_words),
            allowed_tool_exceptions: narrowed("allowed_tool_exceptions", user.allowed_tool_exceptions, base.allowed_tool_exceptions),
            read_tool_verbs: narrowed("read_tool_verbs", user.read_tool_verbs, base.read_tool_verbs),
            read_tool_names: narrowed("read_tool_names", user.read_tool_names, base.read_tool_names),
        })
    }
}

/// Product names that tool names of common connectors put before their verb.
const TOOL_NAMESPACES: &[&str] = &[
    "api",
    "apm",
    "asana",
    "confluence",
    "datadog",
    "figma",
    "github",
    "gitlab",
    "gmail",
    "hubspot",
    "jira",
    "linear",
    "notion",
    "sentry",
    "slack",
];

/// Largest user `policy.toml` read, in bytes: the built-in policy holds about 3 KB.
const MAX_USER_POLICY_BYTES: u64 = 256 * 1024;
/// Most entries in one list of a user's `policy.toml`.
const MAX_USER_POLICY_ENTRIES: usize = 1_000;
/// Longest entry of a user's `policy.toml`, in characters.
const MAX_USER_POLICY_ENTRY_CHARS: usize = 200;
/// Largest policy file read by `policy-hook`, in bytes. Sténo writes it for each run: the user's
/// policy, the readable folders and their exclusions.
const MAX_RUN_POLICY_BYTES: u64 = 8 * 1024 * 1024;

impl UserPolicyFile {
    /// Refuses a list over [`MAX_USER_POLICY_ENTRIES`] or an entry [`check_entry`] refuses.
    fn check(&self) -> anyhow::Result<()> {
        let lists = [
            ("writable_dirs", &self.writable_dirs, false),
            ("allowed_commands", &self.allowed_commands, true),
            ("pipe_commands", &self.pipe_commands, true),
            ("denied_arguments", &self.denied_arguments, false),
            ("builtin_read_tools", &self.builtin_read_tools, false),
            ("denied_tool_patterns", &self.denied_tool_patterns, false),
            ("denied_tool_words", &self.denied_tool_words, false),
            ("allowed_tool_exceptions", &self.allowed_tool_exceptions, false),
            ("read_tool_verbs", &self.read_tool_verbs, false),
            ("read_tool_names", &self.read_tool_names, false),
        ];
        for (key, list, command) in lists {
            let Some(list) = list else { continue };
            crate::inbound::list::checked_len(key, list.len(), MAX_USER_POLICY_ENTRIES)?;
            for entry in list {
                check_entry(key, entry, command)?;
            }
        }
        Ok(())
    }
}

/// Refuses an entry of a user's `policy.toml` that is empty or only white space (an empty command
/// would match every command), longer than [`MAX_USER_POLICY_ENTRY_CHARS`], or that holds a control
/// character or a line separator. A command (`command`: `allowed_commands`, `pipe_commands`) holds
/// only letters, digits, spaces and `- _ . / : = + @`: it is also written into the agent's own
/// permission rules (`Bash(<command> *)`), where brackets, commas or wildcards would change them.
fn check_entry(key: &str, entry: &str, command: bool) -> anyhow::Result<()> {
    let shown = || crate::inbound::text::single_line(entry, 64);
    if entry.trim().is_empty() {
        anyhow::bail!("entrée vide dans {key}");
    }
    if entry.chars().count() > MAX_USER_POLICY_ENTRY_CHARS {
        anyhow::bail!("entrée de {key} trop longue (plus de {MAX_USER_POLICY_ENTRY_CHARS} caractères) : {:?}", shown());
    }
    if !crate::inbound::text::is_single_line(entry) {
        anyhow::bail!("entrée de {key} avec un saut de ligne ou un caractère de contrôle : {:?}", shown());
    }
    if command && !entry.chars().all(|c| c.is_alphanumeric() || c == ' ' || "-_./:=+@".contains(c)) {
        anyhow::bail!("commande de {key} avec un caractère autre que lettres, chiffres, espaces et - _ . / : = + @ : {:?}", shown());
    }
    Ok(())
}

/// `list` followed by the entries of `mandatory` it lacks (both are matched without case).
fn with_mandatory(mut list: Vec<String>, mandatory: Vec<String>) -> Vec<String> {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    list.retain(|e| seen.insert(e.to_lowercase()));
    for m in mandatory {
        if seen.insert(m.to_lowercase()) {
            list.push(m);
        }
    }
    list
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
    /// Folders where the user's skills and plugins are installed (`user_skill_roots`): with
    /// `allow_skills`, the files of a skill or plugin found there are readable too.
    #[serde(default)]
    pub skill_roots: Vec<PathBuf>,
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
            skill_roots: vec![],
            exclude_globs: vec![],
        }
    }

    /// Why an MCP tool is refused, or `None` when it may run (`tool` without the server prefix,
    /// `server` as written in `mcp__<server>__<tool>`). Refused by default: a tool runs only when
    /// its name says it reads, and never when [`ReadOnlyPolicy::write_tool_name`] refuses it.
    pub(crate) fn mcp_tool_denied(&self, server: &str, tool: &str) -> Option<String> {
        if let Some(r) = self.write_tool_name(tool) {
            return Some(r);
        }
        let excepted = self.base.allowed_tool_exceptions.iter().any(|p| glob_match(p, tool));
        if excepted || self.names_a_read(server, tool) {
            return None;
        }
        Some(format!("outil non reconnu comme un outil de lecture : {tool}"))
    }

    /// Whether the name is one of `read_tool_names`, or starts with one of `read_tool_verbs`,
    /// possibly after the name of the server or of its product (`slack_read_channel`). A name
    /// written as one word may carry the verb at its start (`searchissues`).
    fn names_a_read(&self, server: &str, tool: &str) -> bool {
        if self.base.read_tool_names.iter().any(|n| n.eq_ignore_ascii_case(tool)) {
            return true;
        }
        let server = tool_words(server);
        let words = tool_words(tool);
        for (i, word) in words.iter().enumerate() {
            let last = i + 1 == words.len();
            let verb = |v: &String| word == v || (last && word.strip_prefix(v.as_str()).is_some_and(|tail| tail.len() >= 3));
            if self.base.read_tool_verbs.iter().any(verb) {
                return true;
            }
            if !server.contains(word) && !TOOL_NAMESPACES.contains(&word.as_str()) {
                break;
            }
        }
        false
    }

    /// Why a tool name says it writes or acts (refused patterns and words), or `None`.
    pub(crate) fn write_tool_name(&self, tool: &str) -> Option<String> {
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
            if let Some(r) = self.mcp_tool_denied(server, tool) {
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

    /// The policy file `policy-hook` is given (docs/contracts.md §9, Policy file): at most
    /// [`MAX_RUN_POLICY_BYTES`], JSON. The hook refuses every tool when it cannot be read.
    pub(crate) fn read_from(path: &Path) -> anyhow::Result<ReadOnlyPolicy> {
        Ok(serde_json::from_slice(&crate::inbound::bytes::read_bounded_file(path, MAX_RUN_POLICY_BYTES)?)?)
    }
}
