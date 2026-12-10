//! What a recording import writes (`crate::recording_import`): one new meeting, in one transaction.

use super::Db;
use super::meetings::new_meeting_id;
use super::shares::open_project;
use anyhow::{Result, bail};
use rusqlite::params;

/// A transcribed recording, checked, to save as a meeting ([`Db::insert_imported_recording`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ImportedRecording {
    pub title: String,
    /// Start of the recording, local time.
    pub started_at: jiff::ZonedDateTime,
    /// Length of the recording in seconds: the meeting ends that long after its start.
    pub duration: f64,
    pub project_id: Option<i64>,
    /// Asked by the user, or the title has an excluded word (the project's own is added here).
    pub confidential: bool,
    /// The settings' correlation mode, as for a meeting listened to.
    pub correlation: crate::model::CorrelationMode,
    /// Context text given at import (empty: none).
    pub context: String,
    /// Sentences in order: start and end (seconds from the start of the file), speaker label, text.
    pub sentences: Vec<(f64, f64, String, String)>,
}

impl Db {
    /// Creates the meeting of an imported recording: done, titled by the user, in its project
    /// (which must exist and not be archived), confidential when asked or when that project is,
    /// its sentences on channel `them` (none private, none an echo), each timed from the start of
    /// the recording, its speakers and its context. Returns its id.
    pub(crate) fn insert_imported_recording(&self, r: &ImportedRecording) -> Result<String> {
        if r.sentences.is_empty() {
            bail!("aucune parole reconnue dans cet enregistrement");
        }
        self.try_tx(|t| {
            let project_confidential = match r.project_id {
                Some(p) => open_project(t, p)?,
                None => false,
            };
            let id = new_meeting_id(t, &r.started_at, Some(&r.title))?;
            if !crate::paths::valid_meeting_id(&id) {
                bail!("identifiant de réunion invalide");
            }
            let at = |seconds: f64| {
                // Offsets are finite and non-negative (checked by `recording_import::follow`); an
                // absurdly large one saturates rather than failing the whole import.
                let offset = jiff::SignedDuration::try_from_secs_f64(seconds.max(0.0)).unwrap_or(jiff::SignedDuration::MAX);
                steno_protocol::iso8601(&r.started_at.saturating_add(offset))
            };
            t.execute(
                "INSERT INTO meetings (id, title, title_source, started_at, ended_at, status, confidential, correlation, call_app, project_id) \
                 VALUES (?1,?2,'user',?3,?4,'done',?5,?6,NULL,?7)",
                params![
                    id,
                    r.title,
                    steno_protocol::iso8601(&r.started_at),
                    at(r.duration),
                    (r.confidential || project_confidential) as i64,
                    r.correlation,
                    r.project_id
                ],
            )?;
            {
                let mut insert = t.prepare(
                    "INSERT INTO segments (meeting_id, seq, ts, t0, t1, channel, speaker, text, private, is_echo) \
                     VALUES (?1,?2,?3,?4,?5,'them',?6,?7,0,0)",
                )?;
                for (seq, (t0, t1, speaker, text)) in (1_i64..).zip(&r.sentences) {
                    insert.execute(params![id, seq, at(*t0), t0, t1, speaker, text])?;
                }
            }
            let mut labels: Vec<&str> = r.sentences.iter().map(|s| s.2.as_str()).filter(|l| *l != "Eux").collect();
            labels.sort_unstable();
            labels.dedup();
            for label in labels {
                t.execute("INSERT OR IGNORE INTO speakers (meeting_id, label, display_name) VALUES (?1,?2,NULL)", params![id, label])?;
            }
            if !r.context.trim().is_empty() {
                t.execute(
                    "INSERT INTO meeting_context (meeting_id, text, template, updated_at) VALUES (?1,?2,NULL,?3)",
                    params![id, r.context.trim(), crate::now_iso()],
                )?;
            }
            Ok(id)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(db: &Db) -> i64 {
        db.with(|c| c.query_row("SELECT COUNT(*) FROM meetings", [], |r| r.get(0))).unwrap()
    }

    fn recording() -> ImportedRecording {
        ImportedRecording {
            title: "Atelier Hublot".into(),
            started_at: "2026-10-05T14:00:00+02:00[Europe/Paris]".parse().unwrap(),
            duration: 612.5,
            project_id: None,
            confidential: false,
            correlation: crate::model::CorrelationMode::Auto,
            context: String::new(),
            sentences: vec![
                (1.25, 4.5, "Eux-1".into(), "On commence par le planning.".into()),
                (5.0, 9.5, "Eux-2".into(), "Le lot deux est en retard.".into()),
                (10.0, 12.0, "Eux-1".into(), "On décale la recette.".into()),
            ],
        }
    }

    #[test]
    fn a_recording_becomes_a_done_meeting_with_its_speakers() {
        let db = Db::open_in_memory().unwrap();
        let mut r = recording();
        r.context = "  Atelier de planification du lot deux.  ".into();
        let id = db.insert_imported_recording(&r).unwrap();
        assert_eq!(id, "2026-10-05-1400-atelier-hublot");
        let m = db.get_meeting(&id).unwrap().unwrap();
        assert_eq!(m.status, "done");
        assert_eq!(m.title.as_deref(), Some("Atelier Hublot"));
        assert!(!m.confidential && !m.in_person());
        assert_eq!(m.started_at, "2026-10-05T14:00:00+02:00");
        assert_eq!(m.ended_at.as_deref(), Some("2026-10-05T14:10:12+02:00"));
        let segs = db.segments(&id, true, true).unwrap();
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[1].ts, "2026-10-05T14:00:05+02:00");
        assert_eq!((segs[1].t0, segs[1].t1), (Some(5.0), Some(9.5)));
        assert_eq!(segs.iter().map(|s| s.speaker.as_str()).collect::<Vec<_>>(), ["Eux-1", "Eux-2", "Eux-1"]);
        assert!(segs.iter().all(|s| s.channel == "them" && !s.private && !s.is_echo));
        assert_eq!(db.meeting_context(&id).unwrap().text, "Atelier de planification du lot deux.");
        // The same recording imported again is another meeting.
        assert_ne!(db.insert_imported_recording(&r).unwrap(), id);
    }

    #[test]
    fn a_confidential_project_makes_the_meeting_confidential_and_an_archived_one_is_refused() {
        let db = Db::open_in_memory().unwrap();
        let secret = db.insert_project("Fusion Orion").unwrap();
        db.with(|c| c.execute("UPDATE projects SET confidential=1 WHERE id=?1", [secret])).unwrap();
        let mut r = recording();
        r.project_id = Some(secret);
        let id = db.insert_imported_recording(&r).unwrap();
        let m = db.get_meeting(&id).unwrap().unwrap();
        assert!(m.confidential);
        assert_eq!(m.project_id, Some(secret));

        db.with(|c| c.execute("UPDATE projects SET archived=1 WHERE id=?1", [secret])).unwrap();
        let before = count(&db);
        assert!(db.insert_imported_recording(&r).is_err());
        assert_eq!(count(&db), before, "nothing written");
    }

    #[test]
    fn nothing_is_written_without_sentences() {
        let db = Db::open_in_memory().unwrap();
        let mut r = recording();
        r.sentences.clear();
        assert!(db.insert_imported_recording(&r).is_err());
        assert_eq!(count(&db), 0);
    }
}
