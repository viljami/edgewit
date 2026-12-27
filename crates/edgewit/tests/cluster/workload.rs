//! Workload groups in a cluster (ADR 0410): every node has them, counts its parts of their searches, and shares a limit
//! with the others.

use std::time::Duration;

use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use serde_json::{Value, json};

use super::{Cluster, LOGS, slow};

async fn put(cluster: &Cluster, at: usize, path: &str, body: Value) -> Value {
    let (status, answer) = cluster
        .call(at, Method::PUT, path, Some(&body.to_string()))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer
}

/// A cluster that has the group `g` with `fields`: its id.
async fn grouped(fields: Value) -> (Cluster, String) {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    let enabled = json!({"persistent": {"wlm.workload_group.mode": "enabled"}});
    put(&cluster, at, "/_cluster/settings", enabled).await;
    let mut body =
        json!({"name": "g", "resiliency_mode": "enforced", "resource_limits": {"cpu": 1}});
    for (key, value) in fields.as_object().expect("an object") {
        body[key] = value.clone();
    }
    let made = put(&cluster, at, "/_wlm/workload_group", body).await;
    let id = made["_id"].as_str().expect("an id").to_owned();
    // Each node has it soon.
    for at in 0..4 {
        let path = "/_wlm/workload_group/g";
        cluster
            .wait(at, path, |shown| shown["workload_groups"][0]["_id"] == *id)
            .await;
    }
    (cluster, id)
}

/// The answer of a search of `index` in the group `id` on node `at`.
async fn search(
    cluster: &Cluster,
    at: usize,
    (index, body): (&str, &str),
    id: &str,
) -> (StatusCode, Value) {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert("workloadgroupid", HeaderValue::from_str(id).expect("an id"));
    let reply = cluster
        .client
        .send(
            &cluster.nodes[at].http.to_string(),
            Method::POST,
            &format!("/{index}/_search"),
            &headers,
            body.to_owned().into(),
            Duration::from_secs(60),
        )
        .await
        .expect("an answer");
    let body = serde_json::from_slice(&reply.body).expect("JSON");
    (reply.status, body)
}

/// The completed searches of the group `id`, by the name of the node, in order.
async fn completions(cluster: &Cluster, at: usize, id: &str) -> Vec<(String, u64)> {
    let stats = cluster.get(at, &format!("/_wlm/stats/{id}")).await;
    let all = json!({"total": 4, "successful": 4, "failed": 0});
    assert_eq!(stats["_nodes"], all);
    let nodes = cluster.get(at, "/_nodes").await;
    let nodes = nodes["nodes"].as_object().expect("nodes").iter();
    let mut counts: Vec<(String, u64)> = nodes
        .map(|(node, info)| {
            let name = info["name"].as_str().unwrap_or_default().to_owned();
            let count = &stats[node]["workload_groups"][id]["total_completions"];
            (name, count.as_u64().expect("a count"))
        })
        .collect();
    counts.sort();
    counts
}

#[tokio::test(flavor = "multi_thread")]
async fn each_node_counts_its_part_of_a_search() {
    let (cluster, id) = grouped(json!({})).await;
    let at = cluster.node("c1");
    cluster.logs(LOGS).await;
    let (status, found) = search(&cluster, at, ("logs", "{}"), &id).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["hits"]["total"]["value"], 10);
    let counts = completions(&cluster, cluster.node("n1"), &id).await;
    let expected = ["c1", "n1", "n2", "n3"].map(|name| (name.to_owned(), 1));
    assert_eq!(counts, expected);

    let one = cluster.get(at, "/_wlm/n1,n2/stats").await;
    assert_eq!(one["_nodes"]["total"], 2);
    let rows = cluster
        .get(at, "/_list/wlm_stats/n3/stats?format=json")
        .await;
    // Its groups are this one and the one of all others, and then comes the last line.
    assert_eq!(rows.as_array().map(Vec::len), Some(3), "{rows}");

    let deleted = cluster
        .call(at, Method::DELETE, "/_wlm/workload_group/g", None)
        .await;
    assert_eq!(deleted, (StatusCode::OK, json!({"acknowledged": true})));
    for at in 0..4 {
        let gone = |shown: &Value| shown["workload_groups"] == json!([]);
        cluster.wait(at, "/_wlm/workload_group", gone).await;
    }
}

/// Which node counts a shared limit is the same for all of them.
#[tokio::test(flavor = "multi_thread")]
async fn the_nodes_share_a_limit() {
    let (cluster, id) = grouped(json!({"throttling": {"shared_limit": 1}})).await;
    let at = cluster.node("c1");
    let index = r#"{"settings":{"number_of_shards":3,"number_of_replicas":0}}"#;
    let (status, _) = cluster.call(at, Method::PUT, "/slow", Some(index)).await;
    assert_eq!(status, StatusCode::OK);
    let documents = slow::documents();
    cluster
        .call(
            at,
            Method::POST,
            "/slow/_bulk?refresh=true",
            Some(&documents),
        )
        .await;
    let throttled =
        "Request throttled: workload group [g] reached its shared limit of 1 concurrent requests.";
    let long = slow::search(&json!({"timeout": "3s"}));
    for first in ["c1", "n1"] {
        let running = search(&cluster, cluster.node(first), ("slow", &long), &id);
        let others = async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            for at in 0..4 {
                let (status, refused) = search(&cluster, at, ("slow", "{}"), &id).await;
                assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{refused}");
                assert_eq!(refused["error"]["reason"], throttled);
            }
        };
        let ((status, answer), ()) = tokio::join!(running, others);
        assert_eq!(status, StatusCode::OK, "{answer}");
        // The place is free again, for every node, one after another.
        for at in 0..4 {
            free(&cluster, at, &id).await;
        }
    }
}

/// Searches on node `at` until it is let in: the place of the search before is given back a moment after its answer.
async fn free(cluster: &Cluster, at: usize, id: &str) {
    for _ in 0..50 {
        let (status, _) = search(cluster, at, ("slow", "{}"), id).await;
        if status == StatusCode::OK {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the place was never given back");
}
