//! Zip-based formats: archive bounds, Word (docx) and OpenDocument (odt) text.

use super::{MAX_RAW_TEXT, MAX_ZIP_ENTRIES};
use crate::inbound::zip::{Limits, NotZip};
use crate::inbound::{self, Refusal};
use anyhow::{Context, Result};

/// Zip archive (even renamed or preceded by stray bytes): number of internal files and actually
/// decompressed size (`limit`, over all the entries) bounded before anything is read by
/// `calamine` or `textutil`. Bytes that are not an archive are left to their format's reader.
pub(super) fn check_archive(bytes: &[u8], limit: u64) -> Result<()> {
    let limits = Limits { max_entries: MAX_ZIP_ENTRIES, max_total_unzipped: limit, max_entry: limit };
    let checked = inbound::zip::open(bytes, limits, NotZip::Pass).and_then(|zip| zip.map_or(Ok(()), |mut zip| zip.check_all()));
    checked.map_err(|e| match inbound::refusal(&e) {
        Some(Refusal::TooManyEntries { count }) => anyhow::anyhow!("document trop complexe ({count} fichiers internes)"),
        Some(Refusal::TooLarge { .. }) => {
            anyhow::anyhow!("document trop volumineux une fois décompressé (plus de {} Mo)", limit / 1024 / 1024)
        }
        _ => e.context("document illisible"),
    })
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
/// texte à cet endroit est gardé. Stops at `MAX_RAW_TEXT` bytes (`true`: cut): repeated spaces
/// (`text:s`) make the text larger than the XML.
fn xml_text(
    xml: &str,
    collapse_spaces: bool,
    on_tag: impl Fn(&str, Tag, &quick_xml::events::BytesStart<'_>) -> Option<String>,
    keep: impl Fn(&[String]) -> bool,
) -> Result<(String, bool)> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut stack: Vec<String> = vec![];
    let mut out = String::new();
    loop {
        if out.len() >= MAX_RAW_TEXT {
            return Ok((out, true));
        }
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
            Event::GeneralRef(r) if keep(&stack) => push_entity(&mut out, &r),
            Event::Eof => break,
            _ => {}
        }
    }
    Ok((out, false))
}

/// Character or predefined entity reference (`&#233;`, `&amp;`); other entities are dropped.
pub(super) fn push_entity(out: &mut String, r: &quick_xml::events::BytesRef<'_>) {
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

#[derive(Clone, Copy, PartialEq)]
enum Tag {
    Open,
    Close,
    Empty,
}

/// Word (docx) : `word/document.xml`, texte des balises `w:t`.
pub(super) fn docx_text(bytes: &[u8]) -> Result<(String, bool)> {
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
pub(super) fn odt_text(bytes: &[u8]) -> Result<(String, bool)> {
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
