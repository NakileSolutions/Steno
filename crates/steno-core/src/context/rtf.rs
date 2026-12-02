//! RTF to text.

/// Caractère d'un octet en Windows-1252 (code page des RTF français et anglais).
fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•',
        '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9f => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

/// RTF : extraction simple du texte (groupes de mise en forme, tables de polices, images et
/// métadonnées ignorés ; `\par`, `\tab`, `\'hh`, `\uN` compris).
pub(super) fn rtf_text(rtf: &str) -> String {
    const SKIP: &[&str] = &[
        "fonttbl",
        "colortbl",
        "stylesheet",
        "info",
        "pict",
        "listtable",
        "listoverridetable",
        "rsidtbl",
        "generator",
        "xmlnstbl",
        "themedata",
        "colorschememapping",
        "datastore",
        "latentstyles",
        "revtbl",
        "filetbl",
        "object",
        "fldinst",
        "header",
        "headerl",
        "headerr",
        "headerf",
        "footer",
        "footerl",
        "footerr",
        "footerf",
        "footnote",
        "operator",
        "author",
        "company",
        "title",
        "subject",
        "keywords",
        "comment",
        "doccomm",
        "bkmkstart",
        "bkmkend",
    ];
    let b = rtf.as_bytes();
    let mut out = String::new();
    // Pile des groupes : (ignoré, nombre de caractères de repli après \uN).
    let mut stack: Vec<(bool, usize)> = vec![];
    let (mut skip, mut uc) = (false, 1usize);
    let mut pending_fallback = 0usize;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match c {
            b'{' => {
                stack.push((skip, uc));
                i += 1;
            }
            b'}' => {
                if let Some((s, u)) = stack.pop() {
                    skip = s;
                    uc = u;
                }
                pending_fallback = 0;
                i += 1;
            }
            b'\\' => {
                i += 1;
                let Some(&n) = b.get(i) else { break };
                if n.is_ascii_alphabetic() {
                    let start = i;
                    while i < b.len() && b[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let word = &rtf[start..i];
                    let num_start = i;
                    if i < b.len() && (b[i] == b'-' || b[i].is_ascii_digit()) {
                        i += 1;
                        while i < b.len() && b[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                    let param: Option<i32> = rtf[num_start..i].parse().ok();
                    if i < b.len() && b[i] == b' ' {
                        i += 1;
                    }
                    if SKIP.contains(&word) {
                        skip = true;
                        continue;
                    }
                    if skip {
                        continue;
                    }
                    let text = match word {
                        "par" | "line" | "row" | "sect" | "page" => "\n",
                        "tab" | "cell" => "\t",
                        "emdash" => "—",
                        "endash" => "–",
                        "lquote" => "‘",
                        "rquote" => "’",
                        "ldblquote" => "“",
                        "rdblquote" => "”",
                        "bullet" => "•",
                        "uc" => {
                            uc = usize::try_from(param.unwrap_or(1)).unwrap_or(0);
                            ""
                        }
                        "u" => {
                            if let Some(p) = param {
                                let code = if p < 0 { p + 65536 } else { p };
                                if let Some(ch) = u32::try_from(code).ok().and_then(char::from_u32) {
                                    out.push(ch);
                                }
                                pending_fallback = uc;
                            }
                            ""
                        }
                        _ => "",
                    };
                    out.push_str(text);
                } else {
                    i += 1;
                    match n {
                        b'*' => skip = true,
                        b'\'' => {
                            let hex = rtf.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok());
                            i += 2;
                            if let Some(h) = hex {
                                if pending_fallback > 0 {
                                    pending_fallback -= 1;
                                } else if !skip {
                                    out.push(cp1252(h));
                                }
                            }
                        }
                        b'~' if !skip => out.push('\u{a0}'),
                        b'_' if !skip => out.push('‑'),
                        b'{' | b'}' | b'\\' if !skip => out.push(n as char),
                        b'\n' | b'\r' if !skip => out.push('\n'),
                        _ => {}
                    }
                }
            }
            b'\r' | b'\n' => i += 1,
            _ => {
                // Texte brut jusqu'au prochain caractère spécial.
                let start = i;
                while i < b.len() && !matches!(b[i], b'{' | b'}' | b'\\' | b'\r' | b'\n') {
                    i += 1;
                }
                if !skip {
                    let mut chunk = rtf[start..i].chars();
                    while pending_fallback > 0 && chunk.next().is_some() {
                        pending_fallback -= 1;
                    }
                    out.push_str(chunk.as_str());
                }
            }
        }
    }
    out
}
