//! Workload groups in a cluster (ADRs 0410 and 0411): every node has them, counts its parts of their searches, and shares a limit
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

/// The rule holds on each node, and the parts of a search are in its group too.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_puts_searches_in_a_group_on_every_node() {
    let (cluster, id) = grouped(json!({})).await;
    cluster.logs(LOGS).await;
    let rules = "/_rules/workload_group";
    let rule = json!({"description": "d", "index_pattern": ["log*"], "workload_group": id});
    let made = put(&cluster, cluster.node("n1"), rules, rule).await;
    for at in 0..4 {
        let has = |shown: &Value| shown["rules"] == json!([made]);
        cluster.wait(at, rules, has).await;
    }
    let at = cluster.node("n2");
    let first = cluster.get(at, "/logs/_search?scroll=1m&size=1").await;
    let counts = completions(&cluster, at, &id).await;
    // The node that was asked counts the whole search and its own part.
    let expected = [("c1", 0), ("n1", 1), ("n2", 2), ("n3", 1)];
    assert_eq!(
        counts,
        expected.map(|(name, count)| (name.to_owned(), count))
    );
    let body = json!({"scroll_id": first["_scroll_id"], "scroll": "1m"}).to_string();
    let (status, page) = cluster
        .call(at, Method::POST, "/_search/scroll", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let after = completions(&cluster, at, &id).await;
    let sum = |counts: &[(String, u64)]| counts.iter().map(|(_, count)| count).sum::<u64>();
    assert!(sum(&after) > sum(&counts), "{after:?}");
    let others = completions(&cluster, at, "DEFAULT_WORKLOAD_GROUP").await;
    assert_eq!(sum(&others), 0, "{others:?}");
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

#[tokio::test(flavor = "multi_thread")]
async fn a_search_is_among_the_top_ones_with_its_cost_on_each_node() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    cluster.logs(LOGS).await;
    let (status, _) = cluster
        .call(at, Method::POST, "/logs/_search", Some(r#"{"size":7}"#))
        .await;
    assert_eq!(status, StatusCode::OK);
    let nodes = cluster.get(at, "/_nodes").await;
    // Any node shows the searches of all.
    for asked in 0..4 {
        let shown = cluster.get(asked, "/_insights/top_queries").await;
        let records = shown["top_queries"].as_array().expect("a list");
        let found: Vec<&Value> = records
            .iter()
            .filter(|record| record["source"] == r#"{"size":7}"#)
            .collect();
        let [record] = found.as_slice() else {
            panic!("{shown}");
        };
        let name = &nodes["nodes"][record["node_id"].as_str().expect("a node")]["name"];
        assert_eq!(name, "c1");
        let usages = record["task_resource_usages"].as_array().expect("a list");
        let nanos = usages
            .iter()
            .filter_map(|usage| usage["taskResourceUsage"]["cpu_time_in_nanos"].as_u64());
        assert_eq!(record["measurements"]["cpu"]["number"], nanos.sum::<u64>());
        // The node that was asked has no data.
        assert!(
            usages
                .iter()
                .any(|usage| usage["nodeId"] != record["node_id"]),
            "{usages:?}"
        );
    }
}
