//! `composite` and `multi_terms` over more values than one answer may hold (ADR 0242).

use rstest::{fixture, rstest};
use serde_json::{Map, Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::Mappings;

/// One document of 300 numbers in `a` and in `b`: 90,000 pairs, more than `search.max_buckets`.
#[fixture]
fn pairs() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    let long = json!({"type": "long"});
    meta.mappings = Mappings::parse(&json!({"properties": {"a": long, "b": long}})).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    let numbers: Vec<u32> = (0..300).collect();
    items.put("1", &json!({"a": numbers, "b": numbers}));
    items.engine.refresh("items").unwrap();
    items
}

fn answer(items: &Items, agg: &Value) -> Map<String, Value> {
    let body = json!({"size": 0, "aggs": {"x": agg}});
    let mut found = items.search(&body).unwrap().aggregations.unwrap();
    match found["x"].take() {
        Value::Object(answer) => answer,
        other => panic!("{other}"),
    }
}

#[rstest]
#[case::to_the_last(json!({"a": 299, "b": 297}), &[json!({"a": 299, "b": 298}), json!({"a": 299, "b": 299})])]
#[case::past_the_limit_of_an_answer(
    json!({"a": 250, "b": 299}),
    &[json!({"a": 251, "b": 0}), json!({"a": 251, "b": 1}), json!({"a": 251, "b": 2})],
)]
fn the_pages_of_a_composite_reach_every_pair(
    pairs: Items,
    #[case] after: Value,
    #[case] expected: &[Value],
) {
    let sources = json!([{"a": {"terms": {"field": "a"}}}, {"b": {"terms": {"field": "b"}}}]);
    let page = answer(
        &pairs,
        &json!({"composite": {"size": 3, "sources": sources, "after": after}}),
    );
    let keys: Vec<Value> = page["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|bucket| bucket["key"].clone())
        .collect();
    assert_eq!(keys, expected);
}

#[rstest]
fn the_rest_of_multi_terms_counts_every_pair(pairs: Items) {
    let terms = json!([{"field": "a"}, {"field": "b"}]);
    let found = answer(&pairs, &json!({"multi_terms": {"terms": terms, "size": 1}}));
    assert_eq!(found["sum_other_doc_count"], 89_999);
    assert_eq!(found["buckets"][0]["key"], json!([0, 0]));
}
