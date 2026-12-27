//! CSV export, following JasperReports' `JRCsvExporter`: texts are laid out on a grid cut at
//! their edges, and every row and column where a text starts becomes a CSV row and field.

use crate::grid::{self, Cell, Nature, What};
use crate::print::{PrintDocument, PrintItem};

/// Options for [`write_csv`].
#[derive(Debug, Clone)]
pub struct CsvOptions {
    /// Field delimiter (`,` by default).
    pub delimiter: String,
    /// Record separator (`\n` by default).
    pub record_delimiter: String,
    /// Put an apostrophe before fields a spreadsheet would run as a formula (those starting
    /// with `=`, `+`, `-`, `@`, a tab or a carriage return, unless they are plain numbers).
    /// Off by default, like JasperReports; turn it on when the data comes from other people.
    pub guard_formulas: bool,
}

impl Default for CsvOptions {
    fn default() -> Self {
        CsvOptions { delimiter: ",".into(), record_delimiter: "\n".into(), guard_formulas: false }
    }
}

const NATURE: Nature = Nature { span: false, texts_only: true };

/// Exports a filled document to CSV text.
pub fn write_csv(doc: &PrintDocument, options: &CsvOptions) -> String {
    let mut out = String::new();
    for page in &doc.pages {
        page_csv(&page.items, doc.page_width, doc.page_height, options, &mut out);
    }
    out
}

/// Appends the CSV rows of one page.
pub fn page_csv(items: &[PrintItem], page_width: f32, page_height: f32, options: &CsvOptions, out: &mut String) {
    let nodes = grid::nodes(items);
    let width = page_width.round() as i32;
    let height = page_height.round() as i32;
    // Each page has its own columns: those where one of its texts starts.
    let mut xcuts = grid::x_cuts(std::slice::from_ref(&nodes), width, NATURE);
    let g = grid::layout(&nodes, &mut xcuts, height, NATURE);
    for (ri, cells) in g.cells.iter().enumerate() {
        if !g.rows.used[ri] {
            continue;
        }
        let mut fields = Vec::new();
        for (ci, cell) in cells.iter().enumerate() {
            if !xcuts.used[ci] {
                continue;
            }
            fields.push(field(cell, options));
        }
        // An empty text has its row and its column like any other; only a row that comes out
        // with nothing in it, not even a delimiter, is left out (`JRCsvExporter.exportPage`).
        let row = fields.join(&options.delimiter);
        if !row.is_empty() {
            out.push_str(&row);
            out.push_str(&options.record_delimiter);
        }
    }
}

/// The field a cell becomes.
fn field(cell: &Cell<'_>, options: &CsvOptions) -> String {
    let Cell::Element { node, .. } = cell else { return String::new() };
    match &node.what {
        What::Text(t) if options.guard_formulas && is_formula(&t.text) => quote(&format!("'{}", t.text), &options.delimiter),
        What::Text(t) => quote(&t.text, &options.delimiter),
        What::Shape(..) => String::new(),
    }
}

/// The one page of a report without pagination, given in strips (see [`crate::pagination`]). Its
/// columns are those where one of its texts starts, in any strip, only all known at its end: until
/// then its rows are kept, packed in about the bytes they take in the CSV.
#[derive(Default)]
struct Strips {
    /// Where the columns found so far start, in the order they were found, and their numbers.
    columns: Vec<i32>,
    numbers: std::collections::HashMap<i32, usize>,
    /// The rows of each strip: how many fields each has, and for each its column's number, its
    /// length and its text.
    packed: Vec<Vec<u8>>,
}

/// Packs a number in as few bytes as it needs, seven bits in each.
fn pack(mut n: usize, out: &mut Vec<u8>) {
    while n > 0x7f {
        out.push((n & 0x7f) as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

/// The next number [`pack`] wrote.
fn unpack(bytes: &mut &[u8]) -> usize {
    let (mut n, mut shift) = (0, 0);
    while let Some((&b, rest)) = bytes.split_first() {
        *bytes = rest;
        n |= ((b & 0x7f) as usize) << shift;
        shift += 7;
        if b & 0x80 == 0 {
            break;
        }
    }
    n
}

impl Strips {
    fn add(&mut self, items: &[PrintItem], page_width: f32, height: f32, options: &CsvOptions) {
        let mut nodes = grid::nodes(items);
        nodes.retain(|n| !matches!(&n.what, What::Text(t) if t.text.is_empty()));
        let mut xcuts = grid::x_cuts(std::slice::from_ref(&nodes), page_width.round() as i32, NATURE);
        let g = grid::layout(&nodes, &mut xcuts, height.round() as i32, NATURE);
        let mut here = vec![0; xcuts.used.len()];
        for (ci, x) in xcuts.offsets.iter().enumerate().filter(|(ci, _)| xcuts.used[*ci]) {
            here[ci] = *self.numbers.entry(*x).or_insert_with(|| {
                self.columns.push(*x);
                self.columns.len() - 1
            });
        }
        let mut packed = Vec::new();
        for (cells, _) in g.cells.iter().zip(&g.rows.used).filter(|(_, used)| **used) {
            let texts = || cells.iter().enumerate().filter(|(_, c)| matches!(c, Cell::Element { .. }));
            pack(texts().count(), &mut packed);
            for (ci, cell) in texts() {
                let text = field(cell, options);
                pack(here[ci], &mut packed);
                pack(text.len(), &mut packed);
                packed.extend_from_slice(text.as_bytes());
            }
        }
        packed.shrink_to_fit();
        self.packed.push(packed);
    }

    fn write(self, out: &mut impl std::io::Write, options: &CsvOptions) -> std::io::Result<()> {
        // The place of each column on the page, by its number.
        let mut order: Vec<usize> = (0..self.columns.len()).collect();
        order.sort_unstable_by_key(|&n| self.columns[n]);
        let mut place = vec![0; order.len()];
        for (i, n) in order.into_iter().enumerate() {
            place[n] = i;
        }
        let mut fields: Vec<&[u8]> = Vec::new();
        for strip in &self.packed {
            let mut rest = strip.as_slice();
            while !rest.is_empty() {
                fields.clear();
                fields.resize(place.len(), &[]);
                for _ in 0..unpack(&mut rest) {
                    let (number, len) = (unpack(&mut rest), unpack(&mut rest));
                    let (text, after) = rest.split_at(len.min(rest.len()));
                    rest = after;
                    if let Some(field) = place.get(number).and_then(|&i| fields.get_mut(i)) {
                        *field = text;
                    }
                }
                for (i, text) in fields.iter().enumerate() {
                    if i > 0 {
                        out.write_all(options.delimiter.as_bytes())?;
                    }
                    out.write_all(text)?;
                }
                out.write_all(options.record_delimiter.as_bytes())?;
            }
        }
        Ok(())
    }
}

/// Whether a spreadsheet would treat `text` as a formula when it opens the CSV.
fn is_formula(text: &str) -> bool {
    match text.chars().next() {
        Some('=' | '@' | '\t' | '\r') => true,
        // A negative or signed number is data, not a formula.
        Some('+' | '-') => {
            text[1..].trim().replace([',', '.', ' ', '%'], "").chars().any(|c| !c.is_ascii_digit()) || text.len() == 1
        }
        _ => false,
    }
}

/// Writes CSV to `out` page by page.
pub struct CsvStream<W: std::io::Write> {
    out: W,
    options: CsvOptions,
    page_width: f32,
    page_height: f32,
    buf: String,
    /// A report without pagination, written at the end.
    strips: Option<Strips>,
}

impl<W: std::io::Write> CsvStream<W> {
    pub fn new(out: W, page_width: f32, page_height: f32, options: CsvOptions) -> CsvStream<W> {
        CsvStream { out, options, page_width, page_height, buf: String::new(), strips: None }
    }

    pub fn finish(mut self) -> crate::Result<W> {
        if let Some(strips) = self.strips.take() {
            strips.write(&mut self.out, &self.options).map_err(|e| crate::Error::Io(e.to_string()))?;
        }
        self.out.flush().map_err(|e| crate::Error::Io(e.to_string()))?;
        Ok(self.out)
    }
}

impl<W: std::io::Write> crate::fill::PageSink for CsvStream<W> {
    fn page(&mut self, page: crate::print::PrintPage, _fonts: &crate::fonts::FontSet) -> crate::Result<()> {
        self.buf.clear();
        page_csv(&page.items, self.page_width, self.page_height, &self.options, &mut self.buf);
        self.out.write_all(self.buf.as_bytes()).map_err(|e| crate::Error::Io(e.to_string()))
    }

    fn strip(&mut self, page: crate::print::PrintPage, height: f32, _fonts: &crate::fonts::FontSet) -> crate::Result<()> {
        self.strips.get_or_insert_default().add(&page.items, self.page_width, height, &self.options);
        Ok(())
    }
}

/// Quotes a field holding the delimiter, a quote or a line break (`JRCsvExporter.prepareText`).
fn quote(text: &str, delimiter: &str) -> String {
    let needs = (!delimiter.is_empty() && text.contains(delimiter)) || text.contains(['"', '\n', '\r']);
    if needs {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::is_formula;

    #[test]
    fn spots_formulas_but_not_numbers() {
        for f in ["=SUM(A1:A9)", "@cmd", "+cmd|' /C calc'!A0", "-2+3+cmd|' /C calc'!A0", "\tx", "-"] {
            assert!(is_formula(f), "{f}");
        }
        for ok in ["-12.50", "+1,200.00", "- 5", "-15%", "Total", "a=b", ""] {
            assert!(!is_formula(ok), "{ok}");
        }
    }
}
