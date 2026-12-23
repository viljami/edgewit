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
    let left = whole
        .as_u64()
        .zip(on_shard.as_u64())
        .map(|(whole, gone)| whole - gone);
    // `refresh` covers the replicas too.
    for preference in ["_primary", "_replica"] {
        let path = format!("/logs/_count?preference={preference}");
        let count = cluster.get(at, &path).await;
        assert_eq!(count["count"].as_u64(), left, "{preference}: {count}");
    }
}

/// Every node finds a document of a partitioned index, whose shard its id and its routing pick together.
#[tokio::test(flavor = "multi_thread")]
async fn a_partitioned_index_is_routed_alike_by_every_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    let body = r#"{"settings":{"number_of_shards":4,"number_of_replicas":1,"number_of_routing_shards":8,
        "routing_partition_size":3},"mappings":{"_routing":{"required":true}}}"#;
    let (status, created) = cluster.call(at, Method::PUT, "/parts", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let bulk = (0..20)
        .map(|n| {
            let action =
                json!({"index": {"_index": "parts", "_id": n.to_string(), "routing": "t0"}});
            format!("{action}\n{}\n", json!({"n": n}))
        })
        .collect::<Vec<_>>()
        .concat();
    let path = "/_bulk?refresh=true";
    let (_, written) = cluster.call(at, Method::POST, path, Some(&bulk)).await;
    assert_eq!(written["errors"], false, "{written}");
    let docs: Vec<Value> = (0..20)
        .map(|n| json!({"_index": "parts", "_id": n.to_string(), "routing": "t0"}))
        .collect();
    let docs = json!({"docs": docs}).to_string();
    for node in 0..3 {
        let count = cluster.get(node, "/parts/_count?routing=t0").await;
        assert_eq!(count["count"], 20, "{count}");
        assert_eq!(count["_shards"]["total"], 2, "{count}");
        for n in 0..20 {
            let found = cluster
                .get(node, &format!("/parts/_doc/{n}?routing=t0"))
                .await;
            assert_eq!(found["found"], true, "node {node}: {found}");
        }
        let (_, mget) = cluster
            .call(node, Method::POST, "/_mget", Some(&docs))
            .await;
        let mut found = mget["docs"].as_array().expect("docs").iter();
        assert!(found.all(|doc| doc["found"] == true), "{mget}");
    }
}

/// Every node applies the routing of an alias: to its documents, wherever their shards are, and to its searches.
#[tokio::test(flavor = "multi_thread")]
async fn every_node_follows_the_routing_of_an_alias() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    let alias = r#"{"routing":"user-1"}"#;
    let path = "/logs/_alias/user-1";
    let (status, added) = cluster.call(at, Method::PUT, path, Some(alias)).await;
    assert_eq!(status, StatusCode::OK, "{added}");
    for node in 0..3 {
        let call = async |method: Method, path: &str, body: &str| {
            cluster.call(node, method, path, Some(body)).await
        };
        let path = format!("/user-1/_doc/one-{node}");
        let (status, one) = call(Method::PUT, &path, r#"{"tag":"routed"}"#).await;
        assert_eq!(status, StatusCode::CREATED, "node {node}: {one}");
        let action = json!({"index": {"_index": "user-1", "_id": format!("many-{node}")}});
        let bulk = format!("{action}\n{{\"tag\":\"routed\"}}\n");
        let (_, bulk) = call(Method::POST, "/_bulk?refresh=true", &bulk).await;
        assert_eq!(bulk["errors"], false, "node {node}: {bulk}");
        let docs = ["one", "many"]
            .map(|kind| json!({"_index": "user-1", "_id": format!("{kind}-{node}")}));
        let docs = json!({ "docs": docs }).to_string();
        let (_, mget) = call(Method::POST, "/_mget", &docs).await;
        let direct = format!("/logs/_doc/one-{node}?routing=user-1");
        let direct = cluster.get(node, &direct).await;
        for found in [&mget["docs"][0], &mget["docs"][1], &direct] {
            assert_eq!(found["_routing"], "user-1", "node {node}: {found}");
        }
        let (status, refused) = call(Method::PUT, &format!("{path}?routing=user-2"), "{}").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "node {node}: {refused}");
        let explain = format!("/user-1/_explain/one-{node}?routing=user-1");
        let (status, explained) =
            call(Method::POST, &explain, r#"{"query":{"match_all":{}}}"#).await;
        assert_eq!(status, StatusCode::OK, "node {node}: {explained}");
    }
    let refresh = cluster.call(at, Method::POST, "/logs/_refresh", None).await;
    assert_eq!(refresh.0, StatusCode::OK);
    for node in 0..3 {
        let found = cluster
            .get(node, "/user-1/_search?q=tag:routed&size=20")
            .await;
        assert_eq!(found["_shards"]["total"], 1, "{found}");
        assert_eq!(routings(&found), vec![json!("user-1"); 6], "{found}");
        let query = "/user-1/_validate/query?all_shards=true&explain=true";
        let valid = cluster.get(node, query).await;
        let shards = valid["explanations"].as_array().map(Vec::len);
        assert_eq!(shards, Some(1), "{valid}");
    }
    let path = "/user-1/_delete_by_query?refresh=true";
    let query = r#"{"query":{"term":{"tag":"routed"}}}"#;
    let (_, deleted) = cluster.call(at, Method::POST, path, Some(query)).await;
    assert_eq!(deleted["deleted"], 6, "{deleted}");
}
