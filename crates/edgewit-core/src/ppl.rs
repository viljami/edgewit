//! OpenSearch's PPL (ADR 0048): a pipeline of commands over an index expression (`source=logs | where ... | stats
//! ... by ...`), run as searches with the SQL engine's translation (ADR 0046, ADR 0047), and the rest of the
//! pipeline on the rows, answered as OpenSearch's SQL plugin answers PPL.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/ppl/index/>

use edgewit_learn::Fault;
use serde_json::{Value, json};

use crate::{
    error::java_name,
    mapping::FieldType,
    sql::{Failure, SqlError, kind::Kind, rows::Column},
};

pub mod command;
pub mod explain;
pub mod made;
pub mod metrics;
pub mod parser;
pub mod plan;
pub mod subsearch;
pub mod table;
pub mod terms;
mod times;

/// A query that does not parse, at `token` (`<EOF>` at the end), with the query up to it.
#[must_use]
pub fn syntax(token: &str, before: &str) -> SqlError {
    SqlError {
        status: 400,
        kind: "SyntaxCheckException".to_owned(),
        reason: "Invalid Query".to_owned(),
        details: format!(
            "[{token}] is not a valid term at this part of the query: '{before}' <-- HERE."
        ),
    }
}

/// A field the rows do not have.
#[must_use]
pub fn field_not_found(name: &str) -> SqlError {
    illegal(format!("Field [{name}] not found."))
}

/// A command given what it does not take, with `kind` as Java's exception.
#[must_use]
pub fn refused(kind: &str, message: impl Into<String>) -> SqlError {
    let message = message.into();
    SqlError {
        status: 400,
        kind: kind.to_owned(),
        reason: message.clone(),
        details: message,
    }
}

/// A command given an argument that it does not take.
#[must_use]
pub fn illegal(message: impl Into<String>) -> SqlError {
    refused("IllegalArgumentException", message)
}

/// Why an algorithm cannot learn from the rows (ADR 0484).
#[must_use]
pub fn failed(fault: Fault) -> SqlError {
    let reason = if fault.status < 500 {
        "Invalid Query"
    } else {
        "There was internal problem at backend"
    };
    SqlError {
        status: fault.status,
        kind: java_name(fault.kind),
        reason: reason.to_owned(),
        details: match fault.cause {
            Some(cause) => format!("{}: {cause}", fault.reason),
            None => fault.reason,
        },
    }
}

/// What Edgewit's PPL does not do yet (400, "not supported by Edgewit").
#[must_use]
pub fn unsupported(what: &str) -> SqlError {
    SqlError {
        status: 400,
        kind: "UnsupportedOperationException".to_owned(),
        reason: "Invalid Query".to_owned(),
        details: format!("{what} is not supported by Edgewit yet"),
    }
}

/// An error of the search the query ran as.
#[must_use]
pub fn engine(error: &Failure) -> SqlError {
    SqlError {
        status: error.status,
        kind: java_name(&error.kind),
        reason: error.reason.clone(),
        details: error.reason.clone(),
    }
}

/// The PPL type name of a field type.
#[must_use]
pub fn type_name(kind: &Kind) -> &'static str {
    let field = match kind {
        Kind::Field(field) => field,
        Kind::Parts => return "array",
        kind => return kind.name(),
    };
    match field {
        FieldType::Keyword | FieldType::Text(_) => "string",
        FieldType::Long => "bigint",
        FieldType::Integer => "int",
        FieldType::Short => "smallint",
        FieldType::Byte => "tinyint",
        FieldType::Date(_) | FieldType::DateNanos(_) => "timestamp",
        FieldType::Object(_) => "struct",
        FieldType::Knn(_) => "array",
        other => other.name(),
    }
}

/// The `jdbc` answer: the columns' names and PPL types, and the rows.
#[must_use]
pub fn jdbc(columns: &[Column], rows: &[Vec<Value>]) -> Value {
    let schema: Vec<Value> = columns
        .iter()
        .map(|column| json!({"name": column.name, "type": type_name(&column.kind)}))
        .collect();
    json!({"schema": schema, "datarows": rows, "total": rows.len(), "size": rows.len()})
}

#[cfg(test)]
mod tests;
