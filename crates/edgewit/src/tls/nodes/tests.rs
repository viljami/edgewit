use axum::{Router, middleware, routing::get};
use axum_test::TestServer;
use edgewit_security::nodes_dn::Entry;
use rcgen::{CertificateParams, DnType, KeyPair};
use rstest::rstest;
use serde_json::json;

use super::*;

/// The certificate of `CN=<name>`, as the connection has it.
fn certificate(name: &str) -> Arc<Certificate> {
    let mut params = CertificateParams::new(Vec::new()).unwrap();
    params.distinguished_name = rcgen::DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, name);
    let signed = params.self_signed(&KeyPair::generate().unwrap()).unwrap();
    Arc::new(Certificate::new(&[signed.der()]).unwrap())
}

fn nodes(fixed: &[&str], is_changeable: bool) -> Nodes {
    let security = Security {
        nodes_dn: fixed.iter().map(|&name| name.to_owned()).collect(),
        nodes_dn_dynamic_config_enabled: is_changeable,
        ..Security::default()
    };
    Nodes::new(&security, NodesDn::new())
}

fn entries(names: &[&str]) -> NodesDn {
    let nodes_dn = names.iter().map(|&name| name.to_owned()).collect();
    [("other".to_owned(), Entry { nodes_dn })].into()
}

/// The status and body of the answer to a node that shows `shown`.
async fn answer(nodes: Nodes, shown: Option<Arc<Certificate>>) -> (u16, String) {
    let checked = middleware::from_fn_with_state(Arc::new(nodes), check);
    let mut app = Router::new().route("/", get(async || "in")).layer(checked);
    if let Some(shown) = shown {
        app = app.layer(Extension(shown));
    }
    let answer = TestServer::new(app).get("/").await;
    (answer.status_code().as_u16(), answer.text())
}

#[rstest]
#[case::any_of_the_authority(&[], false, Some("x"), None)]
#[case::without_tls(&[], false, None, None)]
#[case::named(&["CN=a", "CN=x"], false, Some("x"), None)]
#[case::not_named(&["CN=a"], false, Some("x"), Some("CN=x"))]
#[case::nothing_shown(&["CN=a"], false, None, Some(""))]
#[case::nobody_named(&[], true, Some("x"), Some("CN=x"))]
#[tokio::test]
async fn only_named_nodes_are_answered(
    #[case] fixed: &[&str],
    #[case] is_changeable: bool,
    #[case] shown: Option<&str>,
    #[case] refused: Option<&str>,
) {
    let (status, body) = answer(nodes(fixed, is_changeable), shown.map(certificate)).await;
    let Some(name) = refused else {
        return assert_eq!((status, body.as_str()), (200, "in"));
    };
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    let why = format!("the certificate of [{name}] is not of a node in security.nodes_dn");
    assert_eq!(status, 403);
    assert_eq!(body["error"]["type"], "security_exception");
    assert_eq!(body["error"]["reason"], json!(why));
}

#[test]
fn changed_entries_count_with_those_of_the_configuration() {
    let nodes = nodes(&["CN=a"], true);
    let is_refused = |name| nodes.refusal(Some(&certificate(name))).is_some();
    assert!(!is_refused("a") && is_refused("b"));
    assert_eq!(nodes.refused.lock().unwrap().len(), 1);
    nodes.replace(entries(&["CN=b"]));
    assert!(!is_refused("a") && !is_refused("b"));
    // What was refused before may be logged again.
    assert_eq!(nodes.refused.lock().unwrap().len(), 0);
    assert_eq!(*nodes.entries(), entries(&["CN=b"]));
    nodes.replace(NodesDn::new());
    assert!(!is_refused("a") && is_refused("b"));
}

#[test]
fn only_so_many_refused_names_are_remembered() {
    let nodes = nodes(&["CN=a"], false);
    let mut shown = Certificate::clone(&certificate("x"));
    for number in 0..REMEMBERED + 5 {
        shown.principal = format!("CN={number}");
        assert!(nodes.refusal(Some(&shown)).is_some());
    }
    assert_eq!(nodes.refused.lock().unwrap().len(), REMEMBERED);
}

#[rstest]
#[case::any(&[], false, None)]
#[case::named(&["CN=*"], false, None)]
#[case::other(&["CN=b"], false, Some("CN=a"))]
#[case::only_the_api(&[], true, Some("CN=a"))]
fn a_node_must_name_itself(
    #[case] fixed: &[&str],
    #[case] is_changeable: bool,
    #[case] refused: Option<&str>,
) {
    let dir = tempfile::tempdir().unwrap();
    let key = KeyPair::generate().unwrap();
    let mut params = CertificateParams::new(Vec::new()).unwrap();
    params.distinguished_name = rcgen::DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, "a");
    let (cert_file, key_file) = (dir.path().join("a.pem"), dir.path().join("a-key.pem"));
    std::fs::write(&cert_file, params.self_signed(&key).unwrap().pem()).unwrap();
    std::fs::write(&key_file, key.serialize_pem()).unwrap();
    let identity = Identity::read("transport.tls", &cert_file, &key_file, Vec::new()).unwrap();
    let expected = refused.map_or(Ok(()), |own| {
        Err(format!(
            "security.nodes_dn does not name this node, whose certificate is for [{own}]"
        ))
    });
    assert_eq!(nodes(fixed, is_changeable).check_own(&identity), expected);
}
