//! Windows paths for the policy hook (docs/spikes.md, S6).
//!
//! The functions here are pure: they take the path text and a [`Flavour`], never the disk, so
//! that the Windows rules are unit-tested on every system. The hook applies the [`HOST`] flavour:
//! [`Flavour::Windows`] only when built for Windows. Every Windows form the hook does not
//! understand is refused: UNC and device paths, drive-relative paths, alternate data streams,
//! device names, short (8.3) names, and names Windows would silently change.

/// How path text is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flavour {
    /// macOS and Linux: `/` separates names, any other character belongs to a name.
    Posix,
    /// Windows, native (`C:\x`, `C:/x`, `\\?\C:\x`) and as Git Bash writes it (`/c/x`).
    Windows,
}

/// Flavour of the system the hook runs on.
pub(crate) const HOST: Flavour = if cfg!(windows) { Flavour::Windows } else { Flavour::Posix };

/// A Windows path once checked: an absolute path on a drive, or a path relative to the working
/// folder. `.` is dropped; `..` is kept, to be resolved against the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WinPath {
    /// Uppercase drive letter of an absolute path.
    pub drive: Option<char>,
    pub parts: Vec<String>,
}

impl WinPath {
    /// Native text of the path (`C:\a\b`, `a\b`), for the system to resolve.
    pub(crate) fn native(&self) -> String {
        let rest = self.parts.join("\\");
        match self.drive {
            Some(d) => format!("{d}:\\{rest}"),
            None if rest.is_empty() => ".".into(),
            None => rest,
        }
    }
}

/// Device names: Windows opens the device whatever the folder and extension (`dir\NUL.txt`).
const DEVICE_NAMES: &[&str] = &["con", "prn", "aux", "nul", "conin$", "conout$", "clock$"];

/// Reads a Windows path, refusing what the hook cannot check:
/// - `\\server\share`, `//server/share`, `\\.\…`, `\\?\UNC\…`, `\\?\Volume{…}` and any other
///   network or device path; `\\?\` is accepted before a drive only (`canonicalize` writes it);
/// - a path relative to a drive (`C:x`) or to the current drive (`\x`), and a `/x` path of Git
///   Bash that is not a drive (`/usr`, `/tmp`: folders of Git's own installation);
/// - in any name: a `:` (alternate data stream, `key.pem::$DATA`), a device name with or
///   without extension (`NUL`, `com1.txt`), a trailing dot or space (dropped by Windows, so
///   `key.pem.` opens `key.pem`), a short name (`KEYFIL~1.PEM`), and the characters Windows
///   forbids in names (`<`, `>`, `"`, `|`, control characters).
///
/// `/c/x` (Git Bash) reads as `C:\x`. `*` and `?` are left in names: they are wildcards there.
pub(crate) fn parse_windows(text: &str) -> Result<WinPath, String> {
    parse(text, true)
}

/// [`parse_windows`] without the checks on names, for a path the system wrote: the working
/// folder, a readable folder, a path once resolved (`canonicalize` writes long names, and the
/// part it could not resolve went through [`parse_windows`] first).
pub(crate) fn parse_resolved(text: &str) -> Result<WinPath, String> {
    parse(text, false)
}

fn parse(text: &str, check_names: bool) -> Result<WinPath, String> {
    let refused = |why: &str| Err(format!("Windows path refused ({why}): {}", crate::text::truncate(text, 120)));
    if text.chars().any(|c| c.is_control() || "<>\"|".contains(c)) {
        return refused("character not allowed in a Windows path");
    }
    let mut drive = None;
    let rest = if let Some(verbatim) = text.strip_prefix(r"\\?\") {
        // Verbatim: Windows neither normalizes `..` nor treats `/` as a separator.
        let Some((d, rest)) = drive_prefix(verbatim) else { return refused("network or device path") };
        if !(rest.is_empty() || rest.starts_with('\\')) || rest.contains('/') {
            return refused("network or device path");
        }
        if rest.split('\\').any(|c| c == "." || c == "..") {
            return refused("`.` or `..` in a verbatim path");
        }
        drive = Some(d);
        rest
    } else if text.starts_with(['/', '\\']) && text[1..].starts_with(['/', '\\']) {
        return refused("network or device path");
    } else if let Some((d, rest)) = drive_prefix(text) {
        if !rest.starts_with(['/', '\\']) {
            return refused("path relative to a drive");
        }
        drive = Some(d);
        rest
    } else if let Some(after) = text.strip_prefix('/') {
        // Git Bash: `/c` and `/c/…` are drive C:. Anything else under `/` is Git's own folders.
        let mut chars = after.chars();
        match (chars.next(), chars.next()) {
            (Some(d), None | Some('/')) if d.is_ascii_alphabetic() => {
                drive = Some(d.to_ascii_uppercase());
                &after[1..]
            }
            _ => return refused("not a drive (Git Bash folder)"),
        }
    } else if text.starts_with('\\') {
        return refused("path relative to the current drive");
    } else {
        text
    };
    let mut parts = vec![];
    for name in rest.split(['/', '\\']).filter(|c| !c.is_empty() && *c != ".") {
        if check_names
            && name != ".."
            && let Err(why) = check_name(name)
        {
            return refused(&why);
        }
        parts.push(name.to_string());
    }
    Ok(WinPath { drive, parts })
}

/// `C:` at the start of `text`: the uppercase letter and what follows the colon.
fn drive_prefix(text: &str) -> Option<(char, &str)> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(d), Some(':')) if d.is_ascii_alphabetic() => Some((d.to_ascii_uppercase(), &text[2..])),
        _ => None,
    }
}

/// A device name with or without extension (`NUL`, `com1.txt`, `Aux .log`).
fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ').to_lowercase();
    let numbered = ["com", "lpt"].iter().any(|d| {
        stem.strip_prefix(d).is_some_and(|n| n.chars().count() == 1 && n.chars().all(|c| c.is_ascii_digit() || "¹²³".contains(c)))
    });
    numbered || DEVICE_NAMES.contains(&stem.as_str())
}

/// Why Windows would not open a name as written, or open something else.
fn check_name(name: &str) -> Result<(), String> {
    if name.contains(':') {
        return Err("`:` in a name (alternate data stream)".into());
    }
    if name.ends_with(['.', ' ']) {
        return Err("name ending with a dot or a space".into());
    }
    if is_device_name(name) {
        return Err("device name".into());
    }
    if name.split('~').skip(1).any(|after| after.starts_with(|c: char| c.is_ascii_digit())) {
        return Err("short (8.3) name".into());
    }
    Ok(())
}

/// Path of `path` relative to the first of `roots` that holds it, with `/` between names, or
/// `None` when none does. Both are paths as the system resolved them (`\\?\C:\…`): the drive
/// letter is compared without case, the names exactly, since the disk wrote them (a folder can
/// be case-sensitive on Windows; another case resolves to the case on disk). `..` is resolved
/// by name. A path that [`parse_resolved`] refuses is refused; a root it refuses holds nothing.
pub(crate) fn relative_to_roots(path: &str, roots: &[&str]) -> Result<Option<String>, String> {
    let path = lexical(parse_resolved(path)?);
    if path.drive.is_none() {
        return Err(format!("Windows path not absolute once resolved: {}", path.native()));
    }
    let rel = roots.iter().filter_map(|r| parse_resolved(r).ok().map(lexical)).find_map(|root| {
        let inside = root.drive.is_some()
            && root.drive == path.drive
            && root.parts.len() <= path.parts.len()
            && root.parts.iter().zip(&path.parts).all(|(a, b)| a == b);
        inside.then(|| path.parts[root.parts.len()..].join("/"))
    });
    Ok(rel)
}

/// `..` resolved by name, as Windows does for a path that is not verbatim.
fn lexical(mut p: WinPath) -> WinPath {
    let mut parts: Vec<String> = vec![];
    for part in std::mem::take(&mut p.parts) {
        if part == ".." {
            if parts.pop().is_none() && p.drive.is_none() {
                parts.push(part);
            }
        } else {
            parts.push(part);
        }
    }
    p.parts = parts;
    p
}

/// Path relative to a repository as the exclusions see it. On Windows: `/` between names, and
/// each name as the file it opens (`key.pem::$DATA` and `key.pem.` both open `key.pem`), so
/// that no spelling slips past `*.pem`. Unchanged on macOS and Linux, where they are other files.
pub(crate) fn exclusion_view(flavour: Flavour, rel: &str) -> std::borrow::Cow<'_, str> {
    match flavour {
        Flavour::Posix => rel.into(),
        Flavour::Windows => rel
            .split(['/', '\\'])
            .map(|name| name.split(':').next().unwrap_or(name).trim_end_matches(['.', ' ']))
            .collect::<Vec<_>>()
            .join("/")
            .into(),
    }
}

/// Does a command word name a path to check even when nothing exists there? On Windows also a
/// drive, a `\`, outside `git` (where `HEAD:src/x` names a revision) any `:`, and a device name
/// (`NUL`, `com1.txt`): the device opens from any folder, and the disk has no file to look up.
pub(crate) fn looks_like_path(flavour: Flavour, t: &str, git: bool) -> bool {
    let posix = t.starts_with('/') || t.starts_with('~') || super::shell::has_parent_component(t);
    match flavour {
        Flavour::Posix => posix,
        Flavour::Windows => posix || t.contains('\\') || drive_prefix(t).is_some() || (!git && t.contains(':')) || is_device_name(t),
    }
}

/// Where a wildcard word starts on Windows, given its `/`-separated components: the drive root
/// and how many components it takes (`C:/x/*` and `/c/x/*` start at `C:\`), or `None` for a
/// relative word. A `\`, or a `:` anywhere but in a leading drive, is refused: the hook could
/// not expand the word as the shell would.
pub(crate) fn wildcard_root(components: &[&str]) -> Result<Option<(String, usize)>, String> {
    let refused = || Err(format!("Windows wildcard refused: {}", crate::text::truncate(&components.join("/"), 120)));
    if components.iter().any(|c| c.contains('\\')) {
        return refused();
    }
    let root = match components {
        [first, ..] if first.len() == 2 && drive_prefix(first).is_some() => drive_prefix(first).map(|(d, _)| (format!("{d}:\\"), 1)),
        ["", d, ..] if d.len() == 1 && d.chars().all(|c| c.is_ascii_alphabetic()) => Some((format!("{}:\\", d.to_ascii_uppercase()), 2)),
        _ => None,
    };
    let skip = root.as_ref().map_or(0, |(_, n)| *n);
    if components[skip..].iter().any(|c| c.contains(':')) {
        return refused();
    }
    Ok(root)
}
