//! Format versions of files from outside.

use anyhow::{Result, bail};

/// Refuses a format version above `supported`, the highest this Sténo reads: the file was written
/// by a newer Sténo, and the user is told to update. A version below the first one is the caller's
/// to judge (usually: not a file of that format).
///
/// # Errors
///
/// Fails when `found` is above `supported`.
pub(crate) fn check_format_version(found: u64, supported: u32) -> Result<()> {
    if found > u64::from(supported) {
        bail!("ce fichier vient d'une version plus récente de Sténo : mettez Sténo à jour");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n_messages::localize;

    #[test]
    fn a_newer_version_is_refused_with_update_steno() {
        assert!(check_format_version(1, 1).is_ok());
        assert!(check_format_version(0, 1).is_ok(), "the caller judges versions below the first");
        let e = check_format_version(2, 1).unwrap_err().to_string();
        assert_eq!(e, "ce fichier vient d'une version plus récente de Sténo : mettez Sténo à jour");
        assert_eq!(localize("en", &e), "this file was made by a newer version of Sténo: update Sténo");
        assert!(check_format_version(u64::MAX, u32::MAX).is_err());
        assert!(check_format_version(u64::from(u32::MAX), u32::MAX).is_ok());
    }
}
