//! A `keyword` with `index: false`, which has a column and no terms (ADR 0231).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::{Mappings, Unindexed};

/// An index of five documents in two segments that keeps `unindexed`. The last document has no value.
fn index(unindexed: Unindexed) -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    let field = json!({"type": "keyword", "index": false});
    meta.mappings =
        Mappings::parse(&json!({"properties": {"k": field, "t": {"type": "text"}}})).unwrap();
    meta.mappings.unindexed = unindexed;
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    let values = [
        json!("alpha"),
        json!(["alpine", "gamma"]),
        json!("beta"),
        json!("alpha"),
        json!(null),
    ];
    for (id, value) in values.into_iter().enumerate() {
        items.put(&id.to_string(), &json!({"k": value, "t": value}));
        if id == 2 {
            items.engine.refresh("items").unwrap();
        }
    }
    items.engine.refresh("items").unwrap();
    items
}

#[fixture]
fn bare() -> Items {
    index(Unindexed::Columns)
}

#[rstest]
#[case::term(json!({"term": {"k": {"value": "alpha", "boost": 2}}}), "03")]
#[case::term_that_no_document_has(json!({"term": {"k": {"value": "al", "boost": 2}}}), "")]
#[case::terms(json!({"terms": {"k": ["gamma", "beta", "al"], "boost": 2}}), "12")]
#[case::fuzzy(json!({"fuzzy": {"k": {"value": "alpho", "boost": 2}}}), "03")]
#[case::prefix(json!({"prefix": {"k": {"value": "al", "boost": 2}}}), "013")]
#[case::wildcard(json!({"wildcard": {"k": {"value": "*mma", "boost": 2}}}), "1")]
#[case::regexp(json!({"regexp": {"k": {"value": "alpha|beta", "boost": 2}}}), "023")]
#[case::range(json!({"range": {"k": {"gt": "alpine", "boost": 2}}}), "12")]
#[case::exists(json!({"exists": {"field": "k", "boost": 2}}), "0123")]
fn queries_find_a_keyword_without_terms(bare: Items, #[case] query: Value, #[case] expected: &str) {
    let found = bare.search(&json!({"query": query})).unwrap();
    let mut ids: Vec<&str> = found
        .hits
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids.concat(), expected);
    assert!(found.hits.iter().all(|hit| hit["_score"] == 2.0));
}

#[rstest]
fn an_explanation_names_a_document_that_matches(bare: Items) {
    let query = json!({"term": {"k": "alpha"}});
    let found = bare
        .search(&json!({"query": query, "explain": true}))
        .unwrap();
    let values: Vec<&Value> = found
        .hits
        .iter()
        .map(|hit| &hit["_explanation"]["value"])
        .collect();
    assert_eq!(values, [1.0, 1.0]);
}

#[rstest]
#[case::of_this_release(Unindexed::Columns)]
#[case::of_an_older_release_which_has_terms(Unindexed::Terms)]
fn an_index_suggests_no_keyword_without_an_index(#[case] unindexed: Unindexed) {
    let suggest = json!({"s": {"text": "alphe", "term": {"field": "k"}}});
    let found = index(unindexed)
        .search(&json!({"suggest": suggest}))
        .unwrap();
    assert_eq!(found.suggest.unwrap()["s"][0]["options"], json!([]));
}

#[rstest]
#[case::terms(json!({"terms": {"k": ["gamma", "beta"]}}), "12")]
#[case::fuzzy(json!({"fuzzy": {"k": "alpho"}}), "03")]
#[case::fuzzy_on_a_text(json!({"fuzzy": {"t": "alpho"}}), "03")]
fn an_index_of_an_older_release_finds_its_terms(#[case] query: Value, #[case] expected: &str) {
    let mut ids = index(Unindexed::Terms).ids(&json!({"query": query}));
    ids.sort();
    assert_eq!(ids.concat(), expected);
}
