//! Source checkout: official remote, signed release tag and release commit.

use super::*;

/// Dossier des sources : `STENO_SOURCE_DIR`, sinon le clone dans lequel ce binaire a été compilé.
pub(crate) fn source_dir() -> Option<PathBuf> {
    let dir = std::env::var("STENO_SOURCE_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    let dir = dir.canonicalize().ok()?;
    (dir.join(".git").exists() && dir.join("Makefile").exists()).then_some(dir)
}

pub(super) fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = crate::paths::command("git").arg("-C").arg(dir).args(args).output().context("git introuvable")?;
    if !out.status.success() {
        bail!("git {} : {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Effective `origin` address (`insteadOf` rewrites applied), if any.
pub(super) fn origin_url(dir: &Path) -> Option<String> {
    git(dir, &["remote", "get-url", "origin"]).ok()
}

/// `git -C <dir> <args>` standard output, byte for byte (signed data must be neither trimmed nor
/// re-encoded).
fn git_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = crate::paths::command("git").arg("-C").arg(dir).args(args).output().context("git introuvable")?;
    if !out.status.success() {
        bail!("git {} : {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(out.stdout)
}

/// Start of the signature of a raw tag object: the last line that begins an armored block, as
/// git's `parse_signed_buffer` finds it (any `-----BEGIN ` line, so a PGP block after an SSH one
/// is not skipped). Everything before it is the signed payload.
pub(super) fn signature_start(raw: &[u8]) -> Option<usize> {
    let mut found = None;
    let mut line = 0;
    while line < raw.len() {
        if raw[line..].starts_with(b"-----BEGIN ") {
            found = Some(line);
        }
        line = raw[line..].iter().position(|&b| b == b'\n').map_or(raw.len(), |i| line + i + 1);
    }
    found
}

/// Checks that `refs/tags/<tag>` is an annotated tag **named `<tag>` in its header** (an old
/// signed tag under a new name is refused), SSH-signed (last block of the object, namespace
/// `git`) by one of the keys in `signers` (`allowed_signers` format). The signature is checked
/// in Rust ([`sshsig`]): neither GPG, `ssh-keygen`, the user's keyring nor their git
/// configuration plays any part.
pub(crate) fn verify_tag(dir: &Path, tag: &str, signers: &str) -> Result<String> {
    let tag_ref = format!("refs/tags/{tag}");
    if git(dir, &["cat-file", "-t", &tag_ref]).ok().as_deref() != Some("tag") {
        bail!("le tag {} n'est pas signé", tag);
    }
    let raw = git_bytes(dir, &["cat-file", "tag", &tag_ref])?;
    let header_len = raw.windows(2).position(|w| w == b"\n\n").unwrap_or(raw.len());
    let header = String::from_utf8_lossy(&raw[..header_len]);
    if !header.lines().any(|l| l == format!("tag {tag}")) || !header.lines().any(|l| l == "type commit") {
        bail!("le tag {} ne porte pas ce nom dans son en-tête (tag renommé)", tag);
    }
    let start = signature_start(&raw).filter(|&s| s > header_len);
    let Some(start) = start.filter(|&s| raw[s..].starts_with(b"-----BEGIN SSH SIGNATURE-----\n")) else {
        bail!("le tag {} n'est pas signé par une clé de publication de Sténo", tag);
    };
    if sshsig::allowed_fingerprints(signers, "git").is_empty() {
        bail!("aucune clé de publication connue");
    }
    match sshsig::verify(signers, "git", &raw[..start], &raw[start..]) {
        Ok(v) => Ok(format!("Good \"git\" signature for {} with ED25519 key {}", v.principal, v.fingerprint)),
        Err(e) => bail!("signature du tag {} invalide ou inconnue : {e:#}", tag),
    }
}

/// Acceptable version commit: `Cargo.toml` at this version, present on the official
/// repository's `main`, and newer than the current sources (neither a downgrade nor a rebuild
/// of the version already there). `unfinished`: a build of `oid` started and did not finish
/// (failed or interrupted), so sources exactly on `oid` may be built again.
pub(super) fn check_release_commit(dir: &Path, version: &str, oid: &str, unfinished: bool) -> Result<()> {
    let cargo = git(dir, &["show", &format!("{oid}:Cargo.toml")])?;
    let declared = toml::from_str::<toml::Value>(&cargo)
        .ok()
        .and_then(|v| v.get("workspace")?.get("package")?.get("version")?.as_str().map(String::from));
    if declared.as_deref() != Some(version) {
        bail!("le code du tag v{} n'est pas à la version {}", version, version);
    }
    git(dir, &["merge-base", "--is-ancestor", oid, "refs/remotes/origin/main"])
        .with_context(|| format!("le tag v{version} n'est pas sur la branche main du dépôt officiel"))?;
    let retry = unfinished && git(dir, &["rev-parse", "HEAD"]).is_ok_and(|head| head == oid);
    if !retry && git(dir, &["merge-base", "--is-ancestor", oid, "HEAD"]).is_ok() {
        bail!("les sources contiennent déjà la version {} : lancez `make install` à la main si besoin", version);
    }
    Ok(())
}
