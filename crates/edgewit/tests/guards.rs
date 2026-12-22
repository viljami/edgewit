//! The cluster settings that protect a node (ADR 0133): `action.destructive_requires_name`, the two
//! `cluster.blocks.*` and `cluster.max_shards_per_node`, over the whole API of a single node.

mod common;

use axum::http::{Method, StatusCode};
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

const READ_ONLY: &str = "cluster.blocks.read_only";
const ALLOW_DELETE: &str = "cluster.blocks.read_only_allow_delete";

async fn set(server: &AppServer, settings: Value) {
    server
        .put("/_cluster/settings")
        .json(&json!({ "persistent": settings }))
        .await
        .assert_status_ok();
}

/// Sends the request and answers its status and its error's type and reason; empty ones without an error.
async fn send(server: &AppServer, method: &str, path: &str, body: &Value) -> (u16, String, String) {
    let method = Method::from_bytes(method.as_bytes()).unwrap();
    let mut request = server.method(method, path);
    if !body.is_null() {
        request = request.json(body);
    }
    let response = request.await;
    let answer = serde_json::from_slice::<Value>(response.as_bytes()).unwrap_or_default();
    let text = |name: &str| {
        answer["error"][name]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    (
        response.status_code().as_u16(),
        text("type"),
        text("reason"),
    )
}

/// `server` with indices `logs-1` and `logs-2`, `logs-1` holding document `1`.
async fn with_logs(server: &AppServer) {
    server.put("/logs-1").await.assert_status_ok();
    server.put("/logs-2").await.assert_status_ok();
    server
        .put("/logs-1/_doc/1?refresh=true")
        .json(&json!({"n": 1}))
        .await
        .assert_status(StatusCode::CREATED);
}

#[rstest]
#[case::delete("DELETE", "/logs-*")]
#[case::delete_all("DELETE", "/_all")]
#[case::delete_in_a_list("DELETE", "/logs-1,logs-2*")]
#[case::close("POST", "/logs-*/_close")]
#[case::close_all("POST", "/_all/_close")]
#[case::open("POST", "/*/_open")]
#[tokio::test]
async fn destructive_requests_must_name_their_indices(
    server: AppServer,
    #[case] method: &str,
    #[case] path: &str,
) {
    with_logs(&server).await;
    set(&server, json!({"action.destructive_requires_name": true})).await;
    assert_eq!(
        send(&server, method, path, &Value::Null).await,
        (
            400,
            "illegal_argument_exception".to_owned(),
            "Wildcard expressions or all indices are not allowed".to_owned()
        )
    );
    server.get("/logs-1,logs-2").await.assert_status_ok();
    server.delete("/logs-1,logs-2").await.assert_status_ok();
}

#[rstest]
#[case::document("PUT", "/logs-1/_doc/2", json!({"n": 2}))]
#[case::a_new_index_by_document("PUT", "/new/_doc/2", json!({"n": 2}))]
#[case::document_delete("DELETE", "/logs-1/_doc/1", Value::Null)]
#[case::update("POST", "/logs-1/_update/1", json!({"doc": {"n": 2}}))]
#[case::delete_by_query("POST", "/logs-1/_delete_by_query", json!({"query": {"match_all": {}}}))]
#[case::settings("PUT", "/logs-1/_settings", json!({"index.refresh_interval": "5s"}))]
#[case::template("PUT", "/_index_template/t", json!({"index_patterns": ["t-*"]}))]
#[case::other_cluster_settings("PUT", "/_cluster/settings", json!({"persistent": {"search.max_buckets": 7}}))]
#[tokio::test]
async fn both_blocks_refuse_a_change(
    server: AppServer,
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Value,
) {
    with_logs(&server).await;
    for (setting, block) in [
        (READ_ONLY, "FORBIDDEN/6/cluster read-only (api)"),
        (
            ALLOW_DELETE,
            "FORBIDDEN/13/cluster read-only / allow delete (api)",
        ),
    ] {
        set(&server, json!({setting: true})).await;
        assert_eq!(
            send(&server, method, path, &body).await,
            (
                403,
                "cluster_block_exception".to_owned(),
                format!("blocked by: [{block}];")
            )
        );
        set(&server, json!({setting: null})).await;
    }
    let count: Value = server.get("/logs-1/_count").await.json();
    assert_eq!(count["count"], 1, "{count}");
}

#[rstest]
#[case::create("PUT", "/new", &["new"])]
#[case::delete("DELETE", "/logs-*", &["logs-1", "logs-2"])]
#[case::close("POST", "/logs-1/_close", &["logs-1"])]
#[case::alias("PUT", "/logs-2/_alias/a", &["logs-2"])]
#[tokio::test]
async fn a_read_only_cluster_names_the_indices_it_keeps(
    server: AppServer,
    #[case] method: &str,
    #[case] path: &str,
    #[case] indices: &[&str],
) {
    with_logs(&server).await;
    set(&server, json!({READ_ONLY: true})).await;
    let reason = indices
        .iter()
        .map(|index| format!("index [{index}] blocked by: [FORBIDDEN/6/cluster read-only (api)];"))
        .collect::<Vec<_>>()
        .concat();
    assert_eq!(
        send(&server, method, path, &Value::Null).await,
        (403, "cluster_block_exception".to_owned(), reason)
    );
}

#[rstest]
#[tokio::test]
async fn a_read_only_cluster_still_reads_and_reports_a_missing_index(server: AppServer) {
    with_logs(&server).await;
    set(&server, json!({READ_ONLY: true})).await;
    server.get("/logs-1/_doc/1").await.assert_status_ok();
    server
        .post("/logs-*/_search")
        .json(&json!({"query": {"match_all": {}}}))
        .await
        .assert_status_ok();
    server.post("/_refresh").await.assert_status_ok();
    server.post("/logs-1/_flush").await.assert_status_ok();
    assert_eq!(
        send(&server, "DELETE", "/missing", &Value::Null).await.0,
        404
    );
}

#[rstest]
#[tokio::test]
async fn allow_delete_lets_an_index_go_but_no_document(server: AppServer) {
    with_logs(&server).await;
    set(&server, json!({ALLOW_DELETE: true})).await;
    assert_eq!(
        send(&server, "DELETE", "/logs-1/_doc/1", &Value::Null)
            .await
            .0,
        403
    );
    server.delete("/logs-1").await.assert_status_ok();
    assert_eq!(server.get("/logs-1").await.status_code(), 404);
}

#[rstest]
#[tokio::test]
async fn a_transient_false_lifts_a_persistent_block(server: AppServer) {
    set(&server, json!({READ_ONLY: true})).await;
    server
        .put("/_cluster/settings")
        .json(&json!({"transient": {READ_ONLY: false}}))
        .await
        .assert_status_ok();
    server.put("/logs").await.assert_status_ok();
}

#[rstest]
#[tokio::test]
async fn the_shard_limit_counts_open_indices_only(server: AppServer) {
    // Two copies each: the primary and its replica.
    with_logs(&server).await;
    set(&server, json!({"cluster.max_shards_per_node": 5})).await;
    let full = |added: u8, open: u8| {
        (
            400,
            "validation_exception".to_owned(),
            format!(
                "Validation Failed: 1: this action would add [{added}] total LOCAL_ONLY shards, but this cluster \
                 currently has [{open}]/[5] maximum LOCAL_ONLY shards open;"
            ),
        )
    };
    let none = Value::Null;
    assert_eq!(send(&server, "PUT", "/more", &none).await, full(2, 4));
    assert_eq!(
        send(&server, "PUT", "/more/_doc/1", &json!({"n": 1})).await,
        full(2, 4)
    );
    let replicas = json!({"index.number_of_replicas": 3});
    assert_eq!(
        send(&server, "PUT", "/logs-1/_settings", &replicas).await,
        full(2, 4)
    );
    server.post("/logs-2/_close").await.assert_status_ok();
    server.put("/more").await.assert_status_ok();
    assert_eq!(
        send(&server, "POST", "/logs-2/_open", &none).await,
        full(2, 4)
    );
}

#[rstest]
#[tokio::test]
async fn a_node_takes_a_thousand_shard_copies_unless_told_otherwise(server: AppServer) {
    let body = json!({"settings": {"number_of_shards": 501, "number_of_replicas": 1}});
    assert_eq!(
        send(&server, "PUT", "/wide", &body).await,
        (
            400,
            "validation_exception".to_owned(),
            "Validation Failed: 1: this action would add [1002] total LOCAL_ONLY shards, but this cluster currently \
             has [0]/[1000] maximum LOCAL_ONLY shards open;"
                .to_owned()
        )
    );
}

#[rstest]
#[tokio::test]
async fn the_recovery_rate_is_refused_but_can_be_removed(server: AppServer) {
    let rate = |value: Value| json!({"persistent": {"indices.recovery.max_bytes_per_sec": value}});
    let (status, kind, reason) =
        send(&server, "PUT", "/_cluster/settings", &rate(json!("100mb"))).await;
    assert_eq!((status, kind.as_str()), (400, "settings_exception"));
    assert_eq!(
        reason,
        "persistent setting [indices.recovery.max_bytes_per_sec], not supported: a shard's writes wait while its last \
         changes are copied to another node, so a slower copy would make them wait longer"
    );
    assert_eq!(
        send(&server, "PUT", "/_cluster/settings", &rate(Value::Null))
            .await
            .0,
        200
    );
}
