use rstest::rstest;
use serde_json::{Value, json};

use super::Documents;
use crate::aggs::tests::visits::visits;

/// With a second shard, though an empty one, the buckets are made and filled at once: a search of one shard gives the
/// same.
#[rstest]
#[case::the_most(json!({"field": "k", "size": 3}))]
#[case::the_rarest(json!({"field": "k", "size": 3, "order": {"_count": "asc"}}))]
#[case::the_first(json!({"field": "k", "size": 1, "order": {"_key": "asc"}}))]
#[case::numbers(json!({"field": "n", "size": 4, "order": {"_key": "desc"}}))]
#[case::dates(json!({"field": "when", "size": 5}))]
#[case::often_enough(json!({"field": "k", "size": 3, "min_doc_count": 7}))]
#[case::by_a_metric(json!({"field": "k", "size": 3, "order": {"m": "desc"}}))]
#[case::with_several_values(json!({"field": "tags", "size": 2}))]
#[case::empty_ones_too(json!({"field": "k", "size": 3, "min_doc_count": 0}))]
#[case::with_a_missing_value(json!({"field": "k", "size": 3, "missing": "none"}))]
#[case::some_keywords(json!({"field": "k", "size": 1, "include": "k1.*"}))]
#[case::nearly_all(json!({"field": "k", "size": 28}))]
fn the_buckets_that_are_shown_have_all_that_is_inside(#[case] body: Value) {
    let visits = visits();
    let metric = json!({"sum": {"field": "x"}});
    let inside = [
        json!({"stats": {"field": "n"}}),
        json!({"percentiles": {"field": "x"}}),
        json!({"cardinality": {"field": "tags"}}),
        json!({"terms": {"field": "tags"}}),
        json!({"terms": {"field": "n", "size": 3}, "aggs": {"z": {"terms": {"field": "k"}}}}),
        json!({"date_histogram": {"field": "when", "calendar_interval": "week"}, "aggs": {"z": {"avg": {"field": "x"}}}}),
        json!({"filters": {"filters": {"a": {"range": {"n": {"gte": 3}}}, "b": {"term": {"g": "g1"}}}}}),
        json!({"adjacency_matrix": {"filters": {"a": {"term": {"g": "g1"}}, "b": {"term": {"tags": "t1"}}}}}),
        json!({"range": {"field": "x", "ranges": [{"to": 2}, {"from": 2}]}}),
        json!({"top_hits": {"size": 2, "sort": [{"x": "desc"}, {"when": "asc"}], "_source": ["k"]}}),
        json!({"sampler": {"shard_size": 5}, "aggs": {"z": {"sum": {"field": "n"}}}}),
        json!({"significant_terms": {"field": "tags", "min_doc_count": 1}}),
        json!({"auto_date_histogram": {"field": "when", "buckets": 3}}),
    ];
    for inner in inside {
        for name in ["one", "many"] {
            let aggs = json!({
                "x": {"terms": body, "aggs": {"y": inner, "m": metric}},
                "beside": {"terms": {"field": "g"}, "aggs": {"m": metric}},
            });

            let found = visits.aggregate(name, &aggs);

            let expected = visits.aggregate(&format!("{name},none"), &aggs);
            assert_eq!(found, expected, "{inner} in {name}");
        }
    }
}

#[test]
fn documents_come_back_in_order() {
    let docs = [0, 1, 63, 64, 127, 128, 200];
    let mut documents = Documents::new(200);

    documents.add(&docs[..3]);
    documents.add(&docs[3..]);

    assert_eq!(documents.iter().collect::<Vec<_>>(), docs);
}
