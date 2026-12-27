//! The query of a search on a rollup index, for the documents of a job.

use serde_json::{Map, Value, json};

use super::{
    fields::{Fields, Use},
    refused, words,
};
use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
};

/// The parameters beside the field's name in `term`, `terms` and `range`.
const SHARED: &[&str] = &["_name", "boost"];

/// `query` with the names that `fields` gives its fields.
///
/// # Errors
///
/// `illegal_argument_exception` for one that no rollup index can answer.
pub fn rewrite(query: &Node, fields: &mut Fields<'_>) -> Result<Value, IndexError> {
    let Some(kind) = query.fields().and_then(<[_]>::first) else {
        return Ok(query.to_value());
    };
    let name = kind.name.as_str();
    let body = &kind.value;
    let rewritten = match name {
        "match_all" => body.to_value(),
        "term" | "terms" => on_field(body, Use::Groups("terms"), fields),
        "range" => on_field(body, Use::AnyGroups, fields),
        "bool" => inside(body, &["must", "must_not", "should", "filter"], fields)?,
        "boosting" => inside(body, &["positive", "negative"], fields)?,
        "constant_score" => inside(body, &["filter"], fields)?,
        "dis_max" => inside(body, &["queries"], fields)?,
        "match_phrase" => {
            let mut options = body.fields().unwrap_or_default().iter();
            let mut options = options
                .find_map(|field| field.value.fields())
                .unwrap_or_default()
                .iter();
            if options.any(|option| !is_plain(&option.name, &option.value)) {
                return Err(refused(
                    "The match_phrase query is currently not supported with analyzer/slop/zero_terms_query in \
                     rollups",
                ));
            }
            on_field(body, Use::Groups("terms"), fields)
        }
        "query_string" => words::rewrite(body, fields)?,
        other => {
            return Err(refused(format!(
                "The {other} query is currently not supported in rollups"
            )));
        }
    };
    Ok(json!({ name: rewritten }))
}

/// Whether an option of a `match_phrase` has its default value, or is one that does not change what it finds.
fn is_plain(name: &str, value: &Node) -> bool {
    match name {
        "analyzer" => false,
        "slop" => value.as_text() == "0",
        "zero_terms_query" => value.as_text().eq_ignore_ascii_case("none"),
        _ => true,
    }
}

/// The body of a query that has the name of its field as a key.
fn on_field(body: &Node, wanted: Use, fields: &mut Fields<'_>) -> Value {
    let given = body.fields().unwrap_or_default().iter();
    let renamed = given.map(|field| {
        let name = if SHARED.contains(&field.name.as_str()) {
            field.name.clone()
        } else {
            fields.path(&field.name, wanted)
        };
        (name, field.value.to_value())
    });
    Value::Object(renamed.collect())
}

/// The body of a query with others under `keys`.
fn inside(body: &Node, keys: &[&str], fields: &mut Fields<'_>) -> Result<Value, IndexError> {
    let mut rewritten = Map::new();
    for field in body.fields().unwrap_or_default() {
        let value = match &field.value.kind {
            _ if !keys.contains(&field.name.as_str()) => field.value.to_value(),
            Kind::Array(queries) => {
                let queries = queries.iter().map(|query| rewrite(query, fields));
                Value::Array(queries.collect::<Result<_, _>>()?)
            }
            _ => rewrite(&field.value, fields)?,
        };
        rewritten.insert(field.name.clone(), value);
    }
    Ok(Value::Object(rewritten))
}

#[cfg(test)]
pub mod tests;
