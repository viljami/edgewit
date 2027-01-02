use rstest::rstest;

use super::*;
use crate::aggs::tests::agg;

/// The bucket of a cell that the shape for documents without one reaches has them too.
#[rstest]
#[case::reached("1/1/0", true)]
#[case::other("1/0/1", false)]
fn a_missing_shape_is_in_its_cells(#[case] key: &str, #[case] is_in: bool) {
    let grid = json!({"field": "g", "precision": 1, "missing": "LINESTRING (1 1, 60 60)"});
    let agg = agg("geotile_grid", &grid).unwrap();
    let found = condition_dsl(&agg, &json!({"key": key, "doc_count": 2}), None, &[]).unwrap();
    assert_eq!(found.get("bool").is_some(), is_in, "{found}");
}
