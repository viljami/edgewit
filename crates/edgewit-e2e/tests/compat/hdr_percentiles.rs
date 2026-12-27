//! `percentiles` and `percentile_ranks` with `hdr`, as OpenSearch 3.10.1 answers (ADR 0356).
//! <https://docs.opensearch.org/3.10/aggregations/metric/percentile/>

use crate::listed::aggregations_answer;

/// Edgewit's own tests hold its aggregations against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/aggs/tests/hdr.json");

#[tokio::test]
async fn percentiles_come_from_a_histogram() {
    aggregations_answer(LIST, "hdr").await;
}
