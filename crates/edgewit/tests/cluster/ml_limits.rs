//! How often models are called in a cluster (ADR 0373): the nodes share each limit, and know who asks.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const MODEL: &str = "/_plugins/_ml/models/m";

/// What a node says to the user who streams from the model.
async fn streamed(cluster: &Cluster, at: usize) -> String {
    let asked = r#"{"parameters": {}}"#;
    let path = format!("{MODEL}/_predict/stream");
    let (status, answer) = cluster.call(at, Method::POST, &path, Some(asked)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer.as_str().expect("events").to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_nodes_share_the_limits() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    let nodes = cluster.nodes.len();
    let settings = json!({"persistent": {
        "plugins.ml_commons.trusted_connector_endpoints_regex": ["http://127\\.0\\.0\\.1:1/.*"],
        "plugins.ml_commons.connector.private_ip_enabled": true,
        "plugins.ml_commons.stream_enabled": true,
    }});
    let model = json!({"name": "m", "model_id": "m", "function_name": "remote", "connector": {
        "name": "c", "version": "1", "protocol": "http", "credential": {"key": "test-token"},
        "parameters": {"_llm_interface": "openai/v1/chat/completions"},
        "actions": [{"action_type": "predict", "method": "POST", "url": "http://127.0.0.1:1/",
            "request_body": "{}"}],
    }});
    let limit = json!({"limit": nodes, "unit": "DAYS"});
    for (method, path, body) in [
        (Method::PUT, "/_cluster/settings", settings),
        (Method::POST, "/_plugins/_ml/models/_register", model),
        (
            Method::POST,
            "/_plugins/_ml/controllers/m",
            json!({"user_rate_limiter": {"kirk": limit}}),
        ),
    ] {
        let body = body.to_string();
        let (status, answer) = cluster.call(follower, method, path, Some(&body)).await;
        assert_eq!(status, StatusCode::OK, "{path}: {answer}");
    }
    for at in 0..nodes {
        cluster
            .wait(at, MODEL, |model| model["is_controller_enabled"] == true)
            .await;
    }
    cluster.auth = Some(secured::login("kirk"));
    for at in 0..nodes {
        // Each node has one request to give. Nobody answers it.
        let first = streamed(&cluster, at).await;
        assert!(first.contains("Connect to 127.0.0.1:1 failed"), "{first}");
        let second = streamed(&cluster, at).await;
        assert!(second.contains("throttled at user level"), "{second}");
    }
    cluster.auth = Some(secured::login("admin"));
    let predict = format!("{MODEL}/_predict");
    let call = async |at| cluster.call(at, Method::POST, &predict, Some("{}")).await;
    for at in 0..nodes {
        let (status, _) = call(at).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    }
    let change = json!({"rate_limiter": limit}).to_string();
    let (status, answer) = cluster
        .call(follower, Method::PUT, MODEL, Some(&change))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    for at in 0..nodes {
        cluster
            .wait(at, MODEL, |model| model.get("rate_limiter").is_some())
            .await;
        assert_eq!(call(at).await.0, StatusCode::INTERNAL_SERVER_ERROR);
        let (status, answer) = call(at).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        let reason: &Value = &answer["error"]["reason"];
        assert_eq!(reason, "Request is throttled at model level.");
    }
}
