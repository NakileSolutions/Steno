//! Glob, tool-name and path pattern matching.

use super::*;

/// Correspondance glob simple (`*` seulement), insensible à la casse.
pub(crate) fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == t[ti] || p[pi] == '?') {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Découpe un nom d'outil en mots : `addOrEditJiraIssueComment` → add, or, edit, jira…
pub(crate) fn tool_words(name: &str) -> Vec<String> {
    let mut words = vec![];
    for part in name.split(|c: char| !c.is_alphanumeric()) {
        let mut cur = String::new();
        let chars: Vec<char> = part.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            let boundary = c.is_uppercase()
                && i > 0
                && (chars[i - 1].is_lowercase()
                    || (chars.get(i + 1).map(|n| n.is_lowercase()).unwrap_or(false) && chars[i - 1].is_uppercase()));
            if boundary && !cur.is_empty() {
                words.push(cur.to_lowercase());
                cur.clear();
            }
            cur.push(c);
        }
        if !cur.is_empty() {
            words.push(cur.to_lowercase());
        }
    }
    words
}

/// Common read words that start with a refused word (`address` and `add`, `settings` and
/// `set`): such a word only hits when it is the refused word itself. Keeps the compound rule of
/// [`word_hits`] from refusing `get_address` or `list_deployments`.
const READ_WORDS: &[&str] = &[
    "address",
    "addition",
    "assignee",
    "assignment",
    "copyright",
    "deployment",
    "execution",
    "importan",
    "markdown",
    "market",
    "reaction",
    "replacement",
    "runbook",
    "runtime",
    "setting",
];

/// Shortest tail that makes `<refused word><tail>` a compound name (`archivechannel`,
/// `setkey`, `addrow`) rather than an inflection (`labels`, `closed`).
const MIN_COMPOUND_TAIL: usize = 3;

/// Whether a word of a tool name is the refused word `denied`: the word itself, an inflection
/// (`labels`, `closing`, `submitted`, `cancelling`) or a name written as one word that starts
/// with it (`archivechannel`, `assignissue`). A false refusal is harmless; a false accept would
/// let the agent write outside (`agent/policy.toml`).
pub(super) fn word_hits(word: &str, denied: &str) -> bool {
    if word == denied {
        return true;
    }
    if READ_WORDS.iter().any(|r| r.starts_with(denied) && word.starts_with(r)) {
        return false;
    }
    if let Some(rest) = word.strip_prefix(denied) {
        if matches!(rest, "s" | "es" | "ed" | "d" | "ing" | "e") {
            return true;
        }
        // Doubled final consonant: « submitted », « cancelling », « setting ».
        if let Some(last) = denied.chars().last().filter(|c| !"aeiouy".contains(*c))
            && let Some(tail) = rest.strip_prefix(last)
            && matches!(tail, "ed" | "ing")
        {
            return true;
        }
        return rest.chars().count() >= MIN_COMPOUND_TAIL;
    }
    // « closing » pour « close »
    if let Some(stem) = denied.strip_suffix('e')
        && let Some(rest) = word.strip_prefix(stem)
    {
        return matches!(rest, "ing" | "ed");
    }
    false
}

/// MCP server name as it appears in tool names (`mcp__<name>__tool`):
/// « claude.ai Atlassian » → `claude_ai_Atlassian`.
pub(crate) fn mcp_server_id(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
}

/// Folders where agent CLIs keep the user's skills and plugins: under the home folder, and
/// under the folders their own variables (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`) move them to.
pub(crate) fn user_skill_roots() -> Vec<PathBuf> {
    skill_roots(dirs::home_dir(), |name| std::env::var_os(name).map(PathBuf::from))
}

pub(super) fn skill_roots(home: Option<PathBuf>, env: impl Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = home
        .iter()
        .flat_map(|h| [".claude/skills", ".claude/plugins", ".agents/skills", ".codex/skills", ".gemini"].map(|r| h.join(r)))
        .collect();
    for (variable, folders) in [("CLAUDE_CONFIG_DIR", &["skills", "plugins"][..]), ("CODEX_HOME", &["skills"][..])] {
        if let Some(dir) = env(variable).filter(|d| d.is_absolute()) {
            roots.extend(folders.iter().map(|f| dir.join(f)));
        }
    }
    roots
}

/// Most entries of a skill root looked at when searching for linked skills.
const MAX_ROOT_ENTRIES: usize = 512;

fn holds_skill_marker(dir: &Path) -> bool {
    dir.join("SKILL.md").is_file() || dir.join(".claude-plugin").join("plugin.json").is_file()
}

/// Folder of the skill or agent plugin that holds `path` (already resolved, symbolic links
/// included), when it is installed under one of `roots`: the nearest parent, strictly inside
/// the root, with a `SKILL.md` or a `.claude-plugin/plugin.json`. A marker in the root itself
/// does not count: it would open the whole root. A skill linked from a root (`skills/x` →
/// a folder kept elsewhere) counts when the linked folder itself holds the marker. A folder
/// outside these roots is never a skill, whatever it contains.
pub(crate) fn skill_dir(path: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    let start = if path.is_dir() { path } else { path.parent()? };
    roots.iter().filter_map(|r| r.canonicalize().ok()).find_map(|root| {
        let inside = start.ancestors().take_while(|d| *d != root && d.starts_with(&root)).find(|d| holds_skill_marker(d));
        inside.map(Path::to_path_buf).or_else(|| linked_skill_dir(start, &root))
    })
}

/// Skill folder linked from `root` (a symbolic link among its direct entries) that holds `dir`.
fn linked_skill_dir(dir: &Path, root: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(root).ok()?;
    entries
        .flatten()
        .take(MAX_ROOT_ENTRIES)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_symlink()))
        .filter_map(|e| e.path().canonicalize().ok())
        // A link to a parent of the root (the home folder) is not a skill.
        .find(|target| !root.starts_with(target) && dir.starts_with(target) && holds_skill_marker(target))
}

/// Repository exclusion pattern (case-insensitive) applied to a path relative to the repository.
/// Without `/`, the pattern matches a name at any depth (`.env*`, `*.pem`); with `/`, a path
/// from the root (`secrets/**`). An excluded folder excludes its content.
pub(crate) fn exclude_match(pattern: &str, rel: &str) -> bool {
    let p = pattern.trim().trim_end_matches('/');
    let rel = rel.trim_start_matches("./").trim_matches('/');
    if p.is_empty() || p.starts_with('#') || rel.is_empty() {
        return false;
    }
    if !p.contains('/') {
        return rel.split('/').any(|c| glob_match(p, c));
    }
    let p = p.trim_start_matches('/');
    let within = format!("{p}/*");
    let rooted = format!("/{rel}");
    [rel, rooted.as_str()].iter().any(|r| glob_match(p, r) || glob_match(&within, r))
}
