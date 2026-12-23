//! Signing in at a SAML provider of the test, as Dashboards does it for a browser.

use std::sync::RwLock;

use axum::{Router, http::StatusCode, routing::get};
use axum_test::TestResponse;
use chrono::{SecondsFormat, TimeDelta, Utc};
use edgewit_security::{
    audit::{AuditConfig, Node},
    lockout::ALLOWED_TRIES,
};
use edgewit_testkit_saml::{DASHBOARDS, ISSUER, Provider, SERVICE, answer};
use rstest::rstest;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::*;
use crate::security::{
    audit::Auditor,
    tests::{
        PASSWORD, as_login,
        fixture::{Fixture, PEER, fixture_with},
    },
};

const INFO: &str = "/_plugins/_security/authinfo";

/// `config.yml` with a SAML domain with `idp` as its provider, and passwords in a domain that asks for them or not.
fn config(idp: &Value, passwords_first: bool) -> String {
    let domain = |order: u8, authenticator: Value, backend: &str| {
        json!({
            "order": order,
            "http_authenticator": authenticator,
            "authentication_backend": {"type": backend},
        })
    };
    let settings = json!({
        "idp": idp,
        "sp": {"entity_id": SERVICE},
        "kibana_url": DASHBOARDS,
        "roles_key": "roles",
        "exchange_key": "changeme-changeme-changeme-changeme",
    });
    let saml = json!({"type": "saml", "challenge": true, "config": settings});
    let basic = json!({"type": "basic", "challenge": passwords_first});
    json!({
        "_meta": {"type": "config", "config_version": 2},
        "config": {"dynamic": {"authc": {
            "passwords": domain(0, basic, "intern"),
            "company": domain(1, saml, "noop"),
        }}},
    })
    .to_string()
}

fn known(provider: &Provider) -> Value {
    json!({"entity_id": ISSUER, "metadata_content": provider.metadata()})
}

fn server(idp: &Value) -> Fixture {
    fixture_with(&[("config.yml", config(idp, false))], |_: AuditConfig| None)
}

/// The id of the request in a 401 that sends a user to the provider.
fn request_id(response: &TestResponse) -> String {
    response.assert_status(StatusCode::UNAUTHORIZED);
    response.assert_text("");
    let header = response.header("www-authenticate");
    let header = header.to_str().expect("text");
    let start = r#"X-Security-IdP realm="OpenSearch Security" location="http://idp.example/sso?SAMLRequest="#;
    assert!(header.starts_with(start), "{header}");
    let (_, id) = header.split_once(r#"requestId=""#).expect("an id");
    id.trim_end_matches('"').to_owned()
}

/// What Dashboards sends when the browser comes back with the answer of `provider` to the request `id`.
fn exchange(provider: &Provider, id: Option<&str>) -> Value {
    let time = |minutes| {
        let time = Utc::now() + TimeDelta::minutes(minutes);
        time.to_rfc3339_opts(SecondsFormat::Millis, true)
    };
    let text = provider.sign(&answer(id, (&time(-1), &time(5))));
    json!({"RequestId": id, "SAMLResponse": STANDARD.encode(text), "acsEndpoint": null})
}

async fn send(fixture: &Fixture, path: &str, body: &Value) -> TestResponse {
    let request = fixture.server.post(path).json(body);
    request.add_header(PEER, "192.0.2.1:40000").await
}

/// The token of an answer that counts.
fn token(response: &TestResponse) -> String {
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body.as_object().map(serde_json::Map::len), Some(1));
    let token = body["authorization"].as_str().expect("a token");
    assert!(token.starts_with("bearer "), "{token}");
    token.to_owned()
}

#[rstest]
#[case(EXCHANGE[0])]
#[case(EXCHANGE[1])]
#[tokio::test]
async fn a_user_signs_in_at_the_provider(#[case] path: &str) {
    let provider = Provider::generate();
    let fixture = server(&known(&provider));
    let id = request_id(&fixture.server.get("/_cat/indices").await);
    let answer = send(&fixture, path, &exchange(&provider, Some(&id))).await;
    let token = token(&answer);

    let info = fixture.server.get(INFO).add_header("authorization", token);
    let info: Value = info.await.json();
    assert_eq!(info["user_name"], "ann");
    assert_eq!(info["backend_roles"], json!(["ops", "dev"]));
    let address = info["sso_logout_url"].as_str().expect("an address");
    let expected = "http://idp.example/slo?SAMLRequest=";
    assert!(address.starts_with(expected), "{address}");
}

/// Who starts at the provider brings an answer to no request.
#[tokio::test]
async fn a_user_may_start_at_the_provider() {
    let provider = Provider::generate();
    let fixture = server(&known(&provider));
    token(&send(&fixture, EXCHANGE[0], &exchange(&provider, None)).await);
}

#[tokio::test]
async fn who_has_a_password_needs_no_provider() {
    let provider = Provider::generate();
    let fixture = server(&known(&provider));
    let (name, value) = as_login("admin", PASSWORD);
    let request = fixture.server.get(INFO);
    let info: Value = request.add_header(&name, &value).await.json();
    assert_eq!(
        (&info["user_name"], &info["sso_logout_url"]),
        (&json!("admin"), &json!(null))
    );

    let request = fixture.server.post(EXCHANGE[0]).add_header(&name, &value);
    let answer = request.json(&exchange(&provider, None)).await;
    answer.assert_status_ok();
    answer.assert_json(&json!({"status": "OK", "message": ""}));
}

/// Nobody guesses a signature, and everyone may come from the one address of Dashboards.
#[tokio::test]
async fn wrong_answers_are_refused_and_lock_nobody_out() {
    let (provider, other) = (Provider::generate(), Provider::generate());
    let fixture = server(&known(&provider));
    let wrong = [
        exchange(&other, None),
        json!({"SAMLResponse": "no base64"}),
        json!({"SAMLResponse": ""}),
    ];
    for body in wrong.iter().cycle().take(2 * ALLOWED_TRIES as usize) {
        request_id(&send(&fixture, EXCHANGE[0], body).await);
    }
    let request = fixture.server.get("/").add_header(PEER, "192.0.2.1:40000");
    request_id(&request.add_header("authorization", "Bearer a.b.c").await);
    token(&send(&fixture, EXCHANGE[0], &exchange(&provider, None)).await);
}

/// What is no answer of a provider is a request like any other.
#[rstest]
#[case::another_method(Method::GET, EXCHANGE[0])]
#[case::another_path(Method::POST, "/_plugins/_security/authinfo")]
#[tokio::test]
async fn only_the_exchange_takes_answers(#[case] method: Method, #[case] path: &str) {
    let provider = Provider::generate();
    let fixture = server(&known(&provider));
    let request = fixture.server.method(method, path);
    request_id(&request.json(&exchange(&provider, None)).await);
}

#[tokio::test]
async fn a_domain_before_it_asks_first() {
    let provider = Provider::generate();
    let config = config(&known(&provider), true);
    let fixture = fixture_with(&[("config.yml", config)], |_: AuditConfig| None);
    let answer = send(&fixture, EXCHANGE[0], &exchange(&provider, None)).await;
    answer.assert_status(StatusCode::UNAUTHORIZED);
    answer.assert_text("Unauthorized");
    let (name, value) = as_login("admin", "wrong");
    request_id(&fixture.server.get("/").add_header(name, value).await);
}

/// Until it expires, anyone who has the answer can sign in with it.
#[tokio::test]
async fn audit_logs_do_not_get_the_answer() {
    let provider = Provider::generate();
    let (send_events, mut events) = mpsc::channel(100);
    let audit = |config: AuditConfig| {
        let node = Node {
            id: String::new(),
            name: String::new(),
            host_address: String::new(),
            host_name: String::new(),
            cluster_name: String::new(),
        };
        Some(Auditor::new(config, node, Some(send_events)))
    };
    let fixture = fixture_with(&[("config.yml", config(&known(&provider), false))], audit);
    let mut body = exchange(&provider, None);
    body["RequestId"] = json!("_other");
    request_id(&send(&fixture, EXCHANGE[0], &body).await);
    let event = events.try_recv().expect("an event").event.into_value();
    assert_eq!(event["audit_category"], "FAILED_LOGIN");
    assert_eq!(event.get("audit_request_body"), None, "{event}");
}

/// The metadata at an address is asked for when it is needed, and again when an unknown key signs.
#[tokio::test]
async fn a_new_key_of_the_provider_counts() {
    let metadata = Arc::new(RwLock::new(None::<String>));
    let shown = Arc::clone(&metadata);
    let app = Router::new().route(
        "/meta",
        get(async move || match shown.read().unwrap().clone() {
            Some(text) => (StatusCode::OK, text),
            None => (StatusCode::BAD_GATEWAY, String::new()),
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/meta", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let later = async || {
        tokio::time::pause();
        tokio::time::advance(std::time::Duration::from_secs(5)).await;
        tokio::time::resume();
    };

    let fixture = server(&json!({"entity_id": ISSUER, "metadata_url": url}));
    let refused = fixture.server.get("/").await;
    refused.assert_status(StatusCode::UNAUTHORIZED);
    refused.assert_text("Authentication finally failed");

    let old = Provider::generate();
    *metadata.write().unwrap() = Some(old.metadata());
    later().await;
    token(&send(&fixture, EXCHANGE[0], &exchange(&old, None)).await);

    let new = Provider::generate();
    *metadata.write().unwrap() = Some(new.metadata());
    later().await;
    token(&send(&fixture, EXCHANGE[0], &exchange(&new, None)).await);
    request_id(&send(&fixture, EXCHANGE[0], &exchange(&old, None)).await);
}

#[test]
fn a_missing_authority_stops_the_start() {
    let idp = json!({
        "entity_id": ISSUER,
        "metadata_url": "https://idp.example",
        "pemtrustedcas_filepath": "none.pem",
    });
    let config = config(&idp, false);
    let authc = authc::parse(&config, std::path::Path::new("/none"), &|_| None).expect("domains");
    let refusal = Services::new(&authc).err().expect("refused");
    let why = "config.yml: authc.company: idp: cannot read pemtrustedcas_filepath";
    assert!(refusal.starts_with(why), "{refusal}");
}
