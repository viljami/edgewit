use axum::http::Uri;
use rstest::rstest;

use super::{expanded, on};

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

#[rstest]
#[case::search("/a*,b/_search?size=1", Some("/x,%C3%A4*/_search?size=1"))]
#[case::none_named("/_search/template", Some("/x,%C3%A4*/_search/template"))]
#[case::aliases("/_alias/current", Some("/x,%C3%A4*/_alias/current"))]
#[case::cat("/_cat/count?h=count", Some("/_cat/count/x,%C3%A4*?h=count"))]
#[case::cat_named("/_cat/shards/a", Some("/_cat/shards/x,%C3%A4*"))]
#[case::other("/_cluster/settings", None)]
fn a_path_is_asked_of_other_indices(#[case] uri: &str, #[case] expected: Option<&str>) {
    let changed = on(&uri.parse().unwrap(), "x,ä*");
    assert_eq!(changed.map(|uri| uri.to_string()).as_deref(), expected);
}

#[test]
fn names_too_long_for_a_path_are_not_asked_for() {
    let uri = "/_search".parse().unwrap();
    assert!(on(&uri, &"a".repeat(70_000)).is_none());
}
