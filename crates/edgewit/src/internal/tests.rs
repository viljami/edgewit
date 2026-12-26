//! Which searches of clients the node does not send with its own permissions.

use rstest::rstest;
use serde_json::{Value, json};

use super::reaches_out;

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
#[case::a_document_that_others_are_like(
    json!({"query": {"more_like_this": {"like": [{"_index": "secret", "_id": "1"}]}}}), true
)]
#[case::a_pipeline(json!({"search_pipeline": {"response_processors": []}}), true)]
fn a_search_that_reads_more_than_its_indices(#[case] search: Value, #[case] does: bool) {
    assert_eq!(reaches_out(&search), does);
}
