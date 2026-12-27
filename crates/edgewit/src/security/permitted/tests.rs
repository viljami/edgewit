use axum::http::Uri;
use rstest::rstest;

use super::by_default;

#[rstest]
#[case::search("indices:data/read/search", "/_search", "a*", "a****")]
#[case::says_it("indices:data/read/search", "/a***/_search", "a***", "a***")]
#[case::cat("indices:monitor/stats", "/_cat/indices", "*", "*")]
#[case::cat_shards("indices:monitor/stats", "/_cat/shards", "*", "****")]
#[case::aliases("indices:admin/aliases/get", "/_alias", "*", "**")]
fn wildcards_reach_what_the_request_reaches(
    #[case] action: &str,
    #[case] path: &str,
    #[case] expression: &str,
    #[case] expected: &str,
) {
    let uri: Uri = path.parse().expect("uri");
    assert_eq!(by_default(action, &uri, expression), expected);
}
