//! Exports d'une réunion : markdown complet (compte rendu, actions, transcription sans
//! apartés) et transcription seule (texte, sous-titres SRT / WebVTT).

use crate::db::Db;
use crate::model::Segment;
use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

mod vault;
pub use vault::AutoExportStyle;

/// Formats d'export : `markdown` (complet), `txt`, `srt`, `vtt` (transcription seule).
pub const FORMATS: [&str; 4] = ["markdown", "txt", "srt", "vtt"];

pub fn extension(format: &str) -> Result<&'static str> {
    Ok(match format {
        "markdown" => "md",
        "txt" => "txt",
        "srt" => "srt",
        "vtt" => "vtt",
        other => bail!("format d'export inconnu : {other}"),
    })
}

/// Contenu de l'export au format demandé.
/// `lang`: the interface language, for the title line (date format, untitled meeting), the fixed
/// headings and the speaker labels.
pub(crate) fn meeting_export(db: &Db, id: &str, format: &str, lang: &str) -> Result<String> {
    match format {
        "markdown" => meeting_markdown(db, id, lang),
        "txt" | "srt" | "vtt" => {
            let d = db.meeting_detail(id)?.context("réunion introuvable")?;
            let segs: Vec<Segment> = db.segments(id, false, false)?;
            let names = export_names(&d.speakers, &segs, lang);
            Ok(match format {
                "txt" => {
                    format!(
                        "{} — {}\n\n{}\n",
                        crate::report::meeting_title(&d.meeting, lang),
                        crate::report::meeting_date(&d.meeting, lang),
                        crate::prompts::transcript_with(&segs, &names, separator(lang))
                    )
                }
                "srt" => subtitles(&segs, &names, false, lang),
                _ => subtitles(&segs, &names, true, lang),
            })
        }
        other => bail!("format d'export inconnu : {other}"),
    }
}

/// Nom de fichier proposé : `2026-11-27-point-dev.md`.
pub(crate) fn file_name(db: &Db, id: &str, format: &str) -> Result<String> {
    let m = db.get_meeting(id)?.context("réunion introuvable")?;
    let date = m.started_at.get(..10).unwrap_or("reunion");
    let title = crate::text::slugify(m.title.as_deref().unwrap_or("reunion"));
    let suffix = if format == "markdown" { "" } else { "-transcription" };
    Ok(format!("{date}-{}{suffix}.{}", if title.is_empty() { "reunion" } else { &title }, extension(format)?))
}

/// Horodatage de sous-titre : `00:01:02,345` (SRT) ou `00:01:02.345` (WebVTT).
fn stamp(t: f64, vtt: bool) -> String {
    let ms = crate::text::whole((t * 1000.0).round());
    let (h, m, s, ms) = (ms / 3_600_000, (ms / 60_000) % 60, (ms / 1000) % 60, ms % 1000);
    format!("{h:02}:{m:02}:{s:02}{}{ms:03}", if vtt { '.' } else { ',' })
}

/// Sous-titres : une entrée par phrase (apartés et échos exclus), nom de l'intervenant en tête.
/// `names` holds every speaker of `segments` ([`export_names`]).
fn subtitles(segments: &[Segment], names: &HashMap<String, String>, vtt: bool, lang: &str) -> String {
    let mut out = String::new();
    if vtt {
        out.push_str("WEBVTT\n\n");
    }
    let mut n = 0;
    let mut last_end = 0.0_f64;
    for s in segments.iter().filter(|s| !s.private && !s.is_echo) {
        let t0 = s.t0.unwrap_or(last_end);
        let t1 = s.t1.unwrap_or(t0 + 2.0).max(t0 + 0.5);
        last_end = t1;
        let who = names.get(&s.speaker).cloned().unwrap_or_else(|| display_label(&s.speaker));
        n += 1;
        if vtt {
            let (who, text) = (vtt_text(&who), vtt_text(&s.text));
            out.push_str(&format!("{} --> {}\n<v {who}>{text}\n\n", stamp(t0, true), stamp(t1, true)));
        } else {
            let (who, text) = (one_line(&who), one_line(&s.text));
            out.push_str(&format!("{n}\n{} --> {}\n{who}{}{text}\n\n", stamp(t0, false), stamp(t1, false), separator(lang)));
        }
    }
    out
}

/// A subtitle text on one line: an empty line ends the cue (SRT and WebVTT).
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A WebVTT cue text or voice name: on one line (an empty line ends the cue), `&`, `<` and `>`
/// escaped (they start an escape, a tag, or end the voice annotation), and `-->`, which a cue
/// must not contain, written `→`.
fn vtt_text(text: &str) -> String {
    one_line(text).replace("-->", "→").replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// « Eux-3 » → « Intervenant 3 » (comme dans l'interface).
pub(crate) fn display_label(label: &str) -> String {
    match label.strip_prefix("Eux-") {
        Some(n) if n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty() => format!("Intervenant {n}"),
        _ => label.to_string(),
    }
}

/// A speaker label as the interface shows it, in `lang`: « Moi » → "Me", « Eux » → "Them",
/// « Salle » → "Room", « Eux-3 » → "Speaker 3"; any other label (a name) as it is.
fn export_label(label: &str, lang: &str) -> String {
    match label {
        "Moi" => crate::i18n::tr(lang, "Moi", "Me"),
        "Eux" => crate::i18n::tr(lang, "Eux", "Them"),
        "Salle" => crate::i18n::tr(lang, "Salle", "Room"),
        _ => match label.strip_prefix("Eux-") {
            Some(n) if n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty() => {
                crate::i18n::tr(lang, "Intervenant {n}", "Speaker {n}").replace("{n}", n)
            }
            _ => label.to_string(),
        },
    }
}

/// The names an export shows for the speakers of `segments`: the name given to a speaker, else
/// its label in `lang` ([`export_label`]). The agent prompts keep the French labels.
fn export_names(speakers: &[crate::model::Speaker], segments: &[Segment], lang: &str) -> HashMap<String, String> {
    let mut names = crate::prompts::speaker_names(speakers);
    for s in segments {
        if !names.contains_key(&s.speaker) {
            names.insert(s.speaker.clone(), export_label(&s.speaker, lang));
        }
    }
    names
}

/// Between a speaker and what they said: « Moi : » in French, "Me: " in English.
fn separator(lang: &str) -> &'static str {
    if lang == "en" { ": " } else { " : " }
}

pub(crate) fn meeting_markdown(db: &Db, id: &str, lang: &str) -> Result<String> {
    let d = db.meeting_detail(id)?.context("réunion introuvable")?;
    let segs = db.segments(id, false, false)?;
    markdown_with(db, &d, &segs, lang, None)
}

/// The markdown export of a meeting (`segments`: its transcript without asides or echoes). With
/// a note-vault `style`, the actions are tasks and the decisions say what they replace (see
/// [`vault`]); the YAML header is added by the caller.
fn markdown_with(
    db: &Db,
    d: &crate::model::MeetingDetail,
    segs: &[Segment],
    lang: &str,
    style: Option<&AutoExportStyle>,
) -> Result<String> {
    let m = &d.meeting;
    let date = crate::report::meeting_date(m, lang);
    let title = crate::report::meeting_title(m, lang);
    let mut out = String::new();
    match &d.report {
        Some(r) => {
            out.push_str(r.markdown.trim());
            out.push('\n');
        }
        None => {
            let none = crate::i18n::tr(lang, "pas encore de compte rendu", "no summary yet");
            out.push_str(&format!("# {title} — {date}\n\n_({none})_\n"));
        }
    }
    if let Some(style) = style {
        if let Some(body) = vault::decisions(db, d, lang)? {
            out = vault::replace_section_body(&out, "Décisions", &body)
                .unwrap_or_else(|| format!("{out}\n## {}\n{body}", crate::i18n::tr(lang, "Décisions", "Decisions")));
        }
        if !d.actions.is_empty() {
            let body = vault::actions(d, lang, style);
            out = vault::replace_section_body(&out, "Actions", &body).unwrap_or_else(|| format!("{out}\n## Actions\n{body}"));
        }
    } else if !d.actions.is_empty() && crate::report::section(&out, "Actions").is_none() {
        // An Actions section in any language (its marker, #230) already lists them.
        out.push_str("\n## Actions\n");
        // An owner is a name, or a speaker label: shown as the transcript shows that speaker.
        let speakers = crate::prompts::speaker_names(&d.speakers);
        for a in &d.actions {
            let check = if a.status == "done" { "x" } else { " " };
            let owner = a.owner.as_deref().map(|o| speakers.get(o).cloned().unwrap_or_else(|| export_label(o, lang)));
            out.push_str(&format!(
                "- [{check}] **{}** — {} — {}\n",
                owner.unwrap_or_else(|| "?".into()),
                a.text,
                a.due.clone().unwrap_or_else(|| "—".into())
            ));
        }
    }
    if !d.refs.is_empty() {
        out.push_str(&format!("\n## {}\n", crate::i18n::tr(lang, "Références", "References")));
        for r in &d.refs {
            let v = if r.verified { crate::i18n::tr(lang, "vérifié", "verified") } else { crate::i18n::tr(lang, "supposé", "assumed") };
            let link = r.url.clone().map(|u| format!(" <{u}>")).unwrap_or_default();
            out.push_str(&format!("- [{}] `{}` {}{} ({v})\n", r.kind, r.reference, r.title.clone().unwrap_or_default(), link));
        }
    }
    let names = export_names(&d.speakers, segs, lang);
    out.push_str(&notes_markdown(&db.public_notes(&d.meeting.id)?, segs, &names, lang));
    if !segs.is_empty() {
        out.push_str(&format!("\n---\n\n## {}\n\n", crate::i18n::tr(lang, "Transcription", "Transcript")));
        for line in crate::prompts::transcript_with(segs, &names, separator(lang)).lines() {
            out.push_str(line);
            out.push_str("  \n");
        }
    }
    Ok(out)
}

/// Seconds before a note (or a marked moment) in which the sentences of the passage it relates to start.
const PASSAGE_BEFORE_S: f64 = 30.0;
/// Sentences of that passage shown under the note: the last ones said before it.
const PASSAGE_SENTENCES: usize = 2;

/// The user's notes as typed (asides left out by the caller), each followed by the passage of the
/// transcript it relates to. Their headings go two levels down, under the section's.
fn notes_markdown(notes: &[crate::model::Note], segs: &[Segment], names: &HashMap<String, String>, lang: &str) -> String {
    if notes.is_empty() {
        return String::new();
    }
    let mut out = format!("\n## {}\n\n", crate::i18n::tr(lang, "Notes prises pendant la réunion", "Notes taken during the meeting"));
    for n in notes {
        let at = n.at_s.map(|t| format!(" ({})", crate::prompts::clock(Some(t)))).unwrap_or_default();
        if n.is_mark() {
            let label = n.text.trim().replace('\n', " ");
            let mark = crate::i18n::tr(lang, "Moment marqué", "Marked moment");
            out.push_str(&format!("- ⏱{at} {mark}{}\n", if label.is_empty() { String::new() } else { format!(" — {label}") }));
        } else {
            let mut lines = n.text.trim().lines().filter(|l| !l.trim().is_empty());
            let Some(first) = lines.next() else { continue };
            let level = first.len() - first.trim_start_matches('#').len();
            let first = if (1..=4).contains(&level) {
                format!("{} {}", "#".repeat(level + 2), first[level..].trim())
            } else if first.starts_with("- ") || first.starts_with("* ") || first.starts_with("  ") {
                first.to_string()
            } else {
                format!("- {first}")
            };
            out.push_str(&format!("{first}{at}\n"));
            for l in lines {
                out.push_str(&format!("{l}\n"));
            }
        }
        if let Some(at_s) = n.at_s {
            let said: Vec<&Segment> =
                segs.iter().filter(|s| s.t0.is_some_and(|t0| (at_s - PASSAGE_BEFORE_S..=at_s + 1.0).contains(&t0))).collect();
            for s in &said[said.len().saturating_sub(PASSAGE_SENTENCES)..] {
                let who = names.get(&s.speaker).cloned().unwrap_or_else(|| export_label(&s.speaker, lang));
                out.push_str(&format!("  > [{}] {who}{}{}\n", crate::prompts::clock(s.t0), separator(lang), one_line(&s.text)));
            }
        }
    }
    out
}

/// [`auto_export_as`] in the plain format: `<dir>/<id>.md`.
pub fn auto_export(db: &Db, id: &str, dir: &Path, lang: &str) -> Result<Option<PathBuf>> {
    auto_export_as(db, id, dir, lang, &AutoExportStyle::default())
}

/// Writes the automatic export of a meeting and returns its path: `<dir>/<id>.md`, or in the
/// note-vault format `<dir>/<date> <title> [<short id>].md` (see [`AutoExportStyle`]). The meeting's file
/// in the other format, and its file under an earlier name (renamed meeting), are removed.
/// Automatic export (Settings → Privacy): never a confidential meeting. Confidentiality is
/// read again before and after writing a temporary file, which is only renamed if the
/// meeting has not switched to confidential in the meantime, and once more after the rename:
/// a meeting made confidential or deleted while the file was being moved into place loses it,
/// whichever of this check and the removal that follows the switch comes last.
/// `lang`: the interface language, for the title line, the headings and the file name (see
/// `meeting_export`).
pub fn auto_export_as(db: &Db, id: &str, dir: &Path, lang: &str, style: &AutoExportStyle) -> Result<Option<PathBuf>> {
    let Some(plain) = auto_export_path(dir, id) else {
        bail!("identifiant de réunion invalide");
    };
    let confidential = || -> Result<bool> { Ok(db.get_meeting(id)?.map(|m| m.confidential).unwrap_or(true)) };
    if confidential()? {
        return Ok(None);
    }
    std::fs::create_dir_all(dir)?;
    let (md, p) = if style.vault {
        let d = db.meeting_detail(id)?.context("réunion introuvable")?;
        (vault::markdown(db, &d, lang, style)?, vault::target(dir, &d.meeting, lang)?)
    } else {
        (meeting_markdown(db, id, lang)?, plain.clone())
    };
    let tmp = dir.join(format!(".{id}.md.tmp"));
    std::fs::write(&tmp, md)?;
    if confidential()? {
        let _ = std::fs::remove_file(&tmp);
        return Ok(None);
    }
    std::fs::rename(&tmp, &p)?;
    if style.vault {
        remove_plain_export(dir, id);
    }
    vault::remove(dir, id, Some(&p));
    if confidential()? {
        remove_auto_export(dir, id);
        return Ok(None);
    }
    Ok(Some(p))
}

/// File written by [`auto_export`] for a meeting in the plain format: `<dir>/<id>.md`. `None`
/// when the id could name a file elsewhere (path separators, `..`).
pub(crate) fn auto_export_path(dir: &Path, id: &str) -> Option<PathBuf> {
    crate::paths::valid_meeting_id(id).then(|| dir.join(format!("{id}.md")))
}

/// Removes the automatic export of a meeting made confidential or deleted, in either format:
/// exactly `<dir>/<id>.md`, and the note-vault files of the meeting (name ending with
/// ` [<short id>].md`, header not naming another meeting), and nothing else in the folder.
pub(crate) fn remove_auto_export(dir: &Path, id: &str) {
    remove_plain_export(dir, id);
    vault::remove(dir, id, None);
}

/// Removes exactly `<dir>/<id>.md`.
fn remove_plain_export(dir: &Path, id: &str) {
    let Some(p) = auto_export_path(dir, id) else { return };
    match std::fs::remove_file(&p) {
        Ok(()) => tracing::info!("automatic export of meeting {id} removed"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!("automatic export of meeting {id} not removed ({}): {e}", p.display()),
    }
}

/// Writes `<dir>/<id>.<extension>` in the given format (see [`FORMATS`]) and returns the path.
/// `lang`: the interface language, for the title line (see `meeting_export`).
pub fn export_to_dir_as(db: &Db, id: &str, dir: &Path, format: &str, lang: &str) -> Result<PathBuf> {
    if !crate::paths::valid_meeting_id(id) {
        anyhow::bail!("identifiant de réunion invalide");
    }
    let ext = extension(format)?;
    std::fs::create_dir_all(dir)?;
    let p = dir.join(format!("{id}.{ext}"));
    std::fs::write(&p, meeting_export(db, id, format, lang)?)?;
    Ok(p)
}

// ---------------------------------------------------------------- extracts (issue #947)

/// An extract's sentences as transcript segments (asides and echoes are never among them), with
/// the names an export shows for their speakers.
fn extract_segments(e: &crate::model::Extract, lang: &str) -> (Vec<Segment>, HashMap<String, String>) {
    let segs: Vec<Segment> = e
        .sentences
        .iter()
        .zip(1_i64..)
        .map(|(s, seq)| Segment {
            id: s.segment_id,
            meeting_id: e.meeting_id.clone(),
            seq,
            ts: s.ts.clone(),
            t0: s.t0,
            t1: s.t1,
            channel: String::new(),
            speaker: s.speaker.clone(),
            text: s.text.clone(),
            private: false,
            is_echo: false,
            request_id: None,
        })
        .collect();
    let speakers: Vec<crate::model::Speaker> = e
        .sentences
        .iter()
        .filter(|s| s.display_name.is_some())
        .map(|s| crate::model::Speaker { label: s.speaker.clone(), display_name: s.display_name.clone() })
        .collect();
    let names = export_names(&speakers, &segs, lang);
    (segs, names)
}

/// The local clock time of a point of the meeting: its start plus `offset` seconds on the
/// transcript's timeline, else the time a sentence was saved (`ts`).
fn clock_at(started_at: &str, offset: Option<f64>, ts: Option<&str>) -> Option<jiff::ZonedDateTime> {
    let from_start = offset.filter(|t| t.is_finite() && *t >= 0.0).and_then(|t| {
        let start = steno_protocol::parse_rfc3339(started_at)?;
        let ms = i64::try_from(crate::text::whole((t * 1000.0).round())).ok()?;
        start.checked_add(jiff::SignedDuration::from_millis(ms)).ok()
    });
    from_start.or_else(|| ts.and_then(steno_protocol::parse_rfc3339))
}

/// A day as people write it: « 12 mars 2026 » in French, "12 March 2026" in English.
fn spoken_day(d: &jiff::ZonedDateTime, lang: &str) -> String {
    const FR: [&str; 12] =
        ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];
    const EN: [&str; 12] =
        ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let months = if lang == "en" { EN } else { FR };
    let month = months.get(usize::try_from(d.month()).unwrap_or(1).saturating_sub(1)).copied().unwrap_or("");
    format!("{} {month} {}", d.day(), d.year())
}

/// The clock times of an extract's passage, « 10:42–10:44 », when they are known.
pub(crate) fn extract_times(e: &crate::model::Extract) -> Option<String> {
    let (first, last) = (e.sentences.first(), e.sentences.last());
    let start = clock_at(&e.meeting_started_at, e.t0.or(first.and_then(|s| s.t0)), first.map(|s| s.ts.as_str()))?;
    let end = clock_at(&e.meeting_started_at, e.t1.or(last.and_then(|s| s.t1.or(s.t0))), last.map(|s| s.ts.as_str()));
    Some(match end {
        Some(b) => format!("{}–{}", start.strftime("%H:%M"), b.strftime("%H:%M")),
        None => start.strftime("%H:%M").to_string(),
    })
}

/// An extract's context line: « Comité hebdomadaire, 12 mars 2026, 10:42–10:44 » (the meeting's
/// title, the day, and the clock times of the passage, when they are known).
pub(crate) fn extract_context(e: &crate::model::Extract, lang: &str) -> String {
    let title = e.meeting_title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| crate::i18n::tr(lang, "Réunion", "Meeting"));
    let first = e.sentences.first();
    let start = clock_at(&e.meeting_started_at, e.t0.or(first.and_then(|s| s.t0)), first.map(|s| s.ts.as_str()))
        .or_else(|| steno_protocol::parse_rfc3339(&e.meeting_started_at));
    let mut parts = vec![crate::inbound::text::single_line(&title, 200)];
    parts.extend(start.map(|d| spoken_day(&d, lang)));
    parts.extend(extract_times(e));
    parts.join(", ")
}

/// An extract as text (`txt`) or Markdown (`markdown`), in `lang`: its title or comment if any,
/// its context line, then its sentences as the transcript export writes them.
pub(crate) fn extract_export(e: &crate::model::Extract, format: &str, lang: &str) -> Result<String> {
    let (segs, names) = extract_segments(e, lang);
    let context = extract_context(e, lang);
    let body = crate::prompts::transcript_with(&segs, &names, separator(lang));
    let empty = crate::i18n::tr(lang, "(ce passage n'est plus dans la transcription)", "(this passage is no longer in the transcript)");
    match format {
        "txt" => {
            let mut out = String::new();
            if let Some(t) = &e.title {
                out.push_str(t);
                out.push('\n');
            }
            out.push_str(&context);
            out.push_str("\n\n");
            out.push_str(if body.is_empty() { &empty } else { &body });
            out.push('\n');
            Ok(out)
        }
        "markdown" => {
            let heading = e.title.clone().unwrap_or_else(|| crate::i18n::tr(lang, "Extrait", "Extract"));
            let mut out = format!("## {heading}\n\n_{context}_\n\n");
            if body.is_empty() {
                out.push_str(&format!("_{empty}_\n"));
            }
            for line in body.lines() {
                out.push_str("> ");
                out.push_str(line);
                out.push_str("  \n");
            }
            Ok(out)
        }
        other => bail!("format d'export inconnu : {other}"),
    }
}

/// Name proposed for an extract's file: `2026-03-12-comite-hebdomadaire-extrait-1042.<ext>`.
pub(crate) fn extract_file_name(e: &crate::model::Extract, ext: &str, lang: &str) -> String {
    let date = e.meeting_started_at.get(..10).unwrap_or("reunion");
    let title = crate::text::slugify(e.meeting_title.as_deref().unwrap_or("reunion"));
    let word = crate::i18n::tr(lang, "extrait", "extract");
    let at = clock_at(&e.meeting_started_at, e.t0, e.sentences.first().map(|s| s.ts.as_str()))
        .map(|d| format!("-{}", d.strftime("%H%M")))
        .unwrap_or_default();
    format!("{date}-{}-{word}{at}.{ext}", if title.is_empty() { "reunion" } else { &title })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(t0: f64, t1: f64, speaker: &str, text: &str) -> Segment {
        Segment {
            id: 0,
            meeting_id: "m".into(),
            seq: 0,
            ts: String::new(),
            t0: Some(t0),
            t1: Some(t1),
            channel: "them".into(),
            speaker: speaker.into(),
            text: text.into(),
            private: false,
            is_echo: false,
            request_id: None,
        }
    }

    #[test]
    fn sous_titres_srt_et_vtt() {
        let mut names = HashMap::new();
        names.insert("Eux-1".to_string(), "Marie".to_string());
        let mut aparte = seg(4.0, 5.0, "Moi", "secret");
        aparte.private = true;
        let segs = vec![seg(1.5, 3.25, "Eux-1", "Bonjour."), aparte, seg(3661.0, 3662.0, "Eux-2", "Oui.")];
        let srt = subtitles(&segs, &names, false, "fr");
        assert!(srt.starts_with("1\n00:00:01,500 --> 00:00:03,250\nMarie : Bonjour.\n"));
        assert!(srt.contains("2\n01:01:01,000 --> 01:01:02,000\nIntervenant 2 : Oui."));
        assert!(!srt.contains("secret"));
        let vtt = subtitles(&segs, &names, true, "fr");
        assert!(vtt.starts_with("WEBVTT\n\n00:00:01.500 --> 00:00:03.250\n<v Marie>Bonjour."));
    }

    /// WebVTT: `<`, `&`, `>` and `-->` in a sentence or a speaker's name do not cut the cue (#214).
    #[test]
    fn webvtt_escapes_cue_text_and_voice() {
        let mut names = HashMap::new();
        names.insert("Eux-1".to_string(), "R&D <x>\nbis".to_string());
        let segs = vec![seg(1.0, 2.0, "Eux-1", " a < b & c --> d\n\nsuite ")];
        let vtt = subtitles(&segs, &names, true, "fr");
        assert_eq!(vtt, "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n<v R&amp;D &lt;x&gt; bis>a &lt; b &amp; c → d suite\n\n");
        // SRT has no markup: the text is only put on one line.
        assert_eq!(subtitles(&segs, &names, false, "fr"), "1\n00:00:01,000 --> 00:00:02,000\nR&D <x> bis : a < b & c --> d suite\n\n");
    }

    /// The export adds the meeting's actions when the summary has no Actions section, not when it
    /// has one in another language (#230).
    #[test]
    fn actions_added_once_whatever_the_summary_language() {
        let db = Db::open_in_memory().unwrap();
        let meeting = |id: &str| crate::model::Meeting {
            id: id.into(),
            title: Some("Lenkungsausschuss".into()),
            title_source: Some("user".into()),
            started_at: "2026-11-23T09:30:00+01:00".into(),
            ended_at: None,
            status: "done".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        };
        let summaries = [
            (
                "de",
                "# Lenkungsausschuss\n\n## Maßnahmen — wer / was / bis wann <!-- Actions — who / what / due -->\n- **Lena** — Notiz schreiben — Freitag\n",
                0,
            ),
            ("fr", "# Comité\n\n## Actions — qui / quoi / échéance\n- **Lena** — Notiz schreiben — Freitag\n", 0),
            ("none", "# Comité\n\n## Décisions\n- Garder Postgres\n", 1),
        ];
        for (id, md, added) in summaries {
            db.insert_meeting(&meeting(id)).unwrap();
            db.save_report(id, md, None, None, false).unwrap();
            db.add_action(id, Some("Lena"), "Notiz schreiben", Some("Freitag")).unwrap();
            let out = meeting_markdown(&db, id, "fr").unwrap();
            assert_eq!(out.matches("\n## Actions\n").count(), added, "{id}: {out}");
            assert_eq!(out.matches("Notiz schreiben").count(), 1, "{id}: {out}");
        }
    }

    /// Exports follow the interface language: headings, reference status and speaker labels, as
    /// the interface shows them; a speaker's name stays as it is (#213).
    #[test]
    fn exports_follow_the_interface_language() {
        let db = Db::open_in_memory().unwrap();
        db.insert_meeting(&crate::model::Meeting {
            id: "m".into(),
            title: Some("Revue Nova".into()),
            title_source: Some("user".into()),
            started_at: "2026-11-23T09:30:00+01:00".into(),
            ended_at: None,
            status: "done".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        })
        .unwrap();
        for (t0, speaker, text) in [
            (1.0, "Moi", "On garde le verrou."),
            (6.0, "Eux-2", "Je relance le support."),
            (12.0, "Eux-1", "D'accord."),
            (18.0, "Salle", "Merci."),
        ] {
            let channel = if speaker == "Moi" { "me" } else { "them" };
            let s = crate::db::NewSegment {
                meeting_id: "m".into(),
                ts: "2026-11-23T09:30:01+01:00".into(),
                t0: Some(t0),
                t1: Some(t0 + 2.0),
                channel: channel.into(),
                speaker: speaker.into(),
                text: text.into(),
                private: false,
                is_echo: false,
            };
            db.insert_segment(&s).unwrap();
        }
        db.upsert_speaker("m", "Eux-1", Some("Lina")).unwrap();
        db.save_report("m", "# Revue Nova\n\n## Summary\nThe lock stays.\n", None, None, false).unwrap();
        db.add_action("m", Some("Eux-2"), "Relancer le support", None).unwrap();
        db.add_action("m", Some("Eux-1"), "Relire la note", None).unwrap();
        db.with(|c| {
            c.execute(
                "INSERT INTO report_refs (meeting_id, kind, ref, verified) VALUES ('m', 'ticket', 'NOVA-1', 1), ('m', 'ticket', 'NOVA-2', 0)",
                [],
            )
        })
        .unwrap();

        let md = meeting_export(&db, "m", "markdown", "en").unwrap();
        for expected in [
            "## References\n",
            "`NOVA-1`  (verified)",
            "`NOVA-2`  (assumed)",
            "**Speaker 2** — Relancer le support",
            "**Lina** — Relire la note",
            "## Transcript\n",
            "[00:01] Me: On garde le verrou.",
            "[00:06] Speaker 2: Je relance le support.",
            "[00:12] Lina: D'accord.",
            "[00:18] Room: Merci.",
        ] {
            assert!(md.contains(expected), "{expected:?} missing from {md}");
        }
        for french in ["Références", "vérifié", "supposé", "Intervenant", "Moi", "Salle", "## Transcription"] {
            assert!(!md.contains(french), "{french:?} in {md}");
        }
        let txt = meeting_export(&db, "m", "txt", "en").unwrap();
        assert!(txt.contains("[00:01] Me: On garde le verrou.\n[00:06] Speaker 2: Je relance le support."), "{txt}");
        let srt = meeting_export(&db, "m", "srt", "en").unwrap();
        assert!(
            srt.contains("\nMe: On garde le verrou.\n") && srt.contains("\nSpeaker 2: Je relance") && srt.contains("\nRoom: Merci."),
            "{srt}"
        );
        let vtt = meeting_export(&db, "m", "vtt", "en").unwrap();
        assert!(vtt.contains("<v Me>On garde") && vtt.contains("<v Speaker 2>Je relance") && vtt.contains("<v Lina>D'accord."), "{vtt}");

        // French stays as it was.
        let md = meeting_export(&db, "m", "markdown", "fr").unwrap();
        for expected in [
            "## Références\n",
            "(vérifié)",
            "(supposé)",
            "**Intervenant 2**",
            "## Transcription\n",
            "[00:01] Moi : On garde",
            "[00:18] Salle : Merci.",
        ] {
            assert!(md.contains(expected), "{expected:?} missing from {md}");
        }
        assert!(meeting_export(&db, "m", "srt", "fr").unwrap().contains("\nIntervenant 2 : Je relance"));
    }

    #[test]
    fn formats_connus() {
        for f in FORMATS {
            assert!(extension(f).is_ok());
        }
        assert!(extension("pdf").is_err());
    }
}
