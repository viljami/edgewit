//! `geotile_grid`, `geohash_grid` and `geo_bounds` on `geo_shape` fields, as OpenSearch 3.10.1 answers (ADR 0356).
//! <https://docs.opensearch.org/3.10/aggregations/bucket/geotile-grid/>

use crate::listed::aggregations_answer;

/// Edgewit's own tests hold its aggregations against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/aggs/tests/shapes.json");

#[tokio::test]
async fn shapes_are_in_every_cell_they_reach() {
    aggregations_answer(LIST, "shape-aggs").await;
}
