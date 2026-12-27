//! Native PowerPoint tables: merged cells, irregular rows, and what is not a table.
//!
//! @author Cristian Encarnacion

use crate::ooxml::structure::validate;
use crate::xml::Node;
use crate::{Format, Renderer};
use serde_json::{json, Value};

const DETECT: &str = "<property name=\"ferroreport.export.pptx.tables\" value=\"true\"/>";
const YES: &str = "<property name=\"ferroreport.export.pptx.table\" value=\"true\"/>";
const NO: &str = "<property name=\"ferroreport.export.pptx.table\" value=\"false\"/>";

/// A static text: its box, its words, whether it is in bold, and what goes in its element.
fn text([x, y, w, h]: [i32; 4], words: &str, bold: bool, inside: &str) -> String {
    format!(
        "<staticText><reportElement x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\">{inside}</reportElement><textElement><font isBold=\"{bold}\"/></textElement><text><![CDATA[{words}]]></text></staticText>"
    )
}

/// Rows of texts of 20 points in columns of 100, from `y`; the first one in bold when `headed`.
fn rows(y: i32, rows: &[&[&str]], headed: bool) -> String {
    let mut out = String::new();
    for (r, row) in rows.iter().enumerate() {
        for (c, words) in row.iter().enumerate() {
            out += &text([c as i32 * 100, y + r as i32 * 20, 100, 20], words, headed && r == 0, "");
        }
    }
    out
}

fn report(properties: &str, bands: &str) -> String {
    format!(
        "<jasperReport xmlns=\"http://jasperreports.sourceforge.net/jasperreports\" name=\"t\" pageWidth=\"612\" pageHeight=\"792\" columnWidth=\"552\" leftMargin=\"30\" rightMargin=\"30\" topMargin=\"30\" bottomMargin=\"30\">{properties}<field name=\"n\" class=\"java.lang.String\"/><field name=\"v\" class=\"java.lang.Double\"/>{bands}</jasperReport>"
    )
}

fn title(properties: &str, elements: &str) -> String {
    report(properties, &format!("<title><band height=\"400\">{elements}</band></title>"))
}

fn slide(template: &str, data: &Value) -> Node {
    let bytes = Renderer::new().render_json_as(template, data, &json!({}), Format::Pptx).unwrap();
    let errors = validate(&bytes);
    assert!(errors.is_empty(), "{errors:#?}");
    let parts = crate::zip::tests::read(&bytes);
    let (_, slide) = parts.into_iter().find(|(n, _)| n == "ppt/slides/slide1.xml").unwrap();
    crate::xml::parse_raw(&String::from_utf8(slide).unwrap()).unwrap()
}

fn all<'a>(node: &'a Node, name: &str, out: &mut Vec<&'a Node>) {
    if node.name == name {
        out.push(node);
    }
    for c in &node.children {
        all(c, name, out);
    }
}

fn words(node: &Node) -> String {
    let mut found = Vec::new();
    all(node, "a:t", &mut found);
    found.iter().map(|t| t.text.as_str()).collect()
}

/// The tables of a slide, a string per row: its cells between bars, `>` for one merged with the
/// one before and `^` for one merged with the one above.
fn tables(slide: &Node) -> Vec<Vec<String>> {
    let mut found = Vec::new();
    all(slide, "a:tbl", &mut found);
    let cell = |c: &Node| match (c.attr("vMerge"), c.attr("hMerge")) {
        (Some(_), _) => "^".to_string(),
        (_, Some(_)) => ">".to_string(),
        _ => words(c),
    };
    let row = |r: &Node| r.children_named("a:tc").map(cell).collect::<Vec<_>>().join("|");
    found.iter().map(|t| t.children_named("a:tr").map(row).collect()).collect()
}

/// The texts of a slide that are text boxes.
fn boxes(slide: &Node) -> Vec<String> {
    let mut found = Vec::new();
    all(slide, "p:sp", &mut found);
    found.iter().map(|s| words(s)).filter(|w| !w.is_empty()).collect()
}

fn found(template: &str) -> Vec<Vec<String>> {
    tables(&slide(template, &json!([{ "n": "a", "v": 1.0 }])))
}

#[test]
fn a_heading_of_two_levels_and_totals_are_in_the_table() {
    let t = text([0, 0, 500, 20], "Sales", true, "")
        + &text([0, 40, 100, 40], "Client", true, "")
        + &text([100, 40, 200, 20], "2025", true, "")
        + &text([300, 40, 200, 20], "2026", true, "")
        + &text([100, 60, 100, 20], "Q1", true, "")
        + &text([200, 60, 100, 20], "Q2", true, "")
        + &text([300, 60, 100, 20], "Q1", true, "")
        + &text([400, 60, 100, 20], "Q2", true, "")
        + &rows(80, &[&["Ana", "1", "2", "3", "4"], &["Luis", "5", "6", "7", "8"]], false)
        + &text([0, 120, 300, 20], "Total 2026:", true, "")
        + &text([300, 120, 200, 20], "22", true, "")
        + &text([0, 160, 500, 20], "Notes", false, "");
    let s = slide(&title(DETECT, &t), &json!([{}]));
    let expected =
        ["Client|2025|>|2026|>", "^|Q1|Q2|Q1|Q2", "Ana|1|2|3|4", "Luis|5|6|7|8", "Total 2026:|>|>|22|>"].map(String::from);
    assert_eq!(tables(&s), [expected]);
    assert_eq!(boxes(&s), ["Sales", "Notes"]);
}

#[test]
fn a_crosstab_is_one_table_with_its_cells_borders_and_backgrounds() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/30-crosstab");
    let template = std::fs::read_to_string(dir.join("report.jrxml")).unwrap();
    let data: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("data.json")).unwrap()).unwrap();
    let at = template.find("name=\"30").or_else(|| template.find("<jasperReport")).unwrap();
    let at = at + template[at..].find('>').unwrap() + 1;
    let s = slide(&format!("{}{DETECT}{}", &template[..at], &template[at..]), &data);
    let t = tables(&s);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].len(), 13);
    assert_eq!(t[0][0], "Region / City|>|Q1|Q2|Q3|Q4|Total");
    assert!(t[0][1].starts_with("Este|Higuey|") && t[0][2].starts_with("^|La Romana|"), "{t:?}");
    assert!(t[0][12].starts_with("Total|>|"), "{t:?}");
    let mut found = Vec::new();
    all(&s, "a:tbl", &mut found);
    let properties = found[0].child("a:tblPr").unwrap();
    assert_eq!((properties.attr("firstRow"), properties.attr("firstCol")), (Some("1"), Some("1")));
    // The backgrounds and borders are the cells' own: there are no rectangles behind them.
    let mut cells = Vec::new();
    all(found[0], "a:tcPr", &mut cells);
    assert!(cells.iter().all(|c| c.children_named("a:lnT").count() == 1));
    assert!(cells.iter().filter(|c| c.child("a:solidFill").is_some()).count() > 20);
    let mut shapes = Vec::new();
    all(&s, "p:cNvPr", &mut shapes);
    assert!(!shapes.iter().any(|n| n.attr("name").is_some_and(|n| n.starts_with("Frame") || n.starts_with("Line"))));
}

#[test]
fn texts_that_are_only_aligned_are_not_a_table() {
    let form = rows(0, &[&["Name:", "Ana", "Date:", "27/12/2026"], &["City:", "Moca", "Phone:", "809-555-0100"]], false);
    let bullets = rows(0, &[&["•", "First"], &["•", "Second"], &["•", "Third"], &["•", "4"], &["•", "5"]], false);
    let numbered = rows(0, &[&["1.", "First"], &["2.", "Second"], &["3.", "Third"], &["4.", "4"], &["5.", "5"]], false);
    let addresses = rows(0, &[&["ACME, SRL", "Deliver to"], &["12th street", "Store 3"]], false);
    let letterhead = rows(0, &[&["ACME, SRL", "Invoice 12"], &["12th street", "March 5"]], true);
    for t in [&form, &bullets, &numbered, &addresses, &letterhead] {
        assert!(found(&title(DETECT, t)).is_empty(), "{t}");
        // Unless the template says so.
        let frame =
            format!("<frame><reportElement x=\"0\" y=\"0\" width=\"400\" height=\"100\">{YES}</reportElement>{t}</frame>");
        assert_eq!(found(&title("", &frame)).len(), 1, "{t}");
    }
    let table = rows(0, &[&["Name", "City"], &["Ana", "Moca"], &["Luis", "Azua"]], true);
    assert_eq!(found(&title(DETECT, &table)), [["Name|City", "Ana|Moca", "Luis|Azua"]]);
    let off = format!("<frame><reportElement x=\"0\" y=\"0\" width=\"400\" height=\"100\">{NO}</reportElement>{table}</frame>");
    assert!(found(&title(DETECT, &off)).is_empty());
}

#[test]
fn a_frame_that_is_a_table_takes_what_is_in_it() {
    let head = format!(
        "<frame><reportElement mode=\"Opaque\" backcolor=\"#D8E6F3\" x=\"0\" y=\"0\" width=\"300\" height=\"24\"/>{}{}</frame>",
        text([6, 4, 90, 16], "Item", true, ""),
        text([106, 4, 188, 16], "Value", true, "")
    );
    let inner = head
        + &text([0, 24, 100, 40], "Both", false, "")
        + &text([100, 24, 100, 20], "up", false, "")
        + &text([200, 24, 100, 20], "1", false, "")
        + &text([100, 44, 100, 20], "down", false, "")
        + &text([200, 44, 100, 20], "2", false, "")
        + &text([0, 70, 300, 20], "Not in it", false, NO);
    let frame = |mark: &str| {
        format!(
            "<frame><reportElement x=\"0\" y=\"50\" width=\"300\" height=\"100\">{mark}</reportElement><box><pen lineWidth=\"1\"/></box>{inner}</frame>"
        )
    };
    let s = slide(&title("", &frame(YES)), &json!([{}]));
    assert_eq!(tables(&s), [["Item|Value|>", "Both|up|1", "^|down|2", "||"].map(String::from)]);
    assert_eq!(boxes(&s), ["Not in it"]);
    let mut cells = Vec::new();
    all(&s, "a:tcPr", &mut cells);
    let color = |c: &Node, line: &str| {
        let line = if line.is_empty() { Some(c) } else { c.child(line) };
        line.and_then(|l| l.child("a:solidFill")).map(|f| f.children[0].attr("val").unwrap_or_default().to_string())
    };
    // The heading's background, the frame's border around the table, and the texts where they
    // were: 6 points from the left of the cell, 4 from its top.
    assert_eq!(color(cells[0], ""), Some("D8E6F3".into()));
    assert_eq!(color(cells[0], "a:lnL"), Some("000000".into()));
    assert_eq!(color(cells[0], "a:lnB"), None);
    assert_eq!((cells[0].attr("marL"), cells[0].attr("marT")), (Some("76200"), Some("50800")));
    assert!(found(&title("", &frame(""))).is_empty(), "nothing is a table unless asked for");
}

#[test]
fn bands_that_are_a_table_are_one_with_those_that_follow() {
    let detail = "<textField><reportElement x=\"0\" y=\"0\" width=\"200\" height=\"20\"/><textFieldExpression><![CDATA[$F{n}]]></textFieldExpression></textField><textField><reportElement x=\"200\" y=\"0\" width=\"100\" height=\"20\"/><textFieldExpression><![CDATA[$F{v}]]></textFieldExpression></textField>";
    let bands = |mark: &str| {
        format!(
            "<columnHeader><band height=\"20\">{mark}{}</band></columnHeader><detail><band height=\"20\">{mark}{detail}</band></detail><summary><band height=\"60\">{}</band></summary>",
            text([0, 0, 300, 20], "Results", false, ""),
            text([0, 0, 200, 20], "Signed by", false, "") + &text([200, 0, 100, 20], "Ana", false, "")
        )
    };
    let data = json!([{ "n": "one", "v": 1.0 }, { "n": "two", "v": 2.0 }]);
    let s = slide(&report("", &bands(YES)), &data);
    assert_eq!(tables(&s), [["Results|>", "one|1.0", "two|2.0"]]);
    assert_eq!(boxes(&s), ["Signed by", "Ana"]);
    assert!(tables(&slide(&report(DETECT, &bands(NO)), &data)).is_empty());
    // An element's own value wins over its band's.
    let own = bands(YES).replacen("height=\"20\"></reportElement>", &format!("height=\"20\">{NO}</reportElement>"), 1);
    assert_eq!(tables(&slide(&report("", &own), &data)), [["one|1.0", "two|2.0"]]);
}

#[test]
fn only_powerpoint_sees_the_property() {
    let marked = format!("<frame><reportElement x=\"0\" y=\"0\" width=\"300\" height=\"60\">{YES}</reportElement>{}</frame>", {
        rows(0, &[&["Name", "City"], &["Ana", "Moca"]], true) + &text([0, 40, 100, 20], "Note", false, NO)
    });
    let plain = marked.replace(YES, "").replace(NO, "");
    for format in [Format::Pdf, Format::Html, Format::Csv, Format::Xlsx, Format::Docx, Format::Ods, Format::Odt] {
        let render = |t: &str| Renderer::new().render_json_as(&title("", t), &json!([{}]), &json!({}), format).unwrap();
        assert_eq!(render(&marked), render(&plain), "{format:?}");
    }
}

#[test]
fn a_formula_and_a_table_go_together() {
    let formula = "<property name=\"net.sf.jasperreports.export.xls.formula\" value=\"1+1\"/><propertyExpression name=\"net.sf.jasperreports.export.xls.formula\"><![CDATA[\"SUM(A1:A\" + 3 + \")\"]]></propertyExpression>";
    let t = title("", &text([0, 0, 100, 20], "2", false, &format!("{YES}{formula}")));
    let bytes = Renderer::new().render_json_as(&t, &json!([{}]), &json!({}), Format::Xlsx).unwrap();
    let parts = crate::zip::tests::read(&bytes);
    let sheet = parts.iter().find(|(n, _)| n == "xl/worksheets/sheet1.xml").unwrap();
    assert!(String::from_utf8_lossy(&sheet.1).contains("<f>SUM(A1:A3)</f>"));
    assert_eq!(found(&t), [["2"]]);
}

#[test]
fn values_that_are_not_true_or_false_are_reported() {
    let warnings = |mark: &str, band: &str| {
        let t =
            report("", &format!("<title><band height=\"40\">{band}{}</band></title>", text([0, 0, 100, 20], "a", false, mark)));
        crate::parse(&t).unwrap().warnings
    };
    assert!(warnings(YES, NO).is_empty());
    let wrong = YES.replace("true", "maybe");
    assert!(warnings(&wrong, "").iter().any(|w| w.contains("ferroreport.export.pptx.table=\"maybe\"")));
    assert!(warnings("", &wrong).iter().any(|w| w.contains("ferroreport.export.pptx.table=\"maybe\"")));
}

/// A report written from a filled document (one without pages is) has its tables and theme too.
#[test]
fn a_report_without_pages_has_its_tables() {
    let detail = rows(0, &[&["a", "b", "c"]], false);
    let t = report(
        &format!("{DETECT}<property name=\"ferroreport.export.pptx.theme.name\" value=\"Ceiba\"/>"),
        &format!("<detail><band height=\"20\">{detail}</band></detail>"),
    );
    let data: Vec<Value> = (0..3000).map(|_| json!({})).collect();
    let bytes = Renderer::new().render_json_as(&t, &json!(data), &json!({ "IS_IGNORE_PAGINATION": true }), Format::Pptx).unwrap();
    assert!(validate(&bytes).is_empty());
    let parts = crate::zip::tests::read(&bytes);
    let part = |name: &str| String::from_utf8_lossy(&parts.iter().find(|(n, _)| n == name).unwrap().1).into_owned();
    assert_eq!(part("ppt/slides/slide1.xml").matches("<a:tr ").count(), 3000);
    assert!(part("ppt/theme/theme1.xml").contains("name=\"Ceiba\""));
}

#[test]
fn links_stay_in_a_table() {
    let link = |y: i32| {
        format!("<textField hyperlinkType=\"Reference\"><reportElement x=\"100\" y=\"{y}\" width=\"100\" height=\"20\">{YES}</reportElement><textFieldExpression><![CDATA[\"see\"]]></textFieldExpression><hyperlinkReferenceExpression><![CDATA[\"https://example.com/?a=1&b=2\"]]></hyperlinkReferenceExpression></textField>")
    };
    let s = slide(&title("", &(text([0, 0, 100, 20], "a", false, YES) + &link(0) + &link(20))), &json!([{}]));
    assert_eq!(tables(&s), [["a|see", "|see"]]);
    let mut links = Vec::new();
    all(&s, "a:hlinkClick", &mut links);
    assert_eq!(links.len(), 2);
}

/// Texts scattered on a slide, or on top of each other, end: as a table with some over it, or as
/// text boxes.
#[test]
fn odd_layouts_are_written_whole() {
    let overlapped = text([0, 0, 200, 60], "large", false, "") + &text([20, 10, 100, 20], "small", false, "");
    let scattered: String = (0..300).map(|i| text([i * 37 % 500, i * 2, 30, 14], &format!("t{i}"), false, "")).collect();
    for (t, count) in [(overlapped, 2), (scattered, 300)] {
        let frame =
            format!("<frame><reportElement x=\"0\" y=\"0\" width=\"552\" height=\"700\">{YES}</reportElement>{t}</frame>");
        let s = slide(&report("", &format!("<title><band height=\"700\">{frame}</band></title>")), &json!([{}]));
        let mut texts = Vec::new();
        all(&s, "a:t", &mut texts);
        assert_eq!(texts.len(), count);
    }
}

#[test]
fn the_ferro_template_takes_the_property_on_a_band() {
    let t = "report t\n  field n String\n  detail 20\n    property ferroreport.export.pptx.table true\n    text 0,0 100x20 : {n}\n    text 100,0 100x20 : {n}\n";
    assert_eq!(tables(&slide(t, &json!([{ "n": "one" }, { "n": "two" }]))), [["one|one", "two|two"]]);
}
