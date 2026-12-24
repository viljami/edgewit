//! Stored scripts in a cluster (ADR 0220): any node takes one, and the next search on every node uses it.

use http::{Method, StatusCode};
use serde_json::json;

use super::{Cluster, REPLICATED};

#[tokio::test(flavor = "multi_thread")]
async fn every_node_searches_with_a_script_from_any_node() {
    let cluster = Cluster::start().await;
    let (coordinator, follower) = (cluster.node("c1"), cluster.follower().await);
    let call = async |at, method, path: &str, body: &str| {
        let (status, answer) = cluster.call(at, method, path, Some(body)).await;
        assert!(status.is_success(), "{path}: {answer}");
        answer
    };
    call(coordinator, Method::PUT, "/logs", REPLICATED).await;
    for n in 0..6 {
        let path = format!("/logs/_doc/{n}?refresh=true");
        let body = json!({"n": n}).to_string();
        call(coordinator, Method::PUT, &path, &body).await;
    }

    for (at, op, expected) in [(follower, "gte", 4), (coordinator, "lt", 2)] {
        let source = json!({"query": {"range": {"n": {op: "{{n}}"}}}});
        let script = json!({"script": {"lang": "mustache", "source": source}}).to_string();
        call(at, Method::PUT, "/_scripts/from", &script).await;
        for at in 0..cluster.nodes.len() {
            let body = r#"{"id": "from", "params": {"n": 2}}"#;
            let answer = call(at, Method::POST, "/logs/_search/template", body).await;
            assert_eq!(answer["hits"]["total"]["value"], expected, "{at}: {answer}");
            let shown = cluster.get(at, "/_scripts/from").await;
            assert_eq!(shown["script"]["source"], source.to_string());
        }
    }

    call(follower, Method::DELETE, "/_scripts/from", "").await;
    for at in 0..cluster.nodes.len() {
        let (status, _) = cluster.call(at, Method::GET, "/_scripts/from", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{at}");
    }
}
