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

pub(super) fn word_hits(word: &str, denied: &str) -> bool {
    if word == denied {
        return true;
    }
    if let Some(rest) = word.strip_prefix(denied) {
        return matches!(rest, "s" | "es" | "ed" | "d" | "ing" | "e");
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

/// Le fichier est-il dans le dossier d'un skill (un parent contient `SKILL.md`) ou d'un
/// plugin d'agent (un parent contient `.claude-plugin/plugin.json`) ? Le dossier personnel
/// et la racine ne comptent jamais comme dossier de skill.
pub(crate) fn in_skill_dir(path: &Path) -> bool {
    let home = dirs::home_dir().map(|h| h.canonicalize().unwrap_or(h));
    let mut dir = if path.is_dir() { Some(path) } else { path.parent() };
    let mut depth = 0;
    while let Some(d) = dir {
        if depth > 8 || d.parent().is_none() || Some(d) == home.as_deref() {
            return false;
        }
        if d.join("SKILL.md").is_file() || d.join(".claude-plugin").join("plugin.json").is_file() {
            return true;
        }
        dir = d.parent();
        depth += 1;
    }
    false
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
