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

/// Checks that `refs/tags/<tag>` is an annotated tag **named `<tag>` in its header** (an old
/// signed tag under a new name is refused), SSH-signed (last block of the object) by one of
/// the keys in `signers` (`allowed_signers` format). GPG is disabled and the signing key must
/// be among the expected fingerprints: neither the user's keyring nor their configuration is
/// enough to get a tag accepted.
pub(crate) fn verify_tag(dir: &Path, tag: &str, signers: &str) -> Result<String> {
    let tag_ref = format!("refs/tags/{tag}");
    if git(dir, &["cat-file", "-t", &tag_ref]).ok().as_deref() != Some("tag") {
        bail!("le tag {} n'est pas signé", tag);
    }
    let raw = git(dir, &["cat-file", "tag", &tag_ref])?;
    let header = raw.split("\n\n").next().unwrap_or("");
    if !header.lines().any(|l| l == format!("tag {tag}")) || !header.lines().any(|l| l == "type commit") {
        bail!("le tag {} ne porte pas ce nom dans son en-tête (tag renommé)", tag);
    }
    let last_block = raw.rfind("-----BEGIN ").map(|i| &raw[i..]).unwrap_or("");
    if !last_block.starts_with("-----BEGIN SSH SIGNATURE-----") || !raw.trim_end().ends_with("-----END SSH SIGNATURE-----") {
        bail!("le tag {} n'est pas signé par une clé de publication de Sténo", tag);
    }
    let expected = signer_fingerprints(signers);
    if expected.is_empty() {
        bail!("aucune clé de publication connue");
    }
    let tmp = std::env::temp_dir().join(format!("steno-signers-{}", uuid::Uuid::new_v4().simple()));
    crate::paths::write_private(&tmp, signers.as_bytes())?;
    let signers_cfg = format!("gpg.ssh.allowedSignersFile={}", tmp.display());
    let out = crate::paths::command("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "gpg.format=ssh", "-c", "gpg.ssh.program=ssh-keygen", "-c", &signers_cfg, "-c", "gpg.ssh.revocationFile="])
        .args(["-c", "gpg.program=/usr/bin/false", "-c", "gpg.openpgp.program=/usr/bin/false", "-c", "gpg.x509.program=/usr/bin/false"])
        .args(["verify-tag", &tag_ref])
        .output()
        .context("git introuvable");
    let _ = std::fs::remove_file(&tmp);
    let out = out?;
    let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if !out.status.success() {
        bail!("signature du tag {} invalide ou inconnue : {}", tag, detail);
    }
    let good = detail.lines().find(|l| l.starts_with("Good \"git\" signature")).unwrap_or("");
    if !expected.iter().any(|fp| good.split_whitespace().any(|w| w == fp)) {
        bail!("signature du tag {} invalide ou inconnue : {}", tag, detail);
    }
    Ok(detail)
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
