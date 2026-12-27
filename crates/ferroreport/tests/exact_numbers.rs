//! Numbers of more digits than a double holds, and dates and times as Java writes them, through
//! a whole report: fields, parameters, arithmetic, comparisons, groups and variables. The texts
//! expected are JasperReports 6.20.6's (its CSV of the same fixtures is the same).

use ferroreport::{data::JsonRows, Format, Renderer};

fn csv(fixture: &str) -> String {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures").join(fixture);
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    let mut renderer = Renderer::new();
    let report = renderer.parse(&read("report.jrxml").unwrap()).unwrap();
    let params = serde_json::from_str(&read("params.json").unwrap_or("{}".into())).unwrap();
    let params = ferroreport::params_from_json(&report, &params).unwrap();
    let data = read("data.json").unwrap();
    let mut out = Vec::new();
    renderer.render_to(&report, Box::new(JsonRows::new(&report, data.as_bytes())), params, Format::Csv, &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

fn assert_lines(csv: &str, expected: &[&str]) {
    for line in expected {
        assert!(csv.lines().any(|l| l == *line), "`{line}` is not in\n{csv}");
    }
}

#[test]
fn numbers_keep_every_digit() {
    assert_lines(
        &csv("115-exact-numbers"),
        &[
            r#""First 9007199254740993, step 9007199254740993, rate 1.0001",,,,,"#,
            r#"9007199254740993,"9,007,199,254,740,993",9223372036854775808,,0.123456789012,2147483647"#,
            r#"9007199254740994,first,"9,232,379,236,109,516,801",,0.123456789,32767"#,
            // Two ids that are the same double are two groups; two rows with one id, one.
            "Group 9007199254740992: 9007199254740992,,,,,",
            "Group 9007199254740993: 18014398509481986,,,,,",
            // Too large for an Integer, a Short and a Byte.
            r#"9007199254740993,"9,007,199,254,740,993",18446744073709551615,,9007199254740993,-1294967296"#,
            r#"9007199254740994,first,"18,455,751,272,964,292,608",,"9,007,199,254,740,993.00",-25536"#,
            r#""Sum 1252582288632938772, average 250516457726587754",,,"From -9007199254740995 to 1234567890123456789, 4 different",,"#,
            r#"Total 9007199254741061.523456789012,,,"9,007,199,254,741,061.523",,"#,
            r#"Mean 1801439850948212.304691357802,,,"123,456,789,012,345,678,901,234,567",,"#,
        ],
    );
}

#[test]
fn dates_and_times_as_java_writes_them() {
    assert_lines(
        &csv("116-iso-dates-and-times"),
        &[
            "\"java.time, zero seconds\",05/03/2026 10:30:00,2026-03-05 10:30:00,10:30:00,10:30 AM,\"1/1/70, 10:30\u{202f}AM\"",
            "ZonedDateTime,31/12/2026 18:05:00,2026-12-31 18:05:00,18:05:00,6:05 PM,\"1/1/70, 6:05\u{202f}PM\"",
            "Nothing,null,null,null,null,null",
            ",,,18:05,,",
        ],
    );
}
