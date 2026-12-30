//! The `bool` query's body.

use serde_json::Value;

use super::{Bool, Query, boost, object};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node, Pos},
    search::{given, neural_sparse::NAME, params},
    suggest,
};

// Queries nest as deep as a request may, so what is kept on the stack for each `bool` is kept small: errors and options
// are read in functions of their own.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let mut query = Box::new(Bool {
        boost: 1.0,
        ..Bool::default()
    });
    for field in object("bool", body)? {
        let clauses = match field.name.as_str() {
            "must" => &mut query.must,
            "should" => &mut query.should,
            "must_not" | "mustNot" => &mut query.must_not,
            "filter" => &mut query.filter,
            _ => {
                option(&mut query, field)?;
                continue;
            }
        };
        let items = match &field.value.kind {
            Kind::String(_) | Kind::Number(_) | Kind::Bool(_) => {
                return Err(params::refused("bool", field));
            }
            Kind::Null => &[],
            Kind::Array(items) => items.as_slice(),
            Kind::Object(_) => std::slice::from_ref(&field.value),
        };
        for (at, item) in items.iter().enumerate() {
            let after = items.get(at + 1).map_or(field.value.end, |next| next.pos);
            match clause(item, after) {
                Ok(clause) => clauses.push(clause),
                Err(err) => return Err(failed(field, item, err)),
            }
        }
    }
    Ok(Query::Bool(*query))
}

/// Reads the option `field` of `query`, which has no queries.
fn option(query: &mut Bool, field: &Field) -> Result<(), IndexError> {
    match field.name.as_str() {
        "minimum_should_match" if field.value.kind == Kind::Null => {}
        "minimum_should_match" => {
            query.minimum_should_match = Some(match field.value.to_value() {
                Value::String(text) => text,
                other => other.to_string(),
            });
        }
        "boost" => query.boost = boost("bool", &field.value)?,
        "adjust_pure_negative" => {
            given::flag(&field.value).map_err(|why| params::failed("bool", field, why))?;
        }
        "_name" => {}
        _ => return Err(suggest::unknown_field("bool", field)),
    }
    Ok(())
}

/// The error for the clause `item` of `field`, which failed with `err`.
fn failed(field: &Field, item: &Node, err: IndexError) -> IndexError {
    let pos = err.place().unwrap_or(match item.fields() {
        Some([]) => item.end,
        // OpenSearch looks one token further.
        Some([only]) if only.name == NAME => item.end,
        _ => item.pos,
    });
    let why = format!("failed to parse field [{}]", field.name);
    IndexError::x_content(pos, "bool", &why, Some(err))
}

/// The clause that `item` of a list is. OpenSearch refuses one that is no object at the token `after` it.
fn clause(item: &Node, after: Pos) -> Result<Query, IndexError> {
    match item.kind {
        Kind::Object(_) => super::parse(item),
        Kind::Array(_) => Err(IndexError::of(
            ErrorKind::IllegalStateException,
            "expected value but got [START_ARRAY]",
        )),
        _ => Err(IndexError::parsing(
            "[_na] query malformed, must start with start_object",
            after,
        )),
    }
}
