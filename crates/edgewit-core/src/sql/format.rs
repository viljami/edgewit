//! The answer formats of OpenSearch's SQL (ADR 0046): `jdbc` (the default), `csv` and `raw`.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/response-formats/>

use serde_json::{Value, json};

use super::{SqlError, rows::Column};

/// An answer format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Jdbc,
    Csv,
    Raw,
}

impl Format {
    /// The format the `format` parameter names, `jdbc` without one.
    ///
    /// # Errors
    ///
    /// A format the SQL plugin does not answer in, or one Edgewit does not yet.
    pub fn named(name: Option<&str>) -> Result<Self, SqlError> {
        match name.map(str::to_ascii_lowercase).as_deref() {
            None | Some("jdbc") => Ok(Self::Jdbc),
            Some("csv") => Ok(Self::Csv),
            Some("raw") => Ok(Self::Raw),
            Some("json" | "yaml" | "viz") => Err(SqlError::illegal_argument(format!(
                "Failed to create executor due to unknown response format: {}",
                name.unwrap_or_default()
            ))),
            Some(_) => Err(SqlError::unsupported(&format!(
                "The response format [{}]",
                name.unwrap_or_default()
            ))),
        }
    }
}

/// The `jdbc` answer: the schema, the rows and their count.
#[must_use]
pub fn jdbc(columns: &[Column], rows: Vec<Vec<Value>>) -> Value {
    let schema: Vec<Value> = columns.iter().map(Column::schema).collect();
    let count = rows.len();
    let rows: Vec<Value> = rows.into_iter().map(Value::Array).collect();
    json!({"schema": schema, "datarows": rows, "total": count, "size": count, "status": 200})
}

/// The `csv` answer: a header of names, then a line per row; with `sanitize`, a cell that a spreadsheet would read as
/// a formula starts with `'`.
#[must_use]
pub fn csv(columns: &[Column], rows: &[Vec<Value>], sanitize: bool) -> String {
    delimited(columns, rows, ",", sanitize)
}

/// The `raw` answer: as `csv`, with `|` between cells and nothing sanitized.
#[must_use]
pub fn raw(columns: &[Column], rows: &[Vec<Value>]) -> String {
    delimited(columns, rows, "|", false)
}

fn delimited(columns: &[Column], rows: &[Vec<Value>], delimiter: &str, sanitize: bool) -> String {
    let header = columns.iter().map(|column| {
        cell(
            column.alias.as_deref().unwrap_or(&column.name),
            delimiter,
            sanitize,
        )
    });
    let mut lines = vec![header.collect::<Vec<_>>().join(delimiter)];
    for row in rows {
        let cells: Vec<String> = row
            .iter()
            .map(|value| match value {
                Value::Null => String::new(),
                other => cell(&java_text(other), delimiter, sanitize),
            })
            .collect();
        lines.push(cells.join(delimiter));
    }
    lines.join("\n")
}

/// A value as Java's `toString` shows it: maps as `{key=value, ...}`, lists as `[a, b]`.
fn java_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".to_owned(),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(key, value)| format!("{key}={}", java_text(value)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(java_text).collect::<Vec<_>>().join(", ")
        ),
        other => other.to_string(),
    }
}

/// One cell: quoted when it holds the delimiter or a quote, quotes doubled.
fn cell(text: &str, delimiter: &str, sanitize: bool) -> String {
    let text = if sanitize && text.starts_with(['+', '-', '=', '@']) {
        format!("'{text}")
    } else {
        text.to_owned()
    };
    if text.contains(delimiter) || text.contains([',', '"']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

#[cfg(test)]
mod tests;
