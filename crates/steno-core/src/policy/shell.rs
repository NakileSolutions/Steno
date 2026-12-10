//! Shell commands: tokenizer, per-command rules, risky options and operands.

use super::*;

/// Longest command checked: far above what a search needs.
const MAX_COMMAND_BYTES: usize = 32 * 1024;

/// Characters refused anywhere in a command, even inside quotes.
const SHELL_META: &[&str] = &[";", "&", ">", "<", "`", "\n", "\r"];

/// Options that run a program or write a file, refused for every command even when an older
/// user `policy.toml` does not list them. Under Claude Code, `grep` and `find` are ugrep and bfs
/// (`--filter`, `--pager`, `--view`, `--save-config`, `-rm`). Under Git Bash on Windows they are
/// GNU grep and find, whose options that run a program or write a file are all in this list.
const MANDATORY_DENIED_ARGUMENTS: &[&str] = &[
    "-exec",
    "-execdir",
    "-ok",
    "-okdir",
    "-delete",
    "-rm",
    "-fls",
    "-fprint",
    "-fprint0",
    "-fprintf",
    "--output",
    "--pre",
    "--pre-glob",
    "--hostname-bin",
    "--compress-program",
    "--filter",
    "--pager",
    "--view",
    "--save-config",
    "--config",
    "--open-files-in-pager",
];

/// Rules specific to a command: short option letters searched across the whole group, and
/// options refused on top of the common list. `--from` (ugrep) and `--files0-from` (`wc`, `sort`,
/// `find`) read a list of files to open: the list may name any file, so its path is not enough to
/// check them.
fn command_rules(name: &str, sub: &str) -> (&'static str, &'static [&'static str]) {
    match (name, sub) {
        // `sort -o` writes a file, `sort -T` its temporary files; `git grep -O` opens the files
        // with a program (`-1Osh`).
        ("sort", _) => ("oT", &["--files0-from", "--temporary-directory"]),
        ("wc", _) => ("", &["--files0-from"]),
        ("git", "grep") => ("O", &[]),
        // Options that follow symbolic links during a walk (reads outside the repositories).
        ("rg", _) => ("L", &["--follow"]),
        ("grep", _) => ("RS", &["--dereference-recursive", "--dereference-files", "--from"]),
        ("ls", _) => ("L", &["--dereference"]),
        ("find", _) => ("", &["-L", "-follow", "-files0-from"]),
        _ => ("", &[]),
    }
}

/// Long options whose value is a regular expression, an exclusion or an output format, never a
/// file: their value is not checked (`rg --regexp=/api/v1`, `grep --exclude=.env`).
const TEXT_OPTIONS: &[&str] = &[
    "and",
    "andnot",
    "author",
    "committer",
    "context-separator",
    "date",
    "exclude",
    "exclude-dir",
    "field-context-separator",
    "field-match-separator",
    "format",
    "grep",
    "grep-reflog",
    "group-separator",
    "not",
    "output-delimiter",
    "path-separator",
    "pretty",
    "regexp",
    "replace",
    "word-diff-regex",
];

/// Long options whose value selects file names to read: checked against the exclusions only,
/// since a leading `/` there means the top of the folder searched (`rg --glob=/src`).
const NAME_OPTIONS: &[&str] = &["glob", "iglob", "include", "include-dir"];

/// Short option letters followed by a file that is read: `-f` (`rg`, `grep`, `git grep`) and, for
/// `git blame`, `-S` (revisions file, each line of which shows up in the errors).
fn file_letters(name: &str, sub: &str) -> &'static str {
    match (name, sub) {
        ("git", "blame") => "fS",
        _ => "f",
    }
}

/// Value glued to a short option that reads a file (`-f.env`, `-nf/etc/x`, `-S.env`), to check
/// like an operand. `find` has single-dash options made of whole words; only the `-f <path>` of
/// BSD find takes a glued path, alone or after other flags (`-sf../x`).
fn short_file_value<'a>(t: &'a str, name: &str, sub: &str) -> Option<&'a str> {
    let value = if name == "find" {
        t[1..].trim_start_matches(|c| "HPEXdsx".contains(c)).strip_prefix('f')
    } else {
        let letters = file_letters(name, sub);
        t[1..].find(|c| letters.contains(c)).and_then(|i| t.get(i + 2..))
    };
    value.filter(|v| !v.is_empty())
}

/// One word of a command, as written once quotes and backslashes are removed.
struct Word {
    text: String,
    /// The word holds `*`, `?` or `[` outside quotes: the shell replaces it by the names it
    /// matches on disk before the program runs.
    wildcard: bool,
}

/// Splits a command into pipeline steps (`|` outside quotes), then into words as the program
/// will receive them (quotes and backslashes removed). Refuses what the shell would expand or
/// run: `$` outside single quotes, `(` `)` outside quotes, `~user`, braces, patterns that can
/// match `..` (`.*`). Other patterns are flagged, to be checked against the disk.
fn shell_words(cmd: &str) -> Result<Vec<Vec<Word>>, String> {
    #[derive(PartialEq)]
    enum Q {
        No,
        Single,
        Double,
    }
    let mut parts: Vec<Vec<Word>> = vec![];
    let mut step: Vec<Word> = vec![];
    let mut w = String::new();
    let mut started = false;
    let mut wildcard = false;
    let mut q = Q::No;
    let mut chars = cmd.chars().peekable();
    let dollar = || Err("variable ou expansion du shell interdite (« $ »)".to_string());
    while let Some(c) = chars.next() {
        match q {
            Q::Single if c == '\'' => q = Q::No,
            Q::Single => w.push(c),
            Q::Double => match c {
                '"' => q = Q::No,
                '$' => return dollar(),
                '\\' => match chars.next() {
                    Some(n @ ('$' | '`' | '"' | '\\')) => w.push(n),
                    Some(n) => {
                        w.push('\\');
                        w.push(n);
                    }
                    None => return Err("guillemet non fermé".into()),
                },
                _ => w.push(c),
            },
            Q::No => match c {
                ' ' | '\t' | '|' => {
                    if started {
                        step.push(Word { text: std::mem::take(&mut w), wildcard: std::mem::take(&mut wildcard) });
                        started = false;
                    }
                    if c == '|' {
                        parts.push(std::mem::take(&mut step));
                    }
                }
                '\'' => {
                    q = Q::Single;
                    started = true;
                }
                '"' => {
                    q = Q::Double;
                    started = true;
                }
                '\\' => {
                    let Some(n) = chars.next() else { return Err("barre oblique inverse en fin de commande".into()) };
                    w.push(n);
                    started = true;
                }
                '$' => return dollar(),
                '(' | ')' => return Err(format!("caractère « {c} » interdit hors guillemets")),
                '{' if !w.ends_with('@') => return Err("accolades interdites hors guillemets".into()),
                '~' if !started && !matches!(chars.peek(), None | Some('/' | ' ' | '\t' | '|')) => {
                    return Err("« ~utilisateur » interdit".into());
                }
                '*' | '?' | '[' if w.rsplit('/').next().is_some_and(|comp| comp.starts_with('.')) => {
                    return Err(format!("motif pouvant désigner un dossier parent : {w}{c}…"));
                }
                '*' | '?' | '[' => {
                    w.push(c);
                    started = true;
                    wildcard = true;
                }
                _ => {
                    w.push(c);
                    started = true;
                }
            },
        }
    }
    if q != Q::No {
        return Err("guillemet non fermé".into());
    }
    if started {
        step.push(Word { text: w, wildcard });
    }
    parts.push(step);
    Ok(parts)
}

pub(super) fn has_parent_component(t: &str) -> bool {
    t.split(['/', '\\']).any(|c| c == "..")
}

/// Fixed part of a file name pattern (`src/**/*.rs` → `src`).
pub(super) fn fixed_prefix(pattern: &str) -> String {
    let fixed: Vec<&str> = pattern.split('/').take_while(|c| !c.contains(['*', '?', '[', '{'])).collect();
    match fixed.join("/") {
        f if f.is_empty() && pattern.starts_with('/') => "/".into(),
        f if f.is_empty() => ".".into(),
        f => f,
    }
}

/// `git branch`: read-only use (no creation, deletion or renaming).
fn check_git_branch(args: &[&str]) -> Result<(), String> {
    const OPTIONS: &[&str] = &[
        "--list",
        "-l",
        "-a",
        "--all",
        "-r",
        "--remotes",
        "-v",
        "-vv",
        "--verbose",
        "--show-current",
        "--contains",
        "--no-contains",
        "--merged",
        "--no-merged",
        "--points-at",
        "--sort",
        "--format",
        "--color",
        "--no-color",
        "--column",
        "--no-column",
        "--ignore-case",
        "-i",
    ];
    const WITH_ARG: &[&str] = &["--contains", "--no-contains", "--merged", "--no-merged", "--points-at", "--sort", "--format"];
    let list = args.iter().any(|t| *t == "--list" || *t == "-l");
    let mut expect_arg = false;
    for t in args {
        if std::mem::take(&mut expect_arg) {
            continue;
        }
        if t.starts_with('-') {
            let name = t.split('=').next().unwrap_or(t);
            let short = t.strip_prefix('-').is_some_and(|g| !g.is_empty() && g.chars().all(|c| "alrvi".contains(c)));
            if !OPTIONS.contains(&name) && !short {
                return Err(format!("git branch : option non autorisée (consultation seulement) : {t}"));
            }
            expect_arg = WITH_ARG.contains(&name) && !t.contains('=');
        } else if !list {
            return Err(format!("git branch : création ou modification de branche interdite ({t})"));
        }
    }
    Ok(())
}

impl ReadOnlyPolicy {
    /// Checks a shell command: syntax, allowed command, options, then paths.
    pub(crate) fn check_command(&self, cmd: &str, cwd: &Path) -> Result<(), String> {
        let cmd = cmd.trim();
        if cmd.is_empty() {
            return Err("commande vide".into());
        }
        // Every word costs disk lookups, and the hook has to answer before the agent stops
        // waiting for it.
        if cmd.len() > MAX_COMMAND_BYTES {
            return Err(format!("commande trop longue ({MAX_COMMAND_BYTES} octets au plus)"));
        }
        for m in SHELL_META {
            if cmd.contains(m) {
                return Err(format!("caractère interdit « {} » dans la commande", m.escape_debug()));
            }
        }
        self.check_path(".", cwd).map_err(|e| format!("dossier courant refusé ({e})"))?;
        let steps = shell_words(cmd)?;
        let mut wildcards = vec![];
        for (i, words) in steps.iter().enumerate() {
            self.check_step(i, words, cwd, &mut wildcards)?;
        }
        // Last, once everything that is cheap to refuse has been: these words are looked up on disk.
        self.check_wildcards(&wildcards, cwd)
    }

    /// Checks one step of a pipeline, and collects in `wildcards` the words the shell expands.
    fn check_step<'a>(&self, i: usize, words: &'a [Word], cwd: &Path, wildcards: &mut Vec<&'a str>) -> Result<(), String> {
        let toks: Vec<&'a str> = words.iter().map(|w| w.text.as_str()).collect();
        let Some(&name) = toks.first() else { return Err("tube vide".into()) };
        let prefix_len = |a: &str| {
            let a: Vec<&str> = a.split_whitespace().collect();
            (toks.len() >= a.len() && toks[..a.len()] == a[..]).then_some(a.len())
        };
        let skip = if i == 0 {
            let n = self.base.allowed_commands.iter().filter_map(|a| prefix_len(a)).max();
            n.ok_or_else(|| format!("commande non autorisée : {}", toks.join(" ")))?
        } else if self.base.pipe_commands.iter().any(|p| p == name) {
            1
        } else {
            return Err(format!("commande non autorisée après un tube : {name}"));
        };
        let sub = if name == "git" { toks.get(1).copied().unwrap_or("") } else { "" };
        let (letters, extra) = command_rules(name, sub);
        let args = &toks[skip..];
        let mut operands = 0;
        let mut only_operands = false;
        for (word, &t) in words[skip..].iter().zip(args) {
            if t == "--" && !only_operands {
                only_operands = true;
                continue;
            }
            let option = t.starts_with('-') && t != "-";
            // Refused even after `--`: for `find`, `--` only ends the leading options and the
            // expression that follows still runs (`find -- . -delete`).
            if option && self.denied_option(t, letters, extra) {
                return Err(format!("option interdite : {t}"));
            }
            // Option or operand, the shell expands the word: what the command receives is on disk.
            if word.wildcard {
                wildcards.push(t);
            }
            if option && !only_operands {
                self.check_option_value(t, name, sub, cwd)?;
            } else {
                operands += 1;
                self.check_operand(t, name == "git", cwd)?;
            }
        }
        match (name, sub) {
            ("git", "branch") => check_git_branch(args),
            ("uniq", _) if operands > 1 => Err("uniq : un seul fichier en argument (le second serait écrit)".into()),
            _ => Ok(()),
        }
    }

    /// Value written in the same word as its option: any `--opt=value` is checked like an
    /// operand, whether or not the option is known to read a file, except for [`TEXT_OPTIONS`] and
    /// [`NAME_OPTIONS`]. Abbreviated names of those two lists are not recognized: checked like a
    /// path.
    fn check_option_value(&self, t: &str, command: &str, sub: &str, cwd: &Path) -> Result<(), String> {
        let Some(long) = t.strip_prefix("--") else {
            return match short_file_value(t, command, sub) {
                Some(v) => self.check_operand(v, false, cwd),
                None => Ok(()),
            };
        };
        match long.split_once('=') {
            Some((name, v)) if !v.is_empty() && !TEXT_OPTIONS.contains(&name) => {
                if !NAME_OPTIONS.contains(&name) {
                    self.check_operand(v, false, cwd)
                } else if let Some(p) = self.excluded_pattern(v, cwd).filter(|_| !v.starts_with('!')) {
                    Err(format!("motif visant des fichiers exclus (« {p} ») : {t}"))
                } else {
                    Ok(())
                }
            }
            _ => Ok(()),
        }
    }

    /// Refused option: exact form, `--opt=…`, abbreviation (`--out`) or letter in a group.
    fn denied_option(&self, t: &str, letters: &str, extra: &[&str]) -> bool {
        let mut denied =
            MANDATORY_DENIED_ARGUMENTS.iter().chain(extra).copied().chain(self.base.denied_arguments.iter().map(String::as_str));
        if let Some(long) = t.strip_prefix("--") {
            let name = long.split('=').next().unwrap_or(long);
            name.starts_with('-') || (!name.is_empty() && denied.any(|d| d.strip_prefix("--").is_some_and(|d| d.starts_with(name))))
        } else {
            denied.any(|d| d == t) || t[1..].chars().any(|c| letters.contains(c))
        }
    }

    /// Operand: path checked if it looks like one or exists (symbolic links resolved), and named
    /// file or pattern (`.env`, `*.pem`, `HEAD:.env` for git) outside the exclusions.
    fn check_operand(&self, t: &str, git: bool, cwd: &Path) -> Result<(), String> {
        if winpath::looks_like_path(winpath::HOST, t, git) || cwd.join(t).symlink_metadata().is_ok() {
            self.check_path(t, cwd)?;
        }
        let rev_path = if git { t.split_once(':').map(|(_, p)| p) } else { None };
        let excluded = self.excluded_pattern(t, cwd).or_else(|| rev_path.and_then(|p| self.excluded_rel(p)));
        match excluded {
            Some(p) => Err(format!("fichier exclu par les réglages du dépôt (motif « {p} ») : {t}")),
            None => Ok(()),
        }
    }
}
