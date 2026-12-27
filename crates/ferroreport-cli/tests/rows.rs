//! Rows from standard input, files and databases, through the command line.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const TEMPLATE: &str = r#"<jasperReport name="rows" pageWidth="300" pageHeight="200" columnWidth="300" leftMargin="0" rightMargin="0" topMargin="0" bottomMargin="0" whenNoDataType="NoDataSection">
  <parameter name="KEY" class="java.math.BigDecimal"/>
  <queryString><![CDATA[SELECT id, code FROM t WHERE id = $P{KEY}]]></queryString>
  <field name="id" class="java.lang.Long"/>
  <field name="code" class="java.math.BigInteger"/>
  <detail><band height="20">
    <textField><reportElement x="0" y="0" width="300" height="20"/><textFieldExpression><![CDATA[$F{id} + " " + $F{code}]]></textFieldExpression></textField>
  </band></detail>
  <noData><band height="20"><staticText><reportElement x="0" y="0" width="300" height="20"/><text>nothing sold</text></staticText></band></noData>
</jasperReport>"#;

/// Runs `render <template> <args>` with `input` on its standard input; its standard output.
fn render(template: &Path, args: &[&str], input: &str) -> Vec<u8> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ferroreport"))
        .arg("render")
        .arg(template)
        .args(["-q", "-o", "-"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

/// What a program that writes one row per line writes when it has none.
#[test]
fn an_empty_input_is_no_rows() {
    let dir = std::env::temp_dir().join(format!("ferroreport-no-rows-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (template, rows) = (dir.join("report.jrxml"), dir.join("rows.jsonl"));
    std::fs::write(&template, TEMPLATE).unwrap();
    std::fs::write(&rows, "").unwrap();
    for (args, input) in [(["-d", "-"], ""), (["-d", "-"], "\n"), (["-d", "-"], "[]"), (["-d", rows.to_str().unwrap()], "")] {
        assert_eq!(render(&template, &[args[0], args[1], "-f", "csv"], input), b"nothing sold\n", "{args:?} {input:?}");
        // A workbook reads its rows twice.
        assert!(render(&template, &[args[0], args[1], "-f", "xlsx"], input).starts_with(b"PK"));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A whole number of 17 digits reaches the query, and comes back, with all of them.
#[cfg(feature = "db")]
#[test]
fn a_query_keeps_every_digit() {
    let dir = std::env::temp_dir().join(format!("ferroreport-digits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (template, params, db) = (dir.join("report.jrxml"), dir.join("params.json"), dir.join("t.sqlite"));
    std::fs::write(&template, TEMPLATE).unwrap();
    std::fs::write(&params, r#"{"KEY": 9007199254740993}"#).unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE t (id INTEGER, code TEXT);
         INSERT INTO t VALUES (9007199254740992, '1'), (9007199254740993, '18446744073709551617');",
    )
    .unwrap();
    drop(conn);
    let url = format!("sqlite:{}", db.display());
    let csv = render(&template, &["--db", &url, "-p", params.to_str().unwrap(), "-f", "csv"], "");
    assert_eq!(String::from_utf8(csv).unwrap(), "9007199254740993 18446744073709551617\n");
    std::fs::remove_dir_all(dir).unwrap();
}
