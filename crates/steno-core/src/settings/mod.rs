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
    FINAL_LANGUAGES, FINAL_TRANSCRIPTION_AUTO, complete_linux_bundles, complete_windows_bundles, is_browser_bundle, short_app_name,
    too_broad_bundle,
};
pub(crate) use locale::system_lang;
pub use voice::{Shortcuts, VoiceSettings};

use crate::db::Db;
use crate::model::{CorrelationMode, Intent, Tier};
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
    /// Once the user has stopped listening, from any control, show the window offering context,
    /// documents and format, and to write the summary now or later.
    pub ask_context_on_stop: bool,
    /// Write the summary on its own after the meeting, `context_delay_s` after its end. Off: only
    /// when the user asks for it.
    pub auto_summary: bool,
    /// Automatic writing only: delay (s) between the end of the meeting and the writing, to add
    /// context and documents. 0 = immediate.
    pub context_delay_s: u32,
    pub templates: Vec<CustomTemplate>,
}

impl Default for ReportSettings {
    fn default() -> Self {
        ReportSettings {
            default_template: "standard".into(),
            ask_context_on_stop: true,
            auto_summary: false,
            context_delay_s: OLD_DEFAULT_DELAY_S,
            templates: vec![],
        }
    }
}

/// Delay before writing that every install had unless the user chose another one.
const OLD_DEFAULT_DELAY_S: u32 = 60;

/// A `report` section saved before `auto_summary` existed, given the value it stands for: the old
/// default delay was nobody's choice (no automatic writing, and the stop window on); any other
/// delay was, so writing stays automatic with it, and the window setting is left as it is. `false`
/// when the section already says (the rule never applies twice) or is not an object.
fn upgrade_report_section(report: &mut serde_json::Value) -> bool {
    let Some(report) = report.as_object_mut().filter(|r| !r.contains_key("auto_summary")) else { return false };
    let chosen = report.get("context_delay_s").and_then(serde_json::Value::as_u64).filter(|d| *d != u64::from(OLD_DEFAULT_DELAY_S));
    report.insert("auto_summary".into(), chosen.is_some().into());
    if chosen.is_none() {
        report.insert("ask_context_on_stop".into(), true.into());
    }
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CorrelationSettings {
    pub mode: CorrelationMode,
    pub budget: u32,
    pub exclude_words: Vec<String>,
}

impl Default for CorrelationSettings {
    fn default() -> Self {
        CorrelationSettings {
            mode: CorrelationMode::OnDemand,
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
    /// Automatic export in the note-vault format (Obsidian and similar, #942): readable file
    /// names with the meeting's short id, a YAML header, actions as tasks. Off: `<id>.md`.
    pub auto_export_vault: bool,
    /// Note-vault format: `[[wikilinks]]` to the project and the participants.
    pub auto_export_wikilinks: bool,
    pub excluded_titles: Vec<String>,
    /// Au début de l'écoute, rappeler de prévenir les participants (RGPD).
    pub consent_reminder: bool,
    /// Message d'information à coller dans le chat de l'appel.
    pub consent_message: String,
    /// « Compte rendu local pour les réunions confidentielles » (D-001): with a local model
    /// downloaded, a confidential meeting or project gets a summary written by the local AI only,
    /// never by an agent that sends text outside. Off: no summary, as before.
    pub confidential_local_summary: bool,
    /// « Conserver l'audio des nouvelles réunions » (D-004): a new meeting, unless confidential,
    /// keeps its audio once it ends, to play it from the transcript. Off by default; each meeting
    /// can still turn it on or off.
    pub keep_meeting_audio: bool,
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
            auto_export_vault: false,
            auto_export_wikilinks: true,
            excluded_titles: vec![],
            consent_reminder: true,
            consent_message: DEFAULT_CONSENT_MESSAGE.into(),
            confidential_local_summary: true,
            keep_meeting_audio: false,
        }
    }
}

impl PrivacySettings {
    /// True when `title` contains one of the excluded words (case and accents ignored): such a
    /// meeting is transcribed but confidential, so nothing of it goes to the agent.
    pub fn title_excluded(&self, title: &str) -> bool {
        let t = crate::text::normalize(title);
        self.excluded_titles.iter().map(|w| crate::text::normalize(w)).any(|w| !w.is_empty() && t.contains(&w))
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
    /// Colour theme of the interface (sidebar, backgrounds, text, accent), one of
    /// [`COLOR_THEMES`]; each has a light and a dark version, chosen by `theme`.
    pub color_theme: String,
    /// Icon the app shows in the Dock (macOS) or on its windows (Linux), one of [`APP_ICONS`]:
    /// `theme` follows the colour theme ([`ProfileSettings::app_icon_shown`]).
    pub app_icon: String,
    /// Langue de l'interface et des comptes rendus : `auto` (langue du système), `fr` ou `en`.
    pub language: String,
    /// Start the desktop app at login, in the menu bar without a window (#406). `None` until
    /// the user chooses (first-launch assistant or Settings): the app then keeps an existing
    /// install's system entry as it is, and saves what it found.
    pub launch_at_login: Option<bool>,
    /// The `/` key, alone, jumps to the search field (going to the Search page when the screen
    /// has none). A single-character shortcut must be possible to turn off (WCAG 2.1.4, #271):
    /// speech-recognition users dictate stray characters, and a tremor hits keys by accident.
    pub slash_search: bool,
}

impl Default for ProfileSettings {
    fn default() -> Self {
        ProfileSettings {
            name: String::new(),
            role: String::new(),
            team: String::new(),
            jira_key_pattern: r"[A-Z][A-Z0-9]+-\d+".into(),
            theme: "auto".into(),
            color_theme: COLOR_THEMES[0].0.into(),
            app_icon: APP_ICONS[0].into(),
            language: "auto".into(),
            launch_at_login: None,
            slash_search: true,
        }
    }
}

/// Colour themes of the interface (`profile.color_theme`), the default first, each with the app
/// icon that matches it (`app_icon = "theme"`). Each one but the default has its blocks in
/// `app/ui/src/app.css` (`:root[data-theme='…']`), checked for contrast by
/// `app/ui/src/lib/__tests__/theme-contrast.test.ts`.
pub const COLOR_THEMES: &[(&str, &str)] = &[
    ("steno", "classic"),
    ("ocean", "ocean"),
    ("lagoon", "lagoon"),
    ("forest", "forest"),
    ("olive", "olive"),
    ("sand", "sand"),
    ("terracotta", "terracotta"),
    ("peony", "peony"),
    ("dusk", "dusk"),
    ("amethyst", "amethyst"),
    ("graphite", "graphite"),
    ("contrast", "midnight"),
    ("midnight", "midnight"),
];

/// App icons (`profile.app_icon`): `theme` (the default: the colour theme's icon), then the
/// bundle's own icon (`classic`) and the others, whose images are in `app/src-tauri/icons/variants/`,
/// made by `app/ui/scripts/app-icons.mjs`.
pub const APP_ICONS: &[&str] = &[
    "theme",
    "classic",
    "paper",
    "ocean",
    "lagoon",
    "forest",
    "olive",
    "sand",
    "terracotta",
    "peony",
    "dusk",
    "amethyst",
    "graphite",
    "midnight",
];

impl ProfileSettings {
    /// The icon to show: the chosen one, or the colour theme's for `theme`.
    pub fn app_icon_shown(&self) -> &str {
        if self.app_icon != APP_ICONS[0] {
            return &self.app_icon;
        }
        COLOR_THEMES.iter().find(|(t, _)| *t == self.color_theme).map_or(COLOR_THEMES[0].1, |(_, icon)| icon)
    }
}

/// Identifier of a call app as saved: lowercase, without spaces.
fn normalized_app_id(id: &str) -> String {
    id.trim().to_lowercase().replace(' ', "-")
}

/// Longest Jira key pattern kept: it is pasted into the agent's instructions.
pub(crate) const JIRA_KEY_PATTERN_MAX: usize = 200;
/// Custom summary templates kept (`report.templates`); the next ones are dropped.
pub(crate) const MAX_TEMPLATES: usize = 50;
/// Longest custom template name kept, on one line.
pub(crate) const MAX_TEMPLATE_NAME: usize = 120;
/// Longest custom template instructions kept (characters, cut beyond).
pub(crate) const MAX_TEMPLATE_INSTRUCTIONS: usize = 4_000;
/// Longest custom template identifier kept as given (characters, on one line); a longer one, or one
/// on several lines, is derived from the name instead, as an empty one is.
pub(crate) const MAX_TEMPLATE_ID: usize = 200;
/// Team settings read at most (bytes of TOML, `import_settings`), checked before they are parsed.
/// The export of the default settings takes about 3 KB.
pub const MAX_TEAM_TOML_BYTES: usize = 1024 * 1024;
/// Entries kept in each word list (vocabulary, excluded titles, correlation exclusion words, wake
/// word prefixes and variants, the verbs of each intent); the next ones are dropped.
pub(crate) const MAX_LIST_ENTRIES: usize = 500;
/// Longest entry of a word list (characters, on one line): a longer entry is dropped, never cut.
pub(crate) const MAX_ENTRY_CHARS: usize = 100;
/// Keys kept in `voice.verbs`: every intent Sténo knows, then the other keys (intents of a newer
/// Sténo) in their order, up to this count.
pub(crate) const MAX_VERB_KEYS: usize = 50;
/// Longest key of `voice.verbs` (characters, on one line): a longer key, or one on several lines,
/// is dropped with its list.
pub(crate) const MAX_VERB_KEY_CHARS: usize = 60;
/// Longest wake word (characters, on one line, cut beyond without a mark).
pub(crate) const MAX_WAKE_WORD_CHARS: usize = 60;
/// Longest consent message (characters, line breaks kept, cut beyond).
pub(crate) const MAX_CONSENT_MESSAGE_CHARS: usize = 2_000;
/// Call apps kept (`audio.call_apps`); the next ones are dropped.
pub(crate) const MAX_CALL_APPS: usize = 50;
/// Longest call app identifier or name (characters, on one line, cut beyond).
pub(crate) const MAX_APP_NAME_CHARS: usize = 120;
/// Bundles (or Linux program names) kept per call app; the next ones are dropped.
pub(crate) const MAX_APP_BUNDLES: usize = 50;
/// Longest bundle (characters, on one line): a longer one is dropped, never cut. The longest a
/// Flatpak application identifier may be.
pub(crate) const MAX_BUNDLE_CHARS: usize = 255;

/// A word list of the settings as it is kept: entries on one line, without empty, repeated or
/// too long ones (dropped, never cut), at most [`MAX_LIST_ENTRIES`].
fn word_list(list: &[String]) -> Vec<String> {
    crate::inbound::list::single_lines(list, MAX_LIST_ENTRIES, MAX_ENTRY_CHARS)
}

/// Verbs by intent as they are kept. A key Sténo does not know stays (a newer Sténo may have
/// added that intent: saving here must not lose it), within bounds: keys on one line of at most
/// [`MAX_VERB_KEY_CHARS`] characters, the known intents always, the others in their order up to
/// [`MAX_VERB_KEYS`] keys in all. Each list is a word list.
fn bounded_verbs(verbs: &mut BTreeMap<String, Vec<String>>) {
    let usable = |k: &str| !k.trim().is_empty() && k.chars().count() <= MAX_VERB_KEY_CHARS && crate::inbound::text::is_single_line(k);
    let known = verbs.keys().filter(|k| usable(k) && Intent::parse(k).is_some()).count();
    let mut others_left = MAX_VERB_KEYS.saturating_sub(known);
    // `BTreeMap::retain` visits the keys in order: the first other keys are the ones kept.
    verbs.retain(|k, _| {
        if !usable(k) {
            return false;
        }
        if Intent::parse(k).is_some() {
            return true;
        }
        let keep = others_left > 0;
        others_left = others_left.saturating_sub(1);
        keep
    });
    for list in verbs.values_mut() {
        *list = word_list(list);
    }
}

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

    /// Writes to the database what saved settings of an earlier version stand for, once (see
    /// [`upgrade_report_section`]). The other fields of the section stay as stored.
    pub(crate) fn upgrade(db: &Db) -> Result<()> {
        let Some(stored) = db.get_setting("report")? else { return Ok(()) };
        // Not JSON: left for `load` to report.
        let Ok(mut report) = serde_json::from_str::<serde_json::Value>(&stored) else { return Ok(()) };
        if upgrade_report_section(&mut report) {
            db.set_setting("report", &report.to_string())?;
        }
        Ok(())
    }

    /// Charge les réglages depuis la base (valeurs par défaut pour ce qui manque).
    ///
    /// A stored value that cannot be read (wrong type, invalid JSON) only resets itself: the
    /// rest of its section and the other sections keep their stored values, and a warning
    /// names the section and the fields (never their values).
    pub fn load(db: &Db) -> Result<Settings> {
        let (s, unread) = Self::read(db)?;
        for (section, fields) in &unread {
            if fields.is_empty() {
                tracing::warn!(section, "settings section could not be read, defaults used");
            } else {
                tracing::warn!(section, ?fields, "settings fields could not be read, defaults used");
            }
        }
        Ok(s)
    }

    /// Reads the settings, along with the sections holding values that could not be read:
    /// section name and unreadable fields (dotted paths; empty when the whole section is).
    fn read(db: &Db) -> Result<(Settings, BTreeMap<&'static str, Vec<String>>)> {
        let mut stored = serde_json::Map::new();
        let mut unread: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
        for s in SECTIONS {
            let Some(v) = db.get_setting(s)? else { continue };
            match serde_json::from_str::<serde_json::Value>(&v) {
                Ok(mut json) => {
                    if s == "report" {
                        upgrade_report_section(&mut json);
                    }
                    stored.insert(s.into(), json);
                }
                Err(_) => {
                    unread.insert(s, vec![]);
                }
            }
        }
        let mut s = match Settings::deserialize(&serde_json::Value::Object(stored.clone())) {
            Ok(s) => s,
            Err(_) => {
                let (s, dropped) = read_leniently::<Settings>(stored);
                for path in dropped {
                    let mut parts = path.splitn(2, '.');
                    let Some(section) = parts.next().and_then(|p| SECTIONS.into_iter().find(|s| *s == p)) else { continue };
                    let fields = unread.entry(section).or_default();
                    if let Some(field) = parts.next() {
                        fields.push(field.to_string());
                    }
                }
                s
            }
        };
        if cfg!(target_os = "linux") {
            complete_linux_bundles(&mut s.audio.call_apps);
        } else if cfg!(windows) {
            complete_windows_bundles(&mut s.audio.call_apps);
        }
        Ok((s, unread))
    }

    /// Saves every section, except a section that could not be fully read from the base and
    /// that these settings leave as it was loaded: its stored JSON stays untouched, so saving
    /// another section never turns a reading problem (a value written by a newer version, a
    /// hand edit) into a permanent reset.
    pub(crate) fn save(&self, db: &Db) -> Result<()> {
        let v = serde_json::to_value(self)?;
        let (loaded, unread) = Self::read(db)?;
        let (loaded_v, normalized_v) = if unread.is_empty() {
            (serde_json::Value::Null, serde_json::Value::Null)
        } else {
            // Compared as loaded and as normalized by `validated`, which runs before a save.
            let normalized = loaded.clone().validated().ok().map(serde_json::to_value).transpose()?;
            (serde_json::to_value(&loaded)?, normalized.unwrap_or_default())
        };
        for s in SECTIONS {
            let Some(sec) = v.get(s) else { continue };
            if unread.contains_key(s) && (loaded_v.get(s) == Some(sec) || normalized_v.get(s) == Some(sec)) {
                tracing::warn!(section = s, "settings section left as stored: it could not be read and was not changed");
                continue;
            }
            db.set_setting(s, &sec.to_string())?;
        }
        Ok(())
    }

    /// Valide et normalise avant enregistrement.
    pub(crate) fn validated(mut self) -> Result<Settings> {
        // Role and team are repeated in the agent's instructions: a single line.
        self.profile.role = crate::prompts::sanitize_inline(&self.profile.role, 120);
        self.profile.team = crate::prompts::sanitize_inline(&self.profile.team, 120);
        // Texts and lists that may come from imported team settings: on one line (the consent
        // message keeps its line breaks) and bounded; a list entry over its limit is dropped. A
        // saved value over a limit is cut or dropped here, at the next save: loading never
        // refuses it.
        let wake_word = crate::inbound::text::single_line(&self.voice.wake_word, usize::MAX);
        // Cut without a mark: the wake word is spoken, not read.
        self.voice.wake_word = wake_word.chars().take(MAX_WAKE_WORD_CHARS).collect::<String>().trim_end().to_string();
        if self.voice.wake_word.is_empty() {
            anyhow::bail!("le mot d'appel ne peut pas être vide");
        }
        self.privacy.consent_message = crate::inbound::text::block(&self.privacy.consent_message, MAX_CONSENT_MESSAGE_CHARS);
        if self.privacy.consent_message.is_empty() {
            self.privacy.consent_message = DEFAULT_CONSENT_MESSAGE.into();
        }
        self.audio.vocabulary = word_list(&self.audio.vocabulary);
        self.privacy.excluded_titles = word_list(&self.privacy.excluded_titles);
        self.correlation.exclude_words = word_list(&self.correlation.exclude_words);
        self.voice.prefixes = word_list(&self.voice.prefixes);
        self.voice.variants = word_list(&self.voice.variants);
        bounded_verbs(&mut self.voice.verbs);
        // Modèles perso : nom obligatoire, identifiant unique dérivé du nom, distinct des modèles intégrés.
        let mut ids: std::collections::HashSet<String> = crate::report::BUILTIN_TEMPLATES.iter().map(|t| t.id.to_string()).collect();
        let mut templates = vec![];
        // Name and instructions reach the summary prompt, and may come from imported team
        // settings: a bounded number, a name on one line, instructions without control characters.
        for mut t in std::mem::take(&mut self.report.templates) {
            t.name = crate::inbound::text::single_line(&t.name, MAX_TEMPLATE_NAME);
            t.instructions = crate::inbound::text::block(&t.instructions, MAX_TEMPLATE_INSTRUCTIONS);
            if t.name.is_empty() || templates.len() >= MAX_TEMPLATES {
                continue;
            }
            let mut id = t.id.trim().to_string();
            // An identifier that could not have been derived from a name is derived again.
            let odd = id.chars().count() > MAX_TEMPLATE_ID || !crate::inbound::text::is_single_line(&id);
            if id.is_empty() || odd || crate::report::BUILTIN_TEMPLATES.iter().any(|b| b.id == id) {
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
        // An unknown colour or icon (from a newer version, or edited by hand): the default.
        if !COLOR_THEMES.iter().any(|(t, _)| *t == self.profile.color_theme) {
            self.profile.color_theme = COLOR_THEMES[0].0.into();
        }
        if !APP_ICONS.contains(&self.profile.app_icon.as_str()) {
            self.profile.app_icon = APP_ICONS[0].into();
        }
        let lang = self.audio.final_transcription.trim().to_lowercase();
        self.audio.final_transcription =
            if lang == FINAL_TRANSCRIPTION_AUTO || FINAL_LANGUAGES.contains(&lang.as_str()) { lang } else { "off".into() };
        if !["none", "system", "headset"].contains(&self.voice.feedback.as_str()) {
            self.voice.feedback = "system".into();
        }
        // The Jira key pattern is repeated in the agent's instructions too: a single line.
        self.profile.jira_key_pattern = crate::prompts::sanitize_inline(&self.profile.jira_key_pattern, usize::MAX);
        if self.profile.jira_key_pattern.chars().count() > JIRA_KEY_PATTERN_MAX {
            anyhow::bail!("motif des clés Jira trop long ({JIRA_KEY_PATTERN_MAX} caractères au plus)");
        }
        regex::Regex::new(&self.profile.jira_key_pattern).context("motif des clés Jira invalide")?;
        // The local model only writes summaries: never chosen for questions and searches by name
        // (as the default agent, it leaves them unavailable instead: `AgentSettings::local_only`).
        if [&self.agent.tiers.search, &self.agent.tiers.quick].iter().any(|c| c.agent.trim() == crate::local_model::AGENT_ID) {
            anyhow::bail!("l'IA locale ne rédige que les comptes rendus : choisissez un autre agent pour les questions et les recherches");
        }
        // A model the catalogue no longer offers: back to its default.
        self.agent.local_model = self.agent.local_model.trim().to_string();
        if !crate::local_model::catalog().1.iter().any(|m| m.id == self.agent.local_model) {
            self.agent.local_model.clear();
        }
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
        self.agent.quota_backup = self.agent.quota_backup.trim().to_string();
        if !self.agent.quota_backup.is_empty() && crate::agents::adapter_for(&self.agent.quota_backup, "").is_none() {
            anyhow::bail!("agent de secours inconnu : {}", crate::prompts::sanitize_inline(&self.agent.quota_backup, 40));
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
        // Apps de visio : identifiants en minuscules, uniques, avec au moins un bundle.
        // Identifier, name and bundles on one line and bounded (a bundle over its length is
        // dropped, never cut): at most `MAX_CALL_APPS` apps of at most `MAX_APP_BUNDLES` bundles.
        let mut seen = std::collections::HashSet::new();
        for app in self.audio.call_apps.iter_mut() {
            app.id = normalized_app_id(&crate::inbound::text::single_line(&app.id, MAX_APP_NAME_CHARS));
            app.name = crate::inbound::text::single_line(&app.name, MAX_APP_NAME_CHARS);
            app.bundles = crate::inbound::list::single_lines(&app.bundles, MAX_APP_BUNDLES, MAX_BUNDLE_CHARS);
        }
        self.audio.call_apps.retain(|a| !a.id.is_empty() && !a.bundles.is_empty() && seen.insert(a.id.clone()));
        self.audio.call_apps.truncate(MAX_CALL_APPS);
        if cfg!(any(target_os = "linux", windows)) {
            if cfg!(windows) {
                complete_windows_bundles(&mut self.audio.call_apps);
            } else {
                complete_linux_bundles(&mut self.audio.call_apps);
            }
            for app in self.audio.call_apps.iter_mut() {
                app.bundles.truncate(MAX_APP_BUNDLES);
            }
        }
        Ok(self)
    }
}

/// Reads a `T` from `stored`, keeping every value that can be read: the entries are copied one
/// at a time over an empty object (which reads as the defaults), and an object that does not
/// fit as a whole is merged field by field. Returns the dotted paths of the entries left out.
fn read_leniently<T: serde::de::DeserializeOwned + Default>(stored: serde_json::Map<String, serde_json::Value>) -> (T, Vec<String>) {
    let mut r = Lenient { root: serde_json::Value::Object(serde_json::Map::new()), value: T::default(), dropped: vec![] };
    r.merge(&mut vec![], stored);
    (r.value, r.dropped)
}

struct Lenient<T> {
    /// Entries kept so far: always readable as a `T`.
    root: serde_json::Value,
    /// `root` read as a `T`.
    value: T,
    dropped: Vec<String>,
}

impl<T: serde::de::DeserializeOwned> Lenient<T> {
    /// Copies the `stored` entries into the object at `path`.
    fn merge(&mut self, path: &mut Vec<String>, stored: serde_json::Map<String, serde_json::Value>) {
        for (key, value) in stored {
            if self.fits(path, &key, &value) {
                continue;
            }
            if let serde_json::Value::Object(fields) = value
                && self.fits(path, &key, &serde_json::Value::Object(serde_json::Map::new()))
            {
                path.push(key);
                self.merge(path, fields);
                path.pop();
                continue;
            }
            self.dropped.push(path.iter().chain([&key]).map(String::as_str).collect::<Vec<_>>().join("."));
        }
    }

    /// Adds `key: value` to the object at `path` if the whole stays readable as a `T`.
    fn fits(&mut self, path: &[String], key: &str, value: &serde_json::Value) -> bool {
        let Some(obj) = object_at(&mut self.root, path) else { return false };
        obj.insert(key.to_string(), value.clone());
        match T::deserialize(&self.root) {
            Ok(v) => {
                self.value = v;
                true
            }
            Err(_) => {
                if let Some(obj) = object_at(&mut self.root, path) {
                    obj.remove(key);
                }
                false
            }
        }
    }
}

/// The object at `path` (keys from the root) in `value`.
fn object_at<'a>(value: &'a mut serde_json::Value, path: &[String]) -> Option<&'a mut serde_json::Map<String, serde_json::Value>> {
    let mut v = value;
    for key in path {
        v = v.as_object_mut()?.get_mut(key)?;
    }
    v.as_object_mut()
}
