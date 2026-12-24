//! `sampler`, `diversified_sampler`, `significant_terms` and `significant_text` over an index.

use super::{Indices, buckets::index_of, json, root, rstest};
use crate::error::ErrorKind;
use serde_json::Value;

/// Forty visits: those with a number below 10 have the tag `low` and most of them `odd`, and every one has a tag of its
/// own.
fn visits() -> Indices {
    let visit = |n: i32| {
        let mut tags = vec![format!("t{n}")];
        if n < 10 {
            tags.push("low".to_owned());
        }
        if n < 8 || n == 20 {
            tags.push("odd".to_owned());
        }
        json!({"n": n, "tag": tags, "ok": n % 2 == 0, "x": f64::from(n) / 10.0, "hops": [{"ip": "10.0.0.1"}]})
    };
    index_of((0..40).map(visit))
}

fn low(inside: &Value) -> Value {
    json!({"low": {"filter": {"range": {"n": {"lt": 10}}}, "aggs": {"x": inside}}})
}

/// Of a filter's documents, whose values are counted against those of the whole index.
#[test]
fn a_value_is_compared_with_the_whole_index() {
    let shown = visits()
        .aggregate(
            "visits",
            &low(&json!({"significant_terms": {"field": "tag"}})),
        )
        .unwrap();
    let expected = json!({"doc_count": 10, "bg_count": 40, "buckets": [
        {"key": "low", "doc_count": 10, "score": 3.0, "bg_count": 10},
        {"key": "odd", "doc_count": 8, "score": 2.044_444_444_444_444_7, "bg_count": 9},
    ]});
    assert_eq!(shown["low"]["x"], expected);
}

/// With `min_doc_count: 0` the values that no document of the bucket has are there for a heuristic that wants them.
#[test]
fn values_that_no_document_of_the_bucket_has() {
    let asked = json!({"significant_terms": {
        "field": "tag", "min_doc_count": 0, "size": 100, "shard_size": 100, "include": ["t0", "t39"],
        "script_heuristic": {"script": "params._superset_freq"},
    }});
    let shown = visits().aggregate("visits", &low(&asked)).unwrap();
    let rows: Vec<&Value> = shown["low"]["x"]["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .collect();
    let row = |key: &str, count: u64| json!({"key": key, "doc_count": count, "score": 1.0, "bg_count": 1});
    assert_eq!(rows, [&row("t0", 1), &row("t39", 0)]);
}

/// Without scores the documents written first are the best, in every bucket.
#[rstest]
#[case::of_all(json!({"s": {"sampler": {"shard_size": 3}, "aggs": {"sum": {"sum": {"field": "n"}}}}}), "/s", 3, 3.0)]
#[case::in_a_bucket(json!({"t": {"terms": {"field": "ok"}, "aggs": {"s": {"sampler": {"shard_size": 3}, "aggs": {"sum": {"sum": {"field": "n"}}}}}}}), "/t/buckets/1/s", 3, 6.0)]
#[case::in_wide_buckets(json!({"v": {"variable_width_histogram": {"field": "n", "buckets": 2, "shard_size": 4, "initial_buffer": 4}, "aggs": {"s": {"sampler": {"shard_size": 1000}, "aggs": {"sum": {"sum": {"field": "n"}}}}}}}), "/v/buckets/1/s", 38, 779.0)]
#[case::of_each_fraction_as_a_whole_number(json!({"s": {"diversified_sampler": {"field": "x"}, "aggs": {"sum": {"sum": {"field": "n"}}}}}), "/s", 4, 60.0)]
#[case::without_a_value(json!({"s": {"diversified_sampler": {"field": "when", "max_docs_per_value": 2}, "aggs": {"sum": {"sum": {"field": "n"}}}}}), "/s", 2, 1.0)]
#[case::of_the_missing_value(json!({"s": {"diversified_sampler": {"field": "when", "missing": "2026-01-01"}, "aggs": {"sum": {"sum": {"field": "n"}}}}}), "/s", 1, 0.0)]
fn a_sample_has_the_first_documents(
    #[case] aggs: Value,
    #[case] at: &str,
    #[case] count: u64,
    #[case] sum: f64,
) {
    let shown = visits().aggregate("visits", &aggs).unwrap();
    let sample = shown.pointer(at).unwrap_or_else(|| panic!("{shown}"));
    assert_eq!(
        (&sample["doc_count"], &sample["sum"]["value"]),
        (&json!(count), &json!(sum)),
        "{shown}"
    );
}

/// Aggregations with documents of their own work on those of a sample.
#[test]
fn queries_objects_and_empty_terms_inside_a_sample() {
    let inside = json!({
        "even": {"filter": {"term": {"ok": true}}},
        "hops": {"nested": {"path": "hops"}, "aggs": {"ips": {"value_count": {"field": "hops.ip"}}}},
        "tags": {"terms": {"field": "tag", "min_doc_count": 0, "include": ["low", "t39"]}},
        "more": {"significant_terms": {"field": "tag", "min_doc_count": 4}},
    });
    let aggs = json!({"s": {"sampler": {"shard_size": 5}, "aggs": inside}});
    let shown = visits().aggregate("visits", &aggs).unwrap();
    let sample = &shown["s"];
    assert_eq!(sample["even"], json!({"doc_count": 3}));
    assert_eq!(sample["hops"], json!({"doc_count": 5, "ips": {"value": 5}}));
    let tags = json!([{"key": "low", "doc_count": 5}, {"key": "t39", "doc_count": 0}]);
    assert_eq!(sample["tags"]["buckets"], tags);
    assert_eq!(sample["more"]["buckets"][0]["key"], "odd");
}

#[rstest]
#[case::significant_terms_of_objects(
    json!({"o": {"nested": {"path": "hops"}, "aggs": {"x": {"significant_terms": {"field": "hops.ip"}}}}}),
    "[significant_terms] under [nested] is not supported by Edgewit"
)]
#[case::a_sample_of_objects(
    json!({"o": {"nested": {"path": "hops"}, "aggs": {"f": {"filter": {"match_all": {}}, "aggs": {"x": {"sampler": {}, "aggs": {"n": {"max": {"field": "hops.ip"}}}}}}}}}),
    "[sampler] under [nested] is not supported by Edgewit"
)]
#[case::the_hits_of_a_sample(
    json!({"s": {"diversified_sampler": {"field": "ok"}, "aggs": {"t": {"terms": {"field": "tag"}, "aggs": {"h": {"top_hits": {}}}}}}}),
    "[top_hits] under [diversified_sampler] is not supported by Edgewit"
)]
#[case::words_of_a_number(
    json!({"x": {"significant_text": {"field": "n"}}}),
    "Field [n] has no analyzer, but SignificantText requires an analyzed field"
)]
#[case::words_of_no_field(
    json!({"x": {"significant_text": {}}}),
    "Required one of fields [field], but none were specified. "
)]
fn what_is_refused(#[case] aggs: Value, #[case] why: &str) {
    let refused = visits().aggregate("visits", &aggs).unwrap_err();
    let refused = root(&refused);
    assert_eq!(
        (refused.kind, refused.reason.as_str()),
        (ErrorKind::IllegalArgumentException, why)
    );
}

/// An index without the field has no words, and no refusal either.
#[test]
fn words_of_a_field_that_is_not_there() {
    let aggs = json!({"x": {"significant_text": {"field": "none", "source_fields": ["tag"]}}});
    let shown = visits().aggregate("visits", &aggs).unwrap();
    assert_eq!(shown["x"], json!({"buckets": []}));
}
