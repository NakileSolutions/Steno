//! Contexte d'une réunion : texte libre, modèle de compte rendu et documents joints.
//!
//! Les documents sont convertis en texte à l'ajout (PDF, Excel/ODS/CSV, Word/RTF/ODT/HTML, texte
//! brut) : l'agent du compte rendu les lit dans la demande, sans outil. Word (docx), OpenDocument
//! (odt), HTML et RTF sont lus en Rust (sur macOS, `textutil` d'abord) ; l'ancien format Word
//! (`.doc`) passe par `textutil` sur macOS, `antiword` ou `catdoc` ailleurs.
//! Le texte de chaque document est plafonné pour garder une demande raisonnable.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// Taille maximale d'un fichier joint.
pub const MAX_FILE_BYTES: usize = 20 * 1024 * 1024;
/// Texte gardé par document (caractères).
pub const MAX_FILE_CHARS: usize = 60_000;
/// Texte de tous les documents d'une réunion envoyé à l'agent (caractères).
pub const MAX_TOTAL_CHARS: usize = 150_000;
/// Archive (xlsx, ods, docx, odt): total decompressed size and number of internal files.
pub const MAX_UNZIPPED_BYTES: u64 = 200 * 1024 * 1024;
pub const MAX_ZIP_ENTRIES: usize = 2_000;
/// External converters (`textutil`, `antiword`, `catdoc`): duration and text read at most.
const CONVERT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
const MAX_CONVERT_OUTPUT: u64 = 16 * 1024 * 1024;

/// Formats acceptés (extension → nature).
pub const ACCEPTED: &[(&str, &str)] = &[
    ("pdf", "pdf"),
    ("xlsx", "tableur"),
    ("xlsm", "tableur"),
    ("xls", "tableur"),
    ("ods", "tableur"),
    ("csv", "csv"),
    ("tsv", "csv"),
    ("docx", "document"),
    ("doc", "document"),
    ("rtf", "document"),
    ("odt", "document"),
    ("html", "document"),
    ("htm", "document"),
    ("md", "texte"),
    ("markdown", "texte"),
    ("txt", "texte"),
    ("json", "texte"),
    ("yaml", "texte"),
    ("yml", "texte"),
    ("xml", "texte"),
    ("log", "texte"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ContextFile {
    pub id: i64,
    pub meeting_id: String,
    pub name: String,
    /// `pdf | tableur | csv | document | texte`.
    pub kind: String,
    /// Taille du fichier d'origine (octets).
    pub size: i64,
    /// Longueur du texte extrait (caractères).
    pub chars: i64,
    pub truncated: bool,
    pub added_at: String,
}

/// Contexte complet d'une réunion (sans le texte des documents).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct MeetingContext {
    pub meeting_id: String,
    pub text: String,
    /// Modèle de compte rendu choisi (`None` = modèle par défaut des réglages).
    pub template: Option<String>,
    pub files: Vec<ContextFile>,
    /// Heure (UTC) à laquelle la rédaction du compte rendu démarrera, si elle attend encore :
    /// délai laissé après la réunion pour ajouter du contexte.
    #[serde(default)]
    pub report_at: Option<String>,
    /// Format repris de la dernière réunion du même titre quand aucun n'est choisi ici
    /// (prime sur le format par défaut des réglages).
    #[serde(default)]
    pub inherited_template: Option<String>,
}

fn extension(name: &str) -> String {
    std::path::Path::new(name).extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default()
}

/// Nature d'un fichier d'après son extension, ou erreur si le format n'est pas pris en charge.
pub fn kind_of(name: &str) -> Result<&'static str> {
    let ext = extension(name);
    ACCEPTED
        .iter()
        .find(|(e, _)| *e == ext)
        .map(|(_, k)| *k)
        .with_context(|| format!("format non pris en charge : « {name} » (PDF, Excel, CSV, Word, Markdown ou texte)"))
}

/// Coupe un texte à `max` caractères (sur une fin de ligne si possible).
pub fn cap(text: &str, max: usize) -> (String, bool) {
    if text.chars().count() <= max {
        return (text.to_string(), false);
    }
    let cut: String = text.chars().take(max).collect();
    let cut = match cut.rfind('\n') {
        Some(i) if i > cut.len() / 2 => cut[..i].to_string(),
        _ => cut,
    };
    (cut, true)
}

/// Nettoyage commun : fins de ligne, espaces en fin de ligne, lignes vides en série.
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.replace("\r\n", "\n").replace('\r', "\n").lines() {
        let l = line.trim_end();
        if l.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(l);
        out.push('\n');
    }
    out.trim().to_string()
}

/// Zip archive (even renamed or preceded by stray bytes): number of internal files and actually
/// decompressed size bounded before anything is read by `calamine` or `textutil`.
fn check_archive(bytes: &[u8], limit: u64) -> Result<()> {
    let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(bytes)) else { return Ok(()) };
    if zip.len() > MAX_ZIP_ENTRIES {
        bail!("document trop complexe ({} fichiers internes)", zip.len());
    }
    let mut total: u64 = 0;
    for i in 0..zip.len() {
        let entry = zip.by_index(i).context("document illisible")?;
        total += std::io::copy(&mut std::io::Read::take(entry, limit - total + 1), &mut std::io::sink()).context("document illisible")?;
        if total > limit {
            bail!("document trop volumineux une fois décompressé (plus de {} Mo)", limit / 1024 / 1024);
        }
    }
    Ok(())
}

/// Spreadsheet text, row by row, counted in characters.
#[derive(Default)]
struct SheetText {
    out: String,
    chars: usize,
    line: String,
    line_chars: usize,
    line_cells: usize,
}

impl SheetText {
    fn push(&mut self, s: &str) {
        self.chars += s.chars().count();
        self.out.push_str(s);
    }

    fn cell(&mut self, text: &str) {
        let text = text.replace(['\n', '\t'], " ");
        self.line_chars += text.chars().count() + 3;
        self.line_cells += 1;
        self.line.push_str(&text);
        self.line.push_str(" | ");
    }

    fn end_row(&mut self) {
        let line = std::mem::take(&mut self.line);
        (self.line_chars, self.line_cells) = (0, 0);
        let line = line.trim_end_matches([' ', '|']);
        if !line.trim().is_empty() {
            self.push(line);
            self.push("\n");
        }
    }

    fn full(&self) -> bool {
        self.chars + self.line_chars >= MAX_FILE_CHARS
    }

    /// Sheet read cell by cell, with no dense grid; `true`: cap reached.
    fn stream(&mut self, name: &str, mut next: impl FnMut() -> Option<((u32, u32), calamine::Data)>) -> bool {
        let mut row = None;
        while let Some(((r, col), value)) = next() {
            if row != Some(r) {
                match row {
                    Some(_) => self.end_row(),
                    None => self.push(&format!("### Feuille « {name} »\n")),
                }
                row = Some(r);
            }
            // Empty cells in between (a few at most) to keep the alignment.
            for _ in self.line_cells..(col as usize).min(self.line_cells + 26) {
                self.cell("");
            }
            self.cell(&value.to_string());
            if self.full() {
                self.end_row();
                return true;
            }
        }
        if row.is_some() {
            self.end_row();
            self.push("\n");
        }
        false
    }
}

/// Text of a workbook, stopped as soon as the cap is reached (`true`: cut).
fn spreadsheet_text(bytes: &[u8]) -> Result<(String, bool)> {
    use calamine::{Reader, Sheets, open_workbook_auto_from_rs};
    // Legacy Excel (BIFF in a compound file), whatever the extension: calamine builds the whole
    // grid while opening it, with 16-bit rows and columns (65,536 × 65,536 cells from a few
    // hundred bytes), and has no cell-by-cell reader for it.
    if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        bail!("ancien format Excel (.xls) non pris en charge : enregistrez le classeur en .xlsx");
    }
    let mut wb = open_workbook_auto_from_rs(std::io::Cursor::new(bytes.to_vec())).context("classeur illisible")?;
    let mut t = SheetText::default();
    // xlsx and xlsb (picked from the content, not the extension): cell by cell.
    // `worksheet_range` would build the dense grid between the first and the last cell
    // (A1 and XFD1048576: 17 billion cells). Ods goes through `worksheet_range`: calamine stops
    // at 100 million cells, a bound but still several GB in memory.
    macro_rules! stream_sheet {
        ($book:expr, $name:expr) => {{
            let Ok(mut cells) = $book.worksheet_cells_reader($name) else { continue };
            let next = || cells.next_cell().ok().flatten().map(|c| (c.get_position(), calamine::Data::from(c.get_value().clone())));
            if t.stream($name, next) {
                return Ok((t.out, true));
            }
            continue;
        }};
    }
    for name in wb.sheet_names() {
        match &mut wb {
            Sheets::Xlsx(x) => stream_sheet!(x, &name),
            Sheets::Xlsb(x) => stream_sheet!(x, &name),
            _ => {}
        }
        let Ok(range) = wb.worksheet_range(&name) else { continue };
        if range.is_empty() {
            continue;
        }
        t.push(&format!("### Feuille « {name} »\n"));
        for row in range.rows() {
            for c in row {
                t.cell(&c.to_string());
                if t.full() {
                    t.end_row();
                    return Ok((t.out, true));
                }
            }
            t.end_row();
        }
        t.push("\n");
    }
    Ok((t.out, false))
}

/// External converter: output read up to 16 MB, maximum duration (process killed beyond).
fn run_converter(cmd: &mut std::process::Command, tool: &str, name: &str, spawn_error: String) -> Result<String> {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().context(spawn_error)?;
    let mut stdout = child.stdout.take().context("stdout")?;
    let reader = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = (&mut stdout).take(MAX_CONVERT_OUTPUT).read_to_end(&mut b);
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
        b
    });
    let deadline = std::time::Instant::now() + CONVERT_TIMEOUT;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("conversion de « {name} » trop longue (plus de {} s)", CONVERT_TIMEOUT.as_secs());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let out = reader.join().unwrap_or_default();
    if !status.success() {
        bail!("document illisible (conversion par {tool} impossible)");
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Private temporary folder (700), removed in every case.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Result<TempDir> {
        let dir = std::env::temp_dir().join(format!("steno-ctx-{}", uuid::Uuid::new_v4().simple()));
        crate::paths::create_private_dir(&dir)?;
        Ok(TempDir(dir))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Conversion through `textutil` (macOS): Word, RTF, ODT, HTML. No external resources are
/// loaded (`-noload`, `-nostore`); output and duration are bounded.
#[cfg(target_os = "macos")]
fn textutil_text(name: &str, bytes: &[u8]) -> Result<String> {
    let dir = TempDir::new()?;
    let src = dir.0.join(format!("source.{}", extension(name)));
    crate::paths::write_private(&src, bytes)?;
    let mut cmd = std::process::Command::new("/usr/bin/textutil");
    cmd.args(["-noload", "-nostore", "-convert", "txt", "-stdout"]).arg(&src);
    let out = run_converter(&mut cmd, "textutil", name, "textutil introuvable".into())?;
    // textutil renders line breaks (RTF `\line`, ODT `<text:line-break/>`) as U+2028 and
    // paragraph separators as U+2029: same plain newlines as the portable reader.
    Ok(out.replace(['\u{2028}', '\u{2029}'], "\n"))
}

/// Text of a PDF; a malformed file that would make the library panic becomes an error.
fn pdf_text(bytes: &[u8]) -> Result<String> {
    match std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(bytes)) {
        Ok(r) => r.map_err(|e| anyhow::anyhow!("PDF illisible : {e}")),
        Err(_) => bail!("PDF illisible : fichier malformé"),
    }
}

/// Texte d'un document Word, RTF, ODT ou HTML. Sur macOS, `textutil` d'abord, puis la lecture
/// en Rust si `textutil` échoue.
fn document_text(name: &str, bytes: &[u8]) -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        // textutil reads any file as plain text: a docx or odt that is not a zip archive
        // would come back as its raw bytes instead of an error.
        if matches!(extension(name).as_str(), "docx" | "odt") && !bytes.starts_with(b"PK") {
            return portable_document_text(name, bytes);
        }
        textutil_text(name, bytes).or_else(|e| portable_document_text(name, bytes).map_err(|_| e))
    }
    #[cfg(not(target_os = "macos"))]
    {
        portable_document_text(name, bytes)
    }
}

/// Lecture sans outil du système (sauf `.doc` : `antiword` ou `catdoc`).
fn portable_document_text(name: &str, bytes: &[u8]) -> Result<String> {
    match extension(name).as_str() {
        "docx" => docx_text(bytes),
        "odt" => odt_text(bytes),
        "html" | "htm" => Ok(html_text(&String::from_utf8_lossy(bytes))),
        "rtf" => Ok(rtf_text(&String::from_utf8_lossy(bytes))),
        _ => legacy_doc_text(name, bytes),
    }
}

/// Fichier XML d'une archive zip (docx, odt).
fn zip_entry(bytes: &[u8], entry: &str) -> Result<String> {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).context("document illisible (archive zip attendue)")?;
    let mut f = zip.by_name(entry).with_context(|| format!("document illisible ({entry} absent)"))?;
    let mut xml = String::new();
    f.read_to_string(&mut xml).with_context(|| format!("document illisible ({entry} n'est pas en UTF-8)"))?;
    Ok(xml)
}

/// Parcourt un XML et rassemble son texte. `on_tag(nom local, ouverture, attributs)` renvoie le
/// texte à insérer pour une balise (fin de paragraphe, tabulation…) ; `keep(pile)` dit si le
/// texte à cet endroit est gardé.
fn xml_text(
    xml: &str,
    collapse_spaces: bool,
    on_tag: impl Fn(&str, Tag, &quick_xml::events::BytesStart<'_>) -> Option<String>,
    keep: impl Fn(&[String]) -> bool,
) -> Result<String> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut stack: Vec<String> = vec![];
    let mut out = String::new();
    loop {
        match reader.read_event().map_err(|e| anyhow::anyhow!("document illisible ({e})"))? {
            Event::Start(e) => {
                let n = e.local_name().as_ref().to_string();
                if let Some(t) = on_tag(&n, Tag::Open, &e) {
                    out.push_str(&t);
                }
                stack.push(n);
            }
            Event::Empty(e) => {
                let n = e.local_name().as_ref().to_string();
                if let Some(t) = on_tag(&n, Tag::Empty, &e) {
                    out.push_str(&t);
                }
            }
            Event::End(e) => {
                let n = e.local_name().as_ref().to_string();
                if let Some(pos) = stack.iter().rposition(|x| *x == n) {
                    stack.truncate(pos);
                }
                if let Some(t) = on_tag(&n, Tag::Close, &quick_xml::events::BytesStart::new(n.clone())) {
                    out.push_str(&t);
                }
            }
            Event::Text(t) if keep(&stack) => {
                let text = t.xml10_content();
                if collapse_spaces {
                    // OpenDocument : une suite d'espaces vaut une espace (`text:s` pour les autres).
                    let mut last_space = out.ends_with(' ');
                    for c in text.chars() {
                        let space = matches!(c, ' ' | '\t' | '\n' | '\r');
                        if !(space && last_space) {
                            out.push(if space { ' ' } else { c });
                        }
                        last_space = space;
                    }
                } else {
                    out.push_str(&text);
                }
            }
            Event::CData(t) if keep(&stack) => out.push_str(&t.xml10_content()),
            Event::GeneralRef(r) if keep(&stack) => {
                let name = r.xml10_content();
                match r.resolve_char_ref() {
                    Ok(Some(c)) => out.push(c),
                    _ => out.push_str(match name.as_ref() {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        _ => "",
                    }),
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq)]
enum Tag {
    Open,
    Close,
    Empty,
}

/// Word (docx) : `word/document.xml`, texte des balises `w:t`.
fn docx_text(bytes: &[u8]) -> Result<String> {
    let xml = zip_entry(bytes, "word/document.xml")?;
    xml_text(
        &xml,
        false,
        |name, tag, _| match (name, tag) {
            ("p", Tag::Close) | ("br", Tag::Empty) | ("cr", Tag::Empty) => Some("\n".into()),
            ("tab", Tag::Empty) => Some("\t".into()),
            ("tc", Tag::Close) => Some("\t".into()),
            _ => None,
        },
        |stack| stack.last().is_some_and(|n| n == "t"),
    )
}

/// OpenDocument (odt) : `content.xml`, texte du corps du document.
fn odt_text(bytes: &[u8]) -> Result<String> {
    let xml = zip_entry(bytes, "content.xml")?;
    xml_text(
        &xml,
        true,
        |name, tag, e| match (name, tag) {
            ("p" | "h", Tag::Close) | ("p" | "h", Tag::Empty) | ("line-break", _) => Some("\n".into()),
            ("tab", Tag::Empty) => Some("\t".into()),
            ("s", Tag::Empty) => {
                let n = e.try_get_attribute("text:c").ok().flatten().and_then(|a| a.value.parse::<usize>().ok()).unwrap_or(1);
                Some(" ".repeat(n.min(100)))
            }
            _ => None,
        },
        |stack| {
            stack.iter().any(|n| n == "body")
                && stack.iter().any(|n| n == "p" || n == "h")
                && !stack.iter().any(|n| n == "note-citation" || n == "tracked-changes")
        },
    )
}

/// Entité HTML nommée (les plus courantes en français et en anglais).
fn html_entity(name: &str) -> Option<&'static str> {
    Some(match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => "\u{a0}",
        "eacute" => "é",
        "Eacute" => "É",
        "egrave" => "è",
        "Egrave" => "È",
        "ecirc" => "ê",
        "Ecirc" => "Ê",
        "euml" => "ë",
        "agrave" => "à",
        "Agrave" => "À",
        "acirc" => "â",
        "auml" => "ä",
        "ccedil" => "ç",
        "Ccedil" => "Ç",
        "icirc" => "î",
        "iuml" => "ï",
        "ocirc" => "ô",
        "ouml" => "ö",
        "ugrave" => "ù",
        "ucirc" => "û",
        "uuml" => "ü",
        "oelig" => "œ",
        "OElig" => "Œ",
        "aelig" => "æ",
        "szlig" => "ß",
        "ntilde" => "ñ",
        "euro" => "€",
        "pound" => "£",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "deg" => "°",
        "laquo" => "«",
        "raquo" => "»",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "hellip" => "…",
        "mdash" => "—",
        "ndash" => "–",
        "bull" => "•",
        "middot" => "·",
        "times" => "×",
        "shy" => "",
        _ => return None,
    })
}

/// Remplace les entités `&nom;`, `&#123;`, `&#x1F;` d'un texte HTML.
fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '#')).map(|j| j + 1);
        let decoded = end.filter(|&j| rest[j..].starts_with(';')).and_then(|j| {
            let name = &rest[1..j];
            let c = if let Some(num) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                u32::from_str_radix(num, 16).ok().and_then(char::from_u32).map(String::from)
            } else if let Some(num) = name.strip_prefix('#') {
                num.parse::<u32>().ok().and_then(char::from_u32).map(String::from)
            } else {
                html_entity(name).map(String::from)
            };
            c.map(|c| (c, j + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push_str(&c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// HTML : balises retirées (sauf leur rôle de saut de ligne), scripts et styles ignorés,
/// espaces regroupés comme dans un navigateur, entités décodées.
fn html_text(html: &str) -> String {
    const BLOCKS: &[&str] = &[
        "p",
        "div",
        "br",
        "li",
        "tr",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "table",
        "section",
        "article",
        "header",
        "footer",
        "ul",
        "ol",
        "blockquote",
        "pre",
        "hr",
        "dt",
        "dd",
        "title",
        "main",
        "nav",
        "aside",
        "figure",
    ];
    let mut out = String::with_capacity(html.len() / 2);
    let mut rest = html;
    let mut skip_until: Option<&str> = None;
    let mut pre = 0usize;
    let push_text = |out: &mut String, text: &str, pre: bool| {
        let text = decode_entities(text);
        if pre {
            out.push_str(&text);
            return;
        }
        for (i, word) in text.split(|c: char| c.is_whitespace() && c != '\u{a0}').enumerate() {
            if i > 0 && !out.ends_with([' ', '\n']) && !out.is_empty() {
                out.push(' ');
            }
            out.push_str(word);
        }
    };
    while !rest.is_empty() {
        if let Some(close) = skip_until {
            match rest.to_ascii_lowercase().find(close) {
                Some(i) => rest = &rest[i + close.len()..],
                None => break,
            }
            skip_until = None;
            continue;
        }
        let Some(lt) = rest.find('<') else {
            push_text(&mut out, rest, pre > 0);
            break;
        };
        push_text(&mut out, &rest[..lt], pre > 0);
        rest = &rest[lt..];
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map(|i| &r[i + 3..]).unwrap_or("");
            continue;
        }
        let Some(gt) = rest.find('>') else { break };
        let tag = &rest[1..gt];
        rest = &rest[gt + 1..];
        let closing = tag.starts_with('/');
        let name: String =
            tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        match name.as_str() {
            "script" | "style" | "head" | "template" | "noscript" if !closing && !tag.ends_with('/') => {
                skip_until = Some(match name.as_str() {
                    "script" => "</script>",
                    "style" => "</style>",
                    "head" => "</head>",
                    "template" => "</template>",
                    _ => "</noscript>",
                });
            }
            "td" | "th" if closing => out.push('\t'),
            n if BLOCKS.contains(&n) => {
                if n == "pre" {
                    pre = if closing { pre.saturating_sub(1) } else { pre + 1 };
                }
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                if n == "li" && !closing {
                    out.push_str("- ");
                }
            }
            _ => {}
        }
    }
    out
}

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
fn rtf_text(rtf: &str) -> String {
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
                            uc = param.unwrap_or(1).max(0) as usize;
                            ""
                        }
                        "u" => {
                            if let Some(p) = param {
                                let code = if p < 0 { p + 65536 } else { p } as u32;
                                if let Some(ch) = char::from_u32(code) {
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

/// Ancien format Word (`.doc`) : `antiword` ou `catdoc`, s'ils sont installés.
fn legacy_doc_text(name: &str, bytes: &[u8]) -> Result<String> {
    let tools: [(&str, &[&str]); 2] = [("antiword", &["-w", "0"]), ("catdoc", &["-w"])];
    let Some((tool, args)) = tools.iter().find_map(|(t, a)| which::which(t).ok().map(|p| (p, *a))) else {
        bail!("document Word .doc illisible : installez antiword ou catdoc, ou enregistrez-le en .docx");
    };
    let dir = TempDir::new()?;
    let src = dir.0.join("source.doc");
    crate::paths::write_private(&src, bytes)?;
    let label = tool.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let spawn_error = format!("impossible de lancer {}", tool.display());
    run_converter(std::process::Command::new(&tool).args(args).arg(&src), &label, name, spawn_error)
}

/// Texte d'un document : `(nature, texte, tronqué)`.
pub fn extract(name: &str, bytes: &[u8]) -> Result<(&'static str, String, bool)> {
    if bytes.len() > MAX_FILE_BYTES {
        bail!("« {name} » dépasse {} Mo", MAX_FILE_BYTES / 1024 / 1024);
    }
    let kind = kind_of(name)?;
    if matches!(kind, "tableur" | "document") {
        check_archive(bytes, MAX_UNZIPPED_BYTES)?;
    }
    let mut cut_early = false;
    let raw = match kind {
        "pdf" => pdf_text(bytes)?,
        "tableur" => {
            let (text, cut) = spreadsheet_text(bytes)?;
            cut_early = cut;
            text
        }
        "document" => document_text(name, bytes)?,
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    let text = tidy(&raw);
    if text.is_empty() {
        bail!("aucun texte trouvé dans « {name} » (document scanné ?)");
    }
    let (text, truncated) = cap(&text, MAX_FILE_CHARS);
    Ok((kind, text, truncated || cut_early))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_et_texte_brut() {
        assert_eq!(kind_of("Compte Rendu.PDF").unwrap(), "pdf");
        assert_eq!(kind_of("budget.xlsx").unwrap(), "tableur");
        assert!(kind_of("photo.png").is_err());
        let (k, t, cut) = extract("notes.md", "# TVA\r\n\r\n\r\n\r\nBelgique : 19 %   \n".as_bytes()).unwrap();
        assert_eq!(k, "texte");
        assert_eq!(t, "# TVA\n\nBelgique : 19 %");
        assert!(!cut);
        assert!(extract("vide.txt", b"   \n ").is_err());
    }

    #[test]
    fn plafond_sur_une_fin_de_ligne() {
        let text = "ligne\n".repeat(20);
        let (t, cut) = cap(&text, 50);
        assert!(cut);
        assert!(t.chars().count() <= 50);
        assert!(t.ends_with("ligne"));
    }

    #[test]
    fn csv_et_word() {
        let (k, t, _) = extract("taux.csv", b"pays;taux\nBelgique;21\n").unwrap();
        assert_eq!(k, "csv");
        assert!(t.contains("Belgique;21"));
        let (k, t, _) = extract("note.html", b"<html><body><h1>TVA</h1><p>Belgique 21 %</p></body></html>").unwrap();
        assert_eq!(k, "document");
        assert!(t.contains("Belgique 21 %"), "{t}");
    }

    /// Archive zip en mémoire (docx, odt).
    fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
        use std::io::Write;
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in files {
            w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(body.as_bytes()).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn bounded_archives() {
        let padding = " ".repeat(3 * 1024 * 1024);
        let bomb = zip_of(&[("xl/worksheets/sheet1.xml", padding.as_str())]);
        assert!(check_archive(&bomb, 1024 * 1024).unwrap_err().to_string().contains("trop volumineux"));
        assert!(check_archive(&bomb, 8 * 1024 * 1024).is_ok());
        let mut prefixed = b"X".to_vec();
        prefixed.extend(&bomb);
        assert!(check_archive(&prefixed, 1024 * 1024).is_err(), "archive checked despite the leading byte");
        let names: Vec<String> = (0..=MAX_ZIP_ENTRIES).map(|i| format!("f{i}.xml")).collect();
        let many: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "")).collect();
        assert!(check_archive(&zip_of(&many), MAX_UNZIPPED_BYTES).unwrap_err().to_string().contains("trop complexe"));
        assert!(check_archive(b"not an archive", MAX_UNZIPPED_BYTES).is_ok());
    }

    /// xlsx workbook with one sheet « Taux » whose `<sheetData>` content is `sheet_data`.
    fn xlsx(sheet_data: &str) -> Vec<u8> {
        let rels = r#"xmlns="http://schemas.openxmlformats.org/package/2006/relationships""#;
        let sheet = format!(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{sheet_data}</sheetData></worksheet>"#
        );
        let root_rels = format!(
            r#"<Relationships {rels}><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
        );
        let wb_rels = format!(
            r#"<Relationships {rels}><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#
        );
        zip_of(&[
            (
                "[Content_Types].xml",
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
            ),
            ("_rels/.rels", root_rels.as_str()),
            (
                "xl/workbook.xml",
                r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Taux" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            ),
            ("xl/_rels/workbook.xml.rels", wb_rels.as_str()),
            ("xl/worksheets/sheet1.xml", sheet.as_str()),
        ])
    }

    fn rows(n: usize, label: &str) -> String {
        (1..=n)
            .map(|i| format!(r#"<row r="{i}"><c r="A{i}" t="inlineStr"><is><t>{label} {i}</t></is></c><c r="C{i}"><v>21</v></c></row>"#))
            .collect()
    }

    #[test]
    fn spreadsheet_cut_at_the_cap() {
        let (k, t, cut) = extract("taux.xlsx", &xlsx(&rows(3, "Belgique"))).unwrap();
        assert_eq!(k, "tableur");
        assert!(t.contains("### Feuille « Taux »") && t.contains("Belgique 2 |  | 21"), "{t}");
        assert!(!cut);
        let (_, t, cut) = extract("gros.xlsx", &xlsx(&rows(20_000, "Belgique"))).unwrap();
        assert!(cut && t.chars().count() <= MAX_FILE_CHARS);
        // Cap counted in characters, not bytes (accented text).
        let (_, t, cut) = extract("accents.xlsx", &xlsx(&rows(20_000, "Éléphant à côté"))).unwrap();
        assert!(cut && t.chars().count() > MAX_FILE_CHARS - 200, "{} characters", t.chars().count());
    }

    /// xlsb (binary) workbook with one sheet « Taux », cells `(row, column, integer)`.
    fn xlsb(cells: &[(u32, u32, i32)]) -> Vec<u8> {
        use std::io::Write;
        fn rec(out: &mut Vec<u8>, typ: u16, body: &[u8]) {
            if typ < 0x80 {
                out.push(typ as u8);
            } else {
                out.extend([(typ & 0x7F) as u8 | 0x80, (typ >> 7) as u8]);
            }
            let mut len = body.len();
            loop {
                let b = (len & 0x7F) as u8;
                len >>= 7;
                if len == 0 {
                    out.push(b);
                    break;
                }
                out.push(b | 0x80);
            }
            out.extend_from_slice(body);
        }
        fn wide(s: &str) -> Vec<u8> {
            let units: Vec<u16> = s.encode_utf16().collect();
            let mut v = (units.len() as u32).to_le_bytes().to_vec();
            units.iter().for_each(|u| v.extend(u.to_le_bytes()));
            v
        }
        let mut book = vec![];
        let mut sheet = vec![0u8; 8];
        sheet.extend(wide("rId1"));
        sheet.extend(wide("Taux"));
        rec(&mut book, 0x009C, &sheet); // BrtBundleSh
        rec(&mut book, 0x0090, &[]); // BrtEndBundleShs
        rec(&mut book, 0x009D, &[]); // BrtCalcProp
        let mut ws = vec![];
        let dim: Vec<u8> = [0u32, 1_048_575, 0, 16_383].iter().flat_map(|v| v.to_le_bytes()).collect();
        rec(&mut ws, 0x0094, &dim); // BrtWsDim
        rec(&mut ws, 0x0091, &[]); // BrtBeginSheetData
        let mut row = None;
        for &(r, c, v) in cells {
            if row != Some(r) {
                let mut hdr = r.to_le_bytes().to_vec();
                hdr.resize(17, 0);
                rec(&mut ws, 0x0000, &hdr); // BrtRowHdr
                row = Some(r);
            }
            let mut cell = c.to_le_bytes().to_vec();
            cell.extend([0u8; 4]);
            cell.extend(((v << 2) | 2).to_le_bytes());
            rec(&mut ws, 0x0002, &cell); // BrtCellRk (entier)
        }
        rec(&mut ws, 0x0092, &[]); // BrtEndSheetData
        let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.bin"/></Relationships>"#;
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in [
            ("xl/workbook.bin", book.as_slice()),
            ("xl/_rels/workbook.bin.rels", rels.as_bytes()),
            ("xl/worksheets/sheet1.bin", ws.as_slice()),
        ] {
            w.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(body).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn xlsb_cell_by_cell() {
        // Format picked from the content: an xlsb renamed .xlsx goes through the xlsb reader.
        let (k, t, _) = extract("taux.xlsx", &xlsb(&[(0, 0, 1), (0, 2, 21), (1, 0, 2)])).unwrap();
        assert_eq!(k, "tableur");
        assert!(t.contains("### Feuille « Taux »") && t.contains("1 |  | 21"), "{t}");
        // A1 and XFD1048576: without reading cell by cell, a dense grid of 17 billion cells.
        let (_, t, _) = extract("piege.xlsx", &xlsb(&[(0, 0, 1), (1_048_575, 16_383, 2)])).unwrap();
        assert!(t.contains('1') && t.contains('2'), "{t}");
    }

    #[test]
    fn legacy_xls_refused() {
        // Compound-file signature followed by junk: refused before calamine opens it, also when
        // renamed .xlsx.
        let mut xls = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        xls.resize(512, 0);
        for name in ["taux.xls", "taux.xlsx"] {
            let e = extract(name, &xls).unwrap_err().to_string();
            assert!(e.contains(".xls") && e.contains(".xlsx"), "{name}: {e}");
        }
    }

    #[test]
    fn sparse_spreadsheet_without_dense_grid() {
        // A1 and XFD1048576: the dense grid would hold 17 billion cells.
        let data = r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="1048576"><c r="XFD1048576"><v>2</v></c></row>"#;
        let (_, t, _) = extract("creux.xlsx", &xlsx(data)).unwrap();
        assert!(t.contains('1') && t.contains('2'), "{t}");
    }

    #[test]
    fn malformed_pdf_without_panic() {
        let e = extract("faux.pdf", b"%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\ntrailer << /Root 1 0 R >>\n%%EOF")
            .unwrap_err();
        assert!(e.to_string().contains("PDF illisible"), "{e}");
    }

    #[test]
    fn pdf_text_is_extracted() {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
            {
                let content = "BT /F1 12 Tf 20 100 Td (Weekly sync agenda) Tj ET";
                format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len())
            },
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = vec![];
        for (i, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{body}\nendobj\n", i + 1));
        }
        let xref = pdf.len();
        pdf.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
        for o in offsets {
            pdf.push_str(&format!("{o:010} 00000 n \n"));
        }
        pdf.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1));
        let (_, t, _) = extract("agenda.pdf", pdf.as_bytes()).unwrap();
        assert!(t.contains("Weekly sync agenda"), "{t}");
    }

    #[test]
    fn html_sans_balises_ni_scripts() {
        let t = html_text(
            "<html><head><title>x</title><style>p{color:red}</style></head><body>\n<h1>Comité&nbsp;de   pilotage</h1>\
             <script>alert('non')</script><p>TVA &amp; taux : 21&#160;% &eacute;t&#xE9;</p><!-- caché --><ul><li>Un</li><li>Deux</li></ul>\
             <table><tr><td>A</td><td>B</td></tr></table></body></html>",
        );
        let t = tidy(&t);
        assert!(t.contains("Comité\u{a0}de pilotage"), "{t}");
        assert!(t.contains("TVA & taux : 21\u{a0}% été"), "{t}");
        assert!(t.contains("- Un\n- Deux"), "{t}");
        assert!(t.contains("A\tB"), "{t}");
        assert!(!t.contains("alert") && !t.contains("color") && !t.contains("caché") && t.starts_with("Comité"), "{t}");
        assert_eq!(decode_entities("a &inconnu; b & c &#65;"), "a &inconnu; b & c A");
    }

    #[test]
    fn word_docx() {
        let doc = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
<w:p><w:r><w:t>Compte rendu</w:t></w:r></w:p>
<w:p><w:r><w:t xml:space="preserve">TVA &amp; </w:t></w:r><w:r><w:t>Belgique</w:t><w:tab/><w:t>21 %</w:t></w:r></w:p>
<w:p><w:del><w:r><w:delText>supprimé</w:delText></w:r></w:del><w:r><w:instrText>PAGE</w:instrText><w:t>Fin</w:t></w:r></w:p>
</w:body></w:document>"#;
        let bytes = zip_of(&[("[Content_Types].xml", "<Types/>"), ("word/document.xml", doc)]);
        let (k, t, _) = extract("note.DOCX", &bytes).unwrap();
        assert_eq!(k, "document");
        assert_eq!(t, "Compte rendu\nTVA & Belgique\t21 %\nFin");
        assert!(extract("faux.docx", b"pas un zip").is_err());
        assert!(extract("vide.docx", &zip_of(&[("autre.xml", "<a/>")])).is_err());
    }

    #[test]
    fn opendocument_odt() {
        let content = r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
<office:automatic-styles><style:style xmlns:style="s">ignoré</style:style></office:automatic-styles>
<office:body><office:text>
<text:h text:outline-level="1">Décisions</text:h>
<text:p>Export<text:s text:c="2"/>validé<text:tab/>vendredi<text:line-break/>Suite</text:p>
<text:p><text:span>Taux &lt; 20 %</text:span></text:p>
</office:text></office:body></office:document-content>"#;
        let bytes = zip_of(&[("mimetype", "application/vnd.oasis.opendocument.text"), ("content.xml", content)]);
        let (k, t, _) = extract("note.odt", &bytes).unwrap();
        assert_eq!(k, "document");
        assert_eq!(t, "Décisions\nExport  validé\tvendredi\nSuite\nTaux < 20 %");
    }

    #[test]
    fn rtf_simple() {
        let rtf = r"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0\fswiss Helvetica;}}{\colortbl;\red255\green0\blue0;}
{\*\generator Riched20;}{\info{\title Titre cach\'e9}}\pard\f0\fs24 Comit\'e9 de pilotage\par
TVA \{21 %\}\tab Belgique\line \uc1\u8364?\~50\par
{\b Gras}\rquote ok\par}";
        let (k, t, _) = extract("note.rtf", rtf.as_bytes()).unwrap();
        assert_eq!(k, "document");
        assert_eq!(t, "Comité de pilotage\nTVA {21 %}\tBelgique\n€\u{a0}50\nGras’ok");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn ancien_word_sans_outil() {
        // Sans antiword ni catdoc dans le PATH : erreur claire.
        if which::which("antiword").is_err() && which::which("catdoc").is_err() {
            let e = extract("vieux.doc", b"\xd0\xcf\x11\xe0").unwrap_err().to_string();
            assert!(e.contains("antiword"), "{e}");
        }
    }
}
