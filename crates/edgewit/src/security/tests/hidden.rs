//! Hidden indices behind the security layer (ADR 0110): a request that shows them needs permission on them.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::json;

use super::{
    as_user,
    fixture::{file, fixture, fixture_with},
    indices,
};

/// `reader` may read `logs-*`; `log-hidden` is outside that, and `log*` matches both.
#[rstest]
#[case::skipped("/log*/_search", StatusCode::OK)]
#[case::asked_for("/log*/_search?expand_wildcards=all", StatusCode::FORBIDDEN)]
#[case::allowed("/logs-*/_search?expand_wildcards=all", StatusCode::OK)]
#[case::every("/_search?expand_wildcards=open,hidden", StatusCode::FORBIDDEN)]
#[case::excluded("/log*,-log-hidden/_search?expand_wildcards=all", StatusCode::OK)]
#[case::excluded_by_a_wildcard("/*,-sec*/_search", StatusCode::OK)]
#[case::another_excluded("/*,-logs-a/_search", StatusCode::FORBIDDEN)]
#[case::excluded_and_named("/*,-secret,secret/_search", StatusCode::FORBIDDEN)]
#[case::excluded_before("/secret,*,-logs-a/_search", StatusCode::FORBIDDEN)]
#[case::everything_excluded("/sec*,-secret/_search", StatusCode::FORBIDDEN)]
#[case::a_name_with_a_sign("/logs-a,-secret/_search", StatusCode::FORBIDDEN)]
#[tokio::test]
async fn a_wildcard_needs_permission_on_what_it_shows(
    #[case] path: &str,
    #[case] expected: StatusCode,
) {
    let fixture = fixture();
    hidden(&fixture.server).await;

    let (name, value) = as_user("reader");
    let answer = fixture.server.get(path).add_header(name, value).await;

    assert_eq!(answer.status_code(), expected, "{}", answer.text());
}

#[tokio::test]
async fn an_msearch_header_needs_permission_on_what_it_shows() {
    let fixture = fixture();
    hidden(&fixture.server).await;
    let body = concat!(
        "{\"index\":\"log*\"}\n{}\n",
        "{\"index\":\"log*\",\"expand_wildcards\":\"all\"}\n{}\n",
        "{\"index\":[\"log*\",1]}\n{}\n",
        "{\"index\":\"\"}\n{}\n",
    );

    let (name, value) = as_user("reader");
    let answer = fixture
        .server
        .post("/_msearch")
        .add_header(name, value)
        .text(body)
        .content_type("application/json")
        .await
        .json::<serde_json::Value>();

    let statuses: Vec<_> = (0..4)
        .map(|at| &answer["responses"][at]["status"])
        .collect();
    let (found, denied) = (&json!(200), &json!(403));
    assert_eq!(statuses, [found, denied, denied, denied], "{answer}");
}

/// Listing aliases shows those of hidden indices without being asked.
#[tokio::test]
async fn an_alias_list_needs_permission_on_hidden_indices() {
    let roles = "
logs_reader:
  index_permissions:
    - index_patterns: ['logs-*']
      allowed_actions: ['indices:admin/aliases/get']
";
    let fixture = fixture_with(&[("roles.yml", file("roles", roles))], |_| None);
    hidden(&fixture.server).await;

    let mut statuses = Vec::new();
    for path in ["/log*/_alias", "/logs-*/_alias"] {
        let (name, value) = as_user("reader");
        let answer = fixture.server.get(path).add_header(name, value).await;
        statuses.push(answer.status_code());
    }

    assert_eq!(statuses, [StatusCode::FORBIDDEN, StatusCode::OK]);
}

/// `logs-a`, and the hidden `log-hidden`.
async fn hidden(server: &axum_test::TestServer) {
    indices(server).await;
    let (name, value) = as_user("admin");
    server
        .put("/log-hidden")
        .add_header(name, value)
        .json(&json!({"settings": {"index.hidden": true}}))
        .await
        .assert_status_ok();
}
