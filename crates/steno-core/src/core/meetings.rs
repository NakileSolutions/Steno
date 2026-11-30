//! Meetings: confidentiality, edits, context documents, reports and exports.

use super::Core;
use crate::agents;
use crate::events::CoreEvent;
use crate::model::*;
use anyhow::{Context, Result, bail};

impl Core {
    // ------------------------------------------------------------------ réunions

    pub fn set_confidential(&self, id: &str, on: bool) -> Result<()> {
        let withdrawn = self.inner.db.change_confidentiality(id, on)?;
        self.inner.settle(&withdrawn);
        // Going back (misclick): the summary cancelled by the switch to confidential is restarted.
        if !on
            && self.inner.db.has_job("report", id, &["cancelled"])?
            && self.inner.db.get_report(id)?.is_none()
            && !self.inner.db.has_job("report", id, &["pending", "running"])?
        {
            self.inner.db.enqueue_job("report", Some(id), &serde_json::json!({}))?;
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
        // Id checked before any deletion: never a folder outside `runs`/`cache`.
        let (Some(run), Some(cache)) =
            (crate::paths::meeting_subdir(&crate::paths::runs_dir(), id), crate::paths::meeting_subdir(&crate::paths::cache_dir(), id))
        else {
            bail!("identifiant de réunion invalide");
        };
        let withdrawn = self.inner.db.delete_meeting(id)?;
        self.inner.settle(&withdrawn);
        let _ = std::fs::remove_dir_all(run);
        let _ = std::fs::remove_dir_all(cache);
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Removes the folders of meetings deleted from the database.
    pub(super) fn remove_meeting_folders(ids: &[String]) {
        for id in ids {
            for root in [crate::paths::runs_dir(), crate::paths::cache_dir()] {
                if let Some(dir) = crate::paths::meeting_subdir(&root, id) {
                    let _ = std::fs::remove_dir_all(dir);
                }
            }
        }
    }

    pub fn regenerate_report(&self, id: &str) -> Result<()> {
        let m = self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        if m.confidential {
            bail!("réunion confidentielle : aucun appel IA");
        }
        if m.status == "live" {
            bail!("la réunion est encore en cours");
        }
        self.inner.db.enqueue_job("report", Some(id), &serde_json::json!({}))?;
        self.inner.jobs_notify.notify_one();
        Ok(())
    }

    // ---------- Contexte et documents ----------

    pub fn meeting_context(&self, id: &str) -> Result<crate::context::MeetingContext> {
        let m = self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        let mut c = self.inner.db.meeting_context(id)?;
        c.report_at = crate::report::report_at(&self.inner, &m)?;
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

    /// « Rédiger maintenant » : le compte rendu part sans attendre la fin du délai de contexte.
    pub fn report_now(&self, id: &str) -> Result<()> {
        self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        if self.inner.db.set_job_start("report", id, None)? == 0 {
            self.inner.report_now.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string());
        }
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
        crate::report::template_from_example(&self.inner, example).await
    }

    pub fn report_templates(&self) -> Vec<crate::report::Template> {
        crate::report::templates(&self.settings())
    }

    pub fn correlate(&self, id: &str) -> Result<()> {
        let m = self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        if let Some(r) = crate::correlate::blocked_reason(&self.inner, &m) {
            bail!("Corrélation impossible : {r}");
        }
        if self.inner.db.get_report(id)?.is_none() {
            bail!("aucun compte rendu à corréler");
        }
        if self.inner.db.has_job("correlate", id, &["pending", "running"])? {
            bail!("une corrélation est déjà en cours");
        }
        crate::correlate::enqueue(&self.inner, &m)
    }

    /// Export au format demandé (`markdown`, `txt`, `srt`, `vtt`).
    pub fn export_meeting_as(&self, id: &str, format: &str) -> Result<String> {
        crate::export::meeting_export(&self.inner.db, id, format)
    }

    /// Nom de fichier proposé pour un export.
    pub fn export_file_name(&self, id: &str, format: &str) -> Result<String> {
        crate::export::file_name(&self.inner.db, id, format)
    }

    /// Écrit l'export dans `path` (choisi par l'utilisateur dans la fenêtre d'enregistrement).
    pub fn write_export(&self, id: &str, format: &str, path: &std::path::Path) -> Result<()> {
        std::fs::write(path, self.export_meeting_as(id, format)?).with_context(|| format!("écriture de {}", path.display()))
    }

    pub fn add_note(&self, meeting_id: &str, text: &str) -> Result<Note> {
        self.inner.db.add_note(meeting_id, text.trim(), "user")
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
    use base64::Engine;
    let name = std::path::Path::new(name.trim())
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .context("nom de fichier manquant")?
        .to_string();
    // Size checked before decoding: oversized content is never decoded in memory.
    if data_base64.trim().len() > crate::context::MAX_FILE_BYTES / 3 * 4 + 64 {
        bail!("« {name} » dépasse {} Mo", crate::context::MAX_FILE_BYTES / 1024 / 1024);
    }
    let bytes =
        base64::engine::general_purpose::STANDARD.decode(data_base64.trim()).context("contenu du fichier illisible (base64 attendu)")?;
    let (kind, text, truncated) = crate::context::extract(&name, &bytes)?;
    Ok(Document { name, kind, size: bytes.len() as i64, text, truncated })
}
