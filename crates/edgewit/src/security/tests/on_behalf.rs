//! Tokens on behalf of a user (ADR 0399). The answers are those that OpenSearch 3.10.1 gives, but for the bodies that it
//! fails on or passes over.

use axum::http::{HeaderValue, Method, StatusCode, header};
use axum_test::TestResponse;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    Fixture, NEW_PASSWORD, PASSWORD, as_user,
    fixture::{file, fixture_with},
    restricted::admin,
};

const PATH: &str = "/_plugins/_security/api/generateonbehalfoftoken";
const API: &str = "/_plugins/_security/api";

/// A server that issues tokens, on which `reader` may ask for one.
async fn issuing() -> Fixture {
    let signing = STANDARD.encode("changeme".repeat(8));
    let hiding = STANDARD.encode("changeme".repeat(4));
    let config = format!(
        "config:
  dynamic:
    on_behalf_of: {{enabled: true, signing_key: '{signing}', encryption_key: '{hiding}'}}
    authc:
      basic: {{http_authenticator: {{type: basic}}, authentication_backend: {{type: internal}}}}
"
    );
    let fixture = fixture_with(&[("config.yml", file("config", &config))], |_| None);
    let role = json!({"cluster_permissions": ["security:obo/create"]});
    let server = &fixture.server;
    admin(server, "PUT", &format!("{API}/roles/issuer"), &role).await;
    let users = json!({"users": ["reader"]});
    admin(server, "PUT", &format!("{API}/rolesmapping/issuer"), &users).await;
    for index in ["logs-1", "other"] {
        let path = format!("/{index}/_doc/1?refresh=true");
        admin(server, "PUT", &path, &json!({"n": 1})).await;
    }
    fixture
}

/// The answer to `method` `path` with the `Authorization` header `credentials`.
async fn ask(
    fixture: &Fixture,
    credentials: &HeaderValue,
    (method, path): (Method, &str),
    body: Option<&Value>,
) -> TestResponse {
    let request = fixture.server.method(method, path);
    let request = request.add_header(header::AUTHORIZATION, credentials);
    match body {
        Some(body) => request.json(body).await,
        None => request.await,
    }
}

/// The `Authorization` header with a new token of `user`.
async fn token(fixture: &Fixture, user: &str) -> HeaderValue {
    let body = json!({"service": "reports"});
    let answer = ask(fixture, &as_user(user).1, (Method::POST, PATH), Some(&body)).await;
    let answer: Value = answer.json();
    assert_eq!(
        (&answer["user"], &answer["durationSeconds"]),
        (&json!(user), &json!(300))
    );
    let token = answer["authenticationToken"].as_str().expect("a token");
    HeaderValue::from_str(&format!("Bearer {token}")).expect("header")
}

#[tokio::test]
async fn a_token_acts_as_its_user() {
    let fixture = issuing().await;
    let token = token(&fixture, "reader").await;

    let who = "/_plugins/_security/authinfo";
    let who: Value = ask(&fixture, &token, (Method::GET, who), None).await.json();
    assert_eq!(who["user_name"], "reader");
    assert_eq!(who["backend_roles"], json!([]));
    assert_eq!(who["roles"], json!(["issuer", "logs_reader"]));
    let names = ["aud", "encrypted_roles", "exp", "iat", "iss", "nbf", "sub"];
    let names = names.map(|name| format!("attr.jwt.{name}"));
    assert_eq!(who["custom_attribute_names"], json!(names));

    let read = ask(&fixture, &token, (Method::GET, "/logs-1/_search"), None).await;
    assert_eq!(read.status_code(), StatusCode::OK);
    let other = ask(&fixture, &token, (Method::GET, "/other/_search"), None).await;
    let other: Value = other.json();
    let expected = "no permissions for [indices:data/read/search] and User [name=reader, backend_roles=[], \
                    requestedTenant=null]";
    assert_eq!(other["error"]["reason"], expected);
}

#[tokio::test]
async fn a_token_keeps_the_roles_of_then() {
    let fixture = issuing().await;
    let token = token(&fixture, "reader").await;
    let nobody = json!({"users": ["nobody"]});
    let mapping = format!("{API}/rolesmapping/logs_reader");
    admin(&fixture.server, "PUT", &mapping, &nobody).await;

    let search = |credentials: HeaderValue| {
        let fixture = &fixture;
        async move {
            let answer = ask(
                fixture,
                &credentials,
                (Method::GET, "/logs-1/_search"),
                None,
            );
            answer.await.status_code()
        }
    };
    assert_eq!(search(as_user("reader").1).await, StatusCode::FORBIDDEN);
    assert_eq!(search(token).await, StatusCode::OK);
}

#[tokio::test]
async fn a_token_makes_no_token_key_or_password() {
    let fixture = issuing().await;
    let token = token(&fixture, "admin").await;

    let answer = ask(&fixture, &token, (Method::POST, PATH), Some(&json!({}))).await;
    assert_eq!(answer.status_code(), StatusCode::FORBIDDEN);
    answer.assert_text("Token-authenticated users cannot create new tokens");

    let account = format!("{API}/account");
    let change = json!({"current_password": PASSWORD, "password": NEW_PASSWORD});
    let answer = ask(&fixture, &token, (Method::PUT, &account), Some(&change)).await;
    assert_eq!(answer.status_code(), StatusCode::FORBIDDEN);
    let why = "Token-authenticated users cannot change passwords";
    assert_eq!(answer.json::<Value>()["message"], why);

    let keys = format!("{API}/apitokens");
    let key =
        json!({"name": "k", "cluster_permissions": ["cluster_monitor"], "duration_seconds": 60});
    let answer = ask(&fixture, &token, (Method::POST, &keys), Some(&key)).await;
    assert_eq!(answer.status_code(), StatusCode::FORBIDDEN);
    let why = "Token-authenticated users cannot create new tokens";
    assert_eq!(answer.json::<Value>()["message"], why);
}

#[rstest]
#[case::not_allowed(
    "writer",
    "{}",
    403,
    "no permissions for [security:obo/create] and User [name=writer, backend_roles=[], requestedTenant=null]"
)]
#[case::unknown(
    "reader",
    r#"{"x":1}"#,
    400,
    r#"{"error":"Unrecognized parameter: x"}"#
)]
#[case::no_time(
    "reader",
    r#"{"durationSeconds":0}"#,
    400,
    r#"{"error":"The expiration time should be a positive integer"}"#
)]
#[case::no_body(
    "reader",
    "",
    400,
    r#"{"reason":"Request body required for this action.","status":"error"}"#
)]
#[tokio::test]
async fn a_request_is_refused(
    #[case] user: &str,
    #[case] body: &str,
    #[case] status: u16,
    #[case] text: &str,
) {
    let fixture = issuing().await;
    let request = fixture.server.post(PATH).text(body.to_owned());
    let (name, value) = as_user(user);
    let answer = request.add_header(name, value).await;

    assert_eq!(answer.status_code().as_u16(), status);
    answer.assert_text(text);
}

#[tokio::test]
async fn no_token_without_keys() {
    let fixture = super::fixture();
    let admin = as_user("admin").1;

    let answer = ask(&fixture, &admin, (Method::POST, PATH), Some(&json!({}))).await;
    assert_eq!(answer.status_code(), StatusCode::BAD_REQUEST);
    answer.assert_text(
        "The OnBehalfOf token generating API has been disabled, see {link to doc} for more information on this feature.",
    );
    let answer = ask(&fixture, &admin, (Method::GET, PATH), None).await;
    let reason =
        format!("Incorrect HTTP method for uri [{PATH}] and method [GET], allowed: [POST]");
    assert_eq!(answer.json::<Value>()["error"]["reason"], reason);
}

#[tokio::test]
async fn a_token_that_nobody_issued_does_not_sign_in() {
    let fixture = issuing().await;
    let mut token = token(&fixture, "reader").await.as_bytes().to_vec();
    let last = token.len() - 2;
    token[last] = if token[last] == b'A' { b'B' } else { b'A' };
    let token = HeaderValue::from_bytes(&token).expect("header");

    let answer = ask(&fixture, &token, (Method::GET, "/logs-1/_search"), None).await;
    assert_eq!(answer.status_code(), StatusCode::UNAUTHORIZED);
}
