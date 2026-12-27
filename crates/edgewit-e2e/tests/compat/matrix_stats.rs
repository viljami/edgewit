//! `matrix_stats` as OpenSearch 3.10.1 answers it (ADR 0391).
//! <https://docs.opensearch.org/3.10/aggregations/metric/matrix-stats/>

use crate::listed::aggregations_answer;

/// Edgewit's own tests hold it against the same list.
#[tokio::test]
async fn numbers_are_compared_two_by_two() {
    let list = include_str!("../../../edgewit-core/src/aggs/tests/matrix.json");
    aggregations_answer(list, "matrix").await;
}
