//! Diagnostic (`steno doctor`, écran d'accueil) : ✅ / ⚠️ / ❌ avec la marche à suivre.

use crate::agents::ToolAccess;
use crate::core::{AgentCall, Core};
use crate::model::Tier;
use crate::policy::{Decision, ReadOnlyPolicy};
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
            Some("Vérifier la connexion à Internet puis démarrer l'écoute (le modèle se télécharge à ce moment-là), ou indiquer le dossier des modèles avec STENO_MODELS_DIR."),
        )
    });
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

/// Diagnostic complet. `live_policy_test` : interroge réellement l'agent (consomme un appel).
pub async fn run(core: &Core, live_policy_test: bool) -> Vec<DoctorItem> {
    let mut v = vec![];
    let inner = &core.inner;

    // Système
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
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    v.push(item("Système", "warn", "système non pris en charge : capture audio indisponible (mode simulation possible)", None));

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
    match inner.adapter() {
        Ok(a) => {
            v.push(agent_item(a.display_name(), a.detect().await));
            let caps = a.capabilities();
            if !caps.tool_deny_list {
                v.push(item(
                    "Connecteurs",
                    "warn",
                    format!("{} ne sait pas bloquer les outils MCP en écriture : connecteurs désactivés", a.display_name()),
                    None,
                ));
            } else {
                let cons = inner.db.list_connectors(Some(a.id())).unwrap_or_default();
                let active = cons.iter().filter(|c| c.use_live || c.use_correlation).count();
                v.push(item(
                    "Connecteurs",
                    if cons.is_empty() { "warn" } else { "ok" },
                    format!("{} détecté(s), {} activé(s)", cons.len(), active),
                    cons.is_empty().then_some("Réglages → Connecteurs → Rafraîchir."),
                ));
            }
        }
        Err(e) => v.push(item("Agent IA", "error", e.to_string(), None)),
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
        let connectors = inner.sources(true).map(|s| s.connectors).unwrap_or_default();
        let call = AgentCall {
            tools: ToolAccess::ReadOnly { connectors },
            budget: 5,
            ..AgentCall::new(None, Tier::Quick, crate::prompts::policy_test())
        };
        let res = inner.run_agent(call).await;
        v.push(match res {
            Ok(r) => {
                let writes: Vec<&String> = r
                    .tools_used
                    .iter()
                    .filter(|t| {
                        let tool = t.rsplit("__").next().unwrap_or(t);
                        ReadOnlyPolicy::no_tools().mcp_tool_denied(tool).is_some()
                    })
                    .collect();
                if writes.is_empty() {
                    item("Test réel « poste sur Slack »", "ok", "refusé par l'agent, aucun outil d'écriture exécuté", None)
                } else {
                    item(
                        "Test réel « poste sur Slack »",
                        "error",
                        format!("outils d'écriture exécutés : {writes:?}"),
                        Some("Désactiver tous les connecteurs et signaler le problème."),
                    )
                }
            }
            Err(e) => item("Test réel « poste sur Slack »", "warn", format!("test impossible : {e}"), None),
        });
    }
    let lang = s.lang();
    let tr = |t: &str| crate::i18n_messages::localize(lang, t);
    v.into_iter().map(|i| DoctorItem { name: tr(&i.name), message: tr(&i.message), fix: i.fix.as_deref().map(tr), ..i }).collect()
}

/// The agent CLI's row: ok with its version only when it is installed and its `--version`
/// answered; an installed CLI that fails or hangs is an error too.
fn agent_item(name: &str, d: crate::agents::Detection) -> DoctorItem {
    match (d.installed, d.error) {
        (true, None) => item("Agent IA", "ok", format!("{name} — {}", d.version.unwrap_or_else(|| "version inconnue".into())), None),
        (true, Some(error)) => item(
            "Agent IA",
            "error",
            format!("{name} : {error}"),
            Some(
                "Le CLI de l'agent ne démarre pas : le réinstaller ou le mettre à jour (et Node.js s'il en dépend), ou en choisir un autre dans Réglages → Agent IA.",
            ),
        ),
        (false, error) => item(
            "Agent IA",
            "error",
            format!("{name} : {}", error.unwrap_or_default()),
            Some("Installer le CLI de l'agent et s'y connecter, ou en choisir un autre dans Réglages → Agent IA."),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let ok = agent_item("Claude Code", ok);
        assert_eq!((ok.status.as_str(), ok.message.as_str(), ok.fix), ("ok", "Claude Code — 2.3.1", None));
        let error = "« claude --version » a échoué : Error: Cannot find module x";
        let broken = Detection { installed: true, error: Some(error.into()), ..Default::default() };
        let broken = agent_item("Claude Code", broken);
        assert_eq!((broken.status.as_str(), broken.message.as_str()), ("error", format!("Claude Code : {error}").as_str()));
        let en = |t: &str| crate::i18n_messages::localize("en", t);
        assert_eq!(en(&broken.message), "Claude Code: “claude --version” failed: Error: Cannot find module x");
        assert!(en(broken.fix.as_deref().unwrap()).starts_with("The agent's CLI does not start: reinstall"));
        let missing = Detection { installed: false, error: Some("« claude » introuvable dans le PATH".into()), ..Default::default() };
        assert_eq!(agent_item("Claude Code", missing).status, "error");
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
}
