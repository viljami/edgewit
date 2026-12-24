//! `rank_feature` and `rank_features` (ADR 0233), where Edgewit does not answer as OpenSearch, and over several segments.
//! The compat tests compare the rest (`rank_features.rs`).

use num_traits::AsPrimitive;
use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::Mappings;

/// Documents with the numbers 1, 2 and 6, each in a segment of its own, and one without.
#[fixture]
fn ranked() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "f": {"type": "rank_feature"},
        "s": {"type": "rank_features"},
        "al": {"type": "alias", "path": "f"},
        "als": {"type": "alias", "path": "s"},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for number in [1, 2, 6] {
        let document = json!({"f": number, "s": {"a": number, "b.c": number}});
        items.put(&number.to_string(), &document);
        items.engine.refresh("items").unwrap();
    }
    items.put("none", &json!({}));
    items.engine.refresh("items").unwrap();
    items
}

fn scores(items: &Items, query: &Value) -> Vec<(String, f32)> {
    let result = items
        .search(&json!({ "query": { "rank_feature": query } }))
        .unwrap();
    let scored = |hit: &Value| {
        let score: f32 = hit["_score"].as_f64().unwrap().as_();
        (hit["_id"].as_str().unwrap().to_owned(), score)
    };
    result.hits.iter().map(scored).collect()
}

/// The pivot is the mean of the kept bits, 3 here, over all segments.
#[rstest]
fn the_pivot_is_that_of_the_shard(ranked: Items, #[values("f", "s.a")] field: &str) {
    let found = scores(&ranked, &json!({ "field": field }));
    let ids: Vec<_> = found.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["6", "2", "1"]);
    let pivot = |(id, score): &(String, f32)| {
        let number: f32 = id.parse().unwrap();
        number / score - number
    };
    let first = pivot(&found[0]);
    assert!((2.0..3.0).contains(&first), "{first}");
    for one in &found {
        assert!((pivot(one) - first).abs() < 1e-4, "{one:?}");
    }
}

/// OpenSearch finds nothing through an alias.
#[rstest]
#[case::one("al", 3)]
#[case::named("als.a", 3)]
#[case::no_such_name("als.zz", 0)]
// OpenSearch does not find a name with a dot either.
#[case::dotted("s.b.c", 0)]
fn an_alias_is_followed(ranked: Items, #[case] field: &str, #[case] count: usize) {
    let query = json!({"field": field, "linear": {}});
    assert_eq!(scores(&ranked, &query).len(), count);
}

/// The pivot of no numbers is not a division by 0.
#[rstest]
fn a_field_without_numbers_finds_nothing(ranked: Items) {
    for id in ["1", "2", "6"] {
        ranked.put(id, &json!({}));
    }
    ranked.engine.refresh("items").unwrap();
    assert_eq!(scores(&ranked, &json!({"field": "f"})), []);
}

#[rstest]
#[case::one(json!(1), 6.0)]
#[case::more(json!(2.5), 15.0)]
fn a_boost_multiplies(ranked: Items, #[case] boost: Value, #[case] best: f32) {
    let query = json!({"field": "f", "boost": boost, "linear": {}});
    let found = scores(&ranked, &query);
    assert!((found[0].1 - best).abs() < 1e-6, "{found:?}");
}

/// Beside a query that finds fewer documents, the numbers are read of those only, in a query that asks twice too.
#[rstest]
fn numbers_add_to_the_score_of_other_queries(ranked: Items) {
    let linear = |boost: f32| json!({"rank_feature": {"field": "f", "linear": {}, "boost": boost}});
    let query = json!({"bool": {
        "must": [linear(1.0), {"ids": {"values": ["2", "6", "none"]}}],
        "should": [linear(10.0)],
    }});
    let result = ranked.search(&json!({ "query": query })).unwrap();
    let found = result.hits.iter();
    let found: Vec<_> = found
        .map(|hit| json!([hit["_id"], hit["_score"]]))
        .collect();
    assert_eq!(found, [json!(["6", 67.0]), json!(["2", 23.0])]);
}
