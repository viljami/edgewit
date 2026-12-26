//! Users whom a client certificate signs in. The expected answers are those of OpenSearch 3.10.1 with the same file.

use axum::http::StatusCode;
use axum_test::TestResponse;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_security::audit::AuditConfig;
use rcgen::{CertificateParams, DnType, KeyPair};
use serde_json::{Value, json};

use super::{
    as_user,
    fixture::{CERTIFICATE, Fixture, file, fixture_with},
    indices,
};

const INFO: &str = "/_plugins/_security/authinfo";

fn server() -> Fixture {
    let config = "
config:
  dynamic:
    authc:
      cert:
        order: 0
        http_authenticator:
          type: clientcert
          challenge: false
          config: {username_attribute: cn, roles_attribute: ou, skip_users: ['CN=skipped,*']}
        authentication_backend: {type: noop}
      basic: {order: 1, http_authenticator: {type: basic, challenge: true}}
";
    fixture_with(
        &[("config.yml", file("config", config))],
        |_: AuditConfig| None,
    )
}

/// The certificate of the user `name` in the unit `unit`.
fn certificate(name: &str, unit: &str) -> String {
    let mut params = CertificateParams::default();
    let mut subject = rcgen::DistinguishedName::new();
    subject.push(DnType::OrganizationalUnitName, unit);
    subject.push(DnType::CommonName, name);
    params.distinguished_name = subject;
    let key = KeyPair::generate().expect("a key");
    STANDARD.encode(params.self_signed(&key).expect("a certificate").der())
}

/// The answer of `path` to the client with this `certificate`, and the password of the internal user `user`, if any.
async fn ask(fixture: &Fixture, path: &str, certificate: &str, user: Option<&str>) -> TestResponse {
    let mut request = fixture
        .server
        .get(path)
        .add_header(CERTIFICATE, certificate);
    if let Some((name, value)) = user.map(as_user) {
        request = request.add_header(name, value);
    }
    request.await
}

#[tokio::test]
async fn a_certificate_signs_its_owner_in() {
    let fixture = server();
    indices(&fixture.server).await;
    let reader = certificate("reader", "dev");
    // The domain of the certificate comes first, so the password is not even read.
    for user in [None, Some("admin")] {
        let info: Value = ask(&fixture, INFO, &reader, user).await.json();
        assert_eq!(info["user_name"], "reader");
        assert_eq!(info["backend_roles"], json!(["dev"]));
        assert_eq!(info["roles"], json!(["logs_reader"]));
        assert_eq!(info["principal"], "CN=reader,OU=dev");
        assert_eq!(info["peer_certificates"], "1");
    }
    let refused = ask(&fixture, "/secret/_search", &reader, None).await;
    refused.assert_status(StatusCode::FORBIDDEN);
    let admin = certificate("ann", "admin");
    let allowed = ask(&fixture, "/secret/_search", &admin, None).await;
    allowed.assert_status_ok();
}

#[tokio::test]
async fn others_are_asked_for_a_password() {
    let fixture = server();
    let skipped = certificate("skipped", "admin");
    let refused = ask(&fixture, INFO, &skipped, None).await;
    refused.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(
        refused.header("www-authenticate"),
        r#"Basic realm="OpenSearch Security""#
    );
    let info: Value = ask(&fixture, INFO, &skipped, Some("admin")).await.json();
    assert_eq!(info["user_name"], "admin");
    assert_eq!(info["principal"], "CN=skipped,OU=admin");

    let (name, value) = as_user("admin");
    let info = fixture.server.get(INFO).add_header(name, value).await;
    let info: Value = info.json();
    assert_eq!(info["principal"], Value::Null);
    assert_eq!(info["peer_certificates"], "0");
}

/// OpenSearch takes such a name from a certificate, although not from a proxy or a token.
#[tokio::test]
async fn a_reserved_name_ends_the_search() {
    let fixture = server();
    let token = certificate("token:x", "admin");
    let refused = ask(&fixture, INFO, &token, Some("admin")).await;
    refused.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(refused.text(), "Authentication finally failed");
}
