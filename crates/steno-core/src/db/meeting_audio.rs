//! Kept meeting audio (D-004): whether keeping is on for a meeting, and the encoded file once it is
//! written. The file itself lives in the data folder's `audio/` (`crate::meeting_audio`).

use super::Db;
use crate::model::MeetingAudio;
use crate::now_iso;
use anyhow::{Result, bail};
use rusqlite::{OptionalExtension, params};

/// A `meeting_audio` row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AudioRow {
    pub meeting_id: String,
    pub file: Option<String>,
    pub mime: Option<String>,
    pub bytes: u64,
    pub duration_s: f64,
    pub cuts: Vec<[f64; 2]>,
    pub error: Option<String>,
}

impl AudioRow {
    /// Keeping is on and nothing is written yet, nor failed: the recording is still needed.
    pub(crate) fn pending(&self) -> bool {
        self.file.is_none() && self.error.is_none()
    }

    /// What the interface shows.
    pub(crate) fn view(&self) -> MeetingAudio {
        let state = match (&self.file, &self.error) {
            (Some(_), _) => "kept",
            (None, Some(_)) => "failed",
            (None, None) => "on",
        };
        MeetingAudio {
            meeting_id: self.meeting_id.clone(),
            state: state.into(),
            bytes: self.bytes,
            duration_s: self.duration_s,
            mime: self.file.as_ref().and(self.mime.clone()),
            cuts: self.cuts.clone(),
            error: self.error.clone(),
            no_audio: vec![],
        }
    }
}

const COLUMNS: &str = "meeting_id, file, mime, bytes, duration_s, cuts, error";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AudioRow> {
    let cuts: String = r.get(5)?;
    Ok(AudioRow {
        meeting_id: r.get(0)?,
        file: r.get(1)?,
        mime: r.get(2)?,
        bytes: r.get::<_, i64>(3)?.max(0).cast_unsigned(),
        duration_s: r.get(4)?,
        cuts: serde_json::from_str(&cuts).unwrap_or_default(),
        error: r.get(6)?,
    })
}

impl Db {
    /// The meeting's kept audio row, if keeping is on for it.
    pub(crate) fn meeting_audio(&self, meeting_id: &str) -> Result<Option<AudioRow>> {
        self.with(|c| c.query_row(&format!("SELECT {COLUMNS} FROM meeting_audio WHERE meeting_id=?1"), [meeting_id], row).optional())
    }

    /// Turns keeping on for a meeting. Refused for a confidential meeting or one of a confidential
    /// project (D-004), and for an unknown meeting. Returns `false` when it already was on.
    pub(crate) fn keep_meeting_audio(&self, meeting_id: &str) -> Result<bool> {
        self.try_tx(|t| {
            let confidential: Option<bool> = t
                .query_row(
                    "SELECT m.confidential OR COALESCE(p.confidential, 0) FROM meetings m \
                     LEFT JOIN projects p ON p.id = m.project_id WHERE m.id=?1",
                    [meeting_id],
                    |r| r.get(0),
                )
                .optional()?;
            match confidential {
                None => bail!("réunion introuvable"),
                Some(true) => bail!("l'audio d'une réunion confidentielle n'est jamais conservé"),
                Some(false) => {}
            }
            let n =
                t.execute("INSERT OR IGNORE INTO meeting_audio (meeting_id, updated_at) VALUES (?1, ?2)", params![meeting_id, now_iso()])?;
            Ok(n > 0)
        })
    }

    /// Sentences of `meeting_id` the kept audio has nothing for: those merged from a received
    /// `.steno` file (D-004).
    pub(crate) fn segments_without_audio(&self, meeting_id: &str) -> Result<Vec<i64>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT id FROM segments WHERE meeting_id=?1 AND merged_from IS NOT NULL ORDER BY seq")?;
            st.query_map([meeting_id], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()
        })
    }

    /// Turns keeping off: the row goes. Returns the file it named, for the caller to remove.
    pub(crate) fn forget_meeting_audio(&self, meeting_id: &str) -> Result<Option<AudioRow>> {
        self.tx(|t| {
            let old = t.query_row(&format!("SELECT {COLUMNS} FROM meeting_audio WHERE meeting_id=?1"), [meeting_id], row).optional()?;
            t.execute("DELETE FROM meeting_audio WHERE meeting_id=?1", [meeting_id])?;
            Ok(old)
        })
    }

    /// Records the encoded file. Only while keeping is still on and the meeting is not confidential:
    /// `false` otherwise (turned off, deleted or made confidential meanwhile), and the caller removes
    /// the file it wrote.
    pub(crate) fn set_meeting_audio_file(
        &self,
        meeting_id: &str,
        file: &str,
        mime: &str,
        bytes: u64,
        duration_s: f64,
        cuts: &[[f64; 2]],
    ) -> Result<bool> {
        let cuts = serde_json::to_string(cuts)?;
        let n = self.with(|c| {
            c.execute(
                "UPDATE meeting_audio SET file=?2, mime=?3, bytes=?4, duration_s=?5, cuts=?6, error=NULL, updated_at=?7 \
                 WHERE meeting_id=?1 AND EXISTS (SELECT 1 FROM meetings m LEFT JOIN projects p ON p.id = m.project_id \
                 WHERE m.id=?1 AND m.confidential=0 AND COALESCE(p.confidential, 0)=0)",
                params![meeting_id, file, mime, i64::try_from(bytes).unwrap_or(i64::MAX), duration_s, cuts, now_iso()],
            )
        })?;
        Ok(n > 0)
    }

    /// Records why the audio could not be kept; the recording is then released as usual.
    pub(crate) fn set_meeting_audio_error(&self, meeting_id: &str, error: &str) -> Result<()> {
        self.with(|c| {
            c.execute("UPDATE meeting_audio SET error=?2, updated_at=?3 WHERE meeting_id=?1", params![meeting_id, error, now_iso()])
        })?;
        Ok(())
    }

    /// Ended meetings whose audio is still to be encoded (not live, not planned).
    pub(crate) fn meeting_audio_to_encode(&self) -> Result<Vec<String>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT a.meeting_id FROM meeting_audio a JOIN meetings m ON m.id = a.meeting_id \
                 WHERE a.file IS NULL AND a.error IS NULL AND m.status NOT IN ('live', 'planned')",
            )?;
            let rows = st.query_map([], |r| r.get(0))?;
            rows.collect()
        })
    }

    /// Every kept audio file name, to find the files no row names any more.
    pub(crate) fn meeting_audio_files(&self) -> Result<Vec<String>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT file FROM meeting_audio WHERE file IS NOT NULL")?;
            let rows = st.query_map([], |r| r.get(0))?;
            rows.collect()
        })
    }

    /// Transcript retention: forgets the kept audio of the meetings started before `before` (of
    /// `project` only, when given). Returns their ids, whose files the caller removes.
    pub(crate) fn forget_meeting_audio_before(&self, before: &str, project: Option<i64>) -> Result<Vec<String>> {
        self.tx(|t| {
            let ids: Vec<String> = {
                let mut st = t.prepare(
                    "SELECT a.meeting_id FROM meeting_audio a JOIN meetings m ON m.id = a.meeting_id \
                     WHERE unixepoch(m.started_at) < unixepoch(?1) AND (?2 IS NULL OR m.project_id = ?2) AND m.status <> 'live'",
                )?;
                let rows = st.query_map(params![before, project], |r| r.get(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            for id in &ids {
                t.execute("DELETE FROM meeting_audio WHERE meeting_id=?1", [id])?;
            }
            Ok(ids)
        })
    }
}
