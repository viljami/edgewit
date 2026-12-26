//! The text of a search that a model compares the hits with: `ext.rerank.query_context`, or what that points to.

use serde_json::{Map, Value, json};

use crate::error::IndexError;

const TEXT: &str = "query_text";
const PATH: &str = "query_text_path";

/// The most characters and steps that a path has.
const LONGEST: usize = 1000;
const DEEPEST: usize = 20;

/// The text for the search `search`.
pub fn read(search: &Map<String, Value>) -> Result<String, IndexError> {
    let refused = |reason: String| Err(IndexError::illegal_argument(reason));
    let given = search.get("ext").and_then(|ext| ext.get("rerank"));
    let Some(context) = given.and_then(|given| given.get("query_context")) else {
        return refused("must specify query_context".to_owned());
    };
    let Value::Object(context) = context else {
        return refused("query_context must be a map".to_owned());
    };
    let path = match (context.get(TEXT), context.get(PATH)) {
        (Some(_), Some(_)) => {
            return refused(format!("Cannot specify both \"{TEXT}\" and \"{PATH}\""));
        }
        (None, None) => return refused(format!("Must specify either \"{TEXT}\" or \"{PATH}\"")),
        (Some(Value::String(text)), None) => return Ok(text.clone()),
        (Some(_), None) => return refused(format!("{TEXT} must be a string")),
        (None, Some(path)) => path.as_str().unwrap_or_default(),
    };
    let too_long = if path.chars().count() > LONGEST {
        Some(format!("{LONGEST} characters"))
    } else if path.split('.').count() > DEEPEST {
        Some(format!("{DEEPEST} nested fields"))
    } else {
        None
    };
    if let Some(most) = too_long {
        return refused(format!("{PATH} exceeded the maximum path length of {most}"));
    }
    match text_at(search, path) {
        Some(text) => Ok(text),
        None => refused(format!("{PATH} must point to a string field")),
    }
}

/// The text at `path` of `search`, once that is written the way OpenSearch writes it.
fn text_at(search: &Map<String, Value>, path: &str) -> Option<String> {
    let (first, rest) = path.split_once('.')?;
    let mut value = search.get(first)?.clone();
    if first == "query" {
        write_out(&mut value);
    }
    let mut found = &value;
    for step in rest.split('.') {
        found = match found {
            Value::Array(items) => items.get(step.parse::<usize>().ok()?)?,
            found => found.get(step)?,
        };
    }
    found.as_str().map(str::to_owned)
}

/// Writes out what is short in `queries`: `{"match": {"title": "text"}}` is `{"match": {"title": {"query": "text"}}}`, and
/// a clause of a `bool` is a list.
fn write_out(queries: &mut Value) {
    let queries = match queries {
        Value::Array(queries) => return queries.iter_mut().for_each(write_out),
        Value::Object(queries) => queries,
        _ => return,
    };
    for (name, options) in queries {
        let long = match name.as_str() {
            "match" | "match_phrase" | "match_phrase_prefix" | "match_bool_prefix" => "query",
            "term" | "prefix" | "fuzzy" | "regexp" => "value",
            "wildcard" => "wildcard",
            "must" | "should" | "filter" | "must_not" if options.is_object() => {
                write_out(options);
                *options = json!([options]);
                continue;
            }
            _ => {
                write_out(options);
                continue;
            }
        };
        for (_, given) in options.as_object_mut().into_iter().flatten() {
            if !given.is_object() {
                *given = json!({long: given});
            } else if let Some(value) = given.get_mut("value")
                && name == "wildcard"
            {
                *given = json!({long: value});
            }
        }
    }
}

#[cfg(test)]
mod tests;
