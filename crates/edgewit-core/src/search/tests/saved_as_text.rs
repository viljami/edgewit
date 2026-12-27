//! Saved queries on fields that the index does not have, with `index.percolator.map_unmapped_fields_as_text` (ADR 0291).
//! The compat test `percolate_as_text` holds OpenSearch and Edgewit against the same list.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::*;
use crate::{
    document::{Rules, check},
    error::told::told,
    settings::IndexSettings,
};

const LIST: &str = include_str!("saved_as_text.json");

#[derive(Deserialize)]
struct Group {
    settings: Value,
    mappings: Value,
    /// Each with the error of saving it, if any.
    queries: BTreeMap<String, (Value, String)>,
    /// Each with the queries that match it and their scores.
    documents: Vec<(Value, BTreeMap<String, f64>)>,
}

fn index(settings: &Value, mappings: &Value) -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(mappings).unwrap();
    meta.settings = IndexSettings::parse(settings).unwrap();
    // Read back, the mappings have what the settings say of them.
    let meta = serde_json::from_value(serde_json::to_value(&meta).unwrap()).unwrap();
    engine.catalog().create(meta).unwrap();
    Items { dir, engine }
}

/// Saves `query` as `id`, and returns the error, if any.
fn save(items: &Items, id: &str, query: &Value) -> String {
    let source = json!({ "q": query });
    let meta = items.engine.index("items").unwrap();
    match check(&Rules::of(&meta), id, source.as_object().unwrap()) {
        Ok(()) => {
            items.put(id, &source);
            String::new()
        }
        Err(error) => told(&error),
    }
}

/// The queries that match `document`, and their scores.
fn matched(items: &Items, document: &Value) -> BTreeMap<String, f64> {
    let query = json!({"percolate": {"field": "q", "document": document}});
    let result = items.search(&json!({"size": 100, "query": query})).unwrap();
    let hits = result.hits.iter().map(|hit| {
        let id = hit["_id"].as_str().unwrap().to_owned();
        (id, hit["_score"].as_f64().unwrap())
    });
    hits.collect()
}

fn are_close(one: &BTreeMap<String, f64>, other: &BTreeMap<String, f64>) -> bool {
    let mut pairs = one.iter().zip(other);
    one.len() == other.len()
        && pairs.all(|((id, one), (other_id, other))| id == other_id && (one - other).abs() < 0.001)
}

#[test]
fn saved_queries_match_as_in_opensearch() {
    let groups: Vec<Group> = serde_json::from_str(LIST).unwrap();
    let mut others = Vec::new();
    for group in groups {
        let items = index(&group.settings, &group.mappings);
        for (id, (query, expected)) in &group.queries {
            let said = save(&items, id, query);
            if said != *expected {
                others.push(format!("{query}\n  {expected}\n  {said}"));
            }
        }
        items.engine.refresh("items").unwrap();
        for (document, expected) in &group.documents {
            let found = matched(&items, document);
            if !are_close(&found, expected) {
                others.push(format!("{document}\n  {expected:?}\n  {found:?}"));
            }
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}
