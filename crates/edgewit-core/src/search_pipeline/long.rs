//! Searches as OpenSearch writes them, for the paths of processors.

use serde_json::{Value, json};

/// Writes out what is short in `queries`: `{"match": {"title": "text"}}` is `{"match": {"title": {"query": "text"}}}`, and
/// a clause of a `bool` is a list.
pub fn write_out(queries: &mut Value) {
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
