//! The rows a dataset gives after its `<sortField>`s, its `<filterExpression>` and
//! `REPORT_MAX_COUNT`, in the order JasperReports applies them (`JRFillDataset`,
//! `DatasetSortUtil`): every row is read and sorted first, then the filter leaves rows out,
//! then the rows left are counted, so "the five best of this region" is a sort, a filter and a
//! maximum.
//!
//! Sorting needs every row before the first one can be printed: a report that sorts keeps all
//! its rows in memory, also when they are streamed. One that does not reads them one at a time,
//! as ever.
//!
//! @author Cristian Encarnacion

use super::*;
use crate::collate::{Collator, Key};
use std::cmp::Ordering;

/// The hidden parameters a dataset's sort fields and filter are kept in, since neither
/// [`Report`] nor [`Dataset`] has a place for them in 1.x: the sort fields as the JSON list
/// `SORT_FIELDS` also takes, the filter as the parameter's default value. No template can
/// declare a parameter with a NUL in its name, and neither gets a value when parameters do.
pub(crate) const SORT_FIELDS: &str = "\0sortFields";
pub(crate) const FILTER: &str = "\0filterExpression";

/// More sort fields, given with the report's parameters (`JRParameter.SORT_FIELDS`).
const GIVEN_SORT_FIELDS: &str = "SORT_FIELDS";
const MAX_COUNT: &str = "REPORT_MAX_COUNT";

/// Whether a parameter keeps a setting of the template and is not one of its parameters.
pub(crate) fn is_setting(name: &str) -> bool {
    name.starts_with('\0')
}

/// A `<sortField>`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SortField {
    pub name: String,
    pub descending: bool,
    pub variable: bool,
}

impl SortField {
    pub fn to_json(&self) -> serde_json::Value {
        let order = if self.descending { "Descending" } else { "Ascending" };
        let kind = if self.variable { "Variable" } else { "Field" };
        serde_json::json!({ "name": self.name, "order": order, "type": kind })
    }

    fn from_json(v: &serde_json::Value) -> Option<SortField> {
        let text = |k: &str| v.get(k).and_then(|v| v.as_str());
        Some(SortField {
            name: text("name").or_else(|| v.as_str())?.to_string(),
            descending: text("order") == Some("Descending"),
            variable: text("type") == Some("Variable"),
        })
    }
}

fn setting<'r>(report: &'r Report, name: &str) -> Option<&'r Expr> {
    report.parameters.iter().find(|p| p.name == name)?.default.as_ref()
}

/// The template's sort fields, then those given with the parameters.
fn sort_fields(report: &Report, params: &HashMap<String, Value>) -> Result<Vec<SortField>> {
    let read = |v: &serde_json::Value| -> Result<Vec<SortField>> {
        let bad = || {
            Error::Data(format!(
                "SORT_FIELDS is {v}, expected a list such as [{{\"name\": \"city\", \"order\": \"Descending\"}}] (\"type\": \"Variable\" for a variable)"
            ))
        };
        v.as_array().ok_or_else(bad)?.iter().map(|f| SortField::from_json(f).ok_or_else(bad)).collect()
    };
    let mut fields = match setting(report, SORT_FIELDS) {
        Some(Expr::Lit(Value::Json(v))) => read(v)?,
        _ => Vec::new(),
    };
    match params.get(GIVEN_SORT_FIELDS) {
        None | Some(Value::Null) => {}
        Some(Value::Json(v)) => fields.extend(read(v)?),
        // As the command line gives it.
        Some(Value::Str(s)) => fields.extend(read(&serde_json::from_str(s).unwrap_or_else(|_| (**s).into()))?),
        Some(other) => return Err(Error::Data(format!("SORT_FIELDS is a {}, expected a list", other.type_name()))),
    }
    Ok(fields)
}

/// Whether the rows of `report`, filled with `params`, are not simply all of them as they come.
fn changes_rows(report: &Report, params: &HashMap<String, Value>) -> bool {
    let given = |name: &str| params.get(name).is_some_and(|v| !v.is_null());
    report.parameters.iter().any(|p| matches!(p.name.as_str(), SORT_FIELDS | FILTER))
        || given(GIVEN_SORT_FIELDS)
        || given(MAX_COUNT)
}

/// What a row sorts by in one sort field.
enum SortKey {
    Null,
    Text(Key),
    Value(Value),
}

/// `Comparable.compareTo`.
fn natural(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Double(a), Value::Double(b)) => a.total_cmp(b),
        (Value::Float(a), Value::Float(b)) => a.total_cmp(b),
        _ => a.compare(b).unwrap_or(Ordering::Equal),
    }
}

impl<'a> Filler<'a> {
    /// Moves to the first row: in a dataset with sort fields, reads them all and sorts them.
    pub(super) fn first_row(&mut self) -> Result<bool> {
        self.filter = setting(self.report, FILTER);
        self.max_rows = match self.params.get(MAX_COUNT) {
            None | Some(Value::Null) => None,
            // A maximum of zero or less leaves no rows, as in JasperReports.
            Some(v) => match v.as_i64().or_else(|| v.to_java_string().trim().parse().ok()) {
                Some(n) => Some(n.max(0) as usize),
                None => return Err(Error::Data(format!("{MAX_COUNT} is a {}, expected a whole number", v.type_name()))),
            },
        };
        let fields = sort_fields(self.report, &self.params)?;
        if !fields.is_empty() {
            self.sort_rows(&fields)?;
        }
        self.next_row()
    }

    /// Moves to the next row the filter takes (false at the end: the last row stays current).
    /// The filter reads the variables as they will be with the row, and a row it leaves out
    /// does not count in them.
    pub(super) fn next_row(&mut self) -> Result<bool> {
        loop {
            if self.max_rows.is_some_and(|max| self.rows.count >= max) || !self.rows.advance(self.images)? {
                return Ok(false);
            }
            let Some(filter) = self.filter else { return Ok(true) };
            let with_row = self.calculate(&self.committed)?;
            if matches!(self.eval_with(filter, &with_row, self.rows.current())?, Value::Bool(true)) {
                return Ok(true);
            }
            self.rows.take_back();
            if self.rows.count % 256 == 0 {
                check_time(self.images)?;
            }
        }
    }

    /// Reads every row and puts them in the order of `fields`, rows that compare the same in the
    /// order they came. Variables are worked out over the rows as they came, before any filter,
    /// and start again for the report itself.
    fn sort_rows(&mut self, fields: &[SortField]) -> Result<()> {
        enum By<'f> {
            Field(&'f str),
            Variable(usize),
        }
        let mut by = Vec::new();
        for f in fields {
            let (source, class) = if f.variable {
                let i = *self.var_index.get(&f.name).ok_or_else(|| missing(f))?;
                (By::Variable(i), self.defs[i].class)
            } else {
                (By::Field(&f.name), self.report.field(&f.name).ok_or_else(|| missing(f))?.class)
            };
            by.push((source, class == JavaType::String));
        }
        let collator = by.iter().any(|(_, text)| *text).then(|| Collator::new(self.env.locale.tag));
        let sort_key = |v: &Value, text: bool| match (v, &collator) {
            (Value::Null, _) => SortKey::Null,
            (Value::Str(s), Some(c)) if text => SortKey::Text(c.key(s)),
            (v, _) => SortKey::Value(v.clone()),
        };
        let mut keys: Vec<Vec<SortKey>> = Vec::new();
        let keep_all = std::mem::replace(&mut self.rows.keep_all, true);
        let fresh = (self.committed.clone(), self.stepped.clone());
        let variables = fields.iter().any(|f| f.variable);
        while self.rows.advance(self.images)? {
            if variables {
                self.calculate_row()?;
            }
            let row = self.rows.current();
            keys.push(
                by.iter()
                    .map(|(source, text)| match source {
                        By::Field(name) => row.and_then(|r| r.get(*name)).map_or(SortKey::Null, |v| sort_key(v, *text)),
                        By::Variable(i) => sort_key(&self.committed[*i].value, *text),
                    })
                    .collect(),
            );
            if keys.len() % 256 == 0 {
                check_time(self.images)?;
            }
        }
        (self.committed, self.stepped) = fresh;
        self.group_values.fill(None);
        self.chart_data.clear();

        let mut order: Vec<usize> = (0..keys.len()).collect();
        order.sort_by(|&a, &b| {
            for (k, f) in fields.iter().enumerate() {
                let compared = match (&keys[a][k], &keys[b][k]) {
                    (SortKey::Null, SortKey::Null) => Ordering::Equal,
                    (SortKey::Null, _) => Ordering::Less,
                    (_, SortKey::Null) => Ordering::Greater,
                    (SortKey::Text(x), SortKey::Text(y)) => x.cmp(y),
                    (SortKey::Value(x), SortKey::Value(y)) => natural(x, y),
                    _ => Ordering::Equal,
                };
                if compared != Ordering::Equal {
                    return if f.descending { compared.reverse() } else { compared };
                }
            }
            Ordering::Equal
        });
        check_time(self.images)?;
        let mut rows: Vec<Option<Row<'a>>> = std::mem::take(&mut self.rows.seen).into_iter().map(Some).collect();
        let sorted: Vec<Row<'a>> = order.into_iter().filter_map(|i| rows[i].take()).collect();
        self.rows.source = RowSource::Sorted(sorted.into_iter());
        self.rows.count = 0;
        self.rows.keep_all = keep_all;
        Ok(())
    }

    /// The variables with the current row, its groups started again where they change, as a
    /// dataset that prints nothing works them out (`JRFillDatasetRun.iterate`).
    pub(super) fn calculate_row(&mut self) -> Result<()> {
        let first = self.group_values.iter().all(Option::is_none) && self.rows.seen.len() == 1;
        if first {
            self.reset_where(|_| true)?;
        }
        if let Some(gi) = self.group_rupture()?.filter(|_| !first) {
            let r = self.report;
            let changed = &r.groups[gi..];
            self.reset_where(|rt| matches!(rt, ResetType::Group(g) if changed.iter().any(|c| c.name == *g)))?;
        }
        self.committed = self.calculate(&self.committed)?;
        Ok(())
    }
}

fn missing(f: &SortField) -> Error {
    let kind = if f.variable { "variable" } else { "field" };
    Error::template(format!("sort {kind} `{}` is not in the dataset", f.name))
}

/// The rows of a dataset read without a fill of their own (a crosstab's subdataset), sorted and
/// filtered: those left, in order.
pub(super) fn ordered(
    le: &mut LayoutEnv,
    report: &mut Report,
    records: Vec<Record>,
    params: &HashMap<String, Value>,
) -> Result<Vec<Record>> {
    if !changes_rows(report, params) {
        return Ok(records);
    }
    let env = EvalEnv { locale: le.env.locale, groovy: report.language == Language::Groovy, now: le.env.now };
    // The rows are counted where they are read.
    let read = le.images.rows_read;
    le.images.rows_read = read.saturating_sub(records.len());
    let mut out = Vec::new();
    {
        let source: RowIter = Box::new(records.into_iter().map(Ok));
        let rows = Rows { source: RowSource::Stream(source), seen: Vec::new(), keep_all: false, count: 0 };
        let mut filler = new_filler(report, rows, params.clone(), le.fonts, le.images, &env)?;
        let mut more = filler.first_row()?;
        while more {
            filler.calculate_row()?;
            out.extend(filler.rows.current().cloned());
            more = filler.next_row()?;
        }
    }
    le.images.rows_read = read;
    le.fonts.set_language(le.env.locale.tag);
    // Once is enough: these rows are not sorted again when variables are worked out over them.
    report.parameters.retain(|p| !matches!(p.name.as_str(), SORT_FIELDS | FILTER));
    Ok(out)
}
