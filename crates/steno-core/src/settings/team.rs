//! Team TOML export and import: shared choices only, no personal data.

use super::*;

impl Settings {
    /// Export TOML pour l'équipe : sans chemin ni donnée personnelle.
    pub(crate) fn to_team_toml(&self) -> Result<String> {
        let mut s = self.clone();
        s.profile.name = String::new();
        s.privacy.auto_export_dir = None;
        s.agent.custom_command = String::new();
        let body = toml::to_string_pretty(&s)?;
        Ok(format!(
            "# Réglages de départ Sténo (sans chemins ni données personnelles)\n# Exporté le {}\n\n{}",
            jiff::ZonedDateTime::now().strftime("%Y-%m-%d"),
            body
        ))
    }

    /// Merges a team TOML into the current settings. Personal fields
    /// (name, export folder, custom command) are kept, as well as the security choices that
    /// belong to the user alone: environment API keys, automatic install, chosen agents (with
    /// their model and reasoning level when the team uses another agent), consent reminder,
    /// excluded meetings (imported exclusions are added, none is removed), the transcription
    /// vocabulary (same rule, so a team can share its jargon), words that exclude a
    /// meeting from correlation (same rule), automatic correlation (never turned on by an
    /// import), retention (only shorter) and browser capture (never turned on by an import).
    pub(crate) fn merge_team_toml(&self, input: &str) -> Result<Settings> {
        let incoming: toml::Value = toml::from_str(input).context("TOML invalide")?;
        let mut cur = serde_json::to_value(self)?;
        let inc = serde_json::to_value(incoming)?;
        merge_json(&mut cur, &inc);
        let mut out: Settings = serde_json::from_value(cur).context("réglages importés invalides")?;
        out.profile.name = self.profile.name.clone();
        out.privacy.auto_export_dir = self.privacy.auto_export_dir.clone();
        out.agent.custom_command = self.agent.custom_command.clone();
        out.agent.allow_api_key = self.agent.allow_api_key;
        out.updates.auto_install = self.updates.auto_install;
        // Model and reasoning level of another agent mean nothing for the user's agent
        // (« opus » passed to Codex): keep the user's own for this usage.
        for tier in [Tier::Quick, Tier::Search, Tier::Summary] {
            let other_agent = out.agent.agent_for(tier) != self.agent.agent_for(tier);
            let (dst, mine, dst_legacy, mine_legacy) = match tier {
                Tier::Quick => (&mut out.agent.tiers.quick, &self.agent.tiers.quick, &mut out.agent.models.quick, &self.agent.models.quick),
                Tier::Search => {
                    (&mut out.agent.tiers.search, &self.agent.tiers.search, &mut out.agent.models.search, &self.agent.models.search)
                }
                Tier::Summary => {
                    (&mut out.agent.tiers.summary, &self.agent.tiers.summary, &mut out.agent.models.summary, &self.agent.models.summary)
                }
            };
            if other_agent {
                dst.model = mine.model.clone();
                dst.effort = mine.effort.clone();
                *dst_legacy = mine_legacy.clone();
            }
            dst.agent = mine.agent.clone();
        }
        out.agent.provider = self.agent.provider.clone();
        out.privacy.consent_reminder = self.privacy.consent_reminder;
        out.privacy.audio_retention_days = out.privacy.audio_retention_days.min(self.privacy.audio_retention_days);
        // Transcript retention: absent or 0 = no limit.
        let limit = |d: Option<u32>| d.filter(|d| *d > 0).unwrap_or(u32::MAX);
        if limit(out.privacy.transcript_retention_days) > limit(self.privacy.transcript_retention_days) {
            out.privacy.transcript_retention_days = self.privacy.transcript_retention_days;
        }
        for app in out.audio.call_apps.iter_mut().filter(|a| a.browser) {
            app.enabled &= self.audio.call_apps.iter().any(|a| a.id == app.id && a.browser && a.enabled);
        }
        let mut excluded = self.privacy.excluded_titles.clone();
        for t in &out.privacy.excluded_titles {
            if !excluded.contains(t) {
                excluded.push(t.clone());
            }
        }
        out.privacy.excluded_titles = excluded;
        if out.correlation.mode == "auto" && self.correlation.mode != "auto" {
            out.correlation.mode = self.correlation.mode.clone();
        }
        let mut words = self.correlation.exclude_words.clone();
        for w in &out.correlation.exclude_words {
            if !words.contains(w) {
                words.push(w.clone());
            }
        }
        out.correlation.exclude_words = words;
        // Vocabulary: the team's words are added to the user's own, none is removed. Same
        // word with another case kept once, in the user's spelling.
        let mut vocabulary = self.audio.vocabulary.clone();
        for w in &out.audio.vocabulary {
            let key = w.trim().to_lowercase();
            if !key.is_empty() && !vocabulary.iter().any(|v| v.trim().to_lowercase() == key) {
                vocabulary.push(w.trim().to_string());
            }
        }
        out.audio.vocabulary = vocabulary;
        out.validated()
    }
}

fn merge_json(dst: &mut serde_json::Value, src: &serde_json::Value) {
    match (dst, src) {
        (serde_json::Value::Object(d), serde_json::Value::Object(s)) => {
            for (k, v) in s {
                match d.get_mut(k) {
                    Some(dv) => merge_json(dv, v),
                    None => {
                        d.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (d, s) => *d = s.clone(),
    }
}
