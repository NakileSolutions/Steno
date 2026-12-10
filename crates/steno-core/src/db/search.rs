//! Full-text search.

use super::Db;
use crate::model::*;
use anyhow::Result;
use rusqlite::params;

/// Transforme une saisie libre en requête FTS5 sûre (préfixes, ET implicite).
pub(super) fn fts_query(input: &str) -> Option<String> {
    let toks: Vec<String> = input
        .split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
        // "-" and "_" are separators for unicode61: a token made only of them is an empty
        // phrase, and `""*` is an FTS5 syntax error.
        .filter(|t| t.chars().any(char::is_alphanumeric))
        .map(|t| format!("\"{}\"*", t.replace('"', "")))
        .collect();
    if toks.is_empty() { None } else { Some(toks.join(" ")) }
}

/// Whether `input` holds a word a full-text search can look for (at least one letter or digit).
/// An empty or punctuation-only query has none, and must not be read as "no text filter".
pub fn has_search_terms(input: &str) -> bool {
    fts_query(input).is_some()
}

/// Requête FTS5 « au moins un des mots significatifs » (questions en langage naturel).
pub(super) fn fts_query_any(input: &str) -> Option<String> {
    const STOP: &[&str] = &[
        "les", "des", "une", "est", "que", "qui", "quoi", "quel", "quelle", "quels", "quelles", "pour", "sur", "dans", "avec", "par",
        "pas", "plus", "aux", "ont", "fait", "faire", "été", "etait", "decide", "décidé", "dit", "comment", "pourquoi", "quand", "où",
        "nous", "vous", "ils", "elle", "cette", "ces", "son", "ses", "leur", "the", "and",
    ];
    let toks: Vec<String> = input
        .split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
        .filter(|t| t.chars().count() >= 3 && t.chars().any(char::is_alphanumeric) && !STOP.contains(&t.to_lowercase().as_str()))
        .map(|t| format!("\"{}\"*", t.replace('"', "")))
        .collect();
    if toks.is_empty() { None } else { Some(toks.join(" OR ")) }
}

impl Db {
    // ---------------------------------------------------------------- recherche

    /// Full-text search in transcripts and notes (asides excluded) and summaries, for the user
    /// themselves (confidential meetings included).
    pub fn search(&self, query: &str, limit: i64) -> Result<Vec<SearchHit>> {
        self.search_in(query, limit, None)
    }

    /// [`Db::search`] limited to one project's meetings (`None`: all of them). The user's own
    /// search also finds their extracts by title or comment (`extract` hits, last).
    pub fn search_in(&self, query: &str, limit: i64, project_id: Option<i64>) -> Result<Vec<SearchHit>> {
        let Some(q) = fts_query(query) else { return Ok(vec![]) };
        let mut hits = self.search_fts(&q, limit, true, project_id)?;
        hits.extend(self.search_extracts(query, limit, project_id)?);
        Ok(hits)
    }

    /// Full-text search without confidential meetings (MCP server, third-party tools).
    pub fn search_public(&self, query: &str, limit: i64) -> Result<Vec<SearchHit>> {
        self.search_public_in(query, limit, None)
    }

    /// [`Db::search_public`] limited to one project's meetings (`None`: all of them).
    pub fn search_public_in(&self, query: &str, limit: i64, project_id: Option<i64>) -> Result<Vec<SearchHit>> {
        let Some(q) = fts_query(query) else { return Ok(vec![]) };
        self.search_fts(&q, limit, false, project_id)
    }

    /// "At least one word" search for natural-language questions. The excerpts go to the AI
    /// agent: never a confidential meeting.
    pub fn search_relevant(&self, question: &str, limit: i64) -> Result<Vec<SearchHit>> {
        self.search_relevant_in(question, limit, RequestScope::AllMeetings)
    }

    /// [`Db::search_relevant`] in the meetings the request may draw from.
    pub fn search_relevant_in(&self, question: &str, limit: i64, scope: RequestScope) -> Result<Vec<SearchHit>> {
        let Some(q) = fts_query_any(question) else { return Ok(vec![]) };
        self.search_fts(&q, limit, false, scope.project_id())
    }

    fn search_fts(&self, q: &str, limit: i64, include_confidential: bool, project_id: Option<i64>) -> Result<Vec<SearchHit>> {
        self.with(|c| {
            let mut out = vec![];
            let mut st = c.prepare(
                "SELECT s.meeting_id, m.title, m.started_at, snippet(segments_fts, 0, '', '', '…', 16), s.ts, s.id \
                 FROM segments_fts JOIN segments s ON s.id = segments_fts.rowid JOIN meetings m ON m.id = s.meeting_id \
                 WHERE segments_fts MATCH ?1 AND s.private = 0 AND s.is_echo = 0 AND (?3 OR m.confidential = 0) \
                   AND (?4 IS NULL OR m.project_id = ?4) \
                 ORDER BY bm25(segments_fts) LIMIT ?2",
            )?;
            let rows = st.query_map(params![q, limit, include_confidential, project_id], |r| {
                Ok(SearchHit {
                    meeting_id: r.get(0)?,
                    title: r.get(1)?,
                    started_at: r.get(2)?,
                    kind: "segment".into(),
                    snippet: r.get(3)?,
                    ts: r.get(4)?,
                    segment_id: Some(r.get(5)?),
                    extract_id: None,
                })
            })?;
            for h in rows {
                out.push(h?);
            }
            // The user's notes, those typed during an aside left out.
            let mut st = c.prepare(
                "SELECT n.meeting_id, m.title, m.started_at, snippet(notes_fts, 0, '', '', '…', 16), n.ts \
                 FROM notes_fts JOIN notes n ON n.id = notes_fts.rowid JOIN meetings m ON m.id = n.meeting_id \
                 WHERE notes_fts MATCH ?1 AND n.private = 0 AND (?3 OR m.confidential = 0) \
                   AND (?4 IS NULL OR m.project_id = ?4) \
                 ORDER BY bm25(notes_fts) LIMIT ?2",
            )?;
            let rows = st.query_map(params![q, limit, include_confidential, project_id], |r| {
                Ok(SearchHit {
                    meeting_id: r.get(0)?,
                    title: r.get(1)?,
                    started_at: r.get(2)?,
                    kind: "note".into(),
                    snippet: r.get(3)?,
                    ts: r.get(4)?,
                    segment_id: None,
                    extract_id: None,
                })
            })?;
            for h in rows {
                out.push(h?);
            }
            let mut st = c.prepare(
                "SELECT r.meeting_id, m.title, m.started_at, snippet(reports_fts, 0, '', '', '…', 16) \
                 FROM reports_fts JOIN reports r ON r.rowid = reports_fts.rowid JOIN meetings m ON m.id = r.meeting_id \
                 WHERE reports_fts MATCH ?1 AND (?3 OR m.confidential = 0) AND (?4 IS NULL OR m.project_id = ?4) \
                 ORDER BY bm25(reports_fts) LIMIT ?2",
            )?;
            let rows = st.query_map(params![q, limit, include_confidential, project_id], |r| {
                Ok(SearchHit {
                    meeting_id: r.get(0)?,
                    title: r.get(1)?,
                    started_at: r.get(2)?,
                    kind: "report".into(),
                    snippet: r.get(3)?,
                    ts: None,
                    segment_id: None,
                    extract_id: None,
                })
            })?;
            for h in rows {
                out.push(h?);
            }
            Ok(out)
        })
    }

    /// Nombre d'occurrences d'un mot dans les segments `me`/`them` des N dernières
    /// réunions, hors commandes. Renvoie (occurrences, réunions examinées).
    pub(crate) fn count_word_in_recent(&self, word: &str, n_meetings: i64) -> Result<(i64, i64)> {
        let Some(q) = fts_query(word) else { return Ok((0, 0)) };
        let ids = self.recent_meeting_ids(n_meetings)?;
        if ids.is_empty() {
            return Ok((0, 0));
        }
        let n = i64::try_from(ids.len())?;
        let count = self.with(|c| {
            let mut total = 0i64;
            let mut st = c.prepare(
                "SELECT COUNT(*) FROM segments_fts JOIN segments s ON s.id = segments_fts.rowid \
                 WHERE segments_fts MATCH ?1 AND s.meeting_id = ?2 AND s.request_id IS NULL AND s.is_echo = 0",
            )?;
            for id in &ids {
                total += st.query_row(params![q, id], |r| r.get::<_, i64>(0))?;
            }
            Ok(total)
        })?;
        Ok((count, n))
    }
}
