//! `value_type` of an aggregation, and results that JSON has no number for, as OpenSearch 3.10.1 answers (ADR 0292).
//! <https://docs.opensearch.org/3.10/aggregations/>

use crate::listed::aggregations_answer;

/// Edgewit's own tests hold its aggregations against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/aggs/tests/value_type.json");

#[tokio::test]
async fn aggregations_take_values_for_the_type_given() {
    aggregations_answer(LIST, "value-types").await;
}
