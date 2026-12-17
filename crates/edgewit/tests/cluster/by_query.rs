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
