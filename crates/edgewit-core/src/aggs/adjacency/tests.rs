use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::aggs::tests::{cause, kind_of};

fn matrix(body: &Value) -> Matrix {
    match kind_of("adjacency_matrix", body) {
        Ok(AggKind::Adjacency(matrix)) => *matrix,
        other => panic!("{other:?}"),
    }
}

#[rstest]
#[case::with_ones(json!({}), &["a", "b", "c", "a&b", "a&c", "b&c"])]
#[case::only_pairs(json!({"separator": " and ", "show_only_intersecting": true}), &["a and b", "a and c", "b and c"])]
fn every_two_filters_are_a_pair(#[case] options: Value, #[case] expected: &[&str]) {
    let every = json!({"match_all": {}});
    let mut body = json!({"filters": {"c": every, "a": every, "b": every}});
    body.as_object_mut()
        .unwrap()
        .extend(options.as_object().unwrap().clone());

    let matrix = matrix(&body);

    let keys: Vec<String> = matrix.pairs().map(|pair| matrix.key(pair)).collect();
    assert_eq!(keys, expected);
}

/// `a` and `b` together have the key of the filter `a&b`.
#[test]
fn the_query_of_a_key_takes_every_pair_that_has_it() {
    let one = json!({"match_all": {}});
    let matrix = matrix(&json!({"filters": {"a": one, "b": one, "a&b": one}}));

    let of = |key: &str| match matrix.query(key) {
        Query::Bool(Bool { should, .. }) => should.len(),
        other => panic!("{other:?}"),
    };
    assert_eq!([of("a"), of("a&b"), of("a&c")], [1, 2, 0]);
}

#[rstest]
#[case::text(json!({"filters": {"a": "x"}}), "[_na] query malformed, must start with start_object")]
#[case::query(json!({"filters": {"a": {"foo": {}}}}), "[1:57] unknown field [foo]")]
#[case::list(
    json!({"filters": [{}]}),
    "[filters] doesn't support arrays. Use a single object with multiple fields."
)]
#[case::flag(
    json!({"filters": {}, "show_only_intersecting": "x"}),
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
fn a_bad_matrix_is_refused(#[case] body: Value, #[case] why: &str) {
    assert_eq!(cause(kind_of("adjacency_matrix", &body)), why);
}

#[rstest]
#[case::as_many_as_allowed(100, true)]
#[case::one_more(101, false)]
fn an_index_limits_the_filters(#[case] count: usize, #[case] fits: bool) {
    let filters: serde_json::Map<_, _> = (0..count)
        .map(|i| (i.to_string(), json!({"match_all": {}})))
        .collect();
    let agg = crate::aggs::tests::agg("adjacency_matrix", &json!({"filters": filters})).unwrap();

    assert_eq!(check(&agg, &Limits::default()).is_ok(), fits);
}
