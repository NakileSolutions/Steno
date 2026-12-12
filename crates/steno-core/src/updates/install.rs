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
    // Finding the install method runs `git` (and `xcode-select` on macOS): off the async runtime.
    let (i, v) = (inner.clone(), version.clone());
    let ready = tokio::task::spawn_blocking(move || -> Result<Method> {
        if !valid_version(&v) {
            bail!("numéro de version invalide : {v}");
        }
        if i.db.live_meeting()?.is_some() {
            bail!("une réunion est en cours : installez la mise à jour après la réunion");
        }
        if prebuilt {
            return match prebuilt_blocker() {
                None => Ok(Method::Prebuilt),
                Some(why) => Err(anyhow::anyhow!("{why}")),
            };
        }
        install_method().map_err(|why| anyhow::anyhow!("{why}"))
    })
    .await
    .context("installation interrompue")
    .and_then(|r| r);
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
    let res = tokio::task::spawn_blocking(move || {
        // Bounded log: above the limit, the previous updates' log becomes `update.log.1`.
        if let Err(e) = crate::paths::rotate_log(&log, crate::paths::LOG_ROTATE_BYTES) {
            tracing::warn!("update log rotation failed: {e}");
        }
        match method {
            Method::Source(dir) => run_install(&dir, &tag, &log),
            Method::Prebuilt => run_prebuilt(&v, &log),
        }
    })
    .await
    .context("installation interrompue")?;
    match res {
        Ok(()) => {
            // Windows: the verified installer is staged, and runs when Sténo quits or restarts.
            let staged = cfg!(windows);
            i.set_update(|u| {
                u.state = "installed".into();
                u.message = Some(if staged {
                    format!("Sténo {version} est prêt : redémarrez Sténo pour l'installer.")
                } else {
                    format!("Sténo {version} est installé : redémarrez pour l'utiliser.")
                });
            });
            let title = match (i.lang() == "en", staged) {
                (true, true) => format!("Sténo {version} is ready to install"),
                (true, false) => format!("Sténo {version} is installed"),
                (false, true) => format!("Sténo {version} est prêt à installer"),
                (false, false) => format!("Sténo {version} est installé"),
            };
            let body = if staged {
                i.tr("Redémarrez Sténo pour installer la nouvelle version.", "Restart Sténo to install the new version.")
            } else {
                i.tr("Redémarrez Sténo pour utiliser la nouvelle version.", "Restart Sténo to use the new version.")
            };
            i.emit(CoreEvent::Notify { title, body, route: Some("/settings?section=updates".into()) });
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
    fetch_origin(dir, &mut f)?;
    let oid =
        git(dir, &["rev-parse", "--verify", &format!("refs/tags/{tag}^{{commit}}")]).with_context(|| format!("tag {tag} introuvable"))?;
    let signature = verify_tag(dir, tag, RELEASE_SIGNERS)?;
    writeln!(f, "{signature}")?;
    build_release(dir, tag, &oid, &mut f, log)?;
    writeln!(f, "=== terminé ===")?;
    Ok(())
}

/// Fetches `origin` with its tags. A clone whose `origin` is still the address of
/// [`LEGACY_REPO`] is moved to the matching address of [`REPO`] first (written to `log`); if that
/// fetch fails (before the move, or GitHub unreachable), `origin` gets its address back and the
/// legacy repository is fetched as before.
pub(super) fn fetch_origin(dir: &Path, log: &mut std::fs::File) -> Result<()> {
    use std::io::Write;
    let fetch = ["fetch", "--tags", "--force", "origin"];
    // The address as configured (not rewritten by `insteadOf`), so that it can be put back as is.
    let configured = git(dir, &["config", "--get", "remote.origin.url"]).ok();
    if let Some((old, new)) = configured.as_deref().and_then(|old| Some((old, moved_remote(old)?))) {
        git(dir, &["remote", "set-url", "origin", &new])?;
        // Never wait for a password: the official repository is public.
        let moved = crate::paths::command("git")
            .arg("-C")
            .arg(dir)
            .args(fetch)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(std::process::Stdio::null())
            .output()
            .context("git introuvable")?;
        if moved.status.success() {
            writeln!(log, "origin : {old} → {new}")?;
            return Ok(());
        }
        writeln!(log, "{new} : {} ; origin reste {old}", String::from_utf8_lossy(&moved.stderr).trim())?;
        git(dir, &["remote", "set-url", "origin", old])?;
    }
    git(dir, &fetch).map(drop)
}

/// File in the clone's git folder naming the release commit whose build started and did not
/// finish (failed or interrupted): a retry may build that commit again.
const UNFINISHED_BUILD: &str = "steno-update-build";

/// Moves the clone to the release commit `oid` of `tag` (signature already verified), then
/// `make install`. The commit is written to [`UNFINISHED_BUILD`] before the clone moves and the
/// file is removed once the build succeeded, so that after a failed build the clone, left on
/// the release commit, is not refused as "already at this version" on the next attempt.
pub(super) fn build_release(dir: &Path, tag: &str, oid: &str, f: &mut std::fs::File, log: &Path) -> Result<()> {
    use std::io::Write;
    let version = tag.strip_prefix('v').unwrap_or(tag);
    let unfinished = dir.join(git(dir, &["rev-parse", "--git-path", UNFINISHED_BUILD])?);
    let retry = std::fs::read_to_string(&unfinished).is_ok_and(|c| c.trim() == oid);
    check_release_commit(dir, version, oid, retry)?;
    if retry && git(dir, &["rev-parse", "HEAD"])? == oid {
        writeln!(f, "the previous build of {tag} did not finish: building it again")?;
    }
    std::fs::write(&unfinished, oid)?;
    match git(dir, &["symbolic-ref", "-q", "--short", "HEAD"]) {
        Ok(b) if b == "main" => {
            git(dir, &["merge", "--ff-only", oid]).context("les sources ont divergé de la version publiée")?;
        }
        _ => {
            git(dir, &["checkout", "-q", oid])?;
        }
    }
    // Build exactly the signed commit, unmodified.
    if git(dir, &["rev-parse", "HEAD"])? != oid || !git(dir, &["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
        bail!("les sources ne correspondent pas exactement au tag {tag} : installation annulée");
    }
    writeln!(f, "sources sur {tag} ({oid}) ; make install…")?;
    let no_make = if cfg!(target_os = "macos") {
        "make introuvable (outils de développement Xcode installés ?)"
    } else {
        "make introuvable (paquet build-essential installé ?)"
    };
    let make = crate::paths::resolve_program("make").ok().context(no_make)?;
    let mut cmd = low_priority_command(&make, &["install"]);
    writeln!(f, "low priority build: {}", shown(&cmd))?;
    let out = cmd.current_dir(dir).stdout(f.try_clone()?).stderr(f.try_clone()?).status().context(no_make)?;
    if !out.success() {
        bail!("`make install` a échoué (voir {})", log.display());
    }
    let _ = std::fs::remove_file(&unfinished);
    Ok(())
}

/// `program args` at low priority, so that a build started between meetings does not slow down
/// the live transcription of a meeting that starts while it runs (issue #381): `nice -n 19` (the
/// lowest CPU priority, inherited by everything the build starts) and, on Linux, the idle I/O
/// class (`ionice -c 3`, `-t`: run anyway if the class cannot be set). Each wrapper is looked
/// up with `find`; a missing one is skipped: the build then runs at normal priority rather than
/// not at all. All cores stay available, so an idle computer builds as fast as before.
pub(super) fn low_priority_argv(
    program: &Path,
    args: &[&str],
    find: impl Fn(&str) -> Option<PathBuf>,
    linux: bool,
) -> Vec<std::ffi::OsString> {
    let mut argv: Vec<std::ffi::OsString> = Vec::new();
    if let Some(nice) = find("nice") {
        argv.extend([nice.into_os_string(), "-n".into(), "19".into()]);
    }
    if linux && let Some(ionice) = find("ionice") {
        argv.extend([ionice.into_os_string(), "-c".into(), "3".into(), "-t".into()]);
    }
    argv.push(program.as_os_str().to_owned());
    argv.extend(args.iter().map(Into::into));
    argv
}

/// [`low_priority_argv`] as a command, the wrappers found in [`crate::paths::effective_path`].
pub(super) fn low_priority_command(program: &Path, args: &[&str]) -> std::process::Command {
    let argv = low_priority_argv(program, args, |bin| crate::paths::resolve_program(bin).ok(), cfg!(target_os = "linux"));
    let (first, rest) = argv.split_first().map_or((program.as_os_str(), &[][..]), |(p, r)| (p.as_os_str(), r));
    let mut cmd = crate::paths::command(first);
    cmd.args(rest);
    cmd
}

/// The command line of `cmd`, for the log.
fn shown(cmd: &std::process::Command) -> String {
    std::iter::once(cmd.get_program()).chain(cmd.get_args()).map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ")
}

/// Installs the verified prebuilt package of `version` with the embedded install script; the
/// script's output goes to `log`. Nothing is installed if the signature or hash check fails.
/// On Windows, verifies and stages the release's installer instead ([`windows::stage`]).
fn run_prebuilt(version: &str, log: &Path) -> Result<()> {
    use std::io::Write;
    // No `/bin/sh` on Windows: the core verifies the installer itself and stages it.
    if cfg!(windows) {
        return windows::stage(version, log);
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
    writeln!(f, "\n=== {} : installation de la version précompilée {version} ===", crate::now_iso())?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let script = std::env::temp_dir().join(format!("steno-install-{}-{nanos}.sh", std::process::id()));
    // `create_new`: never write through a file (or link) someone else put there.
    std::fs::OpenOptions::new().write(true).create_new(true).open(&script)?.write_all(INSTALL_SCRIPT.as_bytes())?;
    let mut cmd = crate::paths::command("/bin/sh");
    cmd.arg(&script).arg(version).stdin(std::process::Stdio::null()).stdout(f.try_clone()?).stderr(f.try_clone()?);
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

/// Outils de compilation introuvables dans `path` (noms lisibles).
/// Each label names the tool and how to install it (commands are language-neutral).
pub(crate) fn missing_tools(path: &std::ffi::OsStr) -> Vec<&'static str> {
    let tools: Vec<(&str, &str)> = if cfg!(target_os = "macos") {
        vec![("cargo", "Rust: https://rustup.rs"), ("npm", "Node.js 26: brew install node@26"), ("make", "make: xcode-select --install")]
    } else {
        vec![
            ("cargo", "Rust: https://rustup.rs"),
            ("npm", "Node.js 26: nvm install 26 (https://nodejs.org)"),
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn argv(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    /// `/w/<bin>` with this system's separator (`/w\nice` on Windows).
    fn w(bin: &str) -> String {
        Path::new("/w").join(bin).to_string_lossy().into_owned()
    }

    /// Finds every wrapper in `/w`.
    fn all(bin: &str) -> Option<PathBuf> {
        Some(PathBuf::from("/w").join(bin))
    }

    #[test]
    fn build_runs_at_lowest_cpu_priority_and_idle_io_on_linux() {
        let got = low_priority_argv(Path::new("/x/make"), &["install"], all, true);
        let (nice, ionice) = (w("nice"), w("ionice"));
        assert_eq!(got, argv(&[&nice, "-n", "19", &ionice, "-c", "3", "-t", "/x/make", "install"]));
    }

    #[test]
    fn build_runs_at_lowest_cpu_priority_on_macos() {
        let got = low_priority_argv(Path::new("/x/make"), &["install"], all, false);
        assert_eq!(got, argv(&[&w("nice"), "-n", "19", "/x/make", "install"]));
    }

    #[test]
    fn missing_wrappers_are_skipped_and_the_build_still_runs() {
        assert_eq!(low_priority_argv(Path::new("/x/make"), &["install"], |_| None, true), argv(&["/x/make", "install"]));
        let only_ionice = |bin: &str| (bin == "ionice").then(|| PathBuf::from("/w/ionice"));
        assert_eq!(
            low_priority_argv(Path::new("/x/make"), &["install"], only_ionice, true),
            argv(&["/w/ionice", "-c", "3", "-t", "/x/make", "install"])
        );
    }

    /// The real command: the child (and what it starts) runs with niceness 19, and on Linux in
    /// the idle I/O class.
    #[cfg(unix)]
    #[test]
    fn low_priority_command_lowers_the_child_priority() {
        let sh = crate::paths::resolve_program("sh").unwrap();
        // `nice` without arguments prints the niceness on Linux only: macOS's has no such form.
        let script = if cfg!(target_os = "linux") { "nice; ionice" } else { "ps -o nice= -p $$" };
        let out = low_priority_command(&sh, &["-c", script]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8_lossy(&out.stdout);
        let mut lines = stdout.lines();
        assert_eq!(lines.next().map(str::trim), Some("19"), "{stdout}");
        if cfg!(target_os = "linux") {
            assert_eq!(lines.next(), Some("idle"), "{stdout}");
        }
    }
}
