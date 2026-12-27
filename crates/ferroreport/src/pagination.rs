//! Reports that ignore pagination (`isIgnorePagination="true"`, or the `IS_IGNORE_PAGINATION`
//! parameter): as in JasperReports, the report is one page as tall as its content, with the
//! page header and column header once at the top and the column and page footers once under
//! the last band.
//!
//! The filler never ends such a page: nothing limits its height, and page and column breaks,
//! groups that start a page and titles and summaries on pages of their own are ignored. It hands
//! the page on in strips of about [`STRIP_HEIGHT`] points, each with positions from its own top:
//! positions are `f32`, which cannot tell half points apart some millions of points down, and the
//! exporters that write as they go (Excel, OpenDocument spreadsheets, CSV) keep only a strip in
//! memory. For the others the strips are joined into one page ([`join`]).
//!
//! @author Cristian Encarnacion

use crate::fonts::FontSet;
use crate::model::Report;
use crate::print::{PrintItem, PrintPage};
use crate::value::Value;
use std::collections::HashMap;

/// The height (points) of the page reports that ignore pagination were filled on up to 1.11.0,
/// which split longer ones into pages. They have no limit now.
#[deprecated(since = "1.12.0", note = "reports that ignore pagination have no height limit any more")]
pub const UNPAGED_HEIGHT: f32 = 8_000_000.0;

/// How tall (points) a strip of the page is at least, when more follows: hundreds of rows, with
/// positions exact to a thousandth of a point.
pub(crate) const STRIP_HEIGHT: f32 = 10_000.0;

/// The parameter that asks for a report without pages, as in JasperReports.
pub const IGNORE_PAGINATION_PARAMETER: &str = "IS_IGNORE_PAGINATION";

/// What a value of `IS_IGNORE_PAGINATION` says, if it says anything.
fn flag(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        Value::Str(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a report is filled without pages: the parameter, when given, else the template.
/// `default` is what applies when neither says (a flowing Word document asks for it).
pub(crate) fn ignores_pagination(report: &Report, params: &HashMap<String, Value>, default: bool) -> bool {
    match params.get(IGNORE_PAGINATION_PARAMETER).and_then(flag) {
        Some(b) => b,
        None => report.ignore_pagination || default,
    }
}

/// The report filled without pages: a copy whose page cannot end, and that starts no page or
/// column of its own accord (`JRBaseFiller.ignorePaginationSet`).
pub(crate) fn unpaged(report: &Report) -> Report {
    let mut r = report.clone();
    r.page_height = f32::INFINITY;
    r.title_new_page = false;
    r.summary_new_page = false;
    for g in &mut r.groups {
        g.start_new_page = false;
        g.start_new_column = false;
    }
    r
}

/// The top and bottom of what an item draws, when it is laid out on the page itself.
pub(crate) fn extent(item: &PrintItem) -> Option<(f32, f32)> {
    match item {
        PrintItem::Cell(info, _) => Some((info.y, info.y + info.h)),
        PrintItem::Element(info) => Some((info.y, info.y + info.h)),
        PrintItem::Link(info) => Some((info.y, info.y + info.h)),
        PrintItem::Rect { y, h, .. } | PrintItem::Ellipse { y, h, .. } | PrintItem::Image { y, h, .. } => Some((*y, y + h)),
        PrintItem::Line { y1, y2, .. } => Some((y1.min(*y2), y1.max(*y2))),
        PrintItem::Shapes { y, .. } => Some((*y, *y)),
        PrintItem::Text(t) => {
            let top = t.lines.iter().map(|l| l.baseline - t.size).fold(f32::INFINITY, f32::min);
            let bottom = t.lines.iter().map(|l| l.baseline).fold(f32::NEG_INFINITY, f32::max);
            top.is_finite().then_some((top, bottom))
        }
        PrintItem::Group(items) | PrintItem::Paragraphs(_, items) => {
            let mut out: Option<(f32, f32)> = None;
            for (t, b) in items.iter().filter_map(extent) {
                out = Some(match out {
                    Some((t0, b0)) => (t0.min(t), b0.max(b)),
                    None => (t, b),
                });
            }
            out
        }
        PrintItem::Path { ops, .. } => {
            let ys = ops.iter().flat_map(|op| match *op {
                crate::print::PathOp::Move(_, y) | crate::print::PathOp::Line(_, y) => vec![y],
                crate::print::PathOp::Quad(_, a, _, b) => vec![a, b],
                crate::print::PathOp::Cubic(_, a, _, b, _, c) => vec![a, b, c],
                crate::print::PathOp::Close => vec![],
            });
            let (mut top, mut bottom) = (f64::INFINITY, f64::NEG_INFINITY);
            for y in ys {
                top = top.min(y);
                bottom = bottom.max(y);
            }
            top.is_finite().then_some((top as f32, bottom as f32))
        }
        PrintItem::Transform(..) => None,
    }
}

/// The strips of a page (with their heights) as one page: none when there are no strips.
pub(crate) fn join(strips: impl IntoIterator<Item = (PrintPage, f32)>) -> Vec<PrintPage> {
    let mut strips = strips.into_iter();
    let Some((mut page, height)) = strips.next() else { return Vec::new() };
    let mut top = height as f64;
    for (strip, height) in strips {
        page.items.reserve(strip.items.len());
        for mut item in strip.items {
            crate::fill::translate(&mut item, 0.0, top as f32);
            page.items.push(item);
        }
        top += height as f64;
    }
    vec![page]
}

/// Pages with their heights, `None` for those of the report's own.
pub(crate) type KeptPages = Vec<(PrintPage, Option<f32>)>;

/// The pages of a first pass over a report, kept while they are few enough to be written without
/// a second one.
pub(crate) struct Keep {
    /// `None` once they are too many.
    pub pages: Option<KeptPages>,
    items: usize,
    most: usize,
}

impl Keep {
    /// Keeps at most this many items.
    pub fn up_to(most: usize) -> Keep {
        Keep { pages: Some(Vec::new()), items: 0, most }
    }

    pub fn push(&mut self, page: PrintPage, height: Option<f32>) {
        self.items += page.items.len();
        if self.items > self.most {
            self.pages = None;
        } else if let Some(pages) = &mut self.pages {
            pages.push((page, height));
        }
    }
}

/// Keeps the strips of a page, for the exporters that need them all (see [`join`]).
#[derive(Default)]
pub(crate) struct Kept {
    pub strips: Vec<(PrintPage, f32)>,
}

impl crate::fill::PageSink for Kept {
    fn page(&mut self, page: PrintPage, _fonts: &FontSet) -> crate::Result<()> {
        self.strip(page, 0.0, _fonts)
    }

    fn strip(&mut self, page: PrintPage, height: f32, _fonts: &FontSet) -> crate::Result<()> {
        self.strips.push((page, height));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(params: serde_json::Value, format: crate::Format) -> (Vec<u8>, usize) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/33-page-x-of-y");
        let template = std::fs::read_to_string(dir.join("report.jrxml")).unwrap();
        let rows: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("data.json")).unwrap()).unwrap();
        let r = crate::Renderer::new().render_document_json(&template, &rows, &params, format).unwrap();
        (r.bytes, r.pages)
    }

    /// The parameter makes one page as tall as the content, with the page footer once, right
    /// under the last row.
    #[test]
    fn a_report_without_pages_is_one_page() {
        let (_, paged) = render(serde_json::json!({}), crate::Format::Pdf);
        assert!(paged > 1);
        let (pdf, pages) = render(serde_json::json!({ "IS_IGNORE_PAGINATION": true }), crate::Format::Pdf);
        assert_eq!(pages, 1);
        let text = String::from_utf8_lossy(&pdf);
        let media = text.split("/MediaBox [").nth(1).unwrap().split(']').next().unwrap().to_string();
        let height: f32 = media.split_whitespace().nth(3).unwrap().parse().unwrap();
        assert!(height > 842.0 && height < 80_000.0, "{media}");
        let (csv, _) = render(serde_json::json!({ "IS_IGNORE_PAGINATION": true }), crate::Format::Csv);
        let csv = String::from_utf8(csv).unwrap();
        assert_eq!(csv.matches("Page 1 of").count(), 1, "{csv}");
        let (xlsx, pages) = render(serde_json::json!({ "IS_IGNORE_PAGINATION": "true" }), crate::Format::Xlsx);
        assert_eq!(pages, 1);
        let parts = crate::zip::tests::read(&xlsx);
        let sheet = String::from_utf8_lossy(&parts.iter().find(|(n, _)| n == "xl/worksheets/sheet1.xml").unwrap().1).to_string();
        assert_eq!(sheet.matches("Page 1 of").count(), 1);
    }

    #[test]
    fn the_parameter_wins_over_the_template() {
        let mut report = crate::parse(
            "<jasperReport name=\"r\" isIgnorePagination=\"true\"><detail><band height=\"10\"/></detail></jasperReport>",
        )
        .unwrap();
        assert!(report.ignore_pagination);
        let mut params = HashMap::new();
        assert!(ignores_pagination(&report, &params, false));
        params.insert(IGNORE_PAGINATION_PARAMETER.to_string(), Value::Bool(false));
        assert!(!ignores_pagination(&report, &params, true));
        report.ignore_pagination = false;
        params.clear();
        assert!(ignores_pagination(&report, &params, true));
        assert!(!ignores_pagination(&report, &params, false));
    }
}
