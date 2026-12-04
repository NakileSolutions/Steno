//! Password-protected `.steno` files (issue #539): the plain file (the zip that [`super::read`]
//! checks) encrypted with XChaCha20-Poly1305, under a key derived from the password with Argon2id.
//!
//! Format, version 1 (integers little-endian):
//!
//! | Bytes | Field |
//! |---|---|
//! | 0–7 | [`MAGIC`], `STENOENC` |
//! | 8 | format version, [`VERSION`] |
//! | 9–12 | Argon2id memory, in KiB (`u32`) |
//! | 13–16 | Argon2id iterations (`u32`) |
//! | 17–20 | Argon2id parallelism (`u32`) |
//! | 21–36 | salt, 16 random bytes |
//! | 37–60 | XChaCha20 nonce, 24 random bytes |
//! | 61– | the plain file encrypted, then the 16-byte Poly1305 tag |
//!
//! The header (bytes 0–60) is the associated data of the encryption: changing any of its bytes,
//! the parameters included, makes the file unreadable, as changing the ciphertext or the tag does.
//! AEAD cannot tell a wrong password from a damaged file: both are « mot de passe incorrect ou
//! fichier endommagé ».
//!
//! The header comes from someone else: its version, the file's size and the parameters are
//! checked before anything is derived ([`KdfParams::MIN`] to [`KdfParams::MAX`]), so a crafted
//! header can neither make the reader allocate more than 256 MiB nor compute for long.
//!
//! A password is used as typed: 8 to 1,024 characters, any Unicode, neither trimmed nor
//! normalized. The derived key is wiped from memory once used, and so are the password buffers
//! Sténo owns ([`Password`]).

use super::{MAX_FILE_BYTES, invalid, too_large};
use crate::inbound;
use anyhow::{Context, Result, anyhow, bail};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, Generate, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use std::fmt;
use zeroize::Zeroizing;

/// First bytes of a protected file.
pub const MAGIC: &[u8; 8] = b"STENOENC";
/// Version of the encrypted container written, and the highest one read.
pub const VERSION: u8 = 1;
/// Bytes of the random salt.
pub const SALT_LEN: usize = 16;
/// Bytes of the random XChaCha20 nonce.
pub const NONCE_LEN: usize = 24;
/// Bytes of the header: magic, version, the three parameters, salt and nonce.
pub const HEADER_LEN: usize = MAGIC.len() + 1 + 3 * 4 + SALT_LEN + NONCE_LEN;
/// Bytes of the Poly1305 tag that ends the file.
pub const TAG_LEN: usize = 16;
/// What protecting a file adds to it.
pub const OVERHEAD: usize = HEADER_LEN + TAG_LEN;
/// Fewest characters of a password.
pub const MIN_PASSWORD_CHARS: usize = 8;
/// Most characters of a password.
pub const MAX_PASSWORD_CHARS: usize = 1_024;
/// Bytes of the key derived from the password.
const KEY_LEN: usize = 32;
/// Largest password file read ([`read_password_file`]), in bytes.
pub const MAX_PASSWORD_FILE_BYTES: u64 = 4 * 1024;

/// A password as typed, wiped from memory when it is dropped.
pub type Password = Zeroizing<String>;

/// A protected file read without a password: the interface recognises it by its code
/// ([`PasswordRequired::CODE`], `ApiError::PasswordRequired`) and asks for the password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasswordRequired;

impl PasswordRequired {
    /// Stable code of the API error (`docs/contracts.md` §5): never match on the message.
    pub const CODE: &'static str = "password_required";

    /// The refusal behind `err`, if any.
    #[must_use]
    pub fn find(err: &anyhow::Error) -> bool {
        err.chain().any(|cause| cause.downcast_ref::<Self>().is_some())
    }
}

impl fmt::Display for PasswordRequired {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ce fichier Sténo est protégé par un mot de passe")
    }
}

impl std::error::Error for PasswordRequired {}

/// A protected file that does not open with the password given: a wrong password or a damaged
/// file, which AEAD cannot tell apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrongPassword;

impl WrongPassword {
    /// The refusal behind `err`, if any.
    #[must_use]
    pub fn find(err: &anyhow::Error) -> bool {
        err.chain().any(|cause| cause.downcast_ref::<Self>().is_some())
    }
}

impl fmt::Display for WrongPassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("mot de passe incorrect ou fichier endommagé")
    }
}

impl std::error::Error for WrongPassword {}

/// Argon2id costs, as the header writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfParams {
    /// Memory, in KiB.
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
}

impl KdfParams {
    /// Written by this version: 64 MiB, 3 iterations, 1 lane.
    pub const EXPORT: Self = Self { memory_kib: 64 * 1024, iterations: 3, parallelism: 1 };
    /// The lowest a file may ask for (each cost on its own): 19 MiB, 2 iterations, 1 lane.
    pub const MIN: Self = Self { memory_kib: 19 * 1024, iterations: 2, parallelism: 1 };
    /// The highest a file may ask for (each cost on its own): 256 MiB, 10 iterations, 4 lanes.
    pub const MAX: Self = Self { memory_kib: 256 * 1024, iterations: 10, parallelism: 4 };

    /// Every cost within [`KdfParams::MIN`] and [`KdfParams::MAX`].
    pub(crate) fn within_bounds(self) -> bool {
        (Self::MIN.memory_kib..=Self::MAX.memory_kib).contains(&self.memory_kib)
            && (Self::MIN.iterations..=Self::MAX.iterations).contains(&self.iterations)
            && (Self::MIN.parallelism..=Self::MAX.parallelism).contains(&self.parallelism)
    }
}

/// The bytes start like a protected file (the rest is checked when it is read).
#[must_use]
pub fn is_protected(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

/// Refuses a password shorter than [`MIN_PASSWORD_CHARS`] or longer than [`MAX_PASSWORD_CHARS`]
/// characters. Used as typed: neither trimmed nor normalized.
///
/// # Errors
///
/// Fails for a password outside these bounds.
pub fn check_password(password: &str) -> Result<()> {
    let chars = password.chars().count();
    if chars < MIN_PASSWORD_CHARS {
        bail!("mot de passe trop court (au moins {MIN_PASSWORD_CHARS} caractères)");
    }
    if chars > MAX_PASSWORD_CHARS {
        bail!("mot de passe trop long (plus de {MAX_PASSWORD_CHARS} caractères)");
    }
    Ok(())
}

/// The password written on the first line of the file at `path` (the `steno` CLI's
/// `--password-file`: a password on the command line would be visible to the other programs of
/// the computer), without its line break (`\n` or `\r\n`); the rest of the file is not used. Read
/// with a bound ([`MAX_PASSWORD_FILE_BYTES`]), whatever size the file system reports; the buffers
/// are wiped once dropped. Its length is checked where it is used ([`check_password`]).
///
/// # Errors
///
/// Fails when the file cannot be read, holds more than [`MAX_PASSWORD_FILE_BYTES`] bytes or is
/// not UTF-8 text.
pub fn read_password_file(path: &std::path::Path) -> Result<Password> {
    let bytes = Zeroizing::new(
        inbound::bytes::read_bounded_file(path, MAX_PASSWORD_FILE_BYTES)
            .with_context(|| format!("impossible de lire {}", path.display()))?,
    );
    let Ok(text) = std::str::from_utf8(&bytes) else {
        bail!("fichier de mot de passe illisible ({} n'est pas en UTF-8)", path.display());
    };
    let line = text.split('\n').next().unwrap_or_default();
    Ok(Password::new(line.strip_suffix('\r').unwrap_or(line).to_string()))
}

/// The plain file `plain` protected by `password`, with the export costs ([`KdfParams::EXPORT`]).
pub(crate) fn encrypt(plain: &[u8], password: &str) -> Result<Vec<u8>> {
    encrypt_with(plain, password, KdfParams::EXPORT)
}

/// [`encrypt`] with the costs `params` (tests write files with other costs).
pub(crate) fn encrypt_with(plain: &[u8], password: &str, params: KdfParams) -> Result<Vec<u8>> {
    check_password(password)?;
    let salt = <[u8; SALT_LEN]>::try_generate().map_err(|_rng_failed| anyhow!("générateur aléatoire du système indisponible"))?;
    let nonce = XNonce::try_generate().map_err(|_rng_failed| anyhow!("générateur aléatoire du système indisponible"))?;
    let mut out = Vec::with_capacity(plain.len() + OVERHEAD);
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    for cost in [params.memory_kib, params.iterations, params.parallelism] {
        out.extend_from_slice(&cost.to_le_bytes());
    }
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce);
    let cipher = cipher(password, &salt, params)?;
    let sealed = cipher
        .encrypt(&nonce, Payload { msg: plain, aad: &out })
        .map_err(|_too_long| anyhow!("chiffrement du fichier Sténo impossible"))?;
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// The header of a protected file, checked.
struct Header {
    params: KdfParams,
    salt: [u8; SALT_LEN],
    nonce: XNonce,
}

/// Checks the header of the protected file `bytes` (untrusted): its size, its version, then the
/// costs it asks for. Nothing is derived here.
fn header(bytes: &[u8]) -> Result<Header> {
    if bytes.len() > MAX_FILE_BYTES + OVERHEAD {
        return Err(too_large());
    }
    let Some(&version) = bytes.get(MAGIC.len()) else {
        return Err(invalid("fichier chiffré tronqué".into()));
    };
    if version == 0 {
        bail!("ce fichier n'est pas un fichier Sténo");
    }
    // A newer container may have another header: its version first.
    inbound::version::check_format_version(u64::from(version), u32::from(VERSION))?;
    if bytes.len() < OVERHEAD {
        return Err(invalid("fichier chiffré tronqué".into()));
    }
    let word = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let at = MAGIC.len() + 1;
    let params = KdfParams { memory_kib: word(at), iterations: word(at + 4), parallelism: word(at + 8) };
    if !params.within_bounds() {
        return Err(invalid("paramètres de chiffrement hors limites".into()));
    }
    let at = at + 12;
    let mut salt = [0u8; SALT_LEN];
    salt.copy_from_slice(&bytes[at..at + SALT_LEN]);
    let mut nonce = XNonce::default();
    nonce.copy_from_slice(&bytes[at + SALT_LEN..HEADER_LEN]);
    Ok(Header { params, salt, nonce })
}

/// The plain file held by the protected file `bytes` (untrusted). Its header is checked first
/// (see [`header`]), then the password; the key is derived only after both.
///
/// # Errors
///
/// [`PasswordRequired`] without a password (once the header is checked); fails for a header that
/// is not valid, a password outside the bounds, and « mot de passe incorrect ou fichier
/// endommagé » when the file does not open with this password, whichever it is.
pub(crate) fn decrypt(bytes: &[u8], password: Option<&str>) -> Result<Vec<u8>> {
    let h = header(bytes)?;
    let password = password.ok_or(PasswordRequired)?;
    check_password(password)?;
    let cipher = cipher(password, &h.salt, h.params)?;
    let (aad, sealed) = bytes.split_at(HEADER_LEN);
    cipher.decrypt(&h.nonce, Payload { msg: sealed, aad }).map_err(|_wrong_or_damaged| WrongPassword.into())
}

/// XChaCha20-Poly1305 under the key Argon2id derives from `password` and `salt` with `params`.
/// The key is wiped once the cipher holds it, and the cipher wipes its copy when dropped.
fn cipher(password: &str, salt: &[u8], params: KdfParams) -> Result<XChaCha20Poly1305> {
    let costs = Params::new(params.memory_kib, params.iterations, params.parallelism, Some(KEY_LEN))
        .map_err(|e| anyhow!("dérivation de la clé impossible : {e}"))?;
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, costs)
        .hash_password_into(password.as_bytes(), salt, key.as_mut_slice())
        .map_err(|e| anyhow!("dérivation de la clé impossible : {e}"))?;
    XChaCha20Poly1305::new_from_slice(key.as_slice()).map_err(|e| anyhow!("dérivation de la clé impossible : {e}"))
}
