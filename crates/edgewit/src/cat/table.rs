//! What every `_cat` API shares: which columns are shown (`h`), in which order the rows come (`s`), how sizes and times
//! are written (`bytes`, `time`), the text table with its header (`v`), JSON (`format=json`) and the list of columns
//! (`help`).
//! <https://docs.opensearch.org/3.10/api-reference/cat/index/#common-url-parameters>

use std::cmp::Ordering;

use axum::{
    http::{Uri, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    catalog::glob_matches,
    error::IndexError,
    units::{TIME_UNITS, bytes_text, nanos_text},
};
use serde_json::{Map, Value, json};

use crate::{error::OpenSearchError, params, render};

/// The parameters every `_cat` API takes besides the global ones, also where it has no size, time or limit to write.
const PARAMS: [&str; 12] = [
    "bytes", "format", "h", "help", "limit", "pri", "s", "size", "time", "timeout", "ts", "v",
];

/// What OpenSearch calls the last part of the path of a table that it does not read for help.
const NAMED: [(&str, &str); 11] = [
    ("aliases", "alias"),
    ("allocation", "nodes"),
    ("count", "index"),
    ("fielddata", "fields"),
    ("indices", "index"),
    ("recovery", "index"),
    ("segment_replication", "index"),
    ("segments", "index"),
    ("shards", "index"),
    ("snapshots", "repository"),
    ("templates", "name"),
];

/// A column of a `_cat` API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Column {
    name: &'static str,
    /// The other names `h` and `s` take, separated by commas.
    short: &'static str,
    about: &'static str,
    right: bool,
    hidden: bool,
    /// Where the statistics of a shard, an index or a node have it, its parts separated by dots.
    place: &'static str,
}

impl Column {
    /// A column of text, which starts at the left.
    pub(super) const fn left(name: &'static str, short: &'static str, about: &'static str) -> Self {
        Self {
            name,
            short,
            about,
            right: false,
            hidden: false,
            place: "",
        }
    }

    /// A column of figures, which end at the right.
    pub(super) const fn right(
        name: &'static str,
        short: &'static str,
        about: &'static str,
    ) -> Self {
        Self {
            right: true,
            ..Self::left(name, short, about)
        }
    }

    /// The column, shown only when `h` names it.
    pub(super) const fn hidden(self) -> Self {
        Self {
            hidden: true,
            ..self
        }
    }

    /// The column, whose cell is at `place` in the statistics.
    pub(super) const fn at(self, place: &'static str) -> Self {
        Self { place, ..self }
    }

    fn has_short(&self, name: &str) -> bool {
        self.short.split(',').any(|short| short == name)
    }

    fn matches(&self, pattern: &str) -> bool {
        let mut names = self.short.split(',').filter(|short| !short.is_empty());
        glob_matches(pattern, self.name) || names.any(|short| glob_matches(pattern, short))
    }
}

/// What a row shows in a column. Rows are sorted by the figure, not by its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Cell {
    Text(String),
    Number(u64),
    Signed(i64),
    Bytes(u64),
    Millis(u64),
    Nanos(u64),
}

impl<T: Into<String>> From<T> for Cell {
    fn from(text: T) -> Self {
        Self::Text(text.into())
    }
}

impl Cell {
    /// As OpenSearch compares two cells: figures by value, anything else by its text.
    fn compare(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Signed(one), Self::Signed(other)) => one.cmp(other),
            (Self::Number(one), Self::Number(other))
            | (Self::Bytes(one), Self::Bytes(other))
            | (Self::Millis(one), Self::Millis(other))
            | (Self::Nanos(one), Self::Nanos(other)) => one.cmp(other),
            _ => self.text(None, None).cmp(&other.text(None, None)),
        }
    }

    /// The cell as text, a size in whole `bytes` and a time in whole `time` units when they name one.
    fn text(&self, bytes: Option<&str>, time: Option<&str>) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Number(number) => number.to_string(),
            Self::Signed(number) => number.to_string(),
            Self::Bytes(size) => size_text(*size, bytes),
            Self::Millis(ms) => time_text(ms.saturating_mul(1_000_000), time),
            Self::Nanos(nanos) => time_text(*nanos, time),
        }
    }
}

/// A size in whole units of the one `unit` names, or as `4.5kb` without a known one.
fn size_text(bytes: u64, unit: Option<&str>) -> String {
    let shift = match unit {
        Some("b") => 0,
        Some("k" | "kb") => 10,
        Some("m" | "mb") => 20,
        Some("g" | "gb") => 30,
        Some("t" | "tb") => 40,
        Some("p" | "pb") => 50,
        _ => return bytes_text(bytes),
    };
    (bytes >> shift).to_string()
}

/// Nanoseconds in whole units of the one `unit` names, or as `1.5s` without a known one.
fn time_text(nanos: u64, unit: Option<&str>) -> String {
    let named = TIME_UNITS.iter().find(|(_, name)| Some(*name) == unit);
    match (named, unit) {
        (Some((size, _)), _) => (nanos / size).to_string(),
        (None, Some("nanos")) => nanos.to_string(),
        _ => nanos_text(nanos),
    }
}

/// A duration as OpenSearch's `TimeValue` writes it: the largest unit it reaches, with one decimal when needed
/// (`150ms`, `1.5s`, `2m`).
#[must_use]
pub(crate) fn duration_text(millis: u64) -> String {
    nanos_text(millis.saturating_mul(1_000_000))
}

/// A `_cat` API and its columns, in OpenSearch's order.
#[derive(Debug)]
pub(super) struct Table {
    pub(super) api: &'static str,
    pub(super) columns: &'static [Column],
}

/// The token of the page after a page; none after the last.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Next(pub Option<String>);

/// A column an answer shows, under the name `h` gives it.
type Shown<'a> = (&'static Column, &'a str);

/// Refuses what a request for help names besides it: nothing reads that.
fn helped(uri: &Uri, query: &[(String, String)]) -> Result<(), OpenSearchError> {
    let path: Vec<&str> = uri.path().trim_matches('/').split('/').collect();
    let table = path.get(1).copied().unwrap_or_default();
    let mut asked = query.to_vec();
    if path.len() > 2
        && let Some((_, name)) = NAMED.iter().find(|(named, _)| *named == table)
    {
        asked.push(((*name).to_owned(), String::new()));
    }
    let read: &[&str] = match table {
        "indices" => &["health", "local"],
        "tasks" => &["detailed"],
        _ => &[],
    };
    params::check(uri, &asked, &[&PARAMS, read].concat())
}

impl Table {
    pub(super) const fn of(api: &'static str, columns: &'static [Column]) -> Self {
        Self { api, columns }
    }

    /// Refuses any parameter that is neither one of every `_cat` API nor in `allowed`. Answers a request for `help`.
    pub(super) fn check(
        &self,
        uri: &Uri,
        query: &[(String, String)],
        allowed: &[&str],
    ) -> Result<Option<Response>, Response> {
        params::check(uri, query, &[&PARAMS, allowed].concat())?;
        params::boolean(query, "local")?;
        if params::boolean(query, "help")? != Some(true) {
            return Ok(None);
        }
        helped(uri, query)?;
        Ok(Some(self.help()))
    }

    /// The name, short names and description of each column.
    fn help(&self) -> Response {
        let width = |of: fn(&Column) -> &str| {
            let lengths = self.columns.iter().map(|column| of(column).len());
            lengths.max().unwrap_or(0)
        };
        let names = width(|column| column.name);
        let shorts = width(|column| column.short);
        let abouts = width(|column| column.about);
        let line = |column: &Column| {
            let Column {
                name, short, about, ..
            } = column;
            format!("{name:<names$} | {short:<shorts$} | {about:<abouts$}\n")
        };
        plain(self.columns.iter().map(line).collect())
    }

    /// The answer with `rows`, of which `cell` gives the value in the column of a name.
    pub(super) fn answer<R>(
        &self,
        query: &[(String, String)],
        rows: &[R],
        cell: impl Fn(&R, &str) -> Option<Cell>,
    ) -> Result<Response, Response> {
        self.page(query, rows, cell, None)
    }

    /// [`Self::answer`], which ends with where the next page starts when it is a page of `_list`.
    pub(super) fn page<R>(
        &self,
        query: &[(String, String)],
        rows: &[R],
        cell: impl Fn(&R, &str) -> Option<Cell>,
        next: Option<&Next>,
    ) -> Result<Response, Response> {
        let format = format(query)?;
        let mut columns = self.shown(params::last(query, "h"));
        if params::boolean(query, "ts")? == Some(false) && params::last(query, "h").is_none() {
            columns.retain(|(column, _)| !["epoch", "timestamp"].contains(&column.name));
        }
        let keys = self.keys(params::last(query, "s"))?;
        let mut sorted: Vec<&R> = rows.iter().collect();
        if !keys.is_empty() {
            sorted.sort_by_cached_key(|row| Key {
                cells: keys
                    .iter()
                    .map(|(column, _)| cell(row, column.name))
                    .collect(),
                keys: &keys,
            });
        }
        if let Some(limit) = limit(query)? {
            sorted.truncate(limit);
        }
        let units = (params::last(query, "bytes"), params::last(query, "time"));
        let row = |row: &R| -> Vec<Option<String>> {
            let cells = columns.iter().map(|(column, _)| cell(row, column.name));
            cells
                .map(|cell| Some(cell?.text(units.0, units.1)))
                .collect()
        };
        let rows: Vec<Vec<Option<String>>> = sorted.into_iter().map(row).collect();
        Ok(match format {
            Format::Json { pretty } => {
                let rows = json_rows(&columns, &rows);
                let body = match next {
                    Some(Next(token)) => json!({"next_token": token, self.api: rows}),
                    None => rows,
                };
                render::json(&body, pretty)
            }
            Format::Text { header } => {
                let mut body = text(&columns, rows, header);
                if let Some(Next(token)) = next {
                    body.push_str("next_token ");
                    body.push_str(token.as_deref().unwrap_or("null"));
                    body.push('\n');
                }
                plain(body)
            }
        })
    }

    /// The column `name` names in full or by a short name. Of two with the same short name it is the last.
    fn column(&self, name: &str) -> Option<&'static Column> {
        let named = self.columns.iter().find(|column| column.name == name);
        named.or_else(|| self.columns.iter().rfind(|column| column.has_short(name)))
    }

    /// The columns `h` selects, in its order: names, short names and `*` patterns; unknown ones are left out. Without `h`, all but the hidden.
    fn shown<'a>(&self, selected: Option<&'a str>) -> Vec<Shown<'a>> {
        let Some(selected) = selected else {
            let shown = self.columns.iter().filter(|column| !column.hidden);
            return shown.map(|column| (column, column.name)).collect();
        };
        let mut columns: Vec<Shown<'a>> = Vec::new();
        for name in list(selected) {
            let found: Vec<Shown<'a>> = if name.contains('*') {
                let matching = self.columns.iter().filter(|column| column.matches(name));
                matching.map(|column| (column, column.name)).collect()
            } else {
                let column = self.column(name);
                column.map(|column| (column, name)).into_iter().collect()
            };
            for (column, name) in found {
                if !columns.iter().any(|(_, shown)| *shown == name) {
                    columns.push((column, name));
                }
            }
        }
        columns
    }

    /// The columns `s` sorts by, the first one first, and whether each is descending: `docs.count:desc,index:asc`.
    fn keys(&self, sort: Option<&str>) -> Result<Vec<(&'static Column, bool)>, OpenSearchError> {
        let keys = list(sort.unwrap_or_default()).into_iter().map(|key| {
            let (name, descending) = match key.strip_suffix(":desc") {
                Some(name) => (name, true),
                None => (key.strip_suffix(":asc").unwrap_or(key), false),
            };
            let column = self
                .column(name)
                .ok_or_else(|| OpenSearchError::unknown_sort_key(name))?;
            Ok((column, descending))
        });
        keys.collect()
    }
}

/// The entries of a comma list; empty ones at its end do not count.
fn list(text: &str) -> Vec<&str> {
    let text = text.trim_end_matches(',');
    if text.is_empty() {
        return Vec::new();
    }
    text.split(',').collect()
}

/// What a row is sorted by.
struct Key<'a> {
    cells: Vec<Option<Cell>>,
    keys: &'a [(&'static Column, bool)],
}

impl Ord for Key<'_> {
    /// A row without a value comes before the others, and after them when descending.
    fn cmp(&self, other: &Self) -> Ordering {
        let pairs = self.cells.iter().zip(&other.cells).zip(self.keys);
        pairs
            .map(|((one, other), (_, descending))| {
                let order = match (one, other) {
                    (Some(one), Some(other)) => one.compare(other),
                    _ => one.is_some().cmp(&other.is_some()),
                };
                if *descending { order.reverse() } else { order }
            })
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal)
    }
}

impl PartialOrd for Key<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Key<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Key<'_> {}

/// How the answer is rendered.
enum Format {
    Text { header: bool },
    Json { pretty: bool },
}

/// `limit`: how many rows are shown at most.
fn limit(query: &[(String, String)]) -> Result<Option<usize>, OpenSearchError> {
    let Some(limit) = params::int(query, "limit")? else {
        return Ok(None);
    };
    match usize::try_from(limit) {
        Ok(limit) if limit > 0 => Ok(Some(limit)),
        _ => {
            let reason = format!("Invalid value for 'limit' [{limit}]. Must be a positive integer");
            Err(IndexError::parse(reason).into())
        }
    }
}

fn format(query: &[(String, String)]) -> Result<Format, Response> {
    let pretty = render::is_pretty(query)?;
    // OpenSearch reads the format case-insensitively.
    let format = params::last(query, "format").map(str::to_ascii_lowercase);
    match format.as_deref() {
        Some("json") => Ok(Format::Json { pretty }),
        _ => Ok(Format::Text {
            header: params::boolean(query, "v")?.unwrap_or(false),
        }),
    }
}

fn json_rows(columns: &[Shown<'_>], rows: &[Vec<Option<String>>]) -> Value {
    rows.iter()
        .map(|row| {
            let cells = columns.iter().zip(row);
            let object: Map<String, Value> = cells
                .map(|((_, name), value)| {
                    let value = value.as_deref().map_or(Value::Null, Value::from);
                    ((*name).to_owned(), value)
                })
                .collect();
            Value::Object(object)
        })
        .collect()
}

/// OpenSearch's text table: columns padded to their widest cell and joined by one space, one line per row, and a
/// header line first with `v`. Nothing follows the text of the last column.
fn text(columns: &[Shown<'_>], rows: Vec<Vec<Option<String>>>, header: bool) -> String {
    let head = columns.iter().map(|(_, name)| Some((*name).to_owned()));
    let head: Vec<Option<String>> = head.collect();
    let rows: Vec<Vec<String>> = header
        .then_some(head)
        .into_iter()
        .chain(rows)
        .map(|row| row.into_iter().map(Option::unwrap_or_default).collect())
        .collect();
    let width = |at: usize| rows.iter().map(|row| row[at].chars().count()).max();
    let widths: Vec<usize> = (0..columns.len())
        .map(|at| width(at).unwrap_or(0))
        .collect();
    let mut body = String::new();
    for row in &rows {
        for (at, ((column, _), cell)) in columns.iter().zip(row).enumerate() {
            let width = widths[at];
            let padded = if column.right {
                format!("{cell:>width$}")
            } else if at + 1 == columns.len() {
                cell.clone()
            } else {
                format!("{cell:<width$}")
            };
            if at > 0 {
                body.push(' ');
            }
            body.push_str(&padded);
        }
        body.push('\n');
    }
    body
}

pub(super) fn plain(body: String) -> Response {
    ([(CONTENT_TYPE, "text/plain; charset=UTF-8")], body).into_response()
}

mod counted;

#[cfg(test)]
mod tests;
