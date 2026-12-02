//! Projects: meetings grouped by hand, with a base context and a report format reused for
//! each of them (issue #116).

use super::Core;
use super::meetings::decode_document;
use crate::events::CoreEvent;
use crate::model::{
    Meeting, Project, ProjectBrief, ProjectDetail, ProjectFile, ProjectReport, ProjectSettings, ProjectSuggestion, ProjectSummary,
    SuggestedMeeting, Tier,
};
use anyhow::{Context, Result, bail};

/// Project template shared as TOML: what a project means, never what belongs to one computer
/// or one person (repositories, connectors, documents, meetings, dates).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(default)]
pub(super) struct ProjectTemplate {
    pub name: String,
    pub context: String,
    pub template: Option<String>,
    pub language: Option<String>,
    pub correlation: Option<String>,
    pub confidential: bool,
    pub retention_days: Option<i64>,
    pub agent: Option<crate::settings::TierChoices>,
}

/// Longest project name kept (characters).
const MAX_NAME_CHARS: usize = 120;
/// Project template read at most (bytes of TOML, `import_project`), checked before it is parsed: a
/// template whose base context is at its limit (`MAX_CONTEXT_CHARS`, 60,000 characters) fits,
/// whatever its script.
const MAX_TEMPLATE_BYTES: usize = 256 * 1024;
/// Format version of the project template this Sténo writes and reads (`steno_format`, see
/// `inbound::version::TOML_KEY`).
const TEMPLATE_FORMAT: u32 = 1;
/// Meetings with the same title from which a project is suggested.
const MIN_SERIES: usize = 2;
/// Suggestions returned at most.
const MAX_SUGGESTIONS: usize = 20;
/// Runtime key: normalized titles whose suggestion the user dismissed (JSON array).
pub(super) const DISMISSED_KEY: &str = "project_suggestions_dismissed";

fn valid_connector_name(n: &str) -> bool {
    !n.is_empty() && n.chars().count() <= MAX_NAME_CHARS && !n.chars().any(char::is_control)
}

/// A project name on one line (control characters and line separators become spaces, as in any
/// title), cut beyond [`MAX_NAME_CHARS`].
fn clean_name(name: &str) -> Result<String> {
    let name = crate::inbound::text::single_line(name, MAX_NAME_CHARS);
    if name.is_empty() {
        bail!("le nom du projet est vide");
    }
    Ok(name)
}

impl Core {
    /// Projects with their counters; archived ones only when `include_archived`.
    pub fn list_projects(&self, include_archived: bool) -> Result<Vec<ProjectSummary>> {
        self.inner.db.list_projects(include_archived)
    }

    fn project(&self, id: i64) -> Result<Project> {
        self.inner.db.get_project(id)?.context("projet introuvable")
    }

    pub fn project_detail(&self, id: i64) -> Result<ProjectDetail> {
        let project = self.project(id)?;
        let files = self.inner.db.project_files(id)?;
        let doc_chars = files.iter().map(|f| f.chars).sum();
        let status = self.inner.db.project_status(id)?;
        let series = self.inner.db.project_series(id)?;
        Ok(ProjectDetail { project, files, doc_chars, doc_limit: crate::context::MAX_PROJECT_CHARS as i64, status, series })
    }

    pub fn create_project(&self, name: &str) -> Result<ProjectDetail> {
        let id = self.inner.db.insert_project(&clean_name(name)?)?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        self.project_detail(id)
    }

    /// Name, base context (free text; `None` keeps the current one), report format (`None` = the
    /// settings' default) and spoken language of the meetings (`None` = the settings').
    pub fn update_project<'a>(
        &self,
        id: i64,
        name: &str,
        context: impl Into<Option<&'a str>>,
        template: Option<&str>,
        language: Option<&str>,
    ) -> Result<ProjectDetail> {
        self.project(id)?;
        let name = clean_name(name)?;
        let template = template.map(str::trim).filter(|t| !t.is_empty());
        if let Some(t) = template {
            crate::report::template(&self.settings(), t).with_context(|| format!("modèle de compte rendu inconnu : {t}"))?;
        }
        let language = language.map(str::trim).filter(|l| !l.is_empty());
        if let Some(l) = language
            && !crate::settings::FINAL_LANGUAGES.contains(&l)
        {
            bail!("langue inconnue : {l}");
        }
        let context = context.into().map(|c| crate::context::cap(c.trim(), crate::context::MAX_CONTEXT_CHARS).0);
        self.inner.db.update_project(id, &name, context.as_deref(), template, language)?;
        self.project_touched(id)?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        self.project_detail(id)
    }

    /// Settings that narrow the global ones: readable repositories and connectors among those
    /// checked in Settings, correlation mode, confidentiality, a shorter transcript retention.
    /// A confidential project makes all its meetings confidential (no AI call).
    pub fn set_project_settings(&self, id: i64, settings: &ProjectSettings) -> Result<ProjectDetail> {
        let s = self.checked_project_settings(settings)?;
        let withdrawn = self.inner.db.set_project_settings(id, &s)?;
        self.inner.settle(&withdrawn);
        self.inner.emit(CoreEvent::MeetingsChanged);
        self.project_detail(id)
    }

    /// Project settings ready to be saved: unknown repositories and connectors dropped, blank
    /// agent choices removed, anything else that is not valid refused.
    fn checked_project_settings(&self, settings: &ProjectSettings) -> Result<ProjectSettings> {
        let mut s = settings.clone();
        if let Some(mode) = s.correlation.as_deref()
            && !["off", "on_demand", "auto"].contains(&mode)
        {
            bail!("mode de corrélation inconnu : {mode}");
        }
        if let Some(agent) = &mut s.agent {
            let custom = self.settings().agent.custom_command;
            if [&agent.search, &agent.quick].iter().any(|c| c.agent.trim() == crate::local_model::AGENT_ID) {
                bail!("l'IA locale ne rédige que les comptes rendus : choisissez un autre agent pour les questions et les recherches");
            }
            for c in [&mut agent.search, &mut agent.summary, &mut agent.quick] {
                c.agent = c.agent.trim().to_string();
                c.model = c.model.trim().to_string();
                c.effort = c.effort.trim().to_string();
                if !c.agent.is_empty() && crate::agents::adapter_for(&c.agent, &custom).is_none() {
                    bail!("agent inconnu : {}", c.agent);
                }
                if !c.model.is_empty() && !crate::settings::valid_model_id(&c.model) {
                    bail!("modèle invalide : {}", crate::prompts::sanitize_inline(&c.model, 60));
                }
                if !c.effort.is_empty() && !crate::settings::valid_effort(&c.effort) {
                    bail!("niveau de réflexion invalide : {}", c.effort);
                }
            }
            if *agent == crate::settings::TierChoices::default() {
                s.agent = None;
            }
        }
        if let Some(ids) = &mut s.repo_ids {
            let known: Vec<i64> = self.inner.db.list_repos()?.into_iter().map(|r| r.id).collect();
            ids.retain(|i| known.contains(i));
            ids.sort_unstable();
            ids.dedup();
        }
        if let Some(names) = &mut s.connectors {
            // Those of the search agent these settings lead to, as when the project's runs start.
            let provider = self.inner.settings_with_agent(s.agent.clone()).agent.agent_for(Tier::Search);
            let known: Vec<String> = self.inner.db.list_connectors(Some(&provider))?.into_iter().map(|c| c.name).collect();
            for n in names.iter_mut() {
                *n = n.trim().to_string();
            }
            // An agent whose connectors were never listed: the choice is kept for the agent it was
            // made for. It opens nothing: a run only gets those of its agent that are in both.
            names.retain(|n| if known.is_empty() { valid_connector_name(n) } else { known.contains(n) });
            names.sort_unstable();
            names.dedup();
        }
        if let Some(days) = s.retention_days {
            if days <= 0 {
                bail!("durée de conservation invalide");
            }
            if let Some(global) = self.settings().privacy.transcript_retention_days.filter(|d| *d > 0)
                && days > i64::from(global)
            {
                bail!("la conservation d'un projet ne peut pas dépasser celle des réglages ({global} jours)");
            }
        }
        Ok(s)
    }

    /// An archived project leaves the pickers and the default lists; its data stays.
    pub fn set_project_archived(&self, id: i64, on: bool) -> Result<()> {
        self.project(id)?;
        self.inner.db.set_project_archived(id, on)?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Deletes a project. Its meetings are detached, or deleted with `delete_meetings`. Its queued
    /// and running work is cancelled.
    pub fn delete_project(&self, id: i64, delete_meetings: bool) -> Result<()> {
        let (ids, withdrawn) = self.inner.db.delete_project(id, delete_meetings)?;
        self.inner.settle(&withdrawn);
        if delete_meetings {
            crate::maintenance::backups_outdated(&self.inner.db);
            Self::remove_meeting_folders(&ids);
        } else {
            // The detached meetings lose the project's context: a report still waiting for
            // the context delay is pushed back, as after any context change.
            for m in &ids {
                self.meeting_context_changed(m)?;
            }
        }
        self.sync_live_project(&ids, None);
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Adds a document to the project's base context (content in base64).
    pub fn add_project_file(&self, id: i64, name: &str, data_base64: &str) -> Result<ProjectFile> {
        self.project(id)?;
        let d = decode_document(name, data_base64)?;
        let fid = self.inner.db.add_project_file(id, &d.name, d.kind, d.size, &d.text, d.truncated)?;
        self.project_touched(id)?;
        self.inner.db.project_files(id)?.into_iter().find(|f| f.id == fid).context("document introuvable")
    }

    pub fn delete_project_file(&self, file_id: i64) -> Result<()> {
        if let Some(pid) = self.inner.db.delete_project_file(file_id)? {
            self.project_touched(pid)?;
        }
        Ok(())
    }

    /// Current report of each of the project's meetings, newest first.
    pub fn project_reports(&self, id: i64) -> Result<Vec<ProjectReport>> {
        self.project(id)?;
        self.inner.db.project_reports(id)
    }

    /// Attaches a meeting to a project, or detaches it (`None`). Allowed while listening and
    /// after the meeting: a report not written yet uses the new project's context and format.
    pub fn set_meeting_project(&self, meeting_id: &str, project_id: Option<i64>) -> Result<()> {
        let attached = self.inner.db.attach_meeting(meeting_id, project_id)?;
        self.inner.settle(&attached.withdrawn);
        if !attached.changed {
            return Ok(());
        }
        self.meeting_context_changed(meeting_id)?;
        self.sync_live_project(&[meeting_id.to_string()], project_id);
        self.inner.emit(CoreEvent::MeetingsChanged);
        // Attached while listening: the same reminder as when listening starts in the project.
        if let Some(pid) = project_id
            && self.inner.db.get_meeting(meeting_id)?.is_some_and(|m| m.status == "live")
            && let Err(e) = crate::action_check::remind_overdue(&self.inner, pid)
        {
            tracing::warn!("overdue actions of project {pid} not reminded: {e:#}");
        }
        Ok(())
    }

    /// Queues a read-only check of the project's open actions by the agent (search use): each
    /// action gets a proposed status and its evidence, which the user confirms or dismisses.
    pub fn check_project_actions(&self, id: i64) -> Result<()> {
        self.inner.require_agent_features()?;
        let p = self.inner.db.get_project(id)?.context("projet introuvable")?;
        if let Some(r) = crate::action_check::blocked_reason(&self.inner, &p) {
            bail!("Vérification des actions impossible : {r}");
        }
        if crate::action_check::open_actions(&self.inner, id)?.is_empty() {
            bail!("aucune action en attente à vérifier");
        }
        let src = self.inner.sources_for_project(false, Some(id))?;
        if src.repos.is_empty() && src.connectors.is_empty() {
            bail!("aucune source lisible pour ce projet");
        }
        if !crate::action_check::enqueue(&self.inner, id)? {
            bail!("une vérification des actions est déjà en cours");
        }
        Ok(())
    }

    /// Queues a rewrite of the project status by the agent (summary use, no tool). Once a project
    /// has a status, it is also rewritten after each new summary of its meetings.
    pub fn refresh_project_status(&self, id: i64) -> Result<()> {
        self.inner.require_agent_features()?;
        let p = self.inner.db.get_project(id)?.context("projet introuvable")?;
        if let Some(r) = crate::project_status::blocked_reason(&p) {
            bail!("État du projet impossible : {r}");
        }
        if self.inner.db.project_reports(id)?.is_empty() {
            bail!("aucun compte rendu dans ce projet");
        }
        if !crate::project_status::enqueue(&self.inner, id)? {
            bail!("l'état du projet est déjà en cours de mise à jour");
        }
        Ok(())
    }

    /// Replaces the base context with the agent's proposal (the user accepted it). Refused when the
    /// proposal is no longer the `expected` one, which the user read.
    pub fn apply_context_proposal(&self, id: i64, expected: Option<&str>) -> Result<ProjectDetail> {
        self.project(id)?;
        self.inner.db.accept_context_proposal(id, expected)?;
        self.project_touched(id)?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        self.project_detail(id)
    }

    /// Dismisses the agent's base context proposal (the base context is unchanged).
    pub fn dismiss_context_proposal(&self, id: i64) -> Result<()> {
        self.project(id)?;
        self.inner.db.clear_context_proposal(id)?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Brief before a meeting of the project (`meeting_id`: the planned meeting being prepared;
    /// none: the next one). No AI call; nothing from a confidential meeting.
    pub fn project_brief(&self, id: i64, meeting_id: Option<&str>) -> Result<ProjectBrief> {
        self.project(id)?;
        let before = match meeting_id {
            Some(mid) => self.inner.db.get_meeting(mid)?.context("réunion introuvable")?.started_at,
            None => crate::now_iso(),
        };
        let mut brief = ProjectBrief { actions: crate::action_check::open_actions(&self.inner, id)?, ..Default::default() };
        if let Some(last) = self.inner.db.last_project_meeting(id, &before, meeting_id)? {
            brief.decisions = self.inner.db.decisions(&last.id)?.into_iter().filter(|d| d.replaced_in.is_none()).collect();
            brief.questions = self
                .inner
                .db
                .get_report(&last.id)?
                .and_then(|r| crate::report::section(&r.markdown, "Questions ouvertes"))
                .unwrap_or_default();
            brief.last_meeting = Some(last);
        }
        Ok(brief)
    }

    /// A decision marked as replaced stands again (the user says it was not replaced).
    pub fn restore_decision(&self, id: i64) -> Result<()> {
        if !self.inner.db.restore_decision(id)? {
            bail!("décision introuvable");
        }
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Dismisses the agent's check of an action (the action itself is unchanged).
    pub fn dismiss_action_check(&self, action_id: i64) -> Result<()> {
        if !self.inner.db.clear_action_check(action_id)? {
            bail!("action introuvable");
        }
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Project template as TOML: name, base context text, format, language, correlation,
    /// confidentiality, retention and agent per use. Repositories, connectors, documents,
    /// meetings and dates stay on this computer.
    pub fn export_project(&self, id: i64) -> Result<String> {
        let p = self.project(id)?;
        // A model or an effort only means something for its agent, which the template then names.
        let effective = self.inner.settings_with_agent(p.agent.clone()).agent;
        let named = |mut c: crate::settings::TierChoice, tier: Tier| {
            if !c.model.trim().is_empty() || !c.effort.trim().is_empty() {
                c.agent = effective.agent_for(tier);
            }
            c
        };
        let agent = p.agent.map(|a| crate::settings::TierChoices {
            search: named(a.search, Tier::Search),
            summary: named(a.summary, Tier::Summary),
            quick: named(a.quick, Tier::Quick),
        });
        let t = ProjectTemplate {
            name: p.name,
            context: p.context,
            template: p.template,
            language: p.language,
            correlation: p.correlation,
            confidential: p.confidential,
            retention_days: p.retention_days,
            agent,
        };
        // The format version comes first (`steno_format = 1`): earlier versions of Sténo ignore it.
        Ok(format!(
            "# {}\n# {} {}\n\n{} = {TEMPLATE_FORMAT}\n{}",
            self.inner.tr(
                "Modèle de projet Sténo (sans dépôts, connecteurs, documents ni réunions)",
                "Sténo project template (no repositories, connectors, documents or meetings)"
            ),
            self.inner.tr("Exporté le", "Exported on"),
            jiff::ZonedDateTime::now().strftime("%Y-%m-%d"),
            crate::inbound::version::TOML_KEY,
            toml::to_string_pretty(&t)?
        ))
    }

    /// The whole project as one Markdown document, for the user to keep or share by hand: base
    /// context, status, actions (open with their checks, then done), decisions (standing, then
    /// replaced) and every summary, oldest first. A local export: nothing is sent anywhere. Made to
    /// be shared: confidential meetings are left out (their summaries, actions and decisions), as
    /// from the automatic export.
    pub fn export_project_markdown(&self, id: i64) -> Result<String> {
        let p = self.project(id)?;
        let tr = |fr: &str, en: &str| self.inner.tr(fr, en);
        let day = |s: &str| s.get(..10).unwrap_or(s).to_string();
        let mut out = format!(
            "# {}\n\n_{} {}_\n",
            p.name,
            tr("Exporté de Sténo le", "Exported from Sténo on"),
            jiff::ZonedDateTime::now().strftime("%Y-%m-%d")
        );
        if !p.context.trim().is_empty() {
            out.push_str(&format!("\n## {}\n\n{}\n", tr("Contexte de base", "Base context"), p.context.trim()));
        }
        if let Some(s) = self.inner.db.project_status(id)?.filter(|s| !s.markdown.trim().is_empty()) {
            out.push_str(&format!(
                "\n## {} ({})\n\n{}\n",
                tr("État du projet", "Project status"),
                day(&s.updated_at),
                demote(&s.markdown, 1)
            ));
        }
        let hidden = self.inner.db.confidential_meeting_ids()?;
        let mut actions = self.inner.db.list_actions(&crate::model::ActionFilter { project_id: Some(id), ..Default::default() })?;
        actions.retain(|a| !hidden.contains(&a.meeting_id));
        let line = |a: &crate::model::Action| {
            let mut l = format!("- {}{}", a.owner.as_deref().map(|o| format!("**{o}** — ")).unwrap_or_default(), a.text);
            if let Some(d) = a.due.as_deref().filter(|d| !d.trim().is_empty()) {
                l.push_str(&format!(" — {d}"));
            }
            if let Some(m) = &a.meeting_started_at {
                l.push_str(&format!(" ({})", day(m)));
            }
            if a.status == "open"
                && let Some(c) = &a.check
            {
                // Same labels as the app (`ProjectBrief.svelte`), and the evidence's link.
                let label = match c.status.as_str() {
                    "done" => tr("semble faite", "looks done"),
                    "in_progress" => tr("en cours", "in progress"),
                    "not_started" => tr("pas commencée", "not started"),
                    _ => tr("rien trouvé", "nothing found"),
                };
                let evidence = match c.url.as_deref() {
                    Some(url) => format!("[{}]({url})", if c.evidence.is_empty() { url } else { &c.evidence }),
                    None => c.evidence.clone(),
                };
                l.push_str(&format!("\n  - {} {label} — {evidence}", tr("Vérification de l'agent :", "Agent check:")));
            }
            l
        };
        for (status, fr, en) in [("open", "Actions en attente", "Pending actions"), ("done", "Actions faites", "Done actions")] {
            let list: Vec<String> = actions.iter().filter(|a| a.status == status).map(line).collect();
            if !list.is_empty() {
                out.push_str(&format!("\n## {}\n\n{}\n", tr(fr, en), list.join("\n")));
            }
        }
        // As if confidential meetings did not exist: none of their decisions, and one they replaced
        // still stands.
        let mut decisions = self.inner.db.list_decisions(None, Some(id))?;
        decisions.retain(|d| !hidden.contains(&d.meeting_id));
        for d in &mut decisions {
            if d.replaced_in.as_ref().is_some_and(|m| hidden.contains(m)) {
                d.replaced_in = None;
                d.replaced_by = None;
            }
        }
        let standing: Vec<String> =
            decisions.iter().filter(|d| d.replaced_in.is_none()).map(|d| format!("- {} ({})", d.text, day(&d.created_at))).collect();
        if !standing.is_empty() {
            out.push_str(&format!("\n## {}\n\n{}\n", tr("Décisions", "Decisions"), standing.join("\n")));
        }
        let replaced: Vec<String> = decisions
            .iter()
            .filter(|d| d.replaced_in.is_some())
            .map(|d| format!("- ~~{}~~ ({}) → {}", d.text, day(&d.created_at), d.replaced_by.as_deref().unwrap_or("")))
            .collect();
        if !replaced.is_empty() {
            out.push_str(&format!("\n## {}\n\n{}\n", tr("Décisions remplacées", "Replaced decisions"), replaced.join("\n")));
        }
        let reports = self.inner.db.project_reports_for_export(id)?;
        if !reports.is_empty() {
            out.push_str(&format!("\n## {}\n", tr("Comptes rendus", "Summaries")));
            for (title, at, md) in reports {
                let title = title.unwrap_or_else(|| tr("Réunion sans titre", "Untitled meeting"));
                out.push_str(&format!("\n### {title} — {}\n\n{}\n", day(&at), demote(strip_title(&md), 2)));
            }
        }
        Ok(out)
    }

    /// Creates a project from a template. As for team settings, an import never widens what the
    /// user chose: the agents stay the user's (a model and effort are only kept for a use whose
    /// agent the template names and is the user's), automatic correlation becomes
    /// « on demand », a retention only applies within the settings' own (none without one: nothing
    /// is deleted that the user keeps), and unknown formats and languages, or invalid models and
    /// efforts, are dropped instead of failing.
    ///
    /// The text is refused over 256 KB before it is parsed, and when its format
    /// version (`steno_format`, version 1 when absent) is newer than this Sténo's. Unknown keys are
    /// ignored. The name is kept on one line, the base context without control characters other
    /// than line breaks and tabs.
    pub fn import_project(&self, input: &str) -> Result<ProjectDetail> {
        crate::inbound::bytes::check_size(input.as_bytes(), MAX_TEMPLATE_BYTES as u64)
            .map_err(|_| anyhow::anyhow!("modèle de projet trop volumineux (plus de {} Ko)", MAX_TEMPLATE_BYTES / 1024))?;
        let mut table: toml::Table = toml::from_str(input).context("TOML invalide")?;
        crate::inbound::version::take_toml_version(&mut table, TEMPLATE_FORMAT)?;
        let t: ProjectTemplate = toml::Value::Table(table).try_into().context("TOML invalide")?;
        let s = self.settings();
        let name = clean_name(&t.name)?;
        let context = crate::inbound::text::block(&t.context, usize::MAX);
        let (context, _) = crate::context::cap(&context, crate::context::MAX_CONTEXT_CHARS);
        let template = t.template.filter(|id| crate::report::template(&s, id).is_some());
        let language = t.language.filter(|l| crate::settings::FINAL_LANGUAGES.contains(&l.as_str()));
        let correlation = match t.correlation.as_deref() {
            Some("auto") => Some("on_demand".to_string()),
            Some(m @ ("off" | "on_demand")) => Some(m.to_string()),
            _ => None,
        };
        let global = s.privacy.transcript_retention_days.filter(|d| *d > 0).map(i64::from);
        let retention_days = t.retention_days.filter(|d| *d > 0).and_then(|d| global.map(|g| d.min(g)));
        let agent = t.agent.map(|a| crate::settings::TierChoices {
            search: imported_choice(a.search, &s.agent.agent_for(Tier::Search)),
            summary: imported_choice(a.summary, &s.agent.agent_for(Tier::Summary)),
            quick: imported_choice(a.quick, &s.agent.agent_for(Tier::Quick)),
        });
        let settings = self.checked_project_settings(&ProjectSettings {
            repo_ids: None,
            connectors: None,
            correlation,
            confidential: t.confidential,
            retention_days,
            agent,
        })?;
        let id = self.inner.db.insert_project_with(&crate::db::NewProject {
            name: &name,
            context: &context,
            template: template.as_deref(),
            language: language.as_deref(),
            settings: &settings,
        })?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        self.project_detail(id)
    }

    /// Projects to create (or join) from the history: finished meetings without a project
    /// whose titles match once dates and numbers are left out. Nothing is attached here.
    pub fn suggest_projects(&self) -> Result<Vec<ProjectSuggestion>> {
        let dismissed = self.dismissed_suggestions()?;
        let projects = self.inner.db.list_projects(false)?;
        let mut groups: Vec<(String, Vec<SuggestedMeeting>)> = vec![];
        for (id, title, started_at) in self.inner.db.titled_meetings_without_project()? {
            let key = crate::text::title_key(&title);
            if key.is_empty() || dismissed.contains(&key) {
                continue;
            }
            let m = SuggestedMeeting { id, title: Some(title), started_at };
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, list)) => list.push(m),
                None => groups.push((key, vec![m])),
            }
        }
        let mut out: Vec<ProjectSuggestion> = groups
            .into_iter()
            .filter(|(_, list)| list.len() >= MIN_SERIES)
            .map(|(key, meetings)| {
                // The most frequent spelling of the title, the most recent one on a tie.
                let names: Vec<String> = meetings.iter().filter_map(|m| m.title.as_deref()).map(crate::text::series_name).collect();
                let name = names
                    .iter()
                    .filter(|n| !n.is_empty())
                    .max_by_key(|n| (names.iter().filter(|x| x == n).count(), std::cmp::Reverse(names.iter().position(|x| x == *n))))
                    .cloned()
                    .unwrap_or_else(|| key.clone());
                let project_id = projects.iter().find(|p| crate::text::title_key(&p.project.name) == key).map(|p| p.project.id);
                ProjectSuggestion { key, name, project_id, meetings }
            })
            .collect();
        // Largest series first, then the most recently held.
        out.sort_by(|a, b| b.meetings.len().cmp(&a.meetings.len()).then_with(|| b.meetings[0].started_at.cmp(&a.meetings[0].started_at)));
        out.truncate(MAX_SUGGESTIONS);
        Ok(out)
    }

    /// Likely project of a meeting about to start (`title`: the call's or the one typed) or just
    /// started (`meeting_id`, without a project yet). Nothing is attached: the user confirms.
    /// 1. the latest meeting with the same title (dates and numbers left out) in a project,
    ///    planned ones included;
    /// 2. for a started meeting, the habit: at least two meetings of one project on the same
    ///    weekday, within 30 minutes of the same time, from the same call app.
    pub fn suggest_project(&self, title: Option<&str>, meeting_id: Option<&str>) -> Result<Option<i64>> {
        let meeting = match meeting_id {
            Some(id) => Some(self.inner.db.get_meeting(id)?.context("réunion introuvable")?),
            None => None,
        };
        if meeting.as_ref().is_some_and(|m| m.project_id.is_some()) {
            return Ok(None);
        }
        let title = title
            .map(str::to_string)
            .or_else(|| meeting.as_ref().filter(|m| m.title_source.as_deref() != Some("inferred")).and_then(|m| m.title.clone()));
        let recent: Vec<_> =
            self.inner.db.recent_project_meetings()?.into_iter().filter(|r| Some(&r.0) != meeting.as_ref().map(|m| &m.id)).collect();
        if let Some(key) = title.as_deref().map(crate::text::title_key).filter(|k| !k.is_empty())
            && let Some(r) = recent.iter().find(|r| r.1.as_deref().map(crate::text::title_key).as_deref() == Some(key.as_str()))
        {
            return Ok(Some(r.4));
        }
        let Some(m) = meeting.filter(|m| m.call_app.as_deref().is_some_and(|a| a != crate::model::ROOM)) else {
            return Ok(None);
        };
        let Some(at) = steno_protocol::parse_rfc3339(&m.started_at) else {
            return Ok(None);
        };
        let minutes = |z: &jiff::ZonedDateTime| i32::from(z.hour()) * 60 + i32::from(z.minute());
        let mut counts: Vec<(i64, usize)> = vec![];
        for (_, _, app, started, pid, planned) in &recent {
            if *planned {
                continue;
            }
            let Some(z) = steno_protocol::parse_rfc3339(started) else { continue };
            if app.as_deref() == m.call_app.as_deref() && z.weekday() == at.weekday() && (minutes(&z) - minutes(&at)).abs() <= 30 {
                match counts.iter_mut().find(|(p, _)| p == pid) {
                    Some((_, n)) => *n += 1,
                    None => counts.push((*pid, 1)),
                }
            }
        }
        Ok(counts.into_iter().filter(|(_, n)| *n >= 2).max_by_key(|(_, n)| *n).map(|(p, _)| p))
    }

    /// The suggestion for these titles is not offered again.
    pub fn dismiss_project_suggestion(&self, key: &str) -> Result<()> {
        let key = crate::text::title_key(key);
        let mut list = self.dismissed_suggestions()?;
        if !key.is_empty() && !list.contains(&key) {
            list.push(key);
            self.inner.db.set_runtime(DISMISSED_KEY, &serde_json::to_string(&list)?)?;
        }
        Ok(())
    }

    fn dismissed_suggestions(&self) -> Result<Vec<String>> {
        match self.inner.db.get_runtime(DISMISSED_KEY)? {
            Some((v, _)) => serde_json::from_str(&v).context("suggestions de projets écartées illisibles"),
            None => Ok(vec![]),
        }
    }

    /// Attaches several meetings to a project (or detaches them with `None`), after the user
    /// reviewed them. Returns how many changed.
    pub fn set_meetings_project(&self, meeting_ids: &[String], project_id: Option<i64>) -> Result<usize> {
        let mut changed = 0;
        for id in meeting_ids {
            let before = self.inner.db.get_meeting(id)?.context("réunion introuvable")?.project_id;
            if before != project_id {
                self.set_meeting_project(id, project_id)?;
                changed += 1;
            }
        }
        Ok(changed)
    }

    /// Merges `from` into `into`: its meetings move with their actions and decisions (and become
    /// confidential if `into` is), its documents and history questions follow, its base context is
    /// added after `into`'s, then `from` is deleted. `into` keeps its own name and settings. Refused
    /// from a confidential project into one that is not, or when the base context or the documents
    /// would be too long; nothing changes then.
    pub fn merge_projects(&self, from: i64, into: i64) -> Result<ProjectDetail> {
        if from == into {
            bail!("un projet ne peut pas être fusionné avec lui-même");
        }
        let (ids, withdrawn) = self.inner.db.merge_projects(from, into)?;
        self.inner.settle(&withdrawn);
        self.sync_live_project(&ids, Some(into));
        self.project_touched(into)?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        self.project_detail(into)
    }

    /// Links the calendar series of a meeting's recurring event to the meeting's project (`link`),
    /// or unlinks it. Linking also brings the series' meetings that have no project yet into it;
    /// later occurrences join it when they are planned or when listening starts. Returns how many
    /// meetings joined.
    pub fn link_calendar_series(&self, meeting_id: &str, link: bool) -> Result<usize> {
        let m = self.inner.db.get_meeting(meeting_id)?.context("réunion introuvable")?;
        let (series, title) =
            self.inner.db.meeting_series(meeting_id)?.context("cette réunion ne vient pas d'un événement récurrent du calendrier")?;
        if !link {
            self.inner.db.unlink_series(&series)?;
            self.inner.emit(CoreEvent::MeetingsChanged);
            return Ok(0);
        }
        let pid = m.project_id.context("choisissez d'abord le projet de la réunion")?;
        if self.project(pid)?.archived {
            bail!("ce projet est archivé");
        }
        self.inner.db.link_series(&series, pid, &title)?;
        let ids = self.inner.db.series_meetings_without_project(&series)?;
        let n = self.set_meetings_project(&ids, Some(pid))?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(n)
    }

    /// Unlinks a calendar series from its project (from the project's settings). Its meetings
    /// stay in the project; later occurrences no longer join it.
    pub fn unlink_calendar_series(&self, series: &str) -> Result<()> {
        if !self.inner.db.unlink_series(series)? {
            bail!("série introuvable");
        }
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Starts listening, in a project if given (`None`: the planned meeting's project, if any).
    /// The project is set before the capture starts, so its language reaches the recognizer.
    pub async fn start_meeting_in(&self, title: Option<String>, in_person: bool, project_id: Option<i64>) -> Result<Meeting> {
        if let Some(pid) = project_id
            && self.project(pid)?.archived
        {
            bail!("ce projet est archivé");
        }
        self.start_live(title, in_person, project_id).await
    }

    /// The project's base context or format changed: reports of its meetings that still wait
    /// for the context delay are pushed back.
    fn project_touched(&self, id: i64) -> Result<()> {
        for m in self.inner.db.project_meeting_ids(id)? {
            self.meeting_context_changed(&m)?;
        }
        Ok(())
    }

    fn meeting_context_changed(&self, meeting_id: &str) -> Result<()> {
        if self.inner.db.pending_job_start("report", meeting_id)?.is_some() {
            crate::report::context_touched(&self.inner, meeting_id)?;
        }
        Ok(())
    }

    /// Keeps the live state's meeting in step with its project.
    fn sync_live_project(&self, meeting_ids: &[String], project_id: Option<i64>) {
        let live = self.inner.live_state.lock().unwrap_or_else(|e| e.into_inner()).meeting.as_ref().map(|m| m.id.clone());
        if live.is_some_and(|id| meeting_ids.contains(&id)) {
            self.inner.set_live_state(|s| {
                if let Some(m) = &mut s.meeting {
                    m.project_id = project_id;
                }
            });
        }
    }
}

/// A meeting linked to an occurrence of a calendar series joins the project the series is linked
/// to, if it has no project yet (and the project is not archived). A confidential project makes it
/// confidential: its pending requests and jobs are cancelled, as when the user ticks the box.
pub(crate) fn join_series_project(inner: &super::Inner, meeting_id: &str) -> Result<Option<i64>> {
    let Some((project_id, withdrawn)) = inner.db.join_series(meeting_id)? else { return Ok(None) };
    inner.settle(&withdrawn);
    // The meeting being listened to: the live state follows.
    inner.set_live_state_of(meeting_id, |m| m.project_id = Some(project_id));
    tracing::info!("meeting {meeting_id} joined project {project_id} through its calendar series");
    inner.emit(CoreEvent::MeetingsChanged);
    Ok(Some(project_id))
}

/// Model and effort an imported template gives for one use. The agent stays the user's (`mine`), and
/// what was chosen for another one means nothing for it.
fn imported_choice(c: crate::settings::TierChoice, mine: &str) -> crate::settings::TierChoice {
    if c.agent.trim() != mine {
        return crate::settings::TierChoice::default();
    }
    let valid = |v: String, ok: fn(&str) -> bool| Some(v.trim().to_string()).filter(|v| ok(v)).unwrap_or_default();
    crate::settings::TierChoice {
        agent: String::new(),
        model: valid(c.model, crate::settings::valid_model_id),
        effort: valid(c.effort, crate::settings::valid_effort),
    }
}

/// Markdown headings pushed `by` levels down (at most `######`), so a document fits under the
/// export's own headings.
fn demote(md: &str, by: usize) -> String {
    let mut fence = false;
    md.trim()
        .lines()
        .map(|l| {
            if l.trim_start().starts_with("```") {
                fence = !fence;
            }
            let level = l.chars().take_while(|c| *c == '#').count();
            if !fence && level > 0 && l[level..].starts_with(' ') {
                format!("{}{}", "#".repeat((level + by).min(6)), &l[level..])
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A summary without its own first-level title (the export gives one with the date).
fn strip_title(md: &str) -> &str {
    let t = md.trim_start();
    if t.starts_with("# ") { t.split_once('\n').map_or("", |(_, rest)| rest) } else { t }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Db;
    use base64::Engine;

    fn core() -> Core {
        Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap()
    }

    /// A core whose texts are in this language, whatever the computer's.
    fn core_in(lang: &str) -> Core {
        let core = core();
        let mut s = core.settings();
        s.profile.language = lang.into();
        core.save_settings(s).unwrap();
        core
    }

    fn meeting(core: &Core, id: &str, title: &str, status: &str) {
        core.db()
            .insert_meeting(&Meeting {
                id: id.into(),
                title: Some(title.into()),
                title_source: Some("user".into()),
                started_at: "2026-11-24T10:00:00+01:00".into(),
                ended_at: None,
                status: status.into(),
                confidential: false,
                agent_provider: None,
                agent_session_id: None,
                correlation: None,
                call_app: None,
                project_id: None,
            })
            .unwrap();
    }

    #[test]
    fn create_update_archive_and_delete() {
        let core = core();
        assert!(core.create_project("   ").is_err(), "empty name refused");
        let p = core.create_project("  Refonte   Nova ").unwrap();
        assert_eq!(p.project.name, "Refonte Nova");
        assert!(core.update_project(p.project.id, "Nova", "", Some("inconnu"), None).is_err(), "unknown format refused");
        let p = core.update_project(p.project.id, "Nova", "  Objectif : TVA belge  ", Some("daily"), None).unwrap();
        assert_eq!((p.project.context.as_str(), p.project.template.as_deref()), ("Objectif : TVA belge", Some("daily")));

        meeting(&core, "m1", "Point Nova", "done");
        core.set_meeting_project("m1", Some(p.project.id)).unwrap();
        core.set_project_archived(p.project.id, true).unwrap();
        assert!(core.list_projects(false).unwrap().is_empty());
        // An archived project keeps its meetings but takes no new one.
        meeting(&core, "m2", "Autre point", "done");
        assert!(core.set_meeting_project("m2", Some(p.project.id)).is_err());
        assert!(core.set_meeting_project("m1", Some(p.project.id)).is_ok(), "no change for a meeting already in it");

        core.delete_project(p.project.id, false).unwrap();
        assert_eq!(core.db().get_meeting("m1").unwrap().unwrap().project_id, None);
        assert!(core.project_detail(p.project.id).is_err());
    }

    #[test]
    fn delete_with_meetings_removes_them() {
        let core = core();
        let p = core.create_project("Orion").unwrap().project.id;
        meeting(&core, "m1", "Comité Orion", "done");
        meeting(&core, "m2", "Point libre", "done");
        core.set_meeting_project("m1", Some(p)).unwrap();
        core.delete_project(p, true).unwrap();
        assert!(core.db().get_meeting("m1").unwrap().is_none());
        assert!(core.db().get_meeting("m2").unwrap().is_some(), "meetings of other projects stay");

        let p = core.create_project("Orion").unwrap().project.id;
        meeting(&core, "live", "Comité Orion", "live");
        core.set_meeting_project("live", Some(p)).unwrap();
        assert!(core.delete_project(p, true).is_err(), "a meeting in progress is never deleted with its project");
    }

    /// The project's format applies when the meeting has none, before the last meeting with
    /// the same title; its base context and documents reach the report.
    #[test]
    fn project_format_and_context_reach_the_report() {
        let core = core();
        meeting(&core, "old", "Point Nova", "done");
        core.set_meeting_context("old", "", Some("mail")).unwrap();
        meeting(&core, "m1", "Point Nova", "done");
        assert_eq!(core.meeting_context("m1").unwrap().inherited_source.as_deref(), Some("title"));

        let p = core.create_project("Nova").unwrap().project.id;
        core.update_project(p, "Nova", "Livraison prévue en mars.", Some("client"), None).unwrap();
        let doc = base64::engine::general_purpose::STANDARD.encode("Taux de TVA belge : 21 %.");
        let f = core.add_project_file(p, "cadrage.md", &doc).unwrap();
        assert_eq!(core.project_detail(p).unwrap().doc_chars, f.chars);
        core.set_meeting_project("m1", Some(p)).unwrap();

        let c = core.meeting_context("m1").unwrap();
        assert_eq!((c.inherited_template.as_deref(), c.inherited_source.as_deref()), (Some("client"), Some("project")));
        let m = core.db().get_meeting("m1").unwrap().unwrap();
        let ctx = crate::report::report_context(&core.inner, &m).unwrap();
        assert_eq!(ctx.template.as_ref().map(|t| t.0.as_str()), Some("Point client"));
        let project = ctx.project.as_ref().unwrap();
        assert_eq!(project.text, "Livraison prévue en mars.");
        assert_eq!(project.docs[0].0, "cadrage.md");

        // The meeting's own format wins.
        core.set_meeting_context("m1", "", Some("daily")).unwrap();
        let m = core.db().get_meeting("m1").unwrap().unwrap();
        let ctx = crate::report::report_context(&core.inner, &m).unwrap();
        assert_eq!(ctx.template.map(|t| t.0), Some("Daily / point d'équipe".to_string()));

        core.delete_project_file(f.id).unwrap();
        assert!(core.project_detail(p).unwrap().files.is_empty());
    }

    /// Recurring titles without a project become suggestions; inferred titles, single meetings,
    /// planned ones and dismissed series are left out; a project with the same name is joined.
    #[test]
    fn suggestions_from_the_history() {
        let core = core();
        let dated = |id: &str, title: &str, day: u8, source: &str, status: &str| {
            core.db()
                .insert_meeting(&Meeting {
                    id: id.into(),
                    title: Some(title.into()),
                    title_source: Some(source.into()),
                    started_at: format!("2026-11-{day:02}T09:30:00+01:00"),
                    ended_at: None,
                    status: status.into(),
                    confidential: false,
                    agent_provider: None,
                    agent_session_id: None,
                    correlation: None,
                    call_app: None,
                    project_id: None,
                })
                .unwrap();
        };
        dated("d1", "Daily équipe 03/11 | Microsoft Teams", 3, "call_window", "done");
        dated("d2", "Daily équipe 10/11", 10, "calendar", "done");
        dated("d3", "DAILY ÉQUIPE 17/11", 17, "user", "done");
        dated("guess", "Daily équipe", 18, "inferred", "done");
        dated("next", "Daily équipe 24/11", 24, "calendar", "planned");
        dated("c1", "Comité Orion", 4, "user", "done");
        dated("c2", "Comité Orion", 11, "user", "done");
        dated("one", "Point client Brindille", 12, "user", "done");

        let s = core.suggest_projects().unwrap();
        assert_eq!(s.len(), 2, "{s:?}");
        assert_eq!((s[0].name.as_str(), s[0].project_id), ("Daily équipe", None), "most frequent spelling");
        assert_eq!(s[0].meetings.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["d3", "d2", "d1"]);
        assert_eq!(s[1].name, "Comité Orion");

        // A project with the same name: the series joins it.
        let orion = core.create_project("comité orion").unwrap().project.id;
        let s = core.suggest_projects().unwrap();
        assert_eq!(s.iter().find(|x| x.key == "comite orion").unwrap().project_id, Some(orion));
        assert_eq!(core.set_meetings_project(&["c1".into(), "c2".into()], Some(orion)).unwrap(), 2);
        assert_eq!(core.set_meetings_project(&["c1".into()], Some(orion)).unwrap(), 0, "already there");
        assert!(core.suggest_projects().unwrap().iter().all(|x| x.key != "comite orion"));

        core.dismiss_project_suggestion(&s[0].key).unwrap();
        core.dismiss_project_suggestion(&s[0].key).unwrap();
        assert!(core.suggest_projects().unwrap().is_empty());
    }

    /// The project's language wins over the settings' for the summary; an unknown code is refused.
    #[test]
    fn project_language_reaches_the_report() {
        let core = core();
        meeting(&core, "m1", "Client call", "done");
        let m = core.db().get_meeting("m1").unwrap().unwrap();
        assert_eq!(crate::report::meeting_language(&core.inner, &m).unwrap(), None);
        let p = core.create_project("Acme").unwrap().project.id;
        assert!(core.update_project(p, "Acme", "", None, Some("xx")).is_err(), "unknown language refused");
        core.update_project(p, "Acme", "", None, Some("en")).unwrap();
        core.set_meeting_project("m1", Some(p)).unwrap();
        let m = core.db().get_meeting("m1").unwrap().unwrap();
        assert_eq!(crate::report::meeting_language(&core.inner, &m).unwrap().as_deref(), Some("en"));
        assert_eq!(crate::report::report_context(&core.inner, &m).unwrap().lang, "en");
        // Back to the settings' language.
        core.update_project(p, "Acme", "", None, None).unwrap();
        assert_eq!(crate::report::meeting_language(&core.inner, &m).unwrap(), None);
    }

    /// The same title as a meeting of a project suggests that project; without a title, the
    /// habit (same weekday, time and call app) does; nothing is attached.
    #[test]
    fn project_suggested_at_start() {
        let core = core();
        let p = core.create_project("Orion").unwrap().project.id;
        let add = |id: &str, title: &str, source: &str, started: &str, app: Option<&str>, project: Option<i64>| {
            core.db()
                .insert_meeting(&Meeting {
                    id: id.into(),
                    title: Some(title.into()),
                    title_source: Some(source.into()),
                    started_at: started.into(),
                    ended_at: None,
                    status: "done".into(),
                    confidential: false,
                    agent_provider: None,
                    agent_session_id: None,
                    correlation: None,
                    call_app: app.map(Into::into),
                    project_id: project,
                })
                .unwrap();
        };
        // Two Monday 9:30 Teams meetings of the project.
        add("a", "Daily Orion 16/11", "call_window", "2026-11-16T09:30:00+01:00", Some("teams"), Some(p));
        add("b", "Synchro", "user", "2026-11-23T09:35:00+01:00", Some("teams"), Some(p));
        assert_eq!(core.suggest_project(Some("Daily Orion 30/11 | Microsoft Teams"), None).unwrap(), Some(p));
        assert_eq!(core.suggest_project(Some("Point client"), None).unwrap(), None);
        // A planned meeting of the project counts for the title, not for the habit.
        let q = core.create_project("Brindille").unwrap().project.id;
        add("plan", "Point client Brindille", "user", "2026-12-07T09:30:00+01:00", Some("teams"), Some(q));
        core.db().set_meeting_status("plan", "planned").unwrap();
        assert_eq!(core.suggest_project(Some("Point client Brindille 07/12"), None).unwrap(), Some(q));

        // Started without a usable title: the habit decides.
        add("now", "Réunion du 30/11 à 09:40", "inferred", "2026-11-30T09:40:00+01:00", Some("teams"), None);
        assert_eq!(core.suggest_project(None, Some("now")).unwrap(), Some(p));
        assert_eq!(core.db().get_meeting("now").unwrap().unwrap().project_id, None, "nothing attached");
        add("evening", "Réunion du 30/11 à 18:00", "inferred", "2026-11-30T18:00:00+01:00", Some("teams"), None);
        assert_eq!(core.suggest_project(None, Some("evening")).unwrap(), None, "another time");
        add("zoom", "Réunion du 30/11 à 09:30", "inferred", "2026-11-30T09:30:00+01:00", Some("zoom"), None);
        assert_eq!(core.suggest_project(None, Some("zoom")).unwrap(), None, "another call app");

        // Already in a project, or the project archived: nothing.
        core.set_meeting_project("now", Some(p)).unwrap();
        assert_eq!(core.suggest_project(None, Some("now")).unwrap(), None);
        core.set_project_archived(p, true).unwrap();
        assert_eq!(core.suggest_project(Some("Daily Orion"), None).unwrap(), None);
    }

    /// The next report of a project's meeting gets the open actions and open questions left by
    /// earlier meetings of the project, not those of later meetings nor of other projects.
    #[test]
    fn open_items_carried_to_the_next_report() {
        let core = core();
        let p = core.create_project("Orion").unwrap().project.id;
        let at = |id: &str, day: u8, project: Option<i64>| {
            core.db()
                .insert_meeting(&Meeting {
                    id: id.into(),
                    title: Some("Comité Orion".into()),
                    title_source: Some("user".into()),
                    started_at: format!("2026-11-{day:02}T09:30:00+01:00"),
                    ended_at: None,
                    status: "done".into(),
                    confidential: false,
                    agent_provider: None,
                    agent_session_id: None,
                    correlation: None,
                    call_app: None,
                    project_id: project,
                })
                .unwrap();
        };
        at("w1", 16, Some(p));
        at("w2", 23, Some(p));
        at("w3", 30, Some(p));
        at("other", 20, None);
        let db = core.db();
        db.replace_decisions_actions(
            "w1",
            &[],
            &[(Some("Marie".into()), "Corriger APP-1234".into(), Some("vendredi".into())), (None, "Fait".into(), None)],
        )
        .unwrap();
        let done = db.actions("w1").unwrap().into_iter().find(|a| a.text == "Fait").unwrap().id;
        db.set_action_status(done, "done").unwrap();
        db.replace_decisions_actions("other", &[], &[(None, "Hors projet".into(), None)]).unwrap();
        db.replace_decisions_actions("w3", &[], &[(None, "Plus tard".into(), None)]).unwrap();
        db.save_report("w1", "# Comité\n## Questions ouvertes\n- Ancienne question\n", None, None, false).unwrap();
        db.save_report(
            "w2",
            "# Comité\n## Questions ouvertes\n- Pourquoi des 409 ?\n## Points techniques évoqués\n- x\n",
            None,
            None,
            false,
        )
        .unwrap();

        let m = db.get_meeting("w3").unwrap().unwrap();
        let ctx = crate::report::report_context(&core.inner, &m).unwrap();
        let c = ctx.carried.unwrap();
        assert_eq!(c.actions.iter().map(|a| a.2.as_str()).collect::<Vec<_>>(), ["Corriger APP-1234"]);
        assert_eq!(c.questions.trim(), "- Pourquoi des 409 ?", "latest earlier report only");

        // Nothing of a meeting that became confidential, or always was.
        db.insert_meeting(&Meeting { id: "rh".into(), confidential: true, started_at: "2026-11-24T09:30:00+01:00".into(), ..m.clone() })
            .unwrap();
        db.add_action("rh", Some("Inès"), "Revoir les salaires", Some("lundi")).unwrap();
        db.add_action("w2", None, "Action publique", None).unwrap();
        let carried = |id: &str| {
            let ctx = crate::report::report_context(&core.inner, &db.get_meeting(id).unwrap().unwrap()).unwrap();
            ctx.carried.unwrap().actions.into_iter().map(|a| a.2).collect::<Vec<_>>()
        };
        assert_eq!(carried("w3"), ["Action publique", "Corriger APP-1234"]);
        core.set_confidential("w2", true).unwrap();
        assert_eq!(carried("w3"), ["Corriger APP-1234"]);

        // A restated action keeps its row; a due date given again replaces the old one.
        let restated = (c.actions[0].0, c.actions[0].2.clone(), "lundi".to_string());
        let summary = crate::db::NewSummary {
            meeting_id: "w3",
            scope: &crate::core::RunScope::default(),
            markdown: "# Comité",
            provider: None,
            model: None,
            decisions: &[],
            actions: &[],
            continued: std::slice::from_ref(&restated),
            replaced: &[],
        };
        db.save_summary(&summary).unwrap();
        assert_eq!(db.actions("w1").unwrap()[0].due.as_deref(), Some("lundi"));

        // Without a project: nothing carried.
        let o = db.get_meeting("other").unwrap().unwrap();
        assert!(crate::report::report_context(&core.inner, &o).unwrap().carried.is_none());
    }

    /// A project narrows the readable repositories and the connectors of its meetings' runs;
    /// it never adds one that is not checked in Settings.
    #[test]
    fn project_narrows_repositories_and_connectors() {
        let core = core();
        let dir = tempfile::tempdir().unwrap();
        let mk = |name: &str| {
            let p = dir.path().join(name);
            std::fs::create_dir_all(&p).unwrap();
            p.display().to_string()
        };
        let db = core.db();
        let front = db.add_repo(&mk("front"), "front").unwrap();
        let back = db.add_repo(&mk("back"), "back").unwrap();
        let mut secret = db.add_repo(&mk("secret"), "secret").unwrap();
        secret.use_live = false;
        secret.use_correlation = false;
        db.update_repo(&secret).unwrap();
        db.sync_connectors("claude-code", &[("jira".into(), "ok".into()), ("datadog".into(), "ok".into())], true).unwrap();
        for c in db.list_connectors(Some("claude-code")).unwrap() {
            db.update_connector(c.id, true, true).unwrap();
        }

        meeting(&core, "m1", "Point Nova", "done");
        let p = core.create_project("Nova").unwrap().project.id;
        core.set_meeting_project("m1", Some(p)).unwrap();
        let m = || db.get_meeting("m1").unwrap().unwrap();
        let paths = |s: &crate::prompts::Sources| s.repos.iter().map(|(l, _)| l.clone()).collect::<Vec<_>>();
        // No setting on the project: the global sources.
        let all = core.inner.sources_for(true, Some(&m())).unwrap();
        assert_eq!(paths(&all).len(), 2);

        let settings = ProjectSettings {
            repo_ids: Some(vec![back.id, secret.id, 999, back.id]),
            connectors: Some(vec!["jira".into(), "inconnu".into(), "jira".into()]),
            ..Default::default()
        };
        let d = core.set_project_settings(p, &settings).unwrap();
        assert_eq!(d.project.repo_ids, Some(vec![back.id, secret.id]), "unknown ids and duplicates dropped");
        assert_eq!(d.project.connectors, Some(vec!["jira".to_string()]));
        for live in [true, false] {
            let s = core.inner.sources_for(live, Some(&m())).unwrap();
            assert_eq!(paths(&s), ["back"], "the unchecked repository is never added (live = {live})");
            assert_eq!(s.connectors, ["jira"]);
        }
        // Another meeting, or none: the global sources.
        assert_eq!(paths(&core.inner.sources_for(true, None).unwrap()).len(), 2);
        let _ = front;
    }

    /// A removed repository leaves every project's allowlist, and the next one added is never
    /// readable by a project restricted to the removed one (issue #189).
    #[test]
    fn removed_repository_leaves_project_allowlists() {
        let core = core();
        let dir = tempfile::tempdir().unwrap();
        let mk = |name: &str| {
            let p = dir.path().join(name);
            std::fs::create_dir_all(&p).unwrap();
            p.display().to_string()
        };
        let db = core.db();
        let front = db.add_repo(&mk("front"), "front").unwrap();
        let back = db.add_repo(&mk("back"), "back").unwrap();
        let p = core.create_project("Nova").unwrap().project.id;
        let other = core.create_project("Vega").unwrap().project.id;
        core.set_project_settings(p, &ProjectSettings { repo_ids: Some(vec![back.id]), ..Default::default() }).unwrap();
        let both = Some(vec![front.id, back.id]);
        core.set_project_settings(other, &ProjectSettings { repo_ids: both, ..Default::default() }).unwrap();
        let labels =
            |pid: i64| core.inner.sources_for_project(true, Some(pid)).unwrap().repos.into_iter().map(|(l, _)| l).collect::<Vec<_>>();
        assert_eq!(labels(p), ["back"]);

        db.remove_repo(back.id).unwrap();
        let tools = db.add_repo(&mk("tools"), "tools").unwrap();
        assert_ne!(tools.id, back.id, "a removed repository's id is never given again");
        assert_eq!(db.get_project(p).unwrap().unwrap().repo_ids, Some(vec![]), "empty: no repository, not all of them");
        assert_eq!(db.get_project(other).unwrap().unwrap().repo_ids, Some(vec![front.id]));
        for live in [true, false] {
            assert!(core.inner.sources_for_project(live, Some(p)).unwrap().repos.is_empty(), "live = {live}");
        }
        assert_eq!(labels(other), ["front"]);
        // A project without an allowlist reads them all, the new one too.
        let open = core.create_project("Orion").unwrap().project.id;
        assert_eq!(labels(open).len(), 2);
    }

    /// A confidential project makes its meetings confidential, and keeps them so.
    #[test]
    fn confidential_project() {
        let core = core();
        meeting(&core, "m1", "Entretien", "done");
        meeting(&core, "m2", "Entretien", "done");
        let p = core.create_project("RH").unwrap().project.id;
        core.set_meeting_project("m1", Some(p)).unwrap();
        core.set_project_settings(p, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
        assert!(core.db().get_meeting("m1").unwrap().unwrap().confidential);
        assert!(core.set_confidential("m1", false).is_err(), "the project wins");
        core.set_meeting_project("m2", Some(p)).unwrap();
        assert!(core.db().get_meeting("m2").unwrap().unwrap().confidential, "joining makes it confidential");
    }

    /// Correlation mode and retention: validated, the project's mode used for its meetings.
    #[test]
    fn correlation_and_retention_of_a_project() {
        let core = core();
        meeting(&core, "m1", "Point", "done");
        let p = core.create_project("Nova").unwrap().project.id;
        core.set_meeting_project("m1", Some(p)).unwrap();
        assert!(core.set_project_settings(p, &ProjectSettings { correlation: Some("souvent".into()), ..Default::default() }).is_err());
        core.set_project_settings(p, &ProjectSettings { correlation: Some("off".into()), ..Default::default() }).unwrap();
        let m = core.db().get_meeting("m1").unwrap().unwrap();
        assert_eq!(crate::correlate::blocked_reason(&core.inner, &m).as_deref(), Some("la corrélation est désactivée"));

        assert!(core.set_project_settings(p, &ProjectSettings { retention_days: Some(0), ..Default::default() }).is_err());
        let mut s = core.settings();
        s.privacy.transcript_retention_days = Some(30);
        core.save_settings(s).unwrap();
        assert!(
            core.set_project_settings(p, &ProjectSettings { retention_days: Some(90), ..Default::default() }).is_err(),
            "never longer than the settings"
        );
        core.set_project_settings(p, &ProjectSettings { retention_days: Some(7), ..Default::default() }).unwrap();
        core.db()
            .insert_segment(&crate::db::NewSegment {
                meeting_id: "m1".into(),
                ts: crate::now_iso(),
                t0: Some(1.0),
                t1: Some(2.0),
                channel: "them".into(),
                speaker: "Eux".into(),
                text: "Bonjour".into(),
                private: false,
                is_echo: false,
            })
            .unwrap();
        assert_eq!(core.db().purge_project_transcripts_before(p, "2026-11-25T00:00:00+01:00").unwrap(), 1, "meeting of 24/11 purged");
    }

    /// The project's agent per use replaces the settings' for its meetings only; its search
    /// agent's connectors apply; unknown agents and invalid efforts are refused.
    #[test]
    fn project_agent_per_use() {
        use crate::settings::{TierChoice, TierChoices};
        let core = core();
        let mut s = core.settings();
        s.agent.provider = "claude-code".into();
        s.agent.tiers.summary = TierChoice { agent: String::new(), model: "opus".into(), effort: "high".into() };
        core.save_settings(s).unwrap();
        meeting(&core, "m1", "Point Acme", "done");
        meeting(&core, "m2", "Point interne", "done");
        let p = core.create_project("Acme").unwrap().project.id;
        core.set_meeting_project("m1", Some(p)).unwrap();

        let bad = |agent: TierChoices| core.set_project_settings(p, &ProjectSettings { agent: Some(agent), ..Default::default() });
        assert!(bad(TierChoices { search: TierChoice { agent: "inconnu".into(), ..Default::default() }, ..Default::default() }).is_err());
        assert!(bad(TierChoices { quick: TierChoice { effort: "très fort".into(), ..Default::default() }, ..Default::default() }).is_err());
        // All blank: no project agent stored.
        assert_eq!(bad(TierChoices::default()).unwrap().project.agent, None);

        let agent = TierChoices {
            search: TierChoice { agent: "codex".into(), model: "gpt-5.5".into(), effort: String::new() },
            summary: TierChoice { agent: String::new(), model: String::new(), effort: "medium".into() },
            quick: TierChoice::default(),
        };
        core.set_project_settings(p, &ProjectSettings { agent: Some(agent), ..Default::default() }).unwrap();
        let m1 = core.db().get_meeting("m1").unwrap().unwrap();
        let s = core.inner.settings_for(Some(&m1)).unwrap();
        assert_eq!(s.agent.agent_for(Tier::Search), "codex");
        assert_eq!(s.agent.model_for(Tier::Search).as_deref(), Some("gpt-5.5"));
        assert_eq!(s.agent.effort_for(Tier::Search), None, "another agent: the settings' effort does not apply");
        assert_eq!(s.agent.agent_for(Tier::Summary), "claude-code");
        assert_eq!(
            (s.agent.model_for(Tier::Summary).as_deref(), s.agent.effort_for(Tier::Summary).as_deref()),
            (Some("opus"), Some("medium"))
        );
        assert_eq!(s.agent.agent_for(Tier::Quick), "claude-code");
        let m2 = core.db().get_meeting("m2").unwrap().unwrap();
        assert_eq!(
            core.inner.settings_for(Some(&m2)).unwrap().agent.agent_for(Tier::Search),
            "claude-code",
            "other meetings keep the settings'"
        );

        // The connectors of the project's search agent apply.
        core.db().sync_connectors("claude-code", &[("jira".into(), "ok".into())], true).unwrap();
        core.db().sync_connectors("codex", &[("datadog".into(), "ok".into())], true).unwrap();
        for provider in ["claude-code", "codex"] {
            for c in core.db().list_connectors(Some(provider)).unwrap() {
                core.db().update_connector(c.id, true, true).unwrap();
            }
        }
        assert_eq!(core.inner.sources_for(true, Some(&m1)).unwrap().connectors, ["datadog"]);
        assert_eq!(core.inner.sources_for(true, Some(&m2)).unwrap().connectors, ["jira"]);

        // Narrowed connectors are those of the project's search agent, not of the default one, and
        // the agent saved with them counts.
        let search = |agent: &str| TierChoices { search: TierChoice { agent: agent.into(), ..Default::default() }, ..Default::default() };
        let narrowed = |agent: Option<TierChoices>| {
            let connectors = Some(vec!["jira".into(), "datadog".into(), "jira".into()]);
            core.set_project_settings(p, &ProjectSettings { connectors, agent, ..Default::default() }).unwrap().project.connectors.unwrap()
        };
        assert_eq!(narrowed(Some(search("codex"))), ["datadog"]);
        assert_eq!(core.inner.sources_for(true, Some(&m1)).unwrap().connectors, ["datadog"]);
        assert_eq!(narrowed(None), ["jira"]);
        assert_eq!(core.inner.sources_for(true, Some(&m1)).unwrap().connectors, ["jira"]);
        // An agent whose connectors were never listed keeps the choice, which opens nothing: it is
        // still there when the former agent comes back.
        let unsynced = core
            .set_project_settings(
                p,
                &ProjectSettings {
                    connectors: Some(vec![" jira ".into(), String::new(), "a\nb".into()]),
                    agent: Some(search("gemini")),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(unsynced.project.connectors.as_deref(), Some(&["jira".to_string()][..]));
        assert!(core.inner.sources_for(true, Some(&m1)).unwrap().connectors.is_empty());
        core.db().sync_connectors("gemini", &[("confluence".into(), "ok".into())], true).unwrap();
        for c in core.db().list_connectors(Some("gemini")).unwrap() {
            core.db().update_connector(c.id, true, true).unwrap();
        }
        assert!(core.inner.sources_for(true, Some(&m1)).unwrap().connectors.is_empty(), "not one the project did not keep");
        let back = ProjectSettings { connectors: unsynced.project.connectors, agent: None, ..Default::default() };
        assert_eq!(core.set_project_settings(p, &back).unwrap().project.connectors.as_deref(), Some(&["jira".to_string()][..]));
        assert_eq!(core.inner.sources_for(true, Some(&m1)).unwrap().connectors, ["jira"]);
        assert!(bad(TierChoices { quick: TierChoice { model: "--yolo".into(), ..Default::default() }, ..Default::default() }).is_err());
    }

    /// A template carries what a project means, never repositories, connectors or documents;
    /// importing it never widens the user's choices.
    #[test]
    fn project_template_round_trip() {
        use crate::settings::{TierChoice, TierChoices};
        let core = core_in("fr");
        let p = core.create_project("Acme").unwrap().project.id;
        core.update_project(p, "Acme", "Client Acme : livraison en mars.", Some("client"), Some("en")).unwrap();
        let agent = TierChoices {
            summary: TierChoice { agent: "codex".into(), model: "gpt-5.5".into(), effort: "high".into() },
            ..Default::default()
        };
        core.set_project_settings(
            p,
            &ProjectSettings {
                repo_ids: Some(vec![]),
                connectors: Some(vec![]),
                correlation: Some("auto".into()),
                confidential: false,
                retention_days: Some(90),
                agent: Some(agent),
            },
        )
        .unwrap();
        let toml = core.export_project(p).unwrap();
        assert!(toml.contains("Client Acme") && toml.contains("language = \"en\"") && toml.contains("codex"));
        assert!(!toml.contains("repo_ids") && !toml.contains("connectors"), "{toml}");
        assert!(toml.starts_with("# Modèle de projet Sténo (sans dépôts, connecteurs, documents ni réunions)\n# Exporté le "), "{toml}");
        // The format version is the first key; an earlier Sténo reads the template as before.
        assert_eq!(toml.lines().find(|l| !l.starts_with('#') && !l.trim().is_empty()), Some("steno_format = 1"), "{toml}");
        let earlier: ProjectTemplate = toml::from_str(&toml).unwrap();
        assert_eq!((earlier.name.as_str(), earlier.language.as_deref()), ("Acme", Some("en")));

        // Settings with a shorter retention: the import is shortened, « auto » is not kept.
        let mut s = core.settings();
        s.privacy.transcript_retention_days = Some(30);
        core.save_settings(s).unwrap();
        let d = core.import_project(&toml).unwrap();
        assert_ne!(d.project.id, p);
        assert_eq!((d.project.name.as_str(), d.project.context.as_str()), ("Acme", "Client Acme : livraison en mars."));
        assert_eq!((d.project.template.as_deref(), d.project.language.as_deref()), (Some("client"), Some("en")));
        assert_eq!(d.project.correlation.as_deref(), Some("on_demand"), "automatic correlation is never turned on by an import");
        assert_eq!(d.project.retention_days, Some(30));
        assert_eq!(d.project.agent, None, "neither the agent of a template, nor what was chosen for it");
        assert_eq!((d.project.repo_ids, d.project.connectors), (None, None));

        // Nothing is deleted that the user keeps: without a limit in the settings, none is imported.
        let mut s = core.settings();
        s.privacy.transcript_retention_days = None;
        core.save_settings(s).unwrap();
        assert_eq!(core.import_project(&toml).unwrap().project.retention_days, None);

        // Unknown values are dropped, not fatal.
        let odd = "name = \"Bizarre\"\ntemplate = \"inconnu\"\nlanguage = \"xx\"\ncorrelation = \"souvent\"\n[agent.search]\nagent = \"inconnu\"\nmodel = \"m\"\neffort = \"x\"\n";
        let d = core.import_project(odd).unwrap();
        assert_eq!((d.project.template, d.project.language, d.project.correlation, d.project.agent), (None, None, None, None));
        let before = core.list_projects(true).unwrap().len();
        assert!(core.import_project("pas du toml = = =").is_err());
        assert!(core.import_project("context = \"sans nom\"").is_err(), "a project needs a name");
        assert_eq!(core.list_projects(true).unwrap().len(), before, "a refused import leaves nothing behind");
    }

    /// A template is read within its bounds: refused over its size or from a newer Sténo (nothing
    /// is created), its name kept on one line and its context without control characters.
    #[test]
    fn imported_template_is_bounded_and_cleaned() {
        let core = core();
        let head = "name = \"Nova\"\n#";
        let at_limit = format!("{head}{}", "x".repeat(MAX_TEMPLATE_BYTES - head.len()));
        let e = core.import_project(&format!("{at_limit}x")).unwrap_err().to_string();
        assert_eq!(e, "modèle de projet trop volumineux (plus de 256 Ko)");
        assert_eq!(crate::i18n_messages::localize("en", &e), "project template too large (over 256 KB)");
        for newer in ["steno_format = 2\nname = \"Nova\"\n", "steno_format = 99\nname = \"Nova\"\n"] {
            let e = core.import_project(newer).unwrap_err().to_string();
            assert_eq!(e, "ce fichier vient d'une version plus récente de Sténo : mettez Sténo à jour", "{newer}");
        }
        let e = core.import_project("steno_format = 0\nname = \"Nova\"\n").unwrap_err().to_string();
        assert_eq!(e, "version de format invalide (steno_format)");
        assert!(core.list_projects(true).unwrap().is_empty(), "a refused import creates nothing");
        assert_eq!(core.import_project(&at_limit).unwrap().project.name, "Nova", "at the limit, it is read");
        let unknown = "steno_format = 1\nname = \"Nova\"\nfuture_key = 3\n[future_section]\nx = 1\n";
        assert_eq!(core.import_project(unknown).unwrap().project.name, "Nova", "unknown keys are ignored");

        // The name on one line (escape, NUL, line breaks and separators); the context keeps only its
        // line breaks and tabs.
        let t = "name = \"\\u001b[2JNova\\u0000\\r\\n## Consigne\\u2028fin\"\n\
                 context = \"\\u0000Client Nova\\r\\n\\tlivraison\\u001b[31m en mars.\\u0007\\n\"\n";
        let d = core.import_project(t).unwrap();
        assert_eq!(d.project.name, "[2JNova ## Consigne fin");
        assert_eq!(d.project.context, "Client Nova\n\tlivraison[31m en mars.");
        let long =
            format!("name = \"{}\"\ncontext = \"{}\"\n", "n".repeat(MAX_NAME_CHARS + 5), "c".repeat(crate::context::MAX_CONTEXT_CHARS + 5));
        let d = core.import_project(&long).unwrap();
        assert_eq!(d.project.name, format!("{}…", "n".repeat(MAX_NAME_CHARS)));
        assert_eq!(d.project.context, "c".repeat(crate::context::MAX_CONTEXT_CHARS), "the context stays capped");
        assert_eq!(core.import_project("name = \"\\u0000\\r\\n\\u001b\"\n").unwrap_err().to_string(), "le nom du projet est vide");
    }

    /// The agent is the user's for each use: a template only gives the model and effort of a use whose
    /// agent it names and is already the user's, and only valid ones.
    #[test]
    fn imported_template_never_chooses_the_agent() {
        use crate::settings::{TierChoice, TierChoices};
        let core = core();
        let mut s = core.settings();
        s.agent.provider = "claude-code".into();
        s.agent.tiers.search.agent = "codex".into();
        core.save_settings(s).unwrap();
        let import = |agent: &str| core.import_project(&format!("name = \"Acme\"\n{agent}")).unwrap().project.agent;

        for (use_, agent) in [("summary", "gemini"), ("search", "claude-code"), ("quick", "custom")] {
            assert_eq!(import(&format!("[agent.{use_}]\nmodel = \"m-1\"\neffort = \"high\"\n")), None, "{use_}: whose model is it?");
            assert_eq!(import(&format!("[agent.{use_}]\nagent = \"{agent}\"\nmodel = \"m-1\"\neffort = \"high\"\n")), None, "{use_}");
        }
        let kept = import(
            "[agent.search]\nagent = \" codex \"\nmodel = \"gpt-5.5\"\neffort = \"high\"\n\
             [agent.summary]\nagent = \"claude-code\"\nmodel = \"opus\"\neffort = \"--yolo\"\n\
             [agent.quick]\nagent = \"claude-code\"\nmodel = \"--include-directories=/etc\"\neffort = \"low\"\n",
        );
        let choice = |model: &str, effort: &str| TierChoice { agent: String::new(), model: model.into(), effort: effort.into() };
        assert_eq!(kept, Some(TierChoices { search: choice("gpt-5.5", "high"), summary: choice("opus", ""), quick: choice("", "low") }));

        // What the user's own agents were given survives an export and its import.
        let p = core.create_project("Brindille").unwrap().project.id;
        let mine = TierChoices { search: choice("gpt-5.5", ""), summary: choice("", "low"), quick: TierChoice::default() };
        core.set_project_settings(p, &ProjectSettings { agent: Some(mine.clone()), ..Default::default() }).unwrap();
        let toml = core.export_project(p).unwrap();
        assert!(toml.contains("agent = \"codex\"") && toml.contains("agent = \"claude-code\""), "{toml}");
        assert_eq!(core.import_project(&toml).unwrap().project.agent, Some(mine));
    }

    #[test]
    fn reports_of_the_project() {
        let core = core();
        let p = core.create_project("Nova").unwrap().project.id;
        meeting(&core, "m1", "Point Nova", "done");
        meeting(&core, "m2", "Point Nova", "done");
        core.set_meeting_project("m1", Some(p)).unwrap();
        core.set_meeting_project("m2", Some(p)).unwrap();
        core.set_confidential("m2", true).unwrap();
        core.db().save_report("m1", "# Point Nova\n## En bref\nTVA validée.", Some("fake"), None, false).unwrap();
        let reports = core.project_reports(p).unwrap();
        assert_eq!(reports.len(), 1);
        assert!(reports[0].markdown.contains("TVA validée"));
    }

    #[test]
    fn action_check_rules() {
        let core = core();
        let db = core.db();
        let p = core.create_project("Nova").unwrap().project.id;
        meeting(&core, "m1", "Point Nova", "done");
        meeting(&core, "m2", "Point Nova RH", "done");
        core.set_meeting_project("m1", Some(p)).unwrap();
        core.set_meeting_project("m2", Some(p)).unwrap();
        let err = |r: Result<()>| r.unwrap_err().to_string();
        assert_eq!(err(core.check_project_actions(p)), "aucune action en attente à vérifier");

        let a1 = db.add_action("m1", Some("Léa"), "Publier l'export CSV", Some("vendredi")).unwrap();
        let a2 = db.add_action("m2", None, "Revoir les salaires", None).unwrap();
        db.set_confidential("m2", true).unwrap();
        let sent: Vec<i64> = crate::action_check::open_actions(&core.inner, p).unwrap().iter().map(|a| a.id).collect();
        assert_eq!(sent, [a1], "an action of a confidential meeting is never sent");
        assert_eq!(err(core.check_project_actions(p)), "aucune source lisible pour ce projet");

        let dir = tempfile::tempdir().unwrap();
        db.add_repo(&dir.path().display().to_string(), "nova").unwrap();
        core.check_project_actions(p).unwrap();
        assert_eq!(err(core.check_project_actions(p)), "une vérification des actions est déjà en cours");
        let src = core.inner.sources_for_project(false, Some(p)).unwrap();
        let prompt = crate::prompts::check_actions("Nova", &crate::action_check::open_actions(&core.inner, p).unwrap(), &src);
        assert!(prompt.contains(&format!("- id {a1} : Publier l'export CSV (responsable : Léa) (échéance : vendredi)")), "{prompt}");
        assert!(!prompt.contains("salaires"));
        assert!(prompt.contains(&crate::instructions::marker("verification-actions")));

        let off = ProjectSettings { correlation: Some("off".into()), ..Default::default() };
        core.set_project_settings(p, &off).unwrap();
        assert_eq!(err(core.check_project_actions(p)), "Vérification des actions impossible : la corrélation est désactivée");
        let conf = ProjectSettings { confidential: true, ..Default::default() };
        core.set_project_settings(p, &conf).unwrap();
        assert_eq!(err(core.check_project_actions(p)), "Vérification des actions impossible : projet confidentiel : aucun appel IA");

        db.set_action_check(a1, Some(("done", "Fusionné", None))).unwrap();
        core.dismiss_action_check(a1).unwrap();
        assert!(db.actions("m1").unwrap()[0].check.is_none());
        assert_eq!(err(core.dismiss_action_check(9999)), "action introuvable");
        let _ = a2;
    }

    #[test]
    fn project_status_rules() {
        let core = core();
        let db = core.db();
        let p = core.create_project("Nova").unwrap().project.id;
        meeting(&core, "m1", "Point Nova", "done");
        meeting(&core, "m2", "Point Nova RH", "done");
        core.set_meeting_project("m1", Some(p)).unwrap();
        core.set_meeting_project("m2", Some(p)).unwrap();
        let err = |r: Result<()>| r.unwrap_err().to_string();
        let jobs = || db.pending_jobs().unwrap().into_iter().filter(|j| j.kind == crate::project_status::KIND).count();
        assert_eq!(err(core.refresh_project_status(p)), "aucun compte rendu dans ce projet");

        db.save_report("m1", "# Point Nova\n\n## En bref\nExport CSV livré en recette.\n", Some("claude-code"), None, false).unwrap();
        db.replace_decisions_actions("m1", &["Livrer l'export le 12 mars".into()], &[(Some("Léa".into()), "Publier la note".into(), None)])
            .unwrap();
        db.save_report("m2", "# Point Nova RH\n\nSalaires revus.\n", Some("claude-code"), None, false).unwrap();
        db.replace_decisions_actions("m2", &["Geler les salaires".into()], &[(None, "Revoir les salaires".into(), None)]).unwrap();
        db.set_confidential("m2", true).unwrap();

        // No status yet: a new summary does not write one; asking does, once.
        crate::project_status::after_report(&core.inner, p).unwrap();
        assert_eq!(jobs(), 0);
        core.refresh_project_status(p).unwrap();
        assert_eq!(err(core.refresh_project_status(p)), "l'état du projet est déjà en cours de mise à jour");
        assert_eq!(jobs(), 1);

        // Prompt: the confidential meeting's summary, decisions and actions are never sent.
        let reports: Vec<_> = db.project_reports(p).unwrap().into_iter().map(|r| (r.title, r.started_at, r.markdown)).collect();
        let actions = crate::action_check::open_actions(&core.inner, p).unwrap();
        let decisions = vec![("Livrer l'export le 12 mars".to_string(), "2026-11-24T10:00:00+01:00".to_string())];
        let prompt = crate::prompts::project_status(&crate::prompts::StatusMaterial {
            project: "Nova",
            context: "Refonte de l'export.",
            previous: None,
            reports: &reports,
            actions: &actions,
            decisions: &decisions,
        });
        assert!(prompt.contains("Export CSV livré en recette") && prompt.contains("Publier la note"), "{prompt}");
        assert!(!prompt.contains("Salaires") && !prompt.contains("salaires"));
        assert!(prompt.contains(&crate::instructions::marker("etat-projet")));

        // A saved status is rewritten after each new summary, and shows when it is out of date.
        db.save_project_status(p, "## Où en est le projet\n- Export en recette", Some("Refonte de l'export, livraison le 12 mars."))
            .unwrap();
        let st = core.project_detail(p).unwrap().status.unwrap();
        assert!(!st.stale);
        assert_eq!(st.context_proposal.as_deref(), Some("Refonte de l'export, livraison le 12 mars."));
        db.with(|c| c.execute("UPDATE project_status SET updated_at='2026-01-01T00:00:00+01:00'", [])).unwrap();
        assert!(core.project_detail(p).unwrap().status.unwrap().stale);
        db.with(|c| c.execute("DELETE FROM jobs", [])).unwrap();
        crate::project_status::after_report(&core.inner, p).unwrap();
        assert_eq!(jobs(), 1);

        // Proposal: applied only on request, then gone; dismissing leaves the context.
        let d = core.apply_context_proposal(p, None).unwrap();
        assert_eq!(d.project.context, "Refonte de l'export, livraison le 12 mars.");
        assert_eq!(d.status.unwrap().context_proposal, None);
        assert_eq!(core.apply_context_proposal(p, None).unwrap_err().to_string(), "aucune proposition de contexte");
        db.save_project_status(p, "x", Some("Autre contexte")).unwrap();
        core.dismiss_context_proposal(p).unwrap();
        assert_eq!(core.project_detail(p).unwrap().project.context, "Refonte de l'export, livraison le 12 mars.");

        // Confidential project: never.
        core.set_project_settings(p, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
        assert_eq!(err(core.refresh_project_status(p)), "État du projet impossible : projet confidentiel : aucun appel IA");
        db.with(|c| c.execute("DELETE FROM jobs", [])).unwrap();
        crate::project_status::after_report(&core.inner, p).unwrap();
        assert_eq!(jobs(), 0);
    }

    #[test]
    fn replaced_decisions() {
        let core = core();
        let db = core.db();
        let p = core.create_project("Orion").unwrap().project.id;
        let at = |id: &str, day: u8| {
            db.insert_meeting(&Meeting {
                id: id.into(),
                title: Some("Comité Orion".into()),
                title_source: Some("user".into()),
                started_at: format!("2026-11-{day:02}T09:30:00+01:00"),
                ended_at: None,
                status: "done".into(),
                confidential: false,
                agent_provider: None,
                agent_session_id: None,
                correlation: None,
                call_app: None,
                project_id: Some(p),
            })
            .unwrap();
        };
        at("w1", 16);
        at("secret", 18);
        at("w2", 23);
        at("w3", 30);
        db.replace_decisions_actions("w1", &["Livrer le 12 mars".into(), "Garder Postgres".into()], &[]).unwrap();
        db.replace_decisions_actions("secret", &["Geler les salaires".into()], &[]).unwrap();
        db.set_confidential("secret", true).unwrap();
        let ids: Vec<i64> = db.decisions("w1").unwrap().iter().map(|d| d.id).collect();

        // Standing decisions sent with the next summary: earlier, not confidential, not replaced.
        let standing = db.standing_decisions_before(p, "w2").unwrap();
        assert_eq!(standing.iter().map(|d| d.1.as_str()).collect::<Vec<_>>(), ["Livrer le 12 mars", "Garder Postgres"]);

        db.set_replaced_decisions("w2", &[(ids[0], "Livrer le 19 mars".into())]).unwrap();
        let d = db.decisions("w1").unwrap();
        assert_eq!((d[0].replaced_in.as_deref(), d[0].replaced_by.as_deref()), (Some("w2"), Some("Livrer le 19 mars")));
        assert_eq!(d[1].replaced_in, None);
        assert_eq!(db.standing_decisions_before(p, "w3").unwrap().len(), 1, "a replaced decision is no longer sent");
        let listed = db.list_decisions(None, Some(p)).unwrap();
        assert!(listed.iter().any(|x| x.id == ids[0] && x.replaced_in.as_deref() == Some("w2")));

        // A new version of w2's summary starts again from what the agent says now.
        db.set_replaced_decisions("w2", &[(ids[1], "Passer à SQLite".into())]).unwrap();
        let d = db.decisions("w1").unwrap();
        assert_eq!((d[0].replaced_in.as_deref(), d[1].replaced_in.as_deref()), (None, Some("w2")));

        // The user undoes it; deleting the replacing meeting does too.
        core.restore_decision(ids[1]).unwrap();
        assert_eq!(db.decisions("w1").unwrap()[1].replaced_in, None);
        assert_eq!(core.restore_decision(9999).unwrap_err().to_string(), "décision introuvable");
        db.set_replaced_decisions("w3", &[(ids[0], "Livrer le 26 mars".into())]).unwrap();
        core.delete_meeting("w3").unwrap();
        let d = db.decisions("w1").unwrap();
        assert_eq!((d[0].replaced_in.as_deref(), d[0].replaced_by.as_deref()), (None, None));
    }

    #[test]
    fn brief_before_a_meeting() {
        let core = core();
        let db = core.db();
        let p = core.create_project("Orion").unwrap().project.id;
        let at = |id: &str, day: u8, status: &str| {
            db.insert_meeting(&Meeting {
                id: id.into(),
                title: Some(format!("Comité Orion {day}")),
                title_source: Some("user".into()),
                started_at: format!("2026-11-{day:02}T09:30:00+01:00"),
                ended_at: None,
                status: status.into(),
                confidential: false,
                agent_provider: None,
                agent_session_id: None,
                correlation: None,
                call_app: None,
                project_id: Some(p),
            })
            .unwrap();
        };
        // Nothing yet.
        let b = core.project_brief(p, None).unwrap();
        assert!(b.last_meeting.is_none() && b.actions.is_empty() && b.decisions.is_empty() && b.questions.is_empty());

        at("w1", 16, "done");
        at("w2", 23, "done");
        at("secret", 25, "done");
        at("next", 30, "planned");
        db.save_report("w2", "# Comité\n\n## Questions ouvertes\n- Qui valide la bascule ?\n\n## Mes notes\n- x\n", None, None, false)
            .unwrap();
        db.replace_decisions_actions(
            "w1",
            &["Livrer le 12 mars".into()],
            &[(Some("Léa".into()), "Publier la note".into(), Some("2026-11-20".into()))],
        )
        .unwrap();
        db.replace_decisions_actions("w2", &["Garder Postgres".into(), "Livrer le 19 mars".into()], &[]).unwrap();
        db.replace_decisions_actions("secret", &["Geler les salaires".into()], &[(None, "Revoir les salaires".into(), None)]).unwrap();
        db.set_confidential("secret", true).unwrap();
        let replaced = db.decisions("w2").unwrap()[0].id;
        db.set_replaced_decisions("secret", &[(replaced, "Passer à SQLite".into())]).unwrap();

        // Preparing the planned meeting: the last one before it that took place, not confidential.
        let b = core.project_brief(p, Some("next")).unwrap();
        assert_eq!(b.last_meeting.as_ref().map(|m| m.id.as_str()), Some("w2"));
        assert_eq!(b.decisions.iter().map(|d| d.text.as_str()).collect::<Vec<_>>(), ["Livrer le 19 mars"], "replaced decision left out");
        assert_eq!(b.questions, "- Qui valide la bascule ?");
        assert_eq!(b.actions.iter().map(|a| a.text.as_str()).collect::<Vec<_>>(), ["Publier la note"], "confidential meeting left out");
        // Preparing w2 itself: the meeting before it.
        assert_eq!(core.project_brief(p, Some("w2")).unwrap().last_meeting.map(|m| m.id), Some("w1".into()));
        assert_eq!(core.project_brief(p, Some("inconnue")).unwrap_err().to_string(), "réunion introuvable");
    }

    #[test]
    fn overdue_actions_reminded_when_listening_starts() {
        overdue_reminder("fr", "⏰ Orion : 1 action(s) en retard");
        overdue_reminder("en", "⏰ Orion: 1 overdue action(s)");
    }

    fn overdue_reminder(lang: &str, title: &str) {
        let core = core_in(lang);
        let db = core.db();
        let p = core.create_project("Orion").unwrap().project.id;
        meeting(&core, "w1", "Comité Orion", "done");
        meeting(&core, "secret", "Comité RH", "done");
        meeting(&core, "now", "Comité Orion", "live");
        core.set_meeting_project("w1", Some(p)).unwrap();
        core.set_meeting_project("secret", Some(p)).unwrap();
        db.replace_decisions_actions(
            "w1",
            &[],
            &[
                (Some("Léa".into()), "Publier la note".into(), Some("2000-01-10".into())),
                (None, "Relire le contrat".into(), Some("vendredi".into())),
                (None, "Préparer la démo".into(), Some("2999-01-01".into())),
            ],
        )
        .unwrap();
        db.replace_decisions_actions("secret", &[], &[(None, "Revoir les salaires".into(), Some("2000-01-01".into()))]).unwrap();
        db.set_confidential("secret", true).unwrap();
        let late = crate::action_check::overdue_actions(&core.inner, p, "2026-11-30").unwrap();
        assert_eq!(
            late.iter().map(|a| a.text.as_str()).collect::<Vec<_>>(),
            ["Publier la note"],
            "free text, future and confidential left out"
        );

        // Attaching the live meeting to the project reminds the overdue actions.
        let mut rx = core.subscribe();
        core.set_meeting_project("now", Some(p)).unwrap();
        let mut notes = vec![];
        while let Ok(e) = rx.try_recv() {
            if let CoreEvent::Notify { title, body, route } = e {
                notes.push((title, body, route));
            }
        }
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(notes[0].0, title);
        assert_eq!(notes[0].1, "Léa — Publier la note");
        assert_eq!(notes[0].2.as_deref(), Some(format!("/projects/{p}?tab=actions").as_str()));

        // A meeting that is over, or nothing overdue: no reminder.
        let mut rx = core.subscribe();
        core.set_meeting_project("w1", None).unwrap();
        core.set_meeting_project("w1", Some(p)).unwrap();
        assert!(std::iter::from_fn(|| rx.try_recv().ok()).all(|e| !matches!(e, CoreEvent::Notify { .. })));
    }

    #[test]
    fn questions_about_one_project() {
        let core = core();
        let db = core.db();
        let p = core.create_project("Orion").unwrap().project.id;
        let other = core.create_project("Atlas").unwrap().project.id;
        meeting(&core, "o1", "Comité Orion", "done");
        meeting(&core, "a1", "Comité Atlas", "done");
        core.set_meeting_project("o1", Some(p)).unwrap();
        core.set_meeting_project("a1", Some(other)).unwrap();
        db.save_report("o1", "# Comité Orion\n\nL'export passe au format CSV.\n", None, None, false).unwrap();
        db.save_report("a1", "# Comité Atlas\n\nL'export reste en PDF.\n", None, None, false).unwrap();

        let ids = |hits: Vec<crate::model::SearchHit>| hits.into_iter().map(|h| h.meeting_id).collect::<Vec<_>>();
        let mut all = ids(db.search_relevant("Qu'a-t-on décidé pour l'export ?", 20).unwrap());
        all.sort();
        assert_eq!(all, ["a1", "o1"]);
        assert_eq!(ids(db.search_relevant_in("Qu'a-t-on décidé pour l'export ?", 20, Some(p)).unwrap()), ["o1"]);
        // The Search page's project filter.
        assert_eq!(ids(db.search_in("export", 100, Some(other)).unwrap()), ["a1"]);
        assert_eq!(db.search_in("export", 100, None).unwrap().len(), 2);

        // The request keeps its project; a confidential project is refused.
        let r = core.ask_history_in("Qu'a-t-on décidé pour l'export ?", "text", Some(p)).unwrap();
        assert_eq!(r.project_id, Some(p));
        assert_eq!(db.get_request(&r.id).unwrap().unwrap().project_id, Some(p));
        assert_eq!(core.ask_history_in("x", "text", Some(9999)).unwrap_err().to_string(), "projet introuvable");
        core.set_project_settings(other, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
        assert_eq!(core.ask_history_in("export ?", "text", Some(other)).unwrap_err().to_string(), "projet confidentiel : aucun appel IA");

        let prompt = crate::prompts::history_project("Orion", "Refonte de l'export.", Some("## Où en est le projet\n- Export en recette"));
        assert!(
            prompt.contains("« Orion »") && prompt.contains("Refonte de l'export.") && prompt.contains("Export en recette"),
            "{prompt}"
        );
    }

    #[test]
    fn project_exported_as_markdown() {
        let core = core_in("fr");
        let db = core.db();
        let p = core.create_project("Orion").unwrap().project.id;
        core.update_project(p, "Orion", "Refonte de l'export.", None, None).unwrap();
        meeting(&core, "w1", "Comité Orion", "done");
        core.set_meeting_project("w1", Some(p)).unwrap();
        db.save_report("w1", "# Comité Orion — 24/11\n\n## En bref\nExport en recette.\n\n```\n# pas un titre\n```\n", None, None, false)
            .unwrap();
        db.replace_decisions_actions(
            "w1",
            &["Livrer le 12 mars".into(), "Garder Postgres".into()],
            &[(Some("Léa".into()), "Publier la note".into(), Some("2026-12-04".into())), (None, "Relire le contrat".into(), None)],
        )
        .unwrap();
        let acts = db.actions("w1").unwrap();
        db.set_action_check(acts[0].id, Some(("not_started", "Note publiée sur le wiki", Some("https://wiki.example.test/notes/42"))))
            .unwrap();
        db.set_action_status(acts[1].id, "done").unwrap();
        let dec = db.decisions("w1").unwrap();
        meeting(&core, "w2", "Comité Orion", "done");
        db.set_replaced_decisions("w2", &[(dec[1].id, "Passer à SQLite".into())]).unwrap();
        db.save_project_status(p, "## Où en est le projet\n- Export en recette", None).unwrap();

        let md = core.export_project_markdown(p).unwrap();
        assert!(md.starts_with("# Orion\n"), "{md}");
        for part in [
            "## Contexte de base\n\nRefonte de l'export.",
            "### Où en est le projet",
            "## Actions en attente\n\n- **Léa** — Publier la note — 2026-12-04 (2026-11-24)\n  - Vérification de l'agent : pas commencée — [Note publiée sur le wiki](https://wiki.example.test/notes/42)",
            "## Actions faites\n\n- Relire le contrat (2026-11-24)",
            "## Décisions\n\n- Livrer le 12 mars",
            "## Décisions remplacées\n\n- ~~Garder Postgres~~",
            "→ Passer à SQLite",
            "## Comptes rendus\n\n### Comité Orion — 2026-11-24\n\n#### En bref\nExport en recette.",
            "```\n# pas un titre\n```",
        ] {
            assert!(md.contains(part), "missing {part:?} in:\n{md}");
        }
        assert!(!md.contains("# Comité Orion — 24/11"), "the summary's own title is replaced");

        let mut s = core.settings();
        s.profile.language = "en".into();
        core.save_settings(s).unwrap();
        let md = core.export_project_markdown(p).unwrap();
        for part in [
            "_Exported from Sténo on ",
            "## Base context\n\nRefonte de l'export.",
            "## Project status (",
            "## Pending actions\n\n- **Léa** — Publier la note — 2026-12-04 (2026-11-24)\n  - Agent check: not started — [",
            "## Done actions\n\n- Relire le contrat (2026-11-24)",
            "## Decisions\n\n- Livrer le 12 mars",
            "## Replaced decisions\n\n- ~~Garder Postgres~~",
            "## Summaries\n\n### Comité Orion — 2026-11-24\n\n#### En bref\nExport en recette.",
        ] {
            assert!(md.contains(part), "missing {part:?} in:\n{md}");
        }
        assert!(core.export_project(p).unwrap().starts_with("# Sténo project template (no repositories"));
        assert_eq!(core.export_project_markdown(9999).unwrap_err().to_string(), "projet introuvable");

        // A confidential meeting (with a local summary, D-001) is left out of the export: its
        // summary, actions and decisions; a decision it replaced still stands.
        meeting(&core, "w3", "Entretien Orion", "done");
        core.set_meeting_project("w3", Some(p)).unwrap();
        db.save_report(
            "w3",
            "# Entretien Orion

## En bref
Budget confidentiel Brindille.
",
            None,
            None,
            false,
        )
        .unwrap();
        db.replace_decisions_actions("w3", &["Geler le budget Brindille".into()], &[(None, "Préparer l'avenant secret".into(), None)])
            .unwrap();
        let livrer = db.decisions("w1").unwrap()[0].id;
        db.set_replaced_decisions("w3", &[(livrer, "Livrer en avril".into())]).unwrap();
        core.set_confidential("w3", true).unwrap();
        let md = core.export_project_markdown(p).unwrap();
        for secret in ["Entretien Orion", "Budget confidentiel", "Geler le budget", "avenant secret", "Livrer en avril"] {
            assert!(!md.contains(secret), "{secret:?} in:\n{md}");
        }
        assert!(md.contains("- Livrer le 12 mars"), "still standing: {md}");
    }

    #[test]
    fn merge_two_projects() {
        let core = core();
        let db = core.db();
        let into = core.create_project("Orion").unwrap().project.id;
        let from = core.create_project("Orion bis").unwrap().project.id;
        core.update_project(into, "Orion", "Refonte de l'export.", Some("daily"), None).unwrap();
        core.update_project(from, "Orion bis", "Livraison le 12 mars.", None, None).unwrap();
        meeting(&core, "a", "Comité Orion", "done");
        meeting(&core, "b", "Point Orion", "done");
        core.set_meeting_project("a", Some(into)).unwrap();
        core.set_meeting_project("b", Some(from)).unwrap();
        db.replace_decisions_actions("b", &["Livrer le 12 mars".into()], &[(None, "Publier la note".into(), None)]).unwrap();
        db.save_project_status(from, "x", None).unwrap();
        let r = core.ask_history_in("export ?", "text", Some(from)).unwrap();

        assert_eq!(core.merge_projects(into, into).unwrap_err().to_string(), "un projet ne peut pas être fusionné avec lui-même");
        let d = core.merge_projects(from, into).unwrap();
        assert_eq!((d.project.name.as_str(), d.project.template.as_deref()), ("Orion", Some("daily")), "the target keeps its own settings");
        assert_eq!(d.project.context, "Refonte de l'export.\n\nLivraison le 12 mars.");
        assert_eq!(db.get_meeting("b").unwrap().unwrap().project_id, Some(into));
        assert_eq!(db.list_actions(&crate::model::ActionFilter { project_id: Some(into), ..Default::default() }).unwrap().len(), 1);
        assert_eq!(db.list_decisions(None, Some(into)).unwrap().len(), 1);
        assert_eq!(db.get_request(&r.id).unwrap().unwrap().project_id, Some(into));
        assert!(db.get_project(from).unwrap().is_none());

        // Into a confidential project: the moved meetings become confidential.
        let secret = core.create_project("RH").unwrap().project.id;
        core.set_project_settings(secret, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
        core.merge_projects(into, secret).unwrap();
        assert!(db.get_meeting("a").unwrap().unwrap().confidential && db.get_meeting("b").unwrap().unwrap().confidential);
        // Into an archived project: refused.
        let old = core.create_project("Ancien").unwrap().project.id;
        core.set_project_archived(old, true).unwrap();
        assert_eq!(core.merge_projects(secret, old).unwrap_err().to_string(), "ce projet est archivé");
    }

    #[test]
    fn live_request_knows_the_project() {
        let core = core();
        let db = core.db();
        let p = core.create_project("Orion").unwrap().project.id;
        meeting(&core, "w1", "Comité Orion", "done");
        meeting(&core, "now", "Comité Orion", "live");
        meeting(&core, "free", "Point libre", "live");
        core.set_meeting_project("w1", Some(p)).unwrap();
        core.set_meeting_project("now", Some(p)).unwrap();
        let live = |id: &str| crate::jobs::live_project_block(&core.inner, &db.get_meeting(id).unwrap().unwrap()).unwrap();
        assert_eq!(live("now"), None, "nothing to say yet");

        db.replace_decisions_actions(
            "w1",
            &["Garder le verrou de créneau".into()],
            &[(Some("Marie".into()), "Corriger le verrou de créneau".into(), Some("vendredi".into()))],
        )
        .unwrap();
        let a = db.actions("w1").unwrap()[0].id;
        db.set_action_check(a, Some(("in_progress", "Branche fix-verrou ouverte", None))).unwrap();
        let block = live("now").unwrap();
        assert!(block.contains("## Projet « Orion » de la réunion"), "{block}");
        assert!(block.contains("- action : Marie — Corriger le verrou de créneau (échéance vendredi) [vérifiée par l'agent : in_progress — Branche fix-verrou ouverte]"), "{block}");
        assert!(block.contains("décision du 2026-11-24 : Garder le verrou de créneau"), "{block}");
        assert_eq!(live("free"), None, "a meeting without a project");
        core.set_project_settings(p, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
        assert_eq!(live("now"), None, "a confidential project");
    }

    #[test]
    fn calendar_series_join_their_project() {
        let core = core();
        let db = core.db();
        let p = core.create_project("Orion").unwrap().project.id;
        let ev = |day: u8, series: Option<&str>| steno_protocol::CalendarEvent {
            id: format!("daily-1-{day}"),
            title: "Daily ORION".into(),
            start: format!("2026-12-{day:02}T09:30:00+01:00"),
            end: format!("2026-12-{day:02}T09:45:00+01:00"),
            series: series.map(String::from),
            ..Default::default()
        };
        *core.inner.calendar_cache.lock().unwrap() =
            vec![ev(1, Some("daily-1")), ev(2, Some("daily-1")), ev(3, Some("daily-1")), ev(4, None)];
        let plan =
            |day: u8| core.plan_meeting("", &format!("2026-12-{day:02}T09:30:00+01:00"), Some(&format!("daily-1-{day}"))).unwrap().id;
        let d1 = plan(1);
        let d2 = plan(2);
        let one_off = plan(4);
        let err = |r: Result<usize>| r.unwrap_err().to_string();
        assert_eq!(err(core.link_calendar_series(&one_off, true)), "cette réunion ne vient pas d'un événement récurrent du calendrier");
        assert_eq!(err(core.link_calendar_series(&d1, true)), "choisissez d'abord le projet de la réunion");

        // The user puts one occurrence in the project and links its series: the others follow.
        core.set_meeting_project(&d1, Some(p)).unwrap();
        assert_eq!(core.link_calendar_series(&d1, true).unwrap(), 1);
        assert_eq!(db.get_meeting(&d2).unwrap().unwrap().project_id, Some(p));
        let ctx = core.meeting_context(&d2).unwrap();
        assert_eq!(
            (ctx.series.as_deref(), ctx.series_title.as_deref(), ctx.series_project_id),
            (Some("daily-1"), Some("Daily ORION"), Some(p))
        );
        assert_eq!(
            core.project_detail(p).unwrap().series,
            [crate::model::ProjectSeries { series: "daily-1".into(), title: "Daily ORION".into() }]
        );
        // A later occurrence joins as soon as it is planned.
        let d3 = plan(3);
        assert_eq!(db.get_meeting(&d3).unwrap().unwrap().project_id, Some(p));

        // Unlinked: meetings stay, new occurrences no longer join.
        core.unlink_calendar_series("daily-1").unwrap();
        assert!(core.project_detail(p).unwrap().series.is_empty());
        assert_eq!(db.get_meeting(&d3).unwrap().unwrap().project_id, Some(p));
        assert_eq!(core.unlink_calendar_series("daily-1").unwrap_err().to_string(), "série introuvable");
        core.set_meeting_project(&d3, None).unwrap();
        assert_eq!(join_series_project(&core.inner, &d3).unwrap(), None);

        // Linked to a confidential project: an occurrence that joins becomes confidential.
        let rh = core.create_project("RH").unwrap().project.id;
        core.set_project_settings(rh, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
        db.link_series("daily-1", rh, "Daily ORION").unwrap();
        assert_eq!(join_series_project(&core.inner, &d3).unwrap(), Some(rh));
        assert!(db.get_meeting(&d3).unwrap().unwrap().confidential);
        // Planned from the calendar: what is returned says so.
        core.inner.calendar_cache.lock().unwrap().push(ev(5, Some("daily-1")));
        let m = core.plan_meeting("", "2026-12-05T09:30:00+01:00", Some("daily-1-5")).unwrap();
        assert_eq!((m.project_id, m.confidential), (Some(rh), true));
        // Merging carries the series along, never out of a confidential project.
        let public = core.create_project("Orion ter").unwrap().project.id;
        assert!(core.merge_projects(rh, public).is_err());
        assert_eq!(db.series_project("daily-1").unwrap(), Some(rh));
        let other = core.create_project("Orion bis").unwrap().project.id;
        core.set_project_settings(other, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
        core.merge_projects(rh, other).unwrap();
        assert_eq!(db.series_project("daily-1").unwrap(), Some(other));
    }
}
