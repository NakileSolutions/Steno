//! Meetings and projects shared as `.steno` files: export, inspection, import and merge (format in
//! `crate::share`). No AI call: an imported meeting arrives with the summary written by the sender;
//! a meeting a file is merged into gets a new summary through the usual summary job.

use super::Core;
use crate::db::{ImportedMeeting, ImportedProject, MergedMeeting, ProjectInto};
use crate::events::CoreEvent;
use crate::inbound;
use crate::model::{ActionCheck, Meeting, Project, ReportRef};
use crate::share::{
    self, ExistingMeeting, ExistingProject, ImportOptions, ImportOutcome, ImportStatus, LeftOutMeeting, LeftOutReason, Manifest,
    MergeOutcome, OpenedFile, ProjectFileExport, ProjectFilePreview, ProjectImportOptions, ProjectImportOutcome, ProjectTarget,
    SharePreview, SharedAction, SharedCheck, SharedDecision, SharedMeeting, SharedMeetingPreview, SharedNote, SharedParticipant,
    SharedProject, SharedProjectPreview, SharedRef, SharedSegment, SharedSummary,
};
use anyhow::{Context, Result, bail};
use std::path::Path;

/// A meeting is shared once it took place, and never when it is confidential (a meeting of a
/// confidential project is).
fn shareable(m: &Meeting) -> Result<()> {
    if m.confidential {
        bail!("réunion confidentielle : partage impossible");
    }
    match m.status.as_str() {
        "planned" => bail!("cette réunion n'a pas encore eu lieu"),
        "live" => bail!("la réunion est encore en cours"),
        _ => Ok(()),
    }
}

/// Who writes a file: the name the file gives (`profile.name`, if any) and the name the user's own
/// voice and actions take in it (that name, or « Expéditeur » / "Sender").
struct Sender {
    name: Option<String>,
    me: String,
}

/// The manifest of a file of `kind` written now.
fn manifest(kind: &str, sender: &Sender, transcript: bool, meetings: Vec<String>, now: jiff::Timestamp) -> Result<Manifest> {
    Ok(Manifest {
        format: share::FORMAT.into(),
        version: share::VERSION,
        kind: kind.into(),
        exported_at: now.round(jiff::Unit::Millisecond)?.to_string(),
        app_version: env!("CARGO_PKG_VERSION").into(),
        sender: sender.name.clone(),
        transcript,
        meetings,
    })
}

/// The file written (`plain`), read back as the recipient's Sténo will (what it would refuse is not
/// shared), then protected by `password` when there is one.
fn finished(plain: Vec<u8>, password: Option<&str>) -> Result<Vec<u8>> {
    share::read(&plain)?;
    match password {
        Some(p) => share::protect(&plain, p),
        None => Ok(plain),
    }
}

/// An action owner that names the user (`Moi`, `Me`).
fn is_me(owner: &str) -> bool {
    let o = owner.trim();
    o.eq_ignore_ascii_case("moi") || o.eq_ignore_ascii_case("me")
}

/// A sentence's offset in the recording, as the recipient accepts it (finite, not negative);
/// left out otherwise.
fn offset(t: Option<f64>) -> Option<f64> {
    t.filter(|t| t.is_finite() && *t >= 0.0)
}

/// A short text of the sender's own data as the recipient accepts it: on one line, at most `max`
/// characters (a longer one is cut and ends with `…`); `None` when empty.
fn line(s: &str, max: usize) -> Option<String> {
    let mut t = inbound::text::single_line(s, max);
    if t.chars().count() > max {
        // `single_line` adds its `…` after `max` characters.
        t = inbound::text::single_line(s, max.saturating_sub(1));
    }
    Some(t).filter(|t| !t.is_empty())
}

/// An https link of the sender's own data, as the recipient accepts it; `None` for any other.
fn https(url: &str) -> Option<String> {
    inbound::url::checked_url(url, share::MAX_URL, share::LINK_SCHEMES)
}

/// A reference of the summary, only when it has an https link: one without may name something
/// only the sender can reach (a local path, a private host).
fn shared_ref(r: &ReportRef) -> Option<SharedRef> {
    Some(SharedRef {
        url: https(r.url.as_deref()?)?,
        kind: line(&r.kind, share::MAX_REF_KEY),
        reference: line(&r.reference, share::MAX_REF_KEY),
        title: r.title.as_deref().and_then(|t| line(t, share::MAX_REF_TITLE)),
        verified: r.verified,
        note: r.note.as_deref().and_then(|n| line(n, share::MAX_NOTE)),
    })
}

/// An action's check, only with a time the recipient accepts (readable, not too far after `now`);
/// its link only when it is https.
fn shared_check(c: &ActionCheck, now: jiff::Timestamp) -> Option<SharedCheck> {
    let at = inbound::date::rfc3339("checked_at", &c.checked_at).ok()?;
    inbound::date::not_after("checked_at", at, now, share::MAX_CLOCK_AHEAD).ok()?;
    Some(SharedCheck {
        status: c.status.to_string(),
        evidence: line(&c.evidence, share::MAX_NOTE),
        url: c.url.as_deref().and_then(https),
        checked_at: c.checked_at.clone(),
    })
}

impl Core {
    /// The meeting as a `.steno` file (zip bytes); with its transcript when `transcript` is true,
    /// never its private sentences or echoes. The user's own voice, and the actions they own, take
    /// their name (`profile.name`, « Expéditeur » / "Sender" without one); speakers they renamed
    /// take that name, the others keep their label. Only the decisions that stand are kept. The
    /// summary's references and the actions' checks go with it, their links only when they are
    /// https (a reference without such a link is left out). Gives the meeting its share id the
    /// first time. With a `password`, the file is protected by it ([`share::protect`]).
    ///
    /// # Errors
    ///
    /// Refused for a confidential meeting (also when it becomes so while the file is written), for
    /// a planned meeting or one being listened to, and for a password of fewer than 8 or more than
    /// 1,024 characters (checked first: the meeting then gets no share id).
    pub fn export_meeting_file(&self, id: &str, transcript: bool, password: Option<&str>) -> Result<Vec<u8>> {
        if let Some(p) = password {
            share::crypt::check_password(p)?;
        }
        let db = &self.inner.db;
        let m = db.get_meeting(id)?.context("réunion introuvable")?;
        shareable(&m)?;
        let sender = self.share_sender();
        let now = jiff::Timestamp::now();
        let meeting = self.shared_meeting(&m, transcript, &sender, now)?;
        let manifest = manifest(share::KIND_MEETING, &sender, transcript, vec![meeting.share_id.clone()], now)?;
        let bytes = finished(share::write(&manifest, None, &[meeting])?, password)?;
        // Made confidential while the file was being written: not shared.
        shareable(&db.get_meeting(id)?.context("réunion introuvable")?)?;
        Ok(bytes)
    }

    /// The sender of the files this Sténo writes: the user's name, if they gave one.
    fn share_sender(&self) -> Sender {
        let name = Some(self.settings().profile.name.trim().to_string()).filter(|n| !n.is_empty());
        let me = name.clone().unwrap_or_else(|| crate::i18n::tr(self.inner.lang(), "Expéditeur", "Sender"));
        Sender { name, me }
    }

    /// What a file holds of the meeting `m` (see [`Core::export_meeting_file`]), which must be
    /// shareable. Gives it its share id the first time.
    fn shared_meeting(&self, m: &Meeting, transcript: bool, sender: &Sender, now: jiff::Timestamp) -> Result<SharedMeeting> {
        let db = &self.inner.db;
        let id = m.id.as_str();
        let lang = self.inner.lang();
        let me = &sender.me;
        let share_id = db.meeting_share_id(id)?;
        let segments = if transcript { self.shared_segments(m, sender, |_| true)? } else { vec![] };
        // The notes go with the transcript they point into; those of asides never.
        let notes = if transcript {
            db.public_notes(id)?
                .into_iter()
                .map(|n| SharedNote { ts: n.ts, at_s: n.at_s.and_then(|t| offset(Some(t))), kind: n.kind, text: n.text })
                .collect()
        } else {
            vec![]
        };
        // Same for an end of meeting recorded before its start (clock changed meanwhile).
        let instant = |t: &str| steno_protocol::parse_rfc3339(t).map(|t| t.timestamp());
        let ended_at = m.ended_at.clone().filter(|end| instant(end) >= instant(&m.started_at));
        // As in `export_project_markdown`: a decision replaced in a confidential meeting still
        // stands, as if that meeting did not exist.
        let mut decisions = vec![];
        for d in db.decisions(id)? {
            let standing = match &d.replaced_in {
                None => true,
                Some(by) => db.get_meeting(by)?.is_none_or(|b| b.confidential),
            };
            if standing {
                decisions.push(SharedDecision { text: d.text });
            }
        }
        let actions = db
            .actions(id)?
            .into_iter()
            .map(|a| SharedAction {
                check: a.check.as_ref().and_then(|c| shared_check(c, now)),
                owner: a.owner.map(|o| if is_me(&o) { me.clone() } else { o }),
                text: a.text,
                due: a.due,
                status: a.status,
            })
            .collect();
        Ok(SharedMeeting {
            share_id,
            title: m.title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| crate::i18n::tr(lang, "Réunion", "Meeting")),
            started_at: m.started_at.clone(),
            ended_at,
            call_app: m.call_app.clone(),
            summary: db.get_report(id)?.map(|r| SharedSummary { markdown: r.markdown, provider: r.provider, model: r.model }),
            refs: db.refs(id)?.iter().filter_map(shared_ref).take(share::MAX_REFS).collect(),
            decisions,
            actions,
            speakers: vec![],
            participants: db.participants(id)?.into_iter().map(|p| SharedParticipant { name: p.name }).collect(),
            segments,
            notes,
        })
    }

    /// The sentences of the meeting `m` that `keep` keeps, as a file holds them: never a private
    /// sentence or an echo; the user's own voice takes the sender's name, a renamed speaker their
    /// name, the others keep their label.
    fn shared_segments(&self, m: &Meeting, sender: &Sender, keep: impl Fn(&crate::model::Segment) -> bool) -> Result<Vec<SharedSegment>> {
        let db = &self.inner.db;
        let names = crate::prompts::speaker_names(&db.speakers(&m.id)?);
        // In person, every voice goes through the microphone: only `Moi` is the user there.
        let own_voice = |s: &crate::model::Segment| s.speaker == "Moi" || (s.channel == "me" && !m.in_person());
        Ok(db
            .segments(&m.id, false, false)?
            .into_iter()
            .filter(|s| keep(s))
            .map(|s| SharedSegment {
                speaker: if own_voice(&s) {
                    sender.me.clone()
                } else {
                    // Not renamed: the label itself (`Eux-3`), which the recipient's Sténo shows in
                    // its own language.
                    names.get(&s.speaker).cloned().unwrap_or_else(|| s.speaker.clone())
                },
                ts: s.ts,
                t0: offset(s.t0),
                // An end before the start is left out rather than refused by the recipient.
                t1: offset(s.t1).filter(|end| offset(s.t0).is_none_or(|start| *end >= start)),
                text: s.text,
            })
            .collect())
    }

    /// An extract as a `.steno` meeting file (zip bytes, protected by `password` when there is
    /// one): a meeting of its own (its own share id, given the first time) holding only the
    /// extract's sentences, titled `<meeting> — <extract>`, with the meeting's start. Never a
    /// summary, decisions, actions, notes, participants, an aside sentence or an echo. Same rules
    /// as [`Core::export_meeting_file`] for the meeting it comes from.
    ///
    /// # Errors
    ///
    /// Refused for an unknown extract, an extract without sentences left, a confidential meeting
    /// (also when it becomes so while the file is written), a planned or live one, and a password
    /// of fewer than 8 or more than 1,024 characters (checked first).
    pub fn export_extract_file(&self, extract_id: i64, password: Option<&str>) -> Result<Vec<u8>> {
        if let Some(p) = password {
            share::crypt::check_password(p)?;
        }
        let db = &self.inner.db;
        let e = db.extract(extract_id)?.context("extrait introuvable")?;
        let m = db.get_meeting(&e.meeting_id)?.context("réunion introuvable")?;
        shareable(&m)?;
        if e.sentences.is_empty() {
            bail!("ce passage n'est plus dans la transcription");
        }
        let lang = self.inner.lang();
        let sender = self.share_sender();
        let now = jiff::Timestamp::now();
        let ids: std::collections::HashSet<i64> = e.sentences.iter().map(|s| s.segment_id).collect();
        let segments = self.shared_segments(&m, &sender, |s| ids.contains(&s.id))?;
        let meeting_title = m.title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| crate::i18n::tr(lang, "Réunion", "Meeting"));
        let label = e.title.clone().unwrap_or_else(|| {
            let word = crate::i18n::tr(lang, "extrait", "extract");
            crate::export::extract_times(&e).map_or_else(|| word.clone(), |times| format!("{word} {times}"))
        });
        let title = line(&format!("{meeting_title} — {label}"), share::MAX_TITLE).unwrap_or(meeting_title);
        let instant = |t: &str| steno_protocol::parse_rfc3339(t).map(|t| t.timestamp());
        let meeting = SharedMeeting {
            share_id: db.extract_share_id(extract_id)?,
            title,
            started_at: m.started_at.clone(),
            ended_at: m.ended_at.clone().filter(|end| instant(end) >= instant(&m.started_at)),
            call_app: m.call_app.clone(),
            summary: None,
            refs: vec![],
            decisions: vec![],
            actions: vec![],
            speakers: vec![],
            participants: vec![],
            segments,
            notes: vec![],
        };
        let manifest = manifest(share::KIND_MEETING, &sender, true, vec![meeting.share_id.clone()], now)?;
        let bytes = finished(share::write(&manifest, None, &[meeting])?, password)?;
        // Made confidential (its extracts then go) while the file was being written: not shared.
        shareable(&db.get_meeting(&e.meeting_id)?.context("réunion introuvable")?)?;
        if db.extract(extract_id)?.is_none() {
            bail!("extrait introuvable");
        }
        Ok(bytes)
    }

    /// Writes [`Core::export_extract_file`] at `path`, chosen by the user in the save window.
    ///
    /// # Errors
    ///
    /// As [`Core::export_extract_file`], and when the file cannot be written.
    pub fn write_extract_file(&self, extract_id: i64, password: Option<&str>, path: &Path) -> Result<()> {
        let bytes = self.export_extract_file(extract_id, password)?;
        std::fs::write(path, bytes).with_context(|| format!("écriture de {}", path.display()))
    }

    /// Name proposed when the meeting is saved as a `.steno` file ([`share::file_name`]).
    ///
    /// # Errors
    ///
    /// Fails for an unknown meeting.
    pub fn meeting_file_name(&self, id: &str) -> Result<String> {
        Ok(share::file_name(&self.inner.db.get_meeting(id)?.context("réunion introuvable")?))
    }

    /// Writes the meeting as a `.steno` file at `path`, chosen by the user in the save window
    /// (the app's `save_meeting_file`): the same file as [`Core::export_meeting_file`], with the
    /// same refusals, checked once the user has chosen where to write it (protected by `password`
    /// when there is one).
    ///
    /// # Errors
    ///
    /// As [`Core::export_meeting_file`], and when the file cannot be written.
    pub fn write_meeting_file(&self, id: &str, transcript: bool, password: Option<&str>, path: &Path) -> Result<()> {
        let bytes = self.export_meeting_file(id, transcript, password)?;
        std::fs::write(path, bytes).with_context(|| format!("écriture de {}", path.display()))
    }

    /// Reads the `.steno` file at `path` (opened from the OS, or picked by the user): what it holds,
    /// as [`Core::inspect_meeting_file`] (`password` for a protected file), and its content in base64
    /// as read (still protected), so that the import uses exactly what was previewed. The path is
    /// untrusted: only a regular `*.steno` file is read, with a bound ([`share::read_file`]). Writes
    /// nothing.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read (see [`share::read_file`], [`share::unlock`] and
    /// [`share::read`]).
    pub fn open_meeting_file(&self, path: &Path, password: Option<&str>) -> Result<OpenedFile> {
        let bytes = share::read_file(path)?;
        let preview = self.inspect_meeting_file(&bytes, password)?;
        Ok(OpenedFile { data: share::encode_base64(&bytes), preview })
    }

    /// What a `.steno` file holds, of either kind: each meeting and the local meeting it already is
    /// (the user's own or one imported before), and for a `project` file its project and the local
    /// project that has its share id. A protected file is decrypted with `password` first
    /// ([`share::unlock`]). Writes nothing.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read (see [`share::unlock`] and [`share::read`]): a protected
    /// file without a password with [`share::PasswordRequired`].
    pub fn inspect_meeting_file(&self, bytes: &[u8], password: Option<&str>) -> Result<SharePreview> {
        let file = share::read(&share::unlock(bytes, password)?)?;
        self.share_preview(file, true)
    }

    /// What the file `file`, read and checked, holds (see [`Core::inspect_meeting_file`]); with
    /// `merge`, a meeting file not here yet gets the meetings it may be merged into. Writes nothing.
    pub(super) fn share_preview(&self, file: share::SharedFile, merge: bool) -> Result<SharePreview> {
        let db = &self.inner.db;
        let mut meetings = vec![];
        for m in &file.meetings {
            let existing = db.share_row(&m.share_id)?.map(|row| ExistingMeeting {
                newer: row.older_than(&file.manifest.exported_at),
                meeting_id: row.meeting_id,
                from: row.imported_from,
                merged: row.merged,
            });
            meetings.push(SharedMeetingPreview {
                share_id: m.share_id.clone(),
                title: m.title.clone(),
                started_at: m.started_at.clone(),
                ended_at: m.ended_at.clone(),
                segments: m.segments.len(),
                decisions: m.decisions.len(),
                actions: m.actions.len(),
                refs: m.refs.len(),
                existing,
            });
        }
        let project = match &file.project {
            Some(p) => {
                let local = match db.project_by_share_id(&p.share_id)? {
                    Some(id) => db.get_project(id)?,
                    None => None,
                };
                Some(SharedProjectPreview {
                    share_id: p.share_id.clone(),
                    name: p.template.name.clone(),
                    existing: local.map(|l| ExistingProject { project_id: l.id, name: l.name, archived: l.archived }),
                })
            }
            None => None,
        };
        let existing = if project.is_none() { meetings.first().and_then(|m| m.existing.clone()) } else { None };
        // A meeting file not here yet: the meetings that took place at the same time.
        let merge_candidates = match (&project, &existing, file.meetings.first().and_then(share::merge::file_span)) {
            (None, None, Some(span)) if merge => db.merge_candidates(span)?,
            _ => vec![],
        };
        Ok(SharePreview {
            meetings,
            kind: file.manifest.kind,
            sender: file.manifest.sender,
            exported_at: file.manifest.exported_at,
            transcript: file.manifest.transcript,
            existing,
            project,
            merge_candidates,
        })
    }

    /// Merges a `meeting` file into the user's meeting `target` instead of importing it as a new
    /// meeting, the data in one transaction (`share::merge` holds the rules): the file's sentences
    /// that the meeting does not have yet join its transcript in the order of the wall clock (its own
    /// are kept when a sentence is on both sides), on channel `them` with the names and labels of the
    /// file (its labels never mix with the meeting's); its decisions, actions and links that the meeting
    /// does not have are added, and stay when the summary is written again. Nothing of the meeting is
    /// removed or changed: it keeps its id, title, project and confidentiality. The file's share id is
    /// attached to it: the same file opened again opens it, and a newer export merges its new content
    /// (here, or with `update` in [`Core::import_meeting_file`]). Then, when sentences, decisions or
    /// actions were added, a new summary is queued exactly as « Régénérer » does (for a confidential
    /// meeting, only when the local AI writes it: D-001); the merge itself makes no AI call. A
    /// protected file is decrypted with `password` first.
    ///
    /// # Errors
    ///
    /// Fails, writing nothing, when the file cannot be read (as [`Core::import_meeting_file`]), when it
    /// holds a project, when it already is one of the user's meetings or was merged into another one,
    /// for an unknown meeting, one being listened to or planned, one whose summary is being written,
    /// and for a meeting that is not confidential when the file's title has an excluded word (Settings
    /// → Privacy: imported, it would be confidential).
    pub fn merge_meeting_file(&self, bytes: &[u8], password: Option<&str>, target: &str) -> Result<MergeOutcome> {
        let file = share::read(&share::unlock(bytes, password)?)?;
        if file.project.is_some() {
            bail!("ce fichier Sténo contient un projet, pas une réunion");
        }
        let meeting = file.meetings.first().context("ce fichier n'est pas un fichier Sténo")?;
        let confidential = self.settings().privacy.title_excluded(&meeting.title);
        let counts = self.inner.db.merge_shared_meeting(&MergedMeeting { manifest: &file.manifest, meeting, target, confidential })?;
        tracing::info!("a .steno file was merged into meeting {target}");
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(MergeOutcome {
            meeting_id: target.to_string(),
            sentences_added: counts.sentences_added,
            sentences_skipped_as_duplicates: counts.sentences_skipped,
            actions_added: counts.actions_added,
            decisions_added: counts.decisions_added,
            refs_added: counts.refs_added,
            summary_queued: counts.changes_the_summary() && self.summary_after_merge(target),
        })
    }

    /// A new summary of a meeting a file was merged into: queued exactly as « Régénérer » queues one
    /// ([`Core::regenerate_report`]: the local AI only for a confidential meeting, when it is on and
    /// ready). `false` when none is (summaries not written automatically, a confidential meeting
    /// without the local AI, a summary being written).
    fn summary_after_merge(&self, id: &str) -> bool {
        if !self.settings().report.auto_summary {
            return false;
        }
        match self.regenerate_report(id) {
            Ok(()) => true,
            Err(e) => {
                tracing::info!(meeting = id, "no summary after the merge: {e:#}");
                false
            }
        }
    }

    /// Imports a `meeting` file, in one transaction. A meeting already there (the user's own, or
    /// imported before) is left as it is, unless the file is a newer export of an imported meeting
    /// and `update` is asked: its content is then replaced, its title, project and confidentiality
    /// stay the recipient's. Nothing ties the update to the sender (a name is free text): `update`
    /// is the user's own choice, made after [`Core::inspect_meeting_file`] showed them both files'
    /// senders. A file merged into one of the user's meetings ([`Core::merge_meeting_file`]) is that
    /// meeting; with `update`, a newer export of it, or of a meeting that took in a merge, has its new
    /// content merged (nothing replaced) and the summary queued again as after a merge. Otherwise a
    /// new meeting is created, done, in `project_id`, confidential when asked, when that project is,
    /// or when its title has an excluded word (Settings → Privacy). No AI call; no job but that
    /// summary. A protected file is decrypted with `password` first.
    ///
    /// # Errors
    ///
    /// Fails, writing nothing, when the file cannot be read (see [`share::unlock`] and
    /// [`share::read`]: a protected file without a password, or with a wrong one), when it holds a
    /// project ([`Core::import_project_file`] imports it) or when the project does not exist or is
    /// archived.
    pub fn import_meeting_file(&self, bytes: &[u8], password: Option<&str>, options: &ImportOptions) -> Result<ImportOutcome> {
        let file = share::read(&share::unlock(bytes, password)?)?;
        let outcome = self.import_read_meeting(&file, options)?;
        if outcome.status != ImportStatus::Existing {
            self.inner.emit(CoreEvent::MeetingsChanged);
        }
        Ok(outcome)
    }

    /// [`Core::import_meeting_file`] of a file already read and checked, the windows not told (the
    /// caller tells them once).
    pub(super) fn import_read_meeting(&self, file: &share::SharedFile, options: &ImportOptions) -> Result<ImportOutcome> {
        if file.project.is_some() {
            bail!("ce fichier Sténo contient un projet, pas une réunion");
        }
        let meeting = file.meetings.first().context("ce fichier n'est pas un fichier Sténo")?;
        let s = self.settings();
        let fallback_title = crate::i18n::tr(s.lang(), "Réunion importée", "Imported meeting");
        let outcome = self.inner.db.import_shared_meeting(&ImportedMeeting {
            manifest: &file.manifest,
            meeting,
            options,
            confidential: options.confidential || s.privacy.title_excluded(&meeting.title),
            fallback_title: &fallback_title,
            correlation: s.correlation.mode,
        })?;
        match outcome.status {
            ImportStatus::Existing => {}
            ImportStatus::Created => tracing::info!("meeting {} imported from a .steno file", outcome.meeting_id),
            ImportStatus::Updated => {
                tracing::info!("meeting {} updated from a newer .steno file", outcome.meeting_id);
                self.summary_after_remerge(&outcome.meeting_id);
            }
        }
        Ok(outcome)
    }

    /// A meeting updated from a newer file that took in a merge got that file's new content merged
    /// (never replaced): its summary is written again, as after a merge.
    fn summary_after_remerge(&self, id: &str) {
        match self.inner.db.has_merges(id) {
            Ok(true) => {
                self.summary_after_merge(id);
            }
            Ok(false) => {}
            Err(e) => tracing::warn!(meeting = id, "no summary after the update: {e:#}"),
        }
    }

    // ------------------------------------------------------------------ projects

    /// The project, which must exist and not be confidential (a confidential project is never
    /// shared: all its meetings are confidential).
    fn shareable_project(&self, id: i64) -> Result<Project> {
        let p = self.inner.db.get_project(id)?.context("projet introuvable")?;
        if p.confidential {
            bail!("projet confidentiel : partage impossible");
        }
        Ok(p)
    }

    /// The project's meetings that go in its file (oldest first), and those left out: confidential
    /// ones, and one being listened to. Planned meetings have not taken place: neither.
    pub(super) fn project_file_meetings(&self, id: i64) -> Result<(Vec<Meeting>, Vec<LeftOutMeeting>)> {
        let db = &self.inner.db;
        let (mut kept, mut left_out) = (vec![], vec![]);
        for mid in db.project_meeting_ids(id)? {
            let Some(m) = db.get_meeting(&mid)? else { continue };
            let reason = match m.status.as_str() {
                "planned" => continue,
                _ if m.confidential => LeftOutReason::Confidential,
                "live" => LeftOutReason::Live,
                _ => {
                    kept.push(m);
                    continue;
                }
            };
            left_out.push(LeftOutMeeting { meeting_id: m.id, title: m.title, started_at: m.started_at, reason });
        }
        if kept.len() > share::MAX_PROJECT_MEETINGS {
            bail!("trop de réunions pour un seul fichier Sténo (plus de {})", share::MAX_PROJECT_MEETINGS);
        }
        Ok((kept, left_out))
    }

    /// What the project's `.steno` file would hold now: how many meetings, and those left out
    /// (named to the user before the file is written). Writes nothing.
    ///
    /// # Errors
    ///
    /// Refused for an unknown or a confidential project, and for one with more meetings than a
    /// file holds ([`share::MAX_PROJECT_MEETINGS`]).
    pub fn preview_project_file(&self, id: i64) -> Result<ProjectFilePreview> {
        self.shareable_project(id)?;
        let (kept, left_out) = self.project_file_meetings(id)?;
        Ok(ProjectFilePreview { meetings: kept.len(), left_out })
    }

    /// The project as a `.steno` file: its template (the fields of `export_project`) and each of its
    /// meetings that took place, as [`Core::export_meeting_file`] writes it (with its transcript
    /// when `transcript` is true), oldest first. Confidential meetings and one being listened to are
    /// left out and returned with the file. Gives the project, and each meeting in the file, its
    /// share id the first time. With a `password`, the file is protected by it.
    ///
    /// # Errors
    ///
    /// Refused for an unknown or a confidential project (also when it becomes so while the file is
    /// written), when one of its meetings becomes confidential while the file is written, for more
    /// meetings than a file holds, for a file the recipient would refuse (over the size limits), and
    /// for a password of fewer than 8 or more than 1,024 characters (checked first).
    pub fn export_project_file(&self, id: i64, transcript: bool, password: Option<&str>) -> Result<ProjectFileExport> {
        if let Some(p) = password {
            share::crypt::check_password(p)?;
        }
        let db = &self.inner.db;
        self.shareable_project(id)?;
        let (kept, left_out) = self.project_file_meetings(id)?;
        let template = self.project_template(id)?;
        let sender = self.share_sender();
        let now = jiff::Timestamp::now();
        let project = SharedProject { share_id: db.project_share_id(id)?, template };
        let meetings = kept.iter().map(|m| self.shared_meeting(m, transcript, &sender, now)).collect::<Result<Vec<_>>>()?;
        let manifest = manifest(share::KIND_PROJECT, &sender, transcript, meetings.iter().map(|m| m.share_id.clone()).collect(), now)?;
        let bytes = finished(share::write(&manifest, Some(&project), &meetings)?, password)?;
        // Made confidential while the file was being written: not shared.
        self.shareable_project(id)?;
        for m in &kept {
            if db.get_meeting(&m.id)?.is_some_and(|now| now.confidential) {
                bail!("une réunion du projet est devenue confidentielle pendant l'écriture du fichier : recommencez");
            }
        }
        Ok(ProjectFileExport { bytes, left_out })
    }

    /// Name proposed when the project is saved as a `.steno` file ([`share::project_file_name`]).
    ///
    /// # Errors
    ///
    /// Fails for an unknown project.
    pub fn project_file_name(&self, id: i64) -> Result<String> {
        Ok(share::project_file_name(&self.inner.db.get_project(id)?.context("projet introuvable")?))
    }

    /// Writes the project as a `.steno` file at `path`, chosen by the user in the save window (the
    /// app's `save_project_file`): the same file as [`Core::export_project_file`], with the same
    /// refusals. Returns the meetings left out of it.
    ///
    /// # Errors
    ///
    /// As [`Core::export_project_file`], and when the file cannot be written.
    pub fn write_project_file(&self, id: i64, transcript: bool, password: Option<&str>, path: &Path) -> Result<Vec<LeftOutMeeting>> {
        let file = self.export_project_file(id, transcript, password)?;
        std::fs::write(path, file.bytes).with_context(|| format!("écriture de {}", path.display()))?;
        Ok(file.left_out)
    }

    /// Imports a `project` file, in one transaction: into a new project made of the file's template
    /// (narrowed as `import_project` does: it never widens the user's choices; confidential when
    /// asked), or into an existing project (its settings stay as they are). Each meeting is then
    /// imported into it as [`Core::import_meeting_file`] does: one already there (the user's own,
    /// or imported before) is neither duplicated nor moved, and is updated only when the file is a
    /// newer export of it and `update` is asked; a new one is confidential when asked, when the
    /// project is, or when its title has an excluded word. The project takes the file's share id
    /// when neither has one, so that a later file of the same project is recognised
    /// ([`Core::inspect_meeting_file`]: `project.existing`). No AI call, no job.
    ///
    /// # Errors
    ///
    /// Fails, writing nothing, when the file cannot be read (as [`Core::import_meeting_file`]),
    /// when it holds a single meeting, and when the existing project does not exist or is archived.
    pub fn import_project_file(
        &self,
        bytes: &[u8],
        password: Option<&str>,
        options: &ProjectImportOptions,
    ) -> Result<ProjectImportOutcome> {
        let file = share::read(&share::unlock(bytes, password)?)?;
        let outcome = self.import_read_project(&file, options)?;
        if project_import_changed(&outcome) {
            self.inner.emit(CoreEvent::MeetingsChanged);
        }
        Ok(outcome)
    }

    /// [`Core::import_project_file`] of a file already read and checked, the windows not told (the
    /// caller tells them once).
    pub(super) fn import_read_project(&self, file: &share::SharedFile, options: &ProjectImportOptions) -> Result<ProjectImportOutcome> {
        let Some(project) = &file.project else {
            bail!("ce fichier Sténo contient une réunion, pas un projet");
        };
        let s = self.settings();
        let narrowed;
        let into = match options.target {
            ProjectTarget::New => {
                let mut template = project.template.clone();
                template.confidential |= options.confidential;
                narrowed = self.narrowed_project(template)?;
                ProjectInto::New(narrowed.new_project())
            }
            ProjectTarget::Existing(id) => ProjectInto::Existing(id),
        };
        let fallback_title = crate::i18n::tr(s.lang(), "Réunion importée", "Imported meeting");
        let outcome = self.inner.db.import_shared_project(&ImportedProject {
            manifest: &file.manifest,
            project,
            meetings: file.meetings.iter().map(|m| (m, options.confidential || s.privacy.title_excluded(&m.title))).collect(),
            into,
            update: options.update,
            fallback_title: &fallback_title,
            correlation: s.correlation.mode,
        })?;
        if project_import_changed(&outcome) {
            let changed = outcome.meetings.iter().filter(|m| m.status != ImportStatus::Existing).count();
            tracing::info!("project {} imported from a .steno file ({changed} meetings created or updated)", outcome.project_id);
        }
        for m in outcome.meetings.iter().filter(|m| m.status == ImportStatus::Updated) {
            self.summary_after_remerge(&m.meeting_id);
        }
        Ok(outcome)
    }
}

/// The import of a project file wrote something: a new project, or a meeting created or updated.
pub(super) fn project_import_changed(outcome: &ProjectImportOutcome) -> bool {
    outcome.project_created || outcome.meetings.iter().any(|m| m.status != ImportStatus::Existing)
}
