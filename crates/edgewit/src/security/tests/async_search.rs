//! Asynchronous searches as OpenSearch's security plugin guards them: who may submit one, and that a result is for
//! users with the backend roles of the one who sent the search.

use axum::http::StatusCode;
use axum_test::{TestResponse, TestServer};
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    as_user,
    fixture::{Fixture, fixture_with},
    indices, reason,
};

const API: &str = "/_plugins/_asynchronous_search";

const USERS: &str = "
admin:
  hash: HASH
  backend_roles: [admin]
reader:
  hash: HASH
  backend_roles: [ops, night]
writer:
  hash: HASH
  backend_roles: [ops]
other:
  hash: HASH
";

const ROLES: &str = "
searcher:
  cluster_permissions: ['cluster:admin/opendistro/asynchronous_search/*']
  index_permissions:
    - index_patterns: ['logs-*']
      allowed_actions: [read]
only_reads:
  index_permissions:
    - index_patterns: ['*']
      allowed_actions: [read]
";

const MAPPING: &str = "
all_access:
  backend_roles: [admin]
searcher:
  users: [reader, writer]
only_reads:
  users: [other]
";

async fn guarded() -> Fixture {
    let files = [
        (
            "internal_users.yml",
            super::fixture::file("internalusers", USERS),
        ),
        ("roles.yml", super::fixture::file("roles", ROLES)),
        (
            "roles_mapping.yml",
            super::fixture::file("rolesmapping", MAPPING),
        ),
    ];
    let fixture = fixture_with(&files, |_| None);
    indices(&fixture.server).await;
    fixture
}

async fn submit(server: &TestServer, user: &str, path: &str, body: &Value) -> TestResponse {
    let (name, value) = as_user(user);
    let query = "keep_on_completion=true&wait_for_completion_timeout=10s";
    server
        .post(&format!("{path}{API}?{query}"))
        .add_header(name, value)
        .json(body)
        .await
}

#[rstest]
#[case::allowed("reader", "/logs-a", None)]
#[case::another_index("reader", "/secret", Some("indices:data/read/search"))]
#[case::every_index("reader", "", Some("indices:data/read/search"))]
#[case::not_in_the_background(
    "other",
    "/logs-a",
    Some("cluster:admin/opendistro/asynchronous_search/submit")
)]
#[tokio::test]
async fn a_search_needs_both_permissions(
    #[case] user: &str,
    #[case] path: &str,
    #[case] lacking: Option<&str>,
) {
    let fixture = guarded().await;

    let answer = submit(&fixture.server, user, path, &json!({})).await;

    let Some(action) = lacking else {
        answer.assert_status_ok();
        return;
    };
    answer.assert_status(StatusCode::FORBIDDEN);
    let reason = reason(&answer);
    assert!(reason.contains(&format!("[{action}]")), "{reason}");
}

#[rstest]
#[case::with_the_permission("reader", StatusCode::OK)]
#[case::without_it("other", StatusCode::FORBIDDEN)]
#[tokio::test]
async fn a_point_in_time_needs_the_permission_to_submit(
    #[case] user: &str,
    #[case] expected: StatusCode,
) {
    let fixture = guarded().await;
    let (name, value) = as_user(user);
    let opened: Value = fixture
        .server
        .post("/logs-a/_search/point_in_time?keep_alive=1m")
        .add_header(name, value)
        .await
        .json();
    let body = json!({"pit": {"id": opened["pit_id"]}});

    let answer = submit(&fixture.server, user, "", &body).await;

    answer.assert_status(expected);
}

#[rstest]
#[case::the_same_user("reader", "reader", StatusCode::OK)]
#[case::fewer_roles("reader", "writer", StatusCode::NOT_FOUND)]
#[case::more_roles("writer", "reader", StatusCode::OK)]
#[case::an_admin_without_the_roles("reader", "admin", StatusCode::NOT_FOUND)]
#[tokio::test]
async fn a_result_is_for_users_with_the_roles_of_its_owner(
    #[case] owner: &str,
    #[case] user: &str,
    #[case] expected: StatusCode,
) {
    let fixture = guarded().await;
    let server = &fixture.server;
    let submitted: Value = submit(server, owner, "/logs-a", &json!({})).await.json();
    let path = format!("{API}/{}", submitted["id"].as_str().expect("an id"));
    let (name, value) = as_user(user);

    let read = server
        .get(&path)
        .add_header(name.clone(), value.clone())
        .await;
    let deleted = server.delete(&path).add_header(name, value).await;

    read.assert_status(expected);
    deleted.assert_status(expected);
}
