//! Remote cluster settings and `GET /_remote/info` on a node outside a cluster (ADR 0085): the settings are checked
//! and kept, and a remote is listed but never connected, since the node has no transport to reach it with.

mod common;

use axum::http::StatusCode;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

#[rstest]
#[tokio::test]
async fn no_remote_is_listed_until_one_is_set(server: AppServer) {
    let body: Value = server.get("/_remote/info").await.json();
    assert_eq!(body, json!({}));
}

#[rstest]
#[tokio::test]
async fn a_remote_set_on_a_single_node_is_not_connected(server: AppServer) {
    server
        .put("/_cluster/settings")
        .json(&json!({"persistent": {"cluster": {"remote": {"edge": {"seeds": "10.0.0.7:9300"}}}}}))
        .await
        .assert_status_ok();
    let body: Value = server.get("/_remote/info").await.json();
    assert_eq!(body["edge"]["connected"], false);
    assert_eq!(body["edge"]["seeds"], json!(["10.0.0.7:9300"]));

    server
        .put("/_cluster/settings")
        .json(&json!({"persistent": {"cluster.remote.edge.seeds": null}}))
        .await
        .assert_status_ok();
    let body: Value = server.get("/_remote/info").await.json();
    assert_eq!(body, json!({}));
}

#[rstest]
#[case::bad_seed(
    json!({"persistent": {"cluster.remote.edge.seeds": ["edge"]}}),
    "remote hosts need to be configured as [host:port], found [edge] instead"
)]
#[case::not_enabled(
    json!({"persistent": {"cluster.remote.edge.skip_unavailable": true}}),
    "Cannot configure setting [cluster.remote.edge.skip_unavailable] if remote cluster is not enabled."
)]
#[tokio::test]
async fn bad_remote_settings_are_refused(
    server: AppServer,
    #[case] settings: Value,
    #[case] reason: &str,
) {
    let answer = server
        .put("/_cluster/settings")
        .json(&settings)
        .expect_failure()
        .await;
    answer.assert_status(StatusCode::BAD_REQUEST);
    let body: Value = answer.json();
    assert_eq!(body["error"]["type"], "illegal_argument_exception");
    assert_eq!(body["error"]["reason"], reason);
}
