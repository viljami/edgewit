//! `half_float` and `scaled_float`: what is found, sorted and shown is the number as the field rounds it (ADR 0176).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::Mappings;

/// Four documents with the same number in `h`, a `half_float`, and in `s`, a `scaled_float` of hundredths.
#[fixture]
fn decimals() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "h": {"type": "half_float"}, "s": {"type": "scaled_float", "scaling_factor": 100},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for (id, value) in [("1", 0.1), ("2", 1.005), ("3", 79.99), ("4", -2.5)] {
        items.put(id, &json!({"h": value, "s": value}));
    }
    items.engine.refresh("items").unwrap();
    items
}

#[rstest]
#[case::half_term(json!({"term": {"h": 79.99}}), &["3"])]
#[case::half_term_of_what_it_rounds_to(json!({"term": {"h": 80}}), &["3"])]
#[case::half_terms(json!({"terms": {"h": [0.1, "1.005"]}}), &["1", "2"])]
#[case::half_range_is_not_rounded(json!({"range": {"h": {"gte": 0.1}}}), &["2", "3"])]
#[case::scaled_term(json!({"term": {"s": 1.004}}), &["2"])]
#[case::scaled_terms(json!({"terms": {"s": [0.1, "79.99"]}}), &["1", "3"])]
#[case::scaled_range_is_rounded(json!({"range": {"s": {"gt": 79.986}}}), &[])]
#[case::scaled_range(json!({"range": {"s": {"gte": 0.1, "lt": 79.99}}}), &["1", "2"])]
fn queries_round_as_the_field_does(
    decimals: Items,
    #[case] query: Value,
    #[case] expected: &[&str],
) {
    let mut ids = decimals.ids(&json!({"query": query}));
    ids.sort();
    assert_eq!(ids, expected);
}

#[rstest]
#[case::term(json!({"term": {"h": 70000}}), "70000.0")]
#[case::range(json!({"range": {"h": {"gt": -65520}}}), "-65520.0")]
fn a_half_float_is_not_searched_for_more_than_it_holds(
    decimals: Items,
    #[case] query: Value,
    #[case] shown: &str,
) {
    let error = decimals.search(&json!({"query": query})).unwrap_err();
    let cause = error.detail.unwrap().cause.unwrap();
    assert_eq!(
        cause.reason,
        format!(
            "failed to create query: [half_float] supports only finite values, but got [{shown}]"
        )
    );
}

#[rstest]
#[case::half("h", json!([[80.0], [1.004_882_8], [0.099_975_586], [-2.5]]))]
#[case::scaled("s", json!([[79.99], [1.0], [0.1], [-2.5]]))]
fn sorts_give_the_rounded_numbers(decimals: Items, #[case] field: &str, #[case] expected: Value) {
    let found = decimals
        .search(&json!({"sort": [{field: "desc"}]}))
        .unwrap();
    let sorts: Vec<&Value> = found.hits.iter().map(|hit| &hit["sort"]).collect();
    assert_eq!(json!(sorts), expected);
}

#[rstest]
#[case::decay(json!({"gauss": {"FIELD": {"origin": 80, "scale": 1, "decay": 0.5}}}), "3")]
#[case::factor(json!({"field_value_factor": {"field": "FIELD", "modifier": "square"}}), "3")]
fn functions_score_by_the_number(
    decimals: Items,
    #[case] function: Value,
    #[case] best: &str,
    #[values("h", "s")] field: &str,
) {
    let function = function.to_string().replace("FIELD", field);
    let function: Value = serde_json::from_str(&function).unwrap();
    let ids = decimals.ids(&json!({"query": {"function_score": function}}));
    assert_eq!(ids[0], best);
}

#[rstest]
fn slices_share_the_documents(decimals: Items, #[values("h", "s")] field: &str) {
    let mut ids = Vec::new();
    for id in 0..2 {
        let slice = json!({"field": field, "id": id, "max": 2});
        ids.extend(decimals.ids(&json!({"slice": slice, "size": 10})));
    }
    ids.sort();
    assert_eq!(ids, ["1", "2", "3", "4"]);
}
