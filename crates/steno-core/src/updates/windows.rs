//! In-app update on Windows (issue #971): the NSIS installer of the release, verified, then run
//! silently once the app has quit.
//!
//! `scripts/install.sh` does not run on Windows (no `/bin/sh`, and `ssh-keygen` is an optional
//! feature there), so the core does the same checks itself, in this order, and stops at the first
//! failure:
//! 1. `SHA256SUMS` is signed by a release key (`SHA256SUMS.sig`, namespace `steno-release`,
//!    checked by the Rust verifier [`super::sshsig`] against the keys compiled into this binary);
//! 2. it lists the installer's file name on exactly one line;
//! 3. the downloaded installer has that SHA-256.
//!
//! Only then is the installer kept, in Sténo's own data folder, as the *staged* update. It runs
//! (`/S`, silent; `/R` also starts the new version) when the user quits or restarts Sténo: the
//! NSIS installer cannot replace the files of a running app. Its hash is checked again just
//! before it starts. The installer carries no Authenticode signature (`docs/decisions.md`,
//! D-005): nothing here checks one, and nothing skips the checks above.

use super::*;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::sync::Mutex;

/// Namespace of the release checksums signature (`scripts/sign-release.sh`).
const NAMESPACE: &str = "steno-release";
/// Largest `SHA256SUMS` or `SHA256SUMS.sig` accepted: a few lines.
const MAX_SMALL_FILE: u64 = 64 * 1024;
/// Largest installer accepted (the NSIS bundle is about 100 MB with the speech runtime).
const MAX_INSTALLER: u64 = 1024 * 1024 * 1024;

/// Release asset name of the Windows installer of `version` (`.github/workflows/release.yml`).
pub(crate) fn installer_name(version: &str) -> String {
    format!("Steno-{version}-windows-x64-setup.exe")
}

/// The SHA-256 that the signed `sums` give for `file`: exactly one line `<64 hex>  <file>`, as
/// `sha256sum` writes it. Any other line is ignored; a second line for `file` is refused.
pub(super) fn listed_hash(sums: &str, file: &str) -> Result<[u8; 32]> {
    let mut found = None;
    for line in sums.lines() {
        let Some((hash, name)) = line.split_once("  ") else { continue };
        if name != file {
            continue;
        }
        if found.is_some() {
            bail!("{file} figure plusieurs fois dans SHA256SUMS");
        }
        found = Some(parse_hex(hash).with_context(|| format!("empreinte de {file} illisible dans SHA256SUMS"))?);
    }
    found.with_context(|| format!("{file} ne figure pas dans le SHA256SUMS signé"))
}

/// 64 lowercase hexadecimal digits, as `sha256sum` writes them.
fn parse_hex(hex: &str) -> Option<[u8; 32]> {
    let digits = hex.as_bytes();
    if digits.len() != 64 || !digits.iter().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b)) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in digits.chunks(2).enumerate() {
        out[i] = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// SHA-256 of the file at `path`, read in chunks.
pub(super) fn file_sha256(path: &Path) -> Result<[u8; 32]> {
    let mut f = std::fs::File::open(path).with_context(|| format!("lecture de {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

/// Checks a downloaded release, in the order of the module documentation: the signature of
/// `sums` (by a key of `signers`), then the line for `file`, then the hash of `installer`. The
/// installer is not even read when the signature or the line is wrong. Returns its SHA-256.
pub(super) fn verify_download(signers: &str, sums: &[u8], sig: &[u8], file: &str, installer: &Path) -> Result<[u8; 32]> {
    sshsig::verify(signers, NAMESPACE, sums, sig).context("SHA256SUMS n'est pas signé par une clé de publication de Sténo")?;
    let sums = std::str::from_utf8(sums).context("SHA256SUMS illisible")?;
    let expected = listed_hash(sums, file)?;
    let got = file_sha256(installer)?;
    if got != expected {
        bail!("{file} ne correspond pas au SHA256SUMS signé");
    }
    Ok(got)
}

/// An installer that passed [`verify_download`], waiting for the app to quit.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Staged {
    pub(super) path: PathBuf,
    pub(super) sha256: [u8; 32],
}

/// The staged update of this process, if any.
static STAGED: Mutex<Option<Staged>> = Mutex::new(None);

/// Folder where the installer of `version` is downloaded and kept: inside Sténo's data folder,
/// which only this user can read or write (`paths`).
fn staging_dir(version: &str) -> PathBuf {
    crate::paths::home().join("updates").join(version)
}

/// Downloads `url` to `dest` with curl, HTTPS only (redirects included), at most `max` bytes.
fn download(url: &str, dest: &Path, max: u64, log: &mut std::fs::File) -> Result<()> {
    use std::io::Write;
    writeln!(log, "downloading {url}")?;
    let curl = crate::paths::resolve_program("curl").ok().context("curl introuvable")?;
    let out = crate::paths::command(curl)
        .args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--retry", "3", "--max-time", "1800"])
        .args(["--max-filesize", &max.to_string(), "-H", "User-Agent: steno-updater", "-o"])
        .arg(dest)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .output()
        .context("curl introuvable")?;
    log.write_all(&out.stderr)?;
    if !out.status.success() {
        bail!("téléchargement impossible : {url}");
    }
    let size = std::fs::metadata(dest)?.len();
    if size > max {
        bail!("téléchargement impossible : {url}");
    }
    Ok(())
}

/// Reads a small downloaded file (bounded by [`MAX_SMALL_FILE`]).
fn read_small(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?.take(MAX_SMALL_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SMALL_FILE {
        bail!("{} est trop grand", path.display());
    }
    Ok(bytes)
}

/// Downloads the Windows installer of `version` with the release's `SHA256SUMS` and
/// `SHA256SUMS.sig`, verifies them ([`verify_download`], against [`RELEASE_SIGNERS`]) and stages
/// the installer. Nothing is staged, and the downloaded files are removed, when a check fails.
pub(super) fn stage(version: &str, log: &Path) -> Result<()> {
    use std::io::Write;
    if !valid_version(version) {
        bail!("numéro de version invalide : {version}");
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
    writeln!(f, "\n=== {} : Windows installer of {version} ===", crate::now_iso())?;
    let dir = staging_dir(version);
    // A fresh folder: never a file a previous attempt (or anyone else) left there.
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::create_dir_all(&dir)?;
    let file = installer_name(version);
    let base = format!("https://github.com/{REPO}/releases/download/v{version}");
    let result = (|| -> Result<[u8; 32]> {
        download(&format!("{base}/SHA256SUMS"), &dir.join("SHA256SUMS"), MAX_SMALL_FILE, &mut f)?;
        download(&format!("{base}/SHA256SUMS.sig"), &dir.join("SHA256SUMS.sig"), MAX_SMALL_FILE, &mut f)?;
        download(&format!("{base}/{file}"), &dir.join(&file), MAX_INSTALLER, &mut f)?;
        let sums = read_small(&dir.join("SHA256SUMS"))?;
        let sig = read_small(&dir.join("SHA256SUMS.sig"))?;
        verify_download(RELEASE_SIGNERS, &sums, &sig, &file, &dir.join(&file))
    })();
    match result {
        Ok(sha256) => {
            writeln!(f, "verified: SHA256SUMS signed by a release key, {file} matches it")?;
            *STAGED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Staged { path: dir.join(&file), sha256 });
            writeln!(f, "=== staged: runs when Sténo quits or restarts ===")?;
            Ok(())
        }
        Err(e) => {
            writeln!(f, "verification failed: {e:#}. Nothing was installed.")?;
            let _ = std::fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

/// Arguments of the staged installer: silent, and `/R` to start the new version afterwards
/// (Tauri's NSIS template, `.onInstSuccess`).
pub(super) fn installer_args(relaunch: bool) -> Vec<&'static str> {
    if relaunch { vec!["/S", "/R"] } else { vec!["/S"] }
}

/// The staged installer, if its file still has the verified hash. Taken: it runs at most once.
pub(super) fn take_checked(staged: &Mutex<Option<Staged>>) -> Result<Option<Staged>> {
    let Some(s) = staged.lock().unwrap_or_else(|e| e.into_inner()).take() else { return Ok(None) };
    if file_sha256(&s.path)? != s.sha256 {
        bail!("l'installateur téléchargé a changé depuis sa vérification : rien n'a été installé");
    }
    Ok(Some(s))
}

/// Starts the staged installer, if any, detached from this process, which is about to exit.
/// `relaunch`: the installer starts the new version once done ("Restart"). Returns whether an
/// installer was started. Called once the core has wound down.
pub(crate) fn launch_staged(relaunch: bool) -> Result<bool> {
    let Some(s) = take_checked(&STAGED)? else { return Ok(false) };
    let mut cmd = std::process::Command::new(&s.path);
    cmd.args(installer_args(relaunch)).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
    cmd.stderr(std::process::Stdio::null());
    spawn_detached(cmd).with_context(|| format!("lancement de {}", s.path.display()))?;
    tracing::info!("update installer started: {}", s.path.display());
    Ok(true)
}

/// Starts `cmd` without a console and outside this process's console group: it outlives the app.
#[cfg(windows)]
fn spawn_detached(mut cmd: std::process::Command) -> Result<()> {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP).spawn()?;
    Ok(())
}

/// Only Windows stages an installer ([`stage`] runs on Windows only).
#[cfg(not(windows))]
fn spawn_detached(cmd: std::process::Command) -> Result<()> {
    bail!("{} : seul Windows installe une mise à jour ainsi", cmd.get_program().to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::super::sshsig::testing::TestKey;
    use super::*;

    const FILE: &str = "Steno-9.9.9-windows-x64-setup.exe";

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// A release key line allowing `namespaces`, for the throwaway key `key`.
    fn signers(key: &TestKey, namespaces: &str) -> String {
        format!("release@test namespaces=\"{namespaces}\" {}\n", key.public())
    }

    /// A folder with the installer `content`, and the `SHA256SUMS` that lists it.
    fn release(content: &[u8]) -> (tempfile::TempDir, PathBuf, String) {
        let d = tempfile::tempdir().unwrap();
        let installer = d.path().join(FILE);
        std::fs::write(&installer, content).unwrap();
        let sums = format!(
            "{}  Steno-9.9.9-macos-arm64.tar.gz\n{}  {FILE}\n{}  install.sh\n",
            "0".repeat(64),
            hex(&Sha256::digest(content)),
            "1".repeat(64)
        );
        (d, installer, sums)
    }

    fn refused(r: Result<[u8; 32]>, why: &str) {
        let e = format!("{:#}", r.unwrap_err());
        assert!(e.contains(why), "expected \"{why}\", got \"{e}\"");
    }

    #[test]
    fn the_installer_signed_and_listed_is_accepted() {
        let key = TestKey::new(7);
        let (_d, installer, sums) = release(b"installer");
        let sig = key.sign(NAMESPACE, sums.as_bytes());
        let got = verify_download(&signers(&key, "git,steno-release"), sums.as_bytes(), sig.as_bytes(), FILE, &installer).unwrap();
        assert_eq!(got, <[u8; 32]>::from(Sha256::digest(b"installer")));
    }

    #[test]
    fn the_signature_is_checked_before_the_installer_is_read() {
        // A bad signature is refused for what it is, whether the installer matches the checksums
        // or is missing (it is never opened).
        let (key, stranger) = (TestKey::new(7), TestKey::new(8));
        let (d, installer, sums) = release(b"installer");
        let missing = d.path().join("nothing-here.exe");
        let not_signed = "n'est pas signé par une clé de publication";
        for target in [&installer, &missing] {
            let by_stranger = stranger.sign(NAMESPACE, sums.as_bytes());
            refused(verify_download(&signers(&key, "steno-release"), sums.as_bytes(), by_stranger.as_bytes(), FILE, target), not_signed);
            // Signed for tags, not for checksums.
            let for_tags = key.sign("git", sums.as_bytes());
            refused(verify_download(&signers(&key, "git,steno-release"), sums.as_bytes(), for_tags.as_bytes(), FILE, target), not_signed);
            // A key allowed for tags only.
            let sig = key.sign(NAMESPACE, sums.as_bytes());
            refused(verify_download(&signers(&key, "git"), sums.as_bytes(), sig.as_bytes(), FILE, target), not_signed);
            // Checksums changed after signing.
            let tampered = sums.replace(&"0".repeat(64), &"2".repeat(64));
            refused(verify_download(&signers(&key, "steno-release"), tampered.as_bytes(), sig.as_bytes(), FILE, target), not_signed);
            // No signature at all.
            refused(verify_download(&signers(&key, "steno-release"), sums.as_bytes(), b"", FILE, target), not_signed);
        }
        // Then the line, still before the installer is read.
        let sig = key.sign(NAMESPACE, sums.as_bytes());
        refused(
            verify_download(
                &signers(&key, "steno-release"),
                sums.as_bytes(),
                sig.as_bytes(),
                "Steno-9.9.8-windows-x64-setup.exe",
                &missing,
            ),
            "ne figure pas dans le SHA256SUMS signé",
        );
    }

    #[test]
    fn an_installer_that_does_not_match_the_signed_checksums_is_refused() {
        let key = TestKey::new(7);
        let (_d, installer, sums) = release(b"installer");
        let sig = key.sign(NAMESPACE, sums.as_bytes());
        std::fs::write(&installer, b"something else").unwrap();
        refused(
            verify_download(&signers(&key, "steno-release"), sums.as_bytes(), sig.as_bytes(), FILE, &installer),
            "ne correspond pas au SHA256SUMS signé",
        );
    }

    #[test]
    fn the_installer_must_be_listed_exactly_once_with_a_well_formed_hash() {
        let h = "ab".repeat(32);
        assert_eq!(listed_hash(&format!("{h}  {FILE}\n"), FILE).unwrap(), [0xab; 32]);
        assert_eq!(listed_hash(&format!("{h}  {FILE}"), FILE).unwrap(), [0xab; 32], "no final line break");
        let refused = |sums: String, why: &str| {
            let e = format!("{:#}", listed_hash(&sums, FILE).unwrap_err());
            assert!(e.contains(why), "{sums:?}: expected \"{why}\", got \"{e}\"");
        };
        refused(format!("{h}  {FILE}\n{h}  {FILE}\n"), "plusieurs fois");
        refused(format!("{h}  {FILE}.sigstore.json\n{h}  x{FILE}\n{h} {FILE}\n{h}  *{FILE}\n"), "ne figure pas");
        refused(String::new(), "ne figure pas");
        for bad in ["AB".repeat(32), "ab".repeat(31), "ab".repeat(33), format!("{}zz", "ab".repeat(31)), format!("+{}", "a".repeat(63))] {
            refused(format!("{bad}  {FILE}\n"), "illisible");
        }
    }

    #[test]
    fn a_staged_installer_changed_after_its_check_never_runs() {
        let (_d, installer, _) = release(b"installer");
        let sha256: [u8; 32] = Sha256::digest(b"installer").into();
        let staged = Mutex::new(None);
        assert_eq!(take_checked(&staged).unwrap(), None, "nothing staged");
        *staged.lock().unwrap() = Some(Staged { path: installer.clone(), sha256 });
        assert_eq!(take_checked(&staged).unwrap(), Some(Staged { path: installer.clone(), sha256 }));
        assert_eq!(take_checked(&staged).unwrap(), None, "it runs at most once");
        std::fs::write(&installer, b"replaced").unwrap();
        *staged.lock().unwrap() = Some(Staged { path: installer.clone(), sha256 });
        assert!(take_checked(&staged).unwrap_err().to_string().contains("a changé depuis sa vérification"));
        assert_eq!(take_checked(&staged).unwrap(), None, "a refused installer is dropped");
        std::fs::remove_file(&installer).unwrap();
        *staged.lock().unwrap() = Some(Staged { path: installer, sha256 });
        assert!(take_checked(&staged).is_err(), "a missing installer");
    }

    #[test]
    fn the_installer_runs_silently_and_restarts_the_app_only_on_restart() {
        assert_eq!(installer_args(false), ["/S"]);
        assert_eq!(installer_args(true), ["/S", "/R"]);
        assert_eq!(installer_name("1.2.3"), "Steno-1.2.3-windows-x64-setup.exe");
    }
}
