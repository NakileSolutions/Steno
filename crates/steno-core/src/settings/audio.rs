//! Audio settings and the call apps watched for calls.

use super::*;

/// App de visio surveillée (appel détecté quand elle utilise le micro).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CallApp {
    pub id: String,
    pub name: String,
    /// Préfixes d'identifiant de bundle (auxiliaires compris).
    pub bundles: Vec<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Navigateur : on capte tout son audio (autres onglets compris).
    #[serde(default)]
    pub browser: bool,
}

fn yes() -> bool {
    true
}

fn call_app(id: &str, name: &str, bundles: &[&str], enabled: bool, browser: bool) -> CallApp {
    CallApp { id: id.into(), name: name.into(), bundles: bundles.iter().map(|b| b.to_string()).collect(), enabled, browser }
}

/// Catalogue par défaut des apps de visio pour le système courant.
pub(crate) fn default_call_apps() -> Vec<CallApp> {
    if cfg!(target_os = "linux") {
        linux_call_apps()
    } else if cfg!(windows) {
        windows_call_apps()
    } else {
        macos_call_apps()
    }
}

/// macOS : préfixes d'identifiant de bundle (auxiliaires compris).
pub(crate) fn macos_call_apps() -> Vec<CallApp> {
    vec![
        call_app("teams", "Microsoft Teams", &["com.microsoft.teams2", "com.microsoft.teams"], true, false),
        call_app("slack", "Slack", &["com.tinyspeck.slackmacgap"], true, false),
        call_app("zoom", "Zoom", &["us.zoom.xos", "us.zoom.CptHost"], true, false),
        call_app("webex", "Webex", &["Cisco-Systems.Spark", "com.cisco.webexmeetingsapp", "com.webex.meetingmanager"], true, false),
        call_app("discord", "Discord", &["com.hnc.Discord"], true, false),
        call_app("facetime", "FaceTime", &["com.apple.FaceTime"], true, false),
        call_app(
            "browser",
            "Navigateur (Google Meet…)",
            &[
                "com.google.Chrome",
                "com.apple.Safari",
                "company.thebrowser.Browser",
                "com.microsoft.edgemac",
                "org.mozilla.firefox",
                "com.brave.Browser",
            ],
            false,
            true,
        ),
    ]
}

/// Linux : le sidecar compare chaque entrée (préfixe, sans casse) au nom de l'exécutable du
/// processus audio (`application.process.binary`, `/proc/<pid>/comm`), à l'identifiant d'app
/// Flatpak ou Snap, puis en dernier recours à `application.name` ; un processus enfant
/// appartient à l'app de son ancêtre.
pub(crate) fn linux_call_apps() -> Vec<CallApp> {
    vec![
        call_app("teams", "Microsoft Teams", LINUX_BUNDLES[0].1, true, false),
        call_app("slack", "Slack", LINUX_BUNDLES[1].1, true, false),
        call_app("zoom", "Zoom", LINUX_BUNDLES[2].1, true, false),
        call_app("webex", "Webex", LINUX_BUNDLES[3].1, true, false),
        call_app("discord", "Discord", LINUX_BUNDLES[4].1, true, false),
        call_app("browser", "Navigateur (Google Meet…)", LINUX_BUNDLES[5].1, false, true),
    ]
}

/// Valeurs Linux des apps connues (même ordre que `linux_call_apps`).
const LINUX_BUNDLES: [(&str, &[&str]); 6] = [
    ("teams", &["teams-for-linux", "com.github.IsmaelMartinez.teams_for_linux", "teams"]),
    ("slack", &["slack", "com.slack.Slack"]),
    // « zoom » couvre aussi ZoomWebviewHost.
    ("zoom", &["zoom", "us.zoom.Zoom"]),
    ("webex", &["webex", "CiscoCollabHost", "com.cisco.webex"]),
    ("discord", &["discord", "Discord", "com.discordapp.Discord", "vesktop", "dev.vencord.Vesktop"]),
    (
        "browser",
        &[
            "chrome",
            "google-chrome",
            "chromium",
            "com.google.Chrome",
            "org.chromium.Chromium",
            "firefox",
            "org.mozilla.firefox",
            "msedge",
            "microsoft-edge",
            "com.microsoft.Edge",
            "brave",
            "com.brave.Browser",
            "vivaldi",
            "opera",
        ],
    ),
];

/// Windows: each entry is compared (prefix, case ignored) with the executable name of the
/// processes, and a child process belongs to the app of its ancestor. Prefixes carry `.exe`
/// where a shorter one would match another program (`msedge.exe`, not `msedgewebview2.exe`, the
/// embedded browser of Teams and many apps).
pub(crate) fn windows_call_apps() -> Vec<CallApp> {
    vec![
        call_app("teams", "Microsoft Teams", WINDOWS_BUNDLES[0].1, true, false),
        call_app("slack", "Slack", WINDOWS_BUNDLES[1].1, true, false),
        call_app("zoom", "Zoom", WINDOWS_BUNDLES[2].1, true, false),
        call_app("webex", "Webex", WINDOWS_BUNDLES[3].1, true, false),
        call_app("discord", "Discord", WINDOWS_BUNDLES[4].1, true, false),
        call_app("browser", "Navigateur (Google Meet…)", WINDOWS_BUNDLES[5].1, false, true),
    ]
}

/// Windows values of the known apps (same order as `windows_call_apps`).
const WINDOWS_BUNDLES: [(&str, &[&str]); 6] = [
    // The new Teams (`ms-teams.exe` and its `ms-teams_*` helpers) and the classic one.
    ("teams", &["ms-teams", "teams.exe"]),
    ("slack", &["slack.exe"]),
    ("zoom", &["zoom.exe"]),
    ("webex", &["webex", "CiscoCollabHost.exe"]),
    ("discord", &["discord.exe", "vesktop.exe"]),
    ("browser", &["chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "vivaldi.exe", "opera.exe"]),
];

/// Identifiers of the browsers Sténo knows, macOS bundles and Linux executables or app ids:
/// every browser of the default catalogs, and other common ones.
const BROWSER_BUNDLES: &[&str] = &[
    "com.google.Chrome",
    "com.apple.Safari",
    "company.thebrowser.Browser",
    "company.thebrowser.dia",
    "com.microsoft.edgemac",
    "org.mozilla.firefox",
    "org.mozilla.nightly",
    "com.brave.Browser",
    "com.vivaldi.Vivaldi",
    "com.operasoftware.Opera",
    "org.chromium.Chromium",
    "com.duckduckgo.macos.browser",
    "app.zen-browser.zen",
    "chrome",
    "google-chrome",
    "chromium",
    "firefox",
    "msedge",
    "microsoft-edge",
    "com.microsoft.Edge",
    "brave",
    "vivaldi",
    "opera",
];

/// Does this bundle prefix capture a browser? Either it names one (or one of its helpers), or
/// it is short enough to match one (`com.google`). Case is ignored, as when apps are matched.
pub(crate) fn is_browser_bundle(bundle: &str) -> bool {
    let b = bundle.trim().to_lowercase();
    !b.is_empty()
        && BROWSER_BUNDLES.iter().any(|k| {
            let k = k.to_lowercase();
            b.starts_with(&k) || k.starts_with(&b)
        })
}

/// First labels of reverse-DNS identifiers: alone, one matches the apps of every vendor.
const BUNDLE_ROOTS: &[&str] = &["com", "org", "net", "io", "us", "co", "app", "dev", "company", "me", "ai"];

/// Bundle prefix that matches far more than one app: fewer than three characters, or a single
/// reverse-DNS label (`com.`, `org`).
pub(crate) fn too_broad_bundle(bundle: &str) -> bool {
    let b = bundle.trim();
    let label = b.trim_end_matches('.');
    label.chars().count() < 3 || (!label.contains('.') && (b.ends_with('.') || BUNDLE_ROOTS.iter().any(|r| r.eq_ignore_ascii_case(label))))
}

/// Identifiant de bundle macOS (`com.…`, `us.zoom.…`, `Cisco-Systems.…`…), sans valeur sous Linux.
fn is_macos_bundle(b: &str) -> bool {
    b.contains('.') && ["com.", "us.", "org.", "Cisco-", "company."].iter().any(|p| b.starts_with(p))
}

/// Réglages venus d'un Mac (base ou TOML importés) : une app connue qui n'a que des bundles
/// macOS reçoit en plus les valeurs Linux, pour être reconnue par le sidecar Linux.
pub(crate) fn complete_linux_bundles(apps: &mut [CallApp]) {
    for app in apps.iter_mut() {
        let Some((_, linux)) = LINUX_BUNDLES.iter().find(|(id, _)| *id == app.id) else { continue };
        if app.bundles.is_empty() || !app.bundles.iter().all(|b| is_macos_bundle(b)) {
            continue;
        }
        for b in linux.iter() {
            if !app.bundles.iter().any(|x| x == b) {
                app.bundles.push(b.to_string());
            }
        }
    }
}

/// Settings from a Mac or a Linux computer (imported database or TOML): a known app whose every
/// value comes from another system (macOS bundles, Linux values) also gets the Windows values, to
/// be recognized by the Windows sidecar. An app with a value of its own is left as it is.
pub(crate) fn complete_windows_bundles(apps: &mut [CallApp]) {
    let from_linux = |id: &str, b: &str| LINUX_BUNDLES.iter().any(|(i, v)| *i == id && v.contains(&b));
    for app in apps.iter_mut() {
        let Some((_, windows)) = WINDOWS_BUNDLES.iter().find(|(id, _)| *id == app.id) else { continue };
        if app.bundles.is_empty() || !app.bundles.iter().all(|b| is_macos_bundle(b) || from_linux(&app.id, b)) {
            continue;
        }
        for b in windows.iter() {
            if !app.bundles.iter().any(|x| x == b) {
                app.bundles.push(b.to_string());
            }
        }
    }
}

/// Nom court pour les libellés (« Teams », « Slack »…).
pub(crate) fn short_app_name(app: &CallApp) -> String {
    match app.id.as_str() {
        "teams" => "Teams".into(),
        _ => app.name.split(" (").next().unwrap_or(&app.name).to_string(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AudioSettings {
    /// Proposer de démarrer l'écoute quand un appel commence dans une app surveillée
    /// (notification seulement : l'écoute ne démarre jamais toute seule).
    #[serde(alias = "auto_detect_teams")]
    pub auto_detect_calls: bool,
    /// UID du micro choisi (`None` = micro par défaut du système).
    pub input_device: Option<String>,
    /// Nom du micro au moment du choix (affiché s'il est débranché).
    pub input_device_name: Option<String>,
    /// Apps de visio surveillées.
    pub call_apps: Vec<CallApp>,
    pub silence_ms: u32,
    pub vocabulary: Vec<String>,
    pub shortcuts: Shortcuts,
    /// Retranscription de fin de réunion avec un modèle plus précis, langue imposée
    /// (code ISO, ex. `fr`) ; `off` pour garder la transcription du direct.
    /// `auto` (default) follows the interface language (see `Settings::final_language`).
    pub final_transcription: String,
    /// macOS: while listening, show the island at the top centre of the screen (below the camera
    /// notch on Macs that have one): state and elapsed time, and on hover the last sentences,
    /// Stop and Ask. Personal (not in team exports).
    pub island: bool,
}

impl AudioSettings {
    pub(crate) fn call_app(&self, id: &str) -> Option<&CallApp> {
        self.call_apps.iter().find(|a| a.id == id)
    }
}

impl Default for AudioSettings {
    fn default() -> Self {
        AudioSettings {
            auto_detect_calls: true,
            input_device: None,
            input_device_name: None,
            call_apps: default_call_apps(),
            silence_ms: 1000,
            vocabulary: vec![],
            shortcuts: Shortcuts::default(),
            final_transcription: FINAL_TRANSCRIPTION_AUTO.into(),
            island: true,
        }
    }
}

/// `audio.final_transcription` value that follows the interface language. Settings saved
/// before it existed keep their explicit language (`fr` was the default).
pub(crate) const FINAL_TRANSCRIPTION_AUTO: &str = "auto";

/// Langues de la retranscription de fin de réunion (modèle Canary 1B v2).
pub(crate) const FINAL_LANGUAGES: &[&str] = &[
    "bg", "cs", "da", "de", "el", "en", "es", "et", "fi", "fr", "hr", "hu", "it", "lt", "lv", "mt", "nl", "pl", "pt", "ro", "ru", "sk",
    "sl", "sv", "uk",
];
