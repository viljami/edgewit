use std::sync::Arc;

use axum::response::Response;
use http_body_util::BodyExt;
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::answer;
use crate::{node::Node, tls::renew::tests::identity};

/// A node with a certificate for its API, but none for the transport.
fn node() -> (TempDir, Node) {
    let (dir, identity) = identity();
    let node = Node {
        name: "n1".to_owned(),
        certificates: Some(Arc::default()),
        ..Node::default()
    };
    let own = node.certificates.as_ref().unwrap();
    own.http.set(identity).unwrap();
    (dir, node)
}

async fn ask(node: &Node, nodes: &str, query: &[(&str, &str)]) -> Value {
    let query: Vec<(String, String)> = query
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    let uri = "/_plugins/_security/api/certificates".parse().unwrap();
    let answer: Response = answer(node, nodes, &uri, &query).unwrap_or_else(|refused| refused);
    let body = answer.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn a_node_shows_its_authorities_and_its_certificate() {
    let (_dir, node) = node();
    let mut answer = ask(&node, "_all", &[]).await;

    let shown = answer["nodes"]["edgewit"].take();
    assert_eq!(shown["name"], "n1");
    assert_eq!(shown["certificates"]["transport"], json!([]));
    assert_eq!(shown["certificates"]["transport_client"], json!([]));
    let mut own = shown["certificates"]["http"][1].clone();
    assert!(own["serial_number"].take().is_string());
    assert_eq!(
        own,
        json!({
            "format": "pem", "alias": null, "subject_dn": "CN=node", "san": "[[2, localhost]]",
            "serial_number": null, "issuer_dn": "CN=test-ca", "has_private_key": true,
            "not_after": "2027-01-01T00:00:00Z", "not_before": "2026-01-01T00:00:00Z",
        })
    );
    let authority = &shown["certificates"]["http"][0];
    assert_eq!(authority["subject_dn"], "CN=test-ca");
    assert_eq!(authority["has_private_key"], false);
}

#[rstest]
#[case::one("transport_client", &["transport_client"])]
#[case::http("http", &["http"])]
#[case::every("all", &["http", "transport", "transport_client"])]
#[case::nothing("", &["http", "transport", "transport_client"])]
#[tokio::test]
async fn a_kind_can_be_asked_for(#[case] kind: &str, #[case] expected: &[&str]) {
    let (_dir, node) = node();
    let answer = ask(&node, "_all", &[("cert_type", kind)]).await;
    let shown = answer["nodes"]["edgewit"]["certificates"].as_object();
    assert_eq!(shown.unwrap().keys().collect::<Vec<_>>(), expected);
}

#[tokio::test]
async fn other_nodes_are_left_out() {
    let (_dir, node) = node();
    let answer = ask(&node, "n2", &[]).await;
    assert_eq!(answer["nodes"], json!({}));
}

#[rstest]
#[case::a_kind(
    "cert_type",
    "wrong certificate type x. Please use one of [http, transport, transport_client]"
)]
#[case::a_parameter(
    "y",
    "request [/_plugins/_security/api/certificates] contains unrecognized parameter: [y]"
)]
#[case::a_time(
    "timeout",
    "failed to parse setting [CertificatesInfoNodesRequest.timeout] with value [x] as a time value: unit is missing or unrecognized"
)]
#[tokio::test]
async fn a_bad_parameter_is_refused(#[case] name: &str, #[case] reason: &str) {
    let (_dir, node) = node();
    let answer = ask(&node, "_all", &[(name, "x")]).await;
    assert_eq!(answer["error"]["reason"], reason);
}

#[tokio::test]
async fn without_security_there_is_no_such_endpoint() {
    let answer = ask(&Node::default(), "_all", &[]).await;
    assert_eq!(
        answer["error"]["reason"],
        "no handler found for uri [/_plugins/_security/api/certificates] and method [GET]"
    );
}
