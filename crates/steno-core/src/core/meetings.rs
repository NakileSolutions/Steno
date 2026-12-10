//! Meetings: confidentiality, edits, context documents, reports and exports.

use super::Core;
use crate::agents;
use crate::events::CoreEvent;
use crate::model::*;
use anyhow::{Context, Result, bail};

impl Core {
    // ------------------------------------------------------------------ réunions

    /// A meeting as the interface shows it: its requests' errors and refusals in the language of
    /// the settings (`Inner::localized_request`).
    pub fn meeting_detail(&self, id: &str) -> Result<Option<MeetingDetail>> {
        Ok(self.inner.db.meeting_detail(id)?.map(|mut d| {
            d.requests = d.requests.into_iter().map(|r| self.inner.localized_request(r)).collect();
            d
        }))
    }

    /// Makes a meeting confidential, or not. Becoming confidential also removes its automatic
    /// export (`Inner::settle`).
    pub fn set_confidential(&self, id: &str, on: bool) -> Result<()> {
        let was_confidential = self.inner.db.get_meeting(id)?.is_some_and(|m| m.confidential);
        // Read before the switch cancels it.
        let summary_coming = self.inner.db.has_job(JobKind::Report, id, &["pending", "running"])? || self.inner.db.summary_asked(id)?;
        let withdrawn = self.inner.db.change_confidentiality(id, on)?;
        self.inner.settle(&withdrawn);
        // Going back (misclick): the summary cancelled by the switch to confidential is restarted.
        if !on
            && self.inner.db.get_meeting(id)?.is_some_and(|m| m.status != "live")
            && self.inner.db.has_job(JobKind::Report, id, &["cancelled"])?
            && self.inner.db.get_report(id)?.is_none()
            && self.inner.db.enqueue_report_once(id, None)?
        {
            self.inner.jobs_notify.notify_one();
        } else if !on
            && was_confidential
            && self.inner.settings().privacy.auto_export_dir.is_some_and(|d| !d.trim().is_empty())
            && self.inner.db.get_report(id)?.is_some()
            && !self.inner.db.has_job(JobKind::Export, id, &["pending", "running"])?
        {
            // ...and its automatic export, removed by the switch, is written again.
            self.inner.db.enqueue_job(JobKind::Export, Some(id), &serde_json::json!({}))?;
            self.inner.jobs_notify.notify_one();
        }
        // Made confidential once ended, without a summary yet: the local AI writes it (D-001), when
        // summaries are automatic or one was on its way. One being listened to gets it when it
        // ends; a diarization queues it when it is done.
        if on
            && (summary_coming || self.inner.settings().report.auto_summary)
            && self.inner.confidential_local_summary()
            && let Some(m) = self.inner.db.get_meeting(id)?
            && matches!(m.status.as_str(), "ended" | "processing" | "done" | "error")
            && self.inner.db.get_report(id)?.is_none()
            && !self.inner.db.has_job(JobKind::Diarize, id, &["pending", "running"])?
            && self.inner.db.enqueue_report_once(id, None)?
        {
            self.inner.jobs_notify.notify_one();
        }
        self.inner.emit(CoreEvent::MeetingsChanged);
        if !on {
            self.inner.set_live_state_of(id, |m| m.confidential = false);
        }
        Ok(())
    }

    /// Renames a meeting. A title with an excluded word (Settings → Privacy) makes it
    /// confidential, whatever its status; a title without one never makes it non-confidential.
    pub fn rename_meeting(&self, id: &str, title: &str) -> Result<()> {
        self.inner.db.rename_meeting(id, title.trim())?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        self.inner.confidential_if_excluded(id, title)?;
        // The note-vault file is named after the title.
        self.inner.refresh_auto_exports(&[id.to_string()]);
        Ok(())
    }

    /// Retire une phrase qui n'a pas été dite (hallucination de la transcription).
    pub fn delete_segment(&self, id: i64) -> Result<()> {
        let Some(meeting_id) = self.inner.db.delete_segment(id)? else {
            bail!("phrase introuvable");
        };
        self.inner.emit(CoreEvent::SegmentDeleted { meeting_id, id });
        Ok(())
    }

    pub fn delete_meeting(&self, id: &str) -> Result<()> {
        self.remove_meeting(id)?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Deletes a meeting and what Sténo kept of it elsewhere (run and cache folders, the agent's
    /// session, its automatic export; the backups are marked outdated), without telling the
    /// windows: the caller emits `MeetingsChanged`, once for a bulk deletion.
    pub(super) fn remove_meeting(&self, id: &str) -> Result<()> {
        // Id checked before any deletion: never a folder outside `runs`/`cache`.
        let (Some(run), Some(cache)) =
            (crate::paths::meeting_subdir(&crate::paths::runs_dir(), id), crate::paths::meeting_subdir(&crate::paths::cache_dir(), id))
        else {
            bail!("identifiant de réunion invalide");
        };
        let session = self.inner.db.get_meeting(id)?.map(|m| (m.agent_provider, m.agent_session_id));
        let withdrawn = self.inner.db.delete_meeting(id)?;
        crate::maintenance::backups_outdated(&self.inner.db);
        self.inner.settle(&withdrawn);
        let (provider, session_id) = session.unwrap_or_default();
        agents::forget_sessions(&[agents::RunTrace::new(run.clone(), provider.as_deref(), session_id.as_deref())]);
        let _ = std::fs::remove_dir_all(run);
        let _ = std::fs::remove_dir_all(cache);
        Ok(())
    }

    /// "Delete everything": removes what the agent CLIs kept of every run folder (meetings, and
    /// `_global` for questions about past meetings). `sessions`: those recorded, read before the
    /// meetings were deleted.
    pub(super) fn forget_every_agent_session(sessions: Vec<crate::db::AgentSession>) {
        let root = crate::paths::runs_dir();
        let runs: Vec<_> = std::fs::read_dir(&root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| {
                let id = e.file_name().into_string().ok()?;
                let dir = crate::paths::meeting_subdir(&root, &id)?;
                let s = sessions.iter().find(|s| s.meeting_id == id);
                Some(agents::RunTrace::new(dir, s.map(|s| s.agent.as_str()), s.map(|s| s.session_id.as_str())))
            })
            .collect();
        agents::forget_sessions(&runs);
    }

    /// Removes the folders of meetings deleted from the database, and what the agent CLIs kept
    /// of their runs (their sessions were forgotten before: found by run folder).
    pub(super) fn remove_meeting_folders(ids: &[String]) {
        let runs: Vec<_> = ids
            .iter()
            .filter_map(|id| crate::paths::meeting_subdir(&crate::paths::runs_dir(), id))
            .map(|dir| agents::RunTrace::new(dir, None, None))
            .collect();
        agents::forget_sessions(&runs);
        for id in ids {
            crate::meeting_audio::remove_files(id);
            for root in [crate::paths::runs_dir(), crate::paths::cache_dir()] {
                if let Some(dir) = crate::paths::meeting_subdir(&root, id) {
                    let _ = std::fs::remove_dir_all(dir);
                }
            }
        }
    }

    /// « Régénérer »: writes the meeting's summary again. A summary waiting (context delay, agent
    /// quota, local AI) starts now rather than being queued twice; one being written is refused.
    pub fn regenerate_report(&self, id: &str) -> Result<()> {
        // A confidential meeting: the local AI only, when it is on and ready (D-001).
        let outcome = self.inner.db.queue_report_again(id, self.inner.confidential_local_summary())?;
        self.release_summary_hold(id);
        tracing::info!(meeting = id, ?outcome, "summary asked again");
        self.inner.jobs_notify.notify_one();
        // The delay or quota banner goes at once.
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// « Utiliser Codex pour ce compte rendu ? », confirmed by the user: the summary (or the
    /// correlation) waiting for the agent's quota runs now with `agent`, this once. Only an
    /// installed agent other than the one out of quota (`custom` excepted), never for a
    /// confidential meeting or project; the run keeps the read-only policy of any run.
    pub async fn retry_with_agent(&self, id: &str, agent: &str) -> Result<()> {
        let m = self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        let project_confidential = match m.project_id {
            Some(p) => self.inner.db.get_project(p)?.context("projet introuvable")?.confidential,
            None => false,
        };
        if m.confidential || project_confidential {
            bail!("réunion confidentielle : aucun appel IA");
        }
        let wait = self.inner.db.quota_wait(id)?.context("rien n'attend le quota de l'agent")?;
        // The local AI only writes summaries, and only with its chosen model downloaded.
        if !crate::quota::backup_takes(agent, wait.kind) || (agent == crate::local_model::AGENT_ID && !self.inner.local_ready()) {
            bail!("agent indisponible : {}", crate::prompts::sanitize_inline(agent, 40));
        }
        if !crate::quota::usable_agent(agent, &wait.agent).await {
            bail!("agent indisponible : {}", crate::prompts::sanitize_inline(agent, 40));
        }
        if !self.inner.db.hand_job_to(wait.kind, id, agent)? {
            bail!("rien n'attend le quota de l'agent");
        }
        tracing::info!(meeting = id, kind = %wait.kind, agent, "waiting job handed to the agent the user chose");
        self.inner.jobs_notify.notify_one();
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    // ---------- Contexte et documents ----------

    pub fn meeting_context(&self, id: &str) -> Result<crate::context::MeetingContext> {
        let m = self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        let mut c = self.inner.db.meeting_context(id)?;
        c.resumable_until = self.inner.resumable_until(&m)?;
        c.quota = self.inner.db.quota_wait(id)?;
        c.in_progress = self.inner.db.jobs_in_progress(id)?;
        c.failure = self.inner.db.last_job_failure(id)?.map(|(kind, error)| crate::context::JobFailure {
            kind,
            error: crate::text::truncate(&crate::i18n_messages::localize(self.inner.lang(), &error), 500),
        });
        // Waiting for the quota is no delay left to add context.
        c.report_at =
            if c.quota.as_ref().is_some_and(|q| q.kind == JobKind::Report) { None } else { crate::report::report_at(&self.inner, &m)? };
        if c.template.is_none()
            && let Some((t, source)) = crate::report::inherited_template_source(&self.inner, &m)?
        {
            c.inherited_template = Some(t);
            c.inherited_source = Some(source.to_string());
        }
        if let Some((series, title)) = self.inner.db.meeting_series(id)? {
            c.series_project_id = self.inner.db.series_project(&series)?;
            c.series = Some(series);
            c.series_title = Some(title);
        }
        Ok(c)
    }

    /// Texte libre et modèle de compte rendu (`None` = modèle par défaut des réglages).
    pub fn set_meeting_context(&self, id: &str, text: &str, template: Option<&str>) -> Result<crate::context::MeetingContext> {
        self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        let template = template.map(str::trim).filter(|t| !t.is_empty());
        if let Some(t) = template {
            crate::report::template(&self.settings(), t).with_context(|| format!("modèle de compte rendu inconnu : {t}"))?;
        }
        let (text, _) = crate::context::cap(text.trim(), crate::context::MAX_FILE_CHARS);
        self.inner.db.set_meeting_context(id, &text, template)?;
        crate::report::context_touched(&self.inner, id)?;
        self.meeting_context(id)
    }

    /// Joint un document (contenu en base64) : son texte est extrait et gardé en base.
    pub fn add_context_file(&self, id: &str, name: &str, data_base64: &str) -> Result<crate::context::ContextFile> {
        self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        let d = decode_document(name, data_base64)?;
        let fid = self.inner.db.add_context_file(id, &d.name, d.kind, d.size, &d.text, d.truncated)?;
        crate::report::context_touched(&self.inner, id)?;
        self.inner.db.meeting_context(id)?.files.into_iter().find(|f| f.id == fid).context("document introuvable")
    }

    pub fn delete_context_file(&self, file_id: i64) -> Result<()> {
        if let Some(mid) = self.inner.db.delete_context_file(file_id)? {
            crate::report::context_touched(&self.inner, &mid)?;
        }
        Ok(())
    }

    fn release_summary_hold(&self, id: &str) {
        self.inner.summary_holds.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }

    /// "Write now": the summary starts without waiting for the context delay, or is queued when
    /// nothing was to write it (manual writing); during the diarization, it follows it.
    /// "Try again now": a summary or a correlation waiting for the agent's quota starts at once.
    pub fn report_now(&self, id: &str) -> Result<()> {
        self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        if self.inner.db.quota_wait(id)?.is_some_and(|q| q.kind == JobKind::Correlate) {
            self.inner.db.set_job_start(JobKind::Correlate, id, None)?;
        } else if self.inner.db.set_job_start(JobKind::Report, id, None)? == 0
            && !self.inner.db.has_job(JobKind::Report, id, &["running"])?
        {
            self.inner.db.queue_report_again(id, self.inner.confidential_local_summary())?;
        }
        self.release_summary_hold(id);
        self.inner.jobs_notify.notify_one();
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Modèles de compte rendu (intégrés puis perso).
    /// Skill « Sténo » et serveur MCP dans les agents de l'utilisateur.
    pub async fn steno_skill_status(&self) -> agents::skill::SkillStatus {
        agents::skill::status().await
    }

    pub async fn install_steno_skill(&self) -> Result<agents::skill::SkillStatus> {
        let mut st = agents::skill::install().await?;
        let lang = self.inner.lang();
        for m in &mut st.mcp {
            if let Some(e) = &m.error {
                m.error = Some(crate::i18n_messages::localize(lang, e));
            }
        }
        Ok(st)
    }

    /// Propose un format de compte rendu à partir d'un exemple collé (non enregistré).
    pub async fn template_from_example(&self, example: &str) -> Result<crate::report::TemplateDraft> {
        self.inner.require_agent_features()?;
        crate::report::template_from_example(&self.inner, example).await
    }

    pub fn report_templates(&self) -> Vec<crate::report::Template> {
        crate::report::templates(&self.settings())
    }

    pub fn correlate(&self, id: &str) -> Result<()> {
        self.inner.require_agent_features()?;
        let m = self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        if m.status == "live" {
            bail!("la réunion est encore en cours");
        }
        if let Some(r) = crate::correlate::blocked_reason(&self.inner, &m) {
            bail!("Corrélation impossible : {r}");
        }
        if self.inner.db.get_report(id)?.is_none() {
            bail!("aucun compte rendu à corréler");
        }
        if self.inner.db.has_job(JobKind::Correlate, id, &["pending", "running"])? {
            bail!("une corrélation est déjà en cours");
        }
        crate::correlate::enqueue(&self.inner, &m)?;
        // Every window showing the meeting sees it in progress (`MeetingContext.in_progress`).
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Export au format demandé (`markdown`, `txt`, `srt`, `vtt`).
    pub fn export_meeting_as(&self, id: &str, format: &str) -> Result<String> {
        crate::export::meeting_export(&self.inner.db, id, format, self.inner.lang())
    }

    /// Nom de fichier proposé pour un export.
    pub fn export_file_name(&self, id: &str, format: &str) -> Result<String> {
        crate::export::file_name(&self.inner.db, id, format)
    }

    /// Écrit l'export dans `path` (choisi par l'utilisateur dans la fenêtre d'enregistrement).
    pub fn write_export(&self, id: &str, format: &str, path: &std::path::Path) -> Result<()> {
        std::fs::write(path, self.export_meeting_as(id, format)?).with_context(|| format!("écriture de {}", path.display()))
    }

    /// Adds a line to a meeting's notepad. While the meeting is being listened to, the line takes
    /// its place on the transcript's timeline, and a line typed during an aside stays private.
    pub fn add_note(&self, meeting_id: &str, text: &str) -> Result<Note> {
        if text.trim().is_empty() {
            bail!("la note est vide");
        }
        let n = self.inner.add_live_note(meeting_id, text.trim(), "user", NOTE_TEXT)?;
        Ok(n)
    }

    /// "Mark this moment": a line without text at the current point of the meeting being listened
    /// to (`meeting_id`, or the live meeting when `None`). Its text, a label, may be typed later.
    pub fn mark_moment(&self, meeting_id: Option<&str>) -> Result<Note> {
        let live = self.inner.live_state.lock().unwrap_or_else(|e| e.into_inner()).meeting.as_ref().map(|m| m.id.clone());
        let id = match (meeting_id, live) {
            (Some(id), _) => id.to_string(),
            (None, Some(id)) => id,
            (None, None) => bail!("aucune réunion en cours pour cette note"),
        };
        self.inner.add_live_note(&id, "", "user", NOTE_MARK)
    }

    /// Changes the text of a note. A line of text left empty is kept until deleted (the notepad
    /// deletes it); a marked moment may have no text.
    pub fn update_note(&self, id: i64, text: &str) -> Result<()> {
        self.inner.db.update_note(id, text)
    }

    pub fn delete_note(&self, id: i64) -> Result<()> {
        let meeting = self.inner.db.note_meeting(id)?;
        self.inner.db.delete_note(id)?;
        if let Some(meeting_id) = meeting {
            self.inner.emit(CoreEvent::Notes { meeting_id });
        }
        Ok(())
    }
}

impl super::Inner {
    /// Adds a note, placed on the transcript's timeline when `meeting_id` is the meeting being
    /// listened to (private when an aside is on), and tells the windows.
    pub(crate) fn add_live_note(&self, meeting_id: &str, text: &str, source: &str, kind: &str) -> Result<Note> {
        let (live, aside) = {
            let st = self.live_state.lock().unwrap_or_else(|e| e.into_inner());
            (st.meeting.as_ref().is_some_and(|m| m.id == meeting_id) && st.state != "idle", st.aside)
        };
        let at_s = if live { self.db.timeline_at(meeting_id, jiff::Timestamp::now())? } else { None };
        if kind == NOTE_MARK && at_s.is_none() {
            bail!("aucune réunion en cours pour cette note");
        }
        let n = self.db.insert_note(&crate::db::NewNote { meeting_id, text, source, kind, at_s, private: live && aside, ts: None })?;
        self.emit(CoreEvent::Notes { meeting_id: meeting_id.into() });
        Ok(n)
    }
}

impl super::Inner {
    /// Makes a meeting confidential, as [`Core::set_confidential`] does, when `title` (a title it
    /// just got: call window, calendar event, rename) contains an excluded word (Settings →
    /// Privacy). Never the other way round. True when it was switched.
    pub(crate) fn confidential_if_excluded(&self, meeting_id: &str, title: &str) -> Result<bool> {
        if !self.settings().privacy.title_excluded(title) || self.db.get_meeting(meeting_id)?.is_none_or(|m| m.confidential) {
            return Ok(false);
        }
        let withdrawn = self.db.change_confidentiality(meeting_id, true)?;
        self.settle(&withdrawn);
        self.emit(CoreEvent::MeetingsChanged);
        tracing::info!("meeting {meeting_id}: excluded title, now confidential");
        Ok(true)
    }
}

/// A document sent by the UI, decoded and converted to text.
pub(super) struct Document {
    pub name: String,
    pub kind: &'static str,
    pub size: i64,
    pub text: String,
    pub truncated: bool,
}

/// Decodes a document (content in base64) and extracts its text.
pub(super) fn decode_document(name: &str, data_base64: &str) -> Result<Document> {
    let name = std::path::Path::new(name.trim())
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .context("nom de fichier manquant")?
        .to_string();
    // Size checked before decoding: oversized content is never decoded in memory.
    let too_large = || anyhow::anyhow!("« {name} » dépasse {} Mo", crate::context::MAX_FILE_BYTES / 1024 / 1024);
    let bytes = crate::inbound::bytes::decode_base64(data_base64, crate::context::MAX_FILE_BYTES)
        .map_err(|e| if matches!(crate::inbound::refusal(&e), Some(crate::inbound::Refusal::TooLarge { .. })) { too_large() } else { e })?;
    let (kind, text, truncated) = crate::context::extract(&name, &bytes)?;
    Ok(Document { name, kind, size: i64::try_from(bytes.len())?, text, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Db;
    use std::path::Path;

    /// A core whose automatic export folder is `dir`, with the summarized meetings `ids` exported
    /// there, next to two files of the user's.
    fn exported(dir: &Path, ids: &[&str]) -> Core {
        let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let mut s = core.settings();
        s.privacy.auto_export_dir = Some(dir.display().to_string());
        core.save_settings(s).unwrap();
        exported_meetings(&core, dir, ids, None);
        std::fs::write(dir.join("notes.md"), "Mes notes").unwrap();
        std::fs::write(dir.join(format!("{}-copie.md", ids[0])), "Ma copie").unwrap();
        core
    }

    fn exported_meetings(core: &Core, dir: &Path, ids: &[&str], project_id: Option<i64>) {
        for id in ids {
            let m = Meeting {
                id: (*id).into(),
                title: Some("Point budget".into()),
                title_source: Some("user".into()),
                started_at: "2026-11-16T09:30:00+01:00".into(),
                ended_at: None,
                status: "done".into(),
                confidential: false,
                agent_provider: None,
                agent_session_id: None,
                correlation: None,
                call_app: None,
                project_id,
            };
            core.db().insert_meeting(&m).unwrap();
            core.db().save_report(id, "# Point budget\n\n## En bref\nGeler les dépenses\n", None, None, false).unwrap();
            let p = crate::export::auto_export(core.db(), id, dir, "fr").unwrap().unwrap();
            assert_eq!(p, dir.join(format!("{id}.md")));
        }
    }

    /// Names of the files left in the export folder, sorted.
    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn confidential_meeting_loses_its_automatic_export() {
        let dir = tempfile::tempdir().unwrap();
        let core = exported(dir.path(), &["m1", "m2"]);
        core.set_confidential("m1", true).unwrap();
        assert_eq!(files(dir.path()), ["m1-copie.md", "m2.md", "notes.md"]);
        // An export job that runs after the switch writes nothing.
        assert_eq!(crate::export::auto_export(core.db(), "m1", dir.path(), "fr").unwrap(), None);
        assert_eq!(files(dir.path()), ["m1-copie.md", "m2.md", "notes.md"]);

        // Going back (misclick) writes it again.
        core.set_confidential("m1", false).unwrap();
        assert!(core.db().has_job(JobKind::Export, "m1", &["pending"]).unwrap());
        core.run_pending_jobs().await.unwrap();
        assert_eq!(files(dir.path()), ["m1-copie.md", "m1.md", "m2.md", "notes.md"]);
        // A meeting that never was confidential is not exported again.
        core.set_confidential("m2", false).unwrap();
        assert!(!core.db().has_job(JobKind::Export, "m2", &["pending"]).unwrap());
    }

    #[test]
    fn deleted_meeting_loses_its_automatic_export() {
        let dir = tempfile::tempdir().unwrap();
        let core = exported(dir.path(), &["m1", "m2"]);
        core.delete_meeting("m1").unwrap();
        assert_eq!(files(dir.path()), ["m1-copie.md", "m2.md", "notes.md"]);
        // An export job that runs after the deletion writes nothing.
        assert_eq!(crate::export::auto_export(core.db(), "m1", dir.path(), "fr").unwrap(), None);
        assert_eq!(files(dir.path()), ["m1-copie.md", "m2.md", "notes.md"]);
    }

    #[test]
    fn confidential_or_deleted_project_removes_the_exports_of_its_meetings() {
        let dir = tempfile::tempdir().unwrap();
        let core = exported(dir.path(), &["out"]);
        let p = core.create_project("Nova").unwrap().project.id;
        exported_meetings(&core, dir.path(), &["in1", "in2"], Some(p));
        core.set_project_settings(p, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
        assert_eq!(files(dir.path()), ["notes.md", "out-copie.md", "out.md"]);

        let q = core.create_project("Orion").unwrap().project.id;
        exported_meetings(&core, dir.path(), &["in3", "in4"], Some(q));
        core.delete_project(q, false).unwrap();
        assert_eq!(files(dir.path()), ["in3.md", "in4.md", "notes.md", "out-copie.md", "out.md"], "detached, not deleted");
        let r = core.create_project("Lyra").unwrap().project.id;
        core.set_meeting_project("in3", Some(r)).unwrap();
        core.delete_project(r, true).unwrap();
        assert_eq!(files(dir.path()), ["in4.md", "notes.md", "out-copie.md", "out.md"]);
    }

    #[test]
    fn deleting_all_data_removes_every_automatic_export() {
        let dir = tempfile::tempdir().unwrap();
        let core = exported(dir.path(), &["m1", "m2"]);
        core.delete_all_data().unwrap();
        assert_eq!(files(dir.path()), ["m1-copie.md", "notes.md"]);
    }

    /// Only `<dir>/<id>.md` is ever removed: an id that could name another file removes nothing.
    #[test]
    fn export_removal_never_leaves_the_export_folder() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("exports");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(root.path().join("outside.md"), "x").unwrap();
        for id in ["../outside", "", "a/b", ".."] {
            assert_eq!(crate::export::auto_export_path(&dir, id), None, "{id}");
            crate::export::remove_auto_export(&dir, id);
        }
        assert!(root.path().join("outside.md").exists());
        // A folder bearing the export's name is not a file the export wrote.
        std::fs::create_dir(dir.join("m1.md")).unwrap();
        crate::export::remove_auto_export(&dir, "m1");
        assert!(dir.join("m1.md").is_dir());
    }

    fn meeting(id: &str, status: &str, confidential: bool) -> Meeting {
        Meeting {
            id: id.into(),
            title: Some("Revue Nova".into()),
            title_source: Some("user".into()),
            started_at: "2026-11-16T09:30:00+01:00".into(),
            ended_at: None,
            status: status.into(),
            confidential,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        }
    }

    /// A core with these meetings, where a confidential one never gets a local summary.
    fn core_with(meetings: &[(&str, &str, bool)]) -> Core {
        let core = Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let mut s = core.settings();
        s.privacy.confidential_local_summary = false;
        core.save_settings(s).unwrap();
        for (id, status, confidential) in meetings {
            core.db().insert_meeting(&meeting(id, status, *confidential)).unwrap();
        }
        core
    }

    /// The meeting's summary jobs still queued or running.
    fn report_jobs(core: &Core, id: &str) -> Vec<Job> {
        core.db().pending_jobs().unwrap().into_iter().filter(|j| j.kind == JobKind::Report && j.meeting_id.as_deref() == Some(id)).collect()
    }

    /// The refusal, in French and in English.
    fn refusal(core: &Core, id: &str) -> (String, String) {
        let e = core.regenerate_report(id).unwrap_err().to_string();
        let en = crate::i18n_messages::localize("en", &e);
        (e, en)
    }

    /// Clicking « Régénérer » twice writes one summary: two would race on the decisions and actions
    /// and send two notifications.
    #[test]
    fn regenerating_twice_queues_one_summary() {
        let core = core_with(&[("m1", "done", false)]);
        let mut events = core.subscribe();
        core.regenerate_report("m1").unwrap();
        core.regenerate_report("m1").unwrap();
        assert_eq!(report_jobs(&core, "m1").len(), 1);
        assert_eq!(core.db().pending_job_start(JobKind::Report, "m1").unwrap(), Some(None));
        let refreshed = std::iter::from_fn(|| events.try_recv().ok()).filter(|e| matches!(e, CoreEvent::MeetingsChanged)).count();
        assert_eq!(refreshed, 2);
    }

    /// A summary waiting for the context delay, the agent's quota or the local AI starts at once
    /// rather than being queued a second time. It runs as a new one would, with what the settings
    /// say now: the limits a restart after a withdrawal gave it (`origin`) go, as the user asked.
    #[test]
    fn regenerating_starts_a_waiting_summary_at_once() {
        let later = crate::db::utc_in(600);
        let quota = serde_json::json!({ "quota": { "agent": "Claude Code", "tries": 1, "since": "2026-11-16T10:00:00Z" } });
        let restarted = serde_json::json!({ "local_wait": true, "restarts": 1, "origin": { "project": 7, "agent": "codex" } });
        for (payload, runs_with) in
            [(serde_json::json!({}), serde_json::json!({})), (quota.clone(), quota), (restarted, serde_json::json!({ "local_wait": true }))]
        {
            let core = core_with(&[("m1", "ended", false)]);
            let job = core.db().enqueue_job_at(JobKind::Report, Some("m1"), &payload, Some(&later)).unwrap();
            assert_eq!(core.db().pending_job_start(JobKind::Report, "m1").unwrap(), Some(Some(later.clone())));
            core.regenerate_report("m1").unwrap();
            let jobs = report_jobs(&core, "m1");
            assert_eq!(jobs.iter().map(|j| (j.id, &j.payload)).collect::<Vec<_>>(), [(job, &runs_with)], "{payload}");
            assert_eq!(core.db().pending_job_start(JobKind::Report, "m1").unwrap(), Some(None), "{payload}");
        }
    }

    #[test]
    fn regenerating_a_summary_being_written_is_refused() {
        let core = core_with(&[("m1", "processing", false)]);
        let job = core.db().enqueue_job(JobKind::Report, Some("m1"), &serde_json::json!({})).unwrap();
        assert_eq!(core.db().claim_job(&[JobKind::Report]).unwrap().unwrap().id, job);
        assert_eq!(
            refusal(&core, "m1"),
            ("un compte rendu est déjà en cours de rédaction".into(), "a summary is already being written".into())
        );
        let jobs = report_jobs(&core, "m1");
        assert_eq!(jobs.iter().map(|j| (j.id, j.status.as_str())).collect::<Vec<_>>(), [(job, "running")]);
    }

    /// Nothing is queued for a meeting still to come (it would lose its planned state), one being
    /// listened to, a confidential one without a local summary (D-001), or one that does not exist.
    #[test]
    fn regenerating_is_refused_before_the_meeting_ended_or_when_confidential() {
        let core = core_with(&[("planned", "planned", false), ("live", "live", false), ("secret", "done", true)]);
        for (id, fr, en) in [
            ("planned", "cette réunion n'a pas encore eu lieu", "this meeting has not taken place yet"),
            ("live", "la réunion est encore en cours", "the meeting is still in progress"),
            ("secret", "réunion confidentielle : aucun appel IA", "confidential meeting: no AI calls"),
            ("gone", "réunion introuvable", "meeting not found"),
        ] {
            assert_eq!(refusal(&core, id), (fr.to_string(), en.to_string()), "{id}");
        }
        assert!(core.db().pending_jobs().unwrap().is_empty());
        assert_eq!(core.db().get_meeting("planned").unwrap().unwrap().status, "planned");
    }
}
