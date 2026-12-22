//! Moving a single node's indices into a cluster (ADR 0025): a node that starts with a single node's `data_dir`
//! joins empty and then restores its indices into the cluster, where every node sees them.

use std::{path::Path, sync::Arc};

use edgewit_core::{
    bulk::{self, Action, Operation, Payload},
    catalog::Catalog,
    engine::Engine,
    if_match::IfMatch,
};
use http::Method;
use serde_json::json;

use super::Cluster;

/// A single node's `data_dir` with `old` (two shards, `n` mapped) holding documents 0 to 24.
fn single_node(data_dir: &Path) {
    let engine = Engine::new(
        Arc::new(Catalog::open(data_dir).unwrap()),
        data_dir,
        15 << 20,
    );
    engine.recover().unwrap();
    let body = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 1},
        "mappings": {"properties": {"n": {"type": "long"}}},
        "aliases": {"old-alias": {}},
    });
    engine
        .create_index(
            &engine
                .new_index("old", body.to_string().as_bytes())
                .unwrap(),
        )
        .unwrap();
    let operations = (0..25)
        .map(|n| Operation {
            action: Action::Index,
            index: "old".into(),
            id: Some(n.to_string()),
            payload: Payload::Source(json!({"n": n}).to_string()),
            pipeline: None,
            if_match: IfMatch::default(),
            routing: None,
        })
        .collect();
    let items = bulk::execute(&engine, operations, true, &|_, _| Ok(())).unwrap();
    assert!(items.iter().all(|item| item.result.is_ok()));
    engine.commit_all().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_single_nodes_indices_move_into_the_cluster_it_joins() {
    let mut cluster = Cluster::start().await;
    single_node(&cluster.dir.path().join("n4"));

    let joined = cluster.add_data_node("n4");
    cluster.wait_for_nodes(0, 5).await;
    let count = cluster
        .wait(0, "/old-alias/_count", |count| count["count"] == 25)
        .await;
    assert_eq!(count["count"], 25, "{count}");
    let health = cluster
        .wait(
            joined,
            "/_cluster/health?wait_for_status=green&timeout=1s",
            |health| health["status"] == "green",
        )
        .await;
    assert_eq!(health["status"], "green", "{health}");
    for at in [0, 3, joined] {
        let (status, doc) = cluster.call(at, Method::GET, "/old/_doc/24", None).await;
        assert_eq!(status, http::StatusCode::OK, "{doc}");
        assert_eq!(doc["_source"]["n"], 24, "{doc}");
    }
    cluster
        .wait(joined, "/_cluster/health", |_| {
            !cluster.dir.path().join("n4/import").exists()
        })
        .await;
}
