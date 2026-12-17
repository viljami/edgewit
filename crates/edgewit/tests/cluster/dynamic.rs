//! `dynamic: true` in a cluster: the data nodes holding the primaries map new fields through the manager, so every
//! node, replicas included, knows them and finds the documents by them.

use http::{Method, StatusCode};
use serde_json::json;

use super::Cluster;

/// `logs` with a replica of each shard and `dynamic: true`.
const DYNAMIC: &str = r#"{"settings":{"number_of_shards":3,"number_of_replicas":1},
    "mappings":{"dynamic":true,"properties":{"n":{"type":"long"},"tag":{"type":"keyword"}}}}"#;

#[tokio::test(flavor = "multi_thread")]
async fn new_fields_are_mapped_once_for_the_whole_cluster() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(DYNAMIC).await;
    let mut lines = Vec::new();
    for n in 10..16 {
        lines.push(json!({"index": {"_index": "logs", "_id": n.to_string()}}).to_string());
        lines.push(json!({"n": n, "host": format!("web-{}", n % 2), "load": n}).to_string());
    }
    let (status, bulk) = cluster
        .call(
            coordinator,
            Method::POST,
            "/_bulk?refresh=true",
            Some(&(lines.join("\n") + "\n")),
        )
        .await;
    assert_eq!(
        (status, &bulk["errors"]),
        (StatusCode::OK, &json!(false)),
        "{bulk}"
    );

    for at in 0..4 {
        let mapping = cluster.get(at, "/logs/_mapping").await;
        let properties = &mapping["logs"]["mappings"]["properties"];
        assert_eq!(properties["host"]["type"], "text", "node {at}: {mapping}");
        assert_eq!(properties["load"]["type"], "long", "node {at}: {mapping}");
        let (status, found) = cluster
            .call(
                at,
                Method::POST,
                "/logs/_count",
                Some(r#"{"query":{"term":{"host.keyword":"web-1"}}}"#),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{found}");
        assert_eq!(found["count"], 3, "node {at}: {found}");
    }
}
