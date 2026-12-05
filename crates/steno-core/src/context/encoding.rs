//! Bytes of a text document to a string: UTF-8 (with or without a byte order mark), UTF-16 with
//! a byte order mark, or Windows-1252 (Excel's "CSV (semicolon)" export on Windows, older
//! French and English text files) when the bytes are not UTF-8.

/// A character set a document can be decoded from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Charset {
    Utf8,
    Cp1252,
}

/// Character of a byte in Windows-1252 (code page of French and English RTF and text files).
/// Its five undefined bytes are kept as the C1 control of the same value, as browsers do.
pub(super) fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•',
        '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9f => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

/// A plain text file (CSV, TSV, Markdown, text, JSON, YAML, XML, log).
pub(super) fn decode_text(bytes: &[u8]) -> String {
    decode(bytes, None)
}

/// An HTML file: a byte order mark first, then the `charset` declared in its first kilobyte,
/// then the same guess as a plain text file.
pub(super) fn decode_html(bytes: &[u8]) -> String {
    decode(bytes, declared_charset(bytes))
}

fn decode(bytes: &[u8], declared: Option<Charset>) -> String {
    if let Some(rest) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
        return utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(b"\xFE\xFF") {
        return utf16(rest, u16::from_be_bytes);
    }
    match declared {
        Some(Charset::Cp1252) => bytes.iter().copied().map(cp1252).collect(),
        Some(Charset::Utf8) => String::from_utf8_lossy(bytes).into_owned(),
        None => match std::str::from_utf8(bytes) {
            Ok(text) => text.to_string(),
            Err(_) => bytes.iter().copied().map(cp1252).collect(),
        },
    }
}

/// UTF-16 code units (after the byte order mark); a lone surrogate or a trailing odd byte is
/// replaced by U+FFFD.
fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let (pairs, odd) = bytes.as_chunks::<2>();
    let mut text: String =
        char::decode_utf16(pairs.iter().map(|&pair| unit(pair))).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect();
    if !odd.is_empty() {
        text.push(char::REPLACEMENT_CHARACTER);
    }
    text
}

/// The `charset=` an HTML file declares in its first kilobyte (`<meta charset="…">` or
/// `<meta http-equiv="Content-Type" content="text/html; charset=…">`), when Sténo reads it.
/// ISO-8859-1 and ASCII are read as Windows-1252, as browsers do; a declared UTF-16 without a
/// byte order mark is read as UTF-8, as the HTML standard says. Any other charset is guessed.
fn declared_charset(bytes: &[u8]) -> Option<Charset> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
    let at = head.find("charset=")? + "charset=".len();
    let value = head[at..].trim_start_matches(['"', '\'', ' ']);
    let name: String = value.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':')).collect();
    match name.as_str() {
        "utf-8" | "utf8" | "unicode-1-1-utf-8" | "utf-16" | "utf-16le" | "utf-16be" => Some(Charset::Utf8),
        "windows-1252" | "cp1252" | "x-cp1252" | "iso-8859-1" | "iso8859-1" | "iso_8859-1" | "latin1" | "l1" | "us-ascii" | "ascii" => {
            Some(Charset::Cp1252)
        }
        _ => None,
    }
}
