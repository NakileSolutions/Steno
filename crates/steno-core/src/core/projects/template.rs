//! Project template: export and import as TOML, and the template of a `.steno` project file.

use super::{Core, clean_name};
use crate::events::CoreEvent;
use crate::model::{CorrelationMode, ProjectDetail, ProjectSettings, ProjectTemplate, Tier};
use anyhow::{Context, Result};

/// Project template read at most (bytes of TOML, `import_project`), checked before it is parsed: a
/// template whose base context is at its limit (`MAX_CONTEXT_CHARS`, 60,000 characters) fits,
/// whatever its script.
pub(super) const MAX_TEMPLATE_BYTES: usize = 256 * 1024;
/// Format version of the project template this Sténo writes and reads (`steno_format`, see
/// `inbound::version::TOML_KEY`).
const TEMPLATE_FORMAT: u32 = 1;

/// A project as an imported template makes it, once narrowed ([`Core::narrowed_project`]).
#[derive(Debug)]
pub(in crate::core) struct NarrowedProject {
    name: String,
    context: String,
    template: Option<String>,
    language: Option<String>,
    settings: ProjectSettings,
}

impl NarrowedProject {
    /// The project to insert.
    pub(in crate::core) fn new_project(&self) -> crate::db::NewProject<'_> {
        crate::db::NewProject {
            name: &self.name,
            context: &self.context,
            template: self.template.as_deref(),
            language: self.language.as_deref(),
            settings: &self.settings,
        }
    }
}

impl Core {
    /// The project's template: name, base context text, format, language, correlation,
    /// confidentiality, retention and agent per use. Repositories, connectors, documents, meetings
    /// and dates stay on this computer.
    pub(in crate::core) fn project_template(&self, id: i64) -> Result<ProjectTemplate> {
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
        Ok(ProjectTemplate {
            name: p.name,
            context: p.context,
            template: p.template,
            language: p.language,
            correlation: p.correlation.map(|m| m.to_string()),
            confidential: p.confidential,
            retention_days: p.retention_days,
            agent,
        })
    }

    /// Project template as TOML: name, base context text, format, language, correlation,
    /// confidentiality, retention and agent per use. Repositories, connectors, documents,
    /// meetings and dates stay on this computer.
    pub fn export_project(&self, id: i64) -> Result<String> {
        let t = self.project_template(id)?;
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

    /// Creates a project from a template. As for team settings, an import never widens what the
    /// user chose: the agents stay the user's (a model and effort are only kept for a use whose
    /// agent the template names and is the user's), automatic correlation becomes
    /// « on demand », a retention only applies within the settings' own (none without one: nothing
    /// is deleted that the user keeps), and unknown formats and languages, or invalid models and
    /// efforts, are dropped instead of failing.
    ///
    /// The text is refused over 256 KB before it is parsed, and when its format
    /// version (`steno_format`, version 1 when absent) is newer than this Sténo's. Unknown keys are
    /// ignored.
    pub fn import_project(&self, input: &str) -> Result<ProjectDetail> {
        crate::inbound::bytes::check_size(input.as_bytes(), MAX_TEMPLATE_BYTES as u64)
            .map_err(|_too_large| anyhow::anyhow!("modèle de projet trop volumineux (plus de {} Ko)", MAX_TEMPLATE_BYTES / 1024))?;
        let mut table: toml::Table = toml::from_str(input).context("TOML invalide")?;
        crate::inbound::version::take_toml_version(&mut table, TEMPLATE_FORMAT)?;
        let t: ProjectTemplate = toml::Value::Table(table).try_into().context("TOML invalide")?;
        let project = self.narrowed_project(t)?;
        let id = self.inner.db.insert_project_with(&project.new_project())?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        self.project_detail(id)
    }

    /// The project a template from outside makes (`import_project`, a `.steno` project file). It
    /// never widens what the user chose: the agents stay the user's (a model and effort are only
    /// kept for a use whose agent the template names and is the user's), automatic correlation
    /// becomes « on demand », a retention only applies within the settings' own (none without one:
    /// nothing is deleted that the user keeps), and unknown formats and languages, or invalid models
    /// and efforts, are dropped instead of failing. The name is kept on one line, the base context
    /// without control characters other than line breaks and tabs.
    ///
    /// # Errors
    ///
    /// Fails for a name left empty once cleaned.
    pub(in crate::core) fn narrowed_project(&self, t: ProjectTemplate) -> Result<NarrowedProject> {
        let s = self.settings();
        let name = clean_name(&t.name)?;
        let context = crate::inbound::text::block(&t.context, usize::MAX);
        let (context, _) = crate::context::cap(&context, crate::context::MAX_CONTEXT_CHARS);
        let template = t.template.filter(|id| crate::report::template(&s, id).is_some());
        let language = t.language.filter(|l| crate::settings::FINAL_LANGUAGES.contains(&l.as_str()));
        let correlation = t.correlation.as_deref().and_then(CorrelationMode::parse).map(|mode| match mode {
            CorrelationMode::Auto | CorrelationMode::OnDemand => CorrelationMode::OnDemand,
            CorrelationMode::Off => CorrelationMode::Off,
        });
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
        Ok(NarrowedProject { name, context, template, language, settings })
    }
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
