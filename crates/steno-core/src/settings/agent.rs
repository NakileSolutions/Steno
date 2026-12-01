//! Agent choice per tier: provider, model, reasoning effort and timeout.

use super::*;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct TierModels {
    pub quick: String,
    pub search: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TierTimeouts {
    pub quick: u64,
    pub search: u64,
    pub summary: u64,
}

impl Default for TierTimeouts {
    fn default() -> Self {
        TierTimeouts { quick: 90, search: 240, summary: 300 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AgentSettings {
    /// Agent par défaut.
    pub provider: String,
    /// Choix par usage (agent, modèle, niveau de réflexion).
    pub tiers: TierChoices,
    /// Ancien format : modèle par niveau pour l'agent par défaut (lu si `tiers.*.model` est vide).
    pub models: TierModels,
    pub custom_command: String,
    pub allow_api_key: bool,
    pub max_parallel: u32,
    pub timeouts_s: TierTimeouts,
    pub live_tool_budget: u32,
    pub live_context_seconds: u32,
    /// Laisser l'agent utiliser les skills de l'utilisateur pendant les recherches (Claude
    /// Code : outil `Skill`, toujours sous la politique lecture seule).
    pub use_skills: bool,
    /// Agent asked instead when the chosen one is out of quota (issue #506), for summaries,
    /// correlations, project statuses and action checks: an agent id (`codex`…; a local summary
    /// engine may later be one), empty = off (default): the job waits for the quota. Never for a
    /// confidential meeting or project; same read-only policy as any run.
    pub quota_backup: String,
    /// Local model that writes the summaries when the agent `local` is chosen: id of an entry of
    /// the catalogue (`agent/local-models.json`); empty = the catalogue's default.
    pub local_model: String,
}

impl Default for AgentSettings {
    fn default() -> Self {
        AgentSettings {
            provider: "claude-code".into(),
            tiers: TierChoices::default(),
            models: TierModels::default(),
            custom_command: String::new(),
            allow_api_key: false,
            max_parallel: 2,
            timeouts_s: TierTimeouts::default(),
            live_tool_budget: 15,
            live_context_seconds: 120,
            use_skills: true,
            quota_backup: String::new(),
            local_model: String::new(),
        }
    }
}

/// Agent, modèle et niveau de réflexion d'un usage (vide = valeur par défaut).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct TierChoice {
    pub agent: String,
    pub model: String,
    pub effort: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct TierChoices {
    /// Recherches en direct, questions sur l'historique, corrélation.
    pub search: TierChoice,
    /// Compte rendu de fin de réunion.
    pub summary: TierChoice,
    /// Notes, récapitulatifs, tests.
    pub quick: TierChoice,
}

/// Acceptable reasoning level: 1 to 20 characters among `a-z`, `0-9`, `_`, `-`, starting with
/// a letter or a digit. The value is passed to the agent CLIs as an argument (a leading `-`
/// would be read as an option), sometimes inside TOML (`codex -c`): nothing else goes through.
pub(crate) fn valid_effort(e: &str) -> bool {
    (1..=20).contains(&e.len())
        && e.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && e.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Acceptable model identifier: 1 to 128 ASCII characters among letters, digits and
/// `. _ : / @ [ ] + -`, starting with a letter or a digit. The value is passed to the agent
/// CLIs as an argument: a leading `-` would be read as an option (`--include-directories=…`),
/// and whitespace or control characters never belong to a model name. An empty value (the
/// CLI's default model) is not an identifier: callers handle it before asking.
pub(crate) fn valid_model_id(m: &str) -> bool {
    (1..=128).contains(&m.len())
        && m.starts_with(|c: char| c.is_ascii_alphanumeric())
        && m.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:/@[]+-".contains(&b))
}

fn non_empty(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

impl AgentSettings {
    pub(crate) fn choice(&self, tier: Tier) -> &TierChoice {
        match tier {
            Tier::Quick => &self.tiers.quick,
            Tier::Search => &self.tiers.search,
            Tier::Summary => &self.tiers.summary,
        }
    }

    /// Agent utilisé pour cet usage.
    pub(crate) fn agent_for(&self, tier: Tier) -> String {
        non_empty(&self.choice(tier).agent).unwrap_or_else(|| self.provider.clone())
    }

    /// Modèle de cet usage (`None` = défaut du CLI). L'ancien réglage `models` ne vaut que
    /// pour l'agent par défaut.
    pub(crate) fn model_for(&self, tier: Tier) -> Option<String> {
        // The local model is chosen in its own setting (it is downloaded, not a CLI's name).
        if self.agent_for(tier) == crate::local_model::AGENT_ID {
            return crate::local_model::model(&self.local_model).map(|m| m.id);
        }
        if let Some(m) = non_empty(&self.choice(tier).model) {
            return Some(m);
        }
        if self.agent_for(tier) != self.provider {
            return None;
        }
        non_empty(match tier {
            Tier::Quick => &self.models.quick,
            Tier::Search => &self.models.search,
            Tier::Summary => &self.models.summary,
        })
    }

    /// Niveau de réflexion de cet usage (`None` = défaut du CLI).
    pub(crate) fn effort_for(&self, tier: Tier) -> Option<String> {
        if self.agent_for(tier) == crate::local_model::AGENT_ID {
            return None;
        }
        non_empty(&self.choice(tier).effort)
    }

    /// The local model is the main engine: questions or searches would have to use it. It only
    /// writes summaries, so every other agent feature is unavailable (see
    /// `core::AgentCapabilities`). A local model for the summaries alone, next to another agent
    /// for the rest, leaves everything available.
    pub fn local_only(&self) -> bool {
        [Tier::Quick, Tier::Search].into_iter().any(|t| self.agent_for(t) == crate::local_model::AGENT_ID)
    }
    pub(crate) fn timeout_for(&self, tier: Tier) -> std::time::Duration {
        let s = match tier {
            Tier::Quick => self.timeouts_s.quick,
            Tier::Search => self.timeouts_s.search,
            Tier::Summary => self.timeouts_s.summary,
        };
        std::time::Duration::from_secs(s.max(10))
    }
}
