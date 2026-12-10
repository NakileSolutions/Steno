//! Note-vault format of the automatic export (Obsidian and similar, #942): a readable file name
//! that keeps the meeting's short id (`2026-12-04 Weekly committee [a1b2c3].md`), a YAML header,
//! optional `[[wikilinks]]` to the project and the participants, actions as tasks, and the
//! decisions that replace earlier ones said in the text.
//!
//! A file belongs to a meeting when its name ends with ` [<short id>].md` and its header does
//! not name another meeting (`steno_id`). Removal ([`remove`]) takes every such file of the
//! meeting, a file whose header was edited away included: never fewer files than the plain
//! format's exact-name rule, and never the file of another meeting whose short id is the same.

use super::export_label;
use crate::db::Db;
use crate::model::{Meeting, MeetingDetail, Segment};
use anyhow::{Result, bail};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Longest title part of a file name, in bytes: the whole name stays far below the 255-byte
/// limit of common file systems.
const MAX_TITLE_BYTES: usize = 120;

/// Bytes read at the start of a file to find its header.
const HEADER_BYTES: u64 = 8192;

/// Names a file may not take on Windows (with or without an extension): a vault synced there
/// must open everywhere.
const RESERVED_NAMES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4",
    "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// How the automatic export writes its files (Settings → Privacy → Automatic export).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoExportStyle {
    /// Note-vault format; `false`: the plain `<id>.md` files.
    pub vault: bool,
    /// `[[wikilinks]]` to the project and the participants (note-vault format only).
    pub wikilinks: bool,
    /// The user's name (Settings → Profile), for « Moi »; `None` when not given.
    pub me: Option<String>,
}

impl AutoExportStyle {
    pub fn from_settings(s: &crate::settings::Settings) -> Self {
        AutoExportStyle {
            vault: s.privacy.auto_export_vault,
            wikilinks: s.privacy.auto_export_wikilinks,
            me: Some(s.profile.name.trim().to_string()).filter(|n| !n.is_empty()),
        }
    }
}

/// Short id of a meeting, kept in its file name: 6 hexadecimal digits of the SHA-256 of its id.
pub(crate) fn short_id(id: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(id.as_bytes()).iter().take(3).map(|b| format!("{b:02x}")).collect()
}

/// End of every file name of the meeting: ` [<short id>].md`.
fn name_suffix(id: &str) -> String {
    format!(" [{}].md", short_id(id))
}

/// A title as a part of a file name, safe on every system and in a wikilink: no path separator,
/// no character Windows or a link refuses (`: * ? " < > | [ ] # ^`), no control character,
/// spaces collapsed, no leading or trailing dot or space, at most [`MAX_TITLE_BYTES`] bytes, never
/// a reserved name.
pub(crate) fn safe_title(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        let c = if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '[' | ']' | '#' | '^') {
            ' '
        } else {
            c
        };
        if c.is_whitespace() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
    let mut end = out.len().min(MAX_TITLE_BYTES);
    while !out.is_char_boundary(end) {
        end -= 1;
    }
    out.truncate(end);
    let out = out.trim_matches(|c: char| c == ' ' || c == '.').to_string();
    if RESERVED_NAMES.contains(&out.to_lowercase().as_str()) { format!("_{out}") } else { out }
}

/// `YYYY-MM-DD` of the meeting's start (its own time zone), `None` when it does not start with one.
fn day(m: &Meeting) -> Option<&str> {
    let d = m.started_at.get(..10)?;
    let b = d.as_bytes();
    (b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })).then_some(d)
}

/// File name of the meeting, before its short id: `2026-12-04 Weekly committee`.
fn base_name(m: &Meeting, lang: &str) -> String {
    let title = Some(safe_title(&crate::report::meeting_title(m, lang)))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| crate::i18n::tr(lang, "Réunion", "Meeting"));
    match day(m) {
        Some(d) => format!("{d} {title}"),
        None => title,
    }
}

/// `n`-th candidate name: `<base> [<short>].md`, then `<base> (2) [<short>].md`…
fn candidate(base: &str, id: &str, n: u32) -> String {
    if n == 1 { format!("{base}{}", name_suffix(id)) } else { format!("{base} ({n}){}", name_suffix(id)) }
}

/// Whose a file is, by the `steno_id` of its YAML header.
#[derive(Debug, PartialEq, Eq)]
enum Owner {
    This,
    Other,
    /// No header, or no `steno_id` in it (edited by the user).
    Unknown,
}

/// Owner of a regular file (`None`: missing, a folder or a link, never one the export wrote).
fn owner(path: &Path, id: &str) -> Option<Owner> {
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let mut head = Vec::new();
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(HEADER_BYTES).read_to_end(&mut head);
    }
    Some(match header_id(&String::from_utf8_lossy(&head)) {
        Some(v) if v == id => Owner::This,
        Some(_) => Owner::Other,
        None => Owner::Unknown,
    })
}

/// `steno_id` of a YAML header (`---` … `---` at the start of the file).
fn header_id(text: &str) -> Option<String> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    for line in lines {
        let line = line.trim_end();
        if line == "---" {
            break;
        }
        if let Some(v) = line.strip_prefix("steno_id:") {
            return Some(v.trim().trim_matches(|c| c == '"' || c == '\'').to_string());
        }
    }
    None
}

/// The meeting's files in `dir` (direct children only): name ending with ` [<short id>].md`,
/// regular file, header not naming another meeting.
fn files_of(dir: &Path, id: &str) -> Vec<PathBuf> {
    let suffix = name_suffix(id);
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.ends_with(&suffix)))
        .map(|e| e.path())
        .filter(|p| owner(p, id).is_some_and(|o| o != Owner::Other))
        .collect()
}

/// Where the meeting's file goes: the first candidate name that is free or already the meeting's.
/// A file of another meeting (same short id, same title and day) or a folder keeps its name.
pub(super) fn target(dir: &Path, m: &Meeting, lang: &str) -> Result<PathBuf> {
    let base = base_name(m, lang);
    for n in 1..=100 {
        let p = dir.join(candidate(&base, &m.id, n));
        match std::fs::symlink_metadata(&p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(p),
            _ if owner(&p, &m.id).is_some_and(|o| o != Owner::Other) => return Ok(p),
            _ => {}
        }
    }
    bail!("aucun nom de fichier libre pour l'export automatique de la réunion {}", m.id)
}

/// Removes the meeting's note-vault files, except `keep` (the one just written).
pub(super) fn remove(dir: &Path, id: &str, keep: Option<&Path>) {
    if !crate::paths::valid_meeting_id(id) {
        return;
    }
    for p in files_of(dir, id).into_iter().filter(|p| Some(p.as_path()) != keep) {
        match std::fs::remove_file(&p) {
            Ok(()) => tracing::info!("automatic export of meeting {id} removed"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!("automatic export of meeting {id} not removed ({}): {e}", p.display()),
        }
    }
}

/// A YAML string: double-quoted, escaped as JSON (a subset of YAML).
fn yaml(s: &str) -> String {
    serde_json::Value::String(s.to_string()).to_string()
}

/// `[[name]]` with the characters a link target refuses removed, or the name as it is without
/// links (or when nothing is left of it).
fn link(name: &str, wikilinks: bool) -> String {
    let target: String = name.chars().filter(|c| !matches!(c, '[' | ']' | '|' | '#' | '^')).collect();
    let target = target.split_whitespace().collect::<Vec<_>>().join(" ");
    if wikilinks && !target.is_empty() { format!("[[{target}]]") } else { name.to_string() }
}

/// A speaker label (« Moi », « Eux », « Salle », « Eux-3 »), not a person's name.
fn is_label(s: &str) -> bool {
    matches!(s, "Moi" | "Eux" | "Salle") || s.strip_prefix("Eux-").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// A person's name for a speaker label or an action owner: the name given to the speaker, the
/// user's name for « Moi », the owner as written when it is a name; `None` for an unnamed label.
fn person(label: &str, names: &std::collections::HashMap<String, String>, style: &AutoExportStyle) -> Option<String> {
    if let Some(n) = names.get(label) {
        return Some(n.clone());
    }
    match label {
        "Moi" => style.me.clone(),
        l if is_label(l) || l.trim().is_empty() => None,
        l => Some(l.trim().to_string()),
    }
}

/// People who spoke outside the asides (`segments` holds no aside), in order of first speech; the
/// named speakers when the transcript is gone (retention).
fn participants(d: &MeetingDetail, segments: &[Segment], style: &AutoExportStyle) -> Vec<String> {
    let names = crate::prompts::speaker_names(&d.speakers);
    let labels: Vec<&str> = if segments.is_empty() {
        d.speakers.iter().map(|s| s.label.as_str()).collect()
    } else {
        segments.iter().map(|s| s.speaker.as_str()).collect()
    };
    let mut out: Vec<String> = vec![];
    for l in labels {
        if let Some(p) = person(l, &names, style)
            && !out.contains(&p)
        {
            out.push(p);
        }
    }
    out
}

/// Minutes between the start and the end, when both are known.
fn duration_minutes(m: &Meeting) -> Option<i64> {
    let start = steno_protocol::parse_rfc3339(&m.started_at)?;
    let end = steno_protocol::parse_rfc3339(m.ended_at.as_deref()?)?;
    let s = end.timestamp().as_second() - start.timestamp().as_second();
    (s > 0).then_some((s + 30) / 60)
}

/// The YAML header: `date`, `project`, `participants`, `tags`, `duration` (minutes), `steno_id`.
fn front_matter(db: &Db, d: &MeetingDetail, segments: &[Segment], style: &AutoExportStyle) -> Result<String> {
    let m = &d.meeting;
    let mut out = String::from("---\n");
    if let Some(day) = day(m) {
        out.push_str(&format!("date: {day}\n"));
    }
    let project = match m.project_id {
        Some(p) => db.get_project(p)?.map(|p| p.name),
        None => None,
    };
    if let Some(p) = &project {
        out.push_str(&format!("project: {}\n", yaml(&link(p, style.wikilinks))));
    }
    let people = participants(d, segments, style);
    if people.is_empty() {
        out.push_str("participants: []\n");
    } else {
        out.push_str("participants:\n");
        for p in &people {
            out.push_str(&format!("  - {}\n", yaml(&link(p, style.wikilinks))));
        }
    }
    out.push_str("tags:\n  - steno\n");
    // A tag is letters, digits, `-` (the slug), and not only digits.
    if let Some(tag) = project.as_deref().map(crate::text::slugify).filter(|t| t.chars().any(|c| c.is_ascii_alphabetic())) {
        out.push_str(&format!("  - {tag}\n"));
    }
    if let Some(min) = duration_minutes(m) {
        out.push_str(&format!("duration: {min}\n"));
    }
    out.push_str(&format!("steno_id: {}\n---\n\n", yaml(&m.id)));
    Ok(out)
}

/// Actions as tasks: `- [ ] who: what (due)`, `- [x]` once done; the owner linked when it is a
/// person.
pub(super) fn actions(d: &MeetingDetail, lang: &str, style: &AutoExportStyle) -> String {
    let names = crate::prompts::speaker_names(&d.speakers);
    let mut out = String::new();
    for a in &d.actions {
        let check = if a.status == "done" { "x" } else { " " };
        let who = a.owner.as_deref().filter(|o| !o.trim().is_empty()).map(|o| match person(o, &names, style) {
            Some(p) => link(&p, style.wikilinks),
            None => export_label(o, lang),
        });
        let who = who.map(|w| format!("{w}: ")).unwrap_or_default();
        let due = a.due.as_deref().filter(|d| !d.trim().is_empty()).map(|d| format!(" ({d})")).unwrap_or_default();
        out.push_str(&format!("- [{check}] {who}{}{due}\n", a.text.trim()));
    }
    out
}

/// A quotation in `lang`: « … » in French, “…” otherwise.
fn quoted(text: &str, lang: &str) -> String {
    if lang == "fr" || lang.is_empty() { format!("« {} »", text.trim()) } else { format!("“{}”", text.trim()) }
}

/// The decisions of the meeting, each saying the earlier decision it replaces, or that a later
/// meeting replaced it. `None` when there is nothing to say. A decision of a meeting now
/// confidential is never quoted.
pub(super) fn decisions(db: &Db, d: &MeetingDetail, lang: &str) -> Result<Option<String>> {
    let earlier = db.decisions_replaced_in(&d.meeting.id)?;
    let own: Vec<_> = d.decisions.iter().filter(|x| !x.text.trim().is_empty()).collect();
    if own.is_empty() && earlier.is_empty() {
        return Ok(None);
    }
    let mut used = vec![false; earlier.len()];
    let mut out = String::new();
    let from = |title: &Option<String>, started_at: &str| {
        let m = Meeting {
            id: String::new(),
            title: title.clone(),
            title_source: None,
            started_at: started_at.to_string(),
            ended_at: None,
            status: String::new(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        };
        format!("{}, {}", crate::report::meeting_title(&m, lang), crate::report::meeting_date(&m, lang))
    };
    for dec in own {
        let mut line = match (&dec.replaced_in, &dec.replaced_by) {
            (Some(mid), by) => match db.get_meeting(mid)?.filter(|m| !m.confidential) {
                Some(m) => {
                    let by = by.as_deref().map(|b| format!(" {}", quoted(b, lang))).unwrap_or_default();
                    format!(
                        "- ~~{}~~ — {}{by} ({})",
                        dec.text.trim(),
                        crate::i18n::tr(lang, "remplacée par", "replaced by"),
                        from(&m.title, &m.started_at)
                    )
                }
                None => format!("- ~~{}~~ — {}", dec.text.trim(), crate::i18n::tr(lang, "remplacée depuis", "replaced since")),
            },
            (None, _) => format!("- {}", dec.text.trim()),
        };
        for (i, e) in earlier.iter().enumerate() {
            if !used[i] && e.by.trim() == dec.text.trim() {
                used[i] = true;
                line.push_str(&format!(
                    " — {} {} ({})",
                    crate::i18n::tr(lang, "remplace", "replaces"),
                    quoted(&e.text, lang),
                    from(&e.meeting_title, &e.meeting_started_at)
                ));
            }
        }
        out.push_str(&line);
        out.push('\n');
    }
    for (e, _) in earlier.iter().zip(&used).filter(|(_, u)| !**u) {
        out.push_str(&format!(
            "- {} {} ({})\n",
            crate::i18n::tr(lang, "Remplace la décision", "Replaces the decision"),
            quoted(&e.text, lang),
            from(&e.meeting_title, &e.meeting_started_at)
        ));
    }
    Ok(Some(out))
}

/// `md` with the body of its `## <heading_prefix…>` section (see `report::heading_is`) replaced by
/// `body`; `None` when it has no such section.
pub(super) fn replace_section_body(md: &str, heading_prefix: &str, body: &str) -> Option<String> {
    let mut out = String::new();
    // 0: before the section, 1: inside, 2: after.
    let mut state = 0;
    for line in md.lines() {
        let t = line.trim_start();
        let heading = t.starts_with("## ") || t.starts_with("# ");
        if state == 1 {
            if !heading {
                continue;
            }
            out.push('\n');
            state = 2;
        }
        out.push_str(line);
        out.push('\n');
        if state == 0 && t.starts_with("## ") && crate::report::heading_is(t.trim_start_matches('#').trim(), heading_prefix) {
            out.push_str(body.trim_end());
            out.push('\n');
            state = 1;
        }
    }
    (state != 0).then_some(out)
}

/// The whole note: YAML header, then the export's markdown with actions as tasks and decisions
/// that say what they replace.
pub(super) fn markdown(db: &Db, d: &MeetingDetail, lang: &str, style: &AutoExportStyle) -> Result<String> {
    let segments = db.segments(&d.meeting.id, false, false)?;
    let mut out = front_matter(db, d, &segments, style)?;
    out.push_str(&super::markdown_with(db, d, &segments, lang, Some(style))?);
    Ok(out)
}

#[cfg(test)]
#[path = "vault_tests.rs"]
mod tests;
