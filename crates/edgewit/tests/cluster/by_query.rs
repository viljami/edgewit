//! `_update_by_query` and `_reindex` in a cluster: each data node rewrites or copies its own primaries, the counts
//! add up, and a missing destination is created once, cluster-wide, before the copy.

use http::{Method, StatusCode};

use super::{Cluster, REPLICATED};

#[tokio::test(flavor = "multi_thread")]
async fn update_by_query_and_reindex_reach_every_primary() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(REPLICATED).await;

    let (status, updated) = cluster
        .call(
            coordinator,
            Method::POST,
            "/logs/_update_by_query?refresh=true",
            Some(r#"{"query":{"range":{"n":{"gte":5}}}}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(
        (updated["total"].as_u64(), updated["updated"].as_u64()),
        (Some(5), Some(5)),
        "{updated}"
    );
    let doc = cluster.get(coordinator, "/logs/_doc/7").await;
    assert_eq!(doc["_version"], 2, "{doc}");

    let (status, copied) = cluster
        .call(
            coordinator,
            Method::POST,
            "/_reindex?refresh=true",
            Some(r#"{"source":{"index":"logs","query":{"term":{"tag":"t0"}}},"dest":{"index":"copy"}}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{copied}");
    assert_eq!(
        (copied["total"].as_u64(), copied["created"].as_u64()),
        (Some(4), Some(4)),
        "{copied}"
    );
    assert_eq!(copied["failures"], serde_json::json!([]), "{copied}");
    for at in 0..3 {
        let count = cluster.get(at, "/copy/_count").await;
        assert_eq!(count["count"], 4, "node {at}: {count}");
    }
}

/// A copy from another cluster runs once, on the node that was asked, however many nodes hold the destination: here
/// the cluster is its own remote. A routed document keeps its routing on the way through the cluster's `_bulk`.
#[tokio::test(flavor = "multi_thread")]
async fn a_remote_reindex_runs_on_one_node_and_keeps_the_routing() {
    let cluster = Cluster::start_with(|_| {
        let allowlist = ("reindex.remote.allowlist", "127.0.0.1:*");
        vec![(allowlist.0.to_owned(), allowlist.1.to_owned())]
    })
    .await;
    let at = cluster.logs(REPLICATED).await;
    let settings = r#"{"settings":{"number_of_shards":3,"number_of_replicas":1}}"#;
    let routed = r#"{"n":10,"tag":"routed"}"#;
    for (method, path, body) in [
        (Method::PUT, "/copy", settings),
        (
            Method::PUT,
            "/logs/_doc/far?routing=elsewhere&refresh=true",
            routed,
        ),
    ] {
        let (status, answer) = cluster.call(at, method, path, Some(body)).await;
        assert!(status.is_success(), "{path}: {status} {answer}");
    }

    let body = serde_json::json!({
        "source": {"index": "logs", "size": 4, "remote": {"host": format!("http://{}", cluster.nodes[0].http)}},
        "dest": {"index": "copy"},
    });
    let (status, copied) = cluster
        .call(
            at,
            Method::POST,
            "/_reindex?refresh=true",
            Some(&body.to_string()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{copied}");
    assert_eq!(
        (copied["total"].as_u64(), copied["created"].as_u64()),
        (Some(11), Some(11)),
        "{copied}"
    );
    assert_eq!(copied["batches"], 3, "{copied}");
    for node in 0..3 {
        let count = cluster.get(node, "/copy/_count").await;
        assert_eq!(count["count"], 11, "node {node}: {count}");
    }
    let found = cluster.get(at, "/copy/_doc/far?routing=elsewhere").await;
    assert_eq!(found["_routing"], "elsewhere", "{found}");
}
