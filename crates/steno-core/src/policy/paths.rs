//! Path checks: readable roots, exclusions and built-in read tools.

use super::shell::{fixed_prefix, has_parent_component};
use super::winpath::{self, Flavour, HOST};
use super::*;

impl ReadOnlyPolicy {
    fn roots(&self) -> Vec<PathBuf> {
        self.readable_dirs.iter().map(|d| d.canonicalize().unwrap_or_else(|_| d.clone())).collect()
    }

    /// Exclusion pattern that matches this path relative to the repository, if any.
    pub(super) fn excluded_rel(&self, rel: &str) -> Option<&str> {
        let rel = winpath::exclusion_view(HOST, rel);
        self.exclude_globs.iter().map(String::as_str).find(|p| exclude_match(p, &rel))
    }

    /// Exclusion pattern matched by a path or a file name pattern (`**/.env*`, `*.pem`,
    /// `{.env,a}`) relative to `base`. No disk walk.
    pub(super) fn excluded_pattern(&self, pattern: &str, base: &Path) -> Option<&str> {
        if self.exclude_globs.is_empty() {
            return None;
        }
        let sample = pattern.replace("**", "x").replace(['*', '?'], "x");
        // Never looked up on disk when the path is refused: on Windows, merely opening a
        // `\\server\share` path connects to that server.
        let rel = host_join(base, &sample).ok().and_then(|abs| relative_in(&resolve(&abs), &self.roots()).ok().flatten());
        self.excluded_rel(rel.as_deref().unwrap_or(&sample))
            .or_else(|| sample.split(['{', '}', ',']).find_map(|alt| self.excluded_rel(alt)))
    }

    /// Once resolved (symbolic links included), is the path inside a readable folder and outside
    /// the excluded files?
    pub(crate) fn check_path(&self, path: &str, cwd: &Path) -> Result<(), String> {
        self.check_resolved(&resolve(&host_join(cwd, path)?), &self.roots())
    }

    /// `check_path` for a path already resolved, against the resolved readable folders. With
    /// `allow_skills`, the files of an installed skill or plugin are readable too; the
    /// exclusions apply to them as to a repository, relative to the skill's folder.
    fn check_resolved(&self, resolved: &Path, roots: &[PathBuf]) -> Result<(), String> {
        let rel = match relative_in(resolved, roots)? {
            Some(rel) => rel,
            None => {
                let skill = if self.allow_skills { skill_dir(resolved, &self.skill_roots) } else { None };
                let rel = match skill {
                    Some(dir) => relative_in(resolved, &[dir])?,
                    None => None,
                };
                rel.ok_or_else(|| format!("lecture hors des dépôts autorisés : {}", resolved.display()))?
            }
        };
        match self.excluded_rel(&rel) {
            Some(p) => Err(format!("fichier exclu par les réglages du dépôt (motif « {p} ») : {}", resolved.display())),
            None => Ok(()),
        }
    }

    /// Words the shell expands (`*`, `?` or `[` outside quotes) before the command runs: the
    /// command then receives the names found on disk, so each of them is checked like a path
    /// written in full (`ke?.pem` naming an excluded `key.pem`, `dir/*` reaching a symbolic
    /// link that leaves the repository). A name starting with `-` would be read as an option
    /// by the command and is refused. The work is bounded for the whole command (words, steps
    /// and time): the hook has to answer well before the agent stops waiting for it, so
    /// patterns that match too much to be checked are refused.
    pub(super) fn check_wildcards(&self, words: &[&str], cwd: &Path) -> Result<(), String> {
        if words.len() > MAX_WILDCARD_WORDS {
            return Err(format!("trop de motifs dans la commande ({MAX_WILDCARD_WORDS} au plus)"));
        }
        self.walk_wildcards(words, cwd, &mut Wildcard::new(MAX_WILDCARD_STEPS, WILDCARD_TIME))
    }

    pub(super) fn walk_wildcards<'a>(&self, words: &[&'a str], cwd: &Path, walk: &mut Wildcard<'a>) -> Result<(), String> {
        let roots = self.roots();
        for &pattern in words {
            let components: Vec<&str> = pattern.split('/').collect();
            if pattern.len() > MAX_WILDCARD_BYTES || components.len() > MAX_WILDCARD_COMPONENTS {
                return Err(format!("motif trop long pour être vérifié : {}", crate::text::truncate(pattern, 80)));
            }
            // zsh follows symbolic links through `***`, at any depth.
            if components.iter().any(|c| c.len() > 2 && c.bytes().all(|b| b == b'*')) {
                return Err(format!("motif « *** » interdit (il suit les liens symboliques) : {pattern}"));
            }
            self.check_path(&fixed_prefix(pattern), cwd)?;
            // On Windows, a word may start at a drive (`C:/x/*`, `/c/x/*` in Git Bash).
            let drive_root = match HOST {
                Flavour::Windows => winpath::wildcard_root(&components)?,
                Flavour::Posix => None,
            };
            // A relative pattern expands to words that start with its first name.
            let (start, skip, leading) = if let Some((root, skip)) = drive_root {
                (PathBuf::from(root), skip, false)
            } else if pattern.starts_with('/') {
                (PathBuf::from("/"), 1, false)
            } else if components[0] == "~" {
                (expand_home("~")?, 1, false)
            } else {
                (cwd.to_path_buf(), 0, walk.arguments)
            };
            walk.pattern = pattern;
            walk.expand(start, &components[skip..], 0, leading)?;
            for m in std::mem::take(&mut walk.matches) {
                walk.spend(1)?;
                self.check_resolved(&resolve(&m), &roots)?;
            }
        }
        Ok(())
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
                    base = host_join(cwd, p)?;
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
            self.check_tool_pattern(p, &base)?;
        }
        Ok(())
    }

    /// File name pattern of a built-in tool (`pattern` of Glob, `glob` of Grep), checked against
    /// the disk like a wildcard of a command: every name it matches under `base` must be
    /// readable (`ke?.pem` naming an excluded `key.pem`, `dir/*` reaching a link that leaves the
    /// repository). These tools also match a pattern below the folder searched (`*.pem` finds
    /// `certs/key.pem`), so each alternative is looked up at any depth.
    fn check_tool_pattern(&self, pattern: &str, base: &Path) -> Result<(), String> {
        // A group that holds a `/` spans folders and makes several patterns; any other one is
        // matched within its name, so that a single walk covers `**/*.{rs,toml}`.
        let spans_folders = pattern.split('{').skip(1).any(|group| group.split('}').next().is_some_and(|g| g.contains('/')));
        let alternatives = brace_alternatives(pattern)?;
        let alternatives: Vec<String> = if spans_folders { alternatives } else { vec![pattern.to_string()] }
            .into_iter()
            .map(|alt| {
                let alt = alt.trim_start_matches("./");
                if alt.starts_with('/') || alt.starts_with("**/") { alt.to_string() } else { format!("**/{alt}") }
            })
            .collect();
        let words: Vec<&str> = alternatives.iter().map(String::as_str).collect();
        self.walk_wildcards(&words, base, &mut Wildcard::new(MAX_PATTERN_STEPS, WILDCARD_TIME).for_names())
    }
}

/// Most alternatives a file name pattern may hold in its `{a,b}` groups.
const MAX_ALTERNATIVES: usize = 16;

/// Patterns a file name pattern stands for, one per combination of its `{a,b}` groups
/// (`*.{rs,toml}` → `*.rs`, `*.toml`). Refused: a group inside another, a group left open,
/// and more than 16 combinations.
fn brace_alternatives(pattern: &str) -> Result<Vec<String>, String> {
    let refused = |why: &str| Err(format!("motif refusé ({why}) : {}", crate::text::truncate(pattern, 80)));
    let mut done = vec![String::new()];
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        let Some(len) = rest[open..].find('}') else { return refused("accolade non fermée") };
        let group = &rest[open + 1..open + len];
        if group.contains('{') {
            return refused("accolades imbriquées");
        }
        let choices: Vec<&str> = group.split(',').collect();
        if done.len() * choices.len() > MAX_ALTERNATIVES {
            return refused("trop d'alternatives entre accolades");
        }
        done = done.iter().flat_map(|d| choices.iter().map(move |c| format!("{d}{}{c}", &rest[..open]))).collect();
        rest = &rest[open + len + 1..];
    }
    done.iter_mut().for_each(|d| d.push_str(rest));
    Ok(done)
}

/// Path of the text as the system reads it: `~` expanded, and on Windows checked and written
/// natively ([`winpath::parse_windows`]: `/c/x` becomes `C:\x`, UNC and device paths, streams
/// and device names are refused).
pub(super) fn host_path(path: &str) -> Result<PathBuf, String> {
    let expanded = expand_home(path)?;
    match HOST {
        Flavour::Posix => Ok(expanded),
        Flavour::Windows => {
            let text = expanded.to_str().ok_or_else(|| format!("chemin illisible : {}", expanded.display()))?;
            Ok(PathBuf::from(winpath::parse_windows(text)?.native()))
        }
    }
}

/// `path` from the folder `cwd`, as the system reads it ([`host_path`]). On Windows `cwd` must
/// be a plain path on a drive too: it is checked before anything is looked up on disk.
pub(super) fn host_join(cwd: &Path, path: &str) -> Result<PathBuf, String> {
    if HOST == Flavour::Windows {
        let text = cwd.to_str().ok_or_else(|| format!("dossier illisible : {}", cwd.display()))?;
        if winpath::parse_resolved(text)?.drive.is_none() {
            return Err(format!("Windows folder not absolute: {text}"));
        }
    }
    Ok(cwd.join(host_path(path)?))
}

/// Path of `path` (resolved) relative to the first of `roots` (resolved) that holds it, with `/`
/// between names on every system; `None` when none holds it. On Windows a path the hook cannot
/// read as a plain path on a drive is refused ([`winpath::relative_to_roots`]).
fn relative_in(path: &Path, roots: &[PathBuf]) -> Result<Option<String>, String> {
    match HOST {
        Flavour::Posix => Ok(roots.iter().find_map(|r| path.strip_prefix(r).ok().map(|p| p.to_string_lossy().into_owned()))),
        Flavour::Windows => {
            let text = path.to_str().ok_or_else(|| format!("chemin illisible : {}", path.display()))?;
            let roots: Vec<&str> = roots.iter().filter_map(|r| r.to_str()).collect();
            winpath::relative_to_roots(text, &roots)
        }
    }
}

/// `~` and `~/…` replaced by the home folder; `~user` is refused.
fn expand_home(path: &str) -> Result<PathBuf, String> {
    if path == "~" {
        Ok(dirs::home_dir().unwrap_or_default())
    } else if let Some(rest) = path.strip_prefix("~/") {
        Ok(dirs::home_dir().unwrap_or_default().join(rest))
    } else if path.starts_with('~') {
        Err(format!("chemin interdit : {path}"))
    } else {
        Ok(PathBuf::from(path))
    }
}

/// Most wildcard words in one command.
const MAX_WILDCARD_WORDS: usize = 32;
/// Longest wildcard word, in bytes and in path components.
const MAX_WILDCARD_BYTES: usize = 4096;
const MAX_WILDCARD_COMPONENTS: usize = 128;
/// Most steps (path components followed, directory entries read, names checked) spent on the
/// wildcard words of one command.
const MAX_WILDCARD_STEPS: usize = 20_000;
/// Most steps spent on the file name pattern of a built-in tool: such a pattern is looked up at
/// any depth, so the whole folder searched is read, as the tool itself will.
const MAX_PATTERN_STEPS: usize = 200_000;
/// Deepest folder a recursive wildcard (`**`) is followed into.
const MAX_WILDCARD_DEPTH: usize = 64;
/// Longest time spent on the wildcard words of one command (slow or remote disks).
const WILDCARD_TIME: std::time::Duration = std::time::Duration::from_secs(5);

/// Expansion of wildcard words against the disk, as wide as any shell would make it: names
/// starting with a dot are matched (`dotglob`), case is ignored, a bracket expression matches
/// anything, and `**` both descends into every folder (recursive shells, which do not go
/// through symbolic links) and stands for one name, link to a folder included (other shells).
pub(super) struct Wildcard<'a> {
    /// Steps that may still be spent.
    steps: usize,
    deadline: std::time::Instant,
    matches: Vec<PathBuf>,
    /// The word being expanded, as written, for the refusal messages.
    pattern: &'a str,
    /// The names found become arguments of a command: one starting with `-` is refused.
    arguments: bool,
}

impl<'a> Wildcard<'a> {
    pub(super) fn new(steps: usize, time: std::time::Duration) -> Wildcard<'a> {
        Wildcard { steps, deadline: std::time::Instant::now() + time, matches: vec![], pattern: "", arguments: true }
    }

    /// For a pattern whose matches are only names found by a tool, not arguments of a command.
    fn for_names(mut self) -> Wildcard<'a> {
        self.arguments = false;
        self
    }

    /// Accounts for `n` steps, and refuses once the steps or the time are used up.
    fn spend(&mut self, n: usize) -> Result<(), String> {
        let left = self.steps.checked_sub(n).filter(|_| std::time::Instant::now() < self.deadline);
        self.steps = left.ok_or_else(|| format!("motif trop large pour être vérifié : {} ; précisez le dossier", self.pattern))?;
        Ok(())
    }

    /// Entries of `dir`, each counted as a step. A folder that cannot be listed matches nothing.
    fn entries(&mut self, dir: &Path) -> Result<Vec<std::fs::DirEntry>, String> {
        let Ok(read) = std::fs::read_dir(dir) else { return Ok(vec![]) };
        let entries: Vec<_> = read.take(self.steps + 1).flatten().collect();
        self.spend(entries.len())?;
        Ok(entries)
    }

    /// Matches `components` from `dir`. `leading`: the names matched here start the expanded
    /// word. Recursion happens at wildcard components only, never along a plain path.
    fn expand(&mut self, mut dir: PathBuf, mut components: &[&str], depth: usize, mut leading: bool) -> Result<(), String> {
        let (first, rest) = loop {
            self.spend(1)?;
            let Some((&first, rest)) = components.split_first() else {
                self.matches.push(dir);
                return Ok(());
            };
            if self.is_wildcard(first) {
                break (first, rest);
            }
            match first {
                "" => {}
                "." => leading = false,
                // As the system resolves it: the parent of the folder a symbolic link points to.
                ".." => match dir.canonicalize().ok().and_then(|d| d.parent().map(Path::to_path_buf)) {
                    Some(parent) => (dir, leading) = (parent, false),
                    None => return Ok(()),
                },
                name => {
                    dir.push(name);
                    leading = false;
                    if dir.symlink_metadata().is_err() {
                        return Ok(());
                    }
                }
            }
            components = rest;
        };
        let recursive = is_recursive(first);
        if recursive && depth >= MAX_WILDCARD_DEPTH {
            return Err(format!("motif trop large pour être vérifié (dossiers trop profonds) : {}", self.pattern));
        }
        // `**` also matches no folder at all: what follows it is matched from here too. A name
        // pattern is matched against the entries read below, so each folder is read once.
        let mut next_names = None;
        if let (true, Some(&next)) = (recursive, rest.first()) {
            if self.is_wildcard(next) && !is_recursive(next) {
                next_names = Some(self.names(next)?);
            } else {
                self.expand(dir.clone(), rest, depth, leading)?;
            }
        }
        let names = if recursive { vec![] } else { self.names(first)? };
        for entry in self.entries(&dir)? {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let kind = entry.file_type().ok();
            let folder = recursive && kind.is_some_and(|k| k.is_dir());
            let link = recursive && kind.is_some_and(|k| k.is_symlink());
            let matched = if recursive { rest.is_empty() } else { names.iter().any(|n| glob_match(n, &name)) };
            let matched_next = next_names.as_ref().is_some_and(|next| next.iter().any(|n| glob_match(n, &name)));
            if !(matched || matched_next || folder || link) {
                continue;
            }
            if leading && name.starts_with('-') {
                return Err(format!("motif désignant un fichier dont le nom serait pris pour une option ({name}) : {}", self.pattern));
            }
            if !recursive {
                self.expand(entry.path(), rest, depth, false)?;
                continue;
            }
            if matched {
                // Last component (`dir/**`): every entry is named, links included.
                self.spend(1)?;
                self.matches.push(entry.path());
            }
            if matched_next {
                self.expand(entry.path(), &rest[1..], depth, false)?;
            }
            if folder {
                self.expand(entry.path(), components, depth + 1, false)?;
            } else if link && !rest.is_empty() {
                // Read as `*`, `**` goes through a link to a folder, one level deep.
                self.expand(entry.path(), rest, depth, false)?;
            }
        }
        Ok(())
    }

    /// Does the component stand for several names? Braces do in the pattern of a tool; in a
    /// command, the shell only leaves them when they are quoted.
    fn is_wildcard(&self, component: &str) -> bool {
        component.contains(['*', '?', '[']) || (!self.arguments && component.contains('{'))
    }

    /// Patterns (`*` and `?` only) a name has to match one of, for a component. From the first
    /// `[` on, anything: a bracket expression is not interpreted.
    fn names(&self, component: &str) -> Result<Vec<String>, String> {
        let alternatives = if self.arguments { vec![component.to_string()] } else { brace_alternatives(component)? };
        Ok(alternatives.into_iter().map(|a| a.find('[').map_or(a.clone(), |i| format!("{}*", &a[..i]))).collect())
    }
}

/// `**`: any number of folders.
fn is_recursive(component: &str) -> bool {
    component.len() >= 2 && component.bytes().all(|b| b == b'*')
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
