//! Lists from outside (a JSON array…): bounded while they are read, refused over their limit.

use anyhow::{Result, anyhow};
use serde::{Deserialize, Deserializer};

/// A list of at most `limit` items is kept whole; a longer one is kept up to `limit + 1` items and
/// the rest is skipped without being kept, for [`checked_len`] to refuse it: an input cannot make
/// the reader hold more than that, whatever it declares. Used through a
/// `#[serde(deserialize_with = "…")]` wrapper that names the limit.
///
/// # Errors
///
/// Fails when the value is not a list, or when an item cannot be read.
pub(crate) fn bounded<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D, limit: usize) -> Result<Vec<T>, D::Error> {
    struct Bounded<T>(usize, std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Bounded<T> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a list")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            let mut out = Vec::new();
            while out.len() <= self.0 {
                match seq.next_element()? {
                    Some(x) => out.push(x),
                    None => return Ok(out),
                }
            }
            while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
            Ok(out)
        }
    }
    d.deserialize_seq(Bounded(limit, std::marker::PhantomData))
}

/// Refuses a list of more than `max` items.
///
/// # Errors
///
/// Fails when `len` is above `max`, naming `field`.
pub(crate) fn checked_len(field: &str, len: usize, max: usize) -> Result<()> {
    if len > max {
        return Err(anyhow!("trop d'éléments dans {field} (plus de {max})"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n_messages::localize;

    fn read(json: &str, limit: usize) -> serde_json::Result<Vec<String>> {
        bounded(&mut serde_json::Deserializer::from_str(json), limit)
    }

    #[test]
    fn a_list_is_kept_up_to_its_limit_and_one_more() {
        assert_eq!(read("[]", 3).unwrap(), Vec::<String>::new());
        assert_eq!(read(r#"["a","b","c"]"#, 3).unwrap(), ["a", "b", "c"]);
        assert_eq!(read(r#"["a","b","c","d"]"#, 3).unwrap(), ["a", "b", "c", "d"], "the limit and one more, to refuse it");
        let long = format!("[{}]", vec!["\"x\""; 10_000].join(","));
        assert_eq!(read(&long, 3).unwrap().len(), 4);
        assert_eq!(read(r#"["a"]"#, 0).unwrap(), ["a"]);
        // What is skipped is still read as JSON: a broken tail is an error, not a shorter list.
        assert!(read(r#"["a","b","c","d",nope]"#, 1).is_err());
        assert!(read(r#"{"a":1}"#, 3).is_err());
        assert!(read(r#"["a",1]"#, 3).is_err());
        // Items keep their content: cleaning is the field checks' business.
        assert_eq!(read(r#"["\u0000\u001b \r\n"]"#, 3).unwrap(), ["\0\u{1b}\u{2028}\r\n"]);
    }

    #[test]
    fn a_list_over_its_limit_is_refused() {
        assert!(checked_len("decisions", 5_000, 5_000).is_ok());
        assert!(checked_len("decisions", 0, 0).is_ok());
        let e = checked_len("decisions", 5_001, 5_000).unwrap_err().to_string();
        assert_eq!(e, "trop d'éléments dans decisions (plus de 5000)");
        assert_eq!(localize("en", &e), "too many items in decisions (over 5000)");
    }
}
