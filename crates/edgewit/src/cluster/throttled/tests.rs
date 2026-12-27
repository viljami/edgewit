//! The rate of a bulk job and of its parts on several nodes.

use axum::http::Uri;
use rstest::rstest;
use serde_json::json;

use super::{limit, shared, whole};
use edgewit_core::progress::Rate;

#[rstest]
#[case::three_parts(
    "/a/_delete_by_query?requests_per_second=30&refresh=true",
    "/a/_delete_by_query?refresh=true&requests_per_second=10.0"
)]
#[case::unlimited(
    "/a/_delete_by_query?requests_per_second=-1",
    "/a/_delete_by_query?requests_per_second=-1"
)]
#[case::none("/a/_delete_by_query?refresh=true", "/a/_delete_by_query?refresh=true")]
#[case::refused_by_each_node(
    "/a/_delete_by_query?requests_per_second=x",
    "/a/_delete_by_query?requests_per_second=x"
)]
fn the_parts_share_the_rate(#[case] uri: &str, #[case] expected: &str) {
    let uri: Uri = uri.parse().unwrap();
    assert_eq!(shared(&uri, 3).to_string(), expected);
}

#[test]
fn the_answer_has_the_rate_of_the_whole() {
    let uri: Uri = "/_reindex?requests_per_second=0.5".parse().unwrap();
    let rate = limit(&uri).unwrap();
    assert_eq!(Some(rate), Rate::new(0.5));
    let mut merged = json!({"requests_per_second": 0.25, "total": 2});
    whole(&mut merged, rate);
    assert_eq!(merged, json!({"requests_per_second": 0.5, "total": 2}));
    let mut error = json!({"error": "x"});
    whole(&mut error, rate);
    assert_eq!(error, json!({"error": "x"}));
}
