//! `<sortField>`, `<filterExpression>` and `REPORT_MAX_COUNT`: the rows a dataset gives, and in
//! what order (JasperReports' `DatasetSortUtil` and `JRFillDataset.next`). Fixture 120 has them
//! compared with JasperReports.
//!
//! @author Cristian Encarnacion

use ferroreport::{Format, Renderer};
use serde_json::{json, Value};

/// A report that prints `print` for each row, with `dataset` among its declarations.
fn template(dataset: &str, print: &str) -> String {
    format!(
        r#"<jasperReport name="r" pageWidth="400" pageHeight="800" columnWidth="360">
	<parameter name="LEAST" class="java.lang.Integer"/>
	<field name="city" class="java.lang.String"/><field name="n" class="java.lang.Integer"/>
	<field name="on" class="java.lang.Boolean"/><field name="day" class="java.util.Date"/>
	{dataset}
	<detail><band height="20"><textField isBlankWhenNull="true"><reportElement x="0" y="0" width="300" height="16"/>
		<textFieldExpression><![CDATA[{print}]]></textFieldExpression></textField></band></detail>
</jasperReport>"#
    )
}

fn rows() -> Value {
    json!([
        { "city": "Oviedo", "n": 3, "on": true, "day": "2026-01-03" },
        { "city": "Ñuñoa", "n": 1, "on": null, "day": "2026-01-01" },
        { "city": "avila", "n": 4, "on": false, "day": null },
        { "city": null, "n": 5, "on": true, "day": "2026-01-05" },
        { "city": "Ávila", "n": 9, "on": false, "day": "2026-01-02" },
        { "city": "Nerja", "n": 2, "on": true, "day": "2026-01-04" },
        { "city": "Oviedo", "n": 6, "on": false, "day": "2026-01-03" }
    ])
}

fn lines_of(template: &str, params: Value) -> Vec<String> {
    let csv = Renderer::new().render_json_as(template, &rows(), &params, Format::Csv).unwrap();
    String::from_utf8(csv).unwrap().lines().map(str::to_string).collect()
}

fn numbers(dataset: &str, params: Value) -> String {
    lines_of(&template(dataset, r#"$F{n} + "/" + $V{REPORT_COUNT}"#), params)
        .iter()
        .map(|l| l.split('/').next().unwrap())
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn rows_come_in_the_order_of_the_sort_fields() {
    assert_eq!(numbers("", json!({})), "3 1 4 5 9 2 6");
    assert_eq!(numbers(r#"<sortField name="n"/>"#, json!({})), "1 2 3 4 5 6 9");
    assert_eq!(numbers(r#"<sortField name="n" order="Descending"/>"#, json!({})), "9 6 5 4 3 2 1");
    // Nothing first, then the texts as in a dictionary; rows alike as they came.
    let city = r#"<sortField name="city" order="Ascending"/>"#;
    assert_eq!(numbers(city, json!({ "REPORT_LOCALE": "es-ES" })), "5 4 9 2 1 3 6");
    assert_eq!(numbers(city, json!({ "REPORT_LOCALE": "en-US" })), "5 4 9 2 1 3 6");
    let last = r#"<sortField name="city" order="Descending" type="Field"/>"#;
    assert_eq!(numbers(last, json!({})), "3 6 1 2 9 4 5");
    // Several, the first that differs deciding.
    assert_eq!(numbers(r#"<sortField name="on" order="Descending"/><sortField name="day"/>"#, json!({})), "3 2 5 4 9 6 1");
}

#[test]
fn a_variable_sorts_by_what_it_was_over_the_rows_as_they_came() {
    let upside_down = r#"<sortField name="REPORT_COUNT" order="Descending" type="Variable"/>"#;
    let printed = lines_of(&template(upside_down, r#"$F{n} + "/" + $V{REPORT_COUNT}"#), json!({}));
    // It starts again for the report itself.
    assert_eq!(printed, ["6/1", "2/2", "9/3", "5/4", "4/5", "1/6", "3/7"]);
    let running = r#"<sortField name="far" type="Variable"/>
        <variable name="far" class="java.lang.Integer"><variableExpression><![CDATA[Math.abs($F{n} - 5)]]></variableExpression></variable>"#;
    assert_eq!(numbers(running, json!({})), "5 4 6 3 2 1 9");
}

/// The filter reads the variables as they will be with the row, and leaves its rows out of
/// them; the maximum counts the rows it takes, after they are sorted.
#[test]
fn the_filter_and_the_maximum_come_after_the_order() {
    let filter = |e: &str| format!("<filterExpression><![CDATA[{e}]]></filterExpression>");
    assert_eq!(numbers(&filter("$F{n} >= $P{LEAST}"), json!({ "LEAST": 4 })), "4 5 9 6");
    let sum = r#"<variable name="sum" class="java.lang.Integer" calculation="Sum"><variableExpression><![CDATA[$F{n}]]></variableExpression></variable>"#;
    let within = format!("{sum}{}", filter("$V{sum} <= 12"));
    let printed = lines_of(&template(&within, r#"$F{n} + " " + $V{sum} + " " + $V{REPORT_COUNT}"#), json!({}));
    assert_eq!(printed, ["3 3 1", "1 4 2", "4 8 3", "2 10 4"]);
    let best = format!(r#"<sortField name="n" order="Descending"/>{}"#, filter("$F{on} != null && !$F{on}"));
    assert_eq!(numbers(&best, json!({})), "9 6 4");
    assert_eq!(numbers(&best, json!({ "REPORT_MAX_COUNT": 2 })), "9 6");
    assert_eq!(numbers("", json!({ "REPORT_MAX_COUNT": 3 })), "3 1 4");
    // No rows left: the report has none.
    assert_eq!(numbers(&filter("$F{n} > 100"), json!({})), "");
    assert_eq!(numbers(&filter("null"), json!({})), "");
}

#[test]
fn sort_fields_given_as_a_parameter_come_after_the_templates() {
    let given = json!({ "SORT_FIELDS": [{ "name": "n", "order": "Descending" }] });
    assert_eq!(numbers("", given.clone()), "9 6 5 4 3 2 1");
    assert_eq!(numbers(r#"<sortField name="city"/>"#, given), "5 4 9 2 1 6 3");
    let variable = json!({ "SORT_FIELDS": [{ "name": "REPORT_COUNT", "order": "Descending", "type": "Variable" }] });
    assert_eq!(numbers("", variable), "6 2 9 5 4 1 3");
    let error = Renderer::new().render_json_as(&template("", "$F{n}"), &rows(), &json!({ "SORT_FIELDS": 3 }), Format::Csv);
    assert!(error.unwrap_err().to_string().contains("SORT_FIELDS"));
}

#[test]
fn a_sort_field_that_is_not_there_is_an_error() {
    for (sort, what) in
        [(r#"<sortField name="nope"/>"#, "field `nope`"), (r#"<sortField name="n" type="Variable"/>"#, "variable `n`")]
    {
        let error = Renderer::new().render_json_as(&template(sort, "$F{n}"), &rows(), &json!({}), Format::Csv).unwrap_err();
        assert!(error.to_string().contains(what), "{error}");
    }
}

/// Rows that arrive one at a time are kept to be sorted, and count once toward the row limit.
#[test]
fn streamed_rows_are_sorted_too() {
    let source = template(r#"<sortField name="n"/>"#, "$F{n}");
    let stream = |max: usize| {
        let mut renderer = Renderer::new().max_rows(Some(max));
        let report = renderer.parse(&source).unwrap();
        let text = rows().to_string();
        let mut out = Vec::new();
        let mut open = || Ok(Box::new(ferroreport::data::JsonRows::new(&report, text.as_bytes())) as ferroreport::fill::RowIter);
        renderer
            .render_rows_to(&report, &mut open, Default::default(), Format::Csv, &mut out)
            .map(|_| String::from_utf8(out).unwrap())
    };
    assert_eq!(stream(7).unwrap().split_whitespace().collect::<Vec<_>>(), ["1", "2", "3", "4", "5", "6", "9"]);
    assert!(stream(6).is_err());
}

/// The template's order and filter stay when it is written another way: JRXML 7, `.ferro`.
#[test]
fn they_survive_a_conversion() {
    let dataset = r#"<sortField name="city" order="Descending"/><sortField name="REPORT_COUNT" order="Descending" type="Variable"/>
        <filterExpression><![CDATA[$F{n} != 9]]></filterExpression>"#;
    let v6 = template(dataset, "$F{n}");
    let v7 = ferroreport::convert::jrxml_to_v7(&v6).unwrap();
    let ferro = ferroreport::template::from_jrxml(&v6).unwrap();
    assert!(
        ferro.contains("sortField city order=\"Descending\"") || ferro.contains("sortField city order=Descending"),
        "{ferro}"
    );
    let back = ferroreport::template::to_jrxml(&ferro).unwrap();
    for source in [&v6, &v7, &ferro, &back] {
        assert_eq!(lines_of(source, json!({})), ["6", "3", "1", "2", "4", "5"], "{source}");
    }
}

/// The settings are not parameters of the report.
#[test]
fn nothing_shows_among_the_parameters() {
    let report =
        ferroreport::parse(&template(r#"<sortField name="n"/><filterExpression>true</filterExpression>"#, "$F{n}")).unwrap();
    assert_eq!(report.input_parameter_names().collect::<Vec<_>>(), ["LEAST"]);
}

/// In `.ferro`, a list sorts its own rows, by a field it need not declare.
#[test]
fn a_list_in_a_ferro_template_sorts_its_rows() {
    let source = |field: &str, filter: &str| {
        format!(
            "report r\n  field lines List\n  detail 40\n    each : {{lines}}\n{field}      sortField n order=Descending\n{filter}      row height=14\n        text : {{n}}\n"
        )
    };
    let rows = json!([{ "lines": [{ "n": 1 }, { "n": 3 }, { "n": 2 }] }]);
    let printed = |source: &str| {
        let csv = Renderer::new().render_json_as(source, &rows, &json!({}), Format::Csv).unwrap();
        String::from_utf8(csv).unwrap().split_whitespace().collect::<Vec<_>>().join(" ")
    };
    assert_eq!(printed(&source("", "")), "3 2 1");
    assert_eq!(printed(&source("      field n Integer\n", "      filterExpression : {n} > 1\n")), "3 2");
}
