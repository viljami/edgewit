//! `POST /_cluster/reroute` on a node outside a cluster (ADR 0060): it checks the commands against its own state,
//! where it holds every primary and no replica can go anywhere, and changes nothing.

mod common;

use axum::http::StatusCode;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

async fn logs(server: &AppServer) {
    server
        .put("/logs")
        .json(&json!({"settings": {"number_of_shards": 1, "number_of_replicas": 1}}))
        .await
        .assert_status_ok();
}

#[rstest]
#[tokio::test]
async fn no_commands_answer_the_state(server: AppServer) {
    logs(&server).await;
    let body: Value = server.post("/_cluster/reroute").await.json();
    assert_eq!(body["acknowledged"], true, "{body}");
    assert!(
        body["state"]["routing_table"]["indices"]["logs"].is_object(),
        "{body}"
    );
    assert!(body["state"].get("metadata").is_none(), "{body}");
    assert!(body.get("explanations").is_none(), "{body}");
}

#[rstest]
#[tokio::test]
async fn explain_reports_a_command_that_may_not_run(server: AppServer) {
    logs(&server).await;
    let node: Value = server.get("/_nodes").await.json();
    let name = node["nodes"]
        .as_object()
        .and_then(|nodes| nodes.values().next())
        .and_then(|node| node["name"].as_str())
        .unwrap()
        .to_owned();
    let body: Value = server
        .post("/_cluster/reroute?dry_run=true&explain=true")
        .json(&json!({"commands": [{"allocate_replica": {"index": "logs", "shard": 0, "node": name}}]}))
        .await
        .json();
    let explanation = &body["explanations"][0];
    assert_eq!(explanation["command"], "allocate_replica", "{body}");
    assert_eq!(
        explanation["parameters"],
        json!({"index": "logs", "shard": 0, "node": name})
    );
    let decision = &explanation["decisions"][0];
    assert_eq!(decision["decider"], "allocate_replica (allocation command)");
    assert_eq!(decision["decision"], "NO");
    let reason = decision["explanation"].as_str().unwrap();
    assert!(
        reason.starts_with("[NO(a copy of this shard is already allocated to this node [[logs][0]"),
        "{reason}"
    );
}

#[rstest]
#[case::unknown_node(
    json!({"commands": [{"cancel": {"index": "logs", "shard": 0, "node": "nowhere"}}]}),
    StatusCode::BAD_REQUEST,
    "illegal_argument_exception"
)]
#[case::missing_index(
    json!({"commands": [{"cancel": {"index": "missing", "shard": 0, "node": "nowhere"}}]}),
    StatusCode::NOT_FOUND,
    "index_not_found_exception"
)]
#[case::unknown_command(
    json!({"commands": [{"swap": {}}]}),
    StatusCode::BAD_REQUEST,
    "x_content_parse_exception"
)]
#[tokio::test]
async fn commands_that_cannot_run_are_refused(
    server: AppServer,
    #[case] body: Value,
    #[case] status: StatusCode,
    #[case] kind: &str,
) {
    logs(&server).await;
    let response = server
        .post("/_cluster/reroute")
        .json(&body)
        .expect_failure()
        .await;
    response.assert_status(status);
    let answer: Value = response.json();
    assert_eq!(answer["error"]["type"], kind, "{answer}");
}
