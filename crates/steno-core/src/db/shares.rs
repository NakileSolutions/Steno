//! Meetings and projects shared as `.steno` files (`crate::share`): share ids, origin of imported
//! meetings, and what an import writes.

use super::Db;
use super::meetings::new_meeting_id;
use super::projects::{NewProject, SettingsJson, insert_project};
use super::reports::{replace_refs, save_report};
use crate::model::{ActionCheck, CheckStatus, CorrelationMode, MeetingImport, ReportRef};
use crate::now_iso;
use crate::share::{ImportOptions, ImportOutcome, ImportStatus, Manifest, ProjectImportOutcome, SharedCheck, SharedMeeting, SharedProject};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

/// The meeting a share id already is: its row of `meeting_shares`, or of `meeting_merges` for a file
/// merged into one of the user's meetings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShareRow {
    pub meeting_id: String,
    /// When it was imported (or merged); `None` for the user's own meeting.
    pub imported_at: Option<String>,
    /// When the file it was imported from (or the newest file merged) was written.
    pub exported_at: Option<String>,
    /// Sender named by that file (informative only).
    pub imported_from: Option<String>,
    /// The file was merged into the meeting (`meeting_merges`).
    pub merged: bool,
}

impl ShareRow {
    /// A file written at `exported_at` is a newer export of this imported (or merged) meeting (never
    /// of one of the user's own meetings).
    pub(crate) fn older_than(&self, exported_at: &str) -> bool {
        let time = |t: &str| steno_protocol::parse_rfc3339(t).map(|t| t.timestamp());
        self.imported_at.is_some() && self.exported_at.as_deref().and_then(time) < time(exported_at)
    }
}

/// A `.steno` meeting, read and checked by `share::read`, to import ([`Db::import_shared_meeting`]).
#[derive(Debug)]
pub(crate) struct ImportedMeeting<'a> {
    pub manifest: &'a Manifest,
    pub meeting: &'a SharedMeeting,
    pub options: &'a ImportOptions,
    /// A new meeting is confidential: asked, or its title has an excluded word (it also is in a
    /// confidential project).
    pub confidential: bool,
    /// Title of a new meeting whose file gives none.
    pub fallback_title: &'a str,
    /// Correlation mode of a new meeting (the settings').
    pub correlation: CorrelationMode,
}

/// The project a `.steno` project file goes into ([`Db::import_shared_project`]).
#[derive(Debug)]
pub(crate) enum ProjectInto<'a> {
    /// A new project, made of the file's template once narrowed.
    New(NewProject<'a>),
    /// An existing project, which must not be archived.
    Existing(i64),
}

/// A `.steno` project file, read and checked by `share::read`, to import
/// ([`Db::import_shared_project`]).
#[derive(Debug)]
pub(crate) struct ImportedProject<'a> {
    pub manifest: &'a Manifest,
    pub project: &'a SharedProject,
    /// Each meeting of the file, in its order, and whether it is confidential if it is new (asked,
    /// or its title has an excluded word; it also is in a confidential project).
    pub meetings: Vec<(&'a SharedMeeting, bool)>,
    pub into: ProjectInto<'a>,
    /// A newer export of a meeting imported before replaces its content.
    pub update: bool,
    /// Title of a new meeting whose file gives none.
    pub fallback_title: &'a str,
    /// Correlation mode of a new meeting (the settings').
    pub correlation: CorrelationMode,
}

fn share_row(c: &Connection, share_id: &str) -> rusqlite::Result<Option<ShareRow>> {
    let own = c
        .query_row("SELECT meeting_id, imported_at, exported_at, imported_from FROM meeting_shares WHERE share_id=?1", [share_id], |r| {
            Ok(ShareRow { meeting_id: r.get(0)?, imported_at: r.get(1)?, exported_at: r.get(2)?, imported_from: r.get(3)?, merged: false })
        })
        .optional()?;
    if own.is_some() {
        return Ok(own);
    }
    c.query_row("SELECT meeting_id, merged_at, exported_at, merged_from FROM meeting_merges WHERE share_id=?1", [share_id], |r| {
        Ok(ShareRow { meeting_id: r.get(0)?, imported_at: r.get(1)?, exported_at: r.get(2)?, imported_from: r.get(3)?, merged: true })
    })
    .optional()
}

/// A time of the file (RFC 3339, checked when it was read) in the local zone, as the user's own
/// meetings store theirs; now if it cannot be read.
fn local(t: &str) -> jiff::ZonedDateTime {
    steno_protocol::parse_rfc3339(t)
        .map(|t| t.timestamp().to_zoned_datetime(jiff::tz::TimeZone::system()))
        .unwrap_or_else(jiff::ZonedDateTime::now)
}

/// [`local`], as text.
pub(super) fn local_text(t: &str) -> String {
    steno_protocol::iso8601(&local(t))
}

/// The instant of an RFC 3339 time, `None` when it cannot be read (then older than any other).
fn instant(t: &str) -> Option<jiff::Timestamp> {
    steno_protocol::parse_rfc3339(t).map(|t| t.timestamp())
}

/// Whether the project `id`, which an import puts meetings in, is confidential; refused when it does
/// not exist or is archived.
pub(super) fn open_project(t: &Transaction<'_>, id: i64) -> Result<bool> {
    let (confidential, archived): (bool, bool) = t
        .query_row("SELECT confidential <> 0, archived <> 0 FROM projects WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .context("projet introuvable")?;
    if archived {
        bail!("ce projet est archivé");
    }
    Ok(confidential)
}

/// A new meeting with the file's content: done, titled by the user, in the chosen project (which
/// must exist and not be archived), confidential if asked or if that project is. Its id is made
/// as for a meeting listened to, from the local time of its start.
fn create(t: &Transaction<'_>, m: &ImportedMeeting<'_>) -> Result<String> {
    let project_confidential = match m.options.project_id {
        Some(p) => open_project(t, p)?,
        None => false,
    };
    let s = m.meeting;
    let start = local(&s.started_at);
    let title = if s.title.is_empty() { m.fallback_title } else { s.title.as_str() };
    let id = new_meeting_id(t, &start, Some(title))?;
    if !crate::paths::valid_meeting_id(&id) {
        bail!("identifiant de réunion invalide");
    }
    t.execute(
        "INSERT INTO meetings (id, title, title_source, started_at, ended_at, status, confidential, correlation, call_app, project_id) \
         VALUES (?1,?2,'user',?3,?4,'done',?5,?6,?7,?8)",
        params![
            id,
            title,
            steno_protocol::iso8601(&start),
            s.ended_at.as_deref().map(local_text),
            (m.confidential || project_confidential) as i64,
            m.correlation,
            s.call_app,
            m.options.project_id
        ],
    )?;
    write_content(t, &id, m)?;
    t.execute(
        "INSERT INTO meeting_shares (meeting_id, share_id, imported_from, imported_at, exported_at) VALUES (?1,?2,?3,?4,?5)",
        params![id, s.share_id, m.manifest.sender, now_iso(), m.manifest.exported_at],
    )?;
    Ok(id)
}

/// The check an imported action keeps: the file's (its time in the local zone), unless the
/// meeting's own check of the same action is more recent. A file without a check leaves the
/// meeting's.
pub(super) fn kept_check(file: Option<&SharedCheck>, local: Option<&ActionCheck>) -> Option<ActionCheck> {
    // The file's status was checked on reading (`share::checked_check`): one this version does not
    // know is not kept.
    let file = file.and_then(|f| CheckStatus::parse(&f.status).map(|status| (f, status)));
    match (file, local) {
        (Some((f, _)), Some(l)) if instant(&l.checked_at) > instant(&f.checked_at) => Some(l.clone()),
        (Some((f, status)), _) => Some(ActionCheck {
            status,
            evidence: f.evidence.clone().unwrap_or_default(),
            url: f.url.clone(),
            checked_at: local_text(&f.checked_at),
        }),
        (None, l) => l.cloned(),
    }
}

/// Writes the file's content into `meeting_id`: its transcript when the file has one (sentences of
/// the call, none private, none an echo), the speakers' names it gives, its participants, its
/// summary as a new version with its references (replacing the meeting's), its decisions and its
/// actions with their checks. An action stays done when the meeting already had it done (same
/// text), as when a summary is written again, and keeps its own check when it is more recent than
/// the file's.
fn write_content(t: &Transaction<'_>, meeting_id: &str, m: &ImportedMeeting<'_>) -> Result<()> {
    let s = m.meeting;
    if m.manifest.transcript {
        t.execute("DELETE FROM segments WHERE meeting_id=?1", [meeting_id])?;
        let mut insert = t.prepare(
            "INSERT INTO segments (meeting_id, seq, ts, t0, t1, channel, speaker, text, private, is_echo) \
             VALUES (?1,?2,?3,?4,?5,'them',?6,?7,0,0)",
        )?;
        for (seq, seg) in (1_i64..).zip(&s.segments) {
            insert.execute(params![meeting_id, seq, local_text(&seg.ts), seg.t0, seg.t1, seg.speaker, seg.text])?;
        }
        // New sentence ids: the meeting's extracts find their passage again by its time range.
        super::extracts::remap_extracts(t, meeting_id)?;
        // The sender's notes replace those a previous import of the file brought; the user's own
        // notes stay.
        t.execute("DELETE FROM notes WHERE meeting_id=?1 AND source='shared'", [meeting_id])?;
        let mut insert =
            t.prepare("INSERT INTO notes (meeting_id, ts, text, source, at_s, kind, private) VALUES (?1,?2,?3,'shared',?4,?5,0)")?;
        for n in &s.notes {
            insert.execute(params![meeting_id, local_text(&n.ts), n.text, n.at_s, n.kind])?;
        }
    }
    for sp in &s.speakers {
        t.execute(
            "INSERT INTO speakers (meeting_id, label, display_name) VALUES (?1,?2,?3) \
             ON CONFLICT(meeting_id, label) DO UPDATE SET display_name=excluded.display_name",
            params![meeting_id, sp.label, sp.display_name],
        )?;
    }
    t.execute("DELETE FROM meeting_participants WHERE meeting_id=?1", [meeting_id])?;
    for p in &s.participants {
        t.execute(
            "INSERT INTO meeting_participants (meeting_id, name, email, source) VALUES (?1,?2,NULL,'manual')",
            params![meeting_id, p.name],
        )?;
    }
    if let Some(summary) = &s.summary {
        save_report(t, meeting_id, &summary.markdown, summary.provider.as_deref(), summary.model.as_deref(), false)?;
    }
    let refs: Vec<ReportRef> = s
        .refs
        .iter()
        .map(|r| ReportRef {
            id: 0,
            kind: r.kind.clone().unwrap_or_default(),
            reference: r.reference.clone().unwrap_or_default(),
            title: r.title.clone(),
            url: Some(r.url.clone()),
            verified: r.verified,
            note: r.note.clone(),
        })
        .collect();
    replace_refs(t, meeting_id, &refs)?;
    let done: Vec<String> = {
        let mut st = t.prepare("SELECT COALESCE(text, '') FROM actions WHERE meeting_id=?1 AND status='done'")?;
        let rows = st.query_map([meeting_id], |r| r.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let checks: Vec<(String, ActionCheck)> = {
        let mut st = t.prepare(
            "SELECT COALESCE(text, ''), check_status, COALESCE(check_evidence, ''), check_url, COALESCE(checked_at, '') \
             FROM actions WHERE meeting_id=?1 AND check_status IS NOT NULL",
        )?;
        let rows = st.query_map([meeting_id], |r| {
            Ok((r.get(0)?, ActionCheck { status: r.get(1)?, evidence: r.get(2)?, url: r.get(3)?, checked_at: r.get(4)? }))
        })?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    t.execute("DELETE FROM decisions WHERE meeting_id=?1", [meeting_id])?;
    t.execute("DELETE FROM actions WHERE meeting_id=?1", [meeting_id])?;
    let now = now_iso();
    for d in &s.decisions {
        t.execute("INSERT INTO decisions (meeting_id, text, created_at) VALUES (?1,?2,?3)", params![meeting_id, d.text, now])?;
    }
    for a in &s.actions {
        let status = if a.status == "done" || done.contains(&a.text) { "done" } else { "open" };
        let local = checks.iter().filter(|(text, _)| *text == a.text).map(|(_, c)| c).max_by_key(|c| instant(&c.checked_at));
        let check = kept_check(a.check.as_ref(), local);
        let check = check.as_ref();
        t.execute(
            "INSERT INTO actions (meeting_id, owner, text, due, status, check_status, check_evidence, check_url, checked_at) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                meeting_id,
                a.owner,
                a.text,
                a.due,
                status,
                check.map(|c| &c.status),
                check.map(|c| &c.evidence),
                check.and_then(|c| c.url.as_ref()),
                check.map(|c| &c.checked_at)
            ],
        )?;
    }
    Ok(())
}

impl Db {
    /// Meeting that has this share id (the user's own or an imported one), with its origin.
    pub(crate) fn share_row(&self, share_id: &str) -> Result<Option<ShareRow>> {
        self.with(|c| share_row(c, share_id))
    }

    /// Share id of a meeting, given (a random UUID) the first time it is exported; an imported
    /// meeting keeps the one of the file it came from.
    pub(crate) fn meeting_share_id(&self, meeting_id: &str) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        self.tx(|t| {
            t.execute(
                "INSERT INTO meeting_shares (meeting_id, share_id) VALUES (?1,?2) ON CONFLICT(meeting_id) DO NOTHING",
                params![meeting_id, id],
            )?;
            t.query_row("SELECT share_id FROM meeting_shares WHERE meeting_id=?1", [meeting_id], |r| r.get(0))
        })
    }

    /// Where a meeting came from, when it was imported.
    pub(crate) fn meeting_import(&self, meeting_id: &str) -> Result<Option<MeetingImport>> {
        self.with(|c| {
            c.query_row(
                "SELECT imported_from, imported_at, COALESCE(exported_at, '') FROM meeting_shares \
                 WHERE meeting_id=?1 AND imported_at IS NOT NULL",
                [meeting_id],
                |r| Ok(MeetingImport { from: r.get(0)?, imported_at: r.get(1)?, exported_at: r.get(2)? }),
            )
            .optional()
        })
    }

    /// Imports a shared meeting, in one transaction. A share id already known (the user's own
    /// meeting, or one imported before) writes nothing, unless the file is a newer export of an
    /// imported meeting and `update` is asked: its content is then replaced (the recipient's
    /// title, project and confidentiality stay). Otherwise a new meeting is created.
    ///
    /// # Errors
    ///
    /// Fails, writing nothing, when the chosen project does not exist or is archived.
    pub(crate) fn import_shared_meeting(&self, m: &ImportedMeeting<'_>) -> Result<ImportOutcome> {
        self.try_tx(|t| import_meeting(t, m))
    }

    /// Project that has this share id (the user's own, or one a file of that project made or
    /// filled first).
    pub(crate) fn project_by_share_id(&self, share_id: &str) -> Result<Option<i64>> {
        self.with(|c| c.query_row("SELECT project_id FROM project_shares WHERE share_id=?1", [share_id], |r| r.get(0)).optional())
    }

    /// Share id of a project, given (a random UUID) the first time it is exported; a project that
    /// came from a file keeps the one of that file.
    pub(crate) fn project_share_id(&self, project_id: i64) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        self.tx(|t| {
            t.execute(
                "INSERT INTO project_shares (project_id, share_id) VALUES (?1,?2) ON CONFLICT(project_id) DO NOTHING",
                params![project_id, id],
            )?;
            t.query_row("SELECT share_id FROM project_shares WHERE project_id=?1", [project_id], |r| r.get(0))
        })
    }

    /// Imports a shared project, in one transaction: the project is created (or the existing one
    /// checked: it must exist and not be archived), then each meeting is imported into it as
    /// [`Db::import_shared_meeting`] does (a share id already known writes nothing, or updates a
    /// newer export of an imported meeting when asked; the project of such a meeting stays the
    /// recipient's). The project takes the file's share id when neither has one yet, so that a later
    /// file of the same project is recognised; otherwise the share ids stay as they are.
    ///
    /// # Errors
    ///
    /// Fails, writing nothing, when the existing project does not exist or is archived.
    pub(crate) fn import_shared_project(&self, p: &ImportedProject<'_>) -> Result<ProjectImportOutcome> {
        self.try_tx(|t| {
            let (project_id, project_created) = match &p.into {
                ProjectInto::New(n) => (insert_project(t, n, &SettingsJson::new(n.settings)?)?, true),
                ProjectInto::Existing(id) => {
                    open_project(t, *id)?;
                    (*id, false)
                }
            };
            // A project that already has a share id, or a share id another project already has:
            // nothing changes.
            t.execute(
                "INSERT INTO project_shares (project_id, share_id, imported_from, imported_at, exported_at) VALUES (?1,?2,?3,?4,?5) \
                 ON CONFLICT DO NOTHING",
                params![project_id, p.project.share_id, p.manifest.sender, now_iso(), p.manifest.exported_at],
            )?;
            let mut meetings = vec![];
            for &(meeting, confidential) in &p.meetings {
                let options = ImportOptions { project_id: Some(project_id), confidential, update: p.update };
                meetings.push(import_meeting(
                    t,
                    &ImportedMeeting {
                        manifest: p.manifest,
                        meeting,
                        options: &options,
                        confidential,
                        fallback_title: p.fallback_title,
                        correlation: p.correlation,
                    },
                )?);
            }
            Ok(ProjectImportOutcome { project_id, project_created, meetings })
        })
    }
}

/// [`Db::import_shared_meeting`] within a transaction. A newer export of a file merged into one of
/// the user's meetings, or of a meeting that took in a merged file, is merged again (its new content
/// added: `crate::share::merge`) rather than replacing anything.
fn import_meeting(t: &Transaction<'_>, m: &ImportedMeeting<'_>) -> Result<ImportOutcome> {
    if let Some(row) = share_row(t, &m.meeting.share_id)? {
        if !(m.options.update && row.older_than(&m.manifest.exported_at)) {
            return Ok(ImportOutcome { meeting_id: row.meeting_id, status: ImportStatus::Existing });
        }
        if row.merged {
            super::merges::merge_file(t, &row.meeting_id, m.manifest, m.meeting)?;
            return Ok(ImportOutcome { meeting_id: row.meeting_id, status: ImportStatus::Updated });
        }
        if super::merges::has_merges(t, &row.meeting_id)? {
            // Its own file, newer: its labels are those of the meeting already.
            super::merges::merge_content(t, &row.meeting_id, m.manifest.transcript, m.meeting, &m.meeting.share_id, None)?;
        } else {
            write_content(t, &row.meeting_id, m)?;
        }
        t.execute(
            "UPDATE meeting_shares SET imported_from=?2, exported_at=?3 WHERE meeting_id=?1",
            params![row.meeting_id, m.manifest.sender, m.manifest.exported_at],
        )?;
        return Ok(ImportOutcome { meeting_id: row.meeting_id, status: ImportStatus::Updated });
    }
    Ok(ImportOutcome { meeting_id: create(t, m)?, status: ImportStatus::Created })
}
