//! Wake word, command verbs and keyboard shortcuts.

use super::*;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct VoiceSettings {
    pub wake_word: String,
    pub strict: bool,
    pub prefixes: Vec<String>,
    pub variants: Vec<String>,
    pub verbs: BTreeMap<String, Vec<String>>,
    pub feedback: String,
    /// UID de la sortie où jouer le signal de détection (`None` = sortie par défaut).
    pub feedback_device: Option<String>,
}

pub(crate) fn default_verbs() -> BTreeMap<String, Vec<String>> {
    let mut m = BTreeMap::new();
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    // Français puis anglais : les deux langues sont reconnues par défaut.
    m.insert("search".into(), v(&["cherche", "recherche", "regarde", "trouve", "search", "find", "look up", "look for"]));
    m.insert("check".into(), v(&["vérifie", "confirme", "check", "verify", "confirm"]));
    m.insert("note".into(), v(&["note", "ajoute une action", "retiens", "take a note", "add an action", "remember"]));
    m.insert("recap".into(), v(&["résume", "récap", "récapitule", "summarize", "summarise", "recap"]));
    m.insert("cancel".into(), v(&["annule", "cancel"]));
    m.insert(
        "stop".into(),
        v(&[
            "arrête l'écoute",
            "arrête d'écouter",
            "arrête la transcription",
            "termine la réunion",
            "fin de la réunion",
            "stop listening",
            "end the meeting",
        ]),
    );
    m
}

impl Default for VoiceSettings {
    fn default() -> Self {
        VoiceSettings {
            wake_word: "Sténo".into(),
            strict: false,
            prefixes: vec!["ok".into(), "dis".into(), "hey".into()],
            variants: vec![],
            verbs: default_verbs(),
            feedback: "system".into(),
            feedback_device: None,
        }
    }
}

impl VoiceSettings {
    /// Verbes par intention (les intentions inconnues sont ignorées).
    pub(crate) fn verbs_by_intent(&self) -> Vec<(Intent, Vec<String>)> {
        let mut out = vec![];
        for (k, v) in &self.verbs {
            if let Some(i) = Intent::parse(k)
                && i != Intent::History
            {
                out.push((i, v.clone()));
            }
        }
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Shortcuts {
    pub toggle: String,
    pub aside: String,
    pub quick_note: String,
    /// "Mark this moment" in the meeting being listened to (#944). Absent from settings saved
    /// before it existed: the default then.
    pub mark: String,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Shortcuts {
            toggle: "Ctrl+Alt+S".into(),
            aside: "Ctrl+Alt+Space".into(),
            quick_note: "Ctrl+Alt+N".into(),
            mark: "Ctrl+Alt+M".into(),
        }
    }
}
