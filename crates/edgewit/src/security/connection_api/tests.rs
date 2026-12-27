//! The answers are those that OpenSearch 3.10.1 gives to the same requests, but for the names of the TLS library.

use axum::http::{Method, StatusCode};
use axum_test::TestResponse;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rcgen::{CertificateParams, DnType, KeyPair};
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    security::tests::{
        PASSWORD, as_login,
        fixture::{CERTIFICATE, Fixture, file, fixture, fixture_with},
        reason,
        restricted::admin,
    },
    tls::renew::tests::identity,
};

const WHO_AM_I: &str = "/_plugins/_security/whoami";
const PROTECTED: &str = "/_plugins/_security/whoamiprotected";
const SSL_INFO: &str = "/_opendistro/_security/sslinfo";
const TENANTS: &str = "/_plugins/_security/tenantinfo";
const API: &str = "/_plugins/_security/api";

/// What a connection has instead of a certificate when the client shows none over TLS.
const NONE: &str = "";

fn certificate(name: &str) -> String {
    let mut params = CertificateParams::default();
    params.distinguished_name = rcgen::DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, name);
    let key = KeyPair::generate().expect("a key");
    STANDARD.encode(params.self_signed(&key).expect("a certificate").der())
}

/// The answer to `user`, over TLS with this `certificate` if there is one.
async fn ask(
    fixture: &Fixture,
    (method, path): (Method, &str),
    user: Option<&str>,
    certificate: Option<&str>,
) -> TestResponse {
    let mut request = fixture.server.method(method, path);
    if let Some(user) = user {
        let (name, value) = as_login(user, PASSWORD);
        request = request.add_header(name, value);
    }
    if let Some(certificate) = certificate {
        request = request.add_header(CERTIFICATE, certificate);
    }
    request.await
}

#[tokio::test]
async fn anybody_may_ask_whose_certificate_it_showed() {
    let fixture = fixture();
    let shown = certificate("ann");
    let ann = json!({"dn": "CN=ann", "is_admin": false, "is_node_certificate_request": false});
    let nobody = json!({"dn": null, "is_admin": false, "is_node_certificate_request": false});

    for method in [Method::GET, Method::POST] {
        let answer = ask(&fixture, (method, WHO_AM_I), None, Some(&shown)).await;
        answer.assert_json(&ann);
    }
    let answer = ask(&fixture, (Method::GET, WHO_AM_I), None, Some(NONE)).await;
    answer.assert_json(&nobody);
    let answer = ask(&fixture, (Method::GET, WHO_AM_I), None, None).await;
    assert_eq!(answer.status_code(), StatusCode::FORBIDDEN);
    assert_eq!(answer.text(), "No security data");
    let answer = ask(&fixture, (Method::PUT, WHO_AM_I), None, None).await;
    assert_eq!(answer.status_code(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(
        reason(&answer),
        "Incorrect HTTP method for uri [/_plugins/_security/whoami] and method [PUT], allowed: [GET, POST]"
    );
}

#[tokio::test]
async fn the_protected_answer_needs_a_permission() {
    let fixture = fixture();
    let refused = ask(
        &fixture,
        (Method::GET, PROTECTED),
        Some("reader"),
        Some(NONE),
    )
    .await;
    assert_eq!(refused.status_code(), StatusCode::FORBIDDEN);
    assert_eq!(
        refused.text(),
        "no permissions for [any of [cluster:admin/opendistro_security/whoamiprotected, security:whoamiprotected]] and User [name=reader, backend_roles=[], requestedTenant=null]"
    );
    let nobody = ask(&fixture, (Method::GET, PROTECTED), None, Some(NONE)).await;
    assert_eq!(nobody.status_code(), StatusCode::UNAUTHORIZED);

    for permission in [
        "security:whoamiprotected",
        "cluster:admin/opendistro_security/whoamiprotected",
    ] {
        let role = json!({"cluster_permissions": [permission]});
        admin(
            &fixture.server,
            "PUT",
            &format!("{API}/roles/logs_reader"),
            &role,
        )
        .await;
        let allowed = ask(
            &fixture,
            (Method::GET, PROTECTED),
            Some("reader"),
            Some(NONE),
        )
        .await;
        assert_eq!(allowed.json::<Value>()["dn"], Value::Null);
    }
    let plain = ask(&fixture, (Method::GET, PROTECTED), Some("reader"), None).await;
    assert_eq!(plain.text(), "No security data");
}

#[tokio::test]
async fn a_connection_is_described() {
    let fixture = fixture();
    let (_dir, own) = identity();
    fixture.certificates.http.set(own).expect("no other");
    let path = format!("{SSL_INFO}?show_dn=true");
    let shown = certificate("ann");

    let answer = ask(&fixture, (Method::GET, &path), Some("reader"), Some(&shown)).await;
    answer.assert_json(&json!({
        "principal": "CN=ann", "peer_certificates": "1", "peer_certificates_list": ["CN=ann"],
        "local_certificates_list": ["CN=node"], "ssl_protocol": "TLSv1.3",
        "ssl_cipher": "TLS_AES_128_GCM_SHA256", "ssl_provider_http": "rustls",
        "ssl_provider_transport_server": "rustls", "ssl_provider_transport_client": "rustls",
    }));
    let plain = ask(&fixture, (Method::GET, &path), Some("reader"), None).await;
    plain.assert_json(&json!({
        "principal": null, "peer_certificates": "0", "peer_certificates_list": null,
        "local_certificates_list": null, "ssl_protocol": null, "ssl_cipher": null,
        "ssl_provider_http": null, "ssl_provider_transport_server": "rustls",
        "ssl_provider_transport_client": "rustls",
    }));
}

#[rstest]
#[case::names_are_left_out(SSL_INFO, StatusCode::OK, "")]
#[case::a_bad_flag(
    "/_opendistro/_security/sslinfo?show_dn=x",
    StatusCode::BAD_REQUEST,
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::only_the_older_path(
    "/_plugins/_security/sslinfo",
    StatusCode::BAD_REQUEST,
    "no handler found for uri [/_plugins/_security/sslinfo] and method [GET]"
)]
#[tokio::test]
async fn a_connection_is_described_on_one_path(
    #[case] path: &str,
    #[case] status: StatusCode,
    #[case] why: &str,
) {
    let answer = ask(&fixture(), (Method::GET, path), Some("reader"), None).await;
    assert_eq!(answer.status_code(), status);
    let body: Value = answer.json();
    assert!(body.get("local_certificates_list").is_none());
    if status == StatusCode::OK {
        assert_eq!(body.as_object().map(serde_json::Map::len), Some(7));
    } else {
        assert_eq!(reason(&answer), why);
    }
}

#[tokio::test]
async fn dashboards_can_ask_which_tenants_have_objects() {
    let users = "
kibanaserver: {hash: HASH, backend_roles: [admin]}
helper: {hash: HASH}
boss: {hash: HASH, backend_roles: [admin]}
";
    let mapping = "
all_access: {backend_roles: [admin]}
kibana_server: {users: [helper]}
";
    let tenants = "
admin_tenant: {}
";
    let files = [
        ("internal_users.yml", file("internalusers", users)),
        ("roles_mapping.yml", file("rolesmapping", mapping)),
        ("tenants.yml", file("tenants", tenants)),
    ];
    let fixture = fixture_with(&files, |_| None);
    let alias = json!({"aliases": {".kibana_-152937574_admintenant": {}}});
    for (index, body) in [(".kibana_1", alias), (".kibana_-1509574745_u", json!({}))] {
        let (name, value) = as_login("kibanaserver", PASSWORD);
        let request = fixture.server.put(&format!("/{index}"));
        let made = request.add_header(name, value).json(&body).await;
        assert_eq!(made.status_code(), StatusCode::OK, "{}", made.text());
    }

    for (method, user) in [(Method::GET, "kibanaserver"), (Method::POST, "helper")] {
        let answer = ask(&fixture, (method, TENANTS), Some(user), None).await;
        answer.assert_json(&json!({
            ".kibana_-1509574745_u": "__private__",
            ".kibana_-152937574_admintenant": "admin_tenant",
        }));
    }
    let refused = ask(&fixture, (Method::GET, TENANTS), Some("boss"), None).await;
    assert_eq!(refused.status_code(), StatusCode::FORBIDDEN);
    assert_eq!(refused.text(), "");
}
