//! Connectors and models in a cluster (ADR 0340): any node takes a change, and every node knows and calls the model.

use http::{Method, StatusCode};
use serde_json::json;

use super::Cluster;

#[tokio::test(flavor = "multi_thread")]
async fn a_model_registered_on_one_node_is_called_on_all() {
    let cluster = Cluster::start().await;
    let follower = cluster.follower().await;
    let settings = json!({"persistent": {
        "plugins.ml_commons.trusted_connector_endpoints_regex": ["http://127\\.0\\.0\\.1:1/.*"],
        "plugins.ml_commons.connector.private_ip_enabled": true,
    }})
    .to_string();
    let (status, answer) = cluster
        .call(follower, Method::PUT, "/_cluster/settings", Some(&settings))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let model = json!({"name": "m", "model_id": "m", "function_name": "remote", "connector": {
        "name": "c", "version": "1", "protocol": "http", "credential": {"key": "test-token"},
        "actions": [{"action_type": "predict", "method": "POST", "url": "http://127.0.0.1:1/",
            "request_body": "{}"}],
    }})
    .to_string();
    let path = "/_plugins/_ml/models/_register";
    let (status, answer) = cluster
        .call(follower, Method::POST, path, Some(&model))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let one = "/_plugins/_ml/models/m";
    for at in 0..cluster.nodes.len() {
        cluster.wait(at, one, |found| found["name"] == "m").await;
        let predict = format!("{one}/_predict");
        let (status, answer) = cluster.call(at, Method::POST, &predict, Some("{}")).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{answer}");
        assert!(
            answer.to_string().contains("Connect to 127.0.0.1:1 failed"),
            "{answer}"
        );
    }
    let (status, _) = cluster.call(follower, Method::DELETE, one, None).await;
    assert_eq!(status, StatusCode::OK);
}
