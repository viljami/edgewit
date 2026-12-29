//! Which searches of clients the node does not send with its own permissions.

use rstest::rstest;
use serde_json::{Value, json};

use super::{reaches_out, reason_of};

#[rstest]
#[case::nothing(json!({}), false)]
#[case::a_field_with_the_name_index(json!({"query": {"term": {"index": "shop"}}}), false)]
#[case::an_id(json!({"query": {"term": {"id": "1"}}}), false)]
#[case::both_as_fields(
    json!({"query": {"bool": {"must": [{"term": {"index": "a"}}, {"term": {"id": "b"}}]}}}), false
)]
#[case::looked_up_terms(
    json!({"query": {"bool": {"must": [{"terms": {"a": {"index": "secret", "id": "1", "path": "p"}}}]}}}), true
)]
#[case::terms_of_the_hits_of_a_query(
    json!({"query": {"terms": {"a": {"index": "secret", "path": "p", "query": {"match_all": {}}}}}}), true
)]
#[case::a_shape_of_the_index_shapes(
    json!({"query": {"geo_shape": {"at": {"indexed_shape": {"id": "1"}}}}}), true
)]
#[case::a_document_that_others_are_like(
    json!({"query": {"more_like_this": {"like": [{"_index": "secret", "_id": "1"}]}}}), true
)]
#[case::a_document_without_an_index(
    json!({"query": {"more_like_this": {"fields": ["a"], "like": {"_id": "1"}}}}), true
)]
#[case::a_document_that_none_is_like(
    json!({"query": {"more_like_this": {"like": "pump", "unlike": ["valve", {"_id": "1"}]}}}), true
)]
#[case::texts_that_others_are_like(
    json!({"query": {"more_like_this": {"like": ["pump", "valve"], "unlike": "fan"}}}), false
)]
#[case::a_query_that_asks_a_model(
    json!({"query": {"neural": {"v": {"query_text": "pump", "model_id": "m"}}}}), true
)]
#[case::a_query_in_base64(json!({"query": {"wrapper": {"query": "e30="}}}), true)]
#[case::a_pipeline(json!({"search_pipeline": {"response_processors": []}}), true)]
fn a_search_that_reads_more_than_its_indices(#[case] search: Value, #[case] does: bool) {
    assert_eq!(reaches_out(&search), does);
}

#[rstest]
#[case::its_own(json!({"error": {"reason": "closed", "root_cause": [{"reason": "x"}]}}), Some("closed"))]
#[case::of_the_first_shard(
    json!({"error": {"reason": "all shards failed", "root_cause": [{"reason": "Failed to parse query [a:(]"}]}}),
    Some("Failed to parse query [a:(]")
)]
#[case::of_no_shard(
    json!({"error": {"reason": "all shards failed", "root_cause": []}}), Some("all shards failed")
)]
#[case::of_a_query_that_cannot_be_read(
    json!({"error": {"reason": "Invalid Query", "details": "[foo] is not a valid term"}}), Some("[foo] is not a valid term")
)]
#[case::none(json!({"error": "x"}), None)]
fn a_failed_request_says_why(#[case] answer: Value, #[case] reason: Option<&str>) {
    assert_eq!(reason_of(&answer), reason);
}
