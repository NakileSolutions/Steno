//! Meetings shared as `.steno` files: export, inspection and import (format in `crate::share`).
//! No AI call and no job: an imported meeting arrives with the summary written by the sender.

use super::Core;
use crate::db::ImportedMeeting;
use crate::events::CoreEvent;
use crate::inbound;
use crate::model::{ActionCheck, Meeting, ReportRef};
use crate::share::{
    self, ExistingMeeting, ImportOptions, ImportOutcome, ImportStatus, Manifest, OpenedFile, SharePreview, SharedAction, SharedCheck,
    SharedDecision, SharedMeeting, SharedMeetingPreview, SharedParticipant, SharedRef, SharedSegment, SharedSummary,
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
        let lang = self.inner.lang();
        let sender = Some(self.settings().profile.name.trim().to_string()).filter(|n| !n.is_empty());
        let me = sender.clone().unwrap_or_else(|| crate::i18n::tr(lang, "Expéditeur", "Sender"));
        let share_id = db.meeting_share_id(id)?;
        let names = crate::prompts::speaker_names(&db.speakers(id)?);
        // In person, every voice goes through the microphone: only `Moi` is the user there.
        let own_voice = |s: &crate::model::Segment| s.speaker == "Moi" || (s.channel == "me" && !m.in_person());
        let segments = if transcript {
            db.segments(id, false, false)?
                .into_iter()
                .map(|s| SharedSegment {
                    speaker: if own_voice(&s) {
                        me.clone()
                    } else {
                        // Not renamed: the label itself (`Eux-3`), which the recipient's Sténo
                        // shows in its own language.
                        names.get(&s.speaker).cloned().unwrap_or_else(|| s.speaker.clone())
                    },
                    ts: s.ts,
                    t0: offset(s.t0),
                    // An end before the start is left out rather than refused by the recipient.
                    t1: offset(s.t1).filter(|end| offset(s.t0).is_none_or(|start| *end >= start)),
                    text: s.text,
                })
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
        let now = jiff::Timestamp::now();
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
        let meeting = SharedMeeting {
            share_id: share_id.clone(),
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
        };
        let manifest = Manifest {
            format: share::FORMAT.into(),
            version: share::VERSION,
            kind: share::KIND_MEETING.into(),
            exported_at: now.round(jiff::Unit::Millisecond)?.to_string(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            sender,
            transcript,
            meetings: vec![share_id],
        };
        let bytes = share::write(&manifest, &[meeting])?;
        // Read back as the recipient's Sténo will: what it would refuse is not shared.
        share::read(&bytes)?;
        let bytes = match password {
            Some(p) => share::protect(&bytes, p)?,
            None => bytes,
        };
        // Made confidential while the file was being written: not shared.
        shareable(&db.get_meeting(id)?.context("réunion introuvable")?)?;
        Ok(bytes)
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

    /// What a `.steno` file holds, and the local meeting it already is (the user's own or one
    /// imported before). A protected file is decrypted with `password` first ([`share::unlock`]).
    /// Writes nothing.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read (see [`share::unlock`] and [`share::read`]): a protected
    /// file without a password with [`share::PasswordRequired`].
    pub fn inspect_meeting_file(&self, bytes: &[u8], password: Option<&str>) -> Result<SharePreview> {
        let file = share::read(&share::unlock(bytes, password)?)?;
        let mut existing = None;
        if let Some(m) = file.meetings.first()
            && let Some(row) = self.inner.db.share_row(&m.share_id)?
        {
            existing = Some(ExistingMeeting {
                newer: row.older_than(&file.manifest.exported_at),
                meeting_id: row.meeting_id,
                from: row.imported_from,
            });
        }
        Ok(SharePreview {
            meetings: file
                .meetings
                .iter()
                .map(|m| SharedMeetingPreview {
                    share_id: m.share_id.clone(),
                    title: m.title.clone(),
                    started_at: m.started_at.clone(),
                    ended_at: m.ended_at.clone(),
                    segments: m.segments.len(),
                    decisions: m.decisions.len(),
                    actions: m.actions.len(),
                    refs: m.refs.len(),
                })
                .collect(),
            kind: file.manifest.kind,
            sender: file.manifest.sender,
            exported_at: file.manifest.exported_at,
            transcript: file.manifest.transcript,
            existing,
        })
    }

    /// Imports a `.steno` file, in one transaction. A meeting already there (the user's own, or
    /// imported before) is left as it is, unless the file is a newer export of an imported meeting
    /// and `update` is asked: its content is then replaced, its title, project and confidentiality
    /// stay the recipient's. Nothing ties the update to the sender (a name is free text): `update`
    /// is the user's own choice, made after [`Core::inspect_meeting_file`] showed them both files'
    /// senders. Otherwise a new meeting is created, done, in `project_id`, confidential
    /// when asked, when that project is, or when its title has an excluded word (Settings →
    /// Privacy). No AI call, no job. A protected file is decrypted with `password` first.
    ///
    /// # Errors
    ///
    /// Fails, writing nothing, when the file cannot be read (see [`share::unlock`] and
    /// [`share::read`]: a protected file without a password, or with a wrong one) or when the
    /// project does not exist or is archived.
    pub fn import_meeting_file(&self, bytes: &[u8], password: Option<&str>, options: &ImportOptions) -> Result<ImportOutcome> {
        let file = share::read(&share::unlock(bytes, password)?)?;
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
            ImportStatus::Created => {
                tracing::info!("meeting {} imported from a .steno file", outcome.meeting_id);
                self.inner.emit(CoreEvent::MeetingsChanged);
            }
            ImportStatus::Updated => {
                tracing::info!("meeting {} updated from a newer .steno file", outcome.meeting_id);
                self.inner.emit(CoreEvent::MeetingsChanged);
            }
        }
        Ok(outcome)
    }
}
