//! `hybrid` over shards on several nodes (ADR 0296): each shard gives the best hits of every query, and the node that was
//! asked makes their scores comparable and joins them.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

/// What OpenSearch answers, which the compat tests ask it again.
const LIST: &str = include_str!("../../../edgewit-core/src/search/tests/hybrid.json");

#[tokio::test(flavor = "multi_thread")]
async fn every_node_joins_the_scores_of_all_shards() {
    let cluster = Cluster::start().await;
    let list: Value = serde_json::from_str(LIST).unwrap();
    let settings = json!({"number_of_shards": 3, "number_of_replicas": 0});
    let index = json!({"settings": settings, "mappings": list["mappings"]}).to_string();
    let documents = list["documents"].as_array().unwrap().iter().enumerate();
    let lines =
        documents.map(|(id, document)| format!("{{\"index\":{{\"_id\":\"{id}\"}}}}\n{document}\n"));
    let lines: String = lines.collect();
    for (method, path, body) in [
        (Method::PUT, "/hybrid", &index),
        (Method::POST, "/hybrid/_bulk?refresh=true", &lines),
    ] {
        let (status, answer) = cluster.call(0, method, path, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }

    let answers = list["answers"].as_array().unwrap().iter();
    for (n, case) in answers.filter(|case| case[0] == 3).enumerate() {
        let (body, expected) = (case[1].to_string(), &case[2]);
        let at = n % cluster.nodes.len();
        let (status, answer) = cluster
            .call(at, Method::POST, "/hybrid/_search", Some(&body))
            .await;
        assert_eq!(status, StatusCode::OK, "{at} {body}: {answer}");
        let scores = |hits: &Value, at: &str| -> Vec<Value> {
            let hits = hits.as_array().unwrap().iter();
            hits.map(|hit| hit.pointer(at).unwrap().clone()).collect()
        };
        let found = scores(&answer["hits"]["hits"], "/_score");
        assert_eq!(
            found,
            scores(&expected["hits"], "/1"),
            "{at} {body}: {answer}"
        );
        for part in ["total", "max_score"] {
            assert_eq!(
                answer["hits"][part], expected[part],
                "{at} {body}: {answer}"
            );
        }
    }

    // What only the whole search can refuse.
    let query = json!({"hybrid": {"queries": [{"match": {"t": "fox"}}], "pagination_depth": 5}});
    let body = json!({"query": query, "from": 50}).to_string();
    for at in 0..cluster.nodes.len() {
        let (status, answer) = cluster
            .call(at, Method::POST, "/hybrid/_search", Some(&body))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{at}: {answer}");
        let error = json!({
            "type": "search_phase_execution_exception",
            "reason": "The phase has failed",
            "phase": "query",
            "grouped": true,
            "failed_shards": [],
            "root_cause": [],
            "caused_by": {
                "type": "illegal_argument_exception",
                "reason": "Reached end of search result, increase pagination_depth value to see more results",
            },
        });
        assert_eq!(answer, json!({"error": error, "status": 400}), "{at}");
    }
}
