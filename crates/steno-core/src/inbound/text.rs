//! Texts from outside, single-line or multi-line, rid of what could break a line, a prompt or a
//! terminal: either cleaned and cut to their limit, or refused over it and then cleaned.

use anyhow::{Result, anyhow};

/// A character that cannot stay in a single-line text: a control character (line breaks, tab,
/// NUL, escape…) or a Unicode line or paragraph separator.
fn breaks_line(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// Whether `s` holds no character that [`single_line`] would replace: it can be shown as is on one
/// line.
pub(crate) fn is_single_line(s: &str) -> bool {
    !s.chars().any(breaks_line)
}

/// A short field shown or inserted in a prompt outside a data block (title, file name,
/// participant, speaker): control characters and line separators become spaces, runs of white
/// space a single space, both ends trimmed. Beyond `max` characters it is cut and ends with `…`.
pub(crate) fn single_line(s: &str, max: usize) -> String {
    let one_line: String = s.chars().map(|c| if breaks_line(c) { ' ' } else { c }).collect();
    let t = one_line.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > max { format!("{}…", t.chars().take(max).collect::<String>()) } else { t }
}

/// Line breaks written `\n` (`\r\n` and a lone `\r` included), and no control character other than
/// `\n` and `\t`. Unicode line and paragraph separators are kept, and nothing is trimmed.
fn lines(s: &str) -> String {
    s.replace("\r\n", "\n")
        .chars()
        .map(|c| if c == '\r' { '\n' } else { c })
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

/// A text of several lines kept from a setting or a file: line breaks written `\n` (Unicode line
/// and paragraph separators too), no control character other than `\n` and `\t`, both ends
/// trimmed. Beyond `max` characters it is cut (and trimmed again).
pub(crate) fn block(s: &str, max: usize) -> String {
    let kept: String = lines(s).chars().map(|c| if matches!(c, '\u{2028}' | '\u{2029}') { '\n' } else { c }).collect();
    let t = kept.trim();
    if t.chars().count() > max { t.chars().take(max).collect::<String>().trim_end().to_string() } else { t.to_string() }
}

/// How a text is measured against its limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Max {
    /// Characters (Unicode scalar values).
    Chars(usize),
    /// Bytes of its UTF-8 form.
    Bytes(usize),
}

/// A single-line field: refused over `max` characters, then cleaned as `single_line` does (which
/// then has nothing to cut): control characters and line separators become spaces, runs of white
/// space a single space, both ends trimmed.
///
/// # Errors
///
/// Refuses a text of more than `max` characters, naming `field`.
pub fn checked_line(field: &str, s: &str, max: usize) -> Result<String> {
    within(field, s, Max::Chars(max))?;
    Ok(single_line(s, max))
}

/// A multi-line text: refused over `max`, then its line breaks written `\n` and its control
/// characters other than `\n` and `\t` removed. Nothing is cut or trimmed, and Unicode line and
/// paragraph separators are kept (unlike [`block`]).
///
/// # Errors
///
/// Refuses a text longer than `max`, naming `field`.
pub(crate) fn checked_block(field: &str, s: &str, max: Max) -> Result<String> {
    within(field, s, max)?;
    Ok(lines(s))
}

fn within(field: &str, s: &str, max: Max) -> Result<()> {
    match max {
        Max::Chars(max) if s.chars().count() > max => Err(anyhow!("{field} trop long (plus de {max} caractères)")),
        Max::Bytes(max) if s.len() > max => Err(anyhow!("{field} trop long (plus de {max} octets)")),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n_messages::localize;

    /// Characters that must never survive on one line, nor (but `\n` and `\t`) in a block.
    const HOSTILE: &str = "a\0b\u{1b}[2Jc\u{7}d\u{8}e\u{7f}f\u{85}g\u{2028}h\u{2029}i\r\nj\rk\nl\tm\u{c}n\u{b}o";

    #[test]
    fn single_line_replaces_breaks_and_controls_then_cuts() {
        assert_eq!(single_line(HOSTILE, 100), "a b [2Jc d e f g h i j k l m n o");
        assert!(is_single_line(&single_line(HOSTILE, 100)));
        assert_eq!(single_line("  Revue\n\n Nova  ", 100), "Revue Nova");
        assert_eq!(single_line("", 10), "");
        assert_eq!(single_line("\n\r\t\0", 10), "");
        // At the limit, then one character beyond (counted in characters, not bytes).
        assert_eq!(single_line("ééééé", 5), "ééééé");
        assert_eq!(single_line("éééééé", 5), "ééééé…");
        assert_eq!(single_line("abc", 0), "…");
    }

    #[test]
    fn is_single_line_spots_every_breaking_character() {
        assert!(is_single_line("Revue Nova — Q4 « été »"));
        assert!(is_single_line(""));
        for c in ['\0', '\u{1b}', '\n', '\r', '\t', '\u{7f}', '\u{85}', '\u{2028}', '\u{2029}'] {
            assert!(!is_single_line(&format!("a{c}b")), "{c:?}");
        }
    }

    #[test]
    fn block_keeps_lines_and_tabs_only_then_trims_and_cuts() {
        assert_eq!(block(HOSTILE, 100), "ab[2Jcdefg\nh\ni\nj\nk\nl\tmno");
        assert_eq!(block("\r\n  Titre\r\n\r\n- un\r- deux\n\n", 100), "Titre\n\n- un\n- deux");
        assert_eq!(block("", 10), "");
        assert_eq!(block("\0\u{1b}\n\t ", 10), "");
        // At the limit, then beyond: cut, and the cut end trimmed.
        assert_eq!(block("abcde", 5), "abcde");
        assert_eq!(block("abcd efgh", 5), "abcd");
        // `\r` then a separator: two line breaks, not one.
        assert_eq!(block("a\r\u{2028}b", 10), "a\n\nb");
    }

    #[test]
    fn checked_line_refuses_over_the_limit_then_cleans() {
        assert_eq!(checked_line("title", " Revue\nNova\r\n\t\u{7}Q4 ", 500).unwrap(), "Revue Nova Q4");
        assert_eq!(checked_line("title", &"é".repeat(500), 500).unwrap(), "é".repeat(500));
        let e = checked_line("title", &"é".repeat(501), 500).unwrap_err().to_string();
        assert_eq!(e, "title trop long (plus de 500 caractères)");
        assert_eq!(localize("en", &e), "title too long (over 500 characters)");
        assert_eq!(checked_line("owner", "", 0).unwrap(), "");
        assert!(checked_line("owner", "a", 0).is_err());
        // Control characters count towards the limit before they are removed.
        assert!(checked_line("owner", "\0\0\0", 2).is_err());
        assert_eq!(checked_line("due", "lundi\u{2028}soir", 200).unwrap(), "lundi soir");
    }

    #[test]
    fn checked_block_refuses_over_the_limit_then_keeps_lines_and_tabs() {
        let text = "# Titre\r\n\r\n- un\r- deux\u{1b}[2J\u{0}\n\tfin\u{7}";
        assert_eq!(checked_block("summary", text, Max::Bytes(1000)).unwrap(), "# Titre\n\n- un\n- deux[2J\n\tfin");
        // Nothing trimmed, separators kept: only control characters go.
        assert_eq!(checked_block("segment", "  a\u{2028}b  ", Max::Chars(100)).unwrap(), "  a\u{2028}b  ");
        assert_eq!(checked_block("segment", "", Max::Chars(0)).unwrap(), "");
        // Characters and bytes, at the limit and one beyond.
        assert!(checked_block("segment", &"é".repeat(10), Max::Chars(10)).is_ok());
        let e = checked_block("segment", &"é".repeat(11), Max::Chars(10)).unwrap_err().to_string();
        assert_eq!(e, "segment trop long (plus de 10 caractères)");
        assert!(checked_block("summary", &"é".repeat(5), Max::Bytes(10)).is_ok());
        let e = checked_block("summary", &"é".repeat(5), Max::Bytes(9)).unwrap_err().to_string();
        assert_eq!(e, "summary trop long (plus de 9 octets)");
        assert_eq!(localize("en", &e), "summary too long (over 9 bytes)");
    }
}
