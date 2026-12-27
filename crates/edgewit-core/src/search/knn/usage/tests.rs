use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{
    json_tree,
    search::query::{self, Query},
};

/// The counts that are not zero.
fn counted(counts: &Counts) -> Vec<(&'static str, u64)> {
    counts.shown().filter(|(_, count)| *count > 0).collect()
}

#[rstest]
#[case::nearest("k", "knn_query")]
#[case::distance("max_distance", "max_distance_query")]
#[case::score("min_score", "min_score_query")]
fn queries_count_by_their_limit(#[case] limit: &str, #[case] name: &str) {
    let counts = Counts::default();
    let plain = json!({"vector": [1.0], limit: 1});
    let mut filtered = plain.clone();
    filtered["filter"] = json!({"match_all": {}});
    for body in [plain, filtered] {
        let body = json!({"knn": {"v": body}}).to_string();
        let query = query::parse(&json_tree::parse(&body).unwrap()).unwrap();
        let Query::Knn(query) = query else {
            panic!("{query:?}")
        };
        counts.query(&query);
    }
    let names = [
        format!("{name}_requests"),
        format!("{name}_with_filter_requests"),
    ];
    let expected = [(names[0].as_str(), 2), (names[1].as_str(), 1)];
    assert_eq!(counted(&counts), expected);
}

#[test]
fn a_script_that_cannot_run_is_an_error_too() {
    let counts = Counts::default();
    counts.script(false);
    counts.script(true);
    let expected = [("script_query_requests", 2), ("script_query_errors", 1)];
    assert_eq!(counted(&counts), expected);
}
