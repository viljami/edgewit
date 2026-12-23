//! The disk budget of a policy in a cluster (ADR 0158): the manager adds up the copies on every node.

use http::Method;
use serde_json::json;

use super::Cluster;

#[tokio::test(flavor = "multi_thread")]
async fn the_oldest_indices_go_on_every_node() {
    let cluster = Cluster::start_with(|_| {
        vec![("EDGEWIT_ISM__JOB_INTERVAL_SECS".to_owned(), "1".to_owned())]
    })
    .await;
    let at = cluster.node("c1");
    for (name, condition) in [
        ("size", json!({"max_total_size": "1b"})),
        ("free", json!({"min_free_disk": "99.99%"})),
        ("room", json!({"max_total_size": "1pb"})),
    ] {
        let policy = json!({"policy": {
            "description": "d", "default_state": "kept",
            "states": [
                {"name": "kept", "transitions": [{"state_name": "gone", "conditions": condition}]},
                {"name": "gone", "actions": [{"delete": {}}]},
            ],
            "ism_template": {"index_patterns": [format!("{name}-*")]},
        }});
        let path = format!("/_plugins/_ism/policies/{name}");
        let (status, answer) = cluster
            .call(at, Method::PUT, &path, Some(&policy.to_string()))
            .await;
        assert!(status.is_success(), "{answer}");
        for day in 1..=3 {
            let path = format!("/{name}-{day}/_doc/1?refresh=true");
            let (status, answer) = cluster.call(at, Method::PUT, &path, Some("{}")).await;
            assert!(status.is_success(), "{answer}");
        }
    }
    for node in 0..cluster.nodes.len() {
        cluster
            .wait(node, "/size-*,free-*,room-*", |shown| {
                let shown = shown.as_object().expect("indices");
                let names: Vec<&str> = shown.keys().map(String::as_str).collect();
                names == ["free-3", "room-1", "room-2", "room-3", "size-3"]
            })
            .await;
    }
}
