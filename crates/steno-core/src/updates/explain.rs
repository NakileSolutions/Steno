//! Why an update cannot be installed, and what a failed install log means.

use super::verify::{git, origin_url};
use super::*;
use std::ffi::OsStr;

/// Raison pour laquelle les sources ne peuvent pas être mises à jour automatiquement.
pub(crate) fn install_blocker(dir: Option<&Path>) -> Option<String> {
    let Some(dir) = dir else {
        return Some("dossier des sources introuvable (Sténo a-t-il été installé avec `make install` ?)".into());
    };
    // `make install` does not build on Windows: a build from source is replaced by the verified
    // prebuilt release, after the user confirms (`prebuilt_fallback`).
    if cfg!(windows) {
        return Some("mise à jour depuis les sources impossible sous Windows : installez la version précompilée".into());
    }
    tools_blocker(&crate::paths::effective_path()).or_else(|| sources_blocker(dir))
}

/// Build tools missing from `path` (and, on macOS, the Xcode developer tools).
pub(super) fn tools_blocker(path: &OsStr) -> Option<String> {
    let mut missing = missing_tools(path);
    if cfg!(target_os = "macos") && !xcode_tools_present() {
        missing.push("Xcode developer tools: xcode-select --install");
    }
    (!missing.is_empty())
        .then(|| format!("outils manquants pour compiler : {} — installez-les, ou mettez à jour à la main (README)", missing.join(" ; ")))
}

/// Why the source clone in `dir` cannot follow the official repository's `main` by itself.
pub(super) fn sources_blocker(dir: &Path) -> Option<String> {
    match origin_url(dir) {
        Some(url) if official_remote(&url) => {}
        Some(url) => return Some(format!("les sources ne suivent pas le dépôt officiel ({url}) : mettez à jour à la main")),
        None => return Some("les sources n'ont pas de dépôt distant « origin » : mettez à jour à la main".into()),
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
    crate::paths::command("xcode-select")
        .arg("-p")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Known causes of a failed installation: (strings to look for in the log, message to show).
/// The message says what went wrong and what to do; `{}` is the log path. Most specific first.
pub(super) const FAILURE_CAUSES: &[(&[&str], &str)] = &[
    (
        &["ssh-keygen is needed"],
        "Installation en échec : ssh-keygen (OpenSSH) est nécessaire pour vérifier la signature de la version téléchargée. Installez-le (Linux : sudo apt install openssh-client), puis réessayez (journal : {})",
    ),
    (
        &["verification failed:", "attestation of", "is missing from the release"],
        "Installation en échec : la version téléchargée n'a pas passé la vérification de son origine, rien n'a été installé. Réessayez plus tard ; si cela persiste, signalez-le sur GitHub (journal : {})",
    ),
    (
        // install.sh's glibc check, or apt refusing the package's libc6 dependency.
        &["the prebuilt package needs a newer system", "Depends: libc6 (>="],
        "Installation en échec : cette version précompilée demande un système plus récent (glibc), rien n'a été installé. Mettez à jour le système, ou installez Sténo depuis les sources (README) (journal : {})",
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
        "Installation en échec : Node.js est trop ancien, la version 26 est nécessaire (macOS : brew install node@26 ; Linux : nvm install 26) (journal : {})",
    ),
    (
        &["Could not resolve host", "ENOTFOUND", "getaddrinfo", "Connection timed out", "Failed to connect", "failed to download"],
        "Installation en échec : téléchargement impossible. Vérifiez la connexion à Internet, puis réessayez (journal : {})",
    ),
];

/// Explains a failed installation from its log: only the last run (after the last `=== ` line)
/// is read. `None` when no known cause is found.
pub(super) fn explain_failure(log: &str, log_path: &Path) -> Option<String> {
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
pub(super) const INSTALL_SCRIPT: &str = include_str!("../../../../scripts/install.sh");

/// Reason why the prebuilt package of a release cannot be installed on this computer.
pub(crate) fn prebuilt_blocker() -> Option<String> {
    let supported = (cfg!(target_os = "macos") && cfg!(target_arch = "aarch64"))
        || ((cfg!(target_os = "linux") || cfg!(windows)) && cfg!(target_arch = "x86_64"));
    if !supported {
        return Some("pas de version précompilée pour cet ordinateur : mettez à jour depuis les sources (README)".into());
    }
    let path = crate::paths::effective_path();
    let cwd = std::env::temp_dir();
    // Each label says how to install the tool (commands are language-neutral).
    // Windows: curl ships with the system (Windows 10 1803 and later); the signature is checked
    // in Rust (`windows::stage`), with no ssh-keygen.
    let mut tools = if cfg!(windows) {
        vec![("curl", "curl")]
    } else if cfg!(target_os = "macos") {
        vec![("curl", "curl"), ("ssh-keygen", "ssh-keygen (OpenSSH)")]
    } else {
        vec![("curl", "curl: sudo apt install curl"), ("ssh-keygen", "ssh-keygen: sudo apt install openssh-client")]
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
