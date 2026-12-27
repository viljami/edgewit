//! `unsigned_long`: numbers past the end of a `long` are found, sorted and counted exactly (ADR 0178).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::Mappings;

const LONG: u64 = 1 << 63;

/// Six documents by the size of their number: two segments, the first with numbers a `long` holds alone.
#[fixture]
fn counters() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings =
        Mappings::parse(&json!({"properties": {"u": {"type": "unsigned_long"}}})).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    let values = [0, 42, LONG - 1, LONG, u64::MAX - 1, u64::MAX];
    for (id, value) in values.into_iter().enumerate() {
        items.put(&id.to_string(), &json!({"u": value}));
        if value == LONG - 1 {
            items.engine.refresh("items").unwrap();
        }
    }
    items.engine.refresh("items").unwrap();
    items
}

#[rstest]
#[case::term(json!({"term": {"u": LONG}}), "3")]
#[case::term_of_a_text(json!({"term": {"u": "18446744073709551615"}}), "5")]
#[case::term_with_a_fraction(json!({"term": {"u": 42.5}}), "")]
#[case::term_without_a_fraction(json!({"term": {"u": 42.0}}), "1")]
#[case::terms(json!({"terms": {"u": [42, 42.5, u64::MAX]}}), "15")]
#[case::above(json!({"range": {"u": {"gt": LONG - 1}}}), "345")]
#[case::below(json!({"range": {"u": {"lt": u64::MAX}}}), "01234")]
#[case::below_zero(json!({"range": {"u": {"lt": 0}}}), "")]
#[case::from(json!({"range": {"u": {"gte": LONG}}}), "345")]
#[case::between(json!({"range": {"u": {"gte": 42, "lte": u64::MAX - 1}}}), "1234")]
#[case::from_a_fraction(json!({"range": {"u": {"gte": 42.5}}}), "2345")]
#[case::above_a_fraction(json!({"range": {"u": {"gt": 41.5}}}), "12345")]
#[case::up_to_a_fraction(json!({"range": {"u": {"lte": 42.5}}}), "01")]
#[case::below_a_fraction(json!({"range": {"u": {"lt": 42.5}}}), "01")]
fn queries_compare_exactly(counters: Items, #[case] query: Value, #[case] expected: &str) {
    let mut ids = counters.ids(&json!({"query": query}));
    ids.sort();
    assert_eq!(ids.concat(), expected);
}

#[rstest]
#[case::words(json!({"term": {"u": "x"}}), "For input string: \"x\"")]
#[case::below_zero(json!({"range": {"u": {"gt": -1}}}), "Value [-1] is out of range for an unsigned long")]
fn values_that_do_not_fit_are_refused(counters: Items, #[case] query: Value, #[case] reason: &str) {
    let error = counters.search(&json!({"query": query})).unwrap_err();
    let cause = error.detail.unwrap().cause.unwrap();
    assert_eq!(cause.reason, format!("failed to create query: {reason}"));
}

#[rstest]
#[case::ascending(json!([{"u": "asc"}]), "012345")]
#[case::descending(json!([{"u": "desc"}]), "543210")]
#[case::as_longs(json!([{"u": {"order": "asc", "numeric_type": "long"}}]), "012345")]
fn sorts_compare_exactly(counters: Items, #[case] sort: Value, #[case] expected: &str) {
    assert_eq!(counters.ids(&json!({"sort": sort})).concat(), expected);
}

#[rstest]
fn sorts_as_longs_show_the_whole_number(counters: Items) {
    let sort = json!([{"u": {"order": "desc", "numeric_type": "long"}}]);
    let found = counters.search(&json!({"sort": sort, "size": 1})).unwrap();
    assert_eq!(found.hits[0]["sort"], json!([u64::MAX]));
}

#[rstest]
#[case::number(json!(LONG), "45")]
#[case::text(json!("18446744073709551614"), "5")]
#[case::small(json!(1), "12345")]
fn pages_go_on_after_a_number(counters: Items, #[case] after: Value, #[case] expected: &str) {
    let body = json!({"sort": [{"u": "asc"}], "search_after": [after]});
    assert_eq!(counters.ids(&body).concat(), expected);
}

#[rstest]
#[case::fraction(json!(1.5), "Value [1.5] has a decimal part")]
#[case::below_zero(json!(-1), "Value [-1] is out of range for an unsigned long")]
#[case::words(json!("x"), "For input string: \"x\"")]
fn pages_do_not_go_on_after_anything_else(
    counters: Items,
    #[case] after: Value,
    #[case] reason: &str,
) {
    let body = json!({"sort": [{"u": "asc"}], "search_after": [after]});
    let error = counters.search(&body).unwrap_err();
    assert_eq!(error.detail.unwrap().cause.unwrap().reason, reason);
}

/// OpenSearch writes the numbers that it works out as Java's texts beside them (ADR 0368).
#[rstest]
#[case::max(json!({"max": {"field": "u"}}), json!({"value": 18_446_744_073_709_552_000.0, "value_as_string": "1.8446744073709552E19"}))]
#[case::in_a_format(json!({"max": {"field": "u", "format": "0.0"}}), json!({"value": 18_446_744_073_709_552_000.0, "value_as_string": "18446744073709552000.0"}))]
#[case::stats(json!({"stats": {"field": "u"}}), json!({
    "count": 6, "min": 0.0, "max": 18_446_744_073_709_552_000.0, "avg": 9_223_372_036_854_776_000.0, "sum": 55_340_232_221_128_655_000.0,
    "min_as_string": 0.0, "max_as_string": 18_446_744_073_709_552_000.0, "avg_as_string": 9_223_372_036_854_776_000.0,
    "sum_as_string": 55_340_232_221_128_655_000.0,
}))]
#[case::histogram(json!({"histogram": {"field": "u", "interval": 1e19}}), json!({"buckets": [
    {"key": 0.0, "key_as_string": "0.0", "doc_count": 4}, {"key": 1e19, "key_as_string": "1.0E19", "doc_count": 2},
]}))]
#[case::range(json!({"range": {"field": "u", "ranges": [{"to": 5}]}}), json!({"buckets": [
    {"key": "*-5.0", "to": 5.0, "to_as_string": 5.0, "doc_count": 1},
]}))]
#[case::terms_in_a_format(json!({"terms": {"field": "u", "size": 1, "format": "0.0", "order": {"_key": "desc"}}}), json!({
    "doc_count_error_upper_bound": 0, "sum_other_doc_count": 5,
    "buckets": [{"key": u64::MAX, "key_as_string": "18446744073709551615", "doc_count": 1}],
}))]
fn numbers_worked_out_have_a_text(counters: Items, #[case] agg: Value, #[case] expected: Value) {
    let found = counters.search(&json!({"size": 0, "aggs": {"a": agg}}));
    assert_eq!(found.unwrap().aggregations.unwrap()["a"], expected);
}
