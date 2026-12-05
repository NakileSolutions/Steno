//! Settings of a project, which narrow the global ones.

use super::{Core, MAX_NAME_CHARS};
use crate::events::CoreEvent;
use crate::model::{ProjectDetail, ProjectSettings, Tier};
use crate::settings::{TierChoices, valid_effort, valid_model_id};
use anyhow::{Result, bail};

impl Core {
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
    pub(super) fn checked_project_settings(&self, settings: &ProjectSettings) -> Result<ProjectSettings> {
        let mut s = settings.clone();
        let global = self.settings();
        s.agent = checked_agent(s.agent, &global.agent.custom_command)?;
        if let Some(ids) = &mut s.repo_ids {
            let known: Vec<i64> = self.inner.db.list_repos()?.into_iter().map(|r| r.id).collect();
            keep_known_repos(ids, &known);
        }
        if let Some(names) = &mut s.connectors {
            // Those of the search agent these settings lead to, as when the project's runs start.
            let provider = self.inner.settings_with_agent(s.agent.clone()).agent.agent_for(Tier::Search);
            let known: Vec<String> = self.inner.db.list_connectors(Some(&provider))?.into_iter().map(|c| c.name).collect();
            keep_known_connectors(names, &known);
        }
        check_retention(s.retention_days, global.privacy.transcript_retention_days)?;
        Ok(s)
    }
}

/// Agent choices trimmed; `None` when they choose nothing.
fn checked_agent(agent: Option<TierChoices>, custom_command: &str) -> Result<Option<TierChoices>> {
    let Some(mut agent) = agent else { return Ok(None) };
    if [&agent.search, &agent.quick].iter().any(|c| c.agent.trim() == crate::local_model::AGENT_ID) {
        bail!("l'IA locale ne rédige que les comptes rendus : choisissez un autre agent pour les questions et les recherches");
    }
    for c in [&mut agent.search, &mut agent.summary, &mut agent.quick] {
        c.agent = c.agent.trim().to_string();
        c.model = c.model.trim().to_string();
        c.effort = c.effort.trim().to_string();
        if !c.agent.is_empty() && crate::agents::adapter_for(&c.agent, custom_command).is_none() {
            bail!("agent inconnu : {}", c.agent);
        }
        if !c.model.is_empty() && !valid_model_id(&c.model) {
            bail!("modèle invalide : {}", crate::prompts::sanitize_inline(&c.model, 60));
        }
        if !c.effort.is_empty() && !valid_effort(&c.effort) {
            bail!("niveau de réflexion invalide : {}", c.effort);
        }
    }
    Ok((agent != TierChoices::default()).then_some(agent))
}

fn keep_known_repos(ids: &mut Vec<i64>, known: &[i64]) {
    ids.retain(|i| known.contains(i));
    ids.sort_unstable();
    ids.dedup();
}

/// An agent whose connectors were never listed (`known` is empty): the choice is kept for the agent it
/// was made for. It opens nothing: a run only gets those of its agent that are in both.
fn keep_known_connectors(names: &mut Vec<String>, known: &[String]) {
    for n in names.iter_mut() {
        *n = n.trim().to_string();
    }
    names.retain(|n| if known.is_empty() { valid_connector_name(n) } else { known.contains(n) });
    names.sort_unstable();
    names.dedup();
}

fn valid_connector_name(n: &str) -> bool {
    !n.is_empty() && n.chars().count() <= MAX_NAME_CHARS && !n.chars().any(char::is_control)
}

/// `days` is positive and within `global`, the settings' own retention (none or 0: no limit).
fn check_retention(days: Option<i64>, global: Option<u32>) -> Result<()> {
    let Some(days) = days else { return Ok(()) };
    if days <= 0 {
        bail!("durée de conservation invalide");
    }
    if let Some(global) = global.filter(|d| *d > 0)
        && days > i64::from(global)
    {
        bail!("la conservation d'un projet ne peut pas dépasser celle des réglages ({global} jours)");
    }
    Ok(())
}
