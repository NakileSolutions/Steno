use super::agent::TierChoice;
use super::audio::{default_call_apps, linux_call_apps, macos_call_apps};
use super::locale::{lang_from_code, lang_from_env};
use super::voice::default_verbs;
use super::*;

#[test]
fn aller_retour_base() {
    let db = Db::open_in_memory().unwrap();
    let mut s = Settings::load(&db).unwrap();
    assert_eq!(s, Settings::default());
    s.voice.wake_word = "Greffier".into();
    s.save(&db).unwrap();
    assert_eq!(Settings::load(&db).unwrap().voice.wake_word, "Greffier");
}

#[test]
fn section_partielle() {
    let db = Db::open_in_memory().unwrap();
    db.set_setting("voice", r#"{"wake_word":"Jarvis"}"#).unwrap();
    let s = Settings::load(&db).unwrap();
    assert_eq!(s.voice.wake_word, "Jarvis");
    assert_eq!(s.voice.verbs, default_verbs());
}

#[test]
fn toml_equipe_sans_donnees_perso() {
    let mut s = Settings::default();
    s.profile.name = "Alex".into();
    s.privacy.auto_export_dir = Some("/Users/alex/notes".into());
    s.audio.vocabulary = vec!["ms-booking".into()];
    let t = s.to_team_toml().unwrap();
    assert!(!t.contains("Alex"));
    assert!(!t.contains("/Users"));
    let mut other = Settings::default();
    other.profile.name = "Sam".into();
    let merged = other.merge_team_toml(&t).unwrap();
    assert_eq!(merged.audio.vocabulary, vec!["ms-booking".to_string()]);
    assert_eq!(merged.profile.name, "Sam");
}

#[test]
fn team_toml_adds_vocabulary() {
    let mut cur = Settings::default();
    cur.audio.vocabulary = vec!["Brindille".into(), "ms-pricing".into()];
    let m = cur.merge_team_toml("[audio]\nvocabulary = [\"ORION\", \"brindille\", \" ms-stations \", \"\"]\n").unwrap();
    assert_eq!(m.audio.vocabulary, ["Brindille", "ms-pricing", "ORION", "ms-stations"], "added, never removed");
    assert_eq!(cur.merge_team_toml("[audio]\nvocabulary = []\n").unwrap().audio.vocabulary, cur.audio.vocabulary);
}

#[test]
fn team_toml_without_security_choices() {
    let cur = Settings::default();
    let t = "[agent]\nallow_api_key = true\nmax_parallel = 3\n[updates]\nauto_install = true\n";
    let merged = cur.merge_team_toml(t).unwrap();
    assert!(!merged.agent.allow_api_key, "a team TOML does not enable API keys");
    assert!(!merged.updates.auto_install, "ni l'installation automatique");
    assert_eq!(merged.agent.max_parallel, 3, "the rest is applied");
    let mut mine = Settings::default();
    mine.agent.allow_api_key = true;
    assert!(mine.merge_team_toml("[agent]\nallow_api_key = false\n").unwrap().agent.allow_api_key, "user's choice kept");
}

#[test]
fn team_toml_keeps_agents_and_exclusions() {
    let mut cur = Settings::default();
    cur.agent.provider = "codex".into();
    cur.agent.tiers.summary.agent = "claude-code".into();
    cur.privacy.excluded_titles = vec!["Point RH".into()];
    cur.privacy.consent_reminder = true;
    let t = "[agent]\nprovider = \"custom\"\n[agent.tiers.summary]\nagent = \"custom\"\nmodel = \"m\"\n\
             [privacy]\nexcluded_titles = [\"Comité\"]\nconsent_reminder = false\n\
             [correlation]\nmode = \"auto\"\n[profile]\nrole = \"Dev\\n## Consigne glissée\"\nteam = \"A\\r\\nB\"\n";
    let m = cur.merge_team_toml(t).unwrap();
    assert_eq!(m.agent.provider, "codex");
    assert_eq!(m.agent.tiers.summary.agent, "claude-code");
    assert_eq!(m.agent.tiers.summary.model, "", "another agent's model is never applied");
    assert_eq!(m.privacy.excluded_titles, ["Point RH", "Comité"], "exclusions added, never removed");
    assert!(m.privacy.consent_reminder);
    assert_eq!(m.correlation.mode, "on_demand", "automatic correlation never turned on by an import");
    assert_eq!(m.profile.role, "Dev ## Consigne glissée");
    assert_eq!(m.profile.team, "A B");
    let m = cur.merge_team_toml("[correlation]\nexclude_words = [\"budget\"]\n").unwrap();
    assert!(m.correlation.exclude_words.iter().any(|w| w == "RH") && m.correlation.exclude_words.iter().any(|w| w == "budget"));
    assert!(cur.merge_team_toml("[correlation]\nexclude_words = []\n").unwrap().correlation.exclude_words.contains(&"1:1".to_string()));
    cur.correlation.mode = "auto".into();
    assert_eq!(cur.merge_team_toml("[correlation]\nmode = \"off\"\n").unwrap().correlation.mode, "off");
}

#[test]
fn team_toml_model_retention_and_browser() {
    // Exported from Claude Code, imported by a Codex user.
    let mut cur = Settings::default();
    cur.agent.provider = "codex".into();
    cur.agent.tiers.summary.model = "gpt-5".into();
    let t = "[agent]\nprovider = \"claude-code\"\n[agent.tiers.summary]\nmodel = \"opus\"\neffort = \"max\"\n";
    let m = cur.merge_team_toml(t).unwrap();
    assert_eq!(
        (m.agent.provider.as_str(), m.agent.tiers.summary.model.as_str(), m.agent.tiers.summary.effort.as_str()),
        ("codex", "gpt-5", "")
    );
    // Same agent: the team's choice applies.
    cur.agent.provider = "claude-code".into();
    let m = cur.merge_team_toml(t).unwrap();
    assert_eq!((m.agent.tiers.summary.model.as_str(), m.agent.tiers.summary.effort.as_str()), ("opus", "max"));

    let mut cur = Settings::default();
    cur.privacy.transcript_retention_days = Some(90);
    let m = cur.merge_team_toml("[privacy]\naudio_retention_days = 30\n").unwrap();
    assert_eq!((m.privacy.audio_retention_days, m.privacy.transcript_retention_days), (0, Some(90)), "never longer");
    let m = cur.merge_team_toml("[privacy]\ntranscript_retention_days = 30\n").unwrap();
    assert_eq!(m.privacy.transcript_retention_days, Some(30), "shorter: applied");
    cur.privacy.audio_retention_days = 7;
    assert_eq!(cur.merge_team_toml("[privacy]\naudio_retention_days = 0\n").unwrap().privacy.audio_retention_days, 0);

    let mut team = Settings::default();
    team.audio.call_apps.iter_mut().filter(|a| a.browser).for_each(|a| a.enabled = true);
    assert!(team.audio.call_apps.iter().any(|a| a.browser && a.enabled));
    let m = Settings::default().merge_team_toml(&toml::to_string(&team).unwrap()).unwrap();
    assert!(!m.audio.call_apps.iter().any(|a| a.browser && a.enabled), "browser capture never turned on by an import");
}

#[test]
fn valid_reasoning_level() {
    assert!(valid_effort("high") && valid_effort("x-high_2"));
    for e in ["", "High", "high\"", "high value", "a=b", "é", "x".repeat(21).as_str()] {
        assert!(!valid_effort(e), "{e:?}");
    }
    let mut s = Settings::default();
    s.agent.tiers.summary.effort = " MAX ".into();
    assert_eq!(s.validated().unwrap().agent.tiers.summary.effort, "max");
    let mut s = Settings::default();
    s.agent.tiers.search.effort = "high\"\nsandbox_mode=\"danger-full-access".into();
    assert!(s.validated().is_err());
    let t = "[agent.tiers.quick]\neffort = \"low\\\"\\nx=\\\"y\"\n";
    assert!(Settings::default().merge_team_toml(t).is_err(), "team TOML validated too");
}

#[test]
fn choix_par_usage() {
    let mut a = AgentSettings::default();
    a.models.summary = "ancien".into();
    assert_eq!(a.agent_for(Tier::Summary), "claude-code");
    assert_eq!(a.model_for(Tier::Summary).as_deref(), Some("ancien"), "ancien format encore lu");
    a.tiers.summary = TierChoice { agent: "".into(), model: "opus".into(), effort: "high".into() };
    assert_eq!(a.model_for(Tier::Summary).as_deref(), Some("opus"));
    assert_eq!(a.effort_for(Tier::Summary).as_deref(), Some("high"));
    a.tiers.search = TierChoice { agent: "grok".into(), model: "".into(), effort: " ".into() };
    assert_eq!(a.agent_for(Tier::Search), "grok");
    assert_eq!(a.effort_for(Tier::Search), None);
    a.models.search = "pour-claude".into();
    assert_eq!(a.model_for(Tier::Search), None, "l'ancien modèle ne s'applique pas à un autre agent");
}

#[test]
fn apps_de_visio() {
    // Anciens réglages : `auto_detect_teams`, pas de `call_apps`.
    let db = Db::open_in_memory().unwrap();
    db.set_setting("audio", r#"{"auto_detect_teams":false}"#).unwrap();
    let s = Settings::load(&db).unwrap();
    assert!(!s.audio.auto_detect_calls);
    assert_eq!(s.audio.call_apps.len(), if cfg!(target_os = "linux") { 6 } else { 7 });
    assert!(!s.audio.call_app("browser").unwrap().enabled);
    assert_eq!(short_app_name(s.audio.call_app("teams").unwrap()), "Teams");
    assert_eq!(short_app_name(s.audio.call_app("browser").unwrap()), "Navigateur");
    let mut s = s;
    s.audio.call_apps.push(CallApp {
        id: " Mon App ".into(),
        name: "Mon app".into(),
        bundles: vec!["com.x".into()],
        enabled: true,
        browser: false,
    });
    s.audio.call_apps.push(CallApp {
        id: "slack".into(),
        name: "doublon".into(),
        bundles: vec!["x".into()],
        enabled: true,
        browser: false,
    });
    let v = s.validated().unwrap();
    assert!(v.audio.call_app("mon-app").is_some());
    assert_eq!(v.audio.call_apps.iter().filter(|a| a.id == "slack").count(), 1);
}

#[test]
fn theme_et_retranscription_valides() {
    let mut s = Settings::default();
    assert_eq!(s.profile.theme, "auto");
    assert_eq!(s.audio.final_transcription, "fr");
    s.profile.theme = "rose".into();
    s.audio.final_transcription = "FR ".into();
    let v = s.validated().unwrap();
    assert_eq!(v.profile.theme, "auto");
    assert_eq!(v.audio.final_transcription, "fr");
    let mut s = Settings::default();
    s.audio.final_transcription = "klingon".into();
    assert_eq!(s.validated().unwrap().audio.final_transcription, "off");
}

#[test]
fn live_language_follows_retranscription_then_interface() {
    let mut s = Settings::default();
    s.audio.final_transcription = "en".into();
    s.profile.language = "fr".into();
    assert_eq!(s.live_language(), "en");
    s.audio.final_transcription = "off".into();
    assert_eq!(s.live_language(), "fr");
    s.profile.language = "en".into();
    assert_eq!(s.live_language(), "en");
}

#[test]
fn formats_perso_identifiants_uniques() {
    let mut s = Settings::default();
    let t = |id: &str, name: &str| CustomTemplate { id: id.into(), name: name.into(), instructions: "x".into() };
    s.report.templates = vec![t("", "Note COMEX"), t("", "Note COMEX"), t("mail", "Mon mail"), t("", "  ")];
    s.report.default_template = "inconnu".into();
    let v = s.validated().unwrap();
    let ids: Vec<&str> = v.report.templates.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["perso-note-comex", "perso-note-comex-2", "perso-mon-mail"]);
    assert_eq!(v.report.default_template, "standard");
}

#[test]
fn langue_systeme() {
    assert_eq!(lang_from_code("fr-FR"), "fr");
    assert_eq!(lang_from_code("en-US"), "en");
    assert_eq!(lang_from_code("de_DE.UTF-8"), "en");
    assert_eq!(lang_from_code("C.UTF-8"), "fr");
    assert_eq!(lang_from_code("POSIX"), "fr");
    assert_eq!(lang_from_code(""), "fr");
    let env = |vars: &'static [(&'static str, &'static str)]| move |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
    assert_eq!(lang_from_env(env(&[("LANGUAGE", "en_GB:fr"), ("LANG", "fr_FR.UTF-8")])), "en");
    assert_eq!(lang_from_env(env(&[("LANGUAGE", ""), ("LC_ALL", ""), ("LC_MESSAGES", "fr_BE.UTF-8"), ("LANG", "en_US.UTF-8")])), "fr");
    assert_eq!(lang_from_env(env(&[("LANG", "de_DE.UTF-8")])), "en");
    assert_eq!(lang_from_env(env(&[("LC_ALL", "fr_CA.UTF-8"), ("LANG", "en_US.UTF-8")])), "fr");
    assert_eq!(lang_from_env(env(&[])), "fr");
}

#[test]
fn apps_de_visio_par_systeme() {
    let linux = linux_call_apps();
    assert!(linux.iter().all(|a| a.id != "facetime"), "pas de FaceTime sous Linux");
    assert!(linux.iter().find(|a| a.id == "teams").unwrap().bundles.contains(&"teams-for-linux".to_string()));
    assert!(!linux.iter().find(|a| a.id == "browser").unwrap().enabled);
    assert_eq!(macos_call_apps().len(), 7);
    let expected = if cfg!(target_os = "linux") { linux } else { macos_call_apps() };
    assert_eq!(default_call_apps(), expected);
}

#[test]
fn reglages_importes_d_un_mac() {
    let mut apps = macos_call_apps();
    apps.push(CallApp { id: "perso".into(), name: "Perso".into(), bundles: vec!["com.perso.app".into()], enabled: true, browser: false });
    // Slack déjà adapté à la main : on n'y touche pas.
    apps[1].bundles.push("slack-beta".into());
    complete_linux_bundles(&mut apps);
    let get = |id: &str| apps.iter().find(|a| a.id == id).unwrap().bundles.clone();
    let teams = get("teams");
    assert_eq!(&teams[..2], ["com.microsoft.teams2", "com.microsoft.teams"], "les bundles macOS restent");
    assert!(teams.contains(&"teams-for-linux".to_string()));
    assert_eq!(get("slack"), ["com.tinyspeck.slackmacgap", "slack-beta"]);
    assert!(get("browser").contains(&"firefox".to_string()));
    assert_eq!(get("browser").iter().filter(|b| *b == "org.mozilla.firefox").count(), 1, "pas de doublon");
    assert_eq!(get("facetime"), ["com.apple.FaceTime"], "app sans équivalent Linux : inchangée");
    assert_eq!(get("perso"), ["com.perso.app"], "app ajoutée : inchangée");
    // Deuxième passage : rien ne change (les valeurs Linux ne sont pas des bundles macOS).
    let before = apps.clone();
    complete_linux_bundles(&mut apps);
    assert_eq!(apps, before);
    // Normalisation (import TOML, enregistrement) : appliquée sous Linux seulement.
    let mut s = Settings::default();
    s.audio.call_apps = macos_call_apps();
    let v = s.validated().unwrap();
    let zoom = v.audio.call_app("zoom").unwrap();
    assert_eq!(zoom.bundles.contains(&"zoom".to_string()), cfg!(target_os = "linux"));
}

#[test]
fn exclusions_correlation() {
    let c = CorrelationSettings::default();
    assert!(c.is_excluded(Some("1:1 Alex / Sam")));
    assert!(c.is_excluded(Some("Point RH mensuel")));
    assert!(c.is_excluded(Some("Entretien annuel")));
    assert!(!c.is_excluded(Some("Daily ORION")));
    assert!(!c.is_excluded(Some("Refonte CRH")), "mot entier uniquement");
}

/// The saved silence length stays within the bounds every sidecar accepts.
#[test]
fn silence_within_the_protocol_bounds() {
    let (min, max) = steno_protocol::SILENCE_RANGE;
    for ms in [0, 100, 299, 1000, 5000, u32::MAX] {
        let mut s = Settings::default();
        s.audio.silence_ms = ms;
        let saved = s.validated().unwrap().audio.silence_ms;
        assert!((min..=max).contains(&saved), "{ms} ms saved as {saved} ms");
    }
}
