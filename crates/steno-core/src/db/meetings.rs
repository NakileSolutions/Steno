//! Meetings: lifecycle, planned meetings, participants and meeting context.

use super::Db;
use super::rows::{MEETING_COLS, b, meeting_row, utc_now};
use super::search::fts_query;
use crate::core::RunScope;
use crate::model::*;
use crate::now_iso;
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

/// An agent session recorded for a meeting ([`Db::agent_sessions`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentSession {
    pub meeting_id: String,
    /// Agent id (`agent_provider`).
    pub agent: String,
    pub session_id: String,
}

/// Id of a new meeting that starts at `start` (in its zone): `YYYY-MM-DD-HHMM-<title slug>`
/// (`reunion` without a title or for one with no letter or digit), followed by `-2`, `-3`… when
/// it is taken.
pub(super) fn new_meeting_id(c: &Connection, start: &jiff::ZonedDateTime, title: Option<&str>) -> rusqlite::Result<String> {
    let slug = crate::text::slugify(title.unwrap_or("reunion"));
    let base = format!("{}-{}", start.strftime("%Y-%m-%d-%H%M"), if slug.is_empty() { "reunion" } else { &slug });
    let mut id = base.clone();
    let mut n = 2;
    while c.query_row("SELECT 1 FROM meetings WHERE id=?1", [&id], |_| Ok(())).optional()?.is_some() {
        id = format!("{base}-{n}");
        n += 1;
    }
    Ok(id)
}

impl Db {
    // ---------------------------------------------------------------- réunions

    /// Id for a new meeting that starts at `start` (see [`new_meeting_id`]).
    pub(crate) fn new_meeting_id(&self, start: &jiff::ZonedDateTime, title: Option<&str>) -> Result<String> {
        self.with(|c| new_meeting_id(c, start, title))
    }

    /// Inserts a meeting, confidential if it says so or if its project is.
    pub fn insert_meeting(&self, m: &Meeting) -> Result<()> {
        self.with(|c| {
            c.execute(
                &format!(
                    "INSERT INTO meetings ({MEETING_COLS}) VALUES (?1,?2,?3,?4,?5,?6,\
                     MAX(?7, COALESCE((SELECT confidential FROM projects WHERE id=?12), 0)),?8,?9,?10,?11,?12)"
                ),
                params![
                    m.id,
                    m.title,
                    m.title_source,
                    m.started_at,
                    m.ended_at,
                    m.status,
                    m.confidential as i64,
                    m.agent_provider,
                    m.agent_session_id,
                    m.correlation,
                    m.call_app,
                    m.project_id
                ],
            )
        })?;
        Ok(())
    }

    pub(crate) fn meeting_exists(&self, id: &str) -> Result<bool> {
        self.with(|c| c.query_row("SELECT 1 FROM meetings WHERE id=?1", [id], |_| Ok(())).optional().map(|o| o.is_some()))
    }

    pub fn get_meeting(&self, id: &str) -> Result<Option<Meeting>> {
        self.with(|c| c.query_row(&format!("SELECT {MEETING_COLS} FROM meetings WHERE id=?1"), [id], meeting_row).optional())
    }

    /// Réunion en cours (statut `live`), la plus récente.
    pub fn live_meeting(&self) -> Result<Option<Meeting>> {
        self.with(|c| {
            c.query_row(
                &format!("SELECT {MEETING_COLS} FROM meetings WHERE status='live' ORDER BY unixepoch(started_at) DESC LIMIT 1"),
                [],
                meeting_row,
            )
            .optional()
        })
    }

    pub fn list_meetings(&self, f: &MeetingFilter) -> Result<Vec<MeetingSummary>> {
        let limit = f.limit.unwrap_or(200).clamp(1, 5000);
        let offset = f.offset.unwrap_or(0).max(0);
        let fts = f.query.as_deref().and_then(fts_query);
        self.with(|c| {
            let mut sql = String::from(
                "SELECT m.id, m.title, m.title_source, m.started_at, m.ended_at, m.status, m.confidential, \
                 m.agent_provider, m.agent_session_id, m.correlation, m.call_app, m.project_id, \
                 COALESCE((SELECT correlated FROM reports r WHERE r.meeting_id=m.id),0), \
                 (SELECT COUNT(*) FROM actions a WHERE a.meeting_id=m.id AND a.status='open'), \
                 (SELECT COUNT(*) FROM segments s WHERE s.meeting_id=m.id AND s.is_echo=0), ",
            );
            let mut args: Vec<rusqlite::types::Value> = vec![];
            if let Some(q) = &fts {
                // ?1 est utilisé plus bas ; l'extrait est calculé après coup (une requête par réunion
                // affichée, bornée par les identifiants de ses segments).
                args.push(q.clone().into());
            }
            sql.push_str("NULL AS snip ");
            sql.push_str("FROM meetings m WHERE 1=1 ");
            if fts.is_some() {
                sql.push_str(
                    "AND (m.id IN (SELECT s.meeting_id FROM segments_fts JOIN segments s ON s.id = segments_fts.rowid \
                       WHERE segments_fts MATCH ?1 AND s.private = 0) \
                     OR m.id IN (SELECT r.meeting_id FROM reports_fts JOIN reports r ON r.rowid = reports_fts.rowid \
                       WHERE reports_fts MATCH ?1) \
                     OR m.id IN (SELECT n.meeting_id FROM notes_fts JOIN notes n ON n.id = notes_fts.rowid \
                       WHERE notes_fts MATCH ?1 AND n.private = 0) \
                     OR m.title LIKE '%' || ?2 || '%') ",
                );
                args.push(f.query.clone().unwrap_or_default().into());
            }
            if let Some(from) = &f.from {
                sql.push_str(&format!("AND m.started_at >= ?{} ", args.len() + 1));
                args.push(from.clone().into());
            }
            if let Some(to) = &f.to {
                sql.push_str(&format!("AND substr(m.started_at,1,10) <= ?{} ", args.len() + 1));
                args.push(to.clone().into());
            }
            if let Some(cor) = f.correlated {
                sql.push_str(if cor {
                    "AND EXISTS (SELECT 1 FROM reports r WHERE r.meeting_id=m.id AND r.correlated=1) "
                } else {
                    "AND NOT EXISTS (SELECT 1 FROM reports r WHERE r.meeting_id=m.id AND r.correlated=1) "
                });
            }
            if f.open_actions == Some(true) {
                sql.push_str("AND EXISTS (SELECT 1 FROM actions a WHERE a.meeting_id=m.id AND a.status='open') ");
            }
            if let Some(planned) = f.planned {
                sql.push_str(if planned { "AND m.status = 'planned' " } else { "AND m.status <> 'planned' " });
            }
            if let Some(p) = f.project_id {
                sql.push_str(&format!("AND m.project_id = ?{} ", args.len() + 1));
                args.push(p.into());
            } else if f.no_project == Some(true) {
                sql.push_str("AND m.project_id IS NULL ");
            }
            // The id breaks ties between equal start times, so the pages asked with `offset` follow one
            // order: no meeting shown twice, none skipped.
            sql.push_str(&format!("ORDER BY unixepoch(m.started_at) DESC, m.id DESC LIMIT {limit} OFFSET {offset}"));
            let mut st = c.prepare(&sql)?;
            let rows = st.query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok(MeetingSummary {
                    meeting: meeting_row(r)?,
                    correlated: b(r.get(12)?),
                    open_actions: r.get(13)?,
                    segment_count: r.get(14)?,
                    snippet: r.get(15)?,
                })
            })?;
            let mut list: Vec<MeetingSummary> = rows.collect::<rusqlite::Result<_>>()?;
            if let Some(q) = &fts {
                let mut range = c.prepare("SELECT MIN(id), MAX(id) FROM segments WHERE meeting_id=?1")?;
                let mut snip = c.prepare(
                    "SELECT snippet(segments_fts, 0, '', '', '…', 12) FROM segments_fts \
                     JOIN segments s ON s.id = segments_fts.rowid \
                     WHERE segments_fts MATCH ?1 AND segments_fts.rowid BETWEEN ?2 AND ?3 \
                       AND s.meeting_id = ?4 AND s.private = 0 LIMIT 1",
                )?;
                for m in list.iter_mut() {
                    let (lo, hi): (Option<i64>, Option<i64>) = range.query_row([&m.meeting.id], |r| Ok((r.get(0)?, r.get(1)?)))?;
                    if let (Some(lo), Some(hi)) = (lo, hi) {
                        m.snippet = snip.query_row(params![q, lo, hi, m.meeting.id], |r| r.get(0)).optional()?;
                    }
                }
            }
            Ok(list)
        })
    }

    pub fn set_meeting_status(&self, id: &str, status: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE meetings SET status=?2 WHERE id=?1", params![id, status]))?;
        Ok(())
    }

    pub(crate) fn end_meeting(&self, id: &str, ended_at: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE meetings SET status='ended', ended_at=?2 WHERE id=?1 AND status='live'", params![id, ended_at]))?;
        Ok(())
    }

    /// Same as [`Db::set_meeting_status`], but never takes a meeting being listened to out of it.
    pub(crate) fn set_ended_meeting_status(&self, id: &str, status: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE meetings SET status=?2 WHERE id=?1 AND status <> 'live'", params![id, status]))?;
        Ok(())
    }

    /// A stopped meeting is listened to again.
    pub(crate) fn reopen_meeting(&self, id: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE meetings SET status='live', ended_at=NULL WHERE id=?1 AND status IN ('ended','processing','done','error')",
                [id],
            )
        })?;
        Ok(())
    }

    /// Puts back the end of a meeting that could not be listened to again.
    pub(crate) fn restore_ended_meeting(&self, id: &str, ended_at: Option<&str>, status: &str) -> Result<()> {
        self.with(|c| {
            c.execute("UPDATE meetings SET status=?3, ended_at=?2 WHERE id=?1 AND status='live'", params![id, ended_at, status])
        })?;
        Ok(())
    }

    /// Gives the meeting the title the user typed. An empty title is refused: it would stop the
    /// automatic titles (`title_source = 'user'`).
    /// Meetings the automatic export may write: with a summary, not confidential.
    pub(crate) fn exportable_meeting_ids(&self) -> Result<Vec<String>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT m.id FROM meetings m JOIN reports r ON r.meeting_id = m.id WHERE m.confidential = 0 ORDER BY unixepoch(m.started_at)",
            )?;
            let rows = st.query_map([], |r| r.get(0))?;
            rows.collect()
        })
    }

    pub(crate) fn rename_meeting(&self, id: &str, title: &str) -> Result<()> {
        if title.trim().is_empty() {
            anyhow::bail!("le titre est vide");
        }
        let changed = self.with(|c| c.execute("UPDATE meetings SET title=?2, title_source='user' WHERE id=?1", params![id, title]))?;
        if changed == 0 {
            anyhow::bail!("réunion introuvable");
        }
        Ok(())
    }

    /// Met à jour le titre seulement s'il ne vient pas de l'utilisateur.
    pub(crate) fn set_meeting_title_auto(&self, id: &str, title: &str, source: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE meetings SET title=?2, title_source=?3 WHERE id=?1 AND COALESCE(title_source,'') <> 'user'",
                params![id, title, source],
            )
        })?;
        Ok(())
    }

    /// Agent session of the meeting, to resume by its next runs.
    ///
    /// # Errors
    ///
    /// Fails when what the run of `scope` read was withdrawn since: a session that may hold it is
    /// not resumed.
    pub(crate) fn set_agent_session(&self, id: &str, scope: &RunScope, provider: &str, session: &str) -> Result<()> {
        self.try_tx(|t| {
            super::privacy::require_readable(t, scope)?;
            t.execute("UPDATE meetings SET agent_provider=?2, agent_session_id=?3 WHERE id=?1", params![id, provider, session])?;
            Ok(())
        })
    }

    /// Agent sessions recorded for meetings.
    pub(crate) fn agent_sessions(&self) -> Result<Vec<AgentSession>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id, agent_provider, agent_session_id FROM meetings \
                 WHERE agent_provider IS NOT NULL AND agent_session_id IS NOT NULL",
            )?;
            let rows = st.query_map([], |r| Ok(AgentSession { meeting_id: r.get(0)?, agent: r.get(1)?, session_id: r.get(2)? }))?;
            rows.collect()
        })
    }

    /// The agent lost the meeting's session.
    pub(crate) fn clear_agent_session(&self, id: &str, provider: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE meetings SET agent_provider=?2, agent_session_id=NULL WHERE id=?1", params![id, provider]))?;
        Ok(())
    }

    /// Identifiants des N dernières réunions terminées.
    pub(crate) fn recent_meeting_ids(&self, n: i64) -> Result<Vec<String>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT id FROM meetings ORDER BY unixepoch(started_at) DESC LIMIT ?1")?;
            let rows = st.query_map([n], |r| r.get(0))?;
            rows.collect()
        })
    }

    /// Ids of the confidential meetings.
    pub fn confidential_meeting_ids(&self) -> Result<std::collections::HashSet<String>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT id FROM meetings WHERE confidential = 1")?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect()
        })
    }

    // ---------- Contexte de réunion ----------

    /// Contexte d'une réunion : texte, modèle et liste des documents (sans leur texte).
    pub(crate) fn meeting_context(&self, meeting_id: &str) -> Result<crate::context::MeetingContext> {
        self.with(|c| {
            let (text, template): (String, Option<String>) = c
                .query_row("SELECT text, template FROM meeting_context WHERE meeting_id=?1", [meeting_id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?
                .unwrap_or_default();
            let mut st = c.prepare(
                "SELECT id, meeting_id, name, kind, size, length(text), truncated, added_at FROM context_files \
                 WHERE meeting_id=?1 ORDER BY id",
            )?;
            let files = st
                .query_map([meeting_id], |r| {
                    Ok(crate::context::ContextFile {
                        id: r.get(0)?,
                        meeting_id: r.get(1)?,
                        name: r.get(2)?,
                        kind: r.get(3)?,
                        size: r.get(4)?,
                        chars: r.get(5)?,
                        truncated: r.get::<_, i64>(6)? != 0,
                        added_at: r.get(7)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(crate::context::MeetingContext {
                resumable_until: None,
                meeting_id: meeting_id.into(),
                text,
                template,
                files,
                report_at: None,
                inherited_template: None,
                inherited_source: None,
                series: None,
                series_title: None,
                series_project_id: None,
                quota: None,
                in_progress: vec![],
                failure: None,
            })
        })
    }

    // ---------- Réunions prévues et participants ----------

    /// Réunions prévues, de la plus proche à la plus lointaine (celles de plus d'un jour dans le
    /// passé sont ignorées).
    ///
    /// Planned times keep the offset of the zone they were planned in, so they are compared and
    /// sorted as instants (`unixepoch`, which applies the offset), never as text.
    pub(crate) fn planned_meetings(&self) -> Result<Vec<Meeting>> {
        let since = jiff::Timestamp::now().checked_sub(jiff::SignedDuration::from_hours(24))?.as_second();
        self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {MEETING_COLS} FROM meetings WHERE status='planned' AND unixepoch(started_at) >= ?1 \
                 ORDER BY unixepoch(started_at)"
            ))?;
            let rows = st.query_map([since], meeting_row)?;
            rows.collect()
        })
    }

    /// Réunion prévue à reprendre maintenant : heure prévue entre `before` avant et `after`
    /// après `now`, la plus proche.
    ///
    /// The window is compared as instants (`unixepoch`, which applies the offset): a meeting
    /// planned in another time zone, or before a DST change, is still found.
    pub(crate) fn due_planned_meeting(
        &self,
        now: &jiff::ZonedDateTime,
        before: jiff::SignedDuration,
        after: jiff::SignedDuration,
    ) -> Result<Option<Meeting>> {
        let lo = now.timestamp().checked_sub(after)?.as_second();
        let hi = now.timestamp().checked_add(before)?.as_second();
        let list: Vec<Meeting> = self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {MEETING_COLS} FROM meetings WHERE status='planned' AND unixepoch(started_at) BETWEEN ?1 AND ?2"
            ))?;
            let rows = st.query_map([lo, hi], meeting_row)?;
            rows.collect()
        })?;
        Ok(list.into_iter().min_by_key(|m| {
            steno_protocol::parse_rfc3339(&m.started_at)
                .map(|t| t.timestamp().duration_since(now.timestamp()).as_secs().saturating_abs())
                .unwrap_or(i64::MAX)
        }))
    }

    /// Links a meeting to a calendar event, with the event's series (recurring events) and title.
    pub(crate) fn set_meeting_event(
        &self,
        meeting_id: &str,
        event_id: Option<&str>,
        series: Option<&str>,
        title: Option<&str>,
    ) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO meeting_context (meeting_id, text, event_id, event_series, event_title, updated_at) \
                 VALUES (?1,'',?2,?3,?4,NULL) \
                 ON CONFLICT(meeting_id) DO UPDATE SET event_id=excluded.event_id, event_series=excluded.event_series, \
                 event_title=excluded.event_title",
                params![meeting_id, event_id, series, title],
            )?;
            Ok(())
        })
    }

    /// Calendar series of the event a meeting is linked to, and that event's title.
    pub(crate) fn meeting_series(&self, meeting_id: &str) -> Result<Option<(String, String)>> {
        self.with(|c| {
            c.query_row(
                "SELECT event_series, COALESCE(event_title, '') FROM meeting_context WHERE meeting_id=?1 AND event_series IS NOT NULL",
                [meeting_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
        })
    }

    /// Réunion (prévue ou passée) liée à un événement du calendrier.
    pub(crate) fn meeting_for_event(&self, event_id: &str) -> Result<Option<String>> {
        self.with(|c| {
            c.query_row(
                "SELECT x.meeting_id FROM meeting_context x JOIN meetings m ON m.id = x.meeting_id WHERE x.event_id=?1 \
                 ORDER BY unixepoch(m.started_at) DESC LIMIT 1",
                [event_id],
                |r| r.get(0),
            )
            .optional()
        })
    }

    pub(crate) fn participants(&self, meeting_id: &str) -> Result<Vec<crate::planning::Participant>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT name, email, source FROM meeting_participants WHERE meeting_id=?1 ORDER BY id")?;
            let rows =
                st.query_map([meeting_id], |r| Ok(crate::planning::Participant { name: r.get(0)?, email: r.get(1)?, source: r.get(2)? }))?;
            rows.collect()
        })
    }

    pub(crate) fn set_participants(&self, meeting_id: &str, list: &[crate::planning::Participant]) -> Result<()> {
        self.tx(|t| {
            t.execute("DELETE FROM meeting_participants WHERE meeting_id=?1", [meeting_id])?;
            for p in list {
                let name = p.name.trim();
                if name.is_empty() {
                    continue;
                }
                t.execute(
                    "INSERT INTO meeting_participants (meeting_id, name, email, source) VALUES (?1,?2,?3,?4)",
                    params![meeting_id, name, p.email.as_deref().map(str::trim).filter(|e| !e.is_empty()), p.source],
                )?;
            }
            Ok(())
        })
    }

    /// Dernière modification du contexte (texte, format ou documents), UTC.
    pub(crate) fn touch_meeting_context(&self, meeting_id: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO meeting_context (meeting_id, text, updated_at) VALUES (?1,'',?2) \
                 ON CONFLICT(meeting_id) DO UPDATE SET updated_at=excluded.updated_at",
                params![meeting_id, utc_now()],
            )?;
            Ok(())
        })
    }

    pub(crate) fn context_updated_at(&self, meeting_id: &str) -> Result<Option<String>> {
        self.with(|c| {
            Ok(c.query_row("SELECT updated_at FROM meeting_context WHERE meeting_id=?1", [meeting_id], |r| r.get(0)).optional()?.flatten())
        })
    }

    /// Format choisi explicitement pour la réunion la plus récente du même titre (titre
    /// normalisé : casse, chiffres et ponctuation ignorés ; titres déduits exclus).
    pub(crate) fn template_for_title(&self, title: &str, exclude_meeting: &str) -> Result<Option<String>> {
        let key = crate::text::title_key(title);
        if key.is_empty() {
            return Ok(None);
        }
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT m.title, mc.template FROM meetings m JOIN meeting_context mc ON mc.meeting_id = m.id \
                 WHERE mc.template IS NOT NULL AND mc.template <> '' AND m.id <> ?1 AND m.title IS NOT NULL \
                 AND COALESCE(m.title_source, '') IN ('user', 'calendar', 'call_window') \
                 ORDER BY unixepoch(m.started_at) DESC LIMIT 500",
            )?;
            let rows = st
                .query_map([exclude_meeting], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows.into_iter().find(|(t, _)| crate::text::title_key(t) == key).map(|(_, tpl)| tpl))
        })
    }

    pub(crate) fn set_meeting_context(&self, meeting_id: &str, text: &str, template: Option<&str>) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO meeting_context (meeting_id, text, template, updated_at) VALUES (?1,?2,?3,?4) \
                 ON CONFLICT(meeting_id) DO UPDATE SET text=excluded.text, template=excluded.template, updated_at=excluded.updated_at",
                params![meeting_id, text, template, utc_now()],
            )?;
            Ok(())
        })
    }

    pub(crate) fn add_context_file(&self, meeting_id: &str, name: &str, kind: &str, size: i64, text: &str, truncated: bool) -> Result<i64> {
        self.with(|c| {
            c.execute(
                "INSERT INTO context_files (meeting_id, name, kind, size, text, truncated, added_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![meeting_id, name, kind, size, text, truncated as i64, now_iso()],
            )?;
            Ok(c.last_insert_rowid())
        })
    }

    /// Supprime un document ; renvoie l'identifiant de sa réunion.
    pub(crate) fn delete_context_file(&self, id: i64) -> Result<Option<String>> {
        self.with(|c| {
            let mid: Option<String> = c.query_row("SELECT meeting_id FROM context_files WHERE id=?1", [id], |r| r.get(0)).optional()?;
            c.execute("DELETE FROM context_files WHERE id=?1", [id])?;
            Ok(mid)
        })
    }

    /// Texte des documents d'une réunion : (nom, texte, tronqué).
    pub(crate) fn context_texts(&self, meeting_id: &str) -> Result<Vec<(String, String, bool)>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT name, text, truncated FROM context_files WHERE meeting_id=?1 ORDER BY id")?;
            let rows = st.query_map([meeting_id], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)))?;
            rows.collect()
        })
    }
}
