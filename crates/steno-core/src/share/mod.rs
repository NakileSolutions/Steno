//! `.steno` files: a meeting shared with another Sténo user (issue #539). Sténo only writes and
//! reads the file; the user passes it on as they like, nothing is sent anywhere.
//!
//! Format, version 1: a zip archive (deflate) holding
//! - `manifest.json`: a [`Manifest`];
//! - `meetings/<share_id>.json`: one [`SharedMeeting`] per meeting the manifest lists (one for a
//!   `meeting` file).
//!
//! Unknown fields are ignored, so a later writer of version 1 may add some; a higher `version` is
//! refused. The file comes from someone else: [`read`] bounds its size, its number of entries and
//! what it decompresses, only reads the entries it needs, and checks every field (identifiers,
//! dates, counts, lengths, links) before anything is written. Single-line fields lose their
//! control characters and line breaks: they end up in agent prompts. Multi-line texts (summary,
//! sentences) keep only `\n` and `\t`. Links are https only. The sender's name is free text: it is
//! shown, never trusted. The checks come from `crate::inbound`, with the limits below.
//!
//! A file may be protected by a password ([`crypt`]): the zip above, encrypted. Such a file starts
//! with [`crypt::MAGIC`]; [`unlock`] gives back the zip, which [`read`] then checks as any other.

pub mod crypt;
#[cfg(test)]
mod tests;

use crate::inbound::list::bounded;
use crate::inbound::text::Max;
use crate::inbound::zip::{Limits, NotZip};
use crate::inbound::{self, Refusal};
use crate::model::Meeting;
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Deserializer, Serialize};
use std::borrow::Cow;
use std::io::{Cursor, Write};
use std::path::Path;

pub use crypt::{Password, PasswordRequired};

/// `format` of every `.steno` manifest.
pub const FORMAT: &str = "steno";
/// Version written, and the highest one read.
pub const VERSION: u32 = 1;
/// `kind` of a file holding one meeting.
pub const KIND_MEETING: &str = "meeting";
/// Extension of the files.
pub const EXTENSION: &str = "steno";

/// Largest plain file read (bytes).
pub const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
/// Largest file taken from outside (bytes): a plain file of [`MAX_FILE_BYTES`], or a protected one
/// holding it ([`crypt::OVERHEAD`] more).
pub const MAX_INPUT_BYTES: usize = MAX_FILE_BYTES + crypt::OVERHEAD;
/// Entries of the zip archive.
const MAX_ENTRIES: usize = 1_000;
/// Bytes decompressed from all the entries read.
const MAX_UNZIPPED_BYTES: u64 = 128 * 1024 * 1024;
/// Bytes decompressed from `manifest.json`.
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_SEGMENTS: usize = 200_000;
/// Decisions, actions.
const MAX_ITEMS: usize = 5_000;
/// Speakers, participants.
const MAX_PEOPLE: usize = 1_000;
/// Characters of a title.
const MAX_TITLE: usize = 500;
/// Characters of a name, an owner, a due date, a provider, a model, a call app.
const MAX_NAME: usize = 200;
/// Characters of a sentence of the transcript.
const MAX_SEGMENT_TEXT: usize = 20_000;
/// Characters of a decision or an action.
const MAX_ITEM_TEXT: usize = 5_000;
/// Bytes of a summary.
const MAX_SUMMARY_BYTES: usize = 2 * 1024 * 1024;
/// References of a summary (links to code and tools).
pub(crate) const MAX_REFS: usize = 500;
/// Characters of a reference's kind or identifier (`kind`, `ref`).
pub(crate) const MAX_REF_KEY: usize = 200;
/// Characters of a reference's title.
pub(crate) const MAX_REF_TITLE: usize = 300;
/// Characters of a reference's note, or of the evidence of an action's check.
pub(crate) const MAX_NOTE: usize = 600;
/// Bytes of a link.
pub(crate) const MAX_URL: usize = 500;
/// Schemes of the links a file holds.
pub(crate) const LINK_SCHEMES: &[&str] = &["https"];
/// How far after the reader's clock an export date, or the date of an action's check, may be.
pub(crate) const MAX_CLOCK_AHEAD: jiff::SignedDuration = jiff::SignedDuration::from_hours(24);

/// `manifest.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Manifest {
    /// Always [`FORMAT`].
    pub format: String,
    pub version: u32,
    /// [`KIND_MEETING`] (other kinds come later).
    pub kind: String,
    /// When the file was written (RFC 3339, UTC): the revision of what it holds.
    pub exported_at: String,
    /// Version of Sténo that wrote it.
    #[serde(default)]
    pub app_version: String,
    /// Name of the person who shared it (`profile.name`), if they gave one.
    #[serde(default)]
    pub sender: Option<String>,
    /// The meetings come with their transcript.
    #[serde(default)]
    pub transcript: bool,
    /// Share ids of the meetings, one `meetings/<share_id>.json` each.
    #[serde(default, deserialize_with = "entries")]
    pub meetings: Vec<String>,
}

/// `meetings/<share_id>.json`: what is shared of a meeting. Never its audio, notes, questions,
/// drafts, context, documents, private sentences, echoes or participants' emails; its summary's
/// references only with an https link.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedMeeting {
    /// Random UUID that stays the same from one export of the meeting to the next.
    pub share_id: String,
    pub title: String,
    pub started_at: String,
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default)]
    pub call_app: Option<String>,
    #[serde(default)]
    pub summary: Option<SharedSummary>,
    /// Links of the summary to code and tools, each with an https link. Absent from files written
    /// before they were shared: none then.
    #[serde(default, deserialize_with = "references")]
    pub refs: Vec<SharedRef>,
    #[serde(default, deserialize_with = "items")]
    pub decisions: Vec<SharedDecision>,
    #[serde(default, deserialize_with = "items")]
    pub actions: Vec<SharedAction>,
    /// Display names by label. Sténo writes none: the names are already those of the sentences
    /// (`SharedSegment::speaker`). Read from a file, they rename those labels.
    #[serde(default, deserialize_with = "people")]
    pub speakers: Vec<SharedSpeaker>,
    /// Names only, never emails.
    #[serde(default, deserialize_with = "people")]
    pub participants: Vec<SharedParticipant>,
    /// Transcript (only when the manifest says so), private sentences and echoes left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "segments")]
    pub segments: Vec<SharedSegment>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedSummary {
    pub markdown: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedDecision {
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedAction {
    #[serde(default)]
    pub owner: Option<String>,
    pub text: String,
    #[serde(default)]
    pub due: Option<String>,
    /// `open` or `done` (anything else is read as `open`).
    #[serde(default)]
    pub status: String,
    /// The agent's last check of the action, if any (absent from files written before checks were
    /// shared).
    #[serde(default)]
    pub check: Option<SharedCheck>,
}

/// A link of the summary to code or a tool (`report_refs`). A reference without an https link is
/// never written: it may name something only the sender can reach.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedRef {
    #[serde(default)]
    pub kind: Option<String>,
    /// Identifier of what it points to (a ticket key, a commit…).
    #[serde(rename = "ref", default)]
    pub reference: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    /// An https link.
    pub url: String,
    /// The agent found it in a readable source.
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub note: Option<String>,
}

/// The agent's check of an action (`check_project_actions`): a suggestion, never applied by itself.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedCheck {
    /// `done`, `in_progress`, `not_started` or `unknown`.
    pub status: String,
    #[serde(default)]
    pub evidence: Option<String>,
    /// An https link, or none.
    #[serde(default)]
    pub url: Option<String>,
    /// When the agent checked it (RFC 3339).
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedSpeaker {
    pub label: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedParticipant {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedSegment {
    pub ts: String,
    #[serde(default)]
    pub t0: Option<f64>,
    #[serde(default)]
    pub t1: Option<f64>,
    /// Name shown for whoever said it.
    pub speaker: String,
    pub text: String,
}

/// A `.steno` file read and checked by [`read`].
#[derive(Debug, Clone, PartialEq)]
pub struct SharedFile {
    pub manifest: Manifest,
    /// In the order of the manifest.
    pub meetings: Vec<SharedMeeting>,
}

/// What a `.steno` file holds (`inspect_meeting_file`): nothing is written.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharePreview {
    pub kind: String,
    pub sender: Option<String>,
    pub exported_at: String,
    pub transcript: bool,
    pub meetings: Vec<SharedMeetingPreview>,
    /// The local meeting it already is (the user's own or one imported before), if any.
    pub existing: Option<ExistingMeeting>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedMeetingPreview {
    pub share_id: String,
    pub title: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub segments: usize,
    pub decisions: usize,
    pub actions: usize,
    /// References of the summary.
    pub refs: usize,
}

/// A `.steno` file read from a path (`open_meeting_file`): its content, so that the import uses
/// exactly what was previewed, and what it holds.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenedFile {
    /// The file as read, in base64 (what `import_meeting_file` takes).
    pub data: String,
    pub preview: SharePreview,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExistingMeeting {
    pub meeting_id: String,
    /// The file is a newer export of a meeting imported before: importing it with `update`
    /// replaces its content.
    pub newer: bool,
    /// Sender named by the file it was imported from (`None` for the user's own meeting or a file
    /// without one), to show next to the new file's before the user agrees to an update. A name is
    /// free text: it is informative only and proves nothing about who wrote either file.
    pub from: Option<String>,
}

/// How to import a `.steno` file (`import_meeting_file`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImportOptions {
    /// Project the new meeting joins (refused when it does not exist or is archived).
    pub project_id: Option<i64>,
    /// The new meeting is confidential (it also is in a confidential project).
    pub confidential: bool,
    /// A newer export of a meeting imported before replaces its content.
    pub update: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ImportStatus {
    /// A new meeting.
    Created,
    /// Already there (the user's own meeting, or imported before and not newer, or `update` not
    /// asked): nothing was written.
    Existing,
    /// A meeting imported before got the content of this newer export.
    Updated,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportOutcome {
    pub meeting_id: String,
    pub status: ImportStatus,
}

/// Name proposed for a meeting's file: `<meeting id>.steno`.
#[must_use]
pub fn file_name(meeting: &Meeting) -> String {
    format!("{}.{EXTENSION}", meeting.id)
}

/// The file's content in base64 (API answer).
#[must_use]
pub fn encode_base64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Decodes a file sent in base64. Its size is checked before decoding: an oversized file is never
/// decoded in memory.
///
/// # Errors
///
/// Fails when the text is longer than the base64 of [`MAX_INPUT_BYTES`] or is not base64.
pub fn decode_base64(data: &str) -> Result<Vec<u8>> {
    inbound::bytes::decode_base64(data, MAX_INPUT_BYTES).map_err(|e| match inbound::refusal(&e) {
        Some(Refusal::TooLarge { .. }) => too_large(),
        _ => e,
    })
}

/// The path names a `.steno` file: its extension is `steno`, whatever the case.
#[must_use]
pub fn has_extension(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// Reads the `.steno` file at `path` (a path the OS or the user gave: untrusted), with a bound
/// whatever size the file system reports: only a regular file named `*.steno` is opened (a folder,
/// a device or a pipe is refused before it is opened, so nothing blocks on it), at most
/// [`MAX_INPUT_BYTES`] are accepted and one more byte is read. Its content is not checked here:
/// [`unlock`] and [`read`] do it.
///
/// # Errors
///
/// Fails for a path without the `.steno` extension, one that is not a regular file, a file that
/// cannot be read, and a file over [`MAX_INPUT_BYTES`].
pub fn read_file(path: &Path) -> Result<Vec<u8>> {
    if !has_extension(path) {
        bail!("ce fichier n'est pas un fichier Sténo");
    }
    if !std::fs::metadata(path).with_context(|| format!("impossible de lire {}", path.display()))?.is_file() {
        bail!("ce fichier n'est pas un fichier Sténo");
    }
    let file = std::fs::File::open(path).with_context(|| format!("impossible de lire {}", path.display()))?;
    // Checked again on the opened file: the path may have been replaced in between.
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        bail!("ce fichier n'est pas un fichier Sténo");
    }
    inbound::bytes::read_bounded(file, MAX_INPUT_BYTES as u64).map_err(|e| match inbound::refusal(&e) {
        Some(Refusal::TooLarge { .. }) => too_large(),
        _ => e.context(format!("impossible de lire {}", path.display())),
    })
}

/// The file is over [`MAX_FILE_BYTES`] (plain) or [`MAX_INPUT_BYTES`] (protected).
fn too_large() -> anyhow::Error {
    anyhow!("fichier Sténo trop volumineux (plus de {} Mo)", MAX_FILE_BYTES / 1024 / 1024)
}

/// The plain file (the zip) that `bytes` hold: `bytes` themselves when the file is not protected
/// (`password` is then not used), otherwise the file decrypted with `password` ([`crypt`]). What it
/// gives back is never a protected file again: [`read`] checks it as any plain file.
///
/// # Errors
///
/// For a protected file: [`PasswordRequired`] without a password, « mot de passe incorrect ou
/// fichier endommagé » when it does not open with this one, and the refusals of its header (size,
/// version, costs) and of the password's length.
pub fn unlock<'a>(bytes: &'a [u8], password: Option<&str>) -> Result<Cow<'a, [u8]>> {
    if !crypt::is_protected(bytes) {
        return Ok(Cow::Borrowed(bytes));
    }
    let plain = crypt::decrypt(bytes, password)?;
    if crypt::is_protected(&plain) {
        bail!("ce fichier n'est pas un fichier Sténo");
    }
    Ok(Cow::Owned(plain))
}

/// The plain file `plain` protected by `password` ([`crypt`]: a key derived with Argon2id and
/// [`crypt::KdfParams::EXPORT`], then XChaCha20-Poly1305).
///
/// # Errors
///
/// Fails for a password of fewer than [`crypt::MIN_PASSWORD_CHARS`] or more than
/// [`crypt::MAX_PASSWORD_CHARS`] characters, and when the system's random generator fails.
pub fn protect(plain: &[u8], password: &str) -> Result<Vec<u8>> {
    crypt::encrypt(plain, password)
}

/// Writes a `.steno` file: the manifest, then each meeting.
pub(crate) fn write(manifest: &Manifest, meetings: &[SharedMeeting]) -> Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut add = |name: String, json: Vec<u8>| -> Result<()> {
        zip.start_file(name, options)?;
        zip.write_all(&json)?;
        Ok(())
    };
    add("manifest.json".into(), serde_json::to_vec_pretty(manifest)?).context("écriture du fichier Sténo")?;
    for m in meetings {
        add(format!("meetings/{}.json", m.share_id), serde_json::to_vec(m)?).context("écriture du fichier Sténo")?;
    }
    Ok(zip.finish().context("écriture du fichier Sténo")?.into_inner())
}

/// Reads and checks a `.steno` file (untrusted input): see the module's documentation.
///
/// # Errors
///
/// Fails when the bytes are not a Sténo file, when it comes from a newer version of Sténo or holds
/// another kind of content, when it is too large (as is or once decompressed) or has too many
/// entries, and when a meeting it lists is missing or one of its fields is invalid.
pub fn read(bytes: &[u8]) -> Result<SharedFile> {
    read_at(bytes, jiff::Timestamp::now())
}

/// [`read`], `now` being the current time (an export date further than [`MAX_CLOCK_AHEAD`] after
/// it is refused).
pub(crate) fn read_at(bytes: &[u8], now: jiff::Timestamp) -> Result<SharedFile> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(too_large());
    }
    let limits = Limits { max_entries: MAX_ENTRIES, max_total_unzipped: MAX_UNZIPPED_BYTES, max_entry: MAX_UNZIPPED_BYTES };
    let Some(mut zip) = inbound::zip::open(bytes, limits, NotZip::Refuse).map_err(archive_refused)? else {
        bail!("ce fichier n'est pas un fichier Sténo");
    };
    let Some(raw) = entry(&mut zip, "manifest.json", MAX_MANIFEST_BYTES)? else {
        bail!("ce fichier n'est pas un fichier Sténo");
    };
    // Format, version and kind first: another program's `manifest.json`, or a newer Sténo's,
    // is told apart from a damaged file.
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&raw) else {
        bail!("ce fichier n'est pas un fichier Sténo");
    };
    if value.get("format").and_then(serde_json::Value::as_str) != Some(FORMAT) {
        bail!("ce fichier n'est pas un fichier Sténo");
    }
    let Some(version) = value.get("version").and_then(serde_json::Value::as_u64).filter(|v| *v >= 1) else {
        bail!("ce fichier n'est pas un fichier Sténo");
    };
    inbound::version::check_format_version(version, VERSION)?;
    if value.get("kind").and_then(serde_json::Value::as_str) != Some(KIND_MEETING) {
        bail!("ce type de fichier Sténo n'est pas encore pris en charge");
    }
    let manifest = checked_manifest(serde_json::from_value(value).map_err(|e| unreadable("manifest.json", e))?, now)?;
    let mut meetings = vec![];
    for id in &manifest.meetings {
        let name = format!("meetings/{id}.json");
        let raw = entry(&mut zip, &name, MAX_UNZIPPED_BYTES)?.ok_or_else(|| invalid(format!("réunion {id} absente")))?;
        let m: SharedMeeting = serde_json::from_slice(&raw).map_err(|e| unreadable(&name, e))?;
        let m = checked_meeting(m, now)?;
        if m.share_id != *id {
            return Err(invalid("identifiant de partage invalide".into()));
        }
        meetings.push(m);
    }
    Ok(SharedFile { manifest, meetings })
}

/// Content of the entry `name`, decompressed up to `limit` bytes within what is left of the bytes
/// the whole read may decompress; `None` when the archive has no such entry.
fn entry(zip: &mut inbound::zip::Archive<'_>, name: &str, limit: u64) -> Result<Option<Vec<u8>>> {
    zip.entry(name, limit).map_err(|e| if inbound::refusal(&e).is_some() { archive_refused(e) } else { unreadable(name, e) })
}

/// A refusal of the archive reader, worded for a `.steno` file.
fn archive_refused(e: anyhow::Error) -> anyhow::Error {
    match inbound::refusal(&e) {
        Some(Refusal::NotZip) => anyhow!("ce fichier n'est pas un fichier Sténo"),
        Some(Refusal::TooManyEntries { count }) => anyhow!("fichier Sténo trop complexe ({count} fichiers internes)"),
        Some(Refusal::TooLarge { max }) => {
            anyhow!("fichier Sténo trop volumineux une fois décompressé (plus de {} Mo)", max.div_ceil(1024 * 1024))
        }
        None => e,
    }
}

fn invalid(detail: String) -> anyhow::Error {
    anyhow!("fichier Sténo invalide : {detail}")
}

/// A field check's refusal (it names the field), as an invalid file.
fn bad_field(e: anyhow::Error) -> anyhow::Error {
    invalid(e.to_string())
}

/// The entry `name` cannot be read or decoded. The cause may quote the file (a value of the wrong
/// type): it is cut short and kept on one line.
fn unreadable(name: &str, cause: impl std::fmt::Display) -> anyhow::Error {
    invalid(format!("contenu de {name} illisible ({})", inbound::text::single_line(&cause.to_string(), 300)))
}

fn checked_manifest(mut m: Manifest, now: jiff::Timestamp) -> Result<Manifest> {
    count("meetings", m.meetings.len(), MAX_ENTRIES)?;
    m.meetings = m.meetings.iter().map(|id| share_id(id)).collect::<Result<_>>()?;
    if m.meetings.len() != 1 {
        return Err(invalid("un fichier de réunion contient une seule réunion".into()));
    }
    let exported = inbound::date::rfc3339("exported_at", &m.exported_at).map_err(bad_field)?;
    // An export dated in the future would look newer than every later export of the meeting, and
    // keep them from updating it. A day of margin for clocks that drift.
    inbound::date::not_after("exported_at", exported, now, MAX_CLOCK_AHEAD)
        .map_err(|_too_late| invalid("date d'export dans le futur".into()))?;
    m.exported_at = exported.to_string();
    m.app_version = line("app_version", &m.app_version, MAX_NAME)?;
    m.sender = opt_line("sender", m.sender, MAX_NAME)?;
    Ok(m)
}

/// The meeting with every field checked, its single-line fields cleaned and its multi-line texts
/// rid of control characters. `now`: the reader's clock (an action's check may not be dated more
/// than [`MAX_CLOCK_AHEAD`] after it).
fn checked_meeting(m: SharedMeeting, now: jiff::Timestamp) -> Result<SharedMeeting> {
    count("refs", m.refs.len(), MAX_REFS)?;
    count("decisions", m.decisions.len(), MAX_ITEMS)?;
    count("actions", m.actions.len(), MAX_ITEMS)?;
    count("speakers", m.speakers.len(), MAX_PEOPLE)?;
    count("participants", m.participants.len(), MAX_PEOPLE)?;
    count("segments", m.segments.len(), MAX_SEGMENTS)?;
    let summary = match m.summary {
        Some(s) => Some(SharedSummary {
            markdown: inbound::text::checked_block("summary", &s.markdown, Max::Bytes(MAX_SUMMARY_BYTES)).map_err(bad_field)?,
            provider: opt_line("provider", s.provider, MAX_NAME)?,
            model: opt_line("model", s.model, MAX_NAME)?,
        }),
        None => None,
    };
    let mut refs = vec![];
    for r in m.refs {
        refs.push(SharedRef {
            kind: opt_line("refs.kind", r.kind, MAX_REF_KEY)?,
            reference: opt_line("refs.ref", r.reference, MAX_REF_KEY)?,
            title: opt_line("refs.title", r.title, MAX_REF_TITLE)?,
            url: link("refs", &r.url)?,
            verified: r.verified,
            note: opt_line("refs.note", r.note, MAX_NOTE)?,
        });
    }
    let mut decisions = vec![];
    for d in m.decisions {
        let text = line("decision", &d.text, MAX_ITEM_TEXT)?;
        if !text.is_empty() {
            decisions.push(SharedDecision { text });
        }
    }
    let mut actions = vec![];
    for a in m.actions {
        let text = line("action", &a.text, MAX_ITEM_TEXT)?;
        if text.is_empty() {
            continue;
        }
        actions.push(SharedAction {
            owner: opt_line("owner", a.owner, MAX_NAME)?,
            text,
            due: opt_line("due", a.due, MAX_NAME)?,
            status: if a.status == "done" { "done".into() } else { "open".into() },
            check: a.check.map(|c| checked_check(c, now)).transpose()?,
        });
    }
    let mut speakers = vec![];
    for s in m.speakers {
        let label = line("speaker", &s.label, MAX_NAME)?;
        let display_name = line("speaker", &s.display_name, MAX_NAME)?;
        if !label.is_empty() && !display_name.is_empty() {
            speakers.push(SharedSpeaker { label, display_name });
        }
    }
    let mut participants = vec![];
    for p in m.participants {
        let name = line("participant", &p.name, MAX_NAME)?;
        if !name.is_empty() {
            participants.push(SharedParticipant { name });
        }
    }
    let mut segments = vec![];
    for s in m.segments {
        let text = inbound::text::checked_block("segment", &s.text, Max::Chars(MAX_SEGMENT_TEXT)).map_err(bad_field)?;
        let speaker = line("speaker", &s.speaker, MAX_NAME)?;
        offsets(s.t0, s.t1)?;
        segments.push(SharedSegment {
            ts: date(&s.ts, "segments")?,
            t0: s.t0,
            t1: s.t1,
            // Without a name: one of "them", as an unnamed voice of the call.
            speaker: if speaker.is_empty() { "Eux".into() } else { speaker },
            text,
        });
    }
    let started = inbound::date::rfc3339("started_at", &m.started_at).map_err(bad_field)?;
    let ended = m.ended_at.as_deref().map(|t| inbound::date::rfc3339("ended_at", t)).transpose().map_err(bad_field)?;
    if let Some(end) = ended {
        inbound::date::not_after("started_at", started, end, jiff::SignedDuration::ZERO)
            .map_err(|_before_start| invalid("fin de réunion avant son début".into()))?;
    }
    Ok(SharedMeeting {
        share_id: share_id(&m.share_id)?,
        title: line("title", &m.title, MAX_TITLE)?,
        // Kept as written.
        started_at: m.started_at,
        ended_at: m.ended_at,
        call_app: opt_line("call_app", m.call_app, MAX_NAME)?,
        summary,
        refs,
        decisions,
        actions,
        speakers,
        participants,
        segments,
    })
}

/// An action's check: a known status, its evidence on one line, an https link or none, and a time
/// at most [`MAX_CLOCK_AHEAD`] after the reader's clock (kept as written).
fn checked_check(c: SharedCheck, now: jiff::Timestamp) -> Result<SharedCheck> {
    if crate::model::CheckStatus::parse(&c.status).is_none() {
        return Err(invalid("statut inconnu dans check".into()));
    }
    let at = inbound::date::rfc3339("check.checked_at", &c.checked_at).map_err(bad_field)?;
    inbound::date::not_after("check.checked_at", at, now, MAX_CLOCK_AHEAD).map_err(bad_field)?;
    Ok(SharedCheck {
        status: c.status,
        evidence: opt_line("check.evidence", c.evidence, MAX_NOTE)?,
        url: c.url.map(|u| link("check", &u)).transpose()?,
        checked_at: c.checked_at,
    })
}

/// An https link of at most [`MAX_URL`] bytes, trimmed (`inbound::url::checked_url`); any other
/// link is refused.
fn link(field: &str, url: &str) -> Result<String> {
    inbound::url::checked_url(url, MAX_URL, LINK_SCHEMES).ok_or_else(|| invalid(format!("lien invalide dans {field}")))
}

/// A share id: a UUID, written in its usual lowercase form.
fn share_id(id: &str) -> Result<String> {
    uuid::Uuid::parse_str(id).map(|u| u.hyphenated().to_string()).map_err(|_not_a_uuid| invalid("identifiant de partage invalide".into()))
}

/// An RFC 3339 time, kept as written.
fn date(t: &str, field: &str) -> Result<String> {
    inbound::date::rfc3339(field, t).map(|_| t.to_string()).map_err(bad_field)
}

/// Offsets of a sentence in the recording (seconds): each one absent, or finite and not negative,
/// and the end not before the start.
fn offsets(t0: Option<f64>, t1: Option<f64>) -> Result<()> {
    let valid = |t: Option<f64>| t.is_none_or(|t| t.is_finite() && t >= 0.0);
    if !valid(t0) || !valid(t1) || matches!((t0, t1), (Some(start), Some(end)) if end < start) {
        return Err(invalid("horodatage invalide dans segments".into()));
    }
    Ok(())
}

fn count(field: &str, len: usize, max: usize) -> Result<()> {
    inbound::list::checked_len(field, len, max).map_err(bad_field)
}

/// A single-line field: at most `max` characters, on one line, without control characters, trimmed.
fn line(field: &str, s: &str, max: usize) -> Result<String> {
    inbound::text::checked_line(field, s, max).map_err(bad_field)
}

/// [`line`] for an optional field; an empty one is left out.
fn opt_line(field: &str, s: Option<String>, max: usize) -> Result<Option<String>> {
    Ok(s.map(|s| line(field, &s, max)).transpose()?.filter(|s| !s.is_empty()))
}

// Bounded lists (`inbound::list::bounded`), each with its limit.

fn entries<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    bounded(d, MAX_ENTRIES)
}

fn references<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    bounded(d, MAX_REFS)
}

fn items<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    bounded(d, MAX_ITEMS)
}

fn people<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    bounded(d, MAX_PEOPLE)
}

fn segments<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    bounded(d, MAX_SEGMENTS)
}
