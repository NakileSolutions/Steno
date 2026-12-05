//! Mises à jour : détection des nouvelles versions publiées sur GitHub et installation.
//!
//! On lit la dernière version publiée (API GitHub, sans authentification ni donnée envoyée),
//! puis, à la demande ou automatiquement, on l'installe de l'une de deux façons :
//! - **depuis les sources**, si Sténo a été compilé ici (`make install`) et que le clone est
//!   utilisable : on l'amène sur le tag de la version et on relance `make install` ;
//! - sinon, **version précompilée** : `scripts/install.sh` (embarqué dans ce binaire, donc la
//!   version installée, déjà vérifiée) télécharge le paquet de la release, vérifie son
//!   attestation GitHub (dépôt, workflow de release, tag) et l'installe ; sur macOS, l'app est
//!   signée sur place avec l'identité locale « Steno Local Signing 2 ».
//!
//! L'app installée est remplacée à la fin seulement : un échec laisse la version courante en
//! place. Le redémarrage reste à l'initiative de l'utilisateur (jamais pendant une réunion).
//!
//! Guarantees before building: strict `X.Y.Z` version, clone tied to the official repository, tag
//! signed by a release key known to this binary (`RELEASE_SIGNERS`) and present on
//! `main`.

use install::install_method;
mod explain;
mod install;
#[cfg(test)]
mod tests;
mod verify;

pub(crate) use explain::{install_blocker, prebuilt_blocker};
pub(crate) use install::{install, missing_tools};
pub(crate) use verify::{source_dir, verify_tag};

use crate::core::Inner;
use crate::events::CoreEvent;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Dépôt public dont on suit les versions.
pub(crate) const REPO: &str = "NakileSolutions/Steno";
/// Version de ce binaire.
pub(crate) const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// SSH keys allowed to sign version tags (`allowed_signers` format of `ssh-keygen`), shared
/// with the release workflow. To change keys: first release, signed with the old one, a
/// version that adds the new line (RELEASING.md).
pub(crate) const RELEASE_SIGNERS: &str = include_str!("../../release-signers");

/// `SHA256:…` fingerprints of the keys in an `allowed_signers` file.
pub(crate) fn signer_fingerprints(signers: &str) -> Vec<String> {
    use base64::Engine;
    use sha2::Digest;
    let b64 = base64::engine::general_purpose::STANDARD;
    signers
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            words.find(|w| w.starts_with("ssh-") || w.starts_with("ecdsa-") || w.starts_with("sk-"))?;
            let blob = b64.decode(words.next()?).ok()?;
            let digest = sha2::Sha256::digest(&blob);
            Some(format!("SHA256:{}", base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest)))
        })
        .collect()
}

/// Releasable version number: exactly `X.Y.Z` (digits only, no suffix).
pub(crate) fn valid_version(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Official repository address: GitHub over HTTPS or SSH (trailing `.git` optional), with or
/// without a user (`https://me@github.com/…`) and the usual SSH ports (`ssh.github.com:443`, `:22`).
pub(crate) fn official_remote(url: &str) -> bool {
    let u = url.trim();
    let path = if let Some(rest) = u.strip_prefix("https://").or_else(|| u.strip_prefix("ssh://")) {
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h).to_ascii_lowercase();
        let ok = if u.starts_with("https://") {
            host == "github.com"
        } else {
            ["github.com", "github.com:22", "ssh.github.com:443"].contains(&host.as_str())
        };
        if !ok {
            return false;
        }
        path
    } else {
        let Some(path) = u.strip_prefix("git@github.com:") else { return false };
        path
    };
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    path.eq_ignore_ascii_case(REPO)
}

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
    /// Sténo was built here but its sources cannot be updated (local changes, other branch,
    /// missing tools): the verified prebuilt release can replace it instead. Only after the
    /// user confirms; never automatically.
    #[serde(default)]
    pub prebuilt_fallback: bool,
    /// Journal de la dernière installation.
    pub log_path: Option<String>,
}

/// Compares two `x.y.z` versions. `true` if `a` (published version) is newer than `b`
/// (installed version). A published pre-release (`0.3.0-rc1`) is never offered; a final
/// version wins over the installed pre-release of the same number.
pub(crate) fn newer(a: &str, b: &str) -> bool {
    fn split(v: &str) -> (Vec<u64>, bool) {
        let v = v.trim();
        let v = v.strip_prefix('v').unwrap_or(v);
        let pre = v.contains(['-', '+']);
        let nums = v.split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect();
        (nums, pre)
    }
    let ((a, a_pre), (b, b_pre)) = (split(a), split(b));
    if a_pre {
        return false;
    }
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    b_pre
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

/// Longest release page link kept, in bytes.
const MAX_RELEASE_URL_BYTES: usize = 500;
/// Longest release notes kept, in characters.
const MAX_RELEASE_NOTES_CHARS: usize = 20_000;
/// Longest publication date kept, in bytes: an RFC 3339 time with nanoseconds and an offset holds 35.
const MAX_RELEASE_DATE_BYTES: usize = 64;

/// What the interface is given of a release (docs/contracts.md §9, Update metadata): its page
/// only when it is an https link to this repository's releases on github.com, its notes with their
/// line breaks written `\n` and cut to their limit, its date only when it is an RFC 3339 time.
fn release_page(url: &str) -> Option<String> {
    let url = crate::inbound::url::checked_url(url, MAX_RELEASE_URL_BYTES, &["https"])?;
    let releases = format!("https://github.com/{REPO}/releases/");
    url.get(..releases.len()).is_some_and(|start| start.eq_ignore_ascii_case(&releases)).then_some(url)
}

/// The release notes as they are shown (see [`release_page`]); `None` when empty.
fn release_notes(body: &str) -> Option<String> {
    Some(crate::inbound::text::block(body, MAX_RELEASE_NOTES_CHARS)).filter(|n| !n.is_empty())
}

/// The publication date as it is shown (see [`release_page`]).
fn release_date(at: &str) -> Option<String> {
    (at.len() <= MAX_RELEASE_DATE_BYTES && crate::inbound::date::rfc3339("published_at", at).is_ok()).then(|| at.to_string())
}

/// Dernière version publiée. `Ok(None)` : aucune version publiée.
fn fetch_latest() -> Result<Option<Release>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let curl = crate::paths::resolve_program("curl");
    let out = crate::paths::command(curl.context("curl introuvable")?)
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

impl Inner {
    pub(crate) fn update_status(&self) -> UpdateStatus {
        self.localized_update(self.update.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    /// Message traduit dans la langue des réglages (l'état stocké reste en français).
    fn localized_update(&self, mut st: UpdateStatus) -> UpdateStatus {
        st.message = st.message.map(|m| crate::i18n_messages::localize(self.lang(), &m));
        st
    }

    fn set_update(&self, f: impl FnOnce(&mut UpdateStatus)) {
        let st = {
            let mut u = self.update.lock().unwrap_or_else(|e| e.into_inner());
            f(&mut u);
            u.clone()
        };
        self.emit(CoreEvent::Update(self.localized_update(st)));
    }
}

/// The prebuilt release can be offered instead of a blocked source update.
fn prebuilt_fallback(has_source: bool, source_blocked: bool, prebuilt_ok: bool) -> bool {
    has_source && source_blocked && prebuilt_ok
}

/// `prebuilt_fallback` for this computer.
fn fallback_here(blocker: &Option<String>) -> bool {
    prebuilt_fallback(source_dir().is_some(), blocker.is_some(), prebuilt_blocker().is_none())
}

/// État initial (avant toute vérification).
pub(crate) fn initial_status() -> UpdateStatus {
    let dir = source_dir();
    let blocker = install_method().err();
    UpdateStatus {
        current: CURRENT.into(),
        state: "idle".into(),
        source_dir: dir.map(|d| d.display().to_string()),
        can_install: blocker.is_none(),
        prebuilt_fallback: fallback_here(&blocker),
        message: blocker,
        ..Default::default()
    }
}

/// Vérifie la dernière version publiée ; notifie une seule fois par nouvelle version.
pub(crate) async fn check(inner: &Inner) -> Result<UpdateStatus> {
    if !start_check(inner) {
        return Ok(inner.update_status());
    }
    // Both run programs and wait for them (`curl`, `git`…): off the async runtime.
    let (res, here) = tokio::task::spawn_blocking(|| (fetch_latest(), InstallHere::now())).await.context("vérification interrompue")?;
    finish_check(inner, res, here)
}

/// How this computer can install an update, as a check records it. Blocking: looking for the
/// source clone and what blocks an install runs `git` (and `xcode-select` on macOS).
pub(super) struct InstallHere {
    dir: Option<PathBuf>,
    blocker: Option<String>,
    fallback: bool,
}

impl InstallHere {
    pub(super) fn now() -> InstallHere {
        let dir = source_dir();
        let blocker = install_method().err();
        let fallback = fallback_here(&blocker);
        InstallHere { dir, blocker, fallback }
    }
}

/// Starts a check; `false` when an install is running (no check then). Test and switch to
/// "checking" under a single lock: an install that starts at the same moment is never overwritten.
/// An update installed and waiting for a restart keeps its state: "Restart" stays offered, and
/// the version is not offered for install again.
fn start_check(inner: &Inner) -> bool {
    let switched = {
        let mut u = inner.update.lock().unwrap_or_else(|e| e.into_inner());
        match u.state.as_str() {
            "installing" => return false,
            "installed" => false,
            _ => {
                u.state = "checking".into();
                true
            }
        }
    };
    if switched {
        inner.set_update(|_| {});
    }
    true
}

/// The state this check must not replace: an install in progress, or one done that waits for a
/// restart (until then, the running binary is still `CURRENT`).
fn kept_by_check(state: &str) -> bool {
    matches!(state, "installing" | "installed")
}

/// Records the outcome of a check started by [`start_check`] (`res`: the latest published release;
/// `here`: how this computer can install it).
fn finish_check(inner: &Inner, res: Result<Option<Release>>, here: InstallHere) -> Result<UpdateStatus> {
    let InstallHere { dir, blocker, fallback } = here;
    match res {
        Ok(rel) => {
            // Only a strict `vX.Y.Z` tag is an offered version.
            let latest = rel.as_ref().map(|r| r.tag_name.strip_prefix('v').unwrap_or(&r.tag_name).to_string()).filter(|v| valid_version(v));
            let available = latest.as_deref().map(|l| newer(l, CURRENT)).unwrap_or(false);
            let mut was_installed = false;
            inner.set_update(|u| {
                was_installed = u.state == "installed";
                u.latest = latest.clone();
                u.available = available;
                u.url = rel.as_ref().and_then(|r| r.html_url.as_deref()).and_then(release_page);
                u.notes = rel.as_ref().and_then(|r| r.body.as_deref()).and_then(release_notes);
                u.published_at = rel.as_ref().and_then(|r| r.published_at.as_deref()).and_then(release_date);
                u.checked_at = Some(crate::now_iso());
                // An install started during the check, or done before it, keeps its state and its message.
                if !kept_by_check(&u.state) {
                    u.state = "idle".into();
                    u.source_dir = dir.as_ref().map(|d| d.display().to_string());
                    u.can_install = blocker.is_none();
                    u.prebuilt_fallback = fallback;
                    u.message = blocker.clone();
                }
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
                if !kept_by_check(&u.state) {
                    u.state = "error".into();
                    u.message = Some(format!("Vérification impossible : {msg}"));
                }
                u.checked_at = Some(crate::now_iso());
            });
            return Err(e);
        }
    }
    Ok(inner.update_status())
}

/// The periodic check may install `st` on its own (automatic install on, no meeting in progress).
fn auto_install_due(st: &UpdateStatus) -> bool {
    st.available && st.can_install && st.state == "idle"
}

/// Vérification au démarrage puis toutes les 6 h ; installation automatique si demandée,
/// hors réunion.
pub(crate) fn spawn(inner: Arc<Inner>) {
    let tasks = inner.tasks.clone();
    tasks.spawn(async move {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(30)) => {}
            _ = inner.shutdown.cancelled() => return,
        }
        loop {
            let s = inner.settings().updates;
            if s.check
                && let Ok(st) = check(&inner).await
            {
                let idle = match inner.db.live_meeting() {
                    Ok(live) => live.is_none(),
                    Err(e) => {
                        tracing::warn!("no automatic update, cannot tell whether a meeting is in progress: {e:#}");
                        false
                    }
                };
                if s.auto_install
                    && auto_install_due(&st)
                    && idle
                    && let Err(e) = install(inner.clone(), false).await
                {
                    tracing::warn!("installation automatique : {e:#}");
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(6 * 3600)) => {}
                _ = inner.shutdown.cancelled() => break,
            }
        }
    });
}
