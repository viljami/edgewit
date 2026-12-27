//! The answers are those that OpenSearch 3.10.1 gives with `plugins.security.restapi.admin.enabled`.

use axum::http::{Method, StatusCode};
use axum_test::TestResponse;
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{
    security::tests::{
        PASSWORD, as_login,
        fixture::{Fixture, file, fixture, fixture_with},
        reason,
    },
    tls::renew::tests::{identity, renewed},
};

const API: &str = "/_plugins/_security/api";

/// A server with a certificate for its API, whose `reader` may see it and read it again.
fn certified() -> (TempDir, Fixture) {
    let roles = "
logs_reader:
  cluster_permissions: ['restapi:admin/ssl/certs/*']
logs_writer:
  cluster_permissions: [cluster_composite_ops]
";
    let fixture = fixture_with(&[("roles.yml", file("roles", roles))], |_| None);
    let (dir, identity) = identity();
    fixture.certificates.http.set(identity).expect("no other");
    (dir, fixture)
}

async fn ask(fixture: &Fixture, user: &str, method: Method, path: &str) -> TestResponse {
    let (name, value) = as_login(user, PASSWORD);
    let request = fixture.server.method(method, path);
    request.add_header(name, value).await
}

#[tokio::test]
async fn a_certificate_is_shown_and_read_again() {
    let (dir, fixture) = certified();
    let certs = format!("{API}/ssl/certs");
    let reload = format!("{API}/ssl/http/reloadcerts");
    let shown = |year: i32| {
        json!({
            "http_certificates_list": [{
                "issuer_dn": "CN=test-ca", "subject_dn": "CN=node", "san": "[[2, localhost]]",
                "not_before": "2026-01-01T00:00:00Z", "not_after": format!("{year}-01-01T00:00:00Z"),
            }],
            "transport_certificates_list": [],
        })
    };
    ask(&fixture, "reader", Method::GET, &certs)
        .await
        .assert_json(&shown(2027));

    renewed(dir.path(), 2099);
    let answer = ask(&fixture, "reader", Method::PUT, &reload).await;
    answer.assert_json(&json!({"message": "updated http certs"}));
    ask(&fixture, "reader", Method::GET, &certs)
        .await
        .assert_json(&shown(2099));

    renewed(dir.path(), 2020);
    let refused = ask(&fixture, "reader", Method::PUT, &reload).await;
    assert_eq!(refused.status_code(), StatusCode::BAD_REQUEST);
    refused.assert_json(
        &json!({"status": "BAD_REQUEST", "message": "NotAfter: 2020-01-01T00:00:00Z"}),
    );
    ask(&fixture, "reader", Method::GET, &certs)
        .await
        .assert_json(&shown(2099));
}

#[rstest]
#[case::every("/_plugins/_security/api/certificates", 1)]
#[case::an_older_path("/_opendistro/_security/api/certificates/_local?cert_type=http", 1)]
#[case::another_node("/_plugins/_security/api/certificates/x", 0)]
#[tokio::test]
async fn the_certificates_of_nodes_are_listed(#[case] path: &str, #[case] nodes: u64) {
    let (_dir, fixture) = certified();
    let answer: Value = ask(&fixture, "reader", Method::GET, path).await.json();
    assert_eq!(answer["_nodes"]["total"], nodes, "{answer}");
}

#[rstest]
#[case::listing(Method::GET, "certificates")]
#[case::showing(Method::GET, "ssl/certs")]
#[case::reading(Method::PUT, "ssl/http/reloadcerts")]
#[tokio::test]
async fn certificates_need_a_permission_of_their_own(#[case] method: Method, #[case] path: &str) {
    let (_dir, fixture) = certified();
    let path = format!("{API}/{path}");
    for (user, why) in [
        ("admin", "Access denied"),
        (
            "writer",
            "No permission to access REST API: User writer with Security roles [logs_writer] does not have any role privileged for admin access",
        ),
    ] {
        let refused = ask(&fixture, user, method.clone(), &path).await;
        assert_eq!(refused.status_code(), StatusCode::FORBIDDEN);
        refused.assert_json(&json!({"status": "FORBIDDEN", "message": why}));
    }
}

#[rstest]
#[case::no_transport("transport", 400, "BAD_REQUEST", "SSL for transport is disabled")]
#[case::another(
    "x",
    403,
    "FORBIDDEN",
    "invalid uri path, please use /_plugins/_security/api/ssl/http/reloadcerts or /_plugins/_security/api/ssl/transport/reloadcerts"
)]
#[tokio::test]
async fn only_certificates_in_use_are_read_again(
    #[case] which: &str,
    #[case] status: u16,
    #[case] name: &str,
    #[case] why: &str,
) {
    let (_dir, fixture) = certified();
    let path = format!("{API}/ssl/{which}/reloadcerts");
    let refused = ask(&fixture, "reader", Method::PUT, &path).await;
    assert_eq!(refused.status_code().as_u16(), status);
    refused.assert_json(&json!({"status": name, "message": why}));
}

#[rstest]
#[case::listing(Method::POST, "certificates", "method [POST], allowed: [GET]")]
#[case::reading(Method::GET, "ssl/http/reloadcerts", "method [GET], allowed: [PUT]")]
#[case::nothing(Method::GET, "ssl/x", "method [GET]")]
#[tokio::test]
async fn other_requests_are_refused(#[case] method: Method, #[case] path: &str, #[case] end: &str) {
    let refused = ask(&fixture(), "admin", method, &format!("{API}/{path}")).await;
    let why = reason(&refused);
    assert!(why.contains(&format!("uri [{API}/{path}]")), "{why}");
    assert!(why.ends_with(end), "{why}");
}
