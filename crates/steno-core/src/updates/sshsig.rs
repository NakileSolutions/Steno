//! SSH signature (SSHSIG) verification in Rust, in place of `ssh-keygen -Y verify`.
//!
//! Checks a detached signature (`-----BEGIN SSH SIGNATURE-----`, the format of
//! `ssh-keygen -Y sign` and of git's SSH-signed tags, OpenSSH's `PROTOCOL.sshsig`) against an
//! `allowed_signers` file, for one namespace (`git` for version tags, `steno-release` for
//! `SHA256SUMS`). Stricter than `ssh-keygen` on purpose:
//! - only Ed25519 keys and signatures (`ssh-ed25519`); any other algorithm is refused, and the
//!   signature is checked with `verify_strict` (no small-order points, canonical scalars);
//! - a key line counts only with an explicit `namespaces="…"` option naming the namespace exactly
//!   (no wildcard patterns); a line with any other option (`cert-authority`, `valid-after`…) or
//!   that does not parse grants nothing;
//! - the signature's key must be one of those lines' keys, its namespace exactly the one
//!   expected, its version 1, its reserved field empty, its hash `sha512` or `sha256`;
//! - one armored block in the exact encoding `ssh-keygen` writes (70-column base64, canonical
//!   padding), nothing but line breaks after it, at most [`MAX_ARMORED`] bytes, and no byte left
//!   over in any length-prefixed field.
//!
//! Malformed input of any kind gives an error, never a panic.

use anyhow::{Result, bail};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use sha2::Digest;

/// Largest armored signature accepted (an Ed25519 one is about 300 bytes).
const MAX_ARMORED: usize = 16 * 1024;
const BEGIN: &str = "-----BEGIN SSH SIGNATURE-----";
const END: &str = "-----END SSH SIGNATURE-----";
/// Width of the base64 lines `ssh-keygen` writes.
const LINE: usize = 70;
const MAGIC: &[u8] = b"SSHSIG";
const ED25519: &[u8] = b"ssh-ed25519";

/// Who made a verified signature.
#[derive(Debug)]
pub(crate) struct Verified {
    /// Principals of the matching `allowed_signers` line.
    pub(crate) principal: String,
    /// `SHA256:…` fingerprint of the key, as `ssh-keygen -l` shows it.
    pub(crate) fingerprint: String,
}

/// A usable key line of an `allowed_signers` file.
struct AllowedKey {
    principals: String,
    namespaces: Vec<String>,
    /// Wire encoding of the public key (`string "ssh-ed25519" || string key`).
    blob: Vec<u8>,
}

/// Reader of SSH wire encoding (RFC 4251 `uint32` and `string`).
struct Wire<'a>(&'a [u8]);

impl<'a> Wire<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if n > self.0.len() {
            return None;
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Some(head)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).and_then(|b| b.try_into().ok()).map(u32::from_be_bytes)
    }
    fn string(&mut self) -> Option<&'a [u8]> {
        let n = usize::try_from(self.u32()?).ok()?;
        self.take(n)
    }
    fn done(&self) -> bool {
        self.0.is_empty()
    }
}

/// Appends an SSH `string` (length-prefixed bytes).
fn put_string(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(&u32::try_from(s.len()).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(s);
}

/// The 32-byte key of an Ed25519 public key blob, if the blob is exactly that.
fn ed25519_key(blob: &[u8]) -> Option<[u8; 32]> {
    let mut w = Wire(blob);
    (w.string()? == ED25519).then_some(())?;
    let key = w.string()?.try_into().ok()?;
    w.done().then_some(key)
}

/// `SHA256:…` fingerprint of a public key blob.
fn fingerprint(blob: &[u8]) -> String {
    format!("SHA256:{}", STANDARD_NO_PAD.encode(sha2::Sha256::digest(blob)))
}

/// Splits a line into words; a double-quoted part (`namespaces="a,b"`) stays in its word.
fn words(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = None;
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        if c == '"' {
            quoted = !quoted;
        }
        if c.is_whitespace() && !quoted {
            if let Some(s) = start.take() {
                out.push(&line[s..i]);
            }
        } else {
            start.get_or_insert(i);
        }
    }
    if let Some(s) = start {
        out.push(&line[s..]);
    }
    out
}

/// The namespaces of an options word, if it is exactly one `namespaces="…"` option.
fn namespaces_option(options: &str) -> Option<Vec<String>> {
    let value = options.strip_prefix("namespaces=\"")?.strip_suffix('"')?;
    if value.is_empty() || value.contains('"') {
        return None;
    }
    Some(value.split(',').map(|n| n.trim().to_string()).collect())
}

/// Usable key lines of `signers` (see the module documentation for what is ignored).
fn allowed_keys(signers: &str) -> Vec<AllowedKey> {
    signers
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|line| {
            // principals options keytype base64 [comment]
            let w = words(line);
            let (principals, options, key_type, b64) = (w.first()?, w.get(1)?, w.get(2)?, w.get(3)?);
            let namespaces = namespaces_option(options)?;
            if key_type.as_bytes() != ED25519 {
                return None;
            }
            let blob = STANDARD.decode(b64).ok()?;
            ed25519_key(&blob)?;
            Some(AllowedKey { principals: principals.to_string(), namespaces, blob })
        })
        .collect()
}

/// `SHA256:…` fingerprints of the keys of `signers` allowed for `namespace`.
pub(crate) fn allowed_fingerprints(signers: &str, namespace: &str) -> Vec<String> {
    allowed_keys(signers).iter().filter(|k| k.namespaces.iter().any(|n| n == namespace)).map(|k| fingerprint(&k.blob)).collect()
}

/// Armored form of an SSHSIG blob, exactly as `ssh-keygen -Y sign` writes it (final line break
/// included).
fn armor(blob: &[u8]) -> String {
    let b64 = STANDARD.encode(blob);
    let mut out = format!("{BEGIN}\n");
    for chunk in b64.as_bytes().chunks(LINE) {
        out.push_str(&String::from_utf8_lossy(chunk));
        out.push('\n');
    }
    out.push_str(END);
    out.push('\n');
    out
}

/// Decoded SSHSIG blob.
struct Parsed<'a> {
    key_blob: &'a [u8],
    key: [u8; 32],
    namespace: &'a [u8],
    hash_alg: &'a [u8],
    signature: [u8; 64],
}

fn parse(blob: &[u8]) -> Option<Parsed<'_>> {
    let mut w = Wire(blob);
    (w.take(MAGIC.len())? == MAGIC).then_some(())?;
    (w.u32()? == 1).then_some(())?;
    let key_blob = w.string()?;
    let key = ed25519_key(key_blob)?;
    let namespace = w.string()?;
    w.string()?.is_empty().then_some(())?;
    let hash_alg = w.string()?;
    let mut sig = Wire(w.string()?);
    w.done().then_some(())?;
    (sig.string()? == ED25519).then_some(())?;
    let signature = sig.string()?.try_into().ok()?;
    sig.done().then_some(())?;
    Some(Parsed { key_blob, key, namespace, hash_alg, signature })
}

/// Verifies the armored SSH signature `armored` of `message` for `namespace` against the keys
/// of `signers` (`allowed_signers` format).
pub(crate) fn verify(signers: &str, namespace: &str, message: &[u8], armored: &[u8]) -> Result<Verified> {
    if armored.len() > MAX_ARMORED {
        bail!("signature SSH trop grande");
    }
    let end = armored.iter().rposition(|b| !b"\r\n".contains(b)).map_or(0, |i| i + 1);
    let Ok(text) = std::str::from_utf8(&armored[..end]) else {
        bail!("ce n'est pas une signature SSH");
    };
    let Some(body) = text.strip_prefix(BEGIN).and_then(|t| t.strip_suffix(END)) else {
        bail!("ce n'est pas une signature SSH");
    };
    let Ok(blob) = STANDARD.decode(body.replace('\n', "")) else {
        bail!("signature SSH mal formée");
    };
    // Only the exact encoding ssh-keygen writes: one block, canonical base64 and line width.
    if armor(&blob).trim_end() != text {
        bail!("signature SSH mal formée");
    }
    let Some(sig) = parse(&blob) else {
        bail!("signature SSH mal formée ou non prise en charge (Ed25519 seulement)");
    };
    if sig.namespace != namespace.as_bytes() {
        let found = String::from_utf8_lossy(sig.namespace).escape_debug().to_string();
        bail!("signature SSH destinée à un autre usage (espace de noms « {} », attendu « {} »)", found, namespace);
    }
    let digest = match sig.hash_alg {
        b"sha512" => sha2::Sha512::digest(message).to_vec(),
        b"sha256" => sha2::Sha256::digest(message).to_vec(),
        _ => bail!("signature SSH : algorithme de hachage non pris en charge"),
    };
    let Some(signer) = allowed_keys(signers).into_iter().find(|k| k.blob == sig.key_blob && k.namespaces.iter().any(|n| n == namespace))
    else {
        bail!("signature SSH faite par une clé qui n'est pas autorisée à signer");
    };
    // What is signed (PROTOCOL.sshsig): magic, namespace, reserved, hash algorithm, H(message).
    let mut signed = MAGIC.to_vec();
    put_string(&mut signed, namespace.as_bytes());
    put_string(&mut signed, b"");
    put_string(&mut signed, sig.hash_alg);
    put_string(&mut signed, &digest);
    let signature = ed25519_dalek::Signature::from_bytes(&sig.signature);
    let valid = ed25519_dalek::VerifyingKey::from_bytes(&sig.key).is_ok_and(|k| k.verify_strict(&signed, &signature).is_ok());
    if !valid {
        bail!("la signature SSH ne correspond pas aux données signées");
    }
    Ok(Verified { principal: signer.principals, fingerprint: fingerprint(&signer.blob) })
}

/// Test signing with a throwaway Ed25519 key, in the format of `ssh-keygen -Y sign`.
#[cfg(test)]
pub(super) mod testing {
    use super::*;
    use ed25519_dalek::ed25519::signature::Signer;

    /// Throwaway key from a fixed seed (never a release key).
    pub(crate) struct TestKey(ed25519_dalek::SigningKey);

    impl TestKey {
        pub(crate) fn new(seed: u8) -> Self {
            Self(ed25519_dalek::SigningKey::from_bytes(&[seed; 32]))
        }

        fn blob(&self) -> Vec<u8> {
            let mut blob = Vec::new();
            put_string(&mut blob, ED25519);
            put_string(&mut blob, self.0.verifying_key().as_bytes());
            blob
        }

        /// `ssh-ed25519 AAAA…`, as in a `.pub` file.
        pub(crate) fn public(&self) -> String {
            format!("ssh-ed25519 {}", STANDARD.encode(self.blob()))
        }

        /// Armored SSHSIG signature of `message` for `namespace`.
        pub(crate) fn sign(&self, namespace: &str, message: &[u8]) -> String {
            let mut signed = MAGIC.to_vec();
            put_string(&mut signed, namespace.as_bytes());
            put_string(&mut signed, b"");
            put_string(&mut signed, b"sha512");
            put_string(&mut signed, &sha2::Sha512::digest(message));
            let mut sig = Vec::new();
            put_string(&mut sig, ED25519);
            put_string(&mut sig, &self.0.sign(&signed).to_bytes());
            let mut blob = MAGIC.to_vec();
            blob.extend_from_slice(&1u32.to_be_bytes());
            put_string(&mut blob, &self.blob());
            put_string(&mut blob, namespace.as_bytes());
            put_string(&mut blob, b"");
            put_string(&mut blob, b"sha512");
            put_string(&mut blob, &sig);
            armor(&blob)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::TestKey;
    use super::*;

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/release-signatures/");

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{DIR}{name}")).unwrap()
    }

    fn signers() -> String {
        String::from_utf8(fixture("allowed_signers")).unwrap()
    }

    fn check(sig: &[u8]) -> Result<Verified> {
        verify(&signers(), "steno-release", &fixture("SHA256SUMS"), sig)
    }

    fn refused(sig: &[u8], why: &str) {
        let e = check(sig).unwrap_err().to_string();
        assert!(e.contains(why), "expected \"{why}\", got \"{e}\"");
    }

    #[test]
    fn signature_made_by_ssh_keygen_verifies() {
        let v = check(&fixture("valid.sig")).unwrap();
        assert_eq!(v.principal, "release@test");
        assert_eq!(vec![v.fingerprint], allowed_fingerprints(&signers(), "git"));
        // Without the final line break too.
        check(fixture("valid.sig").trim_ascii_end()).unwrap();
    }

    #[test]
    fn fingerprints_match_ssh_keygen() {
        // stranger.fingerprint: `ssh-keygen -lf stranger.pub` (generate.sh).
        let line = String::from_utf8(fixture("stranger.pub")).unwrap();
        let blob = STANDARD.decode(line.split_whitespace().nth(1).unwrap()).unwrap();
        assert_eq!(fingerprint(&blob), String::from_utf8(fixture("stranger.fingerprint")).unwrap().trim());
        assert_eq!(allowed_fingerprints(&signers(), "steno-release").len(), 1);
    }

    #[test]
    fn signatures_made_here_are_what_ssh_keygen_writes() {
        // Same layout as ssh-keygen's output, so the test signing used for git tags is realistic.
        let key = TestKey::new(9);
        let signers = format!("t@test namespaces=\"steno-release\" {}", key.public());
        let sig = key.sign("steno-release", b"data");
        assert!(verify(&signers, "steno-release", b"data", sig.as_bytes()).is_ok());
        let ours: Vec<usize> = sig.lines().map(str::len).collect();
        let theirs: Vec<usize> = String::from_utf8(fixture("valid.sig")).unwrap().lines().map(str::len).collect();
        assert_eq!(ours, theirs);
    }

    #[test]
    fn tampered_data_is_refused() {
        let mut sums = fixture("SHA256SUMS");
        sums[0] ^= 1;
        for data in [&sums[..], b"", &[&fixture("SHA256SUMS")[..], b"\n"].concat()] {
            let e = verify(&signers(), "steno-release", data, &fixture("valid.sig")).unwrap_err();
            assert!(e.to_string().contains("ne correspond pas"), "{e}");
        }
    }

    #[test]
    fn another_namespace_is_refused() {
        refused(&fixture("wrong-namespace.sig"), "autre usage");
        refused(&fixture("namespace-git.sig"), "autre usage");
        // A tag signature is not a checksum signature, and the other way round.
        let e = verify(&signers(), "git", &fixture("SHA256SUMS"), &fixture("valid.sig")).unwrap_err();
        assert!(e.to_string().contains("autre usage"), "{e}");
        assert!(verify(&signers(), "git", &fixture("SHA256SUMS"), &fixture("namespace-git.sig")).is_ok());
        // Prefixes and patterns do not match a namespace.
        for ns in ["steno", "steno-release-x", "steno-*", "*", ""] {
            assert!(verify(&signers(), ns, &fixture("SHA256SUMS"), &fixture("valid.sig")).is_err(), "{ns}");
        }
    }

    #[test]
    fn a_key_must_be_allowed_for_the_namespace() {
        refused(&fixture("unknown-key.sig"), "pas autorisée");
        let line = signers().lines().find(|l| l.starts_with("release@test")).unwrap().to_string();
        let key = line.splitn(3, ' ').nth(2).unwrap();
        let sums = fixture("SHA256SUMS");
        let sig = fixture("valid.sig");
        for (signers, ok) in [
            (line.clone(), true),
            (format!("release@test namespaces=\"steno-release\" {key}"), true),
            (format!("release@test namespaces=\"other, steno-release\" {key}"), true),
            (format!("  release@test\tnamespaces=\"steno-release\"   {key} comment"), true),
            // Only for tags.
            (format!("release@test namespaces=\"git\" {key}"), false),
            // No namespaces option: ssh-keygen would allow every namespace, not this verifier.
            (format!("release@test {key}"), false),
            (format!("release@test namespaces=\"*\" {key}"), false),
            (format!("release@test namespaces=\"steno-*\" {key}"), false),
            (format!("release@test namespaces=\"\" {key}"), false),
            // Options this verifier does not implement: the line grants nothing.
            (format!("release@test cert-authority,namespaces=\"steno-release\" {key}"), false),
            (format!("release@test namespaces=\"steno-release\",valid-before=\"20990101\" {key}"), false),
            (format!("# {line}"), false),
            (String::new(), false),
            // Key type and key blob that disagree, broken base64, truncated key.
            (line.replace("ssh-ed25519", "ssh-rsa"), false),
            (line.replace("AAAAC3", "AAAAC4"), false),
            (format!("{}x", line.split(" ssh-ed25519 ").next().unwrap()), false),
            (line.replace(key.split(' ').nth(1).unwrap(), &key.split(' ').nth(1).unwrap()[..40]), false),
        ] {
            assert_eq!(verify(&signers, "steno-release", &sums, &sig).is_ok(), ok, "{signers}");
        }
    }

    #[test]
    fn other_algorithms_are_refused() {
        // Allowed by the file and accepted by ssh-keygen (generate.sh), refused here.
        refused(&fixture("ecdsa.sig"), "Ed25519 seulement");
        refused(&fixture("rsa.sig"), "Ed25519 seulement");
    }

    #[test]
    fn malformed_signatures_are_refused_without_panicking() {
        let good = fixture("valid.sig");
        let text = String::from_utf8(good.clone()).unwrap();
        let body: Vec<&str> = text.lines().collect();
        let mut cases: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"\n".to_vec(),
            b"garbage".to_vec(),
            format!("{BEGIN}\n{END}\n").into_bytes(),
            format!("{BEGIN}\nZmF1eA==\n{END}\n").into_bytes(),
            format!("{BEGIN}\n!!!!\n{END}\n").into_bytes(),
            text.replace("SSH SIGNATURE", "PGP SIGNATURE").into_bytes(),
            text.replace('\n', "\r\n").into_bytes(),
            format!("{text}{text}").into_bytes(),
            format!("x{text}").into_bytes(),
            format!("{text}trailing\n").into_bytes(),
            // A line dropped, lines joined, the last line cut short.
            [&body[..2], &body[3..]].concat().join("\n").into_bytes(),
            [&body[..1], &[&[body[1], body[2]].concat()[..]], &body[3..]].concat().join("\n").into_bytes(),
            [&body[..body.len() - 2], &[&body[body.len() - 2][..10]], &body[body.len() - 1..]].concat().join("\n").into_bytes(),
            vec![b'A'; MAX_ARMORED + 1],
            format!("{BEGIN}\n{}\n{END}", "A".repeat(4000)).into_bytes(),
        ];
        // Every single-character change of the armored text.
        for i in 0..good.len() {
            for c in [b'A', b'B', b'/', b'=', b'\n', 0xff] {
                let mut s = good.clone();
                if s[i] != c {
                    s[i] = c;
                    cases.push(s);
                }
            }
        }
        // Valid base64 of broken blobs: every truncation, and extra bytes.
        let blob = STANDARD.decode(body[1..body.len() - 1].concat()).unwrap();
        for n in 0..blob.len() {
            cases.push(armor(&blob[..n]).into_bytes());
        }
        cases.push(armor(&[&blob[..], b"\0"].concat()).into_bytes());
        for case in cases {
            assert!(check(&case).is_err(), "{}", String::from_utf8_lossy(&case));
        }
    }

    #[test]
    fn every_field_of_the_blob_is_checked() {
        // Re-encoded blobs that keep a valid layout but change one field.
        let key = TestKey::new(3);
        let signers = format!("t@test namespaces=\"steno-release\" {}", key.public());
        let sig = key.sign("steno-release", b"data");
        let body: String = sig.lines().filter(|l| !l.starts_with("-----")).collect();
        let blob = STANDARD.decode(body).unwrap();
        let p = parse(&blob).unwrap();
        let rebuild = |version: u32, key_blob: &[u8], ns: &[u8], reserved: &[u8], hash: &[u8], sig_type: &[u8], sig: &[u8]| {
            let mut s = Vec::new();
            put_string(&mut s, sig_type);
            put_string(&mut s, sig);
            let mut b = MAGIC.to_vec();
            b.extend_from_slice(&version.to_be_bytes());
            for field in [key_blob, ns, reserved, hash, &s] {
                put_string(&mut b, field);
            }
            armor(&b)
        };
        let same = rebuild(1, p.key_blob, p.namespace, b"", p.hash_alg, ED25519, &p.signature);
        assert_eq!(same, sig, "rebuilding gives the same signature");
        let mut flipped = p.signature;
        flipped[0] ^= 1;
        for bad in [
            rebuild(2, p.key_blob, p.namespace, b"", p.hash_alg, ED25519, &p.signature),
            rebuild(0, p.key_blob, p.namespace, b"", p.hash_alg, ED25519, &p.signature),
            rebuild(1, p.key_blob, p.namespace, b"x", p.hash_alg, ED25519, &p.signature),
            rebuild(1, p.key_blob, p.namespace, b"", b"sha1", ED25519, &p.signature),
            rebuild(1, p.key_blob, p.namespace, b"", b"sha256", ED25519, &p.signature),
            rebuild(1, p.key_blob, p.namespace, b"", p.hash_alg, b"ssh-rsa", &p.signature),
            rebuild(1, p.key_blob, p.namespace, b"", p.hash_alg, ED25519, &p.signature[..63]),
            rebuild(1, p.key_blob, p.namespace, b"", p.hash_alg, ED25519, &flipped),
            rebuild(1, &[p.key_blob, b"\0"].concat(), p.namespace, b"", p.hash_alg, ED25519, &p.signature),
        ] {
            assert!(verify(&signers, "steno-release", b"data", bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn words_keep_quoted_parts_together() {
        assert_eq!(words("a  b=\"c d\" e\tf "), ["a", "b=\"c d\"", "e", "f"]);
        assert_eq!(words(""), Vec::<&str>::new());
        assert_eq!(words("\"unterminated x"), ["\"unterminated x"]);
    }
}
