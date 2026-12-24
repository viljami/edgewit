//! `constant_keyword` and `token_count` (ADR 0226), where Edgewit does not answer as OpenSearch. The compat tests compare the
//! rest (`small_field_types.rs`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::Mappings;

#[fixture]
fn constants() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "env": {"type": "constant_keyword", "value": "prod"},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    items.put("said", &json!({"env": "prod"}));
    items.put("silent", &json!({}));
    items.engine.refresh("items").unwrap();
    items
}

/// OpenSearch refuses `fuzzy` and `collapse`.
#[rstest]
#[case::term(json!({"term": {"env": "prod"}}), 2)]
#[case::another(json!({"term": {"env": "test"}}), 0)]
#[case::fuzzy(json!({"fuzzy": {"env": "prods"}}), 2)]
#[case::exists(json!({"exists": {"field": "env"}}), 2)]
fn every_document_has_the_value(constants: Items, #[case] query: Value, #[case] count: usize) {
    assert_eq!(constants.ids(&json!({ "query": query })).len(), count);
}

#[rstest]
fn a_constant_puts_all_documents_in_one_group(constants: Items) {
    let body = json!({"collapse": {"field": "env"}});
    assert_eq!(constants.ids(&body).len(), 1);
}

/// OpenSearch sorts by the name of the index.
#[rstest]
fn a_sort_reads_the_value(constants: Items) {
    let result = constants.search(&json!({"sort": ["env"]})).unwrap();
    let keys: Vec<_> = result.hits.iter().map(|hit| hit["sort"].clone()).collect();
    assert_eq!(keys, [json!(["prod"]), json!(["prod"])]);
}
