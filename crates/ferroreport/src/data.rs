//! Data sources: rows of named values converted to the classes the template declares.

use crate::error::{Error, Result};
use crate::model::Report;
use crate::value::{JavaType, Value};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use rust_decimal::Decimal;
use std::collections::HashMap;

/// One row of the data source.
pub type Record = HashMap<String, Value>;

/// Key under which a record keeps its source JSON object (for `subDataSource`).
pub const ROW_KEY: &str = "\u{0}row";

/// Converts a JSON value to `ty`.
pub fn json_to_value(v: &serde_json::Value, ty: JavaType) -> Result<Value> {
    use serde_json::Value as J;
    if v.is_null() {
        return Ok(Value::Null);
    }
    let bad = || Error::Data(format!("cannot convert {v} to {ty:?}"));
    let num_str = |v: &J| -> Option<String> {
        match v {
            J::Number(n) => Some(n.to_string()),
            J::String(s) => Some(s.trim().to_string()),
            _ => None,
        }
    };
    Ok(match ty {
        JavaType::String => Value::str(match v {
            J::String(s) => s.clone(),
            other => other.to_string(),
        }),
        JavaType::Integer | JavaType::Short | JavaType::Byte | JavaType::Long | JavaType::BigInteger => match v {
            J::Number(n) => whole_number(n, ty).ok_or_else(bad)?,
            J::String(s) => whole_text(s, ty).ok_or_else(bad)??,
            _ => return Err(bad()),
        },
        JavaType::Double | JavaType::Number => Value::Double(
            match v {
                J::Number(n) => n.as_f64(),
                _ => num_str(v).and_then(|s| s.parse().ok()),
            }
            .ok_or_else(bad)?,
        ),
        JavaType::Float => Value::Float(num_str(v).and_then(|s| s.parse().ok()).ok_or_else(bad)?),
        JavaType::BigDecimal => Value::Decimal(match v {
            J::Number(n) => match (n.as_i64(), n.as_u64()) {
                (Some(i), _) => i.into(),
                (_, Some(u)) => u.into(),
                _ => decimal_from_text(&n.to_string()).ok_or_else(bad)?,
            },
            _ => num_str(v).and_then(|s| decimal_from_text(&s)).ok_or_else(bad)?,
        }),
        JavaType::Boolean => Value::Bool(match v {
            J::Bool(b) => *b,
            J::String(s) => s.eq_ignore_ascii_case("true"),
            J::Number(n) => n.as_f64() != Some(0.0),
            _ => return Err(bad()),
        }),
        JavaType::Date | JavaType::Timestamp | JavaType::SqlDate | JavaType::Time => match v {
            // `java.sql.Time` is a time on the first day of 1970.
            J::String(s) if ty == JavaType::Time => Value::Date(
                parse_time(s).map(|t| NaiveDate::default().and_time(t)).or_else(|| parse_datetime(s)).ok_or_else(bad)?,
            ),
            J::String(s) => Value::Date(parse_datetime(s).ok_or_else(bad)?),
            J::Number(n) => {
                // Milliseconds since 1970: an instant, on the report's clock.
                let utc = chrono::DateTime::from_timestamp_millis(n.as_i64().ok_or_else(bad)?).ok_or_else(bad)?.naive_utc();
                Value::Date(crate::format::zone::current().local(utc))
            }
            _ => return Err(bad()),
        },
        JavaType::Bytes => match v {
            J::String(s) => {
                let b64 = match s.strip_prefix("data:") {
                    Some(rest) => rest.split_once(";base64,").map(|(_, b)| b).unwrap_or(rest),
                    None => s.as_str(),
                };
                Value::Bytes(crate::image::decode_base64(b64)?.into())
            }
            _ => return Err(bad()),
        },
        JavaType::List => Value::Json(std::sync::Arc::new(v.clone())),
        // `"MONTH-1"`, `"2026-03-05"`: what DATERANGE() takes.
        JavaType::DateRange => match v {
            J::String(s) => {
                crate::expr::functions::date_range_from_text(s, chrono::Utc::now().naive_utc(), &crate::format::locale::EN_US)?
            }
            _ => return Err(bad()),
        },
        JavaType::Object => match v {
            J::String(s) => Value::str(s.clone()),
            J::Bool(b) => Value::Bool(*b),
            J::Number(n) => match (n.as_i64(), n.as_u64()) {
                (Some(i), _) => Value::Long(i),
                (_, Some(u)) => Value::Decimal(u.into()),
                _ => Value::Double(n.as_f64().unwrap_or(0.0)),
            },
            other => Value::Json(std::sync::Arc::new(other.clone())),
        },
    })
}

/// A JSON number as a whole number of the class `ty`, narrowed as JasperReports narrows it
/// (`Number.intValue()`, `longValue()`...): a fraction is dropped, and what does not fit keeps
/// its low bits, or the nearest limit when it was written with a fraction or an exponent.
fn whole_number(n: &serde_json::Number, ty: JavaType) -> Option<Value> {
    if let Some(i) = n.as_i64() {
        return Some(ty.coerce(Value::Long(i)));
    }
    if let Some(u) = n.as_u64() {
        return Some(match ty {
            JavaType::BigInteger => Value::Decimal(u.into()),
            _ => ty.coerce(Value::Long(u as i64)),
        });
    }
    let f = n.as_f64()?;
    match ty {
        JavaType::BigInteger if f.abs() >= i64::MAX as f64 => {
            decimal_from_text(&n.to_string()).map(|d| Value::Decimal(d.trunc()))
        }
        _ => Some(ty.coerce(Value::Double(f))),
    }
}

/// A text as a whole number of the class `ty`, every digit kept: `None` when it is not a
/// number, an error when it does not fit the class. A fraction is dropped.
fn whole_text(text: &str, ty: JavaType) -> Option<Result<Value>> {
    let text = text.trim();
    let n: i128 = match text.parse::<i64>() {
        Ok(n) => n.into(),
        Err(_) => {
            // More digits than a long, a fraction or an exponent.
            if !text.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E')) {
                return None;
            }
            let digits = text.parse::<i128>().ok().or_else(|| decimal_from_text(text).map(|d| d.trunc().mantissa()));
            match digits {
                Some(n) => n,
                // A number, but far too large.
                None => text.parse::<f64>().ok().map(|f| if f < 0.0 { i128::MIN } else { i128::MAX })?,
            }
        }
    };
    let fits = |low: i64, high: i64| n >= low.into() && n <= high.into();
    let value = match ty {
        JavaType::Byte if fits(i8::MIN.into(), i8::MAX.into()) => Some(Value::Int(n as i32)),
        JavaType::Short if fits(i16::MIN.into(), i16::MAX.into()) => Some(Value::Int(n as i32)),
        JavaType::Integer if fits(i32::MIN.into(), i32::MAX.into()) => Some(Value::Int(n as i32)),
        JavaType::Long if fits(i64::MIN, i64::MAX) => Some(Value::Long(n as i64)),
        JavaType::BigInteger => Value::from_big_int(n),
        _ => None,
    };
    Some(value.ok_or_else(|| Error::Data(format!("{text} is too large for {ty:?}"))))
}

/// Text as a BigDecimal, with every digit and its scale (`185.00`, `1.5E+3`). A `Decimal` holds
/// 28 digits: a fraction longer than that is rounded, and a whole part longer than that is
/// `None`, as is text that is not a number.
fn decimal_from_text(text: &str) -> Option<Decimal> {
    if let Some(d) = Decimal::from_str_exact(text).ok().or_else(|| Decimal::from_scientific(text).ok()) {
        return Some(d);
    }
    let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let (negative, mantissa) = match mantissa.as_bytes().first()? {
        b'-' => (true, &mantissa[1..]),
        b'+' => (false, &mantissa[1..]),
        _ => (false, mantissa),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.len() + fraction.len() == 0 || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let exponent: i32 = exponent.parse().ok()?;
    let digits = [whole, fraction].concat();
    let zeros = digits.len() - digits.trim_start_matches('0').len();
    if zeros == digits.len() {
        return Some(Decimal::ZERO);
    }
    // The value is 0.digits * 10^point.
    let digits = &digits[zeros..];
    let point = i64::try_from(whole.len()).ok()? - i64::try_from(zeros).ok()? + i64::from(exponent);
    let plain = match point {
        ..=-29 => return Some(Decimal::ZERO),
        -28..=0 => format!("0.{}{digits}", "0".repeat(point.unsigned_abs() as usize)),
        1..=29 if (point as usize) < digits.len() => format!("{}.{}", &digits[..point as usize], &digits[point as usize..]),
        1..=29 => format!("{digits:0<width$}", width = point as usize),
        _ => return None,
    };
    let mut d: Decimal = plain.parse().ok()?;
    d.set_sign_negative(negative);
    Some(d)
}

/// Parses the dates and date-times of ISO 8601 as Java and .NET write them: `2026-01-15`,
/// `2026-01-15T10:30`, `2026-01-15T10:30:00`, `2026-01-15 10:30:00.0`, with up to nine digits
/// of fraction or more, `Z` or an offset (`-04:00`, `-0400`) and the name of a zone after it
/// (`[America/Santo_Domingo]`). The date and time are kept as they are written.
pub fn parse_datetime(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    if let Some(dt) = iso_datetime(s) {
        return Some(dt);
    }
    // What else has always been accepted (`2026-1-5`).
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        if !s.ends_with('Z') {
            return Some(dt.naive_local());
        }
    }
    let s = s.trim_end_matches('Z');
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M"] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(dt);
        }
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().and_then(|d| d.and_hms_opt(0, 0, 0))
}

/// Parses a time as Java and .NET write it: `10:30`, `10:30:00`, `10:30:00.123`, with `Z` or an
/// offset or without.
fn parse_time(s: &str) -> Option<NaiveTime> {
    let (time, rest) = iso_time(s.trim().as_bytes())?;
    is_zone(rest).then_some(time)
}

fn iso_datetime(s: &str) -> Option<NaiveDateTime> {
    let b = s.as_bytes();
    let (year, month, day) = match b {
        [_, _, _, _, b'-', _, _, b'-', _, _, ..] => (digits(&b[..4])?, digits(&b[5..7])?, digits(&b[8..10])?),
        _ => return None,
    };
    let date = NaiveDate::from_ymd_opt(year as i32, month, day)?;
    match &b[10..] {
        [b'T' | b't' | b' ', time @ ..] => {
            let (time, rest) = iso_time(time)?;
            is_zone(rest).then(|| date.and_time(time))
        }
        rest => is_zone(rest).then(|| date.and_time(NaiveTime::MIN)),
    }
}

/// `HH:mm`, `HH:mm:ss` or `HH:mm:ss.fraction` at the start of `b`, and what follows it.
fn iso_time(b: &[u8]) -> Option<(NaiveTime, &[u8])> {
    let [h1, h2, b':', m1, m2, rest @ ..] = b else { return None };
    let (hour, minute) = (digits(&[*h1, *h2])?, digits(&[*m1, *m2])?);
    let (mut second, mut nanos, mut rest) = (0, 0, rest);
    if let [b':', s1, s2, after @ ..] = rest {
        (second, rest) = (digits(&[*s1, *s2])?, after);
        if let [b'.', fraction @ ..] = after {
            let n = fraction.iter().take_while(|c| c.is_ascii_digit()).count();
            if n == 0 {
                return None;
            }
            nanos = digits(&fraction[..n.min(9)])? * 10u32.pow(9 - n.min(9) as u32);
            rest = &fraction[n..];
        }
    }
    Some((NaiveTime::from_hms_nano_opt(hour, minute, second, nanos)?, rest))
}

/// Whether `b` is what may follow a time: nothing, `Z`, or an offset (`-04:00`, `-0400`,
/// `-04`), with or without the name of its zone (`[Europe/Madrid]`).
fn is_zone(b: &[u8]) -> bool {
    let (offset, name) = b.split_at(b.iter().position(|c| *c == b'[').unwrap_or(b.len()));
    let within = |b: &[u8], limit: u32| digits(b).is_some_and(|n| n < limit);
    let offset_ok = match offset {
        [] => name.is_empty(),
        [b'Z' | b'z'] => true,
        [b'+' | b'-', of @ ..] => match of {
            [_, _] => within(of, 24),
            [h @ .., _, _] if h.len() == 2 => within(h, 24) && within(&of[2..], 60),
            [_, _, b':', m1, m2] => within(&of[..2], 24) && within(&[*m1, *m2], 60),
            [_, _, b':', m1, m2, b':', s1, s2] => within(&of[..2], 24) && within(&[*m1, *m2], 60) && within(&[*s1, *s2], 60),
            _ => false,
        },
        _ => false,
    };
    offset_ok && (name.is_empty() || (name.len() > 2 && name.ends_with(b"]")))
}

/// Up to nine ASCII digits as a number.
fn digits(b: &[u8]) -> Option<u32> {
    b.iter().try_fold(0u32, |n, c| c.is_ascii_digit().then(|| n * 10 + u32::from(c - b'0')))
}

/// Builds one record from a JSON object, typed according to `fields`.
pub(crate) fn record_from_json(
    fields: &[crate::model::Field],
    keep_row: bool,
    i: usize,
    row: &serde_json::Value,
) -> Result<Record> {
    let obj = row.as_object().ok_or_else(|| Error::Data(format!("row {i} is not an object")))?;
    let mut rec = Record::with_capacity(fields.len() + keep_row as usize);
    if keep_row {
        rec.insert(ROW_KEY.to_string(), Value::Json(std::sync::Arc::new(row.clone())));
    }
    for field in fields {
        let v = obj.get(&field.name).or_else(|| lookup_path(row, &field.name));
        let value = match v {
            Some(v) => json_to_value(v, field.class).map_err(|e| Error::Data(format!("row {i}, field `{}`: {e}", field.name)))?,
            None => Value::Null,
        };
        rec.insert(field.name.clone(), value);
    }
    Ok(rec)
}

/// Builds records from a JSON array of objects, typed according to the report's fields.
/// Keys may be dotted paths (`customer.name`) into nested objects.
pub fn records_from_json(report: &Report, json: &serde_json::Value) -> Result<Vec<Record>> {
    let rows = match json {
        serde_json::Value::Array(rows) => rows,
        _ => return Err(Error::Data("expected a JSON array of objects".into())),
    };
    rows.iter().enumerate().map(|(i, row)| record_from_json(&report.fields, report.uses_data_source, i, row)).collect()
}

/// Rows read one at a time from JSON text, so a large data file is never in memory whole.
/// The text is an array of objects (`[{...}, {...}]`) or one object after another
/// (JSON Lines).
pub struct JsonRows<R: std::io::Read> {
    reader: R,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
    shape: Shape,
    /// In an array: a value was read, so a comma or the closing bracket comes next.
    after_value: bool,
    index: usize,
    fields: Vec<crate::model::Field>,
    keep_row: bool,
    done: bool,
    /// No text at all means no rows, instead of an error.
    empty_ok: bool,
    /// Largest a single row may be, in bytes of JSON.
    max_row: usize,
}

/// Largest a single row may be by default (256 MiB of JSON): enough for rows that carry
/// pictures, and a stop for data that is one endless value.
pub const MAX_ROW_BYTES: usize = 256 << 20;

#[derive(PartialEq)]
enum Shape {
    Unknown,
    Array,
    Lines,
}

impl<R: std::io::Read> JsonRows<R> {
    pub fn new(report: &Report, reader: R) -> JsonRows<R> {
        JsonRows {
            reader,
            buf: Vec::new(),
            pos: 0,
            eof: false,
            shape: Shape::Unknown,
            after_value: false,
            index: 0,
            fields: report.fields.clone(),
            keep_row: report.uses_data_source,
            done: false,
            empty_ok: false,
            max_row: MAX_ROW_BYTES,
        }
    }

    /// Stops with an error at a row larger than `bytes` of JSON, before reading more of it.
    pub fn max_row_bytes(mut self, bytes: usize) -> JsonRows<R> {
        self.max_row = bytes.max(1);
        self
    }

    /// Takes text with nothing in it as no rows. For rows that follow something else (the
    /// lines after the first one of a request): a report without data has none.
    pub fn allow_empty(mut self) -> JsonRows<R> {
        self.empty_ok = true;
        self
    }

    /// Drops what was consumed and reads more text.
    fn more(&mut self) -> Result<()> {
        self.buf.drain(..self.pos);
        self.pos = 0;
        // What is buffered now is one row not yet complete.
        if self.buf.len() > self.max_row {
            return Err(Error::Limit(format!("row {} is larger than {} MB of JSON", self.index + 1, self.max_row >> 20)));
        }
        // Grow by what is buffered (or 256 KiB), but never past one byte over the limit, so a
        // row too large is found before more memory than the limit is taken for it.
        let old = self.buf.len();
        let grow = old.max(256 * 1024).min(self.max_row + 1 - old);
        self.buf.reserve_exact(grow);
        self.buf.resize(old + grow, 0);
        let n = loop {
            match self.reader.read(&mut self.buf[old..]) {
                Ok(n) => break n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(Error::Data(format!("cannot read the data: {e}"))),
            }
        };
        self.buf.truncate(old + n);
        self.eof = n == 0;
        Ok(())
    }

    fn next_value(&mut self) -> Result<Option<serde_json::Value>> {
        loop {
            while self.pos < self.buf.len() && self.buf[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            if self.pos == self.buf.len() {
                if !self.eof {
                    self.more()?;
                    continue;
                }
                return match self.shape {
                    Shape::Array => Err(Error::Data("the JSON array of rows is not closed".into())),
                    Shape::Lines => Ok(None),
                    Shape::Unknown if self.empty_ok => Ok(None),
                    Shape::Unknown => Err(Error::Data("expected a JSON array of objects".into())),
                };
            }
            let b = self.buf[self.pos];
            match self.shape {
                Shape::Unknown => {
                    match b {
                        b'[' => {
                            self.shape = Shape::Array;
                            self.pos += 1;
                        }
                        b'{' => self.shape = Shape::Lines,
                        // A UTF-8 byte order mark.
                        0xEF if self.buf[self.pos..].starts_with(&[0xEF, 0xBB, 0xBF]) => self.pos += 3,
                        0xEF if self.buf.len() - self.pos < 3 && !self.eof => self.more()?,
                        _ => return Err(Error::Data("expected a JSON array of objects".into())),
                    }
                    continue;
                }
                Shape::Array if self.after_value => {
                    self.pos += 1;
                    match b {
                        b',' => self.after_value = false,
                        b']' => return Ok(None),
                        _ => return Err(Error::Data(format!("after row {}: expected `,` or `]`", self.index.saturating_sub(1)))),
                    }
                    continue;
                }
                Shape::Array if b == b']' => return Ok(None),
                _ => {}
            }
            let mut values = serde_json::Deserializer::from_slice(&self.buf[self.pos..]).into_iter::<serde_json::Value>();
            match values.next() {
                Some(Ok(mut v)) => {
                    let used = values.byte_offset();
                    // Anything but an object or array may continue in text not read yet.
                    if self.pos + used == self.buf.len() && !self.eof && !(v.is_object() || v.is_array()) {
                        self.more()?;
                        continue;
                    }
                    keep_long_numbers(&self.fields, &mut v, &self.buf[self.pos..self.pos + used]);
                    self.pos += used;
                    self.after_value = true;
                    return Ok(Some(v));
                }
                Some(Err(e)) if e.is_eof() && !self.eof => self.more()?,
                Some(Err(e)) => return Err(Error::Data(format!("row {}: {e}", self.index))),
                None => self.more()?,
            }
        }
    }
}

impl<R: std::io::Read> Iterator for JsonRows<R> {
    type Item = Result<Record>;

    fn next(&mut self) -> Option<Result<Record>> {
        if self.done {
            return None;
        }
        let row = match self.next_value() {
            Ok(Some(v)) => record_from_json(&self.fields, self.keep_row, self.index, &v),
            Ok(None) => {
                self.done = true;
                return None;
            }
            Err(e) => Err(e),
        };
        self.index += 1;
        self.done = row.is_err();
        Some(row)
    }
}

/// A whole number too long for 64 bits is read from JSON as a double, which keeps 17 of its
/// digits. For a field that can hold them all (BigInteger, BigDecimal, String), puts the digits
/// written in `text`, the JSON of the row, in its place, as a text.
fn keep_long_numbers(fields: &[crate::model::Field], row: &mut serde_json::Value, text: &[u8]) {
    for field in fields {
        if !matches!(field.class, JavaType::BigInteger | JavaType::BigDecimal | JavaType::String) {
            continue;
        }
        let name = field.name.as_str();
        // As `record_from_json` finds it: by its name, else by its path.
        let path: Vec<&str> = if row.get(name).is_some() { vec![name] } else { name.split('.').collect() };
        let Some(value) = path.iter().try_fold(&mut *row, |v, key| v.get_mut(*key)) else { continue };
        if !matches!(value, serde_json::Value::Number(n) if n.is_f64() && n.as_f64().is_some_and(|f| f.abs() >= i64::MAX as f64))
        {
            continue;
        }
        let written = path.iter().try_fold(text, |text, key| {
            let mut entries: HashMap<std::borrow::Cow<str>, &serde_json::value::RawValue> = serde_json::from_slice(text).ok()?;
            entries.remove(*key).map(|raw| raw.get().as_bytes())
        });
        if let Some(digits) = written.and_then(|w| std::str::from_utf8(w).ok()) {
            if digits.trim_start_matches('-').bytes().all(|b| b.is_ascii_digit()) {
                *value = digits.into();
            }
        }
    }
}

fn lookup_path<'a>(v: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    path.split('.').try_fold(v, |cur, key| cur.get(key))
}

#[cfg(test)]
mod stream_tests {
    use super::*;

    /// Hands out the text a few bytes at a time, like a slow socket.
    struct Drip<'a>(&'a [u8], usize);
    impl std::io::Read for Drip<'_> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = self.1.min(self.0.len()).min(out.len());
            out[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    fn report() -> Report {
        crate::parse(
            r#"<jasperReport name="t" pageWidth="200" pageHeight="200" columnWidth="200" leftMargin="0" rightMargin="0" topMargin="0" bottomMargin="0">
            <field name="id" class="java.lang.Integer"/><field name="name" class="java.lang.String"/></jasperReport>"#,
        )
        .unwrap()
    }

    fn show(records: Vec<Record>) -> Vec<String> {
        records.iter().map(|r| format!("{:?} {:?}", r["id"], r["name"])).collect()
    }

    fn read(text: &str, step: usize) -> Result<Vec<String>> {
        JsonRows::new(&report(), Drip(text.as_bytes(), step)).collect::<Result<Vec<Record>>>().map(show)
    }

    #[test]
    fn stops_at_a_row_larger_than_the_limit() {
        let big = format!("[{{\"id\": 1, \"name\": \"{}\"}}]", "x".repeat(3 << 20));
        let rows = JsonRows::new(&report(), Drip(big.as_bytes(), 64 << 10)).max_row_bytes(1 << 20);
        let e = rows.collect::<Result<Vec<Record>>>().unwrap_err();
        assert!(e.to_string().contains("row 1 is larger than 1 MB"), "{e}");
        // The buffer never holds more than the limit and one byte.
        let mut rows = JsonRows::new(&report(), Drip(big.as_bytes(), 64 << 10)).max_row_bytes(1 << 20);
        assert!(rows.next().unwrap().is_err());
        assert!(rows.buf.capacity() <= (1 << 20) + 1 + (256 << 10), "{}", rows.buf.capacity());
        // Exactly at the limit is allowed; one byte over is not.
        let row = format!("[{{\"id\": 1, \"name\": \"{}\"}}]", "x".repeat(1000));
        let size = row.len() - 2;
        let at = JsonRows::new(&report(), Drip(row.as_bytes(), 7)).max_row_bytes(size + 1);
        assert_eq!(at.count(), 1);
        let over = JsonRows::new(&report(), Drip(row.as_bytes(), 7)).max_row_bytes(size - 10);
        assert!(over.collect::<Result<Vec<Record>>>().is_err());
        // Under the limit, the same row is read.
        let rows = JsonRows::new(&report(), Drip(big.as_bytes(), 64 << 10)).max_row_bytes(8 << 20);
        assert_eq!(rows.count(), 1);
    }

    #[test]
    fn streams_arrays_and_lines_the_same_as_whole_documents() {
        let array = r#" [ {"id": 1, "name": "Añasco, \"x\""} ,{"id":2,"name":"b"},
            {"id": 3, "name": null} ] "#;
        let whole = show(records_from_json(&report(), &serde_json::from_str(array).unwrap()).unwrap());
        for step in [1, 2, 7, 4096] {
            assert_eq!(read(array, step).unwrap(), whole, "array, {step} bytes at a time");
            let lines = "\u{feff}{\"id\": 1, \"name\": \"Añasco, \\\"x\\\"\"}\n{\"id\":2,\"name\":\"b\"}\n\n{\"id\": 3, \"name\": null}\n";
            assert_eq!(read(lines, step).unwrap(), whole, "lines, {step} bytes at a time");
        }
        assert!(read("[]", 1).unwrap().is_empty());
        assert!(read("", 1).is_err());
    }

    #[test]
    fn reports_broken_data() {
        assert!(read(r#"[{"id": 1}"#, 3).is_err());
        assert!(read(r#"[{"id": 1} {"id": 2}]"#, 3).is_err());
        assert!(read(r#"[1, 2]"#, 3).is_err());
        assert!(read(r#"{"id": 1"#, 3).is_err());
        assert!(read(r#""rows""#, 3).is_err());
    }
}

#[cfg(test)]
mod value_tests {
    use super::*;
    use serde_json::json;

    fn text(v: serde_json::Value, ty: JavaType) -> String {
        match json_to_value(&v, ty) {
            Ok(v) => format!("{} {}", v.type_name(), v.to_java_string()),
            Err(e) => e.to_string(),
        }
    }

    #[test]
    fn whole_numbers_keep_every_digit() {
        for v in
            [json!(9007199254740993i64), json!("9007199254740993"), json!(" 9007199254740993.75 "), json!("9.007199254740993e15")]
        {
            assert_eq!(text(v.clone(), JavaType::Long), "Long 9007199254740993");
            assert_eq!(text(v, JavaType::BigInteger), "Long 9007199254740993");
        }
        assert_eq!(text(json!(i64::MIN), JavaType::Long), format!("Long {}", i64::MIN));
        assert_eq!(text(json!(u64::MAX), JavaType::BigInteger), "BigDecimal 18446744073709551615");
        assert_eq!(text(json!(u64::MAX), JavaType::BigDecimal), "BigDecimal 18446744073709551615");
        assert_eq!(text(json!(u64::MAX), JavaType::Object), "BigDecimal 18446744073709551615");
        assert_eq!(
            text(json!("-1234567890123456789012345678"), JavaType::BigInteger),
            "BigDecimal -1234567890123456789012345678"
        );
        assert_eq!(text(json!(2.9), JavaType::Long), "Long 2");
        assert_eq!(text(json!("-2.9"), JavaType::Integer), "Integer -2");
        assert_eq!(text(json!("1e3"), JavaType::Integer), "Integer 1000");
    }

    /// Numbers are narrowed as Java does (`Number.intValue()`), which is what JasperReports
    /// calls; a text that does not fit, which it refuses, is an error.
    #[test]
    fn whole_numbers_out_of_range() {
        assert_eq!(text(json!(3_000_000_000i64), JavaType::Integer), "Integer -1294967296");
        assert_eq!(text(json!(3e9), JavaType::Integer), "Integer 2147483647");
        assert_eq!(text(json!(40_000), JavaType::Short), "Integer -25536");
        assert_eq!(text(json!(200), JavaType::Byte), "Integer -56");
        for (v, ty) in [
            ("3000000000", JavaType::Integer),
            ("40000", JavaType::Short),
            ("-129", JavaType::Byte),
            ("9223372036854775808", JavaType::Long),
            ("1e400", JavaType::Long),
            ("123456789012345678901234567890", JavaType::BigInteger),
        ] {
            assert!(text(json!(v), ty).contains("is too large for"), "{v}: {}", text(json!(v), ty));
        }
        for v in ["NaN", "Infinity", "inf", "", "-", "1_000", "abc", "1e", "0x10"] {
            assert!(text(json!(v), JavaType::Integer).contains("cannot convert"), "{v}: {}", text(json!(v), JavaType::Integer));
            assert!(text(json!(v), JavaType::BigInteger).contains("cannot convert"), "{v}");
        }
    }

    #[test]
    fn decimals_keep_their_digits_and_scale() {
        let d = |v: serde_json::Value| text(v, JavaType::BigDecimal);
        assert_eq!(d(json!("185.00")), "BigDecimal 185.00");
        assert_eq!(d(json!(9007199254740993i64)), "BigDecimal 9007199254740993");
        assert_eq!(d(json!("0.1234567890123456789")), "BigDecimal 0.1234567890123456789");
        assert_eq!(d(json!("1.5E+3")), "BigDecimal 1500");
        assert_eq!(d(json!("-2.5e-3")), "BigDecimal -0.0025");
        // More digits than a decimal holds: the fraction is rounded, a whole part is an error.
        assert_eq!(d(json!("-0.33333333333333333333333333333333333")), "BigDecimal -0.3333333333333333333333333333");
        assert_eq!(d(json!("12345678901234567890.123456789012345")), "BigDecimal 12345678901234567890.123456789");
        assert_eq!(d(json!("1.23456789012345678901234567890123e5")), "BigDecimal 123456.78901234567890123456789");
        assert_eq!(d(json!("1e-40")), "BigDecimal 0");
        assert_eq!(d(json!("-0.00000000000000000000000000000000000")).trim_end_matches(['0', '.']), "BigDecimal ");
        for v in ["1e40", "123456789012345678901234567890123", "NaN", "", ".", "1.2.3", "--1", "1e99999999999", "é1"] {
            assert!(d(json!(v)).contains("cannot convert"), "{v}: {}", d(json!(v)));
        }
    }

    #[test]
    fn dates_as_java_and_dotnet_write_them() {
        let at = |s: &str| parse_datetime(s).map(|d| d.format("%Y-%m-%dT%H:%M:%S%.f").to_string()).unwrap_or_default();
        for s in [
            "2026-03-05T10:30",
            "2026-03-05T10:30-04:00",
            "2026-03-05T10:30Z",
            "2026-03-05T10:30:00Z",
            "2026-03-05T10:30:00.0000000-04:00",
            "2026-03-05T10:30:00.000+0000",
            "2026-03-05T10:30-05:00[America/New_York]",
            "2026-03-05T10:30Z[UTC]",
            "2026-03-05 10:30:00Z",
            "2026-03-05 10:30:00.0",
            " 2026-03-05 10:30 ",
        ] {
            assert_eq!(at(s), "2026-03-05T10:30:00", "{s}");
        }
        assert_eq!(at("2026-03-05T10:30:15.123456789+05:30"), "2026-03-05T10:30:15.123456789");
        assert_eq!(at("2026-03-05T10:30:15.1234567891"), "2026-03-05T10:30:15.123456789");
        assert_eq!(at("2026-03-05"), "2026-03-05T00:00:00");
        assert_eq!(at("2026-03-05Z"), "2026-03-05T00:00:00");
        assert_eq!(at("2026-3-5"), "2026-03-05T00:00:00");
        for s in [
            "",
            "10:30",
            "2026-02-30",
            "2026-03-05T",
            "2026-03-05T10",
            "2026-03-05T25:00",
            "2026-03-05T10:30-4",
            "2026-03-05T10:30-04:75",
            "2026-03-05T10:30[UTC]",
            "2026-03-05T10:30:00.",
            "2026-03-05T10:30 noon",
            "2026-03-0é",
        ] {
            assert_eq!(at(s), "", "{s}");
        }
    }

    #[test]
    fn times_are_on_the_first_day_of_1970() {
        let at = |v: serde_json::Value| match json_to_value(&v, JavaType::Time) {
            Ok(Value::Date(d)) => d.format("%Y-%m-%dT%H:%M:%S%.f").to_string(),
            other => format!("{other:?}"),
        };
        for s in ["10:30:00", "10:30", "10:30Z", "10:30:00-04:00", "10:30:00.000"] {
            assert_eq!(at(json!(s)), "1970-01-01T10:30:00", "{s}");
        }
        assert_eq!(at(json!("23:59:59.5")), "1970-01-01T23:59:59.500");
        // What was accepted before.
        assert_eq!(at(json!("2026-03-05T10:30:00")), "2026-03-05T10:30:00");
        assert_eq!(at(json!(37_800_000)), "1970-01-01T10:30:00");
        for s in ["", "10", "24:00", "10:60", "10:30:00 am", "1:30"] {
            assert!(at(json!(s)).contains("cannot convert"), "{s}");
        }
        assert!(json_to_value(&json!("10:30:00"), JavaType::Timestamp).is_err());
    }

    /// Whole numbers of more than 64 bits, which a JSON parser gives as doubles.
    #[test]
    fn long_numbers_in_json_text_keep_their_digits() {
        let report = crate::parse(
            r#"<jasperReport name="t" pageWidth="200" pageHeight="200" columnWidth="200" leftMargin="0" rightMargin="0" topMargin="0" bottomMargin="0">
            <field name="i" class="java.math.BigInteger"/><field name="a.d" class="java.math.BigDecimal"/>
            <field name="s" class="java.lang.String"/><field name="f" class="java.lang.Double"/></jasperReport>"#,
        )
        .unwrap();
        let rows = r#"[{"i": 123456789012345678901, "a": {"d": -123456789012345678901}, "s": 123456789012345678901, "f": 123456789012345678901},
                       {"\u0069": 18446744073709551616, "a.d": 1e22, "s": "x", "f": 0.5}]"#;
        let show = |r: Result<Record>| {
            let r = r.unwrap();
            ["i", "a.d", "s", "f"].map(|n| r[n].to_java_string()).join(" ")
        };
        let rows: Vec<String> = JsonRows::new(&report, rows.as_bytes()).map(show).collect();
        assert_eq!(rows[0], "123456789012345678901 -123456789012345678901 123456789012345678901 1.2345678901234568E20");
        assert_eq!(rows[1], "18446744073709551616 10000000000000000000000 x 0.5");
    }
}
