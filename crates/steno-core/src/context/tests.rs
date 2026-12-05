use super::html::{decode_entities, html_text};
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

/// Text files that are not UTF-8 keep their accented letters: Windows-1252 (Excel's "CSV
/// (semicolon)" on Windows), UTF-16 with a byte order mark (Excel's "Unicode text"), and a UTF-8
/// byte order mark is dropped (#217).
#[test]
fn text_files_in_other_encodings() {
    let text = |name: &str, bytes: &[u8]| extract(name, bytes).unwrap().1;
    assert_eq!(text("a.csv", b"\xC9ch\xE9ance;T\xE2che;\x80"), "Échéance;Tâche;€");
    assert_eq!(text("a.csv", "Échéance;Tâche".as_bytes()), "Échéance;Tâche");
    assert_eq!(text("a.txt", b"\xEF\xBB\xBFDate;T\xC3\xA2che"), "Date;Tâche");
    let utf16 = |be: bool| {
        let mut bytes = if be { vec![0xFE, 0xFF] } else { vec![0xFF, 0xFE] };
        for unit in "Échéance\tTâche 🙂".encode_utf16() {
            bytes.extend(if be { unit.to_be_bytes() } else { unit.to_le_bytes() });
        }
        bytes
    };
    assert_eq!(text("a.txt", &utf16(false)), "Échéance\tTâche 🙂");
    assert_eq!(text("a.tsv", &utf16(true)), "Échéance\tTâche 🙂");
    // A lone surrogate and an odd last byte are replaced, not dropped silently.
    assert_eq!(text("a.txt", &[0xFF, 0xFE, b'a', 0, 0x00, 0xD8, b'b']), "a\u{FFFD}\u{FFFD}");
}

/// HTML: the declared `charset` is honoured, a byte order mark first (#217).
#[test]
fn html_declared_charset() {
    use super::encoding::decode_html;
    let latin1 = b"<html><head><meta charset=\"ISO-8859-1\"></head><body>\xC9t\xE9</body></html>";
    assert!(decode_html(latin1).contains("<body>Été</body>"));
    let http_equiv = b"<meta http-equiv='Content-Type' content='text/html; charset=windows-1252'>\x93ok\x94";
    assert!(decode_html(http_equiv).ends_with("“ok”"));
    // Declared UTF-8: a stray byte is replaced, the rest kept.
    let utf8 = "<meta charset=utf-8>Été \u{2192}".as_bytes();
    assert!(decode_html(utf8).ends_with("Été →"));
    assert!(decode_html(b"<meta charset=utf-8>\xE9t\xE9").ends_with("\u{FFFD}t\u{FFFD}"));
    // Nothing declared: guessed like a text file; an unknown charset too.
    assert!(decode_html(b"<p>\xE9t\xE9</p>").contains("été"));
    assert!(decode_html(b"<meta charset=koi8-r><p>\xE9t\xE9</p>").contains("été"));
    // The byte order mark wins over the declaration.
    assert!(decode_html(b"\xEF\xBB\xBF<meta charset=iso-8859-1>\xC3\xA9").ends_with('é'));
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
            out.push(u8::try_from(typ).unwrap());
        } else {
            out.extend([u8::try_from(typ & 0x7F).unwrap() | 0x80, u8::try_from(typ >> 7).unwrap()]);
        }
        let mut len = body.len();
        loop {
            let b = u8::try_from(len & 0x7F).unwrap();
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
        let mut v = u32::try_from(units.len()).unwrap().to_le_bytes().to_vec();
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
    for (name, body) in
        [("xl/workbook.bin", book.as_slice()), ("xl/_rels/workbook.bin.rels", rels.as_bytes()), ("xl/worksheets/sheet1.bin", ws.as_slice())]
    {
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
    let e =
        extract("faux.pdf", b"%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\ntrailer << /Root 1 0 R >>\n%%EOF").unwrap_err();
    assert!(e.to_string().contains("PDF illisible"), "{e}");
}

/// One-page PDF whose page content is object 4: `content_dict` (the stream dictionary's entries
/// besides `/Length`) and `content` (its data, as stored), followed by `extra` objects (6, 7…).
fn pdf_of(content_dict: &str, content: &[u8], extra: &[&str]) -> Vec<u8> {
    let mut stream = format!("<< /Length {}{content_dict} >>\nstream\n", content.len()).into_bytes();
    stream.extend_from_slice(content);
    stream.extend_from_slice(b"\nendstream");
    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_vec(),
        stream,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ];
    objects.extend(extra.iter().map(|o| o.as_bytes().to_vec()));
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (i, body) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend(format!("{} 0 obj\n", i + 1).bytes());
        pdf.extend(body);
        pdf.extend(b"\nendobj\n");
    }
    let xref = pdf.len();
    pdf.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for o in offsets {
        pdf.extend(format!("{o:010} 00000 n \n").bytes());
    }
    pdf.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).bytes());
    pdf
}

fn zlib(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

/// zlib stream of `mib` MiB of zeros, a few hundred bytes per MiB, built without compressing
/// them all: one MiB compressed with a sync flush, repeated, then an empty final block (no
/// checksum: decoders stop on it after producing everything).
fn zeros_zlib(mib: usize) -> Vec<u8> {
    let mut c = flate2::Compress::new(flate2::Compression::best(), false);
    let mut chunk = Vec::with_capacity(64 * 1024);
    c.compress_vec(&vec![0u8; 1 << 20], &mut chunk, flate2::FlushCompress::Sync).unwrap();
    assert_eq!(c.total_in(), 1 << 20);
    let mut out = vec![0x78, 0xDA];
    for _ in 0..mib {
        out.extend_from_slice(&chunk);
    }
    out.extend([0x03, 0x00]);
    out
}

const AGENDA: &[u8] = b"BT /F1 12 Tf 20 100 Td (Weekly sync agenda) Tj ET";

#[test]
fn pdf_text_is_extracted() {
    let (_, t, cut) = extract("agenda.pdf", &pdf_of("", AGENDA, &[])).unwrap();
    assert!(t.contains("Weekly sync agenda") && !cut, "{t}");
    // Compressed content, measured then read.
    let (_, t, _) = extract("agenda.pdf", &pdf_of(" /Filter /FlateDecode", &zlib(AGENDA), &[])).unwrap();
    assert!(t.contains("Weekly sync agenda"), "{t}");
}

#[test]
fn pdf_compression_bomb_refused() {
    // 1 MiB on disk, 210 MiB once inflated: refused before lopdf inflates it.
    let bomb = zeros_zlib(210);
    assert!(bomb.len() < MAX_FILE_BYTES / 16, "{} bytes", bomb.len());
    let start = std::time::Instant::now();
    let e = extract("spec.pdf", &pdf_of(" /Filter /FlateDecode", &bomb, &[])).unwrap_err().to_string();
    assert!(e.contains("trop volumineux une fois décompressé"), "{e}");
    assert!(start.elapsed() < std::time::Duration::from_secs(60), "{:?}", start.elapsed());
}

#[test]
fn pdf_streams_measured_whatever_their_filters() {
    use super::pdf::check_pdf;
    const LIMIT: u64 = 1 << 20;
    let four_mib = vec![0u8; 4 << 20];
    let refused = |pdf: &[u8]| check_pdf(pdf, LIMIT).unwrap_err().to_string().contains("trop volumineux");
    // Each stream counts, not only page contents: here an object stream with no direct length.
    let extra = format!("<< /Type /ObjStm /Filter /FlateDecode >>\nstream\n{}", "x".repeat(10));
    let mut with_obj_stream = pdf_of("", AGENDA, &[&extra]);
    assert!(check_pdf(&with_obj_stream, LIMIT).is_ok());
    let at = with_obj_stream.windows(10).position(|w| w == b"xxxxxxxxxx").unwrap();
    with_obj_stream.splice(at..at + 10, zeros_zlib(4));
    assert!(refused(&with_obj_stream), "object stream measured with its data running to the end");
    // Filters as an array, a name with escapes, nested compression, ASCII85, LZW.
    assert!(refused(&pdf_of(" /Filter [/FlateDecode]", &zlib(&four_mib), &[])));
    assert!(refused(&pdf_of(" /Filter /Flate#44ecode", &zlib(&four_mib), &[])));
    let nested = zlib(&zlib(&four_mib));
    assert!(nested.len() < 1024);
    assert!(refused(&pdf_of(" /Filter [/FlateDecode /FlateDecode]", &nested, &[])));
    assert!(check_pdf(&pdf_of(" /Filter /FlateDecode", &nested, &[]), LIMIT).is_ok(), "one level only: small");
    let a85 = b"z".repeat(1 << 20);
    assert!(refused(&pdf_of(" /Filter /ASCII85Decode", &a85, &[])));
    let a85_flate = zlib(&a85);
    assert!(refused(&pdf_of(" /Filter [/FlateDecode /ASCII85Decode]", &a85_flate, &[])));
    for (params, early) in [("", true), (" /DecodeParms << /EarlyChange 0 >>", false)] {
        let mut encoder = if early {
            weezl::encode::Encoder::with_tiff_size_switch(weezl::BitOrder::Msb, 8)
        } else {
            weezl::encode::Encoder::new(weezl::BitOrder::Msb, 8)
        };
        let lzw = encoder.encode(&four_mib).unwrap();
        assert!(refused(&pdf_of(&format!(" /Filter /LZWDecode{params}"), &lzw, &[])), "{params}");
    }
    // Uncompressed or unknown filter: nothing decoded.
    assert!(check_pdf(&pdf_of(" /Filter /DCTDecode", &zlib(&four_mib), &[]), LIMIT).is_ok());
    assert!(check_pdf(&pdf_of("", &four_mib, &[]), LIMIT).is_ok());
}

#[test]
fn pdf_that_cannot_be_measured_refused() {
    use super::pdf::check_pdf;
    let content = zlib(AGENDA);
    let ok = |dict: &str| check_pdf(&pdf_of(dict, &content, &[]), MAX_UNZIPPED_BYTES);
    assert!(ok(" /Filter /FlateDecode /Name (report) /DL 50").is_ok());
    // A comment, or an `obj` inside a string, could hide the real start of the dictionary.
    for dict in [" /Filter /FlateDecode % note\n", " /Filter /FlateDecode /S (1 0 obj << >>)"] {
        assert!(ok(dict).unwrap_err().to_string().contains("structure non prise en charge"), "{dict}");
    }
    // Encrypted: streams ciphered, cannot be measured (name also written with an escape).
    for name in ["/Encrypt", "/Encr#79pt"] {
        let mut pdf = pdf_of(" /Filter /FlateDecode", &content, &[]);
        let at = pdf.windows(7).rposition(|w| w == b"/Root 1").unwrap();
        pdf.splice(at..at, format!("{name} 6 0 R ").into_bytes());
        let e = extract("protege.pdf", &pdf).unwrap_err().to_string();
        assert!(e.contains("chiffrement"), "{name}: {e}");
    }
    assert!(ok(" /Filter /FlateDecode /EncryptMetadata false").is_ok());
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

/// Many small scripts and styles are skipped in linear time: the closing tag is looked for in
/// place, case ignored, not in a lowercased copy of the rest of the document (#215).
#[test]
fn html_with_many_scripts_is_read_in_linear_time() {
    let mut html = String::from("<p>Début</p>");
    for i in 0..300_000 {
        html.push_str(if i % 2 == 0 { "<script>x</script>" } else { "<STYLE>p{}</Style>" });
    }
    html.push_str("<p>Fin</p>");
    let start = std::time::Instant::now();
    let t = tidy(&html_text(&html));
    assert!(start.elapsed() < std::time::Duration::from_secs(20), "{:?}", start.elapsed());
    assert_eq!(t, "Début\nFin");
}

/// Every named entity of HTML 4 is decoded, not only French lower-case letters (#236).
#[test]
fn html_4_named_entities() {
    assert_eq!(tidy(&html_text("<p>Reuni&oacute;n &Ocirc; 1&nbsp;&rarr;&nbsp;2</p>")), "Reunión Ô 1\u{a0}→\u{a0}2");
    assert_eq!(
        decode_entities("&Acirc;&Icirc;&Ucirc;&Ugrave;&Euml;&Iuml;&Uuml;&aacute;&iacute;&uacute;&larr;&alpha;&le;&check;"),
        "ÂÎÛÙËÏÜáíú←α≤✓"
    );
    // Invisible ones: spaces and joiners kept, the soft hyphen dropped.
    assert_eq!(decode_entities("a&ensp;b&emsp;c&thinsp;d&zwj;e&shy;f"), "a\u{2002}b\u{2003}c\u{2009}d\u{200d}ef");
    assert_eq!(decode_entities("&quot;&apos;&lt;&gt;&amp;"), "\"'<>&");
    // Names are case-sensitive, as in HTML.
    assert_eq!(decode_entities("&OACUTE;"), "&OACUTE;");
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
fn odt_repeated_spaces_bounded() {
    // 22 bytes of XML for 100 spaces: the text would be far larger than the archive.
    let para = format!("<text:p>Point{}</text:p>", r#"<text:s text:c="100"/>"#.repeat(100));
    let content = format!(
        r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:text>{}</office:text></office:body></office:document-content>"#,
        para.repeat(MAX_RAW_TEXT / 10_000 + 10)
    );
    let bytes = zip_of(&[("mimetype", "application/vnd.oasis.opendocument.text"), ("content.xml", &content)]);
    // The Rust reader stops at MAX_RAW_TEXT. Called directly: on macOS, `extract` reads ODT
    // with textutil first, and its text (trailing spaces trimmed) stays under MAX_FILE_CHARS.
    let (raw, cut_early) = archive::odt_text(&bytes).unwrap();
    assert!(cut_early && raw.starts_with("Point") && raw.len() <= MAX_RAW_TEXT + 100);
    let (_, t, _) = extract("note.odt", &bytes).unwrap();
    assert!(t.starts_with("Point") && t.chars().count() <= MAX_FILE_CHARS);
}

/// OpenDocument workbook whose `content.xml` body is `tables`.
fn ods(tables: &str) -> Vec<u8> {
    let content = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:calcext="urn:org:documentfoundation:names:experimental:calc:xmlns:calcext:1.0"><office:body><office:spreadsheet>{tables}</office:spreadsheet></office:body></office:document-content>"#
    );
    zip_of(&[("mimetype", "application/vnd.oasis.opendocument.spreadsheet"), ("content.xml", &content)])
}

#[test]
fn opendocument_ods() {
    let tables = r#"<table:table table:name="Budget"><table:table-column table:number-columns-repeated="3"/>
<table:table-row><table:table-cell office:value-type="string"><text:p>Poste</text:p></table:table-cell><table:table-cell table:number-columns-repeated="2"/><table:table-cell office:value-type="float" office:value="1200.5"><text:p>1 200,50 €</text:p></table:table-cell></table:table-row>
<table:table-row table:number-rows-repeated="3"><table:table-cell/></table:table-row>
<table:table-row><table:table-cell office:value-type="string"><office:annotation><text:p>note cachée</text:p></office:annotation><text:p>Salles &amp; repas</text:p><text:p>T2</text:p></table:table-cell><table:table-cell office:value-type="date" office:date-value="2026-03-02"/><table:table-cell office:value-type="boolean" office:boolean-value="true"/></table:table-row>
</table:table><table:table table:name="Vide"><table:table-row table:number-rows-repeated="1048576"><table:table-cell table:number-columns-repeated="16384"/></table:table-row></table:table>"#;
    // Format picked from the content: also when renamed .xlsx.
    for name in ["budget.ods", "budget.xlsx"] {
        let (k, t, cut) = extract(name, &ods(tables)).unwrap();
        assert_eq!(k, "tableur");
        assert_eq!(t, "### Feuille « Budget »\nPoste |  |  | 1200.5\nSalles & repas T2 | 2026-03-02 | true", "{name}");
        assert!(!cut);
    }
}

#[test]
fn ods_repeated_cells_without_dense_grid() {
    // A few hundred bytes: a filled row repeated a million times, with a cell in column 16,000;
    // calamine would build a grid of up to 100 million cells.
    let tables = r#"<table:table table:name="Piège"><table:table-row table:number-rows-repeated="1048575"><table:table-cell office:value-type="float" office:value="1"/><table:table-cell table:number-columns-repeated="15998"/><table:table-cell office:value-type="float" office:value="2"/></table:table-row></table:table>"#;
    let (_, t, cut) = extract("budget.ods", &ods(tables)).unwrap();
    assert!(cut && t.chars().count() <= MAX_FILE_CHARS, "{} characters", t.chars().count());
    assert!(t.contains("1 |  |") && t.contains(" | 2\n"), "{}", &t[..200]);
    // A filled cell repeated across all columns, and four billion spaces in one cell.
    let tables = r#"<table:table table:name="Piège"><table:table-row><table:table-cell table:number-columns-repeated="4000000000" office:value-type="string"><text:p>a<text:s text:c="4000000000"/>b</text:p></table:table-cell></table:table-row></table:table>"#;
    let (_, t, cut) = extract("budget.ods", &ods(tables)).unwrap();
    assert!(cut && t.chars().count() <= MAX_FILE_CHARS && t.contains("a    "), "{} characters", t.chars().count());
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

/// The `.deb` recommends a converter that `legacy_doc_text` tries, so a default `apt install`
/// (which installs recommended packages) reads old Word `.doc` files (#185).
#[test]
fn deb_recommends_a_legacy_word_converter() {
    let conf: serde_json::Value = serde_json::from_str(include_str!("../../../../app/src-tauri/tauri.conf.json")).unwrap();
    let recommends = conf.pointer("/bundle/linux/deb/recommends").and_then(|r| r.as_array()).expect("deb recommends");
    assert!(recommends.iter().any(|r| r == "catdoc" || r == "antiword"), "{recommends:?}");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn ancien_word_sans_outil() {
    // Sans antiword ni catdoc dans le PATH : erreur claire.
    if crate::paths::resolve_program("antiword").is_err() && crate::paths::resolve_program("catdoc").is_err() {
        let e = extract("vieux.doc", b"\xd0\xcf\x11\xe0").unwrap_err().to_string();
        assert!(e.contains("antiword"), "{e}");
    }
}
