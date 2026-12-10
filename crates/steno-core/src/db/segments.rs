//! Transcript segments, speakers and notes.

use super::Db;
use super::rows::{SEGMENT_COLS, segment_row};
use crate::model::*;
use crate::now_iso;
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

/// True if the meeting exists (checked before writing a row that refers to it, so that an unknown
/// id gets a readable error instead of SQLite's foreign key failure).
fn meeting_exists(c: &Connection, id: &str) -> rusqlite::Result<bool> {
    c.query_row("SELECT EXISTS (SELECT 1 FROM meetings WHERE id=?1)", [id], |r| r.get(0))
}

/// Segment à insérer (le `seq` est attribué par la base).
#[derive(Debug, Clone)]
pub struct NewSegment {
    pub meeting_id: String,
    pub ts: String,
    pub t0: Option<f64>,
    pub t1: Option<f64>,
    pub channel: String,
    pub speaker: String,
    pub text: String,
    pub private: bool,
    pub is_echo: bool,
}

/// A line of the notepad to insert ([`Db::insert_note`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct NewNote<'a> {
    pub meeting_id: &'a str,
    pub text: &'a str,
    pub source: &'a str,
    /// [`NOTE_TEXT`] or [`NOTE_MARK`].
    pub kind: &'a str,
    pub at_s: Option<f64>,
    pub private: bool,
    /// When it was started; now when `None`.
    pub ts: Option<&'a str>,
}

impl Db {
    // ---------------------------------------------------------------- segments

    /// Time of the meeting's last transcribed sentence, if any.
    pub(crate) fn last_segment_ts(&self, meeting_id: &str) -> Result<Option<String>> {
        self.with(|c| {
            c.query_row("SELECT ts FROM segments WHERE meeting_id=?1 ORDER BY seq DESC LIMIT 1", [meeting_id], |r| r.get(0)).optional()
        })
    }

    /// Latest end of the meeting's sentences, in seconds on the recording's timeline, if any.
    pub(crate) fn max_segment_end_s(&self, meeting_id: &str) -> Result<Option<f64>> {
        self.with(|c| c.query_row("SELECT MAX(t1) FROM segments WHERE meeting_id=?1", [meeting_id], |r| r.get(0)))
    }

    pub fn insert_segment(&self, s: &NewSegment) -> Result<Segment> {
        self.tx(|t| {
            let seq: i64 = t.query_row("SELECT COALESCE(MAX(seq),0)+1 FROM segments WHERE meeting_id=?1", [&s.meeting_id], |r| r.get(0))?;
            t.execute(
                "INSERT INTO segments (meeting_id, seq, ts, t0, t1, channel, speaker, text, private, is_echo) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![s.meeting_id, seq, s.ts, s.t0, s.t1, s.channel, s.speaker, s.text, s.private as i64, s.is_echo as i64],
            )?;
            let id = t.last_insert_rowid();
            Ok(Segment {
                id,
                meeting_id: s.meeting_id.clone(),
                seq,
                ts: s.ts.clone(),
                t0: s.t0,
                t1: s.t1,
                channel: s.channel.clone(),
                speaker: s.speaker.clone(),
                text: s.text.clone(),
                private: s.private,
                is_echo: s.is_echo,
                request_id: None,
            })
        })
    }

    pub(crate) fn get_segment(&self, id: i64) -> Result<Option<Segment>> {
        self.with(|c| c.query_row(&format!("SELECT {SEGMENT_COLS} FROM segments WHERE id=?1"), [id], segment_row).optional())
    }

    pub(crate) fn mark_echo(&self, segment_id: i64) -> Result<()> {
        self.with(|c| c.execute("UPDATE segments SET is_echo=1 WHERE id=?1", [segment_id]))?;
        Ok(())
    }

    pub(crate) fn link_segments_to_request(&self, ids: &[i64], request_id: &str) -> Result<()> {
        self.tx(|t| {
            for id in ids {
                t.execute("UPDATE segments SET request_id=?2 WHERE id=?1", params![id, request_id])?;
            }
            Ok(())
        })
    }

    pub fn segments(&self, meeting_id: &str, include_private: bool, include_echo: bool) -> Result<Vec<Segment>> {
        self.with(|c| {
            let mut sql = format!("SELECT {SEGMENT_COLS} FROM segments WHERE meeting_id=?1 ");
            if !include_private {
                sql.push_str("AND private=0 ");
            }
            if !include_echo {
                sql.push_str("AND is_echo=0 ");
            }
            // Ordre chronologique : les deux canaux arrivent avec un décalage (une longue phrase
            // du micro est enregistrée après les réponses courtes de l'appel). Une phrase sans
            // horodatage reste derrière la précédente.
            sql.push_str(
                "ORDER BY COALESCE(t0, (SELECT p.t0 FROM segments p WHERE p.meeting_id=segments.meeting_id \
                 AND p.seq < segments.seq AND p.t0 IS NOT NULL ORDER BY p.seq DESC LIMIT 1), 0), seq",
            );
            let mut st = c.prepare(&sql)?;
            let rows = st.query_map([meeting_id], segment_row)?;
            rows.collect()
        })
    }

    /// Supprime une phrase de la transcription ; renvoie l'identifiant de sa réunion.
    pub(crate) fn delete_segment(&self, segment_id: i64) -> Result<Option<String>> {
        self.with(|c| {
            let mid: Option<String> = c.query_row("SELECT meeting_id FROM segments WHERE id=?1", [segment_id], |r| r.get(0)).optional()?;
            c.execute("DELETE FROM segments WHERE id=?1", [segment_id])?;
            Ok(mid)
        })
    }

    /// Remplace le texte d'une phrase (retranscription de fin de réunion).
    pub(crate) fn set_segment_text(&self, segment_id: i64, text: &str) -> Result<()> {
        self.with(|c| {
            c.execute("UPDATE segments SET text=?2 WHERE id=?1", params![segment_id, text])?;
            Ok(())
        })
    }

    pub(crate) fn set_segment_speaker(&self, segment_id: i64, speaker: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE segments SET speaker=?2 WHERE id=?1", params![segment_id, speaker]))?;
        Ok(())
    }

    // ---------------------------------------------------------------- intervenants

    pub(crate) fn upsert_speaker(&self, meeting_id: &str, label: &str, display_name: Option<&str>) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO speakers (meeting_id, label, display_name) VALUES (?1,?2,?3) \
                 ON CONFLICT(meeting_id, label) DO UPDATE SET display_name=COALESCE(excluded.display_name, display_name)",
                params![meeting_id, label, display_name],
            )
        })?;
        Ok(())
    }

    /// # Errors
    ///
    /// Fails with « réunion introuvable » for an unknown meeting.
    pub fn rename_speaker(&self, meeting_id: &str, label: &str, display_name: &str) -> Result<()> {
        let dn = display_name.trim();
        self.try_tx(|t| {
            if !meeting_exists(t, meeting_id)? {
                anyhow::bail!("réunion introuvable");
            }
            t.execute(
                "INSERT INTO speakers (meeting_id, label, display_name) VALUES (?1,?2,?3) \
                 ON CONFLICT(meeting_id, label) DO UPDATE SET display_name=excluded.display_name",
                params![meeting_id, label, if dn.is_empty() { None } else { Some(dn) }],
            )?;
            Ok(())
        })
    }

    pub(crate) fn speakers(&self, meeting_id: &str) -> Result<Vec<Speaker>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT label, display_name FROM speakers WHERE meeting_id=?1 \
                 UNION SELECT DISTINCT speaker, NULL FROM segments WHERE meeting_id=?1 \
                   AND speaker NOT IN (SELECT label FROM speakers WHERE meeting_id=?1) \
                 ORDER BY 1",
            )?;
            let rows = st.query_map([meeting_id], |r| Ok(Speaker { label: r.get(0)?, display_name: r.get(1)? }))?;
            rows.collect()
        })
    }

    /// Tous les noms d'intervenants connus (pour les contrôles du mot d'appel).
    pub(crate) fn all_speaker_names(&self) -> Result<Vec<String>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT DISTINCT display_name FROM speakers WHERE display_name IS NOT NULL AND display_name <> ''")?;
            let rows = st.query_map([], |r| r.get(0))?;
            rows.collect()
        })
    }

    // ---------------------------------------------------------------- notes

    /// Fails with « réunion introuvable » for an unknown meeting.
    #[cfg(test)]
    pub(crate) fn add_note(&self, meeting_id: &str, text: &str, source: &str) -> Result<Note> {
        self.insert_note(&NewNote { meeting_id, text, source, kind: NOTE_TEXT, at_s: None, private: false, ts: None })
    }

    /// Adds a line of the notepad. Fails with « réunion introuvable » for an unknown meeting.
    pub(crate) fn insert_note(&self, n: &NewNote<'_>) -> Result<Note> {
        let ts = n.ts.map(str::to_string).unwrap_or_else(now_iso);
        let id = self.try_tx(|t| {
            if !meeting_exists(t, n.meeting_id)? {
                anyhow::bail!("réunion introuvable");
            }
            t.execute(
                "INSERT INTO notes (meeting_id, ts, text, source, at_s, kind, private) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![n.meeting_id, ts, n.text, n.source, n.at_s, n.kind, n.private],
            )?;
            Ok(t.last_insert_rowid())
        })?;
        Ok(Note {
            id,
            meeting_id: n.meeting_id.into(),
            ts,
            text: n.text.into(),
            source: n.source.into(),
            at_s: n.at_s,
            kind: n.kind.into(),
            private: n.private,
        })
    }

    pub fn update_note(&self, id: i64, text: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE notes SET text=?2 WHERE id=?1", params![id, text]))?;
        Ok(())
    }

    /// The meeting of a note, `None` for an unknown note.
    pub(crate) fn note_meeting(&self, id: i64) -> Result<Option<String>> {
        self.with(|c| c.query_row("SELECT meeting_id FROM notes WHERE id=?1", [id], |r| r.get(0)).optional())
    }

    pub fn delete_note(&self, id: i64) -> Result<()> {
        self.with(|c| c.execute("DELETE FROM notes WHERE id=?1", [id]))?;
        Ok(())
    }

    /// Every note of a meeting, those of asides included (the user's own view), in the order they
    /// were started.
    pub fn notes(&self, meeting_id: &str) -> Result<Vec<Note>> {
        self.with(|c| {
            let mut st =
                c.prepare("SELECT id, meeting_id, ts, text, source, at_s, kind, private FROM notes WHERE meeting_id=?1 ORDER BY ts, id")?;
            let rows = st.query_map([meeting_id], |r| {
                Ok(Note {
                    id: r.get(0)?,
                    meeting_id: r.get(1)?,
                    ts: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    text: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    source: r.get::<_, Option<String>>(4)?.unwrap_or_else(|| "user".into()),
                    at_s: r.get(5)?,
                    kind: r.get(6)?,
                    private: r.get(7)?,
                })
            })?;
            rows.collect()
        })
    }

    /// The notes that may leave the user's own view (summary, exports, shared files, MCP): without
    /// those typed during an aside, nor empty lines.
    pub fn public_notes(&self, meeting_id: &str) -> Result<Vec<Note>> {
        Ok(self.notes(meeting_id)?.into_iter().filter(|n| !n.private && (n.is_mark() || !n.text.trim().is_empty())).collect())
    }

    /// Where `now` falls on the transcript's timeline of a meeting being listened to (the base of
    /// `Segment::t0`): from the last sentence saved (its start, plus the time elapsed since it was
    /// said), else from the start of the meeting. Never negative.
    pub(crate) fn timeline_at(&self, meeting_id: &str, now: jiff::Timestamp) -> Result<Option<f64>> {
        let last: Option<(String, Option<f64>, Option<f64>)> = self.with(|c| {
            c.query_row(
                "SELECT ts, t0, t1 FROM segments WHERE meeting_id=?1 AND t0 IS NOT NULL ORDER BY t0 DESC, id DESC LIMIT 1",
                [meeting_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
        })?;
        let secs = |from: &str| steno_protocol::parse_rfc3339(from).map(|d| now.duration_since(d.timestamp()).as_secs_f64());
        if let Some((ts, Some(t0), t1)) = last
            && let Some(elapsed) = secs(&ts)
        {
            // A sentence is saved once said: `now` is at least at its end.
            return Ok(Some((t0 + elapsed.max(0.0)).max(t1.unwrap_or(t0))));
        }
        let Some(m) = self.get_meeting(meeting_id)? else { return Ok(None) };
        Ok(secs(&m.started_at).map(|s| s.max(0.0)))
    }

    /// The sentences said around `at_s` (from `before` seconds earlier to `after` seconds later),
    /// asides and echoes left out: the passage a note or a marked moment relates to.
    pub fn passage_at(&self, meeting_id: &str, at_s: f64, before: f64, after: f64) -> Result<Vec<Segment>> {
        Ok(self
            .segments(meeting_id, false, false)?
            .into_iter()
            .filter(|s| {
                let (a, b) = (s.t0.unwrap_or(f64::MIN), s.t1.or(s.t0).unwrap_or(f64::MIN));
                b >= at_s - before && a <= at_s + after
            })
            .collect())
    }
}
