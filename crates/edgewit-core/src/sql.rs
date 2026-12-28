//! OpenSearch's SQL (ADR 0046): `SELECT` statements over an index expression, run as searches, answered as
//! OpenSearch's SQL plugin answers them.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/index/>

use serde_json::{Value, json};

use crate::error::java_name;

pub mod catalog;
pub mod cursor;
pub mod dsl;
pub mod explain;
pub mod expression;
pub mod filter;
pub mod format;
pub mod grouped;
pub mod join;
pub mod kind;
pub mod lexer;
pub mod limits;
pub mod memory;
pub mod parser;
pub mod rows;
pub mod scan;
pub mod subquery;

/// An error as the SQL plugin answers it: a status, `type`, `reason` and `details`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlError {
    pub status: u16,
    pub kind: String,
    pub reason: String,
    pub details: String,
}

/// Why a statement's search failed: the cause of an error answer of `_search`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub status: u16,
    /// As the answer's `type`: `index_not_found_exception`.
    pub kind: String,
    pub reason: String,
    pub index: Option<String>,
}

impl Failure {
    /// The failure that `body`, answered with `status`, tells of: what its shards failed for when all of them did.
    #[must_use]
    pub fn of(status: u16, body: &Value) -> Self {
        let error = &body["error"];
        let is_of_shards = error["type"] == "search_phase_execution_exception";
        // A search that failed while its shards' answers were put together has no root cause, only what caused it.
        let cause = [&error["root_cause"][0], &error["caused_by"]]
            .into_iter()
            .find(|cause| is_of_shards && cause.is_object())
            .unwrap_or(error);
        let text = |name: &str| cause[name].as_str().map(str::to_owned);
        Self {
            status,
            kind: text("type").unwrap_or_default(),
            reason: text("reason").unwrap_or_default(),
            index: text("index"),
        }
    }
}

impl SqlError {
    fn invalid(kind: &str, details: String) -> Self {
        Self {
            status: 400,
            kind: kind.to_owned(),
            reason: "Invalid SQL query".to_owned(),
            details,
        }
    }

    /// A token out of place, and the position just after it.
    #[must_use]
    pub fn parser(token: &str, position: usize) -> Self {
        Self::invalid(
            "ParserException",
            format!("ERROR. token : {token}, pos : {position}"),
        )
    }

    /// A statement that ends early.
    #[must_use]
    pub fn eof() -> Self {
        Self::invalid("EOFParserException", "EOF".to_owned())
    }

    /// A statement that is no query.
    #[must_use]
    pub fn not_a_query(sql: &str) -> Self {
        Self::invalid(
            "SQLFeatureNotSupportedException",
            format!("Query must start with SELECT, DELETE, SHOW or DESCRIBE: {sql}"),
        )
    }

    /// A statement that reads well but means nothing on the index, such as an unknown field.
    #[must_use]
    pub fn semantic(details: impl Into<String>) -> Self {
        Self::invalid("SemanticCheckException", details.into())
    }

    /// A field the index does not have.
    #[must_use]
    pub fn unknown_field(name: &str) -> Self {
        Self::semantic(format!(
            "can't resolve Symbol(namespace=FIELD_NAME, name={name}) in type env"
        ))
    }

    /// A name that fields of several tables have.
    #[must_use]
    pub fn ambiguous(name: &str) -> Self {
        Self::engine(&Failure {
            status: 400,
            kind: "verification_exception".to_owned(),
            reason: format!("Field name [{name}] is ambiguous"),
            index: None,
        })
    }

    /// A request the SQL plugin refuses before reading the statement, such as an unknown `format`.
    #[must_use]
    pub fn illegal_argument(details: impl Into<String>) -> Self {
        Self::invalid("IllegalArgumentException", details.into())
    }

    /// What the SQL plugin fails on while it runs a statement (500).
    #[must_use]
    pub fn internal(kind: &str, details: String) -> Self {
        Self {
            status: 500,
            kind: kind.to_owned(),
            reason: "There was internal problem at backend".to_owned(),
            details,
        }
    }

    /// What Edgewit's SQL does not do yet (400, "not supported by Edgewit").
    #[must_use]
    pub fn unsupported(what: &str) -> Self {
        Self::invalid(
            "SQLFeatureNotSupportedException",
            format!("{what} is not supported by Edgewit yet"),
        )
    }

    /// An error of the search the statement ran as, as the SQL plugin wraps it.
    #[must_use]
    pub fn engine(error: &Failure) -> Self {
        let kind = java_name(&error.kind);
        let index = error
            .index
            .as_deref()
            .map(|index| format!("[{index}] "))
            .unwrap_or_default();
        Self {
            status: error.status,
            reason: format!("Error occurred in OpenSearch engine: {}", error.reason),
            details: format!(
                "{index}{kind}[{}]\nFor more details, please send request for Json format to see the raw response from OpenSearch engine.",
                error.reason
            ),
            kind,
        }
    }

    /// The answer's body.
    #[must_use]
    pub fn render(&self) -> Value {
        json!({
            "error": {"reason": self.reason, "details": self.details, "type": self.kind},
            "status": self.status,
        })
    }
}

#[cfg(test)]
mod tests;
