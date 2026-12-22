//! Which paths belong to a sidecar plugin, and the permission each needs (ADR 0051).

use axum::http::{Method, StatusCode};
use rstest::rstest;

use super::{ROLES, USER, action, identity_headers, owner};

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

#[test]
fn identity_headers_carry_the_user_and_the_comma_joined_roles() {
    let headers = identity_headers("_alerting", "svc", &["echo_reader", "readall"])
        .expect("an ordinary identity is forwarded");
    assert_eq!(headers[0].0, USER);
    assert_eq!(headers[0].1, "svc");
    assert_eq!(headers[1].0, ROLES);
    assert_eq!(headers[1].1, "echo_reader,readall");
}

#[test]
fn no_roles_sends_an_empty_roles_header() {
    let headers =
        identity_headers("_alerting", "svc", &[]).expect("a user with no roles is forwarded");
    assert_eq!(headers[1].1, "");
}

#[rstest]
#[case::comma_in_role("svc", &["readall", "evil,all_access"])]
#[case::newline_in_user("ev\r\nil", &["readall"])]
#[case::newline_in_role("svc", &["read\nall"])]
#[case::tab_separator_is_fine_but_nul_in_user("a\0b", &["readall"])]
fn an_identity_a_header_cannot_hold_is_refused_with_403(
    #[case] user: &str,
    #[case] roles: &[&str],
) {
    let err = identity_headers("_alerting", user, roles)
        .expect_err("an identity a header cannot carry is refused, not forwarded");
    assert_eq!(err.status(), StatusCode::FORBIDDEN);
}
