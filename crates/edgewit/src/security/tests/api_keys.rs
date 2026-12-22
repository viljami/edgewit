//! API keys (ADR 0089): `/_plugins/_security/api/apitokens` and `Authorization: ApiKey`, as the security plugin of
//! OpenSearch 3.7 answers them.

use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum_test::{TestResponse, TestServer};
use edgewit_security::apitoken::Settings;
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    as_user,
    audit::{audited_with_tokens, events},
    fixture::{Fixture, fixture_with_tokens},
    indices,
};
use crate::security::{store, tokens::Tokens};

const API: &str = "/_plugins/_security/api/apitokens";

fn on() -> Settings {
    Settings {
        enabled: true,
        ..Settings::default()
    }
}

fn keys() -> Fixture {
    fixture_with_tokens(&[], |_| None, on())
}

fn api_key(token: &str) -> (HeaderName, HeaderValue) {
    (
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("ApiKey {token}")).expect("header"),
    )
}

async fn send(
    server: &TestServer,
    (name, value): (HeaderName, HeaderValue),
    method: &str,
    path: &str,
    body: Option<Value>,
) -> TestResponse {
    let request = match method {
        "POST" => server.post(path),
        "PUT" => server.put(path),
        "DELETE" => server.delete(path),
        _ => server.get(path),
    }
    .add_header(name, value);
    match body {
        Some(body) => request.json(&body).await,
        None => request.await,
    }
}

/// A key that monitors the cluster and reads `logs-*`: its id and token.
async fn created(server: &TestServer, name: &str) -> (String, String) {
    let body = json!({
        "name": name,
        "duration_seconds": 86_400,
        "cluster_permissions": ["cluster_monitor"],
        "index_permissions": [{"index_pattern": ["logs-*"], "allowed_actions": ["read"]}]
    });
    let response = send(server, as_user("admin"), "POST", API, Some(body)).await;
    response.assert_status_ok();
    let answer: Value = response.json();
    (
        answer["id"].as_str().expect("id").to_owned(),
        answer["token"].as_str().expect("token").to_owned(),
    )
}

#[tokio::test]
async fn a_key_signs_in_as_its_own_user_with_its_own_permissions() {
    let fixture = keys();
    let server = &fixture.server;
    indices(server).await;
    let (_, token) = created(server, "pipeline").await;

    let info: Value = send(
        server,
        api_key(&token),
        "GET",
        "/_plugins/_security/authinfo",
        None,
    )
    .await
    .json();
    let health = send(server, api_key(&token), "GET", "/_cluster/health", None).await;
    let allowed = send(server, api_key(&token), "GET", "/logs-a/_search", None).await;
    let other = send(server, api_key(&token), "GET", "/secret/_search", None).await;
    let delete = send(server, api_key(&token), "DELETE", "/logs-a", None).await;

    assert!(token.starts_with("os_"));
    assert_eq!(info["user_name"], "token:pipeline");
    health.assert_status_ok();
    allowed.assert_status_ok();
    other.assert_status(StatusCode::FORBIDDEN);
    delete.assert_status(StatusCode::FORBIDDEN);
}

#[rstest]
#[case::tampered(|token: &str| token[..token.len() - 1].to_owned())]
#[case::unknown(|_: &str| "os_unknown".to_owned())]
#[tokio::test]
async fn a_wrong_key_is_unauthorized(#[case] change: fn(&str) -> String) {
    let fixture = keys();
    let (_, token) = created(&fixture.server, "pipeline").await;

    let response = send(
        &fixture.server,
        api_key(&change(&token)),
        "GET",
        "/_cluster/health",
        None,
    )
    .await;

    response.assert_status(StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_revoked_key_is_unauthorized_and_still_listed() {
    let fixture = keys();
    let server = &fixture.server;
    let (id, token) = created(server, "pipeline").await;

    let revoked: Value = send(
        server,
        as_user("admin"),
        "DELETE",
        &format!("{API}/{id}"),
        None,
    )
    .await
    .json();
    let after = send(server, api_key(&token), "GET", "/_cluster/health", None).await;
    let listed: Value = send(server, as_user("admin"), "GET", API, None)
        .await
        .json();

    assert_eq!(
        revoked,
        json!({"message": format!("Token {id} revoked successfully.")})
    );
    after.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(listed[0]["id"], id.as_str());
    assert!(listed[0]["revoked_at"].is_i64());
}

#[tokio::test]
async fn the_list_shows_every_key_without_its_token_or_hash() {
    let fixture = keys();
    let server = &fixture.server;
    let (id, token) = created(server, "pipeline").await;

    let listed: Value = send(server, as_user("admin"), "GET", API, None)
        .await
        .json();

    let key = &listed[0];
    assert_eq!(key["id"], id.as_str());
    assert_eq!(key["name"], "pipeline");
    assert_eq!(key["created_by"], "admin");
    assert_eq!(key["cluster_permissions"], json!(["cluster_monitor"]));
    assert_eq!(
        key["index_permissions"],
        json!([{"index_pattern": ["logs-*"], "allowed_actions": ["read"]}])
    );
    assert_eq!(
        key["expires_at"].as_i64().expect("expires") - key["iat"].as_i64().expect("iat"),
        86_400_000
    );
    assert!(key.get("token_hash").is_none());
    assert!(!listed.to_string().contains(&token));
}

#[tokio::test]
async fn keys_are_kept_as_hashes_across_restarts() {
    let fixture = keys();
    let (_, token) = created(&fixture.server, "pipeline").await;
    let dir = fixture.dirs.1.path().join(store::DIR);

    let kept = std::fs::read_to_string(dir.join("api_tokens.json")).expect("file");
    let reloaded = Tokens::load(&dir, on()).expect("reload");

    assert!(!kept.contains(&token));
    assert!(kept.contains("pipeline"));
    assert_eq!(format!("{reloaded:?}").matches("pipeline").count(), 1);
}

#[tokio::test]
async fn keys_another_node_wrote_are_read_again() {
    let fixture = keys();
    let dir = fixture.dirs.1.path().join(store::DIR);
    let stale = Tokens::load(&dir, on()).expect("load");
    let (_, token) = created(&fixture.server, "pipeline").await;

    stale.reload().expect("reload");

    assert_eq!(format!("{stale:?}").matches("pipeline").count(), 1);
    assert!(!format!("{stale:?}").contains(&token));
}

#[rstest]
#[case::security_api("GET", "/_plugins/_security/api/internalusers")]
#[case::account("GET", "/_plugins/_security/api/account")]
#[case::more_keys("POST", API)]
#[tokio::test]
async fn a_key_cannot_call_the_security_api(#[case] method: &str, #[case] path: &str) {
    let fixture = keys();
    let (_, token) = created(&fixture.server, "pipeline").await;

    let response = send(
        &fixture.server,
        api_key(&token),
        method,
        path,
        Some(json!({"name": "more"})),
    )
    .await;

    response.assert_status(StatusCode::FORBIDDEN);
    assert_eq!(
        response.json::<Value>()["message"],
        "No permission to access REST API: API tokens cannot be used to call the Security REST API"
    );
}

#[tokio::test]
async fn only_security_admins_manage_keys() {
    let fixture = keys();

    let response = send(&fixture.server, as_user("reader"), "GET", API, None).await;

    response.assert_status(StatusCode::FORBIDDEN);
    assert_eq!(
        response.json::<Value>()["message"],
        "No permission to access REST API: User does not have required security API access"
    );
}

#[tokio::test]
async fn keys_are_off_by_default() {
    let fixture = fixture_with_tokens(&[], |_| None, Settings::default());

    let response = send(&fixture.server, as_user("admin"), "GET", API, None).await;

    response.assert_status(StatusCode::FORBIDDEN);
    assert_eq!(
        response.json::<Value>()["message"],
        "API tokens are not enabled."
    );
}

#[rstest]
#[case::unknown_field(json!({"name": "x", "foo": 1}), 400, "Invalid request: [create_api_token_request] unknown field [foo]")]
#[case::taken_name(json!({"name": "pipeline", "duration_seconds": 60}), 400, "A token with name 'pipeline' already exists.")]
#[case::too_long(json!({"name": "x", "duration_seconds": 7_776_001}), 400, "Token duration exceeds the maximum allowed duration of 7776000 seconds.")]
#[tokio::test]
async fn a_key_that_cannot_be_made_is_refused(
    #[case] body: Value,
    #[case] status: u16,
    #[case] error: &str,
) {
    let fixture = keys();
    created(&fixture.server, "pipeline").await;

    let response = send(&fixture.server, as_user("admin"), "POST", API, Some(body)).await;

    response.assert_status(StatusCode::from_u16(status).expect("status"));
    assert_eq!(response.json::<Value>(), json!({"error": error}));
}

#[tokio::test]
async fn creating_and_revoking_are_audited_and_a_key_signs_in_as_its_user() {
    // Every category, so the key's GRANTED_PRIVILEGES are recorded too.
    let every = "  audit:\n    disabled_categories: [NONE]\n";
    let (fixture, mut receive) = audited_with_tokens(Some(every), on());
    let server = &fixture.server;
    let (id, token) = created(server, "audited").await;
    send(server, api_key(&token), "GET", "/_cluster/health", None)
        .await
        .assert_status_ok();
    send(
        server,
        as_user("admin"),
        "DELETE",
        &format!("{API}/{id}"),
        None,
    )
    .await
    .assert_status_ok();

    let events = events(&mut receive);

    let writes: Vec<&Value> = events
        .iter()
        .filter(|event| event["audit_category"] == "API_TOKEN_WRITE")
        .collect();
    assert_eq!(writes.len(), 2);
    assert_eq!(writes[0]["audit_request_effective_user"], "admin");
    assert_eq!(
        writes[0]["audit_compliance_diff_content"],
        r#"{"action":"created","token_name":"audited"}"#
    );
    assert_eq!(
        writes[1]["audit_compliance_diff_content"],
        format!(r#"{{"action":"revoked","token_id":"{id}"}}"#)
    );
    assert!(
        events
            .iter()
            .any(|event| event["audit_category"] == "GRANTED_PRIVILEGES"
                && event["audit_request_effective_user"] == "token:audited")
    );
}
