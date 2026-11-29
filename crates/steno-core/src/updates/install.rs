//! Installing an update: from source (`make install`) or from the prebuilt release.

use super::explain::{INSTALL_SCRIPT, explain_failure};
use super::verify::{check_release_commit, git, origin_url};
use super::*;

/// How an update gets installed.
pub(super) enum Method {
    /// Sténo was built here: move the clone to the tag, then `make install`.
    Source(PathBuf),
    /// Verified prebuilt package of the release.
    Prebuilt,
}

/// A usable source clone wins (a build from source is never replaced by a prebuilt package);
/// without one, the prebuilt package. `Err`: why neither is possible.
pub(super) fn install_method() -> std::result::Result<Method, String> {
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
pub(super) fn app_dir_of(exe: &Path) -> Option<PathBuf> {
    exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).and_then(Path::parent).map(Path::to_path_buf)
}

/// Installe la dernière version publiée (quelques minutes). `prebuilt`: the user confirmed
/// replacing a build from source with the verified prebuilt release.
pub(crate) async fn install(inner: Arc<Inner>, prebuilt: bool) -> Result<()> {
    let log = crate::paths::logs_dir().join("update.log");
    // The state switches to "installing" under the same lock as the test: two simultaneous
    // requests cannot start two installs.
    let (version, previous) = {
        let mut u = inner.update.lock().unwrap_or_else(|e| e.into_inner());
        if u.state == "installing" {
            bail!("une installation est déjà en cours");
        }
        let Some(version) = u.latest.clone().filter(|_| u.available) else {
            bail!("aucune nouvelle version à installer");
        };
        let previous = (u.state.clone(), u.message.clone(), u.log_path.clone());
        u.state = "installing".into();
        u.message = Some(format!("Installation de Sténo {version}… (quelques minutes)"));
        u.log_path = Some(log.display().to_string());
        (version, previous)
    };
    let ready = (|| -> Result<Method> {
        if !valid_version(&version) {
            bail!("numéro de version invalide : {version}");
        }
        if inner.db.live_meeting()?.is_some() {
            bail!("une réunion est en cours : installez la mise à jour après la réunion");
        }
        if prebuilt {
            return match prebuilt_blocker() {
                None => Ok(Method::Prebuilt),
                Some(why) => Err(anyhow::anyhow!("{why}")),
            };
        }
        install_method().map_err(|why| anyhow::anyhow!("{why}"))
    })();
    let method = match ready {
        Ok(m) => m,
        Err(e) => {
            inner.set_update(|u| (u.state, u.message, u.log_path) = previous);
            return Err(e);
        }
    };
    inner.emit(CoreEvent::Update(inner.update_status()));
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
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(log)?;
    writeln!(f, "\n=== {} : installation de {tag} depuis {} ===", crate::now_iso(), dir.display())?;
    match origin_url(dir) {
        Some(url) if official_remote(&url) => {}
        other => bail!("les sources ne suivent pas le dépôt officiel ({}) : mettez à jour à la main", other.unwrap_or_default()),
    }
    git(dir, &["fetch", "--tags", "--force", "origin"])?;
    let version = tag.strip_prefix('v').unwrap_or(tag);
    let oid =
        git(dir, &["rev-parse", "--verify", &format!("refs/tags/{tag}^{{commit}}")]).with_context(|| format!("tag {tag} introuvable"))?;
    let signature = verify_tag(dir, tag, RELEASE_SIGNERS)?;
    writeln!(f, "{signature}")?;
    check_release_commit(dir, version, &oid)?;
    match git(dir, &["symbolic-ref", "-q", "--short", "HEAD"]) {
        Ok(b) if b == "main" => {
            git(dir, &["merge", "--ff-only", &oid]).context("les sources ont divergé de la version publiée")?;
        }
        _ => {
            git(dir, &["checkout", "-q", &oid])?;
        }
    }
    // Build exactly the signed commit, unmodified.
    if git(dir, &["rev-parse", "HEAD"])? != oid || !git(dir, &["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
        bail!("les sources ne correspondent pas exactement au tag {tag} : installation annulée");
    }
    writeln!(f, "sources sur {tag} ({oid}) ; make install…")?;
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
pub(crate) fn build_path() -> String {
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
pub(crate) fn missing_tools(path: &str) -> Vec<&'static str> {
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
