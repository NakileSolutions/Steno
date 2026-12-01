//! OpenDocument spreadsheet (ods) text: `content.xml` read as a stream, cell by cell.
//!
//! Repeated rows and columns (`table:number-rows-repeated`, `table:number-columns-repeated`)
//! are never expanded into a grid: empty ones only move the position, filled ones are written
//! until the text cap. Cell values follow calamine's reading (typed value first, else the text).

use super::MAX_FILE_CHARS;
use super::archive::push_entity;
use super::spreadsheet::SheetText;
use anyhow::{Context, Result, anyhow};
use quick_xml::events::{BytesStart, Event};
use std::io::BufRead;

/// Media type in the archive's `mimetype` file.
const MIMETYPE: &[u8] = b"application/vnd.oasis.opendocument.spreadsheet";
/// Text kept from one cell (bytes): the whole row is cut at `MAX_FILE_CHARS` anyway.
const MAX_CELL_BYTES: usize = 4 * MAX_FILE_CHARS;

/// OpenDocument spreadsheet, whatever the extension: the same test as calamine's (a zip archive
/// whose `mimetype` starts with the spreadsheet type).
pub(super) fn is_ods(bytes: &[u8]) -> bool {
    use std::io::Read;
    let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(bytes)) else { return false };
    let Ok(file) = zip.by_name("mimetype") else { return false };
    let mut head = Vec::new();
    file.take(MIMETYPE.len() as u64).read_to_end(&mut head).is_ok() && head == MIMETYPE
}

/// Text of an OpenDocument workbook, stopped as soon as the cap is reached (`true`: cut).
pub(super) fn ods_text(bytes: &[u8]) -> Result<(String, bool)> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).context("classeur illisible")?;
    let content = zip.by_name("content.xml").context("document illisible (content.xml absent)")?;
    let mut xml = quick_xml::Reader::from_reader(std::io::BufReader::new(content));
    let config = xml.config_mut();
    config.expand_empty_elements = true;
    config.check_end_names = false;
    config.trim_text(false);
    let mut t = SheetText::default();
    let mut buf = Vec::new();
    // Current sheet, next row, next column, repetitions of the current row and its filled cells.
    let mut sheet: Option<String> = None;
    let (mut row, mut col, mut repeat) = (0u32, 0u32, 1u32);
    let mut cells: Vec<(u32, String)> = vec![];
    loop {
        buf.clear();
        match xml.read_event_into(&mut buf).map_err(|e| anyhow!("document illisible ({e})"))? {
            Event::Start(e) => match (e.name().as_ref(), sheet.as_deref()) {
                ("table:table", None) => {
                    if let Some(name) = attr(&e, "table:name") {
                        (sheet, row) = (Some(name), 0);
                    } else {
                        skip(&mut xml)?;
                    }
                }
                ("table:table-row", Some(_)) => {
                    repeat = attr(&e, "table:number-rows-repeated").and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
                    col = 0;
                    cells.clear();
                }
                ("table:table-cell" | "table:covered-table-cell", Some(name)) => {
                    let n: u32 = attr(&e, "table:number-columns-repeated").and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
                    let value = match cell_value(&e) {
                        Value::Typed(v) => {
                            skip(&mut xml)?;
                            v
                        }
                        Value::Text => cell_text(&mut xml)?,
                    };
                    if !value.is_empty() {
                        // A filled repeated cell adds text each time: the cap ends the loop.
                        for i in 0..n {
                            let c = col.saturating_add(i);
                            if t.put(name, (row, c), &value) {
                                return Ok((t.out, true));
                            }
                            if repeat > 1 {
                                cells.push((c, value.clone()));
                            }
                        }
                    }
                    col = col.saturating_add(n);
                }
                _ => {}
            },
            Event::End(e) => match (e.name().as_ref(), sheet.as_deref()) {
                ("table:table-row", Some(name)) => {
                    // Same filled cells on each repeated row (each adds text: the cap ends the
                    // loop); an empty row only moves the position.
                    for r in (1..repeat).take_while(|_| !cells.is_empty()) {
                        for (c, value) in &cells {
                            if t.put(name, (row.saturating_add(r), *c), value) {
                                return Ok((t.out, true));
                            }
                        }
                    }
                    row = row.saturating_add(repeat);
                }
                ("table:table", Some(_)) => {
                    t.end_sheet();
                    sheet = None;
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    Ok((t.out, false))
}

enum Value {
    /// Value given by the cell's attributes (number, date, boolean…), possibly empty.
    Typed(String),
    /// Text cell: the value is the cell's content.
    Text,
}

/// Value of a cell from its attributes, like calamine: the first typed value wins.
fn cell_value(e: &BytesStart<'_>) -> Value {
    let (mut value, mut is_string, mut is_error) = (None::<(String, bool)>, false, false);
    for a in e.attributes().flatten() {
        let v = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|v| v.into_owned()).unwrap_or_default();
        match a.key.as_ref() {
            "office:value" if value.is_none() => {
                let v = v.trim().parse::<f64>().map(|f| f.to_string()).unwrap_or(v);
                value = Some((v, false));
            }
            "office:string-value" if value.is_none() => value = Some((v, true)),
            "office:date-value" | "office:time-value" if value.is_none() => value = Some((v, false)),
            "office:boolean-value" if value.is_none() => value = Some(((v == "TRUE" || v == "true").to_string(), false)),
            "office:value-type" if value.is_none() => is_string = v == "string",
            "calcext:value-type" => is_error = v == "error",
            _ => {}
        }
    }
    match value {
        None if is_string => Value::Text,
        // LibreOffice keeps an error's text in the content, with an empty string value.
        Some((v, true)) if is_error && v.is_empty() => Value::Text,
        Some((v, _)) => Value::Typed(v),
        None => Value::Typed(String::new()),
    }
}

/// Text of a cell (paragraphs on separate lines, notes left out), up to `MAX_CELL_BYTES`.
fn cell_text<R: BufRead>(xml: &mut quick_xml::Reader<R>) -> Result<String> {
    let mut s = String::new();
    let mut buf = Vec::new();
    let (mut depth, mut first_paragraph, mut note) = (0usize, true, None::<usize>);
    loop {
        buf.clear();
        let keep = note.is_none() && s.len() < MAX_CELL_BYTES;
        match xml.read_event_into(&mut buf).map_err(|e| anyhow!("document illisible ({e})"))? {
            Event::Start(e) => {
                depth += 1;
                match e.name().as_ref() {
                    "office:annotation" if note.is_none() => note = Some(depth),
                    "text:p" if keep => {
                        if !first_paragraph {
                            s.push('\n');
                        }
                        first_paragraph = false;
                    }
                    "text:s" if keep => {
                        let n = attr(&e, "text:c").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1);
                        s.push_str(&" ".repeat(n.min(100)));
                    }
                    "text:tab" if keep => s.push('\t'),
                    "text:line-break" if keep => s.push('\n'),
                    _ => {}
                }
            }
            Event::End(_) => {
                if depth == 0 {
                    return Ok(s);
                }
                if note == Some(depth) {
                    note = None;
                }
                depth -= 1;
            }
            Event::Text(x) if keep => {
                let room = MAX_CELL_BYTES - s.len();
                s.extend(x.xml10_content().chars().scan(0, |len, c| {
                    *len += c.len_utf8();
                    (*len <= room).then_some(c)
                }));
            }
            Event::GeneralRef(r) if keep => push_entity(&mut s, &r),
            Event::Eof => return Ok(s),
            _ => {}
        }
    }
}

/// Skips the rest of the element just opened.
fn skip<R: BufRead>(xml: &mut quick_xml::Reader<R>) -> Result<()> {
    let mut buf = Vec::new();
    let mut depth = 0usize;
    loop {
        buf.clear();
        match xml.read_event_into(&mut buf).map_err(|e| anyhow!("document illisible ({e})"))? {
            Event::Start(_) => depth += 1,
            Event::End(_) if depth == 0 => return Ok(()),
            Event::End(_) => depth -= 1,
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

/// Attribute value, unescaped.
fn attr(e: &BytesStart<'_>, key: &str) -> Option<String> {
    let a = e.try_get_attribute(key).ok().flatten()?;
    a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|v| v.into_owned())
}
