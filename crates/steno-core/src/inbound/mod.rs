//! Checks of the data that reaches Sténo from outside: files the user picks or receives, protocol
//! lines, outputs of the user's agent, API requests. Every input path uses these helpers rather
//! than a variant of its own; each input's contract (source, format and version, limits, what is
//! refused, what is cleaned, where it is checked) is written in `docs/contracts.md` (§9, Inputs).
//!
//! Each input picks, and passes as parameters, its limits and what happens beyond them:
//! - refused (the `checked_*` helpers, [`bytes`], [`zip`], [`date`], [`version`]): files and
//!   protocol data, where a cut would change the meaning;
//! - dropped past their limit ([`lines`]): the lines of a stream, read one by one, whose next line
//!   is read as usual;
//! - cleaned and cut ([`text::single_line`], [`text::block`], [`list::single_lines`]): texts and
//!   lists that are shown or go into a prompt, and those kept in the settings.
//!
//! The refusals of [`bytes`] and [`zip`] carry a [`Refusal`]: its message is generic, and a caller
//! that names its input (a `.steno` file, a document) words its own from it with [`refusal`].
//! The field checks name the field in their message; a caller may add what the field belongs to.

pub(crate) mod bytes;
pub(crate) mod date;
pub(crate) mod lines;
pub(crate) mod list;
pub(crate) mod recording;
pub(crate) mod text;
pub(crate) mod url;
pub(crate) mod version;
pub(crate) mod zip;

use std::fmt;

/// Why [`bytes`] or [`zip`] refused an input (see [`refusal`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// More than `max` bytes: as is, once decoded or once decompressed.
    TooLarge { max: u64 },
    /// An archive of `count` entries, more than its limit.
    TooManyEntries { count: usize },
    /// Not a zip archive, where one is required.
    NotZip,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const MB: u64 = 1024 * 1024;
        match *self {
            // The limit in whole units, rounded down: what is refused is always more than it says.
            Self::TooLarge { max } if max >= MB => write!(f, "contenu trop volumineux (plus de {} Mo)", max / MB),
            Self::TooLarge { max } if max >= 1024 => write!(f, "contenu trop volumineux (plus de {} Ko)", max / 1024),
            Self::TooLarge { max } => write!(f, "contenu trop volumineux (plus de {max} octets)"),
            Self::TooManyEntries { count } => write!(f, "archive trop complexe ({count} fichiers internes)"),
            Self::NotZip => f.write_str("archive zip attendue"),
        }
    }
}

impl std::error::Error for Refusal {}

/// The [`Refusal`] that `e` is, if it is one (and not a read or format error).
pub(crate) fn refusal(e: &anyhow::Error) -> Option<Refusal> {
    e.downcast_ref::<Refusal>().copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n_messages::localize;

    #[test]
    fn refusals_name_their_limit_and_are_translated() {
        let cases = [
            (Refusal::TooLarge { max: 32 * 1024 * 1024 }, "contenu trop volumineux (plus de 32 Mo)", "content too large (over 32 MB)"),
            (Refusal::TooLarge { max: 1024 * 1024 + 1 }, "contenu trop volumineux (plus de 1 Mo)", "content too large (over 1 MB)"),
            (Refusal::TooLarge { max: 1024 * 1024 - 1 }, "contenu trop volumineux (plus de 1023 Ko)", "content too large (over 1023 KB)"),
            (Refusal::TooLarge { max: 1024 }, "contenu trop volumineux (plus de 1 Ko)", "content too large (over 1 KB)"),
            (Refusal::TooLarge { max: 1023 }, "contenu trop volumineux (plus de 1023 octets)", "content too large (over 1023 bytes)"),
            (Refusal::TooLarge { max: 0 }, "contenu trop volumineux (plus de 0 octets)", "content too large (over 0 bytes)"),
            (
                Refusal::TooManyEntries { count: 1001 },
                "archive trop complexe (1001 fichiers internes)",
                "archive too complex (1001 internal files)",
            ),
            (Refusal::NotZip, "archive zip attendue", "zip archive expected"),
        ];
        for (refusal, fr, en) in cases {
            assert_eq!(refusal.to_string(), fr);
            assert_eq!(localize("en", fr), en);
        }
    }

    #[test]
    fn a_refusal_is_found_behind_an_error_and_nothing_else_is() {
        let e = anyhow::Error::from(Refusal::NotZip);
        assert_eq!(refusal(&e), Some(Refusal::NotZip));
        assert_eq!(refusal(&anyhow::anyhow!("archive zip attendue")), None);
        assert_eq!(refusal(&anyhow::Error::from(std::io::Error::other("disk"))), None);
    }
}
