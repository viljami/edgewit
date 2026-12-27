//! The `bool` query's body.

use serde_json::Value;

use super::{Bool, Query, boost, object};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Kind, Node, Pos},
    search::{given, neural_sparse::NAME, params},
    suggest,
};

pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let mut query = Bool {
        boost: 1.0,
        ..Bool::default()
    };
    for field in object("bool", body)? {
        let clauses = match field.name.as_str() {
            "must" => &mut query.must,
            "should" => &mut query.should,
            "must_not" | "mustNot" => &mut query.must_not,
            "filter" => &mut query.filter,
            "minimum_should_match" if field.value.kind == Kind::Null => continue,
            "minimum_should_match" => {
                query.minimum_should_match = Some(match field.value.to_value() {
                    Value::String(text) => text,
                    other => other.to_string(),
                });
                continue;
            }
            "boost" => {
                query.boost = boost("bool", &field.value)?;
                continue;
            }
            "adjust_pure_negative" => {
                given::flag(&field.value).map_err(|why| params::failed("bool", field, why))?;
                continue;
            }
            "_name" => continue,
            _ => {
                return Err(suggest::unknown_field("bool", field));
            }
        };
        if let Kind::String(_) | Kind::Number(_) | Kind::Bool(_) = field.value.kind {
            return Err(params::refused("bool", field));
        }
        let items = match &field.value.kind {
            Kind::Null => &[],
            Kind::Array(items) => items.as_slice(),
            _ => std::slice::from_ref(&field.value),
        };
        for (at, item) in items.iter().enumerate() {
            let after = items.get(at + 1).map_or(field.value.end, |next| next.pos);
            clauses.push(clause(item, after).map_err(|err| {
                let pos = err.place().unwrap_or(match item.fields() {
                    Some([]) => item.end,
                    // OpenSearch looks one token further.
                    Some([only]) if only.name == NAME => item.end,
                    _ => item.pos,
                });
                IndexError::x_content(
                    pos,
                    "bool",
                    &format!("failed to parse field [{}]", field.name),
                    Some(err),
                )
            })?);
        }
    }
    Ok(Query::Bool(query))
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
