//! Team TOML export and import: shared choices only, no personal data.

use super::*;

/// Fields that belong to the user or to their computer, as `(section, field)`: left out of the
/// team export, and ignored when a file still has them (older exports do), so an import keeps
/// the user's own values. `team_toml_exports_only_shared_fields` (settings tests) lists every
/// other field: a new field has to be added to one list or the other.
pub(super) const PERSONAL_FIELDS: &[(&str, &str)] = &[
    ("agent", "custom_command"),
    // Which vendor may receive the user's text when their agent is out of quota: theirs alone.
    ("agent", "quota_backup"),
    // The local model downloaded on this computer.
    ("agent", "local_model"),
    // Whether the local AI summarizes the user's confidential meetings: theirs alone.
    ("privacy", "confidential_local_summary"),
    // Whether new meetings keep their audio (D-004): theirs alone, a team file never turns it on.
    ("privacy", "keep_meeting_audio"),
    ("voice", "feedback_device"),
    ("audio", "input_device"),
    ("audio", "input_device_name"),
    ("audio", "shortcuts"),
    // How the island shows on this computer's screen.
    ("audio", "island"),
    ("privacy", "auto_export_dir"),
    // How the user's own export folder is written: goes with the folder.
    ("privacy", "auto_export_vault"),
    ("privacy", "auto_export_wikilinks"),
    ("profile", "name"),
    ("profile", "role"),
    ("profile", "theme"),
    // The colour theme and the app icon: a taste of this user.
    ("profile", "color_theme"),
    ("profile", "app_icon"),
    // Whether this computer starts Sténo at login.
    ("profile", "launch_at_login"),
    // Whether the `/` key searches: an accessibility choice of this user.
    ("profile", "slash_search"),
];

/// Removes the `PERSONAL_FIELDS` from settings read or written as TOML.
fn remove_personal_fields(settings: &mut toml::Table) {
    for (section, field) in PERSONAL_FIELDS {
        if let Some(fields) = settings.get_mut(*section).and_then(toml::Value::as_table_mut) {
            fields.remove(*field);
        }
    }
}

/// Format version of the team TOML this Sténo writes and reads (`steno_format`, see
/// `inbound::version::TOML_KEY`).
const TEAM_TOML_FORMAT: u32 = 1;

impl Settings {
    /// Export TOML pour l'équipe : sans chemin ni donnée personnelle (`PERSONAL_FIELDS`). Its first
    /// key is the format version (`steno_format = 1`), which earlier versions of Sténo ignore.
    pub(crate) fn to_team_toml(&self) -> Result<String> {
        let mut table = toml::Table::try_from(self)?;
        remove_personal_fields(&mut table);
        let body = toml::to_string_pretty(&table)?;
        Ok(format!(
            "# {}\n# {} {}\n\n{} = {TEAM_TOML_FORMAT}\n\n{}",
            crate::i18n::tr(
                self.lang(),
                "Réglages de départ Sténo (sans chemins ni données personnelles)",
                "Sténo starter settings (no paths or personal data)"
            ),
            crate::i18n::tr(self.lang(), "Exporté le", "Exported on"),
            jiff::ZonedDateTime::now().strftime("%Y-%m-%d"),
            crate::inbound::version::TOML_KEY,
            body
        ))
    }

    /// Merges a team TOML into the current settings. Personal fields (`PERSONAL_FIELDS`: name,
    /// role, theme, language, devices, shortcuts, export folder, consent message, custom command, backup agent)
    /// are ignored in the file and keep the user's values, as well as the security choices that
    /// belong to the user alone: environment API keys, automatic install, chosen agents (with
    /// their model and reasoning level when the team uses another agent), consent reminder,
    /// excluded meetings (imported exclusions are added, none is removed), the transcription
    /// vocabulary (same rule, so a team can share its jargon), words that exclude a
    /// meeting from correlation (same rule), automatic correlation (never turned on by an
    /// import), retention (only shorter), the tool-call budgets (only smaller), the use of the
    /// user's skills, and the call apps: an app the user already has keeps its bundles and can
    /// only be disabled, a new one comes disabled, and browser capture is never turned on by an
    /// import, whatever the file says of its apps (a browser is recognized from its bundles).
    /// A model that is not a valid identifier is left out.
    ///
    /// The text is refused over `MAX_TEAM_TOML_BYTES` before it is parsed, and when its format
    /// version (`steno_format`, version 1 when absent) is newer than this Sténo's; the version is
    /// never kept in the settings. Unknown keys are ignored. Texts and lists are cleaned and cut
    /// by `validated`, as on every save.
    pub(crate) fn merge_team_toml(&self, input: &str) -> Result<Settings> {
        crate::inbound::bytes::check_size(input.as_bytes(), MAX_TEAM_TOML_BYTES as u64)
            .map_err(|_too_large| anyhow::anyhow!("réglages trop volumineux (plus de {} Mo)", MAX_TEAM_TOML_BYTES / 1024 / 1024))?;
        let mut incoming: toml::Table = toml::from_str(input).context("TOML invalide")?;
        crate::inbound::version::take_toml_version(&mut incoming, TEAM_TOML_FORMAT)?;
        remove_personal_fields(&mut incoming);
        upgrade_team_report(&mut incoming);
        let mut cur = serde_json::to_value(self)?;
        let inc = serde_json::to_value(incoming)?;
        merge_json(&mut cur, &inc);
        let imports_call_apps = inc.pointer("/audio/call_apps").is_some();
        let mut out: Settings = serde_json::from_value(cur).context("réglages importés invalides")?;
        out.agent.allow_api_key = self.agent.allow_api_key;
        out.agent.use_skills = self.agent.use_skills;
        out.updates.auto_install = self.updates.auto_install;
        if tool_call_limit(out.agent.live_tool_budget) > tool_call_limit(self.agent.live_tool_budget) {
            out.agent.live_tool_budget = self.agent.live_tool_budget;
        }
        if tool_call_limit(out.correlation.budget) > tool_call_limit(self.correlation.budget) {
            out.correlation.budget = self.correlation.budget;
        }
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
            // A model goes to the agent's command line: an imported one that is not a valid
            // identifier is left out, and the user's own stays.
            for (model, own) in [(&mut dst.model, &mine.model), (dst_legacy, mine_legacy)] {
                let imported = model.trim();
                if !imported.is_empty() && !valid_model_id(imported) {
                    tracing::warn!("imported model left out (not a valid identifier): {imported:?}");
                    *model = if valid_model_id(own.trim()) { own.clone() } else { String::new() };
                }
            }
        }
        out.agent.provider = self.agent.provider.clone();
        out.privacy.consent_reminder = self.privacy.consent_reminder;
        out.privacy.audio_retention_days = out.privacy.audio_retention_days.min(self.privacy.audio_retention_days);
        // Transcript retention: absent or 0 = no limit.
        let limit = |d: Option<u32>| d.filter(|d| *d > 0).unwrap_or(u32::MAX);
        if limit(out.privacy.transcript_retention_days) > limit(self.privacy.transcript_retention_days) {
            out.privacy.transcript_retention_days = self.privacy.transcript_retention_days;
        }
        if imports_call_apps {
            for app in out.audio.call_apps.iter_mut() {
                let id = normalized_app_id(&app.id);
                match self.audio.call_apps.iter().find(|a| a.id == id) {
                    // An app the user already has stays as it is (an import that kept its name
                    // but changed its bundles would capture other apps): it can only be disabled.
                    Some(mine) => *app = CallApp { enabled: mine.enabled && app.enabled, ..mine.clone() },
                    None => {
                        app.bundles.retain(|b| !too_broad_bundle(b));
                        // The file's word is not enough: a bundle that captures a browser makes a browser app.
                        app.browser |= app.bundles.iter().any(|b| is_browser_bundle(b));
                        app.enabled = false;
                    }
                }
            }
        }
        // The lists below are added to the user's own: the file's entries are cleaned and cut
        // first (`word_list`), so that they compare as they will be saved. The user's entries
        // come first, and `validated` keeps the first `MAX_LIST_ENTRIES`.
        let mut excluded = self.privacy.excluded_titles.clone();
        for t in word_list(&out.privacy.excluded_titles) {
            if !excluded.contains(&t) {
                excluded.push(t);
            }
        }
        out.privacy.excluded_titles = excluded;
        if out.correlation.mode == CorrelationMode::Auto && self.correlation.mode != CorrelationMode::Auto {
            out.correlation.mode = self.correlation.mode;
        }
        let mut words = self.correlation.exclude_words.clone();
        for w in word_list(&out.correlation.exclude_words) {
            if !words.contains(&w) {
                words.push(w);
            }
        }
        out.correlation.exclude_words = words;
        // Vocabulary: the team's words are added to the user's own, none is removed. Same
        // word with another case kept once, in the user's spelling.
        let mut vocabulary = self.audio.vocabulary.clone();
        for w in word_list(&out.audio.vocabulary) {
            let key = w.to_lowercase();
            if !vocabulary.iter().any(|v| v.trim().to_lowercase() == key) {
                vocabulary.push(w);
            }
        }
        out.audio.vocabulary = vocabulary;
        out.validated()
    }
}

/// A team file from before `report.auto_summary` that sets a delay. The old default (60 s) was in
/// every export without anyone choosing it: it changes nothing, nor does the window setting
/// exported with it. Another delay is the team's choice: automatic writing, after that delay.
fn upgrade_team_report(incoming: &mut toml::Table) {
    let Some(report) = incoming.get_mut("report").and_then(toml::Value::as_table_mut) else { return };
    if report.contains_key("auto_summary") {
        return;
    }
    match report.get("context_delay_s").and_then(toml::Value::as_integer) {
        Some(delay) if delay == i64::from(OLD_DEFAULT_DELAY_S) => {
            report.remove("context_delay_s");
            report.remove("ask_context_on_stop");
        }
        Some(_) => {
            report.insert("auto_summary".into(), true.into());
        }
        None => {}
    }
}

/// Number of tool calls a budget allows: `0` stands for no limit (see `policy/hook.rs`).
fn tool_call_limit(budget: u32) -> u32 {
    if budget == 0 { u32::MAX } else { budget }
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
