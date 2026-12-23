//! Index blocks in a cluster (ADR 0150): every node refuses what a block refuses, whichever node turned it on and
//! wherever the shards are.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, REPLICATED};

async fn send(cluster: &Cluster, at: usize, request: &str, body: Option<&str>) -> (u16, Value) {
    let (method, path) = request.split_once(' ').expect("a method and a path");
    let method = Method::from_bytes(method.as_bytes()).expect("a method");
    let (status, answer) = cluster.call(at, method, path, body).await;
    (status.as_u16(), answer)
}

/// Every node refuses each of `requests` on `logs` with `block`.
async fn refused(cluster: &Cluster, block: &str, requests: &[(&str, Option<&str>)]) {
    let reason = format!("index [logs] blocked by: [{block}];");
    for at in 0..cluster.nodes.len() {
        for (request, body) in requests {
            let (status, answer) = send(cluster, at, request, *body).await;
            assert_eq!(status, 403, "{at} {request}: {answer}");
            assert_eq!(answer["error"]["reason"], reason, "{at} {request}");
        }
    }
}

/// Turns `block` on through node `at` with the API, runs `check`'s requests and lifts it again.
async fn with_block(cluster: &Cluster, block: &str, text: &str, requests: &[(&str, Option<&str>)]) {
    let at = cluster.node("c1");
    let (status, answer) = send(cluster, at, &format!("PUT /logs/_block/{block}"), None).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["indices"][0]["blocked"], true, "{answer}");
    refused(cluster, text, requests).await;
    let lift = json!({format!("index.blocks.{block}"): null}).to_string();
    let (status, answer) = send(cluster, at, "PUT /logs/_settings", Some(&lift)).await;
    assert_eq!(status, 200, "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_node_refuses_what_a_block_refuses() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    let (status, answer) = cluster
        .call(at, Method::PUT, "/logs/_doc/kept?refresh=true", Some("{}"))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let doc = Some(r#"{"n":1}"#);
    let all = Some(r#"{"query":{"match_all":{}}}"#);

    let writes = [
        ("PUT /logs/_doc/kept", doc),
        ("POST /logs/_update/kept", Some(r#"{"doc":{"n":1}}"#)),
        ("DELETE /logs/_doc/kept", None),
        ("POST /logs/_delete_by_query", all),
    ];
    with_block(&cluster, "write", "FORBIDDEN/8/index write (api)", &writes).await;

    let reads = [
        ("GET /logs/_doc/kept", None),
        ("GET /logs/_search", None),
        ("GET /logs/_count", None),
        ("GET /logs/_explain/kept?q=n:1", None),
        ("POST /logs/_search/point_in_time?keep_alive=1m", None),
        ("POST /logs/_delete_by_query", all),
    ];
    with_block(&cluster, "read", "FORBIDDEN/7/index read (api)", &reads).await;

    let metadata = [
        ("GET /logs", None),
        ("GET /logs/_stats", None),
        ("GET /_cat/indices/logs", None),
        ("GET /_cat/shards/logs", None),
        ("GET /_cat/segments/logs", None),
        ("GET /logs/_recovery", None),
        ("PUT /logs/_doc/new", Some(r#"{"unmapped":1}"#)),
        ("POST /logs/_forcemerge", None),
        ("DELETE /logs", None),
    ];
    let text = "FORBIDDEN/9/index metadata (api)";
    with_block(&cluster, "metadata", text, &metadata).await;

    let kept = cluster.get(at, "/logs/_doc/kept").await;
    assert_eq!(kept["_version"], 1, "{kept}");
}
