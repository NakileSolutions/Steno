//! Path checks: readable roots, exclusions and built-in read tools.

use super::shell::{fixed_prefix, has_parent_component};
use super::*;

impl ReadOnlyPolicy {
    fn roots(&self) -> Vec<PathBuf> {
        self.readable_dirs.iter().map(|d| d.canonicalize().unwrap_or_else(|_| d.clone())).collect()
    }

    /// Exclusion pattern that matches this path relative to the repository, if any.
    pub(super) fn excluded_rel(&self, rel: &str) -> Option<&str> {
        self.exclude_globs.iter().map(String::as_str).find(|p| exclude_match(p, rel))
    }

    /// Exclusion pattern matched by a path or a file name pattern (`**/.env*`, `*.pem`,
    /// `{.env,a}`) relative to `base`. No disk walk.
    pub(super) fn excluded_pattern(&self, pattern: &str, base: &Path) -> Option<&str> {
        if self.exclude_globs.is_empty() {
            return None;
        }
        let sample = pattern.replace("**", "x").replace(['*', '?'], "x");
        let abs = resolve(&base.join(&sample));
        let rel = self.roots().iter().find_map(|r| abs.strip_prefix(r).ok().map(|p| p.to_string_lossy().into_owned()));
        self.excluded_rel(rel.as_deref().unwrap_or(&sample))
            .or_else(|| sample.split(['{', '}', ',']).find_map(|alt| self.excluded_rel(alt)))
    }

    /// Once resolved (symbolic links included), is the path inside a readable folder and outside
    /// the excluded files?
    pub(crate) fn check_path(&self, path: &str, cwd: &Path) -> Result<(), String> {
        let expanded = if path == "~" {
            dirs::home_dir().unwrap_or_default()
        } else if let Some(rest) = path.strip_prefix("~/") {
            dirs::home_dir().unwrap_or_default().join(rest)
        } else if path.starts_with('~') {
            return Err(format!("chemin interdit : {path}"));
        } else {
            PathBuf::from(path)
        };
        let resolved = resolve(&cwd.join(expanded));
        let roots = self.roots();
        let Some(root) = roots.iter().find(|r| resolved.starts_with(r)) else {
            if self.allow_skills && in_skill_dir(&resolved) {
                return Ok(());
            }
            return Err(format!("lecture hors des dépôts autorisés : {}", resolved.display()));
        };
        let rel = resolved.strip_prefix(root).unwrap_or(&resolved).to_string_lossy();
        match self.excluded_rel(&rel) {
            Some(p) => Err(format!("fichier exclu par les réglages du dépôt (motif « {p} ») : {}", resolved.display())),
            None => Ok(()),
        }
    }

    /// Built-in tools (`Read`, `Grep`, `Glob`, `LS`): explicit path, otherwise the working folder,
    /// and file name pattern (`pattern` of Glob, `glob` of Grep). `..` is refused: Claude Code
    /// normalizes these paths without resolving symbolic links.
    pub(super) fn check_read_tool(&self, tool: &str, input: &serde_json::Value, cwd: &Path) -> Result<(), String> {
        let field = |k: &str| input.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty());
        let pattern = match tool {
            "Glob" => field("pattern"),
            "Grep" => field("glob"),
            _ => None,
        };
        for v in ["file_path", "path", "notebook_path"].into_iter().filter_map(field).chain(pattern) {
            if has_parent_component(v) {
                return Err(format!("« .. » interdit dans les chemins des outils intégrés : {v}"));
            }
        }
        let mut base = cwd.to_path_buf();
        let mut explicit = false;
        for k in ["file_path", "path", "notebook_path"] {
            if let Some(p) = field(k) {
                self.check_path(p, cwd)?;
                explicit = true;
                if k == "path" {
                    base = cwd.join(p);
                }
            }
        }
        if !explicit {
            self.check_path(".", cwd).map_err(|e| format!("dossier courant refusé ({e})"))?;
        }
        if let Some(p) = pattern {
            self.check_path(&fixed_prefix(p), &base)?;
            if let Some(e) = self.excluded_pattern(p, &base) {
                return Err(format!("motif visant des fichiers exclus (« {e} ») : {p}"));
            }
        }
        Ok(())
    }
}

/// Absolute path resolved as the system would: the longest existing part through
/// `canonicalize` (symbolic links, `..`), the rest appended as is.
fn resolve(abs: &Path) -> PathBuf {
    let mut base = abs;
    let mut rest = PathBuf::new();
    loop {
        if let Ok(p) = base.canonicalize() {
            return lexical_normalize(&p.join(&rest));
        }
        match (base.parent(), base.file_name()) {
            (Some(parent), Some(name)) => {
                rest = Path::new(name).join(&rest);
                base = parent;
            }
            _ => return lexical_normalize(abs),
        }
    }
}

fn lexical_normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}
