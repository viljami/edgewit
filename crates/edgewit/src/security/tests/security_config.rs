//! `api/securityconfig` and `DELETE api/cache` (ADR 0364). The texts are those OpenSearch 3.10.1 answers.

use axum::http::{Method, StatusCode};
use axum_test::TestResponse;
use rstest::rstest;
use serde_json::{Value, json};

use super::{Fixture, as_user, fixture::fixture};

mod older_requests;

const API: &str = "/_plugins/_security/api";

async fn as_the_admin(fixture: &Fixture, method: &str, path: &str) -> TestResponse {
    let (name, value) = as_user("admin");
    let method = Method::from_bytes(method.as_bytes()).expect("method");
    let request = fixture.server.method(method, &format!("{API}/{path}"));
    request.add_header(name, value).json(&json!({})).await
}

#[tokio::test]
async fn an_admin_sees_how_users_sign_in() {
    let answer: Value = as_the_admin(&fixture(), "GET", "securityconfig")
        .await
        .json();
    let dynamic = &answer["config"]["dynamic"];
    let basic = &dynamic["authc"]["basic_internal_auth_domain"];
    assert_eq!(basic["http_authenticator"]["type"], "basic");
    let kibana = json!({
        "multitenancy_enabled": true,
        "private_tenant_enabled": true,
        "default_tenant": "",
        "server_username": "kibanaserver",
        "index": ".kibana",
        "sign_in_options": [],
        "preferred_tenants": [],
    });
    assert_eq!(dynamic["kibana"], kibana);
    let tokens = json!({"enabled": false, "max_tokens": 100, "max_duration_seconds": 7_776_000});
    assert_eq!(dynamic["api_tokens"], tokens);
}

#[rstest]
#[case::patched("PATCH", "securityconfig", 403, "Access denied")]
#[case::replaced("PUT", "securityconfig/config", 403, "Access denied")]
#[case::flushed("DELETE", "cache", 200, "Cache flushed successfully.")]
#[case::a_user("DELETE", "cache/user/uhura", 200, "Cache invalidated for user: uhura")]
#[tokio::test]
async fn an_admin_is_told(
    #[case] method: &str,
    #[case] path: &str,
    #[case] status: u16,
    #[case] message: &str,
) {
    let answer = as_the_admin(&fixture(), method, path).await;
    assert_eq!(answer.status_code().as_u16(), status);
    assert_eq!(answer.json::<Value>()["message"], message);
}

#[rstest]
#[case("PUT", "securityconfig")]
#[case("GET", "securityconfig/config")]
#[case("DELETE", "cache/uhura")]
#[tokio::test]
async fn there_is_nothing_else(#[case] method: &str, #[case] path: &str) {
    let answer = as_the_admin(&fixture(), method, path).await;
    assert!(answer.text().contains("no handler found"));
}

#[rstest]
#[case("GET", "securityconfig")]
#[case("DELETE", "cache")]
#[case("DELETE", "cache/user/admin")]
#[tokio::test]
async fn others_may_not(#[case] method: &str, #[case] path: &str) {
    let fixture = fixture();
    let (name, value) = as_user("reader");
    let method = Method::from_bytes(method.as_bytes()).expect("method");
    let request = fixture.server.method(method, &format!("{API}/{path}"));
    let answer = request.add_header(name, value).await;
    assert_eq!(answer.status_code(), StatusCode::FORBIDDEN);
}
