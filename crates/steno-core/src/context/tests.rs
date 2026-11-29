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
    if crate::paths::resolve_program("antiword").is_err() && crate::paths::resolve_program("catdoc").is_err() {
        let e = extract("vieux.doc", b"\xd0\xcf\x11\xe0").unwrap_err().to_string();
        assert!(e.contains("antiword"), "{e}");
    }
}
