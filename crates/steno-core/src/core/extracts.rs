//! Extracts of a meeting (issue #947): a passage of the transcript, or the passage around a marked
//! moment, saved to keep or to pass on. Nothing leaves the computer by itself: the user copies an
//! extract or saves it as a file (text, Markdown, `.steno`) and hands it to whom they like.

use super::Core;
use crate::db::{ExtractFilter, MAX_EXTRACT_TITLE};
use crate::events::CoreEvent;
use crate::inbound;
use crate::model::Extract;
use anyhow::{Context, Result, bail};
use std::path::Path;

/// The passage a marked moment saves as an extract: the sentences said from this many seconds
/// before the mark…
pub const MARK_BEFORE_S: f64 = 30.0;
/// …to this many seconds after it.
pub const MARK_AFTER_S: f64 = 30.0;

/// Formats an extract is exported in as text ([`Core::export_extract`]).
pub const EXTRACT_FORMATS: [&str; 2] = ["txt", "markdown"];

/// An extract's title or comment as typed: one line, at most [`MAX_EXTRACT_TITLE`] characters;
/// `None` when empty.
fn checked_title(title: Option<&str>) -> Result<Option<String>> {
    let Some(t) = title else { return Ok(None) };
    let t = inbound::text::checked_line("titre de l'extrait", t, MAX_EXTRACT_TITLE)?;
    Ok(Some(t).filter(|t| !t.is_empty()))
}

impl Core {
    /// Extracts of a meeting (`meeting_id`) or of a project's meetings (`project_id`), all of them
    /// without either: newest meeting first, then in the order of the transcript.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be read.
    pub fn list_extracts(&self, meeting_id: Option<&str>, project_id: Option<i64>) -> Result<Vec<Extract>> {
        self.inner.db.extracts(&ExtractFilter { meeting_id, project_id, ..Default::default() })
    }

    /// Saves a passage of a meeting as an extract: the sentences `segment_ids`, or, with `note_id`,
    /// the sentences around that marked moment (from [`MARK_BEFORE_S`] before it to
    /// [`MARK_AFTER_S`] after; its label is the title when none is given). `title`: an optional
    /// one-line title or comment.
    ///
    /// # Errors
    ///
    /// Refused for an unknown or confidential meeting, an aside sentence or an echo, a sentence of
    /// another meeting, no sentence, a note that is not a marked moment of this meeting (or one
    /// typed during an aside), and a title over [`MAX_EXTRACT_TITLE`] characters.
    pub fn create_extract(&self, meeting_id: &str, segment_ids: &[i64], note_id: Option<i64>, title: Option<&str>) -> Result<Extract> {
        let db = &self.inner.db;
        let mut title = checked_title(title)?;
        let ids = match note_id {
            None => segment_ids.to_vec(),
            Some(nid) => {
                let note = db.notes(meeting_id)?.into_iter().find(|n| n.id == nid).context("moment marqué introuvable")?;
                if !note.is_mark() || note.private {
                    bail!("seul un moment marqué hors aparté peut devenir un extrait");
                }
                let at = note.at_s.context("ce moment marqué n'a pas d'heure dans la transcription")?;
                if title.is_none() {
                    title = checked_title(Some(&inbound::text::single_line(&note.text, MAX_EXTRACT_TITLE)))?;
                }
                let ids: Vec<i64> = db.passage_at(meeting_id, at, MARK_BEFORE_S, MARK_AFTER_S)?.into_iter().map(|s| s.id).collect();
                if ids.is_empty() {
                    bail!("aucune phrase transcrite autour de ce moment");
                }
                ids
            }
        };
        let id = db.create_extract(meeting_id, &ids, title.as_deref())?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        db.extract(id)?.context("extrait introuvable")
    }

    /// Changes an extract's title or comment (empty: none).
    ///
    /// # Errors
    ///
    /// Refused for an unknown extract and a title over [`MAX_EXTRACT_TITLE`] characters.
    pub fn rename_extract(&self, id: i64, title: &str) -> Result<Extract> {
        let title = checked_title(Some(title))?;
        if !self.inner.db.rename_extract(id, title.as_deref())? {
            bail!("extrait introuvable");
        }
        self.inner.db.extract(id)?.context("extrait introuvable")
    }

    /// Deletes an extract; the transcript keeps its sentences.
    ///
    /// # Errors
    ///
    /// Refused for an unknown extract.
    pub fn delete_extract(&self, id: i64) -> Result<()> {
        if self.inner.db.delete_extract(id)?.is_none() {
            bail!("extrait introuvable");
        }
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// An extract as text (`txt`) or Markdown (`markdown`), with its context line (meeting, date,
    /// clock times), in the interface language. Never an aside sentence.
    ///
    /// # Errors
    ///
    /// Refused for an unknown extract or format.
    pub fn export_extract(&self, id: i64, format: &str) -> Result<String> {
        let e = self.inner.db.extract(id)?.context("extrait introuvable")?;
        crate::export::extract_export(&e, format, self.inner.lang())
    }

    /// Name proposed when an extract is saved as a file: `2026-03-12-weekly-committee-extrait-1042.md`.
    ///
    /// # Errors
    ///
    /// Refused for an unknown extract or format.
    pub fn extract_file_name(&self, id: i64, format: &str) -> Result<String> {
        let e = self.inner.db.extract(id)?.context("extrait introuvable")?;
        let ext = if format == "steno" { "steno" } else { crate::export::extension(format)? };
        Ok(crate::export::extract_file_name(&e, ext, self.inner.lang()))
    }

    /// Writes [`Core::export_extract`] at `path`, chosen by the user in the save window.
    ///
    /// # Errors
    ///
    /// As [`Core::export_extract`], and when the file cannot be written.
    pub fn write_extract_export(&self, id: i64, format: &str, path: &Path) -> Result<()> {
        std::fs::write(path, self.export_extract(id, format)?).with_context(|| format!("écriture de {}", path.display()))
    }
}
