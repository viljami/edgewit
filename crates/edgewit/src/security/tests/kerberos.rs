//! Users who sign in with a Kerberos ticket. The expected answers are those of OpenSearch 3.10.1 with the same file and the
//! tickets of an MIT Kerberos server.

use axum::http::{StatusCode, header};
use axum_test::TestResponse;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::Utc;
use edgewit_security::{audit::AuditConfig, lockout::ALLOWED_TRIES};
use edgewit_testkit_kerberos::Token;
use serde_json::{Value, json};

use super::{
    as_login, as_user,
    fixture::{Fixture, PEER, file, fixture_with},
    indices,
};

const INFO: &str = "/_plugins/_security/authinfo";

/// A server that asks for a ticket, if `is_asking`, and takes passwords after that.
fn server(is_asking: bool) -> Fixture {
    let config = format!(
        "
config:
  dynamic:
    authc:
      kerberos:
        order: 0
        http_authenticator: {{type: kerberos, challenge: {is_asking}}}
        authentication_backend: {{type: noop}}
      basic: {{order: 1, http_authenticator: {{type: basic, challenge: true}}}}
"
    );
    fixture_with(
        &[("config.yml", file("config", &config))],
        |_: AuditConfig| None,
    )
}

/// The header with a ticket of `user`, sent now.
fn ticket(user: &str) -> String {
    let now = Utc::now().format("%Y%m%d%H%M%SZ").to_string();
    let token = STANDARD.encode(Token::new(user, &now).bytes());
    format!("Negotiate {token}")
}

async fn ask(fixture: &Fixture, path: &str, authorization: &str) -> TestResponse {
    let request = fixture.server.get(path).add_header(PEER, "10.0.0.1:40000");
    request
        .add_header(header::AUTHORIZATION, authorization)
        .await
}

fn assert_asks_for_a_ticket(refused: &TestResponse) {
    refused.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(refused.header(header::WWW_AUTHENTICATE), "Negotiate");
    assert_eq!(
        refused.header(header::CONTENT_TYPE),
        "application/json; charset=UTF-8"
    );
    refused.assert_json(&json!({"error": {"header": {"WWW-Authenticate": "Negotiate"}}}));
}

#[tokio::test]
async fn a_ticket_signs_its_owner_in_once() {
    let fixture = server(false);
    indices(&fixture.server).await;
    let first = ticket("reader");
    let info: Value = ask(&fixture, INFO, &first).await.json();
    assert_eq!(info["user_name"], "reader");
    assert_eq!(info["backend_roles"], json!([]));
    assert_eq!(info["roles"], json!(["logs_reader"]));
    let again = ask(&fixture, INFO, &first).await;
    again.assert_status(StatusCode::UNAUTHORIZED);
    let refused = ask(&fixture, "/secret/_search", &ticket("reader")).await;
    refused.assert_status(StatusCode::FORBIDDEN);
}

/// Refused tickets do not count as failed logins: nobody can guess one, and a clock that is wrong is no attack.
#[tokio::test]
async fn a_request_without_a_good_ticket_is_asked_for_one() {
    let fixture = server(true);
    assert_asks_for_a_ticket(&fixture.server.get(INFO).await);
    let (_, password) = as_user("admin");
    let password = password.to_str().expect("text");
    assert_asks_for_a_ticket(&ask(&fixture, INFO, password).await);
    for _ in 0..=ALLOWED_TRIES {
        for refused in ["Negotiate Zm9v", "negotiate !!"] {
            assert_asks_for_a_ticket(&ask(&fixture, INFO, refused).await);
        }
        let reserved = ask(&fixture, INFO, &ticket("token:x")).await;
        assert_asks_for_a_ticket(&reserved);
    }
    ask(&fixture, INFO, &ticket("reader"))
        .await
        .assert_status_ok();
}

#[tokio::test]
async fn passwords_work_next_to_tickets() {
    let fixture = server(false);
    let refused = fixture.server.get(INFO).await;
    assert_eq!(
        refused.header(header::WWW_AUTHENTICATE),
        r#"Basic realm="OpenSearch Security""#
    );
    let (_, password) = as_user("admin");
    let password = password.to_str().expect("text");
    ask(&fixture, INFO, password).await.assert_status_ok();
    ask(&fixture, INFO, &ticket("reader"))
        .await
        .assert_status_ok();
    let (_, wrong) = as_login("admin", "wrong");
    let wrong = ask(&fixture, INFO, wrong.to_str().expect("text")).await;
    wrong.assert_status(StatusCode::UNAUTHORIZED);
}
