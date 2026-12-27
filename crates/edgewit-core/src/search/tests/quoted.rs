//! `quote_field_suffix` against the hits and scores of OpenSearch 3.10.1. The compat test `quoted` holds OpenSearch and
//! Edgewit against the same list.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::*;

#[derive(Deserialize)]
struct List {
    mappings: Value,
    documents: Vec<Value>,
    /// Each with the documents that it finds and their scores.
    queries: Vec<(Value, BTreeMap<String, f64>)>,
}

#[test]
fn phrases_are_searched_in_the_fields_of_the_ending() {
    let list: List = serde_json::from_str(include_str!("quoted.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&list.mappings).unwrap();
    // Read back, the mappings have their analyzers.
    let meta = serde_json::from_value(serde_json::to_value(&meta).unwrap()).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for (id, document) in list.documents.iter().enumerate() {
        items.put(&id.to_string(), document);
    }
    items.engine.refresh("items").unwrap();

    for (query, expected) in &list.queries {
        let result = items.search(&json!({ "query": query })).unwrap();
        let found: BTreeMap<String, f64> = result
            .hits
            .iter()
            .map(|hit| {
                let id = hit["_id"].as_str().unwrap().to_owned();
                (id, hit["_score"].as_f64().unwrap())
            })
            .collect();
        let are_close = found.len() == expected.len()
            && found
                .iter()
                .zip(expected)
                .all(|((id, score), (other, expected))| {
                    id == other && (score - expected).abs() < 0.001
                });
        assert!(are_close, "{query}: {found:?} instead of {expected:?}");
    }
}
