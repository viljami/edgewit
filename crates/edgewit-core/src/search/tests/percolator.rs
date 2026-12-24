//! `percolate` (ADR 0238) over several segments, and where Edgewit does not answer as OpenSearch. The compat tests compare
//! the rest (`percolate.rs`, `percolator.rs`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::Mappings;

/// Saved queries for `k: a` (`1` and `2`) and `k: b` (`3`), each in a segment of its own.
#[fixture]
fn saved() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "q": {"type": "percolator"}, "al": {"type": "alias", "path": "q"}, "k": {"type": "keyword"},
        "t": {"type": "text"}, "o": {"properties": {"q": {"type": "percolator"}}},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for (id, word) in [("1", "a"), ("2", "a"), ("3", "b")] {
        items.put(id, &json!({"q": {"term": {"k": word}}}));
        items.engine.refresh("items").unwrap();
    }
    items
}

/// The hits of `documents`, their ids and slots.
fn found(items: &Items, field: &str, documents: &Value) -> Vec<Value> {
    let query = json!({"percolate": {"field": field, "documents": documents}});
    let result = items.search(&json!({"query": query, "sort": ["_id"]}));
    let hits = result.unwrap().hits.into_iter();
    hits.map(|hit| json!([hit["_id"], hit["fields"]["_percolator_document_slot"]]))
        .collect()
}

#[rstest]
#[case::one(json!([{"k": "a"}]), &[json!(["1", [0]]), json!(["2", [0]])])]
#[case::more(json!([{"k": "b"}, {"k": "a"}, {}, {"k": ["a", "b"]}]), &[json!(["1", [1, 3]]), json!(["2", [1, 3]]), json!(["3", [0, 3]])])]
#[case::none(json!([{"k": "c"}]), &[])]
fn every_segment_is_searched(saved: Items, #[case] documents: Value, #[case] hits: &[Value]) {
    assert_eq!(found(&saved, "q", &documents), hits);
}

#[rstest]
fn a_query_that_changed_is_found_as_it_is_now(saved: Items) {
    saved.put("1", &json!({"q": {"term": {"k": "b"}}}));
    saved.put("2", &json!({}));
    saved.engine.refresh("items").unwrap();
    assert_eq!(found(&saved, "q", &json!([{"k": "a"}])), [] as [Value; 0]);
    assert_eq!(
        found(&saved, "q", &json!([{"k": "b"}])),
        [json!(["1", [0]]), json!(["3", [0]])]
    );
}

#[rstest]
fn an_alias_and_a_field_of_an_object_are_followed(saved: Items) {
    saved.put("4", &json!({"o": {"q": {"match": {"t": "fox"}}}}));
    saved.put("5", &json!({"o.q": {"match": {"t": "tree"}}}));
    saved.engine.refresh("items").unwrap();
    let documents = json!([{"k": "b", "t": "a fox"}, {"t": "a tree"}]);
    assert_eq!(found(&saved, "al", &documents), [json!(["3", [0]])]);
    assert_eq!(
        found(&saved, "o.q", &documents),
        [json!(["4", [0]]), json!(["5", [1]])]
    );
}

/// OpenSearch finds only the queries that it could take words from.
#[rstest]
fn exists_finds_every_saved_query(saved: Items) {
    saved.put("4", &json!({"q": {"match_all": {}}}));
    saved.put("5", &json!({"k": "a"}));
    saved.engine.refresh("items").unwrap();
    let result = saved.search(&json!({"query": {"exists": {"field": "q"}}}));
    assert_eq!(result.unwrap().total, Some((4, true)));
}

#[rstest]
fn an_explanation_names_the_query(saved: Items) {
    let query = json!({"percolate": {"field": "q", "document": {"k": "a"}, "boost": 3}});
    let result = saved.search(&json!({"query": query, "explain": true, "sort": ["_id"]}));
    assert_eq!(
        result.unwrap().hits[0]["_explanation"],
        json!({"value": 1.0, "description": "PercolateQuery", "details": []})
    );
}
