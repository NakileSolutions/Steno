//! Réglages typés, stockés en base (une ligne JSON par section). Voir contracts §4.

mod agent;
mod audio;
mod locale;
mod team;
#[cfg(test)]
mod tests;
mod voice;

pub use agent::{AgentSettings, TierChoice, TierChoices, TierModels, TierTimeouts};
pub(crate) use agent::{valid_effort, valid_model_id};
pub use audio::{AudioSettings, CallApp};
pub(crate) use audio::{
    FINAL_LANGUAGES, FINAL_TRANSCRIPTION_AUTO, complete_linux_bundles, is_browser_bundle, short_app_name, too_broad_bundle,
};
pub(crate) use locale::system_lang;
pub use voice::{Shortcuts, VoiceSettings};

use crate::db::Db;
use crate::model::{Intent, Tier};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
#[derive(Default)]
pub struct Settings {
    pub agent: AgentSettings,
    pub voice: VoiceSettings,
    pub audio: AudioSettings,
    pub correlation: CorrelationSettings,
    pub privacy: PrivacySettings,
    pub profile: ProfileSettings,
    pub report: ReportSettings,
    pub updates: UpdateSettings,
}

/// Mises à jour (contact de l'API publique de GitHub, aucune donnée envoyée).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UpdateSettings {
    /// Vérifier les nouvelles versions (au démarrage puis toutes les 6 h).
    pub check: bool,
    /// Installer automatiquement, hors réunion (le redémarrage reste manuel).
    pub auto_install: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        UpdateSettings { check: true, auto_install: false }
    }
}

/// Modèle de compte rendu ajouté par l'utilisateur.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct CustomTemplate {
    pub id: String,
    pub name: String,
    pub instructions: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ReportSettings {
    /// Modèle utilisé quand la réunion n'en précise pas (`standard`, `daily`… ou un modèle perso).
    pub default_template: String,
    /// Proposer d'ajouter du contexte quand on arrête l'écoute depuis la fenêtre (désactivé :
    /// l'arrêt reste en un clic, le contexte s'ajoute pendant la réunion ou sur sa page).
    pub ask_context_on_stop: bool,
    /// Délai (s) entre la fin de la réunion et la rédaction, pour ajouter contexte et documents.
    /// 0 = rédaction immédiate.
    pub context_delay_s: u32,
    pub templates: Vec<CustomTemplate>,
}

impl Default for ReportSettings {
    fn default() -> Self {
        ReportSettings { default_template: "standard".into(), ask_context_on_stop: false, context_delay_s: 60, templates: vec![] }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CorrelationSettings {
    pub mode: String,
    pub budget: u32,
    pub exclude_words: Vec<String>,
}

impl Default for CorrelationSettings {
    fn default() -> Self {
        CorrelationSettings {
            mode: "on_demand".into(),
            budget: 30,
            exclude_words: vec!["1:1".into(), "RH".into(), "entretien".into(), "perso".into()],
        }
    }
}

impl CorrelationSettings {
    /// Vrai si le titre contient un mot d'exclusion (mot entier, sans casse ni accents).
    pub(crate) fn is_excluded(&self, title: Option<&str>) -> bool {
        let Some(title) = title else { return false };
        let t = format!(" {} ", crate::text::normalize_keep(title, ":"));
        self.exclude_words.iter().any(|w| {
            let w = crate::text::normalize_keep(w, ":");
            !w.is_empty() && t.contains(&format!(" {} ", w))
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PrivacySettings {
    pub audio_retention_days: u32,
    pub transcript_retention_days: Option<u32>,
    pub auto_export_dir: Option<String>,
    pub excluded_titles: Vec<String>,
    /// Au début de l'écoute, rappeler de prévenir les participants (RGPD).
    pub consent_reminder: bool,
    /// Message d'information à coller dans le chat de l'appel.
    pub consent_message: String,
}

/// Message d'information par défaut : honnête sur ce qui sort de l'ordinateur (le compte rendu passe
/// par un assistant IA).
pub(crate) const DEFAULT_CONSENT_MESSAGE: &str = "Pour information : j'utilise Sténo pour transcrire cette réunion et en préparer un compte rendu. La transcription reste sur mon ordinateur ; un assistant IA s'en sert pour rédiger le compte rendu. Dites-le-moi si vous préférez que je ne transcrive pas.";

impl Default for PrivacySettings {
    fn default() -> Self {
        PrivacySettings {
            audio_retention_days: 0,
            transcript_retention_days: None,
            auto_export_dir: None,
            excluded_titles: vec![],
            consent_reminder: true,
            consent_message: DEFAULT_CONSENT_MESSAGE.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ProfileSettings {
    pub name: String,
    pub role: String,
    pub team: String,
    pub jira_key_pattern: String,
    /// Apparence de l'app : `auto` (suit le système), `light` ou `dark`.
    pub theme: String,
    /// Langue de l'interface et des comptes rendus : `auto` (langue du système), `fr` ou `en`.
    pub language: String,
}

impl Default for ProfileSettings {
    fn default() -> Self {
        ProfileSettings {
            name: String::new(),
            role: String::new(),
            team: String::new(),
            jira_key_pattern: r"[A-Z][A-Z0-9]+-\d+".into(),
            theme: "auto".into(),
            language: "auto".into(),
        }
    }
}

/// Identifier of a call app as saved: lowercase, without spaces.
fn normalized_app_id(id: &str) -> String {
    id.trim().to_lowercase().replace(' ', "-")
}

/// Longest Jira key pattern kept: it is pasted into the agent's instructions.
pub(crate) const JIRA_KEY_PATTERN_MAX: usize = 200;

const SECTIONS: [&str; 8] = ["agent", "voice", "audio", "correlation", "privacy", "profile", "report", "updates"];

impl Settings {
    /// Langue effective (`fr` ou `en`) de l'interface et des comptes rendus.
    pub fn lang(&self) -> &'static str {
        match self.profile.language.as_str() {
            "fr" => "fr",
            "en" => "en",
            _ => system_lang(),
        }
    }

    /// End-of-meeting retranscription language (ISO code): the interface language for
    /// `auto`, `None` when the retranscription is off.
    pub(crate) fn final_language(&self) -> Option<String> {
        match self.audio.final_transcription.as_str() {
            FINAL_TRANSCRIPTION_AUTO => Some(self.lang().to_string()),
            lang if FINAL_LANGUAGES.contains(&lang) => Some(lang.to_string()),
            _ => None,
        }
    }

    /// Spoken language hinted to the live recognizer: the end-of-meeting retranscription
    /// language when one is set, otherwise the interface language.
    pub(crate) fn live_language(&self) -> String {
        self.final_language().unwrap_or_else(|| self.lang().to_string())
    }

    /// Charge les réglages depuis la base (valeurs par défaut pour ce qui manque).
    pub fn load(db: &Db) -> Result<Settings> {
        let mut root = serde_json::Map::new();
        for s in SECTIONS {
            if let Some(v) = db.get_setting(s)?
                && let Ok(json) = serde_json::from_str::<serde_json::Value>(&v)
            {
                root.insert(s.into(), json);
            }
        }
        let mut s: Settings = serde_json::from_value(serde_json::Value::Object(root)).unwrap_or_default();
        if cfg!(target_os = "linux") {
            complete_linux_bundles(&mut s.audio.call_apps);
        }
        Ok(s)
    }

    pub(crate) fn save(&self, db: &Db) -> Result<()> {
        let v = serde_json::to_value(self)?;
        for s in SECTIONS {
            if let Some(sec) = v.get(s) {
                db.set_setting(s, &sec.to_string())?;
            }
        }
        Ok(())
    }

    /// Valide et normalise avant enregistrement.
    pub(crate) fn validated(mut self) -> Result<Settings> {
        // Role and team are repeated in the agent's instructions: a single line.
        self.profile.role = crate::prompts::sanitize_inline(&self.profile.role, 120);
        self.profile.team = crate::prompts::sanitize_inline(&self.profile.team, 120);
        self.voice.wake_word = self.voice.wake_word.trim().to_string();
        if self.voice.wake_word.is_empty() {
            anyhow::bail!("le mot d'appel ne peut pas être vide");
        }
        if self.privacy.consent_message.trim().is_empty() {
            self.privacy.consent_message = DEFAULT_CONSENT_MESSAGE.into();
        }
        // Modèles perso : nom obligatoire, identifiant unique dérivé du nom, distinct des modèles intégrés.
        let mut ids: std::collections::HashSet<String> = crate::report::BUILTIN_TEMPLATES.iter().map(|t| t.id.to_string()).collect();
        let mut templates = vec![];
        for mut t in std::mem::take(&mut self.report.templates) {
            t.name = t.name.trim().to_string();
            t.instructions = t.instructions.trim().to_string();
            if t.name.is_empty() {
                continue;
            }
            let mut id = t.id.trim().to_string();
            if id.is_empty() || crate::report::BUILTIN_TEMPLATES.iter().any(|b| b.id == id) {
                id = format!("perso-{}", crate::text::normalize(&t.name).replace(' ', "-"));
            }
            let base = id.clone();
            let mut n = 2;
            while !ids.insert(id.clone()) {
                id = format!("{base}-{n}");
                n += 1;
            }
            t.id = id;
            templates.push(t);
        }
        self.report.templates = templates;
        if crate::report::template(&self, &self.report.default_template).is_none() {
            self.report.default_template = "standard".into();
        }
        self.report.context_delay_s = self.report.context_delay_s.min(600);
        if !["auto", "fr", "en"].contains(&self.profile.language.as_str()) {
            self.profile.language = "auto".into();
        }
        if !["auto", "light", "dark"].contains(&self.profile.theme.as_str()) {
            self.profile.theme = "auto".into();
        }
        let lang = self.audio.final_transcription.trim().to_lowercase();
        self.audio.final_transcription =
            if lang == FINAL_TRANSCRIPTION_AUTO || FINAL_LANGUAGES.contains(&lang.as_str()) { lang } else { "off".into() };
        if !["none", "system", "headset"].contains(&self.voice.feedback.as_str()) {
            self.voice.feedback = "system".into();
        }
        if !["off", "on_demand", "auto"].contains(&self.correlation.mode.as_str()) {
            anyhow::bail!("mode de corrélation inconnu : {}", self.correlation.mode);
        }
        // The Jira key pattern is repeated in the agent's instructions too: a single line.
        self.profile.jira_key_pattern = crate::prompts::sanitize_inline(&self.profile.jira_key_pattern, usize::MAX);
        if self.profile.jira_key_pattern.chars().count() > JIRA_KEY_PATTERN_MAX {
            anyhow::bail!("motif des clés Jira trop long ({JIRA_KEY_PATTERN_MAX} caractères au plus)");
        }
        regex::Regex::new(&self.profile.jira_key_pattern).context("motif des clés Jira invalide")?;
        for c in [&mut self.agent.tiers.search, &mut self.agent.tiers.summary, &mut self.agent.tiers.quick] {
            c.model = c.model.trim().to_string();
            if !c.model.is_empty() && !valid_model_id(&c.model) {
                anyhow::bail!("modèle invalide : {}", crate::prompts::sanitize_inline(&c.model, 60));
            }
            c.effort = c.effort.trim().to_lowercase();
            if !c.effort.is_empty() && !valid_effort(&c.effort) {
                anyhow::bail!("niveau de réflexion invalide : {}", c.effort);
            }
        }
        // Old format, no longer shown in Settings: the user could not correct a refused value.
        for m in [&mut self.agent.models.search, &mut self.agent.models.summary, &mut self.agent.models.quick] {
            *m = m.trim().to_string();
            if !m.is_empty() && !valid_model_id(m) {
                tracing::warn!("old-format model dropped (not a valid identifier): {m:?}");
                m.clear();
            }
        }
        self.agent.max_parallel = self.agent.max_parallel.clamp(1, 8);
        self.audio.silence_ms = self.audio.silence_ms.clamp(500, 3000);
        if self.audio.end_grace_s == 0 {
            self.audio.end_grace_s = 60;
        }
        // Apps de visio : identifiants en minuscules, uniques, avec au moins un bundle.
        let mut seen = std::collections::HashSet::new();
        for app in self.audio.call_apps.iter_mut() {
            app.id = normalized_app_id(&app.id);
            app.name = app.name.trim().to_string();
            app.bundles = app.bundles.iter().map(|b| b.trim().to_string()).filter(|b| !b.is_empty()).collect();
        }
        self.audio.call_apps.retain(|a| !a.id.is_empty() && !a.bundles.is_empty() && seen.insert(a.id.clone()));
        if cfg!(target_os = "linux") {
            complete_linux_bundles(&mut self.audio.call_apps);
        }
        self.voice.variants.retain(|v| !v.trim().is_empty());
        self.voice.variants.dedup();
        Ok(self)
    }
}
