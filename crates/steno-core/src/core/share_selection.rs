//! Several meetings or projects shared at once (issue #552): one `.steno` file per selected meeting,
//! or per selected project with its meetings, in one `.zip` (format in `crate::share::archive`);
//! and such an archive opened: what it holds, then its files imported in one go. The rules are those
//! of a file shared or received alone: each file is written by `export_meeting_file` /
//! `export_project_file` and read with the same checks; what cannot be shared is left out, and named
//! before the archive is written. The app, the web version and the CLI share this implementation.

use super::Core;
use super::share::project_import_changed;
use crate::events::CoreEvent;
use crate::inbound;
use crate::model::{Meeting, Project};
use crate::share::archive::{
    self, ArchiveFileOutcome, ArchiveFilePreview, ArchiveImportOutcome, ArchivePreview, MAX_ARCHIVE_FILES, SelectedId, Selection,
    SelectionArchive, SelectionLeftOut, SelectionLeftOutReason, SelectionShare,
};
use crate::share::{
    self, ImportOptions, ImportOutcome, ImportStatus, ProjectImportOptions, ProjectImportOutcome, ProjectTarget, SharedFile,
};
use anyhow::{Context, Result, bail};
use std::path::Path;

/// The meeting ids of a selection to share: at most [`MAX_ARCHIVE_FILES`], each a meeting id,
/// repeats dropped. Also checked by the API as it reads them.
pub(crate) fn checked_archive_meeting_ids(ids: &[String]) -> Result<Vec<String>> {
    inbound::list::checked_ids("meetingIds", ids, MAX_ARCHIVE_FILES, |id| crate::paths::valid_meeting_id(id))
}

/// The project ids of a selection to share: at most [`MAX_ARCHIVE_FILES`], each positive, repeats
/// dropped. Also checked by the API as it reads them.
pub(crate) fn checked_archive_project_ids(ids: &[i64]) -> Result<Vec<i64>> {
    inbound::list::checked_ids("projectIds", ids, MAX_ARCHIVE_FILES, |id| *id > 0)
}

/// What a file of an archive was once imported.
enum Imported {
    Meeting(ImportOutcome),
    Project(ProjectImportOutcome),
}

impl Core {
    /// Whether the meeting can be shared now: the meeting, or why it is left out (confidential,
    /// planned, live: as `export_meeting_file` refuses it; not found).
    fn shared_meeting_verdict(&self, id: &str) -> Result<Result<Meeting, SelectionLeftOut>> {
        let Some(m) = self.inner.db.get_meeting(id)? else {
            return Ok(Err(SelectionLeftOut {
                id: SelectedId::Meeting(id.to_string()),
                title: None,
                reason: SelectionLeftOutReason::NotFound,
            }));
        };
        let reason = match m.status.as_str() {
            _ if m.confidential => SelectionLeftOutReason::Confidential,
            "planned" => SelectionLeftOutReason::Planned,
            "live" => SelectionLeftOutReason::Live,
            _ => return Ok(Ok(m)),
        };
        Ok(Err(SelectionLeftOut { id: SelectedId::Meeting(m.id), title: m.title, reason }))
    }

    /// Whether the project can be shared now: the project, or why it is left out (confidential, not
    /// found).
    fn shared_project_verdict(&self, id: i64) -> Result<Result<Project, SelectionLeftOut>> {
        let Some(p) = self.inner.db.get_project(id)? else {
            return Ok(Err(SelectionLeftOut { id: SelectedId::Project(id), title: None, reason: SelectionLeftOutReason::NotFound }));
        };
        if p.confidential {
            return Ok(Err(SelectionLeftOut {
                id: SelectedId::Project(id),
                title: Some(p.name),
                reason: SelectionLeftOutReason::Confidential,
            }));
        }
        Ok(Ok(p))
    }

    /// What sharing the selection would do now: how many files the archive would hold, the items
    /// left out with their reason (in the order given), and for projects the meetings left out of
    /// their files. Writes nothing.
    ///
    /// # Errors
    ///
    /// Refused, before anything is read, over [`MAX_ARCHIVE_FILES`] ids or with an id that cannot be
    /// a meeting's (a project's); refused for a project with more meetings than a file holds; fails
    /// when the database cannot be read.
    pub fn preview_share_selection(&self, selection: &Selection) -> Result<SelectionShare> {
        let mut out = SelectionShare::default();
        match selection {
            Selection::Meetings(ids) => {
                for id in checked_archive_meeting_ids(ids)? {
                    match self.shared_meeting_verdict(&id)? {
                        Ok(_) => out.files += 1,
                        Err(left) => out.left_out.push(left),
                    }
                }
            }
            Selection::Projects(ids) => {
                for id in checked_archive_project_ids(ids)? {
                    match self.shared_project_verdict(id)? {
                        Ok(_) => {
                            out.meetings_left_out.extend(self.project_file_meetings(id)?.1);
                            out.files += 1;
                        }
                        Err(left) => out.left_out.push(left),
                    }
                }
            }
        }
        Ok(out)
    }

    /// The selection as an archive of `.steno` files: each meeting as [`Core::export_meeting_file`]
    /// writes it, or each project as [`Core::export_project_file`] does (with its meetings), with the
    /// transcripts when `transcript` is true, each file protected by `password` when there is one
    /// (each one on its own: it can be opened alone once unzipped). Named after
    /// [`share::file_name`] or [`share::project_file_name`], each name used once. What cannot be shared
    /// is left out and returned with the archive: a confidential, planned or live meeting, a
    /// confidential project, an unknown id, and an item that became so while the archive was
    /// written; so are the meetings left out of each project's file.
    ///
    /// # Errors
    ///
    /// Refused for a password of fewer than 8 or more than 1,024 characters (checked first: nothing
    /// gets a share id then), for ids as [`Core::preview_share_selection`] refuses them, when nothing
    /// can be shared, and over the archive's limits ([`archive::MAX_ARCHIVE_BYTES`]); fails as the
    /// export of one file fails otherwise (nothing is returned then).
    pub fn export_selection_archive(&self, selection: &Selection, transcript: bool, password: Option<&str>) -> Result<SelectionArchive> {
        if let Some(p) = password {
            share::crypt::check_password(p)?;
        }
        let mut writer = archive::Writer::new();
        let mut done = SelectionShare::default();
        match selection {
            Selection::Meetings(ids) => {
                for id in checked_archive_meeting_ids(ids)? {
                    let m = match self.shared_meeting_verdict(&id)? {
                        Ok(m) => m,
                        Err(left) => {
                            done.left_out.push(left);
                            continue;
                        }
                    };
                    match self.export_meeting_file(&id, transcript, password) {
                        Ok(bytes) => {
                            writer.add(&share::file_name(&m), &bytes)?;
                            done.files += 1;
                        }
                        // Made confidential, or started, meanwhile: left out as the preview now would.
                        Err(e) => match self.shared_meeting_verdict(&id)? {
                            Err(left) => done.left_out.push(left),
                            Ok(_) => return Err(e),
                        },
                    }
                }
            }
            Selection::Projects(ids) => {
                for id in checked_archive_project_ids(ids)? {
                    let p = match self.shared_project_verdict(id)? {
                        Ok(p) => p,
                        Err(left) => {
                            done.left_out.push(left);
                            continue;
                        }
                    };
                    match self.export_project_file(id, transcript, password) {
                        Ok(file) => {
                            writer.add(&share::project_file_name(&p), &file.bytes)?;
                            done.meetings_left_out.extend(file.left_out);
                            done.files += 1;
                        }
                        Err(e) => match self.shared_project_verdict(id)? {
                            Err(left) => done.left_out.push(left),
                            Ok(_) => return Err(e),
                        },
                    }
                }
            }
        }
        let bytes = writer.finish()?;
        tracing::info!("{} .steno files written in an archive ({} items left out)", done.files, done.left_out.len());
        Ok(SelectionArchive { bytes, name: self.selection_archive_name(selection), share: done })
    }

    /// Name proposed for the archive of a selection: `steno-reunions-<date>.zip` or
    /// `steno-projets-<date>.zip` (in English, `steno-meetings-…`, `steno-projects-…`), the local date.
    #[must_use]
    pub fn selection_archive_name(&self, selection: &Selection) -> String {
        let what = match selection {
            Selection::Meetings(_) => self.inner.tr("reunions", "meetings"),
            Selection::Projects(_) => self.inner.tr("projets", "projects"),
        };
        let day = jiff::Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::system()).date();
        format!("steno-{what}-{day}.{}", archive::ARCHIVE_EXTENSION)
    }

    /// Writes the archive of the selection at `path`, chosen by the user in the save window (the
    /// app's `save_selection_archive`): the same archive as [`Core::export_selection_archive`], with
    /// the same refusals, checked once the user has chosen where to write it. Returns what it holds
    /// and what was left out.
    ///
    /// # Errors
    ///
    /// As [`Core::export_selection_archive`], and when the file cannot be written.
    pub fn write_selection_archive(
        &self,
        selection: &Selection,
        transcript: bool,
        password: Option<&str>,
        path: &Path,
    ) -> Result<SelectionShare> {
        let out = self.export_selection_archive(selection, transcript, password)?;
        std::fs::write(path, out.bytes).with_context(|| format!("écriture de {}", path.display()))?;
        Ok(out.share)
    }

    /// What an archive of `.steno` files holds (`share::archive::open`): each file, with what it
    /// holds as [`Core::inspect_meeting_file`] says it (the local meetings and project it already
    /// is), or why it cannot be read. Writes nothing.
    ///
    /// # Errors
    ///
    /// The refusals of the archive as a whole (`share::archive::open`): [`share::PasswordRequired`] when it
    /// holds a protected file and no password is given, « mot de passe incorrect ou fichier
    /// endommagé » when the password does not open its first protected file.
    pub fn inspect_archive(&self, bytes: &[u8], password: Option<&str>) -> Result<ArchivePreview> {
        let lang = self.inner.lang();
        let mut files = vec![];
        for entry in archive::open(bytes, password)? {
            let (preview, error) = match entry.file {
                Ok(file) => (Some(self.share_preview(file, false)?), None),
                Err(e) => (None, Some(crate::i18n_messages::localize(lang, &format!("{e:#}")))),
            };
            files.push(ArchiveFilePreview { name: entry.name, preview, error });
        }
        Ok(ArchivePreview { files })
    }

    /// Imports the files of an archive of `.steno` files, one transaction per file, in the archive's
    /// order. A meeting file is imported as [`Core::import_meeting_file`] imports it with `options`:
    /// into `options.project_id` (none: no project), confidential when asked, a meeting already here
    /// left as it is unless it is a newer export and `options.update` is asked. A project file is
    /// imported as [`Core::import_project_file`] imports it, into the project already imported from a
    /// file of the same project when it is not archived, otherwise into a new project (confidential
    /// when asked). A file that cannot be read, or whose import fails, is given with its reason and
    /// nothing of it is written; the others are still imported. No merge: a meeting file goes into one
    /// of the user's meetings only alone ([`Core::merge_meeting_file`]). The windows are told once.
    ///
    /// # Errors
    ///
    /// Refused, writing nothing, for an unknown or archived `options.project_id`, and as
    /// [`Core::inspect_archive`] refuses the archive.
    pub fn import_archive(&self, bytes: &[u8], password: Option<&str>, options: &ImportOptions) -> Result<ArchiveImportOutcome> {
        if let Some(id) = options.project_id {
            let p = self.inner.db.get_project(id)?.context("projet introuvable")?;
            if p.archived {
                bail!("ce projet est archivé");
            }
        }
        let lang = self.inner.lang();
        let mut files = vec![];
        let mut changed = false;
        for entry in archive::open(bytes, password)? {
            let imported = entry.file.and_then(|file| self.import_archived_file(&file, options));
            let (meeting, project, error) = match imported {
                Ok(Imported::Meeting(m)) => {
                    changed |= m.status != ImportStatus::Existing;
                    (Some(m), None, None)
                }
                Ok(Imported::Project(p)) => {
                    changed |= project_import_changed(&p);
                    (None, Some(p), None)
                }
                Err(e) => {
                    tracing::warn!("archive: {} not imported: {e:#}", entry.name);
                    (None, None, Some(crate::i18n_messages::localize(lang, &format!("{e:#}"))))
                }
            };
            files.push(ArchiveFileOutcome { name: entry.name, meeting, project, error });
        }
        if changed {
            self.inner.emit(CoreEvent::MeetingsChanged);
        }
        Ok(ArchiveImportOutcome { files })
    }

    /// Imports one file of an archive (see [`Core::import_archive`]).
    fn import_archived_file(&self, file: &SharedFile, options: &ImportOptions) -> Result<Imported> {
        let Some(project) = &file.project else {
            return self.import_read_meeting(file, options).map(Imported::Meeting);
        };
        let db = &self.inner.db;
        let known = match db.project_by_share_id(&project.share_id)? {
            Some(id) => db.get_project(id)?.filter(|p| !p.archived).map(|p| p.id),
            None => None,
        };
        let options = ProjectImportOptions {
            target: known.map_or(ProjectTarget::New, ProjectTarget::Existing),
            confidential: options.confidential,
            update: options.update,
        };
        self.import_read_project(file, &options).map(Imported::Project)
    }
}
