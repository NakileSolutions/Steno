//! `.steno` files: a meeting, or a whole project, shared with another Sténo user (issue #539).
//! Sténo only writes and reads the file; the user passes it on as they like, nothing is sent
//! anywhere.
//!
//! Format, version 1: a zip archive (deflate) holding
//! - `manifest.json`: a [`Manifest`], whose `kind` is [`KIND_MEETING`] or [`KIND_PROJECT`];
//! - `project.json` (a `project` file only): a [`SharedProject`], the project's share id and its
//!   template (the fields of `export_project`);
//! - `meetings/<share_id>.json`: one [`SharedMeeting`] per meeting the manifest lists (one for a
//!   `meeting` file, up to [`MAX_PROJECT_MEETINGS`] for a `project` file).
//!
//! Unknown fields are ignored, so a later writer of version 1 may add some; a higher `version` is
//! refused, and so is an unknown `kind`. The file comes from someone else: [`read`] bounds its
//! size, its number of entries and what it decompresses, only reads the entries it needs, and
//! checks every field (identifiers, dates, counts, lengths, links) before anything is written.
//! Single-line fields lose their control characters and line breaks: they end up in agent
//! prompts. Multi-line texts (summary, sentences, a project's base context) keep only `\n` and
//! `\t`. Links are https only. The sender's name is free text: it is shown, never trusted. The
//! checks come from `crate::inbound`, with the limits below.
//!
//! A file may be protected by a password ([`crypt`]): the zip above, encrypted. Such a file starts
//! with [`crypt::MAGIC`]; [`unlock`] gives back the zip, which [`read`] then checks as any other.
//!
//! A `meeting` file may also be merged into one of the recipient's meetings instead of becoming a
//! new one (`merge` holds the rules of what the meeting already has).
//!
//! Several meetings or projects shared at once travel as a `.zip` of `.steno` files, one per
//! meeting or project ([`archive`]).

pub mod archive;
#[cfg(test)]
mod archive_tests;
pub mod crypt;
pub(crate) mod merge;
#[cfg(test)]
mod merge_tests;
#[cfg(test)]
mod project_tests;
#[cfg(test)]
mod tests;

use crate::inbound::list::bounded;
use crate::inbound::text::Max;
use crate::inbound::zip::{Limits, NotZip};
use crate::inbound::{self, Refusal};
use crate::model::{Meeting, Project, ProjectTemplate};
use crate::settings::{TierChoice, TierChoices};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Deserializer, Serialize};
use std::borrow::Cow;
use std::io::{Cursor, Write};
use std::path::Path;

pub use crypt::{Password, PasswordRequired, WrongPassword};

/// `format` of every `.steno` manifest.
pub const FORMAT: &str = "steno";
/// Version written, and the highest one read.
pub const VERSION: u32 = 1;
/// `kind` of a file holding one meeting.
pub const KIND_MEETING: &str = "meeting";
/// `kind` of a file holding a project: its template and its meetings.
pub const KIND_PROJECT: &str = "project";
/// Extension of the files.
pub const EXTENSION: &str = "steno";

/// Largest plain file read (bytes).
pub const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
/// Largest file taken from outside (bytes): a plain file of [`MAX_FILE_BYTES`], or a protected one
/// holding it ([`crypt::OVERHEAD`] more).
pub const MAX_INPUT_BYTES: usize = MAX_FILE_BYTES + crypt::OVERHEAD;
/// Meetings of a `project` file: a weekly meeting for 38 years, a daily one for 8.
pub const MAX_PROJECT_MEETINGS: usize = 2_000;
/// Entries of the zip archive: those of the largest `project` file (the manifest, `project.json`
/// and [`MAX_PROJECT_MEETINGS`] meetings), with room for a few more (entries the manifest does not
/// name are never read).
const MAX_ENTRIES: usize = MAX_PROJECT_MEETINGS + 100;
/// Bytes decompressed from all the entries read.
const MAX_UNZIPPED_BYTES: u64 = 128 * 1024 * 1024;
/// Bytes decompressed from `manifest.json`.
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
/// Bytes decompressed from `project.json`: a base context at its limit (60,000 characters) fits,
/// whatever its script, written as JSON.
const MAX_PROJECT_BYTES: u64 = 1024 * 1024;
const MAX_SEGMENTS: usize = 200_000;
/// Notes of a meeting.
const MAX_SHARED_NOTES: usize = 5_000;
/// Characters of a note.
const MAX_NOTE_TEXT: usize = 20_000;
/// Decisions, actions.
const MAX_ITEMS: usize = 5_000;
/// Speakers, participants.
const MAX_PEOPLE: usize = 1_000;
/// Characters of a title.
pub(crate) const MAX_TITLE: usize = 500;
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
    /// [`KIND_MEETING`] or [`KIND_PROJECT`].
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
    /// Share ids of the meetings, one `meetings/<share_id>.json` each, each listed once.
    #[serde(default, deserialize_with = "listed_meetings")]
    pub meetings: Vec<String>,
}

/// `project.json` of a `project` file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedProject {
    /// Random UUID that stays the same from one export of the project to the next.
    pub share_id: String,
    /// The fields of `export_project`: never repositories, connectors, documents, meetings or dates.
    /// Read from a file, they are narrowed when a project is made of them, as `import_project` does.
    pub template: ProjectTemplate,
}

/// `meetings/<share_id>.json`: what is shared of a meeting. Never its audio, questions, drafts,
/// context, documents, private sentences or notes, echoes or participants' emails; its notes only
/// with its transcript; its summary's references only with an https link.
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
    /// The sender's notes (only with the transcript), those typed during an aside left out. Absent
    /// from files written before notes were shared: none then.
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "shared_notes")]
    pub notes: Vec<SharedNote>,
}

/// A line of the sender's notepad (`notes`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedNote {
    /// When it was started (RFC 3339).
    pub ts: String,
    /// Seconds on the transcript's timeline (that of `SharedSegment::t0`), if written while listening.
    #[serde(default)]
    pub at_s: Option<f64>,
    /// `text` or `mark` (anything else is read as `text`).
    #[serde(default)]
    pub kind: String,
    /// Markdown as typed (a heading, a list item); may be empty for a `mark`.
    #[serde(default)]
    pub text: String,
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
    /// The project of a `project` file; `None` for a `meeting` file.
    pub project: Option<SharedProject>,
    /// In the order of the manifest.
    pub meetings: Vec<SharedMeeting>,
}

/// What a `.steno` file holds (`inspect_meeting_file`), of either kind: nothing is written.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharePreview {
    /// [`KIND_MEETING`] or [`KIND_PROJECT`].
    pub kind: String,
    pub sender: Option<String>,
    pub exported_at: String,
    pub transcript: bool,
    pub meetings: Vec<SharedMeetingPreview>,
    /// A `meeting` file: the local meeting it already is (the user's own or one imported before),
    /// if any. Always `None` for a `project` file (each meeting says it).
    pub existing: Option<ExistingMeeting>,
    /// A `project` file: its project, and the local project it already is; `None` for a `meeting`
    /// file.
    pub project: Option<SharedProjectPreview>,
    /// A `meeting` file that is not here yet: the user's meetings that took place at the same time,
    /// where it may be merged (the longest overlap first, at most 5). Empty otherwise.
    #[serde(default)]
    pub merge_candidates: Vec<MergeCandidate>,
}

/// A meeting of the user's that took place while the file's meeting did (`SharePreview::merge_candidates`):
/// neither planned nor being listened to.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MergeCandidate {
    pub meeting_id: String,
    pub title: Option<String>,
    pub started_at: String,
    pub ended_at: Option<String>,
    /// Whole seconds both meetings lasted at the same time (more than 0).
    pub overlap_seconds: u64,
    pub confidential: bool,
}

/// A `meeting` file merged into one of the user's meetings (`merge_meeting_file`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MergeOutcome {
    /// The meeting merged into: it keeps its id, title, project and confidentiality.
    pub meeting_id: String,
    /// Sentences of the file added to its transcript.
    pub sentences_added: usize,
    /// Sentences of the file it already had (left out: its own are kept).
    pub sentences_skipped_as_duplicates: usize,
    pub actions_added: usize,
    pub decisions_added: usize,
    /// Links of the summary added.
    pub refs_added: usize,
    /// A new summary was queued, as « Régénérer » queues one: only when sentences, actions or
    /// decisions were added, and for a confidential meeting only when the local AI writes it.
    pub summary_queued: bool,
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
    /// The local meeting it already is (the user's own or one imported before), if any.
    pub existing: Option<ExistingMeeting>,
}

/// The project of a `project` file, as previewed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SharedProjectPreview {
    pub share_id: String,
    pub name: String,
    /// The local project that has this share id (imported before from a file of the same project,
    /// or the user's own), if any: where the meetings go by default.
    pub existing: Option<ExistingProject>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExistingProject {
    pub project_id: i64,
    pub name: String,
    /// An archived project takes no meeting: the import then needs another target.
    pub archived: bool,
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
    /// The file is a newer export of a meeting imported (or merged) before: importing it with
    /// `update` replaces its content, or merges its new content when it was merged.
    pub newer: bool,
    /// Sender named by the file it was imported from (`None` for the user's own meeting or a file
    /// without one), to show next to the new file's before the user agrees to an update. A name is
    /// free text: it is informative only and proves nothing about who wrote either file.
    pub from: Option<String>,
    /// The file was merged into this meeting (`merge_meeting_file`): an update merges the new
    /// content of a newer export, never replaces anything.
    #[serde(default)]
    pub merged: bool,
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
    /// A meeting imported before got the content of this newer export (or, when the file was merged
    /// into it, or it took in a merge, the new content of this newer export was merged into it).
    Updated,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportOutcome {
    pub meeting_id: String,
    pub status: ImportStatus,
}

/// Where the meetings of a `project` file go (`import_project_file`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProjectTarget {
    /// A new project, made of the file's template once narrowed (as `import_project` does).
    #[default]
    New,
    /// An existing project (refused when it does not exist or is archived), whose settings stay as
    /// they are: the file's template is not used.
    Existing(i64),
}

/// How to import a `project` file (`import_project_file`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectImportOptions {
    pub target: ProjectTarget,
    /// The new project (with [`ProjectTarget::New`]) and the new meetings are confidential.
    pub confidential: bool,
    /// A newer export of a meeting imported before replaces its content, as for a `meeting` file.
    pub update: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectImportOutcome {
    pub project_id: i64,
    /// The project was created by this import ([`ProjectTarget::New`]).
    pub project_created: bool,
    /// Each meeting of the file, in its order.
    pub meetings: Vec<ImportOutcome>,
}

/// Why a meeting of a project is left out of its file.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LeftOutReason {
    /// A confidential meeting is never shared.
    Confidential,
    /// A meeting being listened to has not ended.
    Live,
}

/// A meeting of a project left out of its file, named to the sender before the file is written.
/// Planned meetings have not taken place: they are neither in the file nor listed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeftOutMeeting {
    pub meeting_id: String,
    pub title: Option<String>,
    pub started_at: String,
    pub reason: LeftOutReason,
}

/// What a project's file would hold now (`preview_project_file`): nothing is written.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectFilePreview {
    /// Meetings that would be in the file.
    pub meetings: usize,
    pub left_out: Vec<LeftOutMeeting>,
}

/// A project's `.steno` file (`export_project_file`) and the meetings left out of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFileExport {
    pub bytes: Vec<u8>,
    pub left_out: Vec<LeftOutMeeting>,
}

/// [`ProjectFileExport`] as the API answers it: the file in base64.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EncodedProjectFile {
    pub data: String,
    pub left_out: Vec<LeftOutMeeting>,
}

impl ProjectFileExport {
    /// The file in base64 ([`encode_base64`]).
    #[must_use]
    pub fn encoded(self) -> EncodedProjectFile {
        EncodedProjectFile { data: encode_base64(&self.bytes), left_out: self.left_out }
    }
}

/// Name proposed for a meeting's file: `<meeting id>.steno`.
#[must_use]
pub fn file_name(meeting: &Meeting) -> String {
    format!("{}.{EXTENSION}", meeting.id)
}

/// Name proposed for a project's file: its name in lowercase ASCII words joined by `-`
/// (`refonte-du-site.steno`), `projet-<id>.steno` for a name without a letter or a digit.
#[must_use]
pub fn project_file_name(project: &Project) -> String {
    let slug = crate::text::slugify(&project.name);
    if slug.is_empty() { format!("projet-{}.{EXTENSION}", project.id) } else { format!("{slug}.{EXTENSION}") }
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

/// Writes a `.steno` file: the manifest, the project of a `project` file, then each meeting.
pub(crate) fn write(manifest: &Manifest, project: Option<&SharedProject>, meetings: &[SharedMeeting]) -> Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut add = |name: String, json: Vec<u8>| -> Result<()> {
        zip.start_file(name, options)?;
        zip.write_all(&json)?;
        Ok(())
    };
    add("manifest.json".into(), serde_json::to_vec_pretty(manifest)?).context("écriture du fichier Sténo")?;
    if let Some(p) = project {
        add("project.json".into(), serde_json::to_vec_pretty(p)?).context("écriture du fichier Sténo")?;
    }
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
/// entries, when a meeting it lists is missing or listed twice, when a `project` file has no
/// `project.json`, and when one of the fields is invalid.
pub fn read(bytes: &[u8]) -> Result<SharedFile> {
    read_at(bytes, jiff::Timestamp::now())
}

/// [`read`], `now` being the current time (an export date further than [`MAX_CLOCK_AHEAD`] after
/// it is refused).
pub(crate) fn read_at(bytes: &[u8], now: jiff::Timestamp) -> Result<SharedFile> {
    read_counted(bytes, now).0
}

/// [`read_at`], and the bytes its reading decompressed, whether it succeeded or not: an archive of
/// `.steno` files ([`archive`]) bounds what all of its files decompress.
pub(crate) fn read_counted(bytes: &[u8], now: jiff::Timestamp) -> (Result<SharedFile>, u64) {
    if bytes.len() > MAX_FILE_BYTES {
        return (Err(too_large()), 0);
    }
    let limits = Limits { max_entries: MAX_ENTRIES, max_total_unzipped: MAX_UNZIPPED_BYTES, max_entry: MAX_UNZIPPED_BYTES };
    let mut zip = match inbound::zip::open(bytes, limits, NotZip::Refuse) {
        Ok(Some(zip)) => zip,
        Ok(None) => return (Err(anyhow!("ce fichier n'est pas un fichier Sténo")), 0),
        Err(e) => return (Err(archive_refused(e)), 0),
    };
    let file = read_entries(&mut zip, now);
    (file, zip.unzipped())
}

/// The content of a `.steno` file opened by [`read_counted`], checked.
fn read_entries(zip: &mut inbound::zip::Archive<'_>, now: jiff::Timestamp) -> Result<SharedFile> {
    let Some(raw) = entry(zip, "manifest.json", MAX_MANIFEST_BYTES)? else {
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
    if !matches!(value.get("kind").and_then(serde_json::Value::as_str), Some(KIND_MEETING | KIND_PROJECT)) {
        bail!("ce type de fichier Sténo n'est pas encore pris en charge");
    }
    let manifest = checked_manifest(serde_json::from_value(value).map_err(|e| unreadable("manifest.json", e))?, now)?;
    let project = if manifest.kind == KIND_PROJECT {
        let raw = entry(zip, "project.json", MAX_PROJECT_BYTES)?.ok_or_else(|| invalid("project.json absent".into()))?;
        let p: SharedProject = serde_json::from_slice(&raw).map_err(|e| unreadable("project.json", e))?;
        Some(checked_project(p)?)
    } else {
        None
    };
    let mut meetings = vec![];
    for id in &manifest.meetings {
        let name = format!("meetings/{id}.json");
        let raw = entry(zip, &name, MAX_UNZIPPED_BYTES)?.ok_or_else(|| invalid(format!("réunion {id} absente")))?;
        let m: SharedMeeting = serde_json::from_slice(&raw).map_err(|e| unreadable(&name, e))?;
        let m = checked_meeting(m, now)?;
        if m.share_id != *id {
            return Err(invalid("identifiant de partage invalide".into()));
        }
        meetings.push(m);
    }
    Ok(SharedFile { manifest, project, meetings })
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

/// The manifest with its fields checked: a `meeting` file lists exactly one meeting, a `project`
/// file at most [`MAX_PROJECT_MEETINGS`] (none is valid: a project shared with its template only),
/// each one once.
fn checked_manifest(mut m: Manifest, now: jiff::Timestamp) -> Result<Manifest> {
    count("meetings", m.meetings.len(), MAX_PROJECT_MEETINGS)?;
    m.meetings = m.meetings.iter().map(|id| share_id(id)).collect::<Result<_>>()?;
    if m.kind == KIND_MEETING && m.meetings.len() != 1 {
        return Err(invalid("un fichier de réunion contient une seule réunion".into()));
    }
    let mut seen = std::collections::HashSet::new();
    if let Some(twice) = m.meetings.iter().find(|id| !seen.insert(id.as_str())) {
        return Err(invalid(format!("réunion {twice} listée deux fois")));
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

/// `project.json` with every field checked: a UUID share id, a name on one line of at most 120
/// characters (as a project created by hand) and not empty, a base context of at most 60,000
/// characters (its limit) rid of control characters, the other texts on one line of at most 200
/// characters. What they mean (format, language, correlation, retention, agent) is narrowed when a
/// project is made of them, never trusted here.
fn checked_project(p: SharedProject) -> Result<SharedProject> {
    let share_id = share_id(&p.share_id)?;
    let t = p.template;
    let name = line("name", &t.name, crate::core::MAX_PROJECT_NAME_CHARS)?;
    if name.is_empty() {
        return Err(invalid("nom du projet vide".into()));
    }
    let choice = |c: TierChoice| -> Result<TierChoice> {
        Ok(TierChoice {
            agent: line("agent", &c.agent, MAX_NAME)?,
            model: line("model", &c.model, MAX_NAME)?,
            effort: line("effort", &c.effort, MAX_NAME)?,
        })
    };
    let agent = match t.agent {
        Some(a) => Some(TierChoices { search: choice(a.search)?, summary: choice(a.summary)?, quick: choice(a.quick)? }),
        None => None,
    };
    Ok(SharedProject {
        share_id,
        template: ProjectTemplate {
            name,
            context: inbound::text::checked_block("context", &t.context, Max::Chars(crate::context::MAX_CONTEXT_CHARS))
                .map_err(bad_field)?,
            template: opt_line("template", t.template, MAX_NAME)?,
            language: opt_line("language", t.language, MAX_NAME)?,
            correlation: opt_line("correlation", t.correlation, MAX_NAME)?,
            confidential: t.confidential,
            retention_days: t.retention_days,
            agent,
        },
    })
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
    count("notes", m.notes.len(), MAX_SHARED_NOTES)?;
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
    let mut notes = vec![];
    for n in m.notes {
        let text = inbound::text::checked_block("note", &n.text, Max::Chars(MAX_NOTE_TEXT)).map_err(bad_field)?;
        let kind = if n.kind == crate::model::NOTE_MARK { crate::model::NOTE_MARK } else { crate::model::NOTE_TEXT };
        if n.at_s.is_some_and(|t| !t.is_finite() || t < 0.0) {
            return Err(invalid("horodatage invalide dans notes".into()));
        }
        if kind == crate::model::NOTE_TEXT && text.trim().is_empty() {
            continue;
        }
        notes.push(SharedNote { ts: date(&n.ts, "notes")?, at_s: n.at_s, kind: kind.into(), text });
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
        notes,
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

fn listed_meetings<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    bounded(d, MAX_PROJECT_MEETINGS)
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

fn shared_notes<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    bounded(d, MAX_SHARED_NOTES)
}
