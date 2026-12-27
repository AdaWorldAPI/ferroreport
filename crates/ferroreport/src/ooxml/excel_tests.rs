//! Frozen panes, autofilters, fitted columns and formulas of the XLSX export, beyond the first
//! page, and workbooks of reports without pages.
//!
//! @author Cristian Encarnacion

use super::structure::validate;
use crate::{Format, Renderer};
use serde_json::json;

const FREEZE_BELOW: (&str, &str) = ("freeze.row.edge", "Bottom");
const FREEZE_LEFT: (&str, &str) = ("freeze.column.edge", "Left");
const FILTER_START: (&str, &str) = ("auto.filter", "Start");
const FILTER_END: (&str, &str) = ("auto.filter", "End");
const FIT: (&str, &str) = ("auto.fit.column", "true");

fn element(kind: &str, x: i32, w: i32, properties: &[(&str, &str)], content: &str) -> String {
    let properties: String = properties
        .iter()
        .map(|(n, v)| format!("<property name=\"net.sf.jasperreports.export.xls.{n}\" value=\"{v}\"/>"))
        .collect();
    let (open, close) = match kind {
        "staticText" => ("<text><![CDATA[", "]]></text>"),
        _ => ("<textFieldExpression><![CDATA[", "]]></textFieldExpression>"),
    };
    format!(
        "<{kind}><reportElement x=\"{x}\" y=\"0\" width=\"{w}\" height=\"20\">{properties}</reportElement>{open}{content}{close}</{kind}>"
    )
}

fn label(x: i32, w: i32, properties: &[(&str, &str)], text: &str) -> String {
    element("staticText", x, w, properties, text)
}

fn field(x: i32, w: i32, properties: &[(&str, &str)], expression: &str) -> String {
    element("textField", x, w, properties, expression)
}

/// A report of clients and amounts, 400 by 200 points, with these attributes, report
/// properties and bands.
fn report(attributes: &str, properties: &str, bands: &[(&str, &str)]) -> String {
    let band = |name: &str| -> String {
        bands
            .iter()
            .filter(|(n, _)| *n == name)
            .map(|(n, elements)| format!("<{n}><band height=\"20\">{elements}</band></{n}>"))
            .collect()
    };
    let group = match (band("groupHeader"), band("groupFooter")) {
        (h, f) if h.is_empty() && f.is_empty() => String::new(),
        (h, f) => {
            format!("<group name=\"zone\"><groupExpression><![CDATA[$F{{zone}}]]></groupExpression>{h}{f}</group>")
        }
    };
    let rest: String = ["title", "pageHeader", "columnHeader", "detail", "columnFooter", "pageFooter", "summary"]
        .iter()
        .map(|n| band(n))
        .collect();
    format!(
        "<jasperReport name=\"r\" pageWidth=\"400\" pageHeight=\"200\" columnWidth=\"360\" leftMargin=\"20\" rightMargin=\"20\" topMargin=\"20\" bottomMargin=\"20\" {attributes}>{properties}<field name=\"zone\" class=\"java.lang.String\"/><field name=\"client\" class=\"java.lang.String\"/><field name=\"amount\" class=\"java.lang.Integer\"/>{group}{rest}</jasperReport>"
    )
}

fn rows(n: usize) -> serde_json::Value {
    (0..n).map(|i| json!({"zone": format!("Zone {}", i / 8), "client": format!("Client {i}"), "amount": i})).collect()
}

/// The sheet of a rendered workbook, which is checked to be valid.
fn sheet(template: &str, rows: &serde_json::Value, params: serde_json::Value) -> String {
    let bytes = Renderer::new().render_json_as(template, rows, &params, Format::Xlsx).unwrap();
    let errors = validate(&bytes);
    assert!(errors.is_empty(), "{errors:#?}");
    part(&bytes, "xl/worksheets/sheet1.xml")
}

fn part(bytes: &[u8], name: &str) -> String {
    let parts = crate::zip::tests::read(bytes);
    String::from_utf8(parts.into_iter().find(|(n, _)| n == name).unwrap().1).unwrap()
}

/// The rows (from 1) whose cells have this text.
fn rows_of(sheet: &str, text: &str) -> Vec<usize> {
    let text = format!(">{text}</t>");
    sheet
        .split("<row r=\"")
        .skip(1)
        .filter(|r| r.contains(&text))
        .map(|r| r.split('"').next().unwrap().parse().unwrap())
        .collect()
}

fn between<'a>(text: &'a str, start: &str) -> Option<&'a str> {
    text.split(start).nth(1)?.split('"').next()
}

/// The last row and the columns of the autofilter: first column, first row, last column, last row.
fn filter(sheet: &str) -> (String, usize, String, usize) {
    let range = between(sheet, "<autoFilter ref=\"").expect("an autofilter");
    let (from, to) = range.split_once(':').unwrap();
    let cell = |c: &str| {
        let at = c.find(|c: char| c.is_ascii_digit()).unwrap();
        (c[..at].to_string(), c[at..].parse().unwrap())
    };
    let ((a, r1), (b, r2)) = (cell(from), cell(to));
    (a, r1, b, r2)
}

fn widths(sheet: &str) -> Vec<f32> {
    sheet.split(" customWidth=\"1\" width=\"").skip(1).map(|w| w.split('"').next().unwrap().parse().unwrap()).collect()
}

fn detail() -> String {
    field(0, 200, &[], "$F{client}") + &field(200, 160, &[], "$F{amount}")
}

#[test]
fn panes_freeze_at_elements_of_any_page() {
    let heading = label(0, 200, &[FREEZE_BELOW], "Client") + &label(200, 160, &[FREEZE_LEFT], "Amount");
    // The title has the first page for itself.
    let late = report(
        "isTitleNewPage=\"true\"",
        "",
        &[("title", &label(0, 360, &[], "Sales")), ("columnHeader", &heading), ("detail", &detail())],
    );
    // As few rows as are written from memory, and as many as take two passes.
    for n in [20, 30_000] {
        let rows = rows(n);
        let bytes = Renderer::new().render_json_as(&late, &rows, &json!({}), Format::Xlsx).unwrap();
        let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
        let first = rows_of(&sheet, "Client")[0];
        assert!(first > 3, "{first}");
        assert_eq!(between(&sheet, " ySplit=\""), Some(first.to_string().as_str()), "{n} rows");
        // Column A is the margin, B the clients.
        assert_eq!(between(&sheet, " xSplit=\""), Some("2"));
        assert_eq!(between(&sheet, " topLeftCell=\""), Some(format!("C{}", first + 1).as_str()));
    }
    // The report's own properties still win, and nothing freezes when nothing asks.
    let own = "<property name=\"net.sf.jasperreports.export.xls.freeze.row\" value=\"3\"/>";
    let fixed = report("isTitleNewPage=\"true\"", own, &[("columnHeader", &heading), ("detail", &detail())]);
    assert_eq!(between(&sheet(&fixed, &rows(20), json!({})), " ySplit=\""), Some("2"));
    let plain = report("", "", &[("columnHeader", &label(0, 200, &[], "Client")), ("detail", &detail())]);
    assert!(!sheet(&plain, &rows(20), json!({})).contains("<pane "));
}

/// The public two passes over pages: with the height of the pages, later ones are looked at too.
#[test]
fn columns_for_pages_find_late_panes() {
    let heading = label(0, 200, &[FREEZE_BELOW], "Client");
    let template = report("isTitleNewPage=\"true\"", "", &[("title", ""), ("columnHeader", &heading), ("detail", &detail())]);
    let mut r = Renderer::new();
    let report = r.parse(&template).unwrap();
    let records = crate::data::records_from_json(&report, &rows(5)).unwrap();
    let doc = r.fill(&report, &records, Default::default()).unwrap();
    let write = |mut columns: crate::xlsx::XlsxColumns| {
        doc.pages.iter().for_each(|p| columns.add(&p.items));
        let mut out = crate::xlsx::XlsxStream::new(Vec::new(), columns, "r", 400.0, 200.0, false, Default::default()).unwrap();
        doc.pages.iter().for_each(|p| out.add(&p.items, &r.fonts).unwrap());
        part(&out.finish().unwrap(), "xl/worksheets/sheet1.xml")
    };
    assert!(!write(crate::xlsx::XlsxColumns::new()).contains("<pane "), "only the first page");
    assert!(write(crate::xlsx::XlsxColumns::for_pages(200.0)).contains("<pane "));
}

#[test]
fn the_autofilter_ends_at_the_last_row_of_data() {
    let heading = label(0, 200, &[FILTER_START], "Client") + &label(200, 160, &[FILTER_END], "Amount");
    let total = label(0, 200, &[], "Total") + &field(200, 160, &[], "$V{REPORT_COUNT}");
    let bands: &[(&str, &str)] = &[
        ("columnHeader", &heading),
        ("groupFooter", &label(0, 200, &[], "Zone total")),
        ("detail", &detail()),
        ("pageFooter", &label(0, 200, &[], "Footer")),
        ("summary", &total),
    ];
    let template = report("", "", bands);
    let rows = rows(30);
    for params in [json!({}), json!({"IS_IGNORE_PAGINATION": true})] {
        let sheet = sheet(&template, &rows, params);
        let (a, start, b, end) = filter(&sheet);
        assert_eq!((a.as_str(), b.as_str()), ("B", "C"));
        assert_eq!(start, rows_of(&sheet, "Client")[0]);
        assert_eq!(end, rows_of(&sheet, "Client 29")[0], "the group's footer, the total and the page's footer are left out");
        assert!(rows_of(&sheet, "Total")[0] > end);
    }
    // The heading repeated over a page of totals alone does not take the range down to it.
    let two_pages = report("isSummaryNewPage=\"true\" isSummaryWithPageHeaderAndFooter=\"true\"", "", bands);
    let sheet_ = sheet(&two_pages, &rows, json!({}));
    assert_eq!(filter(&sheet_).3, rows_of(&sheet_, "Client 29")[0]);
}

#[test]
fn a_filter_end_under_the_headings_is_the_last_row() {
    // As JasperReports reads it: the last element with `End` is the corner of the range.
    let end = [
        ("columnHeader", label(0, 200, &[FILTER_START], "Client") + &label(200, 160, &[], "Amount")),
        ("detail", field(0, 200, &[], "$F{client}") + &field(200, 160, &[FILTER_END], "$F{amount}")),
        ("summary", label(0, 200, &[], "Total")),
    ];
    let bands: Vec<(&str, &str)> = end.iter().map(|(n, b)| (*n, b.as_str())).collect();
    let sheet_ = sheet(&report("", "", &bands), &rows(30), json!({}));
    let (_, start, b, end) = filter(&sheet_);
    assert_eq!((start, b.as_str(), end), (rows_of(&sheet_, "Client")[0], "C", rows_of(&sheet_, "Client 29")[0]));
    // On the totals, it takes them in: the template asks for it.
    let total = [
        ("columnHeader", label(0, 200, &[FILTER_START], "Client")),
        ("detail", detail()),
        ("summary", label(0, 360, &[FILTER_END], "Total")),
    ];
    let bands: Vec<(&str, &str)> = total.iter().map(|(n, b)| (*n, b.as_str())).collect();
    let sheet_ = sheet(&report("", "", &bands), &rows(3), json!({}));
    assert_eq!(filter(&sheet_).3, rows_of(&sheet_, "Total")[0]);
}

#[test]
fn columns_fit_their_texts_by_the_metrics_of_their_font() {
    let template = report("", "", &[("detail", &(field(0, 200, &[FIT], "$F{client}") + &field(200, 160, &[], "$F{amount}")))]);
    let width = |text: &str| widths(&sheet(&template, &json!([{"client": text, "amount": 1}]), json!({})))[1];
    let (thin, wide) = (width("iiiiiiiiii"), width("WWWWWWWWWW"));
    assert!(wide > thin * 2.5, "as many characters, {thin} and {wide}");
    // Ten W of DejaVu Sans at 10 points are 98.9 points: 131.8 pixels of 7 to a digit.
    assert!(wide > 131.8 / 7.0 + 0.7 && wide < 131.8 / 7.0 + 2.5, "{wide}");
}

#[test]
fn merged_texts_widen_the_columns_they_cover() {
    let long = "A description much longer than the two narrow columns that it covers in the grid";
    // The headings cut the grid at 40; the clients cover both columns.
    let heading = label(0, 40, &[], "No.") + &label(40, 40, &[], "Name");
    let fitted = |own: &[(&str, &str)], heading: &str| {
        let detail = field(0, 80, own, "$F{client}") + &field(80, 100, &[], "$F{amount}");
        widths(&sheet(
            &report("", "", &[("columnHeader", heading), ("detail", &detail)]),
            &json!([{"client": long, "amount": 1}]),
            json!({}),
        ))
    };
    let (plain, wide) = (fitted(&[], &heading), fitted(&[FIT], &heading));
    assert_eq!(plain.len(), wide.len());
    let alone = {
        let detail = field(0, 80, &[FIT], "$F{client}");
        widths(&sheet(&report("", "", &[("detail", &detail)]), &json!([{"client": long}]), json!({})))[1]
    };
    assert!(alone > plain[1] + plain[2], "{alone}");
    assert!((wide[1] + wide[2] - alone).abs() < 0.01, "{wide:?}: {alone}");
    assert_eq!((wide[0], wide[3]), (plain[0], plain[3]), "the columns it does not cover stay");
    // A short text narrows two columns that hold no other text; with other texts it does not.
    let short = |heading: &str| {
        let detail = field(0, 80, &[FIT], "$F{client}") + &field(80, 100, &[], "$F{amount}");
        widths(&sheet(
            &report("", "", &[("columnHeader", heading), ("detail", &detail)]),
            &json!([{"client": "i", "amount": 1}]),
            json!({}),
        ))
    };
    assert_eq!(short(&heading)[1..3], plain[1..3]);
    // Every text fits: the title over the whole table widens all its columns alike.
    let all = "<property name=\"net.sf.jasperreports.export.xls.auto.fit.column\" value=\"true\"/>";
    let title = label(0, 360, &[], &format!("{long} {long}"));
    let sheet_ =
        sheet(&report("", all, &[("title", &title), ("detail", &detail())]), &json!([{"client": "C", "amount": 1}]), json!({}));
    let w = widths(&sheet_);
    assert!(w[1] + w[2] > alone * 1.9, "{w:?}");
    assert!((w[1] / w[2] - 1.0).abs() < 0.5, "{w:?}");
}

#[test]
fn formulas_can_go_without_a_value() {
    let bands = |formula: &str| {
        let total = format!(
            "<textField pattern=\"#,##0.00\"><reportElement x=\"0\" y=\"0\" width=\"200\" height=\"20\">{formula}</reportElement><textFieldExpression><![CDATA[$V{{REPORT_COUNT}}]]></textFieldExpression></textField>"
        );
        [("detail".to_string(), detail()), ("summary".to_string(), total)]
    };
    let own = "<property name=\"ferroreport.export.xls.formula.values\" value=\"false\"/>";
    for formula in [
        "<property name=\"net.sf.jasperreports.export.xls.formula\" value=\"1+1\"/>",
        "<propertyExpression name=\"net.sf.jasperreports.export.xls.formula\"><![CDATA[\"1+\" + $V{REPORT_COUNT}]]></propertyExpression>",
    ] {
        let bands = bands(formula);
        let bands: Vec<(&str, &str)> = bands.iter().map(|(n, b)| (n.as_str(), b.as_str())).collect();
        let kept = sheet(&report("", "", &bands), &rows(1), json!({}));
        let bare = sheet(&report("", own, &bands), &rows(1), json!({}));
        assert!(kept.contains("<f>1+1</f><v>1.0</v>"), "{kept}");
        assert_eq!(bare, kept.replace("<f>1+1</f><v>1.0</v>", "<f>1+1</f>"), "the same cell, without its value");
    }
}

/// A report without pages is filled in strips: its workbook, OpenDocument sheet and CSV are those
/// of the whole page written at once.
#[test]
fn strips_leave_no_trace() {
    let heading = label(0, 200, &[FILTER_START, FREEZE_BELOW], "Client") + &label(200, 160, &[FILTER_END], "Amount");
    // The bands have room above and under their texts, which goes on from a band to the next.
    let spaced = |s: &str| s.replace("height=\"20\"", "height=\"13\"").replace("y=\"0\"", "y=\"3\"");
    let detail = spaced(&detail());
    let bands: &[(&str, &str)] = &[
        ("title", &label(0, 300, &[], "Title")),
        ("groupHeader", &spaced(&field(10, 300, &[], "$F{zone}"))),
        ("groupFooter", &label(120, 100, &[], "Zone total")),
        ("columnHeader", &heading),
        ("detail", &detail),
        ("columnFooter", &label(0, 200, &[], "Column footer")),
        ("pageFooter", &field(40, 200, &[], "\"Page \" + $V{PAGE_NUMBER}")),
        ("summary", &label(0, 200, &[], "Total")),
    ];
    let template = report("isIgnorePagination=\"true\"", "", bands);
    let mut r = Renderer::new();
    let report = r.parse(&template).unwrap();
    // Over 50,000 points: five strips.
    let rows = rows(2_000);
    let records = crate::data::records_from_json(&report, &rows).unwrap();
    let doc = r.fill(&report, &records, Default::default()).unwrap();
    assert_eq!(doc.pages.len(), 1);
    assert_eq!(doc.page_height, (20 + 20 + 20 + 250 * 40 + 2_000 * 20 + 20 * 3 + 20) as f32);
    let sheet = |bytes: &[u8]| part(bytes, "xl/worksheets/sheet1.xml");
    let written = r.render_json_as(&template, &rows, &json!({}), Format::Xlsx).unwrap();
    assert!(validate(&written).is_empty());
    let whole = r.to_xlsx(&doc, &Default::default()).unwrap();
    assert!(sheet(&written) == sheet(&whole), "the workbook of the whole page");
    let ods = r.render_json_as(&template, &rows, &json!({}), Format::Ods).unwrap();
    assert!(part(&ods, "content.xml") == part(&r.to_ods(&doc, &Default::default()).unwrap(), "content.xml"), "the ODS sheet");
    let csv = r.render_json_as(&template, &rows, &json!({}), Format::Csv).unwrap();
    assert_eq!(String::from_utf8(csv).unwrap(), r.to_csv(&doc, &Default::default()));
    // Rows that can be read only once.
    let mut once = Vec::new();
    r.render_to(&report, Box::new(records.into_iter().map(Ok)), Default::default(), Format::Xlsx, &mut once).unwrap();
    assert!(sheet(&once) == sheet(&whole));
}

/// Past the 8,000,000 points where reports were cut into pages up to 1.11.0, and past the
/// 16,777,216 where an `f32` cannot tell whole points apart, the page goes on with its texts
/// placed as exactly as at its top.
#[test]
fn pages_without_end_keep_their_precision() {
    const ROW: usize = 9_000;
    const ROWS: usize = 2_500;
    let text = |y: usize, expression: &str| field(0, 200, &[], expression).replace("y=\"0\"", &format!("y=\"{y}\""));
    let detail = text(0, "$F{client}") + &text(17, "\"under \" + $F{client}");
    let template = report("isIgnorePagination=\"true\"", "", &[("detail", &detail), ("summary", &label(0, 200, &[], "The end"))])
        .replace("<detail><band height=\"20\">", &format!("<detail><band height=\"{ROW}\">"));
    let rows = rows(ROWS);
    let mut r = Renderer::new();
    let done = r.render_document_json(&template, &rows, &json!({}), Format::Csv).unwrap();
    assert_eq!(done.pages, 1);
    assert_eq!(String::from_utf8(done.bytes).unwrap().lines().count(), 2 * ROWS + 1);

    let done = r.render_document_json(&template, &rows, &json!({}), Format::Xlsx).unwrap();
    assert_eq!(done.pages, 1);
    let sheet = part(&done.bytes, "xl/worksheets/sheet1.xml");
    let heights: Vec<usize> = sheet.split(" ht=\"").skip(1).map(|h| h.split('"').next().unwrap().parse().unwrap()).collect();
    // The top margin, then for each row its text, what the second one adds, and the room under them.
    assert_eq!(heights[0], 20);
    assert_eq!(heights[1..=4 * ROWS].chunks(4).filter(|c| *c != [17, 3, 17, ROW - 37]).count(), 0, "{:?}", &heights[..9]);
    assert_eq!(heights.iter().sum::<usize>(), 20 + ROW * ROWS + 20 + 20);

    // In HTML, each text is where its strip starts plus where it is in it.
    let html = String::from_utf8(r.render_document_json(&template, &rows, &json!({}), Format::Html).unwrap().bytes).unwrap();
    let place = |text: &str| -> f64 {
        let at = html.find(&format!(">{text}</text>")).unwrap();
        let y = |s: &str, start: &str| -> f64 {
            let from = s.rfind(start).unwrap() + start.len();
            s[from..].split(['"', ')']).next().unwrap().parse().unwrap()
        };
        let top = if html[..at].contains("translate(0 ") { y(&html[..at], "translate(0 ") } else { 0.0 };
        top + y(&html[..at], " y=\"")
    };
    let first = place("Client 0");
    let last = place(&format!("Client {}", ROWS - 1));
    assert!((last - first - (ROW * (ROWS - 1)) as f64).abs() < 0.02, "{first} {last}");
    assert!(first.fract() > 0.01, "a baseline between two points");
}
