//! Transport TLS: nodes that share a certificate authority form a cluster over mutual TLS, and the transport turns
//! away plain HTTP.

use std::path::Path;

use edgewit_cluster::client::Client;
use http::{HeaderMap, Method};
use rcgen::{BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair};

use super::{Cluster, LOGS};

/// A test authority and one certificate for every node (all on 127.0.0.1), as `transport.tls.*` variables.
pub(super) fn certificates(dir: &Path) -> Vec<(String, String)> {
    let ca_key = KeyPair::generate().unwrap();
    let mut ca = CertificateParams::new(Vec::new()).unwrap();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_cert = ca.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca, ca_key);
    let node_key = KeyPair::generate().unwrap();
    let mut node = CertificateParams::new(vec!["127.0.0.1".to_owned()]).unwrap();
    node.extended_key_usages = vec![
        ExtendedKeyUsagePurpose::ServerAuth,
        ExtendedKeyUsagePurpose::ClientAuth,
    ];
    let node_cert = node.signed_by(&node_key, &issuer).unwrap();
    let files = [
        ("CERT_FILE", "node.pem", node_cert.pem()),
        ("KEY_FILE", "node-key.pem", node_key.serialize_pem()),
        ("CA_FILE", "ca.pem", ca_cert.pem()),
    ];
    files
        .into_iter()
        .map(|(setting, file, pem)| {
            let path = dir.join(file);
            std::fs::write(&path, pem).unwrap();
            (
                format!("EDGEWIT_TRANSPORT__TLS__{setting}"),
                path.display().to_string(),
            )
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn nodes_talk_over_mutual_tls() {
    let cluster = Cluster::start_with(certificates).await;
    let coordinator = cluster.logs(LOGS).await;
    for at in 0..cluster.nodes.len() {
        assert_eq!(cluster.get(at, "/logs/_count").await["count"], 10);
    }
    let plain = Client::new(None)
        .send(
            &format!("127.0.0.1:{}", cluster.nodes[coordinator].transport),
            Method::POST,
            "/_cluster_internal/hello",
            &HeaderMap::new(),
            String::new().into(),
            std::time::Duration::from_secs(5),
        )
        .await;
    assert!(plain.is_err(), "{plain:?}");
}
