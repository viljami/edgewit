//! `_field_caps`: what each field matching a pattern is, per type, across indices (spec §4, M11).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/field-caps/>

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::{
    catalog::{IndexMeta, glob_matches},
    fields,
    mapping::FieldType,
};

/// The metadata fields every OpenSearch index has, with whether each is searchable and aggregatable, and the type
/// family OpenSearch reports for it.
const METADATA: &[(&str, &str, bool, bool)] = &[
    (
        "_data_stream_timestamp",
        "_data_stream_timestamp",
        false,
        false,
    ),
    ("_doc_count", "long", false, false),
    ("_field_names", "_field_names", true, false),
    ("_id", "_id", true, true),
    ("_ignored", "_ignored", true, false),
    ("_index", "_index", true, true),
    ("_nested_path", "_nested_path", true, false),
    ("_routing", "_routing", true, false),
    ("_seq_no", "_seq_no", true, true),
    ("_source", "_source", false, false),
    ("_version", "_version", false, false),
];

/// One field's capabilities in one index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Caps {
    family: &'static str,
    searchable: bool,
    aggregatable: bool,
}

/// The response body: the fields of `indices` whose full dotted names match one of `patterns`. With
/// `include_unmapped`, a field missing from some indices gets an `unmapped` entry for them.
#[must_use]
pub fn render(indices: &[IndexMeta], patterns: &[&str], include_unmapped: bool) -> Value {
    let mut names: Vec<&str> = indices.iter().map(|meta| meta.name.as_str()).collect();
    names.sort_unstable();
    // field -> family -> (caps, indices)
    let mut found: BTreeMap<String, BTreeMap<&'static str, (Caps, Vec<&str>)>> = BTreeMap::new();
    for meta in indices {
        for (field, caps) in index_caps(meta, patterns) {
            found
                .entry(field)
                .or_default()
                .entry(caps.family)
                .or_insert_with(|| (caps, Vec::new()))
                .1
                .push(&meta.name);
        }
    }
    let fields: Map<String, Value> = found
        .into_iter()
        .map(|(field, mut types)| {
            if include_unmapped {
                let mapped: Vec<&str> = types.values().flat_map(|(_, list)| list.clone()).collect();
                let unmapped: Vec<&str> = names
                    .iter()
                    .copied()
                    .filter(|name| !mapped.contains(name))
                    .collect();
                if !unmapped.is_empty() {
                    let caps = Caps {
                        family: "unmapped",
                        searchable: false,
                        aggregatable: false,
                    };
                    types.insert("unmapped", (caps, unmapped));
                }
            }
            let many = types.len() > 1;
            let types: Map<String, Value> = types
                .into_iter()
                .map(|(family, (caps, mut list))| {
                    list.sort_unstable();
                    let mut out = json!({
                        "type": family,
                        "searchable": caps.searchable,
                        "aggregatable": caps.aggregatable,
                    });
                    if many {
                        out["indices"] = json!(list);
                    }
                    (family.to_owned(), out)
                })
                .collect();
            (field, Value::Object(types))
        })
        .collect();
    json!({ "indices": names, "fields": fields })
}

/// The matching fields of one index: metadata fields, mapped leaves, and the objects above those leaves.
fn index_caps(meta: &IndexMeta, patterns: &[&str]) -> Vec<(String, Caps)> {
    let matches = |name: &str| patterns.iter().any(|pattern| glob_matches(pattern, name));
    let mut out: BTreeMap<String, Caps> = METADATA
        .iter()
        .filter(|(name, ..)| matches(name))
        .map(|&(name, family, searchable, aggregatable)| {
            (
                name.to_owned(),
                Caps {
                    family,
                    searchable,
                    aggregatable,
                },
            )
        })
        .collect();
    for leaf in fields::leaves(&meta.mappings) {
        if !matches(&leaf) {
            continue;
        }
        if let Some(field) = fields::lookup(&meta.mappings, &leaf) {
            out.insert(leaf.clone(), leaf_caps(field));
        }
        let mut parent = leaf.as_str();
        while let Some(dot) = parent.rfind('.') {
            parent = &parent[..dot];
            if let Some(FieldType::Object(_)) = fields::lookup(&meta.mappings, parent) {
                out.entry(parent.to_owned()).or_insert(Caps {
                    family: "object",
                    searchable: false,
                    aggregatable: false,
                });
            }
        }
    }
    out.into_iter().collect()
}

/// A mapped field's capabilities: a `text` field is searchable but has no per-document values to aggregate.
fn leaf_caps(field: &FieldType) -> Caps {
    Caps {
        family: field.name(),
        searchable: true,
        aggregatable: !matches!(field, FieldType::Text(_) | FieldType::Object(_)),
    }
}

#[cfg(test)]
mod tests;
