//! The mapping of single fields, as `GET /{index}/_mapping/field/{fields}` shows it (ADR 0206).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-field-mapping/>

use serde_json::{Map, Value, json};

use super::{Skips, join, typing};
use crate::catalog::glob_matches;

pub mod defaults;

use defaults::{filled, of_derived};

/// The metadata fields every index with a mapping has.
const METADATA: &[&str] = &[
    "_data_stream_timestamp",
    "_doc_count",
    "_feature",
    "_field_names",
    "_id",
    "_ignored",
    "_index",
    "_nested_path",
    "_routing",
    "_seq_no",
    "_source",
    "_version",
];

/// The metadata field that an index with a `join` field has.
const PARENT_JOIN: &str = "_parent_join";

/// The fields of `mappings`, as `GET /{index}/_mapping` shows them, whose full name matches one of `patterns`, each
/// with its full name and its definition under the last part of that name. Objects are no fields, and `_all` names
/// none. A metadata field has a definition where the index sets one, and an index without a mapping has none. With `defaults`
/// each definition has the parameters that it does not set too.
#[must_use]
pub fn matching(
    mappings: &Value,
    patterns: &[&str],
    defaults: Option<Skips>,
) -> Map<String, Value> {
    let mut out = Map::new();
    if mappings.as_object().is_none_or(Map::is_empty) {
        return out;
    }
    let mut add = |path: &str, name: &str, definition: Option<&Value>| {
        let matches = |pattern: &&str| *pattern != "_all" && glob_matches(pattern, path);
        if patterns.iter().any(matches) {
            let shown = definition.map(|set| match defaults {
                Some(_) if mappings["derived"][path].is_object() => of_derived(set),
                Some(skips) => filled(set, skips),
                None => set.clone(),
            });
            let mapping = shown.map_or_else(|| json!({}), |shown| json!({ name: shown }));
            let shown = json!({ "full_name": path, "mapping": mapping });
            out.insert(path.to_owned(), shown);
        }
    };
    for name in METADATA {
        add(name, name, mappings.get(name));
    }
    for (name, definition) in mappings["derived"].as_object().into_iter().flatten() {
        add(name, name, Some(definition));
    }
    if let Some(properties) = mappings["properties"].as_object() {
        walk(properties, "", &mut add);
    }
    out
}

/// Calls `add` with the path, the name and the definition of every field in `properties`, sub-fields included.
fn walk(
    properties: &Map<String, Value>,
    prefix: &str,
    add: &mut impl FnMut(&str, &str, Option<&Value>),
) {
    for (name, definition) in properties {
        let path = format!("{prefix}{name}");
        let inside = format!("{path}.");
        if let Some(inner) = definition["properties"].as_object() {
            walk(inner, &inside, add);
        } else if !matches!(definition["type"].as_str(), Some("object" | "nested")) {
            add(&path, name, Some(definition));
        }
        if definition["type"] == join::JOIN {
            let shown = json!({ "type": "parent_join", "index": false, "doc_values": false });
            add(PARENT_JOIN, PARENT_JOIN, Some(&shown));
        }
        for path in join::shown_parents(&path, definition) {
            add(&path, &path, Some(&json!({ "type": join::PARENT })));
        }
        for (part, definition) in typing::shown_parts(definition) {
            let path = format!("{inside}{part}");
            // OpenSearch shows the full name twice.
            add(&path, &path, Some(&definition));
        }
        if let Some(fields) = definition["fields"].as_object() {
            walk(fields, &inside, add);
        }
    }
}

#[cfg(test)]
mod tests;
