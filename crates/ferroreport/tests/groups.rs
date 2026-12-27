//! What groups ask of the page (`keepTogether`, `minDetailsToStartFromTop`,
//! `preventOrphanFooter`, `footerPosition`, `isResetPageNumber`, headers printed again), as
//! JasperReports 6.20.6 does it: fixtures 117, 118, 119 and 121 are compared with it pixel by
//! pixel by `tools/compare.py`; here, small reports show one thing each.
//!
//! @author Cristian Encarnacion

use ferroreport::print::{PrintDocument, PrintItem};
use ferroreport::Renderer;
use serde_json::{json, Value};

fn lines(items: &[PrintItem], out: &mut Vec<(f32, f32, String)>) {
    for item in items {
        match item {
            PrintItem::Text(t) => out.extend(t.lines.iter().map(|l| (l.baseline, l.x, l.text.clone()))),
            PrintItem::Cell(_, inner) => lines(std::slice::from_ref(inner), out),
            PrintItem::Group(inner) => lines(inner, out),
            _ => {}
        }
    }
}

/// The text of each page, column by column, from the top down.
fn pages(doc: &PrintDocument) -> Vec<String> {
    let page = |items: &[PrintItem]| {
        let mut all = Vec::new();
        lines(items, &mut all);
        all.sort_by(|a, b| (a.1 / 200.0).floor().total_cmp(&(b.1 / 200.0).floor()).then(a.0.round().total_cmp(&b.0.round())));
        all.iter().map(|l| l.2.trim()).collect::<Vec<_>>().join(" ")
    };
    doc.pages.iter().map(|p| page(&p.items)).collect()
}

fn text(height: u32, expression: &str) -> String {
    format!(
        r#"<band height="{height}"><textField><reportElement x="0" y="0" width="150" height="{height}"/><textFieldExpression><![CDATA[{expression}]]></textFieldExpression></textField></band>"#
    )
}

/// A report 100 points tall inside its margins, its rows of 20 points; `root` and `group` are
/// attributes, `parts` what else each of them has.
fn report(root: &str, groups: &str, parts: &str) -> String {
    format!(
        r#"<jasperReport name="g" pageWidth="400" pageHeight="120" columnWidth="200" leftMargin="0" rightMargin="0" topMargin="10" bottomMargin="10" {root}>
	<field name="g" class="java.lang.String"/><field name="n" class="java.lang.Integer"/>
	<variable name="sum" class="java.lang.Integer" resetType="Page" calculation="Sum"><variableExpression><![CDATA[$F{{n}}]]></variableExpression></variable>
	{groups}
	<detail>{}</detail>
	{parts}
</jasperReport>"#,
        text(20, "$F{n}")
    )
}

fn group(attributes: &str, header: &str, footer: &str) -> String {
    let part = |name: &str, e: &str| match e {
        "" => String::new(),
        e => format!("<{name}>{}</{name}>", text(20, e)),
    };
    format!(
        r#"<group name="g" {attributes}><groupExpression><![CDATA[$F{{g}}]]></groupExpression>{}{}</group>"#,
        part("groupHeader", header),
        part("groupFooter", footer)
    )
}

/// Rows numbered from 1: `sizes` of them in groups `a`, `b`...
fn rows(sizes: &[usize]) -> Value {
    let mut n = 0;
    let mut out = Vec::new();
    for (i, size) in sizes.iter().enumerate() {
        for _ in 0..*size {
            n += 1;
            out.push(json!({ "g": char::from(b'a' + i as u8).to_string(), "n": n }));
        }
    }
    Value::Array(out)
}

fn fill(template: &str, data: &Value) -> Vec<String> {
    let mut renderer = Renderer::new();
    let report = renderer.parse(template).unwrap();
    let records = ferroreport::data::records_from_json(&report, data).unwrap();
    pages(&renderer.fill(&report, &records, Default::default()).unwrap())
}

#[test]
fn a_group_kept_together_goes_whole_to_the_next_page() {
    let data = rows(&[2, 3]);
    let apart = report("", &group("", "$F{g}", ""), "");
    assert_eq!(fill(&apart, &data), ["a 1 2 b 3", "4 5"]);
    let together = report("", &group(r#"keepTogether="true""#, "$F{g}", ""), "");
    assert_eq!(fill(&together, &data), ["a 1 2", "b 3 4 5"]);
    // The same in the names JRXML 7 has, where the attribute is spelled the same.
    let v7 = ferroreport::convert::jrxml_to_v7(&together).unwrap();
    assert_eq!(fill(&v7, &data), ["a 1 2", "b 3 4 5"]);
    let ferro = ferroreport::template::from_jrxml(&together).unwrap();
    assert_eq!(fill(&ferro, &data), ["a 1 2", "b 3 4 5"], "{ferro}");
    // One that starts the page, or is taller than one, is split.
    assert_eq!(fill(&together, &rows(&[6, 5])), ["a 1 2 3 4", "5 6", "b 7 8 9 10", "11"]);
}

/// What moves keeps the values it had, and the texts still waiting for theirs get them there.
#[test]
fn what_moves_is_not_worked_out_again() {
    let group = r#"<group name="g" keepTogether="true"><groupExpression><![CDATA[$F{g}]]></groupExpression><groupHeader><band height="20">
        <textField evaluationTime="Group" evaluationGroup="g"><reportElement x="0" y="0" width="150" height="20"/><textFieldExpression><![CDATA[$F{g} + $V{g_COUNT} + "/" + $V{sum}]]></textFieldExpression></textField>
        </band></groupHeader></group>"#;
    let footer = format!("<pageFooter>{}</pageFooter>", text(20, r#""sum " + $V{sum} + " to " + $F{n}"#));
    let printed = fill(&report("", group, &footer), &rows(&[1, 3]));
    // The page that ends had counted row 2; the next one counts from row 3 on.
    assert_eq!(printed, ["a1/1 1 sum 3 to 2", "b3/7 2 3 4 sum 7 to 4"]);
}

#[test]
fn a_group_starts_with_some_of_its_rows() {
    let least = |n: u32| report("", &group(&format!(r#"minDetailsToStartFromTop="{n}""#), "$F{g}", ""), "");
    let data = rows(&[2, 4]);
    assert_eq!(fill(&least(1), &data), ["a 1 2 b 3", "4 5 6"].map(String::from));
    assert_eq!(fill(&least(2), &data), ["a 1 2", "b 3 4 5 6"].map(String::from));
}

#[test]
fn a_footer_does_not_go_alone_to_the_next_page() {
    let footer = |attributes: &str| report("", &group(attributes, "", r#""end of " + $F{g}"#), "");
    let data = rows(&[5, 1]);
    assert_eq!(fill(&footer(""), &data), ["1 2 3 4 5", "end of a 6 end of b"]);
    assert_eq!(fill(&footer(r#"preventOrphanFooter="true""#), &data), ["1 2 3 4", "5 end of a 6 end of b"]);
}

#[test]
fn a_footer_at_the_bottom_of_the_page() {
    let y = |template: &str, data: &Value| -> Vec<(usize, i32, String)> {
        let mut renderer = Renderer::new();
        let report = renderer.parse(template).unwrap();
        let records = ferroreport::data::records_from_json(&report, data).unwrap();
        let doc = renderer.fill(&report, &records, Default::default()).unwrap();
        let mut out = Vec::new();
        for (p, page) in doc.pages.iter().enumerate() {
            let mut all = Vec::new();
            lines(&page.items, &mut all);
            out.extend(all.into_iter().filter(|l| l.2.starts_with("end")).map(|l| (p + 1, (l.0 as i32 - 10) / 20 * 20, l.2)));
        }
        out
    };
    let at = |position: &str| report("", &group(&format!(r#"footerPosition="{position}""#), "", r#""end " + $F{g}"#), "");
    let data = rows(&[1, 2]);
    let end = |p: usize, y: i32, g: &str| (p, y, format!("end {g}"));
    assert_eq!(y(&at("Normal"), &data), [end(1, 20, "a"), end(1, 80, "b")]);
    for position in ["StackAtBottom", "ForceAtBottom"] {
        assert_eq!(y(&at(position), &data), [end(1, 80, "a"), end(2, 80, "b")], "{position}");
    }
    // Ignoring pagination there is no bottom to go to.
    let mut renderer = Renderer::new();
    let one = renderer
        .render_document_json(&at("ForceAtBottom"), &data, &json!({ "IS_IGNORE_PAGINATION": true }), ferroreport::Format::Pdf)
        .unwrap();
    assert_eq!(one.pages, 1);
    assert!(one.bytes.len() < 60_000);
}

#[test]
fn page_numbers_start_again_with_the_group() {
    let header = format!("<pageHeader>{}</pageHeader>", text(20, r#""page " + $V{PAGE_NUMBER}"#));
    let template = report("", &group(r#"isResetPageNumber="true""#, "$F{g}", ""), &header);
    assert_eq!(fill(&template, &rows(&[4, 1, 1])), ["page 1 a 1 2 3", "page 2 4", "page 1 b 5", "page 1 c 6"]);
}

/// A group that starts a page, right under the header of one that has just started it, is there
/// already.
#[test]
fn a_group_inside_one_that_starts_a_page_does_not_start_another() {
    let inner = group(r#"isStartNewPage="true""#, "$F{g}", "").replace(r#"name="g""#, r#"name="inner""#);
    let outer = group(r#"isStartNewPage="true""#, r#""outer " + $F{g}"#, "");
    assert_eq!(fill(&report("", &format!("{outer}{inner}"), ""), &rows(&[1, 1])), ["outer a a 1", "outer b b 2"]);
}

#[test]
fn columns_have_the_header_again_and_what_moves() {
    let columns = r#"columnCount="2""#;
    let data = rows(&[2, 4]);
    let again = report(columns, &group(r#"isReprintHeaderOnEachColumn="true""#, "$F{g}", ""), "");
    assert_eq!(fill(&again, &data), ["a 1 2 b 3 b 4 5 6"]);
    let together = report(columns, &group(r#"keepTogether="true" isReprintHeaderOnEachColumn="true""#, "$F{g}", ""), "");
    assert_eq!(fill(&together, &data), ["a 1 2 b 3 4 5 6"]);
}

/// The pages of the last fixture whose places say the most: a subreport's group moves to the
/// report's next page, and its footers go to the bottom of it.
#[test]
fn subreports_and_tables_follow_the_same_rules() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/121-group-rules-in-parts");
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
    let mut renderer = Renderer::new().resource_dir(&dir);
    let report = renderer.parse(&read("report.jrxml")).unwrap();
    let data: Value = serde_json::from_str(&read("data.json")).unwrap();
    let records = ferroreport::data::records_from_json(&report, &data).unwrap();
    let doc = renderer.fill(&report, &records, Default::default()).unwrap();
    let printed = pages(&doc);
    assert!(printed[1].starts_with("North Order 103"), "{}", printed[1]);
    assert!(printed[6].starts_with("Item North Order 103"), "{}", printed[6]);
    // North starts the table's pages, East the next one: the group starts a page of its own.
    assert!(printed[7].starts_with("Item East Order 104"), "{}", printed[7]);
    assert_eq!(printed[9].split(' ').filter(|w| *w == "rows").count(), 1, "{}", printed[9]);
}
