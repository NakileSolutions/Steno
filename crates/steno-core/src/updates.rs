//! Mises à jour : détection des nouvelles versions publiées sur GitHub et installation.
//!
//! On lit la dernière version publiée (API GitHub, sans authentification ni donnée envoyée),
//! puis, à la demande ou automatiquement, on l'installe de l'une de deux façons :
//! - **depuis les sources**, si Sténo a été compilé ici (`make install`) et que le clone est
//!   utilisable : on l'amène sur le tag de la version et on relance `make install` ;
//! - sinon, **version précompilée** : `scripts/install.sh` (embarqué dans ce binaire, donc la
//!   version installée, déjà vérifiée) télécharge le paquet de la release, vérifie son
//!   attestation GitHub (dépôt, workflow de release, tag) et l'installe ; sur macOS, l'app est
//!   signée sur place avec l'identité locale « Steno Local Signing ».
//!
//! L'app installée est remplacée à la fin seulement : un échec laisse la version courante en
//! place. Le redémarrage reste à l'initiative de l'utilisateur (jamais pendant une réunion).

use crate::core::Inner;
use crate::events::CoreEvent;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

/// Dépôt public dont on suit les versions.
pub const REPO: &str = "NakileSolutions/Steno";
/// Version de ce binaire.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// État des mises à jour, tel qu'affiché par l'interface (`steno://update`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct UpdateStatus {
    pub current: String,
    /// Dernière version publiée (sans le « v »), si connue.
    pub latest: Option<String>,
    /// Une version plus récente que `current` est publiée.
    pub available: bool,
    /// Page de la version (notes), notes en Markdown, date de publication.
    pub url: Option<String>,
    pub notes: Option<String>,
    pub published_at: Option<String>,
    pub checked_at: Option<String>,
    /// `idle | checking | installing | installed | error`.
    pub state: String,
    /// Dernier message (erreur, ou raison pour laquelle l'installation automatique est impossible).
    pub message: Option<String>,
    /// Dossier des sources utilisé pour l'installation, s'il est utilisable.
    pub source_dir: Option<String>,
    /// L'installation depuis l'app est possible (sources trouvées et propres).
    pub can_install: bool,
    /// Journal de la dernière installation.
    pub log_path: Option<String>,
}

/// Compare deux versions `x.y.z` (suffixes ignorés). `true` si `a` est plus récente que `b`.
pub fn newer(a: &str, b: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        v.trim().trim_start_matches('v').split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect()
    }
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    html_url: Option<String>,
    body: Option<String>,
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// Interprète la réponse de `GET /repos/{REPO}/releases/latest`.
fn parse_release(json: &str) -> Result<Option<Release>> {
    let r: Release = serde_json::from_str(json).context("réponse GitHub illisible")?;
    Ok((!r.draft && !r.prerelease).then_some(r))
}

/// Dernière version publiée. `Ok(None)` : aucune version publiée.
fn fetch_latest() -> Result<Option<Release>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let curl = which::which("curl").or_else(|_| which::which_in("curl", Some(build_path()), std::env::temp_dir()));
    let out = Command::new(curl.context("curl introuvable")?)
        .args(["-sS", "--max-time", "20", "-w", "\n%{http_code}"])
        .args(["-H", "Accept: application/vnd.github+json", "-H", "User-Agent: steno-updater"])
        .arg(&url)
        .output()
        .context("curl introuvable")?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let (body, code) = text.rsplit_once('\n').unwrap_or((text.as_str(), ""));
    match code.trim() {
        "200" => parse_release(body),
        "404" => Ok(None),
        "" => bail!("GitHub injoignable : {}", String::from_utf8_lossy(&out.stderr).trim()),
        c => bail!("GitHub a répondu {c}"),
    }
}

/// Dossier des sources : `STENO_SOURCE_DIR`, sinon le clone dans lequel ce binaire a été compilé.
pub fn source_dir() -> Option<PathBuf> {
    let dir = std::env::var("STENO_SOURCE_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    let dir = dir.canonicalize().ok()?;
    (dir.join(".git").exists() && dir.join("Makefile").exists()).then_some(dir)
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().context("git introuvable")?;
    if !out.status.success() {
        bail!("git {} : {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Raison pour laquelle les sources ne peuvent pas être mises à jour automatiquement.
pub fn install_blocker(dir: Option<&Path>) -> Option<String> {
    let Some(dir) = dir else {
        return Some("dossier des sources introuvable (Sténo a-t-il été installé avec `make install` ?)".into());
    };
    let mut missing = missing_tools(&build_path());
    if cfg!(target_os = "macos") && !xcode_tools_present() {
        missing.push("Xcode developer tools: xcode-select --install");
    }
    if !missing.is_empty() {
        return Some(format!(
            "outils manquants pour compiler : {} — installez-les, ou mettez à jour à la main (README)",
            missing.join(" ; ")
        ));
    }
    match git(dir, &["status", "--porcelain", "--untracked-files=no"]) {
        Ok(s) if !s.is_empty() => Some("les sources contiennent des modifications locales : mettez à jour à la main".into()),
        Ok(_) => match git(dir, &["symbolic-ref", "-q", "--short", "HEAD"]) {
            Ok(b) if b != "main" => Some(format!("les sources sont sur la branche « {b} » : mettez à jour à la main")),
            _ => None,
        },
        Err(e) => Some(format!("sources illisibles : {e:#}")),
    }
}

/// macOS: `/usr/bin/swift` and `/usr/bin/make` exist even without the developer tools (they
/// only open the install dialog), so ask `xcode-select` where the tools are.
fn xcode_tools_present() -> bool {
    Command::new("xcode-select")
        .arg("-p")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Known causes of a failed installation: (strings to look for in the log, message to show).
/// The message says what went wrong and what to do; `{}` is the log path. Most specific first.
const FAILURE_CAUSES: &[(&[&str], &str)] = &[
    (
        &["the GitHub CLI (gh) is needed"],
        "Installation en échec : le CLI GitHub (gh) est nécessaire pour vérifier la version téléchargée. Installez-le (macOS : brew install gh ; Linux : sudo apt install gh), puis réessayez (journal : {})",
    ),
    (
        &["verification failed:", "attestation of", "is missing from the release"],
        "Installation en échec : la version téléchargée n'a pas passé la vérification de son origine, rien n'a été installé. Réessayez plus tard ; si cela persiste, signalez-le sur GitHub (journal : {})",
    ),
    (
        &["Not authorized", "Request dismissed", "Error executing command as another user"],
        "Installation en échec : l'autorisation administrateur a été refusée ou annulée. Réessayez et validez la demande de mot de passe (journal : {})",
    ),
    (
        &["xcrun: error", "xcode-select: error", "invalid active developer path", "missing DEVELOPER_DIR"],
        "Installation en échec : les outils de développement Xcode sont absents ou cassés. Lancez « xcode-select --install » dans le Terminal, puis réessayez (journal : {})",
    ),
    (
        &["No space left on device", "ENOSPC"],
        "Installation en échec : le disque est plein. Libérez quelques Go (la compilation en a besoin), puis réessayez (journal : {})",
    ),
    (
        &["linker `cc` not found", "cc: not found", "no acceptable C compiler"],
        "Installation en échec : aucun compilateur C. Installez-le (Linux : sudo apt install build-essential ; macOS : xcode-select --install), puis réessayez (journal : {})",
    ),
    (
        &["was not found in the pkg-config search path", "No package '", "Package requirements ("],
        "Installation en échec : des bibliothèques système manquent. Lancez « make deps » dans le dossier des sources, puis réessayez (journal : {})",
    ),
    (
        &["requires rustc", "is not supported by the following package", "feature `edition2024` is required"],
        "Installation en échec : Rust est trop ancien. Lancez « rustup update stable », puis réessayez (journal : {})",
    ),
    (
        &["Node.js", "is too old"],
        "Installation en échec : Node.js est trop ancien, la version 22 est nécessaire (macOS : brew install node@22 ; Linux : nvm install 22) (journal : {})",
    ),
    (
        &["Could not resolve host", "ENOTFOUND", "getaddrinfo", "Connection timed out", "Failed to connect", "failed to download"],
        "Installation en échec : téléchargement impossible. Vérifiez la connexion à Internet, puis réessayez (journal : {})",
    ),
];

/// Explains a failed installation from its log: only the last run (after the last `=== ` line)
/// is read. `None` when no known cause is found.
fn explain_failure(log: &str, log_path: &Path) -> Option<String> {
    let last_run = log.rfind("\n=== ").map(|i| &log[i..]).unwrap_or(log);
    FAILURE_CAUSES
        .iter()
        .find(|(needles, _)| match needles {
            // « Node.js … is too old »: both parts are needed.
            [a, b] if *a == "Node.js" => last_run.lines().any(|l| l.contains(a) && l.contains(b)),
            _ => needles.iter().any(|n| last_run.contains(n)),
        })
        .map(|(_, msg)| msg.replace("{}", &log_path.display().to_string()))
}

/// Install script for prebuilt releases (`scripts/install.sh`), embedded in this binary.
const INSTALL_SCRIPT: &str = include_str!("../../../scripts/install.sh");

/// Reason why the prebuilt package of a release cannot be installed on this computer.
pub fn prebuilt_blocker() -> Option<String> {
    let supported =
        (cfg!(target_os = "macos") && cfg!(target_arch = "aarch64")) || (cfg!(target_os = "linux") && cfg!(target_arch = "x86_64"));
    if !supported {
        return Some("pas de version précompilée pour cet ordinateur : mettez à jour depuis les sources (README)".into());
    }
    let path = build_path();
    let cwd = std::env::temp_dir();
    // Each label says how to install the tool (commands are language-neutral).
    let mut tools = if cfg!(target_os = "macos") {
        vec![("curl", "curl"), ("gh", "GitHub CLI: brew install gh")]
    } else {
        vec![("curl", "curl: sudo apt install curl"), ("gh", "GitHub CLI: sudo apt install gh")]
    };
    if cfg!(target_os = "linux") {
        tools.push(("apt-get", "apt-get (Debian / Ubuntu)"));
        tools.push(("pkexec", "pkexec: sudo apt install pkexec"));
    }
    let missing: Vec<&str> =
        tools.into_iter().filter(|(bin, _)| which::which_in(bin, Some(&path), &cwd).is_err()).map(|(_, l)| l).collect();
    if !missing.is_empty() {
        return Some(format!("outils manquants pour installer la version précompilée : {} (README)", missing.join(", ")));
    }
    None
}

/// How an update gets installed.
enum Method {
    /// Sténo was built here: move the clone to the tag, then `make install`.
    Source(PathBuf),
    /// Verified prebuilt package of the release.
    Prebuilt,
}

/// A usable source clone wins (a build from source is never replaced by a prebuilt package);
/// without one, the prebuilt package. `Err`: why neither is possible.
fn install_method() -> std::result::Result<Method, String> {
    match source_dir() {
        Some(dir) => match install_blocker(Some(&dir)) {
            None => Ok(Method::Source(dir)),
            Some(why) => Err(why),
        },
        None => match prebuilt_blocker() {
            None => Ok(Method::Prebuilt),
            Some(why) => Err(why),
        },
    }
}

/// Folder holding the running `.app` (macOS), so the update replaces it where it is.
fn app_dir_of(exe: &Path) -> Option<PathBuf> {
    exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).and_then(Path::parent).map(Path::to_path_buf)
}

impl Inner {
    pub fn update_status(&self) -> UpdateStatus {
        self.localized_update(self.update.lock().unwrap().clone())
    }

    /// Message traduit dans la langue des réglages (l'état stocké reste en français).
    fn localized_update(&self, mut st: UpdateStatus) -> UpdateStatus {
        st.message = st.message.map(|m| crate::i18n_messages::localize(self.lang(), &m));
        st
    }

    fn set_update(&self, f: impl FnOnce(&mut UpdateStatus)) {
        let st = {
            let mut u = self.update.lock().unwrap();
            f(&mut u);
            u.clone()
        };
        self.emit(CoreEvent::Update(self.localized_update(st)));
    }
}

/// État initial (avant toute vérification).
pub fn initial_status() -> UpdateStatus {
    let dir = source_dir();
    let blocker = install_method().err();
    UpdateStatus {
        current: CURRENT.into(),
        state: "idle".into(),
        source_dir: dir.map(|d| d.display().to_string()),
        can_install: blocker.is_none(),
        message: blocker,
        ..Default::default()
    }
}

/// Vérifie la dernière version publiée ; notifie une seule fois par nouvelle version.
pub async fn check(inner: &Inner) -> Result<UpdateStatus> {
    if matches!(inner.update_status().state.as_str(), "installing") {
        return Ok(inner.update_status());
    }
    inner.set_update(|u| u.state = "checking".into());
    let res = tokio::task::spawn_blocking(fetch_latest).await.context("vérification interrompue")?;
    let dir = source_dir();
    let blocker = install_method().err();
    match res {
        Ok(rel) => {
            let latest = rel.as_ref().map(|r| r.tag_name.trim_start_matches('v').to_string());
            let available = latest.as_deref().map(|l| newer(l, CURRENT)).unwrap_or(false);
            let was_installed = inner.update_status().state == "installed";
            inner.set_update(|u| {
                u.latest = latest.clone();
                u.available = available;
                u.url = rel.as_ref().and_then(|r| r.html_url.clone());
                u.notes = rel.as_ref().and_then(|r| r.body.clone());
                u.published_at = rel.as_ref().and_then(|r| r.published_at.clone());
                u.checked_at = Some(crate::now_iso());
                u.state = if was_installed { "installed".into() } else { "idle".into() };
                u.source_dir = dir.as_ref().map(|d| d.display().to_string());
                u.can_install = blocker.is_none();
                u.message = blocker.clone();
            });
            if let (true, Some(v)) = (available, latest.as_deref()) {
                let seen = inner.db.get_runtime("update_notified").ok().flatten().map(|(v, _)| v);
                if seen.as_deref() != Some(v) && !was_installed {
                    let _ = inner.db.set_runtime("update_notified", v);
                    inner.emit(CoreEvent::Notify {
                        title: if inner.lang() == "en" { format!("Sténo {v} is available") } else { format!("Sténo {v} est disponible") },
                        body: inner.tr(
                            "Cliquez pour voir les nouveautés et installer la mise à jour.",
                            "Click to see what’s new and install the update.",
                        ),
                        route: Some("/settings?section=updates".into()),
                    });
                }
            }
        }
        Err(e) => {
            let msg = format!("{e:#}");
            inner.set_update(|u| {
                u.state = "error".into();
                u.message = Some(format!("Vérification impossible : {msg}"));
                u.checked_at = Some(crate::now_iso());
            });
            return Err(e);
        }
    }
    Ok(inner.update_status())
}

/// Installe la dernière version publiée depuis les sources (quelques minutes).
pub async fn install(inner: Arc<Inner>) -> Result<()> {
    let st = inner.update_status();
    if st.state == "installing" {
        bail!("une installation est déjà en cours");
    }
    let Some(version) = st.latest.clone().filter(|_| st.available) else {
        bail!("aucune nouvelle version à installer");
    };
    if inner.db.live_meeting()?.is_some() {
        bail!("une réunion est en cours : installez la mise à jour après la réunion");
    }
    let method = match install_method() {
        Ok(m) => m,
        Err(why) => bail!("{why}"),
    };
    let log = crate::paths::logs_dir().join("update.log");
    inner.set_update(|u| {
        u.state = "installing".into();
        u.message = Some(format!("Installation de Sténo {version}… (quelques minutes)"));
        u.log_path = Some(log.display().to_string());
    });
    let tag = format!("v{version}");
    let v = version.clone();
    let log_path = log.clone();
    let i = inner.clone();
    let res = tokio::task::spawn_blocking(move || match method {
        Method::Source(dir) => run_install(&dir, &tag, &log),
        Method::Prebuilt => run_prebuilt(&v, &log),
    })
    .await
    .context("installation interrompue")?;
    match res {
        Ok(()) => {
            i.set_update(|u| {
                u.state = "installed".into();
                u.message = Some(format!("Sténo {version} est installé : redémarrez pour l'utiliser."));
            });
            i.emit(CoreEvent::Notify {
                title: if i.lang() == "en" { format!("Sténo {version} is installed") } else { format!("Sténo {version} est installé") },
                body: i.tr("Redémarrez Sténo pour utiliser la nouvelle version.", "Restart Sténo to use the new version."),
                route: Some("/settings?section=updates".into()),
            });
            Ok(())
        }
        Err(e) => {
            // A known cause (missing tool, network, disk…) gets a message saying what to do.
            let explained = std::fs::read_to_string(&log_path).ok().and_then(|l| explain_failure(&l, &log_path));
            let msg = explained.unwrap_or_else(|| format!("Installation en échec : {e:#}"));
            i.set_update(|u| {
                u.state = "error".into();
                u.message = Some(msg);
            });
            Err(e)
        }
    }
}

/// Amène les sources sur le tag, puis `make install` ; tout est journalisé dans `log`.
fn run_install(dir: &Path, tag: &str, log: &Path) -> Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
    writeln!(f, "\n=== {} : installation de {tag} depuis {} ===", crate::now_iso(), dir.display())?;
    git(dir, &["fetch", "--tags", "--force", "origin"])?;
    git(dir, &["rev-parse", "--verify", &format!("{tag}^{{commit}}")]).with_context(|| format!("tag {tag} introuvable"))?;
    match git(dir, &["symbolic-ref", "-q", "--short", "HEAD"]) {
        Ok(b) if b == "main" => {
            git(dir, &["merge", "--ff-only", tag]).context("les sources ont divergé de la version publiée")?;
        }
        _ => {
            git(dir, &["checkout", "-q", tag])?;
        }
    }
    writeln!(f, "sources sur {tag} ; make install…")?;
    let out = Command::new("make")
        .arg("install")
        .current_dir(dir)
        .env("PATH", build_path())
        .stdout(f.try_clone()?)
        .stderr(f.try_clone()?)
        .status()
        .context(if cfg!(target_os = "macos") {
            "make introuvable (outils de développement Xcode installés ?)"
        } else {
            "make introuvable (paquet build-essential installé ?)"
        })?;
    if !out.success() {
        bail!("`make install` a échoué (voir {})", log.display());
    }
    writeln!(f, "=== terminé ===")?;
    Ok(())
}

/// Installs the verified prebuilt package of `version` with the embedded install script; the
/// script's output goes to `log`. Nothing is installed if the attestation check fails.
fn run_prebuilt(version: &str, log: &Path) -> Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
    writeln!(f, "\n=== {} : installation de la version précompilée {version} ===", crate::now_iso())?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let script = std::env::temp_dir().join(format!("steno-install-{}-{nanos}.sh", std::process::id()));
    // `create_new`: never write through a file (or link) someone else put there.
    std::fs::OpenOptions::new().write(true).create_new(true).open(&script)?.write_all(INSTALL_SCRIPT.as_bytes())?;
    let mut cmd = Command::new("/bin/sh");
    cmd.arg(&script)
        .arg(version)
        .env("PATH", build_path())
        .stdin(std::process::Stdio::null())
        .stdout(f.try_clone()?)
        .stderr(f.try_clone()?);
    if cfg!(target_os = "linux") {
        // No terminal to type a sudo password in: polkit asks graphically.
        cmd.env("STENO_SUDO", "pkexec");
    }
    if let Some(dir) = std::env::current_exe().ok().as_deref().and_then(app_dir_of) {
        cmd.env("APP_DIR", dir);
    }
    let status = cmd.status();
    let _ = std::fs::remove_file(&script);
    if !status.context("sh introuvable")?.success() {
        bail!("l'installation de la version précompilée a échoué (voir {})", log.display());
    }
    writeln!(f, "=== terminé ===")?;
    Ok(())
}

/// PATH de la compilation : celui du processus, complété des emplacements habituels des outils
/// (rustup, Cargo, Homebrew, Node). Lancée depuis l'app ou un terminal minimal, `make` doit
/// trouver `cargo`, `rustc`, `npm` (et `swift` sur macOS) comme lors de l'installation à la main.
pub fn build_path() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut dirs: Vec<String> = vec![];
    // PATH du shell de connexion (rustup, asdf, mise, nvm… configurés dans le profil), puis
    // celui du processus.
    for p in [login_shell_path(), std::env::var("PATH").unwrap_or_default()] {
        for d in p.split(':').filter(|d| !d.is_empty()) {
            if !dirs.iter().any(|x| x == d) {
                dirs.push(d.to_string());
            }
        }
    }
    for extra in [
        format!("{home}/.cargo/bin"),
        "/opt/homebrew/opt/rustup/bin".into(),
        "/opt/homebrew/bin".into(),
        "/home/linuxbrew/.linuxbrew/bin".into(),
        "/usr/local/bin".into(),
        format!("{home}/.volta/bin"),
        format!("{home}/.local/bin"),
        "/usr/bin".into(),
        "/bin".into(),
    ] {
        if !dirs.contains(&extra) && Path::new(&extra).is_dir() {
            dirs.push(extra);
        }
    }
    dirs.join(":")
}

/// PATH du shell de connexion de l'utilisateur (lu une fois ; vide en cas d'échec).
fn login_shell_path() -> String {
    static P: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let default_shell = if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/bash" };
        let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| default_shell.into());
        let marker = "__STENO_PATH__";
        Command::new(&shell)
            .args(["-ilc", &format!("printf '{marker}%s{marker}' \"$PATH\"")])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .and_then(|o| {
                let out = String::from_utf8_lossy(&o.stdout).to_string();
                let start = out.find(marker)? + marker.len();
                let end = start + out[start..].find(marker)?;
                Some(out[start..end].to_string())
            })
            .unwrap_or_default()
    })
    .clone()
}

/// Outils de compilation introuvables dans `path` (noms lisibles).
/// Each label names the tool and how to install it (commands are language-neutral).
pub fn missing_tools(path: &str) -> Vec<&'static str> {
    let tools: Vec<(&str, &str)> = if cfg!(target_os = "macos") {
        vec![("cargo", "Rust: https://rustup.rs"), ("npm", "Node.js 22: brew install node@22"), ("make", "make: xcode-select --install")]
    } else {
        vec![
            ("cargo", "Rust: https://rustup.rs"),
            ("npm", "Node.js 22: nvm install 22 (https://nodejs.org)"),
            ("make", "make: sudo apt install build-essential"),
            // Bibliothèques système de l'app (WebKitGTK, GTK…) trouvées par pkg-config ; le C
            // (cc) vient de build-essential.
            ("pkg-config", "pkg-config: make deps"),
            ("cc", "cc: sudo apt install build-essential"),
        ]
    };
    let cwd = std::env::temp_dir();
    tools.into_iter().filter(|(bin, _)| which::which_in(bin, Some(path), &cwd).is_err()).map(|(_, label)| label).collect()
}

/// Vérification au démarrage puis toutes les 6 h ; installation automatique si demandée,
/// hors réunion.
pub fn spawn(inner: Arc<Inner>) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(30)).await;
        loop {
            let s = inner.settings().updates;
            if s.check {
                if let Ok(st) = check(&inner).await {
                    let idle = inner.db.live_meeting().ok().flatten().is_none();
                    if s.auto_install && st.available && st.can_install && st.state == "idle" && idle {
                        if let Err(e) = install(inner.clone()).await {
                            tracing::warn!("installation automatique : {e:#}");
                        }
                    }
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(6 * 3600)) => {}
                _ = inner.shutdown.cancelled() => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_install_failures_are_explained() {
        let p = Path::new("/tmp/update.log");
        let ex = |log: &str| explain_failure(log, p);
        // Only the last run counts.
        let old_then_new = "=== a ===\nxcrun: error: invalid active developer path\n\n=== b ===\nerror: No space left on device\n";
        assert!(ex(old_then_new).unwrap().contains("disque est plein"));
        assert!(ex("\n=== x ===\nxcrun: error: invalid active developer path (/Library/Developer/CommandLineTools)")
            .unwrap()
            .contains("xcode-select --install"));
        assert!(ex("\n=== x ===\nerror: linker `cc` not found").unwrap().contains("build-essential"));
        assert!(ex("\n=== x ===\nPackage webkit2gtk-4.1 was not found in the pkg-config search path.").unwrap().contains("make deps"));
        assert!(ex("\n=== x ===\nerror: package `foo` cannot be built because it requires rustc 1.99").unwrap().contains("rustup update"));
        assert!(ex("\n=== x ===\n❌ Node.js v18.2.0 is too old: version 22 or later is needed.").unwrap().contains("node@22"));
        assert!(ex("\n=== x ===\ncurl: (6) Could not resolve host: github.com").unwrap().contains("connexion"));
        assert!(ex("\n=== x ===\nError: verification failed: this file does not come from the expected release.")
            .unwrap()
            .contains("rien n'a été installé"));
        assert!(ex("\n=== x ===\nError: the GitHub CLI (gh) is needed to verify the download.").unwrap().contains("brew install gh"));
        assert!(ex("\n=== x ===\nError executing command as another user: Not authorized").unwrap().contains("autorisation"));
        assert!(ex("\n=== x ===\nsomething else broke").is_none());
        // The log path is shown, and every message has an English translation.
        let m = ex("\n=== x ===\nENOSPC").unwrap();
        assert!(m.ends_with("(journal : /tmp/update.log)"), "{m}");
        for (_, fr) in FAILURE_CAUSES {
            let en = crate::i18n_messages::localize("en", &fr.replace("{}", "/tmp/update.log"));
            assert!(en.starts_with("Installation failed: ") && en.ends_with("(log: /tmp/update.log)"), "untranslated: {en}");
        }
    }

    #[test]
    fn outils_manquants() {
        assert_eq!(missing_tools("/dossier/inexistant").len(), if cfg!(target_os = "macos") { 3 } else { 5 });
        assert!(missing_tools("/dossier/inexistant").iter().all(|t| t.contains(": ")), "each tool says how to install it");
        assert!(missing_tools(&build_path()).iter().all(|t| !t.starts_with("make")), "make est présent sur la machine de test");
    }

    #[test]
    fn path_de_compilation() {
        let p = build_path();
        assert!(p.split(':').any(|d| d == "/usr/bin"));
        let n = p.split(':').count();
        let uniq: std::collections::HashSet<_> = p.split(':').collect();
        assert_eq!(uniq.len(), n, "pas de doublon ajouté");
    }

    #[test]
    fn embedded_install_script_verifies_the_release() {
        // The in-app update must never install a package without checking its attestation.
        for needle in ["gh attestation verify", "--signer-workflow", "--source-ref \"refs/tags/v$VERSION\"", "--bundle", "local-signing.sh"]
        {
            assert!(INSTALL_SCRIPT.contains(needle), "install.sh no longer contains {needle}");
        }
    }

    #[test]
    fn running_app_folder() {
        assert_eq!(app_dir_of(Path::new("/Applications/Steno.app/Contents/MacOS/steno-app")), Some(PathBuf::from("/Applications")));
        assert_eq!(
            app_dir_of(Path::new("/Users/x/Applications/Steno.app/Contents/MacOS/steno-app")),
            Some(PathBuf::from("/Users/x/Applications"))
        );
        assert_eq!(app_dir_of(Path::new("/home/x/.local/bin/steno")), None);
    }

    #[test]
    fn comparaison_des_versions() {
        assert!(newer("0.2.0", "0.1.0"));
        assert!(newer("v1.0.0", "0.9.9"));
        assert!(newer("0.1.10", "0.1.9"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1.0-beta", "0.1.0"));
        assert!(!newer("0.0.9", "0.1"));
    }

    #[test]
    fn lecture_de_la_derniere_version() {
        let r = parse_release(r#"{"tag_name":"v0.2.0","html_url":"https://github.com/x/y/releases/tag/v0.2.0","body":"- Nouveautés","published_at":"2026-12-01T10:00:00Z"}"#)
            .unwrap()
            .unwrap();
        assert_eq!(r.tag_name, "v0.2.0");
        assert!(parse_release(r#"{"tag_name":"v0.3.0-rc1","prerelease":true}"#).unwrap().is_none());
        assert!(parse_release("pas du json").is_err());
    }

    #[test]
    fn sources_modifiees_ou_autre_branche() {
        let d = tempfile::tempdir().unwrap();
        let g = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(d.path()).args(args).output().unwrap().status.success());
        g(&["init", "-q", "-b", "main"]);
        g(&["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "x"]);
        std::fs::write(d.path().join("Makefile"), "all:\n").unwrap();
        assert!(install_blocker(Some(d.path())).is_none(), "fichier non suivi : sans effet");
        g(&["add", "Makefile"]);
        assert!(install_blocker(Some(d.path())).unwrap().contains("modifications locales"));
        g(&["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "m"]);
        g(&["checkout", "-q", "-b", "essai"]);
        assert!(install_blocker(Some(d.path())).unwrap().contains("essai"));
        assert!(install_blocker(None).is_some());
    }
}
