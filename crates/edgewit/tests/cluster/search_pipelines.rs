//! Search pipelines in a cluster (ADR 0228): any node takes one, and every node runs it, whichever shards it has.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, REPLICATED};

#[tokio::test(flavor = "multi_thread")]
async fn every_node_searches_with_a_pipeline_from_any_node() {
    let cluster = Cluster::start().await;
    let (coordinator, follower) = (cluster.node("c1"), cluster.follower().await);
    let call = async |at, method, path: &str, body: &Value| {
        let (status, answer) = cluster
            .call(at, method, path, Some(&body.to_string()))
            .await;
        assert!(status.is_success(), "{path}: {answer}");
        answer
    };
    let logs: Value = serde_json::from_str(REPLICATED).unwrap();
    call(coordinator, Method::PUT, "/logs", &logs).await;
    for n in 0..6 {
        let path = format!("/logs/_doc/{n}?refresh=true");
        call(coordinator, Method::PUT, &path, &json!({"n": n})).await;
    }
    let sorted = json!({"size": 2, "sort": [{"n": "desc"}]});
    let default = json!({"index.search.default_pipeline": "low"});
    call(coordinator, Method::PUT, "/logs/_settings", &default).await;

    for (at, below) in [(follower, 4), (coordinator, 2)] {
        let pipeline = json!({
            "request_processors": [
                {"filter_query": {"query": {"range": {"n": {"lt": below}}}}},
                {"oversample": {"sample_factor": 3}},
            ],
            "response_processors": [{"truncate_hits": {}}],
        });
        call(at, Method::PUT, "/_search/pipeline/low", &pipeline).await;
        for at in 0..cluster.nodes.len() {
            let answer = call(at, Method::POST, "/logs/_search", &sorted).await;
            let hits = answer["hits"]["hits"].as_array().unwrap();
            let shown: Vec<_> = hits.iter().map(|hit| &hit["_source"]["n"]).collect();
            assert_eq!(shown, [below - 1, below - 2], "{at}: {answer}");
            assert_eq!(answer["hits"]["total"]["value"], below, "{at}: {answer}");
            let kept = cluster.get(at, "/_search/pipeline/low").await;
            assert_eq!(kept, json!({"low": pipeline}));
        }
    }

    call(
        follower,
        Method::DELETE,
        "/_search/pipeline/low",
        &json!({}),
    )
    .await;
    for at in 0..cluster.nodes.len() {
        let (status, _) = cluster
            .call(at, Method::GET, "/_search/pipeline/low", None)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{at}");
    }
}
