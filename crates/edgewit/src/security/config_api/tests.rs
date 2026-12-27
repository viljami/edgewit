//! Changes to how users sign in, over the REST API. The texts are those OpenSearch 3.10.1 answers, but for refusals of a
//! configuration that it takes and then breaks on.

use axum::http::{HeaderName, HeaderValue, Method};
use axum_test::TestResponse;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rstest::rstest;
use serde_json::{Value, json};

use crate::security::tests::{
    PASSWORD, as_login,
    fixture::{Fixture, file, fixture_with},
};

const API: &str = "/_plugins/_security/api/securityconfig";
const WHOLE: &str = "/_plugins/_security/api/securityconfig/config";

/// A server on which `writer` may change how users sign in, and that issues tokens on behalf of users.
fn changeable() -> Fixture {
    let roles = "
logs_reader:
  cluster_permissions: ['*']
logs_writer:
  cluster_permissions: ['restapi:admin/config/update']
";
    let [signing, hiding] = [8, 4].map(|times| STANDARD.encode("changeme".repeat(times)));
    let config = format!(
        "config:
  dynamic:
    on_behalf_of: {{enabled: true, signing_key: '{signing}', encryption_key: '{hiding}'}}
    authc:
      basic: {{http_authenticator: {{type: basic}}, authentication_backend: {{type: internal}}}}
"
    );
    let files = [
        ("roles.yml", file("roles", roles)),
        ("config.yml", file("config", &config)),
    ];
    fixture_with(&files, |_| None)
}

async fn ask(
    fixture: &Fixture,
    user: &str,
    (method, path): (Method, &str),
    body: &Value,
) -> TestResponse {
    let (name, value) = as_login(user, PASSWORD);
    let request = fixture.server.method(method, path).add_header(name, value);
    request.json(body).await
}

/// `config.dynamic` as `writer` sees it.
async fn shown(fixture: &Fixture) -> Value {
    let answer = ask(fixture, "writer", (Method::GET, API), &json!(null)).await;
    answer.assert_status_ok();
    answer.json::<Value>()["config"]["dynamic"].take()
}

/// The status of a request from a client without credentials that `headers` describe.
async fn status(fixture: &Fixture, headers: &[(&'static str, &str)]) -> u16 {
    let mut request = fixture.server.get("/_plugins/_security/authinfo");
    for (name, value) in headers {
        let value = HeaderValue::from_str(value).expect("a value");
        request = request.add_header(HeaderName::from_static(name), value);
    }
    request.await.status_code().as_u16()
}

#[tokio::test]
async fn a_patch_is_in_force_at_once() {
    let fixture = changeable();
    assert_eq!(status(&fixture, &[]).await, 401);
    let path = "/config/dynamic/http/anonymous_auth_enabled";
    let turned_on = json!([{"op": "replace", "path": path, "value": true}]);
    let answer = ask(&fixture, "writer", (Method::PATCH, API), &turned_on).await;
    answer.assert_json(&json!({"status": "OK", "message": "Resource updated."}));
    assert_eq!(status(&fixture, &[]).await, 200);
    assert_eq!(
        shown(&fixture).await["http"]["anonymous_auth_enabled"],
        true
    );
    let again = ask(&fixture, "writer", (Method::PATCH, API), &turned_on).await;
    again.assert_json(&json!({"status": "OK", "message": "No updates required"}));
}

/// What `GET` shows can be sent back: the keys it hides stay, so tokens issued before still count.
#[tokio::test]
async fn hidden_keys_are_kept() {
    let fixture = changeable();
    let mut dynamic = shown(&fixture).await;
    assert_eq!(dynamic["on_behalf_of"]["signing_key"], "**********");
    dynamic["do_not_fail_on_forbidden"] = true.into();
    let body = json!({"dynamic": dynamic});
    let answer = ask(&fixture, "writer", (Method::PUT, WHOLE), &body).await;
    answer.assert_json(&json!({"status": "OK", "message": "'config' updated."}));
    assert_eq!(shown(&fixture).await, dynamic);

    let stored = fixture.dirs.1.path().join("_security/sign_in.json");
    let stored: Value =
        serde_json::from_slice(&std::fs::read(stored).expect("a file")).expect("json");
    let key = STANDARD.encode("changeme".repeat(8));
    assert_eq!(stored["on_behalf_of"]["signing_key"], key);
    assert_eq!(
        stored["kibana"],
        Value::Null,
        "Edgewit's own settings say that"
    );
}

/// Whoever signed in with a password does so no longer once no domain takes one.
#[tokio::test]
async fn a_way_to_sign_in_can_be_replaced() {
    let fixture = changeable();
    let ann = [("x-forwarded-for", "10.0.0.1"), ("x-user", "ann")];
    let body = json!({"dynamic": {
        "http": {"xff": {"enabled": true, "internalProxies": ".*"}},
        "authc": {"proxy": {
            "http_authenticator": {"type": "proxy", "config": {"user_header": "x-user"}},
            "authentication_backend": {"type": "noop"},
        }},
    }});
    let answer = ask(&fixture, "writer", (Method::PUT, WHOLE), &body).await;
    answer.assert_status_ok();
    let (_, password) = as_login("writer", PASSWORD);
    let password = password.to_str().expect("text");
    assert_eq!(status(&fixture, &[("authorization", password)]).await, 401);
    // The client of a test has no address, and so no proxy counts.
    assert_eq!(status(&fixture, &ann).await, 401);
}

#[rstest]
#[case::nobody_could_sign_in(json!({"authc": {}}), "no authentication domain in authc is on")]
#[case::not_supported(
    json!({"authc": {"a": {"http_authenticator": {"type": "hosts"}}}}),
    "authc.a: the http_authenticator [hosts] with the authentication_backend [intern] is not supported: set http_enabled to false"
)]
#[case::a_missing_file(
    json!({"authc": {"a": {
        "http_authenticator": {"type": "basic"},
        "authentication_backend": {"type": "ldap", "config": {"enable_ssl": true, "pemtrustedcas_filepath": "none.pem"}},
    }}}),
    "none.pem"
)]
#[tokio::test]
async fn what_would_not_work_is_refused(#[case] dynamic: Value, #[case] why: &str) {
    let fixture = changeable();
    let before = shown(&fixture).await;
    let body = json!({"dynamic": dynamic});
    let answer = ask(&fixture, "writer", (Method::PUT, WHOLE), &body).await;
    assert_eq!(answer.status_code().as_u16(), 400);
    let reason = answer.json::<Value>()["reason"].to_string();
    assert!(reason.contains(why), "{reason}");
    assert!(!reason.contains("config.yml"), "{reason}");
    assert_eq!(shown(&fixture).await, before);
}

#[tokio::test]
async fn access_to_the_rest_api_is_not_enough() {
    let fixture = changeable();
    let body = json!({"dynamic": {}});
    let refused = ask(&fixture, "admin", (Method::PUT, WHOLE), &body).await;
    assert_eq!(refused.status_code().as_u16(), 403);
    refused.assert_json(&json!({"status": "FORBIDDEN", "message": "Access denied"}));
}
