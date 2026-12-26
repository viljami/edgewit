//! The queries inside a query, as OpenSearch's processors come across them.

use serde_json::{Map, Value};

/// Calls `see` with the type and the options of `query` and of the queries inside it that a document must match; with
/// `any` also of those that it may match or must not.
///
/// As in OpenSearch, the walk sees the two queries of a `boosting` and the one of a `span_multi`, and not what is inside
/// them.
pub(super) fn visit(query: &Value, any: bool, see: &mut impl FnMut(&str, &Map<String, Value>)) {
    walk(query, any, true, see);
}

fn walk(query: &Value, any: bool, deep: bool, see: &mut impl FnMut(&str, &Map<String, Value>)) {
    let Some((kind, Value::Object(options))) =
        query.as_object().and_then(|query| query.iter().next())
    else {
        return;
    };
    see(kind, options);
    if !deep {
        return;
    }
    // The option that holds queries, whether a document must match them, and whether the walk goes on inside them.
    let inside: &[(&str, bool, bool)] = match kind.as_str() {
        "bool" => &[
            ("must", true, true),
            ("filter", true, true),
            ("should", false, true),
            ("must_not", false, true),
        ],
        "constant_score" => &[("filter", true, true)],
        "nested" | "function_score" => &[("query", true, true)],
        "hybrid" => &[("queries", true, true)],
        "dis_max" => &[("queries", false, true)],
        "boosting" => &[("positive", true, false), ("negative", false, false)],
        "span_multi" => &[("match", true, false)],
        _ => &[],
    };
    for (option, must, deep) in inside {
        if !must && !any {
            continue;
        }
        match options.get(*option) {
            Some(Value::Array(queries)) => {
                for query in queries {
                    walk(query, any, *deep, see);
                }
            }
            Some(query) => walk(query, any, *deep, see),
            None => {}
        }
    }
}
