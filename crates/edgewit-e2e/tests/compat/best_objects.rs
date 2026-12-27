//! `top_hits` under `nested` and `reverse_nested` and in samplers, as OpenSearch 3.10.1 answers (ADR 0357).
//! <https://docs.opensearch.org/3.10/aggregations/metric/top-hits/>

use rstest::rstest;

use crate::listed::aggregations_answer;

/// Edgewit's own tests hold one node and a cluster against the same lists.
#[rstest]
#[case::of_documents(include_str!("../../../edgewit-core/src/aggs/tests/best_objects.json"))]
#[case::of_objects(include_str!("../../../edgewit-core/src/aggs/tests/found_objects.json"))]
#[tokio::test]
async fn the_best_objects_of_a_bucket_are_shown(#[case] list: &str) {
    aggregations_answer(list, "best-objects").await;
}
