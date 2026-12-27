//! Users whom a proxy signs in. The expected answers are those of OpenSearch 3.10.1 with the same file.

use axum::http::StatusCode;
use axum_test::TestResponse;
use edgewit_security::{audit::AuditConfig, lockout::ALLOWED_TRIES};
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    as_login, as_user,
    fixture::{Fixture, PEER, file, fixture_with},
    indices,
};

const PROXY: &str = "10.0.0.1:40000";

fn server() -> Fixture {
    let config = "
config:
  dynamic:
    http: {xff: {enabled: true, internalProxies: '10\\.0\\.0\\.1'}}
    authc:
      proxy:
        order: 0
        http_authenticator:
          type: extended-proxy
          challenge: false
          config: {user_header: x-user, roles_header: x-roles, attr_header_prefix: x-ext-}
        authentication_backend: {type: noop}
      basic: {order: 1, http_authenticator: {type: basic, challenge: true}}
";
    fixture_with(
        &[("config.yml", file("config", config))],
        |_: AuditConfig| None,
    )
}

/// The answer of `path` to a request of `peer` with `headers`.
async fn ask(
    fixture: &Fixture,
    path: &str,
    peer: &'static str,
    headers: &[(&'static str, &'static str)],
) -> TestResponse {
    let mut request = fixture.server.get(path).add_header(PEER, peer);
    for (name, value) in headers {
        request = request.add_header(*name, *value);
    }
    request.await
}

const INFO: &str = "/_plugins/_security/authinfo";

#[tokio::test]
async fn a_proxy_signs_its_users_in() {
    let fixture = server();
    indices(&fixture.server).await;
    let reader = [
        ("x-forwarded-for", "1.2.3.4"),
        ("x-user", "reader"),
        ("x-ext-dept", "ops"),
    ];
    let info: Value = ask(&fixture, INFO, PROXY, &reader).await.json();
    assert_eq!(info["user_name"], "reader");
    assert_eq!(info["remote_address"], "1.2.3.4:40000");
    assert_eq!(info["roles"], json!(["logs_reader"]));
    assert_eq!(
        info["custom_attribute_names"],
        json!(["attr.proxy.dept", "attr.proxy.username"])
    );
    let refused = ask(&fixture, "/secret/_search", PROXY, &reader).await;
    refused.assert_status(StatusCode::FORBIDDEN);
    let admin = [
        ("x-forwarded-for", "1.2.3.4"),
        ("x-user", "ann"),
        ("x-roles", "admin"),
    ];
    let allowed = ask(&fixture, "/secret/_search", PROXY, &admin).await;
    allowed.assert_status_ok();
}

/// Whoever is no proxy cannot say who they are, and neither can a proxy that does not say for whom it asks.
#[rstest]
#[case::no_proxy("10.0.0.2:40000", &[("x-forwarded-for", "1.2.3.4"), ("x-user", "admin")])]
#[case::no_client(PROXY, &[("x-user", "admin")])]
#[case::no_name(PROXY, &[("x-forwarded-for", "1.2.3.4")])]
#[tokio::test]
async fn others_sign_nobody_in(
    #[case] peer: &'static str,
    #[case] headers: &[(&'static str, &'static str)],
) {
    let fixture = server();
    let refused = ask(&fixture, INFO, peer, headers).await;
    refused.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(
        refused.header("www-authenticate"),
        r#"Basic realm="OpenSearch Security""#
    );
    let (name, value) = as_user("admin");
    let password = fixture.server.get(INFO).add_header(PEER, peer);
    password.add_header(name, value).await.assert_status_ok();
}

#[tokio::test]
async fn a_reserved_name_ends_the_search() {
    let fixture = server();
    let headers = [("x-forwarded-for", "1.2.3.4"), ("x-user", "token:x")];
    let refused = ask(&fixture, INFO, PROXY, &headers).await;
    refused.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(refused.text(), "Authentication finally failed");
    assert!(refused.maybe_header("www-authenticate").is_none());
}

#[tokio::test]
async fn a_proxy_that_names_no_address_is_told_so() {
    let fixture = server();
    let headers = [("x-forwarded-for", "foo"), ("x-user", "ann")];
    let refused = ask(&fixture, INFO, PROXY, &headers).await;
    refused.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    refused.assert_json(
        &json!({"error": {"status": "error", "reason": "Cannot resolve address foo"}}),
    );
}

/// The clients behind a proxy are blocked one by one, not the proxy with all of them.
#[tokio::test]
async fn a_blocked_client_does_not_block_its_proxy() {
    let fixture = server();
    let from = |client: &'static str, login| {
        let (name, value) = login;
        let request = fixture.server.get("/").add_header(PEER, PROXY);
        request
            .add_header("x-forwarded-for", client)
            .add_header(name, value)
    };
    for _ in 0..ALLOWED_TRIES {
        from("1.1.1.1", as_login("admin", "wrong"))
            .await
            .assert_status(StatusCode::UNAUTHORIZED);
    }
    from("1.1.1.1", as_user("admin"))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    from("2.2.2.2", as_user("admin")).await.assert_status_ok();
}
