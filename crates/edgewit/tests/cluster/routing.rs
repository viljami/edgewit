//! Custom `routing` in a cluster (ADR 0097): every node sends a routed write, read or delete to the node holding the
//! routing's shard, `_bulk` and `_mget` split by it, a search with `routing` reads only those shards, and replicas
//! keep each document's `_routing`.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, REPLICATED};

/// The documents routed to `user-1`: ids `r0`..`r5`, written through `_bulk` with the request's `routing`.
fn routed_documents() -> String {
    (0..6)
        .flat_map(|n| {
            [
                json!({"index": {"_index": "logs", "_id": format!("r{n}")}}).to_string(),
                json!({"n": 100 + n, "tag": "routed"}).to_string(),
            ]
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn routings(answer: &Value) -> Vec<Value> {
    answer["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| hit["_routing"].clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn routed_documents_reach_their_routings_shard_from_any_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;

    let (status, bulk) = cluster
        .call(
            at,
            Method::POST,
            "/_bulk?routing=user-1&refresh=true",
            Some(&routed_documents()),
        )
        .await;
    assert_eq!(
        (status, &bulk["errors"]),
        (StatusCode::OK, &json!(false)),
        "{bulk}"
    );
    let (status, put) = cluster
        .call(
            at,
            Method::PUT,
            "/logs/_doc/single?routing=user-1&refresh=true",
            Some(r#"{"n":200,"tag":"routed"}"#),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{put}");

    for name in ["n1", "n2", "n3"] {
        let node = cluster.node(name);
        for id in ["r0", "r5", "single"] {
            let (status, got) = cluster
                .call(
                    node,
                    Method::GET,
                    &format!("/logs/_doc/{id}?routing=user-1"),
                    None,
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{name} {id}: {got}");
            assert_eq!(
                (&got["found"], &got["_routing"]),
                (&json!(true), &json!("user-1"))
            );
        }
    }

    let (status, mget) = cluster
        .call(
            at,
            Method::POST,
            "/_mget",
            Some(r#"{"docs":[{"_index":"logs","_id":"r3","routing":"user-1"},{"_index":"logs","_id":"0"}]}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{mget}");
    assert_eq!(mget["docs"][0]["_routing"], "user-1", "{mget}");
    assert_eq!(mget["docs"][1]["found"], true, "{mget}");

    for preference in ["_primary", "_replica"] {
        let (status, found) = cluster
            .call(
                at,
                Method::GET,
                &format!(
                    "/logs/_search?routing=user-1&preference={preference}&q=tag:routed&size=20"
                ),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{found}");
        assert_eq!(found["_shards"]["total"], 1, "{found}");
        assert_eq!(found["hits"]["total"]["value"], 7, "{found}");
        assert!(
            routings(&found).iter().all(|routing| *routing == "user-1"),
            "{found}"
        );
    }

    let (status, deleted) = cluster
        .call(
            at,
            Method::DELETE,
            "/logs/_doc/single?routing=user-1&refresh=true",
            None,
        )
        .await;
    assert_eq!(
        (status, &deleted["result"]),
        (StatusCode::OK, &json!("deleted")),
        "{deleted}"
    );
    let (status, count) = cluster
        .call(
            at,
            Method::GET,
            "/logs/_count?routing=user-1&q=tag:routed",
            None,
        )
        .await;
    assert_eq!(
        (status, &count["count"]),
        (StatusCode::OK, &json!(6)),
        "{count}"
    );
}

/// A query's writes stay on the shards of their `routing` whichever nodes hold them, and each document keeps its own.
#[tokio::test(flavor = "multi_thread")]
async fn by_query_requests_follow_their_routing() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    let call = async |method: Method, path: &str, body: &str| {
        cluster.call(at, method, path, Some(body)).await
    };
    let (status, bulk) = call(
        Method::POST,
        "/_bulk?routing=user-1&refresh=true",
        &routed_documents(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{bulk}");
    let routed = "routing=user-1&refresh=true";
    let query = r#"{"query":{"term":{"tag":"routed"}}}"#;

    let path = format!("/logs/_update_by_query?{routed}");
    let (status, updated) = call(Method::POST, &path, query).await;
    assert_eq!(
        (status, &updated["updated"]),
        (StatusCode::OK, &json!(6)),
        "{updated}"
    );
    for preference in ["_primary", "_replica"] {
        let path = format!("/logs/_search?preference={preference}&q=tag:routed");
        let found = cluster.get(at, &path).await;
        assert_eq!(routings(&found), vec![json!("user-1"); 6], "{found}");
    }

    let all = r#"{"query":{"match_all":{}}}"#;
    let path = "/logs/_count?routing=user-1";
    let on_shard = cluster.get(at, path).await["count"].clone();
    let whole = cluster.get(at, "/logs/_count").await["count"].clone();
    assert_ne!(on_shard, whole, "the routing leaves shards out");
    let path = format!("/logs/_delete_by_query?{routed}");
    let (status, deleted) = call(Method::POST, &path, all).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert_eq!(deleted["deleted"], on_shard, "{deleted}");
    let left = cluster.get(at, "/logs/_count").await["count"].clone();
    assert_eq!(
        left.as_u64(),
        whole
            .as_u64()
            .zip(on_shard.as_u64())
            .map(|(whole, gone)| whole - gone)
    );
}
