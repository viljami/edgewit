use rstest::rstest;
use serde_json::{Value, json};

use super::names;

#[rstest]
#[case::nothing_to_change(json!({"took": 1, "hits": {"hits": []}}), json!({"took": 1, "hits": {"hits": []}}))]
#[case::a_metric(
    json!({"aggregations": {"max#m": {"value": 4.0}}}),
    json!({"aggregations": {"m": {"value": 4.0}}}),
)]
#[case::in_a_list_of_buckets(
    json!({"aggregations": {"lterms#t": {"sum_other_doc_count": 0, "buckets": [{"key": 1, "max#m": {"value": 1.0}}]}}}),
    json!({"aggregations": {"t": {"sum_other_doc_count": 0, "buckets": [{"key": 1, "m": {"value": 1.0}}]}}}),
)]
#[case::in_named_buckets(
    json!({"aggregations": {"filters#f": {"buckets": {"a#b": {"doc_count": 1, "avg#m": {"value": 1.0}}}}}}),
    json!({"aggregations": {"f": {"buckets": {"a#b": {"doc_count": 1, "m": {"value": 1.0}}}}}}),
)]
#[case::in_a_single_bucket(
    json!({"aggregations": {"global#g": {"doc_count": 1, "filter#f": {"doc_count": 1, "max#m": {"value": 1.0}}}}}),
    json!({"aggregations": {"g": {"doc_count": 1, "f": {"doc_count": 1, "m": {"value": 1.0}}}}}),
)]
#[case::a_name_with_a_hash(
    json!({"aggregations": {"max#a#b": {"value": 4.0}}}),
    json!({"aggregations": {"a#b": {"value": 4.0}}}),
)]
#[case::a_suggestion(
    json!({"suggest": {"term#s": [{"text": "a#b", "options": []}]}}),
    json!({"suggest": {"s": [{"text": "a#b", "options": []}]}}),
)]
fn names_lose_their_types(#[case] typed: Value, #[case] plain: Value) {
    assert_eq!(names(typed), plain);
}
