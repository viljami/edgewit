use axum::http::Uri;
use rstest::rstest;

use super::expanded;

#[rstest]
#[case::search(
    "/a-*/_search?expand_wildcards=all",
    Some("/a-**********/_search?expand_wildcards=all")
)]
#[case::escaped(
    "/a-%2A?expand_wildcards=all",
    Some("/a-**********?expand_wildcards=all")
)]
#[case::every(
    "/_all/_stats?expand_wildcards=all",
    Some("/**********/_stats?expand_wildcards=all")
)]
#[case::no_index(
    "/_stats/docs?expand_wildcards=all",
    Some("/**********/_stats/docs?expand_wildcards=all")
)]
#[case::asynchronous_search(
    "/_plugins/_asynchronous_search?expand_wildcards=open",
    Some("/****/_plugins/_asynchronous_search?expand_wildcards=open")
)]
#[case::stats_of_asynchronous_searches(
    "/_plugins/_asynchronous_search/stats?expand_wildcards=open",
    None
)]
#[case::cat(
    "/_cat/indices?expand_wildcards=all",
    Some("/_cat/indices/**********?expand_wildcards=all")
)]
#[case::state(
    "/_cluster/state/_all/a*?expand_wildcards=all",
    Some("/_cluster/state/_all/a**********?expand_wildcards=all")
)]
#[case::two_states(
    "/a*?expand_wildcards=open%2Chidden",
    Some("/a********?expand_wildcards=open%2Chidden")
)]
#[case::open("/a*?expand_wildcards=open", Some("/a****?expand_wildcards=open"))]
#[case::unknown("/a*?expand_wildcards=bogus", None)]
#[case::unset("/a*", None)]
#[case::no_expression("/_cluster/settings?expand_wildcards=all", None)]
#[case::no_wildcard("/a?expand_wildcards=all", Some("/a?expand_wildcards=all"))]
fn a_path_asks_for_hidden_indices(#[case] uri: &str, #[case] expected: Option<&str>) {
    let uri: Uri = uri.parse().unwrap();
    assert_eq!(
        expanded(&uri).map(|uri| uri.to_string()).as_deref(),
        expected
    );
}
