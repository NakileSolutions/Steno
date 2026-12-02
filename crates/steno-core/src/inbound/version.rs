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

/// Top-level key of the format version in the TOML files Sténo writes (team settings, project
/// templates): `steno_format = 1`. Earlier versions of Sténo ignore it, as any key they do not
/// know, so a file written with it still imports there.
pub(crate) const TOML_KEY: &str = "steno_format";

/// Takes the format version ([`TOML_KEY`]) out of a TOML file Sténo wrote, so that it never
/// reaches what the file is read into: `1` when the file has none (written before it existed),
/// then checked as [`check_format_version`] does.
///
/// # Errors
///
/// Fails when the version is above `supported`, or is not a whole number of at least 1.
pub(crate) fn take_toml_version(table: &mut toml::Table, supported: u32) -> Result<u64> {
    let found = match table.remove(TOML_KEY) {
        None => 1,
        Some(toml::Value::Integer(v)) if v >= 1 => v.unsigned_abs(),
        Some(_) => bail!("version de format invalide ({TOML_KEY})"),
    };
    check_format_version(found, supported)?;
    Ok(found)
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

    fn table(toml: &str) -> toml::Table {
        toml::from_str(toml).unwrap()
    }

    #[test]
    fn a_toml_version_is_taken_out_and_checked() {
        // Absent: version 1, the files written before the key existed.
        let mut t = table("name = \"Nova\"\n");
        assert_eq!(take_toml_version(&mut t, 1).unwrap(), 1);
        assert_eq!(t, table("name = \"Nova\"\n"));
        let mut t = table("steno_format = 1\nname = \"Nova\"\n[voice]\nwake_word = \"Greffier\"\n");
        assert_eq!(take_toml_version(&mut t, 1).unwrap(), 1);
        assert!(!t.contains_key(TOML_KEY), "the key never reaches what the file is read into");
        assert_eq!(t.keys().collect::<Vec<_>>(), ["name", "voice"]);
        // Newer: refused with « update Sténo ».
        let e = take_toml_version(&mut table("steno_format = 2\n"), 1).unwrap_err().to_string();
        assert_eq!(e, "ce fichier vient d'une version plus récente de Sténo : mettez Sténo à jour");
        assert!(take_toml_version(&mut table("steno_format = 2\n"), 2).is_ok());
        assert!(take_toml_version(&mut table(&format!("steno_format = {}\n", i64::MAX)), 1).is_err());
        // Not a version: refused, whatever the value.
        for v in ["0", "-1", "\"1\"", "1.0", "true", "[1]", "{ v = 1 }"] {
            let e = take_toml_version(&mut table(&format!("steno_format = {v}\n")), 1).unwrap_err().to_string();
            assert_eq!(e, "version de format invalide (steno_format)", "{v}");
            assert_eq!(localize("en", &e), "invalid format version (steno_format)");
        }
        // A key of the same name inside a section is not the format version.
        let mut t = table("[voice]\nsteno_format = 9\n");
        assert_eq!(take_toml_version(&mut t, 1).unwrap(), 1);
    }
}
