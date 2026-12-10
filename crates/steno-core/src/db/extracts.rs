//! Extracts of a meeting (issue #947): saved passages of a transcript, kept as pointers to their
//! sentences (`extract_segments`) plus the passage's time range.
//!
//! What an extract shows is read from the transcript as it is now: a retranscribed sentence shows
//! its new text, a renamed speaker their new name. A sentence deleted from the transcript leaves the
//! extract. When none of the sentences it pointed at is left (a newer `.steno` file of an imported
//! meeting rewrote the transcript, with new sentence ids), the extract shows the sentences of its
//! time range instead, and [`remap_extracts`] points it at them when that transcript is written.
//! Asides and echoes are never in an extract, whichever way its sentences are found.

use super::Db;
use super::search::fts_query;
use crate::model::{Extract, ExtractSentence, SearchHit};
use crate::now_iso;
use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

/// Most sentences an extract holds.
pub const MAX_EXTRACT_SENTENCES: usize = 2_000;

/// Most characters of an extract's title or comment.
pub const MAX_EXTRACT_TITLE: usize = 500;

/// Seconds a sentence may start before an extract's range, or end after it, and still be found
/// again in it (a retranscription moves the edges of the sentences a little).
const RANGE_SLACK_S: f64 = 1.0;

/// A sentence as an extract checks it: its meeting, whether it is private, an echo, its times.
type SentenceCheck = (String, bool, bool, Option<f64>, Option<f64>);

/// Which extracts to list ([`Db::extracts`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct ExtractFilter<'a> {
    /// Only this meeting's.
    pub meeting_id: Option<&'a str>,
    /// Only those of this project's meetings.
    pub project_id: Option<i64>,
    /// Leave out confidential meetings (MCP server, third-party tools). A confidential meeting has
    /// no extract (they are deleted when it becomes so): this is a second barrier.
    pub public_only: bool,
    /// At most this many (`None`: all).
    pub limit: Option<i64>,
}

const EXTRACT_COLS: &str = "e.id, e.meeting_id, m.title, m.started_at, m.project_id, e.t0, e.t1, e.title, e.created_at, e.updated_at";

fn extract_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Extract> {
    Ok(Extract {
        id: r.get(0)?,
        meeting_id: r.get(1)?,
        meeting_title: r.get(2)?,
        meeting_started_at: r.get(3)?,
        project_id: r.get(4)?,
        t0: r.get(5)?,
        t1: r.get(6)?,
        title: r.get::<_, Option<String>>(7)?.filter(|t| !t.trim().is_empty()),
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
        sentences: vec![],
    })
}

fn sentence_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ExtractSentence> {
    Ok(ExtractSentence {
        segment_id: r.get(0)?,
        ts: r.get(1)?,
        t0: r.get(2)?,
        t1: r.get(3)?,
        speaker: r.get(4)?,
        display_name: r.get::<_, Option<String>>(5)?.filter(|n| !n.trim().is_empty()),
        text: r.get(6)?,
    })
}

const SENTENCE_COLS: &str = "s.id, s.ts, s.t0, s.t1, s.speaker, sp.display_name, s.text";
const SPEAKER_JOIN: &str = "LEFT JOIN speakers sp ON sp.meeting_id = s.meeting_id AND sp.label = s.speaker";
const SENTENCE_ORDER: &str = "ORDER BY COALESCE(s.t0, 0), s.seq";

/// The sentences of an extract as the transcript holds them now (see the module's doc).
fn sentences(c: &Connection, e: &Extract) -> rusqlite::Result<Vec<ExtractSentence>> {
    let pointers: i64 = c.query_row("SELECT COUNT(*) FROM extract_segments WHERE extract_id=?1", [e.id], |r| r.get(0))?;
    if pointers > 0 {
        let mut st = c.prepare_cached(&format!(
            "SELECT {SENTENCE_COLS} FROM extract_segments x JOIN segments s ON s.id = x.segment_id {SPEAKER_JOIN} \
             WHERE x.extract_id = ?1 AND s.private = 0 AND s.is_echo = 0 {SENTENCE_ORDER}"
        ))?;
        let rows = st.query_map([e.id], sentence_row)?;
        return rows.collect();
    }
    let (Some(t0), Some(t1)) = (e.t0, e.t1) else { return Ok(vec![]) };
    let mut st = c.prepare_cached(&format!(
        "SELECT {SENTENCE_COLS} FROM segments s {SPEAKER_JOIN} \
         WHERE s.meeting_id = ?1 AND s.private = 0 AND s.is_echo = 0 AND s.t0 IS NOT NULL \
           AND s.t0 >= ?2 AND COALESCE(s.t1, s.t0) <= ?3 {SENTENCE_ORDER}"
    ))?;
    let rows = st.query_map(params![e.meeting_id, t0 - RANGE_SLACK_S, t1 + RANGE_SLACK_S], sentence_row)?;
    rows.collect()
}

/// After a meeting's transcript was written again (new sentence ids): each of its extracts that
/// points at no sentence any more points at the sentences of its time range, asides and echoes
/// left out. An extract that kept some of its sentences keeps only those.
pub(super) fn remap_extracts(t: &Transaction<'_>, meeting_id: &str) -> rusqlite::Result<()> {
    let orphans: Vec<(i64, f64, f64)> = {
        let mut st = t.prepare(
            "SELECT e.id, e.t0, e.t1 FROM extracts e WHERE e.meeting_id=?1 AND e.t0 IS NOT NULL AND e.t1 IS NOT NULL \
             AND NOT EXISTS (SELECT 1 FROM extract_segments x WHERE x.extract_id = e.id)",
        )?;
        let rows = st.query_map([meeting_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (id, t0, t1) in orphans {
        t.execute(
            "INSERT OR IGNORE INTO extract_segments (extract_id, segment_id) \
             SELECT ?1, s.id FROM segments s WHERE s.meeting_id=?2 AND s.private=0 AND s.is_echo=0 AND s.t0 IS NOT NULL \
               AND s.t0 >= ?3 AND COALESCE(s.t1, s.t0) <= ?4",
            params![id, meeting_id, t0 - RANGE_SLACK_S, t1 + RANGE_SLACK_S],
        )?;
    }
    Ok(())
}

impl Db {
    /// Saves the sentences `segment_ids` of a meeting as an extract, with an optional title or
    /// comment (already checked: one line, [`MAX_EXTRACT_TITLE`]). Returns its id.
    ///
    /// # Errors
    ///
    /// Refused, writing nothing, for an unknown or confidential meeting, no sentence or more than
    /// [`MAX_EXTRACT_SENTENCES`], a sentence of another meeting (or unknown), and an aside sentence
    /// or an echo.
    pub(crate) fn create_extract(&self, meeting_id: &str, segment_ids: &[i64], title: Option<&str>) -> Result<i64> {
        let mut ids = segment_ids.to_vec();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            bail!("choisissez au moins une phrase pour l'extrait");
        }
        if ids.len() > MAX_EXTRACT_SENTENCES {
            bail!("un extrait a au plus {MAX_EXTRACT_SENTENCES} phrases");
        }
        self.try_tx(|t| {
            let confidential: Option<bool> =
                t.query_row("SELECT confidential <> 0 FROM meetings WHERE id=?1", [meeting_id], |r| r.get(0)).optional()?;
            match confidential {
                None => bail!("réunion introuvable"),
                Some(true) => bail!("réunion confidentielle : pas d'extrait"),
                Some(false) => {}
            }
            let (mut start, mut end) = (None::<f64>, None::<f64>);
            {
                let mut st = t.prepare("SELECT meeting_id, private <> 0, is_echo <> 0, t0, t1 FROM segments WHERE id=?1")?;
                for id in &ids {
                    let row: Option<SentenceCheck> =
                        st.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).optional()?;
                    let Some((_, private, echo, t0, t1)) = row.filter(|r| r.0 == meeting_id) else {
                        bail!("phrase introuvable dans cette réunion");
                    };
                    if private {
                        bail!("une phrase dite en aparté ne va jamais dans un extrait");
                    }
                    if echo {
                        bail!("un écho ne va pas dans un extrait");
                    }
                    if let Some(t0) = t0.filter(|t| t.is_finite()) {
                        start = Some(start.map_or(t0, |s| s.min(t0)));
                        let t1 = t1.filter(|t| t.is_finite() && *t >= t0).unwrap_or(t0);
                        end = Some(end.map_or(t1, |e| e.max(t1)));
                    }
                }
            }
            let now = now_iso();
            t.execute(
                "INSERT INTO extracts (meeting_id, t0, t1, title, created_at, updated_at) VALUES (?1,?2,?3,?4,?5,?5)",
                params![meeting_id, start, end, title.filter(|t| !t.is_empty()), now],
            )?;
            let id = t.last_insert_rowid();
            let mut st = t.prepare("INSERT INTO extract_segments (extract_id, segment_id) VALUES (?1,?2)")?;
            for s in &ids {
                st.execute(params![id, s])?;
            }
            Ok(id)
        })
    }

    /// One extract with its sentences; `None` for an unknown one.
    pub fn extract(&self, id: i64) -> Result<Option<Extract>> {
        self.with(|c| {
            let e = c
                .query_row(
                    &format!("SELECT {EXTRACT_COLS} FROM extracts e JOIN meetings m ON m.id = e.meeting_id WHERE e.id=?1"),
                    [id],
                    extract_row,
                )
                .optional()?;
            let Some(mut e) = e else { return Ok(None) };
            e.sentences = sentences(c, &e)?;
            Ok(Some(e))
        })
    }

    /// Extracts with their sentences: newest meeting first, then in the order of the transcript.
    pub fn extracts(&self, f: &ExtractFilter<'_>) -> Result<Vec<Extract>> {
        self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {EXTRACT_COLS} FROM extracts e JOIN meetings m ON m.id = e.meeting_id \
                 WHERE (?1 IS NULL OR e.meeting_id = ?1) AND (?2 IS NULL OR m.project_id = ?2) AND (NOT ?3 OR m.confidential = 0) \
                 ORDER BY unixepoch(m.started_at) DESC, m.id DESC, COALESCE(e.t0, 0), e.id LIMIT ?4"
            ))?;
            let rows = st.query_map(params![f.meeting_id, f.project_id, f.public_only, f.limit.unwrap_or(-1)], extract_row)?;
            let mut out = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            for e in &mut out {
                e.sentences = sentences(c, e)?;
            }
            Ok(out)
        })
    }

    /// Changes an extract's title or comment (`None`: none). Returns `false` for an unknown one.
    pub(crate) fn rename_extract(&self, id: i64, title: Option<&str>) -> Result<bool> {
        let n = self.with(|c| {
            c.execute("UPDATE extracts SET title=?2, updated_at=?3 WHERE id=?1", params![id, title.filter(|t| !t.is_empty()), now_iso()])
        })?;
        Ok(n > 0)
    }

    /// Deletes an extract (never its sentences). Returns its meeting, `None` for an unknown one.
    pub(crate) fn delete_extract(&self, id: i64) -> Result<Option<String>> {
        self.tx(|t| {
            let mid: Option<String> = t.query_row("SELECT meeting_id FROM extracts WHERE id=?1", [id], |r| r.get(0)).optional()?;
            t.execute("DELETE FROM extracts WHERE id=?1", [id])?;
            Ok(mid)
        })
    }

    /// The share id of an extract's `.steno` file, given the first time.
    pub(crate) fn extract_share_id(&self, id: i64) -> Result<String> {
        let fresh = uuid::Uuid::new_v4().to_string();
        self.tx(|t| {
            t.execute("UPDATE extracts SET share_id=?2 WHERE id=?1 AND share_id IS NULL", params![id, fresh])?;
            t.query_row("SELECT share_id FROM extracts WHERE id=?1", [id], |r| r.get(0))
        })
    }

    /// Extracts whose title or comment matches a search typed by the user (at most `limit`, by
    /// relevance), as search hits that open the transcript at their first sentence. Only for the
    /// user's own search screen: extracts are never sent to the agent.
    pub(crate) fn search_extracts(&self, query: &str, limit: i64, project_id: Option<i64>) -> Result<Vec<SearchHit>> {
        let Some(q) = fts_query(query) else { return Ok(vec![]) };
        self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {EXTRACT_COLS}, snippet(extracts_fts, 0, '', '', '…', 16) \
                 FROM extracts_fts JOIN extracts e ON e.id = extracts_fts.rowid JOIN meetings m ON m.id = e.meeting_id \
                 WHERE extracts_fts MATCH ?1 AND (?3 IS NULL OR m.project_id = ?3) \
                 ORDER BY bm25(extracts_fts) LIMIT ?2"
            ))?;
            let rows = st.query_map(params![q, limit, project_id], |r| Ok((extract_row(r)?, r.get::<_, String>(10)?)))?;
            let mut out = vec![];
            for row in rows {
                let (e, snippet) = row?;
                let first = sentences(c, &e)?.into_iter().next();
                out.push(SearchHit {
                    meeting_id: e.meeting_id,
                    title: e.meeting_title,
                    started_at: e.meeting_started_at,
                    kind: "extract".into(),
                    snippet,
                    ts: first.as_ref().map(|s| s.ts.clone()),
                    segment_id: first.map(|s| s.segment_id),
                    extract_id: Some(e.id),
                });
            }
            Ok(out)
        })
    }
}
