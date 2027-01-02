//! Requests of OpenSearch's specification that its security plugin answered until 2.19 (ADR 0516). The texts are those
//! OpenSearch 2.19.0 answers.

use axum::http::{Method, StatusCode};
use axum_test::TestResponse;
use rstest::rstest;
use serde_json::{Value, json};

use super::super::{as_user, fixture::fixture};

const MIGRATED: &str = "Can not migrate configuration because it was already migrated.";

async fn ask(user: &str, method: &str, path: &str) -> TestResponse {
    let (name, value) = as_user(user);
    let method = Method::from_bytes(method.as_bytes()).expect("method");
    let fixture = fixture();
    let path = format!("/_plugins/_security/api/{path}");
    let request = fixture.server.method(method, &path);
    request.add_header(name, value).await
}

#[rstest]
#[case("GET")]
#[case("POST")]
#[case("PUT")]
#[tokio::test]
async fn the_cache_can_only_be_emptied(#[case] method: &str) {
    let answer = ask("admin", method, "cache").await;
    assert_eq!(answer.status_code(), StatusCode::NOT_IMPLEMENTED);
    let message = format!("Method {method} not supported for this action.");
    assert_eq!(
        answer.json::<Value>(),
        json!({"status": "NOT_IMPLEMENTED", "message": message})
    );
}

#[rstest]
#[case::migrate("POST", "migrate")]
#[case::validate("GET", "validate")]
#[case::whatever_is_wrong("GET", "validate?accept_invalid=true")]
#[tokio::test]
async fn there_is_no_old_configuration_to_migrate(#[case] method: &str, #[case] path: &str) {
    let answer = ask("admin", method, path).await;
    assert_eq!(answer.status_code(), StatusCode::BAD_REQUEST);
    assert_eq!(
        answer.json::<Value>(),
        json!({"status": "BAD_REQUEST", "message": MIGRATED})
    );
}

#[rstest]
#[case(
    "accept_invalid=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case(
    "bogus=1",
    "request [/_plugins/_security/api/validate] contains unrecognized parameter: [bogus]"
)]
#[tokio::test]
async fn a_wrong_parameter_is_refused(#[case] query: &str, #[case] reason: &str) {
    let answer = ask("admin", "GET", &format!("validate?{query}")).await;
    assert_eq!(answer.status_code(), StatusCode::BAD_REQUEST);
    assert_eq!(answer.json::<Value>()["error"]["reason"], reason);
}

#[rstest]
#[case("PATCH", "cache", "DELETE, GET, POST, PUT")]
#[case("GET", "migrate", "POST")]
#[case("POST", "validate", "GET")]
#[tokio::test]
async fn another_method_is_refused(
    #[case] method: &str,
    #[case] path: &str,
    #[case] allowed: &str,
) {
    let answer = ask("admin", method, path).await;
    assert_eq!(answer.status_code(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(answer.headers()["allow"], allowed);
}

#[rstest]
#[case("GET", "cache")]
#[case("POST", "migrate")]
#[case("GET", "validate")]
#[tokio::test]
async fn others_are_not_told(#[case] method: &str, #[case] path: &str) {
    let answer = ask("reader", method, path).await;
    assert_eq!(answer.status_code(), StatusCode::FORBIDDEN);
}
