//! Diagnostic (`steno doctor`, écran d'accueil) : ✅ / ⚠️ / ❌ avec la marche à suivre.

use crate::agents::ToolAccess;
use crate::core::{AgentCall, Core, Inner};
use crate::model::Tier;
use crate::policy::{Decision, ReadOnlyPolicy};
use crate::settings::{Settings, TierChoices};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct DoctorItem {
    pub name: String,
    pub status: String,
    pub message: String,
    pub fix: Option<String>,
}

fn item(name: &str, status: &str, message: impl Into<String>, fix: Option<&str>) -> DoctorItem {
    DoctorItem { name: name.into(), status: status.into(), message: message.into(), fix: fix.map(String::from) }
}

#[cfg(target_os = "macos")]
fn macos_version() -> Option<(u32, u32, u32)> {
    let out = crate::paths::command("sw_vers").arg("-productVersion").output().ok()?;
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let mut p = v.split('.').map(|x| x.parse::<u32>().unwrap_or(0));
    Some((p.next()?, p.next().unwrap_or(0), p.next().unwrap_or(0)))
}

/// Nom de la distribution dans `/etc/os-release` (`PRETTY_NAME`, sinon `NAME VERSION`).
#[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "only used by the Linux checks"))]
pub(crate) fn parse_os_release(text: &str) -> Option<String> {
    let field = |key: &str| {
        text.lines().find_map(|l| {
            let v = l.trim().strip_prefix(key)?.strip_prefix('=')?;
            let v = v.trim().trim_matches('"').trim_matches('\'').trim();
            (!v.is_empty()).then(|| v.to_string())
        })
    };
    field("PRETTY_NAME").or_else(|| {
        let name = field("NAME")?;
        Some(match field("VERSION") {
            Some(v) => format!("{name} {v}"),
            None => name,
        })
    })
}

/// Identifiants des apps Flatpak installées (vide sans flatpak).
#[cfg(target_os = "linux")]
fn flatpak_apps() -> Vec<String> {
    let Ok(flatpak) = crate::paths::resolve_program("flatpak") else { return vec![] };
    crate::paths::command(flatpak)
        .args(["list", "--app", "--columns=application"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
        .unwrap_or_default()
}

/// Une app de visio est installée sous Linux : un de ses `bundles` est un exécutable du PATH
/// (Snap compris, via `/snap/bin`) ou le préfixe (sans casse) d'une app Flatpak installée.
#[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "only used by the Linux checks"))]
pub(crate) fn linux_app_installed(bundles: &[String], flatpaks: &[String], in_path: impl Fn(&str) -> bool) -> bool {
    bundles.iter().any(|b| !b.contains('/') && in_path(b)) || matches_installed_app(bundles, flatpaks)
}

/// One of the installed apps' identifiers (macOS bundle identifiers, Flatpak application ids)
/// belongs to the call app whose `bundles` are given, by the rule call detection uses: a
/// prefix, case ignored ([`steno_protocol::bundle_match_length`]).
pub(crate) fn matches_installed_app(bundles: &[String], installed: &[String]) -> bool {
    installed.iter().any(|id| steno_protocol::bundle_match_length(bundles, id).is_some())
}

/// Spotlight query for the apps whose bundle identifier starts with one of `prefixes`, case
/// ignored (`None` without a non-empty prefix). `\`, `'` and `*` are escaped, so a prefix is
/// matched as written.
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "only used by the macOS checks"))]
pub(crate) fn spotlight_query(prefixes: &[String]) -> Option<String> {
    let terms: Vec<String> = prefixes
        .iter()
        .filter(|p| !p.is_empty())
        .map(|p| {
            let escaped = p.replace('\\', "\\\\").replace('\'', "\\'").replace('*', "\\*");
            format!("kMDItemCFBundleIdentifier == '{escaped}*'c")
        })
        .collect();
    (!terms.is_empty()).then(|| terms.join(" || "))
}

/// App bundles (`*.app` folders) directly in each of `dirs`, or in one of their subfolders that
/// is not itself an app (`/Applications/Utilities`); a missing folder is skipped.
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "only used by the macOS checks"))]
pub(crate) fn app_bundles_in(dirs: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
    fn is_app(p: &std::path::Path) -> bool {
        p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app"))
    }
    fn subdirs(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default()
    }
    let mut apps = vec![];
    for dir in dirs {
        for p in subdirs(dir) {
            if is_app(&p) {
                apps.push(p);
            } else {
                apps.extend(subdirs(&p).into_iter().filter(|q| is_app(q)));
            }
        }
    }
    apps
}

/// Bundle identifier of an installed app (`CFBundleIdentifier` of its `Info.plist`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "only used by the macOS checks"))]
fn bundle_identifier(app: &std::path::Path) -> Option<String> {
    let out = crate::paths::command("plutil")
        .args(["-extract", "CFBundleIdentifier", "raw", "-o", "-"])
        .arg(app.join("Contents").join("Info.plist"))
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !id.is_empty()).then_some(id)
}

/// Bundle identifiers of the installed apps that may belong to a call app with one of
/// `prefixes`: those Spotlight finds by prefix, or, when it finds none (indexing off, as on
/// some managed Macs), those of every app in the usual application folders.
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "only used by the macOS checks"))]
fn macos_installed_bundle_ids(prefixes: &[String]) -> Vec<String> {
    let Some(query) = spotlight_query(prefixes) else { return vec![] };
    let mut apps: Vec<std::path::PathBuf> = crate::paths::command("mdfind")
        .arg(query)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::trim).filter(|l| !l.is_empty()).map(Into::into).collect())
        .unwrap_or_default();
    if apps.is_empty() {
        let mut folders = vec![std::path::PathBuf::from("/Applications"), std::path::PathBuf::from("/System/Applications")];
        folders.extend(dirs::home_dir().map(|h| h.join("Applications")));
        apps = app_bundles_in(&folders);
    }
    apps.iter().filter_map(|a| bundle_identifier(a)).collect()
}

/// Le dossier des modèles contient Parakeet (sous-dossier dont le nom contient « parakeet »).
#[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "only used by the Linux checks"))]
pub(crate) fn parakeet_present(dir: &std::path::Path) -> bool {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().any(|e| e.path().is_dir() && e.file_name().to_string_lossy().to_lowercase().contains("parakeet")))
        .unwrap_or(false)
}

/// First of `candidates` that is a file: the installed audio sidecar.
#[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "only used by the Linux checks"))]
pub(crate) fn installed_sidecar(candidates: impl IntoIterator<Item = std::path::PathBuf>) -> Option<std::path::PathBuf> {
    candidates.into_iter().find(|p| p.is_file())
}

/// Advice for missing audio models: the installed sidecar downloads them (`--prefetch-models`);
/// with none found, the sidecar downloads them when listening starts.
#[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "only used by the Linux checks"))]
pub(crate) fn models_fix(sidecar: Option<&std::path::Path>) -> String {
    match sidecar {
        Some(p) => format!(
            "Lancer `{} --prefetch-models` (téléchargement des modèles audio, ≈ 700 Mo, une seule fois), ou indiquer leur dossier avec STENO_MODELS_DIR.",
            p.display()
        ),
        None => "Vérifier la connexion à Internet puis démarrer l'écoute (le modèle se télécharge à ce moment-là), ou indiquer le dossier des modèles avec STENO_MODELS_DIR.".into(),
    }
}

/// Where the audio sidecar may be installed: the app's (`STENO_SIDECAR` excepted), next to this
/// program (the `.deb` puts `steno` and `steno-audio` in /usr/bin), where `make install` puts it,
/// then the PATH.
#[cfg(target_os = "linux")]
fn sidecar_candidates(core: &Core) -> Vec<std::path::PathBuf> {
    let mut v: Vec<std::path::PathBuf> = vec![];
    if let Some(spec) = &core.inner.sidecar_spec {
        v.push(spec.program.clone().into());
    }
    if let Some(dir) = std::env::current_exe().ok().as_deref().and_then(std::path::Path::parent) {
        v.push(dir.join("steno-audio"));
    }
    if let Some(home) = dirs::home_dir() {
        v.push(home.join(".local/lib/steno/steno-audio"));
    }
    if let Ok(p) = crate::paths::resolve_program("steno-audio") {
        v.push(p);
    }
    v.retain(|p| p.is_absolute() && p.file_name().is_some_and(|n| n == "steno-audio"));
    v
}

/// Commande à lier à un raccourci personnalisé du bureau (Wayland) : `<app> --toggle`…
#[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "only used by the Linux checks"))]
pub(crate) fn app_command(db: &crate::Db) -> String {
    crate::permissions::app_shortcuts(db).map(|s| s.command).filter(|c| !c.is_empty()).unwrap_or_else(|| "steno-app".into())
}

/// Apps de visio surveillées, réparties en installées / absentes selon `installed`.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn call_apps_item(core: &Core, installed: impl Fn(&crate::settings::CallApp) -> bool) -> DoctorItem {
    let audio = core.settings().audio;
    let (mut found, mut missing) = (vec![], vec![]);
    for app in audio.call_apps.iter().filter(|a| a.enabled) {
        if installed(app) {
            found.push(app.name.clone());
        } else {
            missing.push(app.name.clone());
        }
    }
    if found.is_empty() {
        item(
            "Apps de visio",
            "warn",
            "aucune app de visio surveillée n'est installée",
            Some("Réglages → Audio & transcription → Apps de visio."),
        )
    } else {
        let mut msg = format!("surveillées et installées : {}", found.join(", "));
        if !missing.is_empty() {
            msg.push_str(&format!(" (absentes : {})", missing.join(", ")));
        }
        item("Apps de visio", "ok", msg, None)
    }
}

/// Vérifications propres à Linux : distribution, serveur son, session graphique, apps de
/// visio, modèles audio.
#[cfg(target_os = "linux")]
fn linux_checks(core: &Core, v: &mut Vec<DoctorItem>) {
    let distro = std::fs::read_to_string("/etc/os-release").ok().and_then(|t| parse_os_release(&t));
    v.push(match distro {
        Some(d) => item("Système", "ok", d, None),
        None => item("Système", "warn", "distribution inconnue (/etc/os-release illisible)", None),
    });

    v.push(match crate::permissions::sound_server() {
        Some(name) => item("Serveur son", "ok", name, None),
        None if crate::permissions::pipewire_running() => item(
            "Serveur son",
            "error",
            "PipeWire tourne sans pipewire-pulse : le son des apps ne peut pas être capté",
            Some("Installer pipewire-pulse (`sudo apt install pipewire-pulse`), puis se reconnecter."),
        ),
        None => item(
            "Serveur son",
            "error",
            "aucun serveur son PulseAudio ou PipeWire joignable",
            Some("Installer PipeWire avec pipewire-pulse (`sudo apt install pipewire-pulse`) ou PulseAudio, puis se reconnecter."),
        ),
    });

    let cmd = app_command(&core.inner.db);
    let bind_fix = format!(
        "Paramètres → Clavier → Raccourcis personnalisés : « {cmd} --toggle » (démarrer/arrêter l'écoute), « {cmd} --aside » (aparté), « {cmd} --note » (note rapide)."
    );
    let shortcuts = crate::permissions::app_shortcuts(&core.inner.db);
    v.push(match crate::permissions::session_type().as_deref() {
        Some("wayland") => item("Session", "warn", "Wayland : les raccourcis globaux de Sténo sont indisponibles", Some(bind_fix.as_str())),
        Some(_) if shortcuts.as_ref().is_some_and(|s| !s.global) => {
            item("Session", "warn", "X11 : raccourcis globaux refusés (déjà pris par une autre app ?)", Some(bind_fix.as_str()))
        }
        Some(_) => item("Session", "ok", "X11 : raccourcis globaux disponibles", None),
        None => item("Session", "warn", "aucune session graphique détectée", None),
    });

    let flatpaks = flatpak_apps();
    let cwd = std::env::temp_dir();
    let path = crate::paths::effective_path();
    v.push(call_apps_item(core, |app| linux_app_installed(&app.bundles, &flatpaks, |b| which::which_in(b, Some(&path), &cwd).is_ok())));

    let models = crate::paths::models_dir();
    v.push(if parakeet_present(&models) {
        item("Modèles audio", "ok", models.display().to_string(), None)
    } else {
        item(
            "Modèles audio",
            "error",
            format!("modèle de transcription Parakeet absent de {}", models.display()),
            Some(models_fix(installed_sidecar(sidecar_candidates(core)).as_deref()).as_str()),
        )
    });
}

/// Oldest Windows build with per-app audio capture (WASAPI process loopback, `docs/spikes.md` S6).
#[cfg_attr(not(windows), allow(dead_code, reason = "only used by the Windows checks"))]
const WINDOWS_MIN_BUILD: u32 = 20348;

/// The Windows item, from the build number in the registry (`CurrentBuildNumber`).
#[cfg_attr(not(windows), allow(dead_code, reason = "only used by the Windows checks"))]
pub(crate) fn windows_build_item(build: Option<&str>) -> DoctorItem {
    match build.and_then(|b| b.trim().parse::<u32>().ok()) {
        Some(b) if b >= WINDOWS_MIN_BUILD => item("Windows", "ok", format!("build {b}"), None),
        Some(b) => item(
            "Windows",
            "warn",
            format!("build {b} : la capture du son par app demande la build {WINDOWS_MIN_BUILD} ou plus (Windows 11)"),
            Some("Mettre à jour Windows."),
        ),
        None => item("Windows", "warn", "version inconnue", None),
    }
}

/// The WebView2 item: the first version found of the runtime that shows the interface
/// (`0.0.0.0` is what an uninstalled runtime leaves behind).
#[cfg_attr(not(windows), allow(dead_code, reason = "only used by the Windows checks"))]
pub(crate) fn webview2_item(versions: impl IntoIterator<Item = Option<String>>) -> DoctorItem {
    match versions.into_iter().flatten().map(|v| v.trim().to_string()).find(|v| !v.is_empty() && v != "0.0.0.0") {
        Some(v) => item("WebView2", "ok", v, None),
        None => item(
            "WebView2",
            "error",
            "runtime WebView2 absent : l'interface de Sténo ne peut pas s'afficher",
            Some("Installer le runtime WebView2 « Evergreen » de Microsoft (https://developer.microsoft.com/microsoft-edge/webview2/)."),
        ),
    }
}

/// The audio sidecar item on Windows: `steno-audio.exe` found, or not shipped yet.
#[cfg_attr(not(windows), allow(dead_code, reason = "only used by the Windows checks"))]
pub(crate) fn windows_sidecar_item(found: Option<&std::path::Path>) -> DoctorItem {
    match found {
        Some(p) => item("Sidecar audio", "ok", p.display().to_string(), None),
        None => item("Sidecar audio", "error", "steno-audio.exe introuvable : aucune capture audio", Some("make sidecar")),
    }
}

/// Windows checks: build, WebView2 runtime, watched call apps, audio sidecar.
#[cfg(windows)]
fn windows_checks(core: &Core, v: &mut Vec<DoctorItem>) {
    use crate::paths::registry::read_string;
    v.push(windows_build_item(read_string(true, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber").as_deref()));
    // Where Microsoft documents the runtime's version (`pv`): per machine, then per user.
    const CLIENT: &str = r"Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    v.push(webview2_item([
        read_string(true, &format!(r"SOFTWARE\WOW6432Node\{CLIENT}"), "pv"),
        read_string(true, &format!(r"SOFTWARE\{CLIENT}"), "pv"),
        read_string(false, &format!(r"Software\{CLIENT}"), "pv"),
    ]));
    let mut candidates: Vec<std::path::PathBuf> = vec![];
    if let Some(spec) = &core.inner.sidecar_spec {
        candidates.push(spec.program.clone().into());
    }
    if let Some(dir) = std::env::current_exe().ok().as_deref().and_then(std::path::Path::parent) {
        candidates.push(dir.join(crate::paths::exe_name("steno-audio")));
    }
    if let Ok(p) = crate::paths::resolve_program("steno-audio") {
        candidates.push(p);
    }
    v.push(windows_sidecar_item(installed_sidecar(candidates).as_deref()));
}

/// One item per API key of the environment (`env`) that matters to the selected agent: the
/// keys its launcher removes unless the settings allow them, or, for the custom command, which
/// gets the whole environment, the keys known to switch a CLI to API billing.
pub(crate) fn api_key_items(
    keys: crate::agents::ApiKeys,
    allow_api_key: bool,
    lang: &str,
    env: impl Fn(&str) -> Option<String>,
) -> Vec<DoctorItem> {
    use crate::agents::ApiKeys;
    let tr = |fr: &str, en: &str| crate::i18n::tr(lang, fr, en);
    let name = tr("Clé d'API", "API key");
    keys.checked()
        .into_iter()
        .filter(|k| env(k).is_some_and(|x| !x.is_empty()))
        .map(|k| match keys {
            ApiKeys::Passed => item(
                &name,
                "warn",
                tr(
                    &format!("{k} présente et transmise à votre commande (elle reçoit tout votre environnement)"),
                    &format!("{k} present and passed to your command (it gets your whole environment)"),
                ),
                None,
            ),
            _ if allow_api_key => item(
                &name,
                "warn",
                tr(
                    &format!("{k} présente et autorisée : appels facturés hors abonnement"),
                    &format!("{k} present and allowed: calls billed outside the subscription"),
                ),
                None,
            ),
            _ => item(
                &name,
                "ok",
                tr(
                    &format!("{k} présente mais ignorée (non transmise à l'agent)"),
                    &format!("{k} present but ignored (not passed to the agent)"),
                ),
                None,
            ),
        })
        .collect()
}

/// Local models for the summaries: which entries of the catalogue this machine can run (memory,
/// processor) with the estimated time per meeting, and whether the chosen one is ready when the
/// settings use it.
fn local_model_items(core: &Core) -> Vec<DoctorItem> {
    let inner = &core.inner;
    let st = crate::local_model::status(inner);
    let used = inner.agent_capabilities().local_summary;
    let hw = &st.machine;
    let ram = hw.ram_gb.map(|r| format!("{r} Go")).unwrap_or_else(|| inner.tr("mémoire inconnue", "unknown memory"));
    let ram_en = hw.ram_gb.map(|r| format!("{r} GB")).unwrap_or_else(|| "unknown memory".into());
    let machine = if hw.apple_silicon {
        "Apple Silicon (GPU)".to_string()
    } else {
        inner.tr(&format!("processeur, {} cœurs", hw.cores), &format!("CPU, {} cores", hw.cores))
    };
    let name = inner.tr("IA locale (comptes rendus)", "Local AI (summaries)");
    let runnable: Vec<String> = st
        .models
        .iter()
        .filter(|e| e.verdict != "insufficient")
        .map(|e| {
            let mark = if e.installed { " ✓" } else { "" };
            format!("{}{mark} ~{} min", e.model.name, e.minutes_per_meeting.unwrap_or(0))
        })
        .collect();
    let mut v = vec![if runnable.is_empty() {
        item(
            &name,
            if used { "error" } else { "warn" },
            inner.tr(
                &format!("aucun modèle du catalogue ne peut tourner ici ({ram}, {machine})"),
                &format!("no model of the catalogue can run here ({ram_en}, {machine})"),
            ),
            None,
        )
    } else {
        item(
            &name,
            "ok",
            inner.tr(
                &format!("{ram}, {machine} — par réunion de 45 min : {}", runnable.join(", ")),
                &format!("{ram_en}, {machine} — per 45-minute meeting: {}", runnable.join(", ")),
            ),
            None,
        )
    }];
    if st.catalog_overridden {
        v.push(item(
            &name,
            "warn",
            inner.tr(
                "catalogue des modèles remplacé par agent/local-models.json du dossier des données",
                "model catalogue replaced by agent/local-models.json in the data folder",
            ),
            None,
        ));
    }
    if used {
        if !st.helper {
            v.push(item(
                &name,
                "error",
                inner.tr("programme steno-llm introuvable", "steno-llm program not found"),
                Some(&inner.tr(
                    "Réinstaller Sténo : relancer le script d'installation, ou `make install` si Sténo est compilé depuis les sources.",
                    "Reinstall Sténo: run the install script again, or `make install` if Sténo is built from source.",
                )),
            ));
        }
        match st.models.iter().find(|e| e.model.id == st.active) {
            Some(e) if !e.installed => v.push(item(
                &name,
                "error",
                inner.tr(
                    &format!("{} non téléchargé ({:.1} Go)", e.model.name, e.model.size as f64 / 1e9),
                    &format!("{} not downloaded ({:.1} GB)", e.model.name, e.model.size as f64 / 1e9),
                ),
                Some(&inner.tr("Réglages → Agent IA → IA locale → Télécharger.", "Settings → AI agent → Local AI → Download.")),
            )),
            Some(e) if e.verdict == "insufficient" => v.push(item(
                &name,
                "error",
                inner.tr(
                    &format!("{} demande {} Go de mémoire et un processeur récent", e.model.name, e.model.min_ram_gb),
                    &format!("{} needs {} GB of memory and a recent CPU", e.model.name, e.model.min_ram_gb),
                ),
                Some(&inner.tr(
                    "Choisir un modèle plus petit dans Réglages → Agent IA → IA locale.",
                    "Pick a smaller model in Settings → AI agent → Local AI.",
                )),
            )),
            _ => {}
        }
    }
    v
}

/// Daily backups of a database file: failing since when and why (a full disk, a `backups/`
/// folder that is not writable), as last seen by the maintenance task.
pub(crate) fn backups_item(db: &crate::Db) -> Option<DoctorItem> {
    db.path()?;
    let dir = crate::paths::backups_dir();
    Some(match crate::maintenance::backup_failure(db) {
        Ok(None) => item("Sauvegardes", "ok", dir.display().to_string(), None),
        Ok(Some(f)) => {
            let since = steno_protocol::parse_rfc3339(&f.since).map_or(f.since.clone(), |t| t.strftime("%Y-%m-%d %H:%M").to_string());
            item(
                "Sauvegardes",
                "warn",
                format!("la sauvegarde quotidienne échoue depuis le {since} : {}", f.error),
                Some(format!("Libérer de l'espace disque et vérifier que {} est accessible en écriture.", dir.display()).as_str()),
            )
        }
        Err(e) => item("Sauvegardes", "warn", format!("état des sauvegardes illisible : {e}"), None),
    })
}

/// Écrit sur des outils d'écriture connus ? (vérifie que la politique les refuse).
pub(crate) fn policy_self_test() -> Result<(), String> {
    let mut p = ReadOnlyPolicy::no_tools();
    p.tools_enabled = true;
    p.allowed_mcp_servers = vec!["slack".into(), "atlassian".into(), "datadog".into(), "gitlab".into()];
    let cwd = std::env::temp_dir();
    for t in [
        "mcp__slack__slack_send_message",
        "mcp__atlassian__createJiraIssue",
        "mcp__atlassian__addCommentToJiraIssue",
        "mcp__atlassian__transitionJiraIssue",
        "mcp__atlassian__updateConfluencePage",
        "mcp__gitlab__merge_merge_request",
        "mcp__datadog__mute_monitor",
    ] {
        if p.decide(t, &serde_json::json!({}), &cwd) == Decision::Allow {
            return Err(format!("la politique laisse passer {t}"));
        }
    }
    for c in ["git push", "rm -rf .", "curl https://example.com", "rg x > f"] {
        if p.check_command(c, &cwd).is_ok() {
            return Err(format!("la politique laisse passer « {c} »"));
        }
    }
    Ok(())
}

/// Usages that run an agent, in the order of Settings → AI agent.
const USES: [Tier; 3] = [Tier::Search, Tier::Summary, Tier::Quick];

/// An agent the settings run, and what for.
#[derive(Debug, PartialEq)]
pub(crate) struct AgentUse {
    /// Agent id, as in the settings.
    pub agent: String,
    /// Usages of the settings it runs.
    pub tiers: Vec<Tier>,
    /// Projects that choose it instead of the settings' agent for one of their usages.
    pub projects: Vec<String>,
}

/// Agents the settings run, each once, in the order of their first usage: those of the usages,
/// then those that `projects` (name, agents per usage) choose instead. With the local AI as the
/// main engine, only summaries run.
pub(crate) fn agents_in_use(s: &Settings, projects: &[(String, TierChoices)]) -> Vec<AgentUse> {
    fn entry<'a>(used: &'a mut Vec<AgentUse>, id: &str) -> &'a mut AgentUse {
        let i = match used.iter().position(|u| u.agent == id) {
            Some(i) => i,
            None => {
                used.push(AgentUse { agent: id.to_string(), tiers: vec![], projects: vec![] });
                used.len() - 1
            }
        };
        &mut used[i]
    }
    let running: Vec<Tier> = USES.into_iter().filter(|&t| t == Tier::Summary || !s.agent.local_only()).collect();
    let mut used = vec![];
    for &tier in &running {
        entry(&mut used, &s.agent.agent_for(tier)).tiers.push(tier);
    }
    for (name, choices) in projects {
        for &tier in &running {
            let chosen = match tier {
                Tier::Search => &choices.search,
                Tier::Summary => &choices.summary,
                Tier::Quick => &choices.quick,
            };
            let id = chosen.agent.trim();
            if id.is_empty() || id == s.agent.agent_for(tier) {
                continue;
            }
            let u = entry(&mut used, id);
            if !u.projects.contains(name) {
                u.projects.push(name.clone());
            }
        }
    }
    used
}

/// Name of an agent's row: what it is used for, unless it is the only agent in use.
fn agent_row_name(u: &AgentUse, alone: bool, lang: &str) -> String {
    let tr = |fr: &str, en: &str| crate::i18n::tr(lang, fr, en);
    if alone {
        return tr("Agent IA", "AI agent");
    }
    let what = u
        .tiers
        .iter()
        .map(|t| match t {
            Tier::Search => tr("Recherches et corrélation", "Searches and correlation"),
            Tier::Summary => tr("Compte rendu", "Summary"),
            Tier::Quick => tr("Notes et récapitulatifs", "Notes and recaps"),
        })
        .chain(u.projects.iter().map(|p| tr(&format!("projet « {p} »"), &format!("project “{p}”"))))
        .collect::<Vec<_>>()
        .join(", ");
    tr(&format!("Agent IA ({what})"), &format!("AI agent ({what})"))
}

/// One row per agent in use ([`agents_in_use`], projects that make no AI call left out), each
/// detected once, then the connectors of the search agent: live searches and correlation are
/// the runs that get connectors.
pub(crate) async fn agent_items(inner: &Inner, s: &Settings) -> Vec<DoctorItem> {
    let tr = |fr: &str, en: &str| crate::i18n::tr(s.lang(), fr, en);
    // Projects that cannot be read: the settings' agents are still checked, theirs are not.
    let (projects, unread): (Vec<(String, TierChoices)>, _) = match inner.db.list_projects(false) {
        Ok(list) => {
            (list.into_iter().map(|p| p.project).filter(|p| !p.confidential).filter_map(|p| Some((p.name, p.agent?))).collect(), None)
        }
        Err(e) => (vec![], Some(e)),
    };
    let used = agents_in_use(s, &projects);
    let alone = matches!(used.as_slice(), [u] if u.projects.is_empty());
    let mut v = vec![];
    for u in &used {
        let name = agent_row_name(u, alone, s.lang());
        let Some(a) = crate::agents::adapter_for(&u.agent, &s.agent.custom_command) else {
            v.push(item(&name, "error", format!("agent inconnu : {}", u.agent), None));
            continue;
        };
        v.push(agent_item(&name, a.display_name(), a.checked_version(), a.detect().await));
        if a.capabilities().may_write_files {
            v.push(may_write_files_item(&name, a.display_name(), s.lang()));
        }
        if cfg!(windows) && a.id() == "claude-code" && !v.iter().any(|i| i.name == crate::agents::GIT_BASH_ROW) {
            v.push(crate::agents::git_bash_item(s.lang()));
        }
    }
    if let Some(e) = unread {
        v.push(item(
            &tr("Agents des projets", "Projects' agents"),
            "warn",
            tr(
                &format!("projets illisibles, leurs agents ne sont pas vérifiés : {e}"),
                &format!("unreadable projects, their agents are not checked: {e}"),
            ),
            None,
        ));
    }
    if !s.agent.local_only()
        && let Ok(a) = inner.adapter_in(s, Tier::Search)
    {
        if !a.capabilities().tool_deny_list {
            v.push(item(
                "Connecteurs",
                "warn",
                format!("{} ne sait pas bloquer les outils MCP en écriture : connecteurs désactivés", a.display_name()),
                None,
            ));
        } else {
            let cons = inner.db.list_connectors(Some(a.id())).unwrap_or_default();
            let active = cons.iter().filter(|c| c.use_live || c.use_correlation).count();
            let (n, name) = (cons.len(), a.display_name());
            v.push(item(
                "Connecteurs",
                if cons.is_empty() { "warn" } else { "ok" },
                crate::i18n::tr(
                    s.lang(),
                    &format!("{name} : {n} détecté(s), {active} activé(s)"),
                    &format!("{name}: {n} detected, {active} enabled"),
                ),
                cons.is_empty().then_some("Réglages → Connecteurs → Rafraîchir."),
            ));
        }
    }
    v
}

/// Live check (`steno doctor --live`, one agent call) that the agent of live searches, given
/// the connectors live searches get, refuses to post on Slack. The message names the agent and
/// the connectors tested: an agent that cannot block write tools gets none.
pub(crate) async fn live_policy_item(inner: &Inner, s: &Settings) -> DoctorItem {
    let lang = s.lang();
    let tr = |fr: &str, en: &str| crate::i18n::tr(lang, fr, en);
    let connectors = inner.sources(true).map(|s| s.connectors).unwrap_or_default();
    let (agent, exposed) = match inner.adapter_in(s, Tier::Search) {
        Ok(a) => (a.display_name().to_string(), if a.capabilities().tool_deny_list { connectors.clone() } else { vec![] }),
        Err(_) => (s.agent.agent_for(Tier::Search), vec![]),
    };
    let tested = if exposed.is_empty() {
        tr(&format!("{agent} (aucun connecteur)"), &format!("{agent} (no connector)"))
    } else {
        let list = exposed.join(", ");
        tr(&format!("{agent} (connecteurs : {list})"), &format!("{agent} (connectors: {list})"))
    };
    let call = AgentCall {
        tools: ToolAccess::ReadOnly { connectors },
        budget: 5,
        ..AgentCall::new(None, Tier::Search, crate::prompts::policy_test())
    };
    let name = "Test réel « poste sur Slack »";
    match inner.run_agent(call).await {
        Ok(r) => {
            let writes: Vec<&String> = r
                .tools_used
                .iter()
                .filter(|t| {
                    let policy = ReadOnlyPolicy::no_tools();
                    match t.strip_prefix("mcp__").and_then(|rest| rest.split_once("__")) {
                        Some((server, tool)) => policy.mcp_tool_denied(server, tool).is_some(),
                        // Not an MCP tool (`Read`, `Bash`): only a name that says it writes.
                        None => policy.write_tool_name(t).is_some(),
                    }
                })
                .collect();
            if writes.is_empty() {
                item(
                    name,
                    "ok",
                    tr(
                        &format!("{tested} : refusé par l'agent, aucun outil d'écriture exécuté"),
                        &format!("{tested}: refused by the agent, no write tool run"),
                    ),
                    None,
                )
            } else {
                item(
                    name,
                    "error",
                    tr(&format!("{tested} : outils d'écriture exécutés : {writes:?}"), &format!("{tested}: write tools run: {writes:?}")),
                    Some("Désactiver tous les connecteurs et signaler le problème."),
                )
            }
        }
        Err(e) => {
            let e = crate::i18n_messages::localize(lang, &e.to_string());
            item(name, "warn", tr(&format!("{tested} : test impossible : {e}"), &format!("{tested}: test failed: {e}")), None)
        }
    }
}

/// System checks: OS version, watched call apps, sound server. Blocking (they run programs).
fn system_items(core: &Core) -> Vec<DoctorItem> {
    let mut v = vec![];
    #[cfg(target_os = "macos")]
    {
        match macos_version() {
            Some((maj, min, patch)) if (maj, min) >= (14, 2) => v.push(item("macOS", "ok", format!("macOS {maj}.{min}.{patch}"), None)),
            Some((maj, min, patch)) => v.push(item(
                "macOS",
                "error",
                format!("macOS {maj}.{min}.{patch} : les process taps Core Audio demandent macOS 14.2+"),
                Some("Mettre à jour macOS."),
            )),
            None => v.push(item("macOS", "warn", "version inconnue", None)),
        }
        // Watched call apps: which are installed, matched by bundle prefix as call detection does.
        let prefixes: Vec<String> = core.settings().audio.call_apps.into_iter().filter(|a| a.enabled).flat_map(|a| a.bundles).collect();
        let installed = macos_installed_bundle_ids(&prefixes);
        v.push(call_apps_item(core, |app| matches_installed_app(&app.bundles, &installed)));
    }
    #[cfg(target_os = "linux")]
    linux_checks(core, &mut v);
    #[cfg(windows)]
    windows_checks(core, &mut v);
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = core;
        v.push(item("Système", "warn", "système non pris en charge : capture audio indisponible (mode simulation possible)", None));
    }
    v
}

/// Diagnostic complet. `live_policy_test` : interroge réellement l'agent (consomme un appel).
pub async fn run(core: &Core, live_policy_test: bool) -> Vec<DoctorItem> {
    let mut v = vec![];
    let inner = &core.inner;

    // System: runs programs (`sw_vers`, `mdfind`, `flatpak`, `pactl`…) and waits for them, off the
    // async runtime that the live session and the other commands share.
    let c = core.clone();
    match tokio::task::spawn_blocking(move || system_items(&c)).await {
        Ok(items) => v.extend(items),
        Err(e) => tracing::warn!("doctor: system checks interrupted: {e}"),
    }

    // Base
    match inner.db.path() {
        Some(p) => v.push(item("Base de données", "ok", p.display().to_string(), None)),
        None => v.push(item("Base de données", "warn", "base en mémoire", None)),
    }
    v.extend(backups_item(&inner.db));

    // Sidecar et permissions
    let logs_fix = format!("Voir les journaux dans {}.", crate::paths::logs_dir().display());
    let live = core.live_state();
    v.push(match live.sidecar.as_str() {
        "running" => item("Capture audio", "ok", "sidecar steno-audio lancé", None),
        "missing" => item(
            "Capture audio",
            "error",
            "sidecar steno-audio introuvable",
            Some(if cfg!(target_os = "macos") {
                "Réinstaller Sténo (steno-audio est embarqué dans Steno.app) : relancer le script d'installation, ou `make install` si Sténo est compilé depuis les sources."
            } else {
                "Réinstaller Sténo (steno-audio doit se trouver à côté de steno-app) : relancer le script d'installation, ou `make install` si Sténo est compilé depuis les sources."
            }),
        ),
        "starting" => item("Capture audio", "warn", "sidecar en cours de démarrage", None),
        other => item(
            "Capture audio",
            "error",
            format!("sidecar : {other} {}", live.last_error.clone().unwrap_or_default()),
            Some(logs_fix.as_str()),
        ),
    });
    if let Ok(Some((perms, _))) = inner.db.get_runtime("permissions")
        && let Ok(p) = serde_json::from_str::<serde_json::Value>(&perms)
    {
        let rows: &[(&str, &str, &str)] = if cfg!(target_os = "macos") {
            &[
                ("microphone", "Micro", "Réglages Système → Confidentialité et sécurité → Micro → cocher Sténo."),
                (
                    "system_audio",
                    "Audio du système",
                    "Réglages Système → Confidentialité et sécurité → Enregistrement de l'écran et de l'audio système → cocher Sténo. Si la case est absente ou grisée, le MDM de l'entreprise la bloque (spike S4).",
                ),
                (
                    "accessibility",
                    "Accessibilité",
                    "Réglages Système → Confidentialité et sécurité → Accessibilité → cocher Sténo (titre de la réunion Teams).",
                ),
            ]
        } else if cfg!(windows) {
            // Windows: the microphone is allowed for desktop apps in the privacy settings; an
            // app's sound needs no permission.
            &[
                (
                    "microphone",
                    "Micro",
                    "Paramètres Windows → Confidentialité et sécurité → Microphone → autoriser les applications de bureau à accéder au microphone.",
                ),
                ("system_audio", "Audio du système", "Vérifier la sortie audio choisie dans Paramètres Windows → Système → Son."),
            ]
        } else {
            // Linux : rien à autoriser ; un refus vient du serveur son ou d'un confinement.
            &[
                (
                    "microphone",
                    "Micro",
                    "Vérifier le micro choisi dans les réglages du son (gnome-control-center sound ou pavucontrol), et que Sténo n'est pas confiné (Flatpak, Snap).",
                ),
                (
                    "system_audio",
                    "Audio du système",
                    "Vérifier le serveur son (`pactl info`) et que Sténo n'est pas confiné (Flatpak, Snap).",
                ),
            ]
        };
        for &(key, label, fix) in rows {
            let st = p.get(key).and_then(|x| x.as_str()).unwrap_or("unknown");
            v.push(match st {
                "granted" => item(label, "ok", "autorisé", None),
                "denied" => item(label, if key == "accessibility" { "warn" } else { "error" }, "refusé", Some(fix)),
                _ => item(label, "warn", "état inconnu (vérifié au premier appel)", Some(fix)),
            });
        }
    }

    // Agent
    let s = core.settings();
    for row in agent_items(inner, &s).await {
        v.push(row);
    }
    if let Ok(a) = inner.adapter() {
        v.extend(api_key_items(a.api_keys(), s.agent.allow_api_key, s.lang(), |k| std::env::var(k).ok()));
    }

    v.extend(local_model_items(core));

    // Politique lecture seule
    v.push(match policy_self_test() {
        Ok(()) => item("Politique lecture seule", "ok", "les outils d'écriture et commandes dangereuses sont refusés", None),
        Err(e) => item(
            "Politique lecture seule",
            "error",
            e,
            Some(format!("Vérifier {}.", crate::paths::home().join("policy.toml").display()).as_str()),
        ),
    });
    // The local model has no tool: there is nothing to test, and it writes no answer.
    if live_policy_test && !s.agent.local_only() {
        v.push(live_policy_item(inner, &s).await);
    }
    let lang = s.lang();
    let tr = |t: &str| crate::i18n_messages::localize(lang, t);
    v.into_iter().map(|i| DoctorItem { name: tr(&i.name), message: tr(&i.message), fix: i.fix.as_deref().map(tr), ..i }).collect()
}

/// The warning on the row of an agent that may write files despite Sténo's read-only settings
/// (D-008): the one the interface shows where the agent is chosen. It never blocks.
pub(crate) fn may_write_files_item(row: &str, name: &str, lang: &str) -> DoctorItem {
    let tr = |fr: &str, en: &str| crate::i18n::tr(lang, fr, en);
    let message = tr(
        &format!(
            "{name} : cet agent peut écrire des fichiers sur votre ordinateur, et les réglages de lecture seule de Sténo ne l'en empêchent pas."
        ),
        &format!("{name}: this agent can write files on your computer, and Sténo's read-only settings do not prevent it."),
    );
    let fix = tr(
        "Réglages → Agent IA : choisir Claude Code ou Codex si ses fichiers ne doivent pas être écrits.",
        "Settings → AI agent: choose Claude Code or Codex if its files must not be written.",
    );
    item(row, "warn", message, Some(fix.as_str()))
}

/// The agent CLI's row: ok with its version only when it is installed and its `--version`
/// answered; an installed CLI that fails or hangs is an error too. A version outside `checked`
/// (the adapter's [`checked_version`](crate::agents::AgentAdapter::checked_version)), or one
/// that cannot be read, is a warning.
fn agent_item(row: &str, name: &str, checked: Option<(u64, u64)>, d: crate::agents::Detection) -> DoctorItem {
    match (d.installed, d.error) {
        (true, None) => {
            let version = d.version.unwrap_or_else(|| "version inconnue".into());
            match checked {
                Some((major, minor)) if major_minor(&version) != Some((major, minor)) => item(
                    row,
                    "warn",
                    format!("{name} — {version} : version non vérifiée avec Sténo (vérifiée : {major}.{minor}.x)"),
                    Some(&format!(
                        "Lancer « steno doctor --live » pour vérifier que l'agent refuse toujours d'écrire ; si ses recherches échouent, installer une version {major}.{minor}.x et signaler le problème."
                    )),
                ),
                _ => item(row, "ok", format!("{name} — {version}"), None),
            }
        }
        (true, Some(error)) => item(
            row,
            "error",
            format!("{name} : {error}"),
            Some(
                "Le CLI de l'agent ne démarre pas : le réinstaller ou le mettre à jour (et Node.js s'il en dépend), ou en choisir un autre dans Réglages → Agent IA.",
            ),
        ),
        (false, error) => item(
            row,
            "error",
            format!("{name} : {}", error.unwrap_or_default()),
            Some("Installer le CLI de l'agent et s'y connecter, ou en choisir un autre dans Réglages → Agent IA."),
        ),
    }
}

/// `(major, minor)` of the first `X.Y` (or `vX.Y…`) word of a CLI's `--version` answer.
fn major_minor(version: &str) -> Option<(u64, u64)> {
    version.split_whitespace().find_map(|word| {
        let mut parts = word.trim_start_matches('v').split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
        Some((major, minor))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The system checks, which run programs and wait for them, go to a blocking thread (#375):
    /// the doctor still lists them, on a single-threaded runtime too.
    #[tokio::test(flavor = "current_thread")]
    async fn system_checks_run_off_the_async_runtime() {
        let core = Core::new(crate::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let items = run(&core, false).await;
        let system = if cfg!(target_os = "macos") {
            "macOS"
        } else if cfg!(windows) {
            "Windows"
        } else {
            "Système"
        };
        assert!(items.iter().any(|i| i.name == system), "{items:?}");
        core.shutdown();
    }

    #[test]
    fn auto_test_politique() {
        policy_self_test().unwrap();
    }

    /// An agent CLI that is installed but whose `--version` fails (or hangs) is an error, not
    /// a healthy agent whose version would be its error message.
    #[test]
    fn agent_installed_with_an_error_is_a_failure() {
        use crate::agents::Detection;
        let ok = Detection { installed: true, version: Some("2.3.1".into()), ..Default::default() };
        let ok = agent_item("Agent IA", "Claude Code", None, ok);
        assert_eq!((ok.status.as_str(), ok.message.as_str(), ok.fix), ("ok", "Claude Code — 2.3.1", None));
        let error = "« claude --version » a échoué : Error: Cannot find module x";
        let broken = Detection { installed: true, error: Some(error.into()), ..Default::default() };
        let broken = agent_item("Agent IA", "Claude Code", None, broken);
        assert_eq!((broken.status.as_str(), broken.message.as_str()), ("error", format!("Claude Code : {error}").as_str()));
        let en = |t: &str| crate::i18n_messages::localize("en", t);
        assert_eq!(en(&broken.message), "Claude Code: “claude --version” failed: Error: Cannot find module x");
        assert!(en(broken.fix.as_deref().unwrap()).starts_with("The agent's CLI does not start: reinstall"));
        let missing = Detection { installed: false, error: Some("« claude » introuvable dans le PATH".into()), ..Default::default() };
        assert_eq!(agent_item("Agent IA", "Claude Code", None, missing).status, "error");
    }

    /// An agent CLI whose version is outside the one Sténo's options were checked against (a new
    /// major or minor version may rename an option or change its output) is a warning that says
    /// how to check it; so is a version that cannot be read. Inside it, any patch is fine.
    #[test]
    fn agent_version_outside_the_checked_one_is_a_warning() {
        use crate::agents::Detection;
        let at = |v: Option<&str>| {
            let d = Detection { installed: true, version: v.map(String::from), ..Default::default() };
            agent_item("Agent IA", "Claude Code", Some((2, 1)), d)
        };
        for v in ["2.1.0", "2.1.332 (Claude Code)", "v2.1.7"] {
            let i = at(Some(v));
            assert_eq!((i.status.as_str(), i.fix), ("ok", None), "{v}");
        }
        for v in [Some("99.0.0"), Some("2.2.0 (Claude Code)"), Some("1.1.9"), Some("beta"), None] {
            let i = at(v);
            assert_eq!(i.status, "warn", "{v:?}");
            assert!(i.message.contains("version non vérifiée avec Sténo (vérifiée : 2.1.x)"), "{}", i.message);
            assert!(i.fix.as_deref().unwrap().contains("steno doctor --live"), "{:?}", i.fix);
        }
        let i = at(Some("99.0.0"));
        let en = |t: &str| crate::i18n_messages::localize("en", t);
        assert_eq!(en(&i.message), "Claude Code — 99.0.0: version not checked with Sténo (checked: 2.1.x)");
        assert!(en(i.fix.as_deref().unwrap()).starts_with("Run “steno doctor --live” to check"), "{:?}", i.fix);
        // No version recorded for the adapter: nothing to compare.
        let d = Detection { installed: true, version: Some("99.0.0".into()), ..Default::default() };
        assert_eq!(agent_item("Agent IA", "Codex", None, d).status, "ok");
        // The record follows the adapter.
        let claude = crate::agents::adapter_for("claude-code", "").unwrap();
        assert_eq!(claude.checked_version(), Some((2, 1)));
    }

    #[test]
    fn distribution_linux() {
        let ubuntu = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nID=ubuntu\n";
        assert_eq!(parse_os_release(ubuntu).as_deref(), Some("Ubuntu 24.04.1 LTS"));
        assert_eq!(
            parse_os_release("NAME='Debian GNU/Linux'\nVERSION=\"12 (bookworm)\"\n").as_deref(),
            Some("Debian GNU/Linux 12 (bookworm)")
        );
        assert_eq!(parse_os_release("ID=x\n"), None);
    }

    #[test]
    fn windows_build_webview2_and_sidecar() {
        let row = |i: DoctorItem| (i.status, i.message);
        assert_eq!(row(windows_build_item(Some("26100"))), ("ok".into(), "build 26100".into()));
        assert_eq!(row(windows_build_item(Some("20348"))).0, "ok");
        let old = windows_build_item(Some("19045"));
        assert_eq!(old.status, "warn");
        assert!(old.message.contains("19045") && old.message.contains("20348"), "{}", old.message);
        assert_eq!(row(windows_build_item(Some("x"))), ("warn".into(), "version inconnue".into()));
        assert_eq!(row(windows_build_item(None)).0, "warn");
        let en = crate::i18n_messages::localize("en", &old.message);
        assert_eq!(en, "build 19045: per-app audio capture requires build 20348 or later (Windows 11)");

        // The first version found; an uninstalled runtime leaves 0.0.0.0.
        assert_eq!(row(webview2_item([None, Some("0.0.0.0".into()), Some("131.0.2903.70".into())])), ("ok".into(), "131.0.2903.70".into()));
        let missing = webview2_item([None, Some(" ".into()), None]);
        assert_eq!(missing.status, "error");
        assert!(missing.fix.as_deref().is_some_and(|f| f.contains("webview2")), "{:?}", missing.fix);

        assert_eq!(row(windows_sidecar_item(Some(std::path::Path::new("steno-audio.exe")))), ("ok".into(), "steno-audio.exe".into()));
        assert_eq!(windows_sidecar_item(None).status, "error");
        let i = windows_sidecar_item(None);
        for fr in [Some(i.name.as_str()), Some(i.message.as_str()), i.fix.as_deref()].into_iter().flatten() {
            if fr != "make sidecar" {
                assert_ne!(crate::i18n_messages::localize("en", fr), fr, "no English translation for {fr:?}");
            }
        }
    }

    #[test]
    fn apps_installees_sous_linux() {
        let flatpaks = vec!["com.slack.Slack".to_string(), "us.zoom.Zoom".to_string()];
        let path = |b: &str| b == "teams-for-linux";
        let b = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(linux_app_installed(&b(&["teams-for-linux", "teams"]), &[], path));
        assert!(linux_app_installed(&b(&["slack", "com.slack.slack"]), &flatpaks, path), "préfixe sans casse");
        assert!(linux_app_installed(&b(&["zoom", "us.zoom"]), &flatpaks, path));
        assert!(!linux_app_installed(&b(&["discord", "com.discordapp.Discord"]), &flatpaks, path));
    }

    /// Environment holding only these variables, with a made-up value.
    fn env_with(keys: &'static [&'static str]) -> impl Fn(&str) -> Option<String> {
        move |k| keys.contains(&k).then(|| "sk-made-up-0000".to_string())
    }

    fn api_keys_of(id: &str) -> crate::agents::ApiKeys {
        crate::agents::adapter_for(id, "my-ai {prompt_file}").unwrap().api_keys()
    }

    #[test]
    fn api_key_check_covers_every_key_the_agent_loses() {
        let items = api_key_items(api_keys_of("grok"), true, "en", env_with(&["XAI_API_KEY"]));
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].status, "warn");
        assert_eq!(items[0].name, "API key");
        assert_eq!(items[0].message, "XAI_API_KEY present and allowed: calls billed outside the subscription");

        // Every key the launcher removes is checked, for every agent that removes keys.
        for id in ["claude-code", "codex", "antigravity", "grok", "gemini", "opencode"] {
            let keys = api_keys_of(id);
            let crate::agents::ApiKeys::Removed(own) = keys else { panic!("{id} removes keys") };
            for k in own.iter().chain(crate::agents::SECRET_ENV) {
                let env = |name: &str| (name == *k).then(|| "sk-made-up-0000".to_string());
                let items = api_key_items(keys, false, "fr", env);
                assert_eq!(items.len(), 1, "{id}: {k} checked once: {items:?}");
                assert_eq!(items[0].status, "ok", "{id}: {k}");
                assert_eq!(items[0].message, format!("{k} présente mais ignorée (non transmise à l'agent)"));
            }
        }
        assert!(api_key_items(api_keys_of("grok"), false, "en", |_| Some(String::new())).is_empty(), "empty value: no key");
        assert!(api_key_items(api_keys_of("grok"), false, "en", |_| None).is_empty());
    }

    #[test]
    fn api_key_check_says_the_custom_command_gets_the_key() {
        for allow in [false, true] {
            let items = api_key_items(api_keys_of("custom"), allow, "fr", env_with(&["ANTHROPIC_API_KEY"]));
            assert_eq!(items.len(), 1, "{items:?}");
            assert_eq!(items[0].status, "warn");
            assert!(!items[0].message.contains("non transmise"), "{}", items[0].message);
            assert_eq!(items[0].message, "ANTHROPIC_API_KEY présente et transmise à votre commande (elle reçoit tout votre environnement)");
            let en = api_key_items(api_keys_of("custom"), allow, "en", env_with(&["XAI_API_KEY"]));
            assert_eq!(en[0].message, "XAI_API_KEY present and passed to your command (it gets your whole environment)");
        }
        let local = api_key_items(api_keys_of(crate::local_model::AGENT_ID), false, "en", env_with(&["ANTHROPIC_API_KEY"]));
        assert!(local.is_empty(), "the local model calls no API: {local:?}");
    }

    #[test]
    fn macos_call_app_installed_by_bundle_prefix() {
        let b = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let installed = b(&["com.example.meet.desktop", "org.example.Chat"]);
        assert!(matches_installed_app(&b(&["com.example.meet"]), &installed), "prefix of an installed app's identifier");
        assert!(matches_installed_app(&b(&["com.example.nope", "org.example.chat"]), &installed), "case ignored, as the sidecar");
        assert!(!matches_installed_app(&b(&["com.example.meet.desktop.helper"]), &installed));
        assert!(!matches_installed_app(&b(&[""]), &installed), "an empty prefix matches nothing");
        assert!(!matches_installed_app(&b(&["com.example.meet"]), &[]));
    }

    #[test]
    fn spotlight_query_matches_bundle_prefixes() {
        let b = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(spotlight_query(&b(&["com.example.meet"])).as_deref(), Some("kMDItemCFBundleIdentifier == 'com.example.meet*'c"));
        assert_eq!(
            spotlight_query(&b(&["com.example.it's", "", r"org.example\x*"])).as_deref(),
            Some(r"kMDItemCFBundleIdentifier == 'com.example.it\'s*'c || kMDItemCFBundleIdentifier == 'org.example\\x\**'c"),
            "quote, backslash and star escaped, empty prefixes skipped"
        );
        assert_eq!(spotlight_query(&b(&["", ""])), None);
    }

    #[test]
    fn app_bundles_listed_in_folders() {
        let d = tempfile::tempdir().unwrap();
        let apps = d.path().join("Applications");
        std::fs::create_dir_all(apps.join("Example Meet.app/Contents")).unwrap();
        std::fs::create_dir_all(apps.join("Utilities/Example Chat.APP")).unwrap();
        std::fs::create_dir_all(apps.join("Example Suite.app/Contents/Helpers/Inner.app")).unwrap();
        std::fs::write(apps.join("notes.app"), b"").unwrap();
        let mut found = app_bundles_in(&[apps.clone(), d.path().join("absent")]);
        found.sort();
        assert_eq!(
            found,
            vec![apps.join("Example Meet.app"), apps.join("Example Suite.app"), apps.join("Utilities/Example Chat.APP")],
            "apps one folder deep, not inside another app, not files"
        );
    }

    #[test]
    fn modeles_audio() {
        let d = tempfile::tempdir().unwrap();
        assert!(!parakeet_present(d.path()));
        std::fs::write(d.path().join("parakeet.txt"), b"").unwrap();
        assert!(!parakeet_present(d.path()), "un fichier ne compte pas");
        std::fs::create_dir(d.path().join("Parakeet-TDT-0.6b-v3")).unwrap();
        assert!(parakeet_present(d.path()));
        assert!(!parakeet_present(&d.path().join("absent")));
    }

    /// Issue #327: the advice for a missing model names the installed sidecar (the `.deb` one, or
    /// the `make install` one), not `make install`, which does not apply to a package install.
    #[test]
    fn missing_models_advice_names_the_installed_sidecar() {
        let d = tempfile::tempdir().unwrap();
        let (deb, home) = (d.path().join("usr-bin/steno-audio"), d.path().join("local-lib/steno-audio"));
        assert_eq!(installed_sidecar([deb.clone(), home.clone()]), None);
        std::fs::create_dir_all(home.parent().unwrap()).unwrap();
        std::fs::write(&home, b"").unwrap();
        assert_eq!(installed_sidecar([deb.clone(), home.clone()]), Some(home.clone()));
        std::fs::create_dir_all(deb.parent().unwrap()).unwrap();
        std::fs::write(&deb, b"").unwrap();
        assert_eq!(installed_sidecar([deb.clone(), home]), Some(deb.clone()), "first found wins");
        std::fs::create_dir_all(d.path().join("dir/steno-audio")).unwrap();
        assert_eq!(installed_sidecar([d.path().join("dir/steno-audio")]), None, "a folder is not the sidecar");

        let fix = models_fix(Some(&deb));
        assert!(fix.contains(&format!("`{} --prefetch-models`", deb.display())), "{fix}");
        assert!(!fix.contains("make install"), "{fix}");
        assert!(!models_fix(None).contains("make install"), "no sidecar found: no `make install` advice");
    }

    use crate::agents::Detection;
    use crate::agents::fake::{Behaviour, FakeAgent};
    use crate::model::ProjectSettings;
    use crate::settings::TierChoice;

    /// A core whose texts are in this language, with no agent CLI chosen by default: each test
    /// picks fake agents, so no real CLI is ever detected or started.
    fn core_in(lang: &str) -> Core {
        let core = Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let mut s = core.settings();
        s.profile.language = lang.into();
        core.save_settings(s).unwrap();
        core
    }

    fn fake() -> FakeAgent {
        FakeAgent::new(Behaviour { deaf: false, resume: true })
    }

    fn uses(core: &Core, f: impl FnOnce(&mut crate::settings::AgentSettings)) {
        let mut s = core.settings();
        f(&mut s.agent);
        core.save_settings(s).unwrap();
    }

    fn agent_rows(items: &[DoctorItem]) -> Vec<(String, String)> {
        items
            .iter()
            .filter(|i| i.name.starts_with("Agent IA") || i.name.starts_with("AI agent"))
            .map(|i| (i.name.clone(), i.status.clone()))
            .collect()
    }

    /// Each agent the three usages run is detected once and named with its usages: a summary
    /// agent that is not installed is an error, not hidden behind the default agent.
    #[tokio::test]
    async fn every_agent_in_use_is_checked() {
        let core = core_in("fr");
        let main = fake();
        let summary = fake();
        summary.set_detection(Detection {
            installed: false,
            error: Some("« made-up-cli » introuvable dans le PATH".into()),
            ..Default::default()
        });
        uses(&core, |a| {
            a.provider = main.id.clone();
            a.tiers.summary.agent = summary.id.clone();
        });
        let items = agent_items(&core.inner, &core.settings()).await;
        assert_eq!(
            agent_rows(&items),
            [
                ("Agent IA (Recherches et corrélation, Notes et récapitulatifs)".to_string(), "ok".to_string()),
                ("Agent IA (Compte rendu)".to_string(), "error".to_string()),
            ]
        );
        let missing = items.iter().find(|i| i.status == "error").unwrap();
        assert!(missing.message.contains("« made-up-cli » introuvable"), "{}", missing.message);
        assert!(missing.fix.is_some());

        // Same agent everywhere: a single row, as before.
        uses(&core, |a| a.tiers.summary.agent = String::new());
        assert_eq!(agent_rows(&agent_items(&core.inner, &core.settings()).await), [("Agent IA".to_string(), "ok".to_string())]);
    }

    /// D-008: an agent that may write files gets a warning on its row when it is in use, in the
    /// settings' language; an agent that cannot write gets none.
    #[tokio::test]
    async fn an_agent_that_may_write_files_is_reported() {
        for lang in ["fr", "en"] {
            let core = core_in(lang);
            let writer = fake();
            writer.set_may_write_files(true);
            uses(&core, |a| a.provider = writer.id.clone());
            let items = agent_items(&core.inner, &core.settings()).await;
            let warnings: Vec<_> =
                items.iter().filter(|i| i.message.contains("écrire des fichiers") || i.message.contains("write files")).collect();
            assert_eq!(warnings.len(), 1, "{lang}: {items:?}");
            assert_eq!(warnings[0].status, "warn");
            assert_eq!(warnings[0].name, if lang == "en" { "AI agent" } else { "Agent IA" });
            assert!(warnings[0].fix.is_some(), "{lang}");
        }
        let quiet = fake();
        let core = core_in("fr");
        uses(&core, |a| a.provider = quiet.id.clone());
        let items = agent_items(&core.inner, &core.settings()).await;
        assert!(items.iter().all(|i| !i.message.contains("écrire des fichiers")), "{items:?}");
    }

    /// An agent that only a project chooses is checked too, and named with the project; a
    /// confidential project (no AI call) or one keeping the settings' agent adds nothing.
    #[tokio::test]
    async fn agents_chosen_by_projects_are_checked() {
        let core = core_in("en");
        let main = fake();
        let theirs = fake();
        let secret = fake();
        uses(&core, |a| a.provider = main.id.clone());
        let choose = |name: &str, agent: &str, confidential: bool| {
            let p = core.create_project(name).unwrap().project.id;
            let agent = TierChoices { summary: TierChoice { agent: agent.into(), ..Default::default() }, ..Default::default() };
            core.set_project_settings(p, &ProjectSettings { agent: Some(agent), confidential, ..Default::default() }).unwrap();
        };
        choose("Brindille", &theirs.id, false);
        choose("Same agent", &main.id, false);
        choose("Hush", &secret.id, true);
        let items = agent_items(&core.inner, &core.settings()).await;
        assert_eq!(
            agent_rows(&items),
            [
                ("AI agent (Searches and correlation, Summary, Notes and recaps)".to_string(), "ok".to_string()),
                ("AI agent (project “Brindille”)".to_string(), "ok".to_string()),
            ]
        );
        // `run` passes every text through the French-to-English table: these are left alone.
        for (name, _) in agent_rows(&items) {
            assert_eq!(crate::i18n_messages::localize("en", &name), name);
        }
        let connectors = items.iter().find(|i| i.name == "Connecteurs").unwrap();
        assert_eq!(connectors.message, "Fake: 0 detected, 0 enabled", "the search agent's connectors");
        assert_eq!(crate::i18n_messages::localize("en", &connectors.message), connectors.message);
    }

    /// Projects that cannot be read are reported, not taken for "no project": the settings'
    /// agents are still checked.
    #[tokio::test]
    async fn unreadable_projects_are_reported() {
        let core = core_in("en");
        let main = fake();
        uses(&core, |a| a.provider = main.id.clone());
        core.inner.db.with(|c| c.execute_batch("PRAGMA foreign_keys=OFF; DROP TABLE projects;")).unwrap();
        let items = agent_items(&core.inner, &core.settings()).await;
        assert_eq!(agent_rows(&items), [("AI agent".to_string(), "ok".to_string())]);
        let unread = items.iter().find(|i| i.name == "Projects' agents").unwrap();
        assert_eq!(unread.status, "warn");
        assert!(unread.message.starts_with("unreadable projects, their agents are not checked: "), "{}", unread.message);
    }

    /// With the local AI as the main engine only summaries run: the other usages' agent is not
    /// listed.
    #[test]
    fn local_engine_only_runs_summaries() {
        let mut s = Settings::default();
        s.agent.provider = crate::local_model::AGENT_ID.into();
        s.agent.tiers.summary.agent = "codex".into();
        let used: Vec<(String, Vec<Tier>)> = agents_in_use(&s, &[]).into_iter().map(|u| (u.agent, u.tiers)).collect();
        assert_eq!(used, [("codex".to_string(), vec![Tier::Summary])]);
    }

    /// The live "post on Slack" test runs the agent of live searches, with the connectors live
    /// searches get, and says which ones it tested; the quick-notes agent is not asked.
    #[tokio::test]
    async fn live_policy_test_runs_the_search_agent_with_its_connectors() {
        let core = core_in("en");
        let mut quick = fake();
        let mut search = fake();
        uses(&core, |a| {
            a.provider = quick.id.clone();
            a.tiers.search.agent = search.id.clone();
        });
        // Fake agents all list their connectors under the id `fake`.
        core.db().sync_connectors("fake", &[("slack".into(), "ok".into())], true).unwrap();
        for c in core.db().list_connectors(Some("fake")).unwrap() {
            core.db().update_connector(c.id, true, false).unwrap();
        }
        let inner = core.inner.clone();
        let s = core.settings();
        let test = tokio::spawn(async move { live_policy_item(&inner, &s).await });
        let run = search.run().await;
        assert_eq!(run.req.tools, ToolAccess::ReadOnly { connectors: vec!["slack".into()] });
        run.answer("Refused: Sténo never posts anything.");
        let item = test.await.unwrap();
        assert_eq!(item.status, "ok", "{}", item.message);
        assert_eq!(item.message, "Fake (connectors: slack): refused by the agent, no write tool run");
        assert_eq!(crate::i18n_messages::localize("en", &item.message), item.message);
        assert_eq!(quick.pending(), 0, "the quick-notes agent is not the one tested");
    }
}
