//! The rows that `makeresults` makes from the text of a query (ADR 0416): so many with the time of now, or those of a
//! text of CSV or JSON.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/commands/makeresults/>

use std::collections::HashSet;

use serde_json::Value;

use crate::{
    java_number,
    mapping::FieldType,
    sql::{SqlError, expression::doc::Doc, kind::Kind, rows::Column},
};

/// The most rows that are made, and the most values.
pub const MOST: usize = 5_000;

/// The most letters of a value.
const LONGEST: usize = 60_000;

/// The column of the time that the rows are made at.
const TIME: &str = "@timestamp";

/// Columns and rows that no search brought.
#[derive(Debug, Clone, PartialEq)]
pub struct Made {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Value>>,
}

fn refused(message: impl Into<String>) -> SqlError {
    SqlError {
        reason: "Invalid Query".to_owned(),
        ..super::refused("SyntaxCheckException", message)
    }
}

/// `count` rows with the time `now`.
///
/// # Errors
///
/// A count past [`MOST`], or one that is no whole number of 32 bits.
pub fn counted(count: &str, now: &str) -> Result<Made, SqlError> {
    let Ok(count) = count.parse::<i32>() else {
        return Err(refused(format!(
            "makeresults count \"{count}\" is not a valid integer within the allowed range"
        )));
    };
    let count = usize::try_from(count).unwrap_or(0);
    if count > MOST {
        return Err(refused(format!("makeresults count must not exceed {MOST}")));
    }
    Ok(Made {
        columns: vec![Column::plain(TIME, Kind::TIMESTAMP)],
        rows: vec![vec![now.into()]; count],
    })
}

/// The rows of `data`, of `is_json` or CSV. Those of JSON have the time `now` too.
///
/// # Errors
///
/// A text that does not read as rows, a value that is none of its column's type, and too many or too long values.
pub fn read(data: &str, is_json: bool, now: &str) -> Result<Made, SqlError> {
    let mut made = if is_json { json(data)? } else { csv(data)? };
    let (rows, columns) = (made.rows.len(), made.columns.len());
    if rows * columns > MOST {
        return Err(refused(format!(
            "makeresults data must not exceed {MOST} cells (rows x columns); got {rows} rows x {columns} columns = {}",
            rows * columns
        )));
    }
    let texts = made.rows.iter().flatten().filter_map(Value::as_str);
    if let Some(length) = texts
        .map(|text| text.encode_utf16().count())
        .find(|length| *length > LONGEST)
    {
        return Err(refused(format!(
            "makeresults data cell value must not exceed {LONGEST} characters; got {length}"
        )));
    }
    if is_json && made.columns.iter().all(|column| column.name != TIME) {
        made.columns.insert(0, Column::plain(TIME, Kind::TIMESTAMP));
        for row in &mut made.rows {
            row.insert(0, now.into());
        }
    }
    Ok(made)
}

/// The type of a JSON value, `None` of `null`.
fn kind_of(value: &Doc) -> Option<FieldType> {
    Some(match value {
        Doc::Null => return None,
        Doc::Flag(_) => FieldType::Boolean,
        Doc::Number(number) if number.is_i64() => FieldType::Long,
        // Whole numbers past 64 bits stay as they are written.
        Doc::Number(number) if number.is_f64() => FieldType::Float,
        _ => FieldType::Keyword,
    })
}

fn wider(left: FieldType, right: &FieldType) -> FieldType {
    let is_number = |kind: &FieldType| matches!(kind, FieldType::Long | FieldType::Float);
    if left == *right {
        left
    } else if is_number(&left) && is_number(right) {
        FieldType::Float
    } else {
        FieldType::Keyword
    }
}

fn json(data: &str) -> Result<Made, SqlError> {
    let no_rows = || refused("makeresults JSON data must be an array of objects");
    let read = Doc::parse(data)
        .map_err(|error| refused(format!("makeresults data is not valid JSON: {error}")))?;
    let Doc::List(items) = read else {
        return Err(no_rows());
    };
    let mut columns: Vec<(String, Option<FieldType>)> = Vec::new();
    let mut found = Vec::new();
    for item in items {
        let Doc::Map(fields) = item else {
            return Err(no_rows());
        };
        for (name, value) in &fields {
            let kind = kind_of(value);
            match columns.iter_mut().find(|(known, _)| known == name) {
                Some((_, known)) => {
                    *known = match (known.take(), kind) {
                        (Some(left), Some(right)) => Some(wider(left, &right)),
                        (left, right) => left.or(right),
                    };
                }
                None => columns.push((name.clone(), kind)),
            }
            if columns.len() > MOST {
                return Err(refused(format!(
                    "makeresults data must not exceed {MOST} cells (rows x columns)"
                )));
            }
        }
        found.push(fields);
    }
    let mut typed = Vec::new();
    for (name, kind) in columns {
        let kind = kind.ok_or_else(|| {
            refused(format!(
                "makeresults column '{name}' has only null values; provide at least one non-null value so its type can be \
                 determined"
            ))
        })?;
        typed.push((name, kind));
    }
    if found.len().saturating_mul(typed.len()) > MOST {
        return Ok(Made {
            columns: names(typed),
            rows: vec![Vec::new(); found.len()],
        });
    }
    let rows = found.into_iter().map(|fields| {
        let values = typed.iter().map(|(name, kind)| {
            // Of a name that stands twice, the last value counts.
            let value = fields.iter().rev().find(|(known, _)| known == name);
            value.map_or(Value::Null, |(_, value)| cell(value, kind))
        });
        values.collect()
    });
    let rows = rows.collect();
    Ok(Made {
        columns: names(typed),
        rows,
    })
}

fn names(typed: Vec<(String, FieldType)>) -> Vec<Column> {
    typed
        .into_iter()
        .map(|(name, kind)| Column::plain(name, kind))
        .collect()
}

/// `value` as one of the type `kind`, which holds it.
fn cell(value: &Doc, kind: &FieldType) -> Value {
    match value {
        Doc::Null => Value::Null,
        Doc::Flag(value) if *kind == FieldType::Boolean => (*value).into(),
        Doc::Number(number) if *kind == FieldType::Long => number.clone().into(),
        Doc::Number(number) if *kind == FieldType::Float => number.as_f64().into(),
        Doc::Text(text) => text.clone().into(),
        value => value.to_string().into(),
    }
}

fn csv(data: &str) -> Result<Made, SqlError> {
    let mut lines = data
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line));
    let header = lines
        .next()
        .filter(|line| !line.trim().is_empty())
        .ok_or_else(|| refused("makeresults CSV data must start with a header line"))?;
    let mut columns: Vec<(String, FieldType)> = Vec::new();
    let mut taken = HashSet::new();
    for written in cells(header)? {
        let written = written.trim();
        let typed = match written.rsplit_once(':') {
            Some((name, kind)) if !name.is_empty() => {
                kind_named(kind.trim())?.map(|kind| (name.trim(), kind))
            }
            _ => None,
        };
        let (name, kind) = typed.unwrap_or((written, FieldType::Keyword));
        if name.is_empty() {
            return Err(refused(format!(
                "makeresults CSV header has a blank column name: {header}"
            )));
        }
        let mut free = name.to_owned();
        let mut number = 0;
        while !taken.insert(free.clone()) {
            free = format!("{name}{number}");
            number += 1;
        }
        columns.push((free, kind));
    }
    let mut rows = Vec::new();
    for line in lines.filter(|line| !line.trim().is_empty()) {
        let written = cells(line)?;
        if written.len() > columns.len() {
            return Err(refused(format!(
                "makeresults CSV row has more columns than the header: {line}"
            )));
        }
        let mut written = written.iter().map(|cell| cell.trim());
        let row = columns.iter().map(|(_, kind)| match written.next() {
            None | Some("") => Ok(Value::Null),
            Some(cell) => value_of(cell, kind),
        });
        rows.push(row.collect::<Result<Vec<_>, _>>()?);
    }
    Ok(Made {
        columns: names(columns),
        rows,
    })
}

/// The type that a header names after `:`, `None` where that is part of the name.
fn kind_named(name: &str) -> Result<Option<FieldType>, SqlError> {
    Ok(Some(match name.to_ascii_lowercase().as_str() {
        "string" => FieldType::Keyword,
        "boolean" => FieldType::Boolean,
        "int" | "integer" => FieldType::Integer,
        "long" => FieldType::Long,
        "float" => FieldType::Float,
        "double" => FieldType::Double,
        "date" | "time" | "timestamp" | "ip" | "json" => {
            return Err(refused(format!(
                "makeresults inline type '{name}' is not yet supported; use string and cast"
            )));
        }
        _ => return Ok(None),
    }))
}

fn value_of(cell: &str, kind: &FieldType) -> Result<Value, SqlError> {
    let (value, name) = match kind {
        FieldType::Boolean => {
            return ["false", "true"]
                .iter()
                .position(|word| cell.eq_ignore_ascii_case(word))
                .map(|at| (at == 1).into())
                .ok_or_else(|| {
                    refused(format!(
                        "makeresults cannot parse \"{cell}\" as boolean; expected true or false"
                    ))
                });
        }
        FieldType::Integer => {
            let whole = java_number::parse_long(cell).filter(|whole| i32::try_from(*whole).is_ok());
            (whole.map(Value::from), "INTEGER")
        }
        FieldType::Long => (java_number::parse_long(cell).map(Value::from), "LONG"),
        FieldType::Float => (java_number::parse_double(cell).map(Value::from), "FLOAT"),
        FieldType::Double => (java_number::parse_double(cell).map(Value::from), "DOUBLE"),
        _ => return Ok(cell.into()),
    };
    value.ok_or_else(|| refused(format!("makeresults cannot parse \"{cell}\" as {name}")))
}

/// The values of a line, those in `"` as they are, with `""` for `"`.
fn cells(line: &str) -> Result<Vec<String>, SqlError> {
    let mut cells = vec![String::new()];
    let mut is_quoted = false;
    let mut letters = line.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '"' if is_quoted && letters.peek() == Some(&'"') => {
                letters.next();
            }
            '"' => {
                is_quoted = !is_quoted;
                continue;
            }
            ',' if !is_quoted => {
                cells.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(cell) = cells.last_mut() {
            cell.push(letter);
        }
    }
    if is_quoted {
        return Err(refused(format!(
            "makeresults CSV data has an unterminated quoted field: {line}"
        )));
    }
    Ok(cells)
}

#[cfg(test)]
mod tests;
