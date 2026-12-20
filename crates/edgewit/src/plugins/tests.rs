//! Which paths belong to a sidecar plugin, and the permission each needs (ADR 0051).

use axum::http::Method;
use rstest::rstest;

use super::{action, owner};

fn names() -> Vec<String> {
    vec!["_alerting".to_owned(), "_notify".to_owned()]
}

#[rstest]
#[case::root("/_plugins/_alerting", Some("_alerting"))]
#[case::under("/_plugins/_alerting/monitors/1", Some("_alerting"))]
#[case::trailing_slash("/_plugins/_notify/", Some("_notify"))]
#[case::other_plugin("/_plugins/_sql", None)]
#[case::prefix_only("/_plugins/_alertingx", None)]
#[case::not_plugins("/_alerting", None)]
#[case::index_named_plugins("/logs/_plugins/_alerting", None)]
#[case::empty_segment("/_plugins//_alerting", None)]
#[case::encoded("/_plugins/%5Falerting", None)]
fn owns_its_own_paths(#[case] path: &str, #[case] expected: Option<&str>) {
    let names = names();
    assert_eq!(owner(&names, path), expected);
}

#[rstest]
#[case::get(Method::GET, "read")]
#[case::head(Method::HEAD, "read")]
#[case::post(Method::POST, "write")]
#[case::put(Method::PUT, "write")]
#[case::delete(Method::DELETE, "write")]
fn reads_and_writes_need_their_own_permission(#[case] method: Method, #[case] access: &str) {
    assert_eq!(
        action(&method, "_alerting"),
        format!("cluster:admin/edgewit/plugins/_alerting/{access}")
    );
}
