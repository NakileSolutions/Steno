//! Spreadsheet text (xlsx, xlsb, ods, csv) through `calamine`.

use super::MAX_FILE_CHARS;
use anyhow::{Context, Result, bail};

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
pub(super) fn spreadsheet_text(bytes: &[u8]) -> Result<(String, bool)> {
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
