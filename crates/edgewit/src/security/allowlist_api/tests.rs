//! What is answered with an allowlist, and `api/allowlist`. The texts are those OpenSearch 3.10.1 answers.

use axum::http::Method;
use axum_test::TestResponse;
use rstest::rstest;
use serde_json::{Value, json};

use crate::security::tests::{
    PASSWORD, as_login,
    fixture::{Fixture, file, fixture, fixture_with},
};

const API: &str = "/_plugins/_security/api/allowlist";

/// A server whose `writer` may change the allowlist, which is on and has `requests` (YAML).
fn listed(requests: &str) -> Fixture {
    let roles = "
logs_reader:
  cluster_permissions: ['*']
logs_writer:
  cluster_permissions: ['restapi:admin/allowlist']
";
    let list = format!("config:\n  enabled: true\n  requests:\n{requests}");
    let files = [
        ("roles.yml", file("roles", roles)),
        ("allowlist.yml", file("allowlist", &list)),
    ];
    fixture_with(&files, |_| None)
}

async fn ask(
    fixture: &Fixture,
    user: &str,
    (method, path): (Method, &str),
    body: Option<&Value>,
) -> TestResponse {
    let (name, value) = as_login(user, PASSWORD);
    let request = fixture.server.method(method, path).add_header(name, value);
    match body {
        Some(body) => request.json(body).await,
        None => request.await,
    }
}

async fn status(fixture: &Fixture, user: &str, method: Method, path: &str) -> u16 {
    let answer = ask(fixture, user, (method, path), None).await;
    answer.status_code().as_u16()
}

#[rstest]
#[case("/_cluster/settings", 200)]
#[case("/_cluster/settings?flat_settings=true", 200)]
#[case("/logs/_doc/%31", 404)]
#[case("/_cluster/health", 403)]
#[case("/", 403)]
#[case("/_plugins/_security/authinfo", 403)]
#[case("/_plugins/_security/api/roles", 403)]
// Whoever may not change the list is not let through to be told so.
#[case(API, 403)]
#[tokio::test]
async fn an_admin_gets_only_what_is_listed(#[case] path: &str, #[case] expected: u16) {
    let fixture = listed("    /_cluster/settings: [GET]\n    /logs/_doc/1/: [GET]\n");
    let answer = ask(&fixture, "admin", (Method::GET, path), None).await;
    assert_eq!(answer.status_code().as_u16(), expected);
    if expected == 403 {
        let why = format!("GET {path} API not allowlisted");
        answer.assert_json(&json!({"error": why, "status": "FORBIDDEN"}));
    }
}

#[tokio::test]
async fn requests_without_credentials_are_checked_too() {
    let fixture = listed("    /_plugins/_security/health: [GET]\n");
    let health = |method| fixture.server.method(method, "/_plugins/_security/health");
    assert_eq!(health(Method::GET).await.status_code().as_u16(), 200);
    assert_eq!(health(Method::POST).await.status_code().as_u16(), 403);
    // Who does not sign in learns nothing of the list.
    let unknown = fixture.server.get("/_cluster/health").await;
    assert_eq!(unknown.status_code().as_u16(), 401);
}

#[tokio::test]
async fn a_listed_request_may_send_others() {
    let fixture = listed("    /_search/template: [POST]\n");
    let body = json!({"source": {"query": {"match_all": {}}}});
    let template = (Method::POST, "/_search/template");
    let answer = ask(&fixture, "admin", template, Some(&body)).await;
    answer.assert_status_ok();
    let search = ask(&fixture, "admin", (Method::POST, "/_search"), None).await;
    assert_eq!(search.status_code().as_u16(), 403);
}

#[tokio::test]
async fn whoever_may_change_it_can_turn_it_off() {
    let fixture = listed("    /_cat/nodes: [GET]\n");
    let shown = ask(&fixture, "writer", (Method::GET, API), None).await;
    let config = json!({"enabled": true, "requests": {"/_cat/nodes": ["GET"]}});
    shown.assert_json(&json!({"config": config}));
    assert_eq!(
        status(&fixture, "writer", Method::GET, "/_cluster/health").await,
        403
    );

    let off = json!([{"op": "replace", "path": "/config/enabled", "value": false}]);
    let answer = ask(&fixture, "writer", (Method::PATCH, API), Some(&off)).await;
    answer.assert_json(&json!({"status": "OK", "message": "Resource updated."}));
    assert_eq!(
        status(&fixture, "admin", Method::GET, "/_cluster/health").await,
        200
    );

    let on = json!({"enabled": true});
    let answer = ask(&fixture, "writer", (Method::PUT, API), Some(&on)).await;
    answer.assert_json(&json!({"status": "OK", "message": "'config' updated."}));
    assert_eq!(
        status(&fixture, "admin", Method::GET, "/_cat/nodes").await,
        403
    );
    let stored = fixture.dirs.1.path().join("_security/allowlist.json");
    let stored: Value =
        serde_json::from_slice(&std::fs::read(stored).expect("a file")).expect("json");
    assert_eq!(stored, json!({"enabled": true, "requests": {}}));
}

#[tokio::test]
async fn access_to_the_rest_api_is_not_enough() {
    let fixture = fixture();
    let refused = ask(&fixture, "admin", (Method::GET, API), None).await;
    assert_eq!(refused.status_code().as_u16(), 403);
    refused.assert_json(&json!({"status": "FORBIDDEN", "message": "Access denied"}));
}

#[tokio::test]
async fn other_methods_and_older_paths_do_not_exist() {
    let fixture = fixture();
    let refused = ask(&fixture, "admin", (Method::DELETE, API), None).await;
    assert_eq!(refused.status_code().as_u16(), 405);
    assert!(refused.text().contains("allowed: [GET, PATCH, PUT]"));
    let older = "/_opendistro/_security/api/allowlist";
    let refused = ask(&fixture, "admin", (Method::GET, older), None).await;
    assert!(refused.text().contains("no handler found"));
}
