//! The relation of a document, in the `join` field of its index (ADR 0232).

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use super::Walk;
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::token_of,
    mapping::{Join, Relation},
};

/// The routing of a document that is checked.
#[derive(Debug, Clone, Copy)]
pub enum Routed<'a> {
    By(Option<&'a str>),
    /// It is only a part of a document, whose relation is checked when it is whole.
    Part,
}

impl Walk<'_> {
    /// Checks what the document has in `join`.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a relation that the field does not have, a child without a parent or a routing, and for more than one
    /// relation.
    pub(super) fn relation(&self, join: &Join<'_>, value: &Value) -> Result<(), IndexError> {
        let Routed::By(routing) = self.rules.routed else {
            return Ok(());
        };
        let mut seen = BTreeSet::new();
        let mut twice = None;
        let mut check = |value: &Value| {
            let relation = read(join.field, value)?;
            let fields = fields_of(join, &relation, routing)?;
            for field in fields {
                if !seen.insert(field.clone()) {
                    twice.get_or_insert(field);
                }
            }
            Ok(())
        };
        each(value, &mut check)
            .map_err(|why| IndexError::mapper_parsing("failed to parse").with_caused_by(why))?;
        let Some(field) = twice else {
            return Ok(());
        };
        Err(twice_in(&field))
    }
}

/// OpenSearch's error for a second value of `field` in a document, whose column holds one.
pub(super) fn twice_in(field: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "DocValuesField \"{field}\" appears more than once in this document (only one value is allowed per field)"
    ))
}

fn each(
    value: &Value,
    check: &mut dyn FnMut(&Value) -> Result<(), IndexError>,
) -> Result<(), IndexError> {
    match value {
        Value::Array(items) => items.iter().try_for_each(|item| each(item, check)),
        _ => check(value),
    }
}

/// The relation that `value` names, as Java reads it for the `join` field `field`.
fn read(field: &str, value: &Value) -> Result<Relation, IndexError> {
    if let Value::Object(given) = value {
        check_names(field, given)?;
    } else if !value.is_string() {
        return Err(IndexError::of(
            ErrorKind::IllegalStateException,
            format!(
                "[null] expected START_OBJECT or VALUE_STRING but was: {}",
                token_of(value)
            ),
        ));
    }
    Relation::of(value).ok_or_else(|| {
        IndexError::of(
            ErrorKind::NullPointerException,
            "Cannot invoke \"String.equals(Object)\" because \"name\" is null",
        )
    })
}

/// Refuses a text or a number in `given` under another name than the two that a relation has.
fn check_names(field: &str, given: &Map<String, Value>) -> Result<(), IndexError> {
    for (name, value) in given {
        match value {
            Value::Array(items) => {
                for item in items {
                    let item = Map::from_iter([(name.clone(), item.clone())]);
                    check_names(field, &item)?;
                }
            }
            Value::Object(inner) => check_names(field, inner)?,
            Value::String(_) if ["name", "parent"].contains(&name.as_str()) => {}
            Value::Number(_) if name == "parent" => {}
            Value::String(_) | Value::Number(_) => {
                return Err(IndexError::illegal_argument(format!(
                    "unknown field name [{name}] in join field [{field}]"
                )));
            }
            Value::Null | Value::Bool(_) => {}
        }
    }
    Ok(())
}

/// The fields that `relation` has a value in, in the order in which OpenSearch adds them.
fn fields_of(
    join: &Join<'_>,
    relation: &Relation,
    routing: Option<&str>,
) -> Result<Vec<String>, IndexError> {
    let Relation { name, parent } = relation;
    let field = join.field;
    let missing = |what: &str| {
        IndexError::illegal_argument(format!("[{what}] is missing for join field [{field}]"))
    };
    let mut fields = Vec::new();
    if let Some(of) = join.parent_of(name) {
        parent.as_ref().ok_or_else(|| missing("parent"))?;
        routing.ok_or_else(|| missing("routing"))?;
        fields.push(join.ids(of));
    }
    if join.is_parent(name) {
        fields.push(join.ids(name));
    }
    if fields.is_empty() {
        return Err(IndexError::illegal_argument(format!(
            "unknown join name [{name}] for field [{field}]"
        )));
    }
    fields.push(field.to_owned());
    Ok(fields)
}

#[cfg(test)]
mod tests;
