//! Fields of ranges (ADR 0224). The compat tests compare them with OpenSearch (`range_fields.rs`, `range_field_queries.rs`);
//! these are what Edgewit refuses where OpenSearch fails, and what its own way to find them decides.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{Filters, IndexMeta, Items, open};
use crate::{
    json_tree,
    mapping::Mappings,
    search::{explain::explain, query},
};

#[fixture]
fn ranged() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "i": {"type": "integer_range", "boost": 3},
        "columns": {"type": "integer_range", "index": false},
        "index": {"type": "integer_range", "doc_values": false},
        "neither": {"type": "integer_range", "index": false, "doc_values": false},
        "l": {"type": "long_range"},
        "t": {"type": "date_range"},
        "p": {"type": "ip_range"},
        "also": {"type": "alias", "path": "i"},
        "lax": {"type": "integer_range", "ignore_malformed": true},
        "n": {"type": "long"},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    let few = json!({"gte": 1, "lte": 10});
    items.put(
        "one",
        &json!({
            "i": few, "columns": few, "index": few, "neither": few, "n": 5,
            "t": {"gte": "2020-01-10", "lt": "2020-02-01"}, "p": "10.0.0.0/8",
        }),
    );
    items.put(
        "two",
        &json!({"i": [{"gte": 30, "lte": 40}, {"gte": 3, "lte": 4}, {"gte": 30, "lte": 40}]}),
    );
    items.engine.refresh("items").unwrap();
    // A second segment.
    items.put("high", &json!({"i": {"gt": 40}}));
    items.put("none", &json!({"n": 1}));
    items.engine.refresh("items").unwrap();
    items
}

fn found(items: &Items, query: &Value) -> Vec<String> {
    let mut ids = items.ids(&json!({ "query": query }));
    ids.sort();
    ids
}

fn why(items: &Items, body: &Value) -> String {
    let error = items.search(body).unwrap_err();
    let cause = error.detail.and_then(|detail| detail.cause);
    cause.map_or(error.reason, |cause| cause.reason)
}

#[rstest]
#[case::meets(json!({"gte": 10, "lte": 20}), &["one"])]
#[case::meets_the_last_of_several(json!({"gte": 40, "lte": 40}), &["two"])]
#[case::meets_nothing(json!({"gt": 10, "lt": 30}), &[])]
#[case::nothing_between(json!({"gt": 10, "lt": 11}), &[])]
#[case::two_segments(json!({"gte": 40}), &["high", "two"])]
#[case::none_above(json!({"lt": 1}), &[])]
#[case::holds_one(json!({"gte": 1, "lte": 9, "relation": "within"}), &["two"])]
#[case::lies_in_one(json!({"gte": 3, "lte": 5, "relation": "contains"}), &["one"])]
#[case::from_and_to(json!({"from": 10, "to": 30}), &["one", "two"])]
#[case::not_from(json!({"from": 10, "to": 30, "include_lower": false}), &["two"])]
#[case::not_to(json!({"from": 10, "to": 30, "include_upper": false}), &["one"])]
#[case::said_to_meet(json!({"gte": 40, "lte": 40, "relation": "INTERSECTS"}), &["two"])]
#[case::without_bounds(json!({}), &["high", "one", "two"])]
#[case::without_bounds_in_no_range(json!({"relation": "contains"}), &["high", "one", "two"])]
fn a_range_finds_ranges(ranged: Items, #[case] range: Value, #[case] expected: &[&str]) {
    for field in ["i", "also"] {
        assert_eq!(found(&ranged, &json!({"range": {field: range}})), expected);
    }
}

#[rstest]
#[case::range(json!({"range": {"i": {"gte": 3, "lte": 3}}}), 1.0)]
#[case::boosted_range(json!({"range": {"i": {"gte": 3, "lte": 3, "boost": 2}}}), 2.0)]
#[case::term_has_the_boost_of_the_field(json!({"term": {"i": 3}}), 3.0)]
#[case::boosted_term(json!({"term": {"i": {"value": 3, "boost": 2}}}), 6.0)]
fn ranges_score_a_constant(ranged: Items, #[case] query: Value, #[case] expected: f64) {
    let body = json!({ "query": query });
    let answer = ranged.search(&body).unwrap();
    let scores: Vec<f64> = answer
        .hits
        .iter()
        .filter_map(|hit| hit["_score"].as_f64())
        .collect();
    assert_eq!(scores, [expected; 2]);
}

#[rstest]
#[case::date("t", "2020-01-31", &["one"])]
#[case::month_that_only_starts_in_it("t", "2020-02", &[])]
#[case::month_is_its_first_day("t", "2020-01", &[])]
#[case::address("p", "10.255.0.1", &["one"])]
#[case::address_after("p", "11.0.0.0", &[])]
fn a_term_finds_the_ranges_around_it(
    ranged: Items,
    #[case] field: &str,
    #[case] value: &str,
    #[case] expected: &[&str],
) {
    assert_eq!(found(&ranged, &json!({"term": {field: value}})), expected);
}

#[rstest]
#[case::both("i", &["high", "one", "two"], None)]
#[case::columns("columns", &["one"], Some("Cannot search on field [columns] since it is not indexed."))]
#[case::index("index", &["one"], None)]
#[case::neither("neither", &[], Some("Cannot search on field [neither] since it is not indexed."))]
fn only_the_index_is_searched(
    ranged: Items,
    #[case] field: &str,
    #[case] existing: &[&str],
    #[case] refused: Option<&str>,
) {
    assert_eq!(
        found(&ranged, &json!({"exists": {"field": field}})),
        existing
    );
    assert_eq!(found(&ranged, &json!({"range": {field: {}}})), existing);
    let body = json!({"query": {"range": {field: {"gte": 1}}}});
    match refused {
        Some(expected) => assert_eq!(
            why(&ranged, &body),
            format!("failed to create query: {expected}")
        ),
        None => assert!(ranged.search(&body).is_ok()),
    }
}

#[rstest]
#[case::sort(json!({"sort": ["i"]}), "can't sort on integer_range field without using specific sorting feature, like geo_distance")]
#[case::doc_values(json!({"docvalue_fields": ["i"]}), "Field [i] of type [integer_range] is not supported in [docvalue_fields] by Edgewit")]
#[case::format_of_numbers(json!({"fields": [{"field": "i", "format": "0.0"}]}), "Field [i] of type [integer_range] does not support custom formats in Edgewit")]
#[case::terms(json!({"aggs": {"a": {"terms": {"field": "i"}}}}), "Field [i] of type [integer_range] is not supported for aggregation [terms]")]
#[case::histogram(json!({"aggs": {"a": {"histogram": {"field": "i", "interval": 5}}}}), "Field [i] of type [integer_range] is not supported for aggregation [histogram]")]
#[case::missing(json!({"aggs": {"a": {"cardinality": {"field": "i", "missing": 1}}}}), "Can't apply missing values on a class org.opensearch.search.aggregations.support.ValuesSource$Range")]
#[case::weighted(json!({"aggs": {"a": {"weighted_avg": {"value": {"field": "i"}, "weight": {"field": "n"}}}}}), "Expected numeric type on field [i], but got [integer_range]")]
#[case::unknown_relation(json!({"query": {"range": {"i": {"gte": 1, "relation": "x"}}}}), "x is not a valid relation")]
#[case::disjoint(json!({"query": {"range": {"i": {"gte": 1, "relation": "disjoint"}}}}), "[range] query does not support relation [disjoint]")]
#[case::wrong_way_round(json!({"query": {"range": {"i": {"gte": 8, "lte": 7}}}}), "failed to create query: Range query `from` value (8) is greater than `to` value (7)")]
#[case::fraction_of_a_long(json!({"query": {"term": {"l": 1.5}}}), "failed to create query: Value [1.5] has a decimal part")]
#[case::unreadable(json!({"query": {"term": {"p": "10.0.0.0/8"}}}), "failed to create query: '10.0.0.0/8' is not an IP string literal.")]
fn what_ranges_cannot_do_is_refused(ranged: Items, #[case] body: Value, #[case] expected: &str) {
    assert_eq!(why(&ranged, &body), expected);
}

#[rstest]
fn ranges_are_counted_by_document(ranged: Items) {
    let body = json!({"aggs": {
        "values": {"value_count": {"field": "i"}},
        "distinct": {"cardinality": {"field": "i"}},
        "without": {"missing": {"field": "i"}},
    }});
    let aggs = ranged.search(&body).unwrap().aggregations.unwrap();
    let counted = [
        &aggs["values"]["value"],
        &aggs["distinct"]["value"],
        &aggs["without"]["doc_count"],
    ];
    assert_eq!(counted, [3, 3, 1]);
}

#[rstest]
fn a_format_is_for_the_ends_that_are_dates(ranged: Items) {
    let body = json!({"query": {"ids": {"values": ["one"]}}, "fields": ["i", "p", {"field": "t", "format": "dd.MM.yyyy"}]});
    let answer = ranged.search(&body).unwrap();
    let expected = json!({
        "i": [{"gte": 1, "lte": 10}],
        "p": ["10.0.0.0/8"],
        "t": [{"gte": "10.01.2020", "lt": "01.02.2020"}],
    });
    assert_eq!(answer.hits[0]["fields"], expected);
}

#[rstest]
#[case::text(json!({"gte": "a"}), true)]
#[case::reversed(json!({"gte": 2, "lte": 1}), false)]
fn only_an_end_that_is_no_number_is_named_as_ignored(
    ranged: Items,
    #[case] range: Value,
    #[case] is_named: bool,
) {
    ranged.put("lax", &json!({"lax": [range, {"gte": 1}]}));
    ranged.engine.refresh("items").unwrap();
    assert_eq!(found(&ranged, &json!({"term": {"lax": 1}})), ["lax"]);
    let ignored = found(&ranged, &json!({"term": {"_ignored": "lax"}}));
    assert_eq!(!ignored.is_empty(), is_named);
}

#[rstest]
#[case::found("one", true)]
#[case::not_found("two", false)]
fn a_document_says_why_it_matched(ranged: Items, #[case] id: &str, #[case] expected: bool) {
    let node = json_tree::parse(r#"{"range": {"i": {"gte": 10, "lte": 20}}}"#).unwrap();
    let query = query::parse(&node).unwrap();
    let (meta, shard) = ranged.engine.index_for("items", id).unwrap();
    let explained = explain(&meta, &shard, &query, &Filters::default(), id).unwrap();
    assert_eq!(explained.map(|(matched, _)| matched), Some(expected));
}

#[rstest]
fn every_range_of_a_document_with_many_is_found(ranged: Items) {
    let many: Vec<Value> = (0..5000)
        .map(|at| json!({"gte": at * 10, "lte": at * 10 + 3}))
        .collect();
    ranged.put("many", &json!({ "l": many }));
    ranged.engine.refresh("items").unwrap();
    for (value, expected) in [(2, 1), (25_002, 1), (49_993, 1), (49_994, 0)] {
        let hits = found(&ranged, &json!({"term": {"l": value}}));
        assert_eq!(hits.len(), expected, "{value}");
    }
}
