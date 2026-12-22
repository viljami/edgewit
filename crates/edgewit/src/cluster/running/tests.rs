//! The tasks API in a cluster: naming this node for `_local`.

use axum::http::Uri;
use rstest::rstest;

use super::local_named;

#[rstest]
#[case::local("/_tasks?nodes=_local", "/_tasks?nodes=node-a")]
#[case::among_others(
    "/_tasks?detailed=true&nodes=b,_local",
    "/_tasks?detailed=true&nodes=b,node-a"
)]
#[case::unchanged("/_tasks?nodes=b", "/_tasks?nodes=b")]
#[case::no_nodes("/_tasks", "/_tasks")]
fn local_names_this_node(#[case] uri: &str, #[case] expected: &str) {
    let named = local_named(&uri.parse::<Uri>().expect("uri"), "node-a");

    assert_eq!(named.to_string(), expected);
}
