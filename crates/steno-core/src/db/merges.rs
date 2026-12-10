//! `.steno` meeting files merged into one of the user's meetings (`crate::share::merge` holds the
//! rules): what a merge writes, and the meetings a file may be merged into.

use super::Db;
use super::shares::{kept_check, local_text};
use crate::model::JobKind;
use crate::now_iso;
use crate::share::merge::{self, Clock, Heard, Items, Labels, Sentences};
use crate::share::{Manifest, MergeCandidate, SharedMeeting};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// A `.steno` meeting, read and checked by `share::read`, to merge into one of the user's meetings
/// ([`Db::merge_shared_meeting`]).
#[derive(Debug)]
pub(crate) struct MergedMeeting<'a> {
    pub manifest: &'a Manifest,
    pub meeting: &'a SharedMeeting,
    /// The meeting it goes into.
    pub target: &'a str,
    /// Imported, the file would be a confidential meeting (its title has an excluded word): it only
    /// goes into a confidential meeting.
    pub confidential: bool,
}

/// What a merge added.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct MergeCounts {
    pub sentences_added: usize,
    pub sentences_skipped: usize,
    pub actions_added: usize,
    pub decisions_added: usize,
    pub refs_added: usize,
}

impl MergeCounts {
    /// Something the summary is written from was added (a link alone changes nothing of it).
    pub(crate) fn changes_the_summary(&self) -> bool {
        self.sentences_added + self.actions_added + self.decisions_added > 0
    }
}

/// A row of `meeting_merges`.
struct MergeRow {
    meeting_id: String,
    exported_at: String,
    labels: BTreeMap<String, String>,
}

fn merge_row(c: &Connection, share_id: &str) -> rusqlite::Result<Option<MergeRow>> {
    c.query_row("SELECT meeting_id, exported_at, labels FROM meeting_merges WHERE share_id=?1", [share_id], |r| {
        let labels: String = r.get(2)?;
        Ok(MergeRow { meeting_id: r.get(0)?, exported_at: r.get(1)?, labels: serde_json::from_str(&labels).unwrap_or_default() })
    })
    .optional()
}

/// The meeting took in a merged file.
pub(super) fn has_merges(c: &Connection, meeting_id: &str) -> rusqlite::Result<bool> {
    c.query_row("SELECT EXISTS (SELECT 1 FROM meeting_merges WHERE meeting_id=?1)", [meeting_id], |r| r.get(0))
}

/// Adds to `meeting_id` what the file's meeting `s` has that it does not (`crate::share::merge`), in
/// the transaction `t`: its sentences (when the file has its transcript: `transcript`) on channel
/// `them`, placed on the meeting's recording clock, their speakers' names as the file gives them and
/// its labels as `labels` maps them (`None`: kept as they are, for the meeting the file itself was
/// imported as); its decisions and actions (with their status and check) and its summary's links,
/// marked as merged from `origin` (a share id), so that a summary written again keeps them. Nothing of
/// the meeting is removed or changed. Returns what was added.
pub(super) fn merge_content(
    t: &Transaction<'_>,
    meeting_id: &str,
    transcript: bool,
    s: &SharedMeeting,
    origin: &str,
    labels: Option<&mut Labels>,
) -> Result<MergeCounts> {
    let mut counts = MergeCounts::default();
    if transcript && !s.segments.is_empty() {
        merge_sentences(t, meeting_id, s, origin, labels, &mut counts)?;
    }
    let texts = |table: &str| -> rusqlite::Result<Vec<String>> {
        let mut st = t.prepare(&format!("SELECT COALESCE(text, '') FROM {table} WHERE meeting_id=?1"))?;
        let rows = st.query_map([meeting_id], |r| r.get(0))?;
        rows.collect()
    };
    let now = now_iso();
    let existing = texts("decisions")?;
    let mut decisions = Items::new(existing.iter().map(String::as_str));
    for d in &s.decisions {
        if decisions.has(&d.text) {
            continue;
        }
        t.execute(
            "INSERT INTO decisions (meeting_id, text, created_at, merged_from) VALUES (?1,?2,?3,?4)",
            params![meeting_id, d.text, now, origin],
        )?;
        decisions.add(&d.text);
        counts.decisions_added += 1;
    }
    let existing = texts("actions")?;
    let mut actions = Items::new(existing.iter().map(String::as_str));
    for a in &s.actions {
        if actions.has(&a.text) {
            continue;
        }
        let check = kept_check(a.check.as_ref(), None);
        let check = check.as_ref();
        t.execute(
            "INSERT INTO actions (meeting_id, owner, text, due, status, check_status, check_evidence, check_url, checked_at, merged_from) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![
                meeting_id,
                a.owner,
                a.text,
                a.due,
                if a.status == "done" { "done" } else { "open" },
                check.map(|c| &c.status),
                check.map(|c| &c.evidence),
                check.and_then(|c| c.url.as_ref()),
                check.map(|c| &c.checked_at),
                origin
            ],
        )?;
        actions.add(&a.text);
        counts.actions_added += 1;
    }
    let mut urls: HashSet<String> = {
        let mut st = t.prepare("SELECT url FROM report_refs WHERE meeting_id=?1 AND url IS NOT NULL")?;
        let rows = st.query_map([meeting_id], |r| r.get::<_, String>(0))?;
        rows.map(|u| u.map(|u| u.trim().to_string())).collect::<rusqlite::Result<_>>()?
    };
    for r in &s.refs {
        if !urls.insert(r.url.clone()) {
            continue;
        }
        t.execute(
            "INSERT INTO report_refs (meeting_id, kind, ref, title, url, verified, note, merged_from) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                meeting_id,
                r.kind.clone().unwrap_or_default(),
                r.reference.clone().unwrap_or_default(),
                r.title,
                r.url,
                r.verified as i64,
                r.note,
                origin
            ],
        )?;
        counts.refs_added += 1;
    }
    Ok(counts)
}

/// The sentences of [`merge_content`], in the order of the wall clock.
fn merge_sentences(
    t: &Transaction<'_>,
    meeting_id: &str,
    s: &SharedMeeting,
    origin: &str,
    mut labels: Option<&mut Labels>,
    counts: &mut MergeCounts,
) -> Result<()> {
    let span = |t0: Option<f64>, t1: Option<f64>| match (t0, t1) {
        (Some(a), Some(b)) if b >= a => b - a,
        _ => 0.0,
    };
    // The meeting's own sentences (private ones included: the recipient's are kept; echoes are not
    // what was said).
    let (mut heard, mut anchors) = (vec![], vec![]);
    {
        let mut st = t.prepare("SELECT ts, t0, t1, text FROM segments WHERE meeting_id=?1 AND is_echo=0")?;
        let rows = st.query_map([meeting_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<f64>>(1)?, r.get::<_, Option<f64>>(2)?, r.get::<_, String>(3)?))
        })?;
        for row in rows {
            let (ts, t0, t1, text) = row?;
            let Some(w) = merge::wall(&ts) else { continue };
            if let Some(t0) = t0 {
                anchors.push((w, w - t0));
            }
            heard.push(Heard { start: w, end: w + span(t0, t1), text });
        }
    }
    let start: String = t.query_row("SELECT started_at FROM meetings WHERE id=?1", [meeting_id], |r| r.get(0))?;
    let (sentences, clock) = (Sentences::new(heard), Clock::new(anchors, merge::wall(&start)));
    let names: HashMap<&str, &str> = s.speakers.iter().map(|sp| (sp.label.as_str(), sp.display_name.as_str())).collect();
    let mut seq: i64 = t.query_row("SELECT COALESCE(MAX(seq), 0) FROM segments WHERE meeting_id=?1", [meeting_id], |r| r.get(0))?;
    let mut file: Vec<(f64, &crate::share::SharedSegment)> =
        s.segments.iter().filter_map(|seg| merge::wall(&seg.ts).map(|w| (w, seg))).collect();
    file.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut insert = t.prepare(
        "INSERT INTO segments (meeting_id, seq, ts, t0, t1, channel, speaker, text, private, is_echo, merged_from) \
         VALUES (?1,?2,?3,?4,?5,'them',?6,?7,0,0,?8)",
    )?;
    let mut new_labels = BTreeSet::new();
    for (w, seg) in file {
        let len = span(seg.t0, seg.t1);
        if sentences.has(w, w + len, &seg.text) {
            counts.sentences_skipped += 1;
            continue;
        }
        let t0 = clock.offset(w);
        let t1 = t0.filter(|_| seg.t0.is_some() && seg.t1.is_some()).map(|t0| t0 + len);
        let named = names.get(seg.speaker.as_str()).copied().unwrap_or(&seg.speaker);
        let speaker = match labels.as_deref_mut() {
            Some(l) => {
                let label = l.of(named);
                if label != named {
                    new_labels.insert(label.clone());
                }
                label
            }
            None => named.to_string(),
        };
        seq += 1;
        insert.execute(params![meeting_id, seq, local_text(&seg.ts), t0, t1, speaker, seg.text, origin])?;
        counts.sentences_added += 1;
    }
    // The labels given are speakers of the meeting, which the user may rename.
    for label in &new_labels {
        t.execute(
            "INSERT INTO speakers (meeting_id, label, display_name) VALUES (?1,?2,NULL) ON CONFLICT DO NOTHING",
            params![meeting_id, label],
        )?;
    }
    Ok(())
}

/// The labels the file's sentences take in `meeting_id`, from those an earlier merge of the same file
/// gave (`taken`).
fn labels_for(t: &Transaction<'_>, meeting_id: &str, taken: BTreeMap<String, String>) -> rusqlite::Result<Labels> {
    let mut st = t.prepare("SELECT speaker FROM segments WHERE meeting_id=?1 UNION SELECT label FROM speakers WHERE meeting_id=?1")?;
    let rows = st.query_map([meeting_id], |r| r.get::<_, String>(0))?;
    let used = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Labels::new(taken, used.iter().map(String::as_str)))
}

/// A file written at `exported_at` is newer than the one merged before, written at `before`.
fn newer(before: &str, exported_at: &str) -> bool {
    merge::wall(before) < merge::wall(exported_at)
}

/// Merges the file `s` (written as `manifest` says) into `meeting_id`, which it was merged into before
/// or is merged into now, and records it in `meeting_merges` (the sender and the date of the newest
/// file merged, and the labels given).
pub(super) fn merge_file(t: &Transaction<'_>, meeting_id: &str, manifest: &Manifest, s: &SharedMeeting) -> Result<MergeCounts> {
    let row = merge_row(t, &s.share_id)?;
    let mut labels = labels_for(t, meeting_id, row.as_ref().map(|r| r.labels.clone()).unwrap_or_default())?;
    let counts = merge_content(t, meeting_id, manifest.transcript, s, &s.share_id, Some(&mut labels))?;
    let labels = serde_json::to_string(labels.taken())?;
    match row {
        None => {
            t.execute(
                "INSERT INTO meeting_merges (share_id, meeting_id, merged_from, merged_at, exported_at, labels) VALUES (?1,?2,?3,?4,?5,?6)",
                params![s.share_id, meeting_id, manifest.sender, now_iso(), manifest.exported_at, labels],
            )?;
        }
        Some(r) if newer(&r.exported_at, &manifest.exported_at) => {
            t.execute(
                "UPDATE meeting_merges SET merged_from=?2, exported_at=?3, labels=?4 WHERE share_id=?1",
                params![s.share_id, manifest.sender, manifest.exported_at, labels],
            )?;
        }
        Some(_) => {
            t.execute("UPDATE meeting_merges SET labels=?2 WHERE share_id=?1", params![s.share_id, labels])?;
        }
    }
    Ok(counts)
}

impl Db {
    /// Merges a shared meeting into one of the user's meetings, in one transaction
    /// (`crate::share::merge`: what is added; nothing of the meeting is removed or changed). A file
    /// merged into it before merges again (a newer export adds its new content). Its id, title,
    /// project and confidentiality stay as they are.
    ///
    /// # Errors
    ///
    /// Refused, writing nothing, for an unknown meeting, one being listened to or planned, one whose
    /// summary is being written, a non-confidential meeting when the file would be confidential, and
    /// a file that already is one of the user's meetings or was merged into another one.
    pub(crate) fn merge_shared_meeting(&self, m: &MergedMeeting<'_>) -> Result<MergeCounts> {
        self.try_tx(|t| {
            let (status, confidential): (String, bool) = t
                .query_row("SELECT status, confidential <> 0 FROM meetings WHERE id=?1", [m.target], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?
                .context("réunion introuvable")?;
            match status.as_str() {
                "live" => bail!("la réunion est encore en cours"),
                "planned" => bail!("cette réunion n'a pas encore eu lieu"),
                _ => {}
            }
            let running: bool = t.query_row(
                "SELECT EXISTS (SELECT 1 FROM jobs WHERE type=?1 AND meeting_id=?2 AND status='running')",
                params![JobKind::Report, m.target],
                |r| r.get(0),
            )?;
            if running {
                bail!("un compte rendu est déjà en cours de rédaction");
            }
            if m.confidential && !confidential {
                bail!("ce fichier serait confidentiel (mot exclu dans son titre) : fusionnez-le dans une réunion confidentielle");
            }
            let share_id = &m.meeting.share_id;
            let own: Option<String> =
                t.query_row("SELECT meeting_id FROM meeting_shares WHERE share_id=?1", [share_id], |r| r.get(0)).optional()?;
            match own {
                Some(id) if id == m.target => bail!("ce fichier est déjà cette réunion"),
                Some(_) => bail!("ce fichier est déjà une autre réunion : ouvrez-la"),
                None => {}
            }
            if merge_row(t, share_id)?.is_some_and(|r| r.meeting_id != m.target) {
                bail!("ce fichier a déjà été fusionné dans une autre réunion");
            }
            merge_file(t, m.target, m.manifest, m.meeting)
        })
    }

    /// The meeting took in a merged file: it is only ever added to (an update never replaces it).
    pub(crate) fn has_merges(&self, meeting_id: &str) -> Result<bool> {
        self.with(|c| has_merges(c, meeting_id))
    }

    /// The user's meetings, neither planned nor being listened to, that took place during `span`
    /// (seconds since 1970, by the wall clock): the longest overlap first, then the closest start, at
    /// most [`merge::MAX_CANDIDATES`].
    pub(crate) fn merge_candidates(&self, span: (f64, f64)) -> Result<Vec<MergeCandidate>> {
        // Meetings store their local time: a day of margin on each side, then compared by instant.
        let day = |wall: f64, days: f64| {
            let ms = crate::text::whole((wall + days * 86_400.0).max(0.0) * 1000.0);
            jiff::Timestamp::from_millisecond(i64::try_from(ms).unwrap_or(i64::MAX))
                .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d").to_string())
                .unwrap_or_default()
        };
        let (from, to) = (day(span.0, -1.0), day(span.1, 1.0));
        let rows = self.with(|c| {
            let mut st = c.prepare(
                "SELECT id, title, started_at, ended_at, confidential <> 0 FROM meetings \
                 WHERE status NOT IN ('live', 'planned') AND substr(started_at, 1, 10) BETWEEN ?1 AND ?2",
            )?;
            let rows = st.query_map(params![from, to], |r| {
                Ok(MergeCandidate {
                    meeting_id: r.get(0)?,
                    title: r.get(1)?,
                    started_at: r.get(2)?,
                    ended_at: r.get(3)?,
                    overlap_seconds: 0,
                    confidential: r.get(4)?,
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })?;
        let mut found: Vec<(f64, MergeCandidate)> = rows
            .into_iter()
            .filter_map(|mut c| {
                let start = merge::wall(&c.started_at)?;
                let end = c.ended_at.as_deref().and_then(merge::wall).unwrap_or(start).max(start);
                c.overlap_seconds = merge::overlap(span, (start, end));
                (c.overlap_seconds > 0).then_some(((start - span.0).abs(), c))
            })
            .collect();
        found.sort_by(|(da, a), (db, b)| b.overlap_seconds.cmp(&a.overlap_seconds).then(da.total_cmp(db)));
        Ok(found.into_iter().take(merge::MAX_CANDIDATES).map(|(_, c)| c).collect())
    }
}
