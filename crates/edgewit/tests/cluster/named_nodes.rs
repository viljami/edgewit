//! Which nodes are answered (ADR 0474): a certificate of the authority is not enough where `security.nodes_dn` names the
//! nodes, and what `api/nodesdn` adds on one node counts on every node.

use std::{sync::Mutex, time::Instant};

use edgewit::{config::cluster::TransportTls, tls::transport};
use edgewit_cluster::client::Client;
use http::{HeaderMap, Method, StatusCode};

use super::{
    Cluster, REPLICATED, SETTLE,
    shared_security::{login, through_the_api},
    tls::named,
};

/// The status with which the node `at` answers the holder of the certificate of `caller`.
async fn hello(cluster: &Cluster, at: usize, caller: &Client) -> StatusCode {
    let answer = caller
        .send(
            &format!("127.0.0.1:{}", cluster.nodes[at].transport),
            Method::POST,
            "/_cluster_internal/hello",
            &HeaderMap::new(),
            "{}".into(),
            std::time::Duration::from_secs(5),
        )
        .await;
    answer.expect("an answer").status
}

async fn until_all_answer(cluster: &Cluster, caller: &Client, is_known: bool) {
    let started = Instant::now();
    for at in 0..cluster.nodes.len() {
        while (hello(cluster, at, caller).await != StatusCode::FORBIDDEN) != is_known {
            assert!(started.elapsed() < SETTLE, "node {at}: known {is_known}");
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_named_nodes_are_answered() {
    let stranger = Mutex::new(Vec::new());
    let settings = |dir: &std::path::Path| {
        let mut env = through_the_api(dir);
        let mut files = named(dir, &["node", "stranger"]);
        *stranger.lock().unwrap() = files.remove(1);
        env.append(&mut files[0]);
        for (name, value) in [
            ("NODES_DN", "CN=other; cn=NODE,O=Ship"),
            ("NODES_DN_DYNAMIC_CONFIG_ENABLED", "true"),
        ] {
            env.push((format!("EDGEWIT_SECURITY__{name}"), value.to_owned()));
        }
        env
    };
    let admin = Some(login("admin", "test-password"));
    let cluster = Cluster::start_as(settings, admin).await;
    cluster.logs(REPLICATED).await;
    let files = stranger.into_inner().unwrap();
    let file = |at: usize| Some(files[at].1.clone().into());
    let tls = TransportTls {
        cert_file: file(0),
        key_file: file(1),
        ca_file: file(2),
    };
    let tls = transport::from_config(&tls).unwrap().unwrap();
    let caller = Client::with_tls(None, Some(tls.client));
    until_all_answer(&cluster, &caller, false).await;

    let path = "/_plugins/_security/api/nodesdn/others";
    let body = r#"{"nodes_dn": ["CN=stranger,*"]}"#;
    let (status, answer) = cluster.call(1, Method::PUT, path, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    until_all_answer(&cluster, &caller, true).await;
    // On the connections it has.
    let (status, answer) = cluster.call(2, Method::DELETE, path, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    until_all_answer(&cluster, &caller, false).await;
    assert_eq!(cluster.get(0, "/logs/_count").await["count"], 10);
}
