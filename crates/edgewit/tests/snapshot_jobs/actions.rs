//! ISM's actions that change the managed index (ADR 0152), one run at a time. The steps, messages and settings are
//! those OpenSearch 3.10.1 showed for the same policies; it takes a minute for each run, so the comparison suite
//! holds only the policies' answers.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    Node,
    ism::{NOW, explain, tick},
    node,
};

/// Manages `logs`, which has two documents in two segments, with a policy of `states`, and enters the first.
async fn managed(states: Value) -> Node {
    let node = node().await;
    for at in 0..2 {
        node.server
            .post("/logs/_doc?refresh=true")
            .json(&json!({"at": at}))
            .await
            .assert_status(StatusCode::CREATED);
    }
    node.server
        .put("/_plugins/_ism/policies/p")
        .json(&json!({"policy": {"description": "d", "default_state": "first", "states": states}}))
        .await
        .assert_status(StatusCode::CREATED);
    node.server
        .post("/_plugins/_ism/add/logs")
        .json(&json!({"policy_id": "p"}))
        .await
        .assert_status_ok();
    tick(&node, NOW).await;
    node
}

/// One state that runs `actions`.
fn state(actions: &Value) -> Value {
    json!([{"name": "first", "actions": actions}])
}

async fn change(node: &Node, settings: Value) {
    node.server
        .put("/logs/_settings")
        .json(&settings)
        .await
        .assert_status_ok();
}

/// The step and the message after the run at `NOW + seconds`.
async fn run(node: &Node, seconds: i64) -> (String, String, String) {
    tick(node, NOW + seconds * 1000).await;
    let explained = explain(node).await;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    (
        text(&explained["step"]["name"]),
        text(&explained["step"]["step_status"]),
        text(&explained["info"]["message"]),
    )
}

fn step(name: &str, status: &str, message: &str) -> (String, String, String) {
    (name.to_owned(), status.to_owned(), message.to_owned())
}

/// The setting `key` of `logs`.
async fn setting(node: &Node, key: &str) -> Value {
    let settings: Value = node
        .server
        .get("/logs/_settings?flat_settings=true")
        .await
        .json();
    settings["logs"]["settings"][key].clone()
}

#[rstest]
#[case::read_only(
    json!({}), json!({"read_only": {}}),
    "set_read_only", "Successfully set index to read-only [index=logs]",
    "index.blocks.write", "true"
)]
#[case::read_write(
    json!({"index.blocks.write": true}), json!({"read_write": {}}),
    "set_read_write", "Successfully set index to read-write [index=logs]",
    "index.blocks.write", "false"
)]
#[case::replica_count(
    json!({}), json!({"replica_count": {"number_of_replicas": 2}}),
    "attempt_set_replica_count", "Successfully set number_of_replicas to 2 [index=logs]",
    "index.number_of_replicas", "2"
)]
#[case::index_priority(
    json!({}), json!({"index_priority": {"priority": 7}}),
    "attempt_set_index_priority", "Successfully set index priority to 7 [index=logs]",
    "index.priority", "7"
)]
#[tokio::test(flavor = "multi_thread")]
async fn an_action_changes_a_setting(
    #[case] before: Value,
    #[case] action: Value,
    #[case] name: &str,
    #[case] message: &str,
    #[case] key: &str,
    #[case] value: &str,
) {
    let node = managed(state(&json!([action]))).await;
    if before != json!({}) {
        change(&node, before).await;
    }

    assert_eq!(run(&node, 1).await, step(name, "completed", message));
    assert_eq!(setting(&node, key).await, value);

    run(&node, 2).await;
    assert_eq!(explain(&node).await["policy_completed"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_index_goes_on_through_its_policy_and_opens_again() {
    let node = managed(json!([
        {"name": "first", "actions": [{"close": {}}], "transitions": [{"state_name": "second"}]},
        {"name": "second", "actions": [{"open": {}}]},
    ]))
    .await;

    assert_eq!(
        run(&node, 1).await,
        step(
            "attempt_close",
            "completed",
            "Successfully closed index [index=logs]"
        )
    );
    node.server
        .get("/logs/_search")
        .await
        .assert_status(StatusCode::BAD_REQUEST);

    run(&node, 2).await;
    assert_eq!(explain(&node).await["transition_to"], "second");
    assert_eq!(
        run(&node, 3).await,
        step(
            "attempt_open",
            "completed",
            "Successfully opened index [index=logs]"
        )
    );
    let found: Value = node.server.get("/logs/_search").await.json();
    assert_eq!(found["hits"]["total"]["value"], 2);
}

#[rstest]
#[case::documents(json!({"min_doc_count": 1}))]
#[case::size(json!({"min_size": "1b"}))]
#[tokio::test(flavor = "multi_thread")]
async fn a_transition_cannot_count_a_closed_index(#[case] conditions: Value) {
    let node = managed(json!([
        {"name": "first", "actions": [{"close": {}}],
            "transitions": [{"state_name": "second", "conditions": conditions}]},
        {"name": "second"},
    ]))
    .await;
    run(&node, 1).await;

    assert_eq!(
        run(&node, 2).await,
        step(
            "attempt_transition_step",
            "failed",
            "Failed to transition index [index=logs]"
        )
    );
    assert_eq!(explain(&node).await["info"]["cause"], "closed");
    for seconds in 3..6 {
        run(&node, seconds).await;
    }
    node.server.post("/logs/_open").await.assert_status_ok();
    run(&node, 6).await;
    assert_eq!(
        explain(&node).await["transition_to"],
        Value::Null,
        "the policy has failed after 3 retries"
    );
}

#[rstest]
#[case::close(json!({"close": {}}), "attempt_close", "Failed to close index [index=logs]")]
#[case::open(json!({"open": {}}), "attempt_open", "Failed to open index [index=logs]")]
#[case::read_only(
    json!({"read_only": {}}), "set_read_only", "Failed to set index to read-only [index=logs]"
)]
#[case::read_write(
    json!({"read_write": {}}), "set_read_write", "Failed to set index to read-write [index=logs]"
)]
#[case::replica_count(
    json!({"replica_count": {"number_of_replicas": 1}}),
    "attempt_set_replica_count", "Failed to set number_of_replicas to 1 [index=logs]"
)]
#[case::index_priority(
    json!({"index_priority": {"priority": 7}}),
    "attempt_set_index_priority", "Failed to set index priority to 7 [index=logs]"
)]
#[case::force_merge(
    json!({"force_merge": {"max_num_segments": 1}}),
    "attempt_set_read_only", "Failed to set index to read-only [index=logs]"
)]
#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_action_is_tried_again_and_then_fails(
    #[case] mut action: Value,
    #[case] name: &str,
    #[case] message: &str,
) {
    action["retry"] = json!({"count": 1, "delay": "1s"});
    let node = managed(state(&json!([action]))).await;
    change(&node, json!({"index.blocks.read_only": true})).await;

    for (seconds, failed) in [(1, false), (2, true)] {
        assert_eq!(run(&node, seconds).await, step(name, "failed", message));
        let explained = explain(&node).await;
        assert_eq!(
            explained["info"]["cause"],
            "index [logs] blocked by: [FORBIDDEN/5/index read-only (api)];"
        );
        assert_eq!(explained["action"]["consumed_retries"], 1);
        assert_eq!(explained["action"]["failed"], failed, "{explained}");
    }
}

/// Runs ISM until the step `wait_for_force_merge` is no longer waiting; answers how it ended.
async fn merged(node: &Node) -> (String, String, String) {
    for seconds in 3..500 {
        let ran = run(node, seconds).await;
        if ran.1 != "condition_not_met" {
            return ran;
        }
        assert_eq!(
            ran,
            step(
                "wait_for_force_merge",
                "condition_not_met",
                "Waiting for force merge to complete [index=logs]"
            )
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the force merge never ended");
}

async fn segments(node: &Node) -> usize {
    let listed: Value = node
        .server
        .get("/_cat/segments/logs?format=json")
        .await
        .json();
    listed.as_array().unwrap().len()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_force_merge_stops_the_writes_merges_and_waits_for_the_end() {
    let node = managed(state(
        &json!([{"force_merge": {"max_num_segments": 1}}, {"read_write": {}}]),
    ))
    .await;
    assert_eq!(segments(&node).await, 2);

    assert_eq!(
        run(&node, 1).await,
        step(
            "attempt_set_read_only",
            "completed",
            "Successfully set index to read-only [index=logs]"
        )
    );
    assert_eq!(setting(&node, "index.blocks.write").await, "true");
    assert_eq!(
        run(&node, 2).await,
        step(
            "attempt_call_force_merge",
            "completed",
            "Successfully called force merge [index=logs]"
        )
    );
    assert_eq!(
        explain(&node).await["action"]["action_properties"],
        json!({"max_num_segments": 1})
    );
    assert_eq!(
        merged(&node).await,
        step(
            "wait_for_force_merge",
            "completed",
            "Successfully confirmed segments force merged [index=logs]"
        )
    );
    assert_eq!(segments(&node).await, 1);

    assert_eq!(run(&node, 600).await.0, "set_read_write");
    assert_eq!(
        explain(&node).await["action"]["action_properties"],
        Value::Null
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_force_merge_of_a_closed_index_fails_with_the_reason() {
    let node = managed(state(
        &json!([{"close": {}}, {"retry": {"count": 0}, "force_merge": {"max_num_segments": 1}}]),
    ))
    .await;
    for seconds in 1..3 {
        run(&node, seconds).await;
    }
    run(&node, 3).await;

    let (_, status, message) = merged(&node).await;

    assert_eq!(status, "failed");
    assert_eq!(message, "Failed to force merge [index=logs]");
    assert_eq!(explain(&node).await["info"]["cause"], "closed");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_action_past_its_timeout_fails_the_policy() {
    let node = managed(state(
        &json!([{"timeout": "1m", "retry": {"count": 9, "delay": "0ms"}, "close": {}}]),
    ))
    .await;
    change(&node, json!({"index.blocks.read_only": true})).await;

    for seconds in [1, 61] {
        assert_eq!(run(&node, seconds).await.1, "failed");
        assert_eq!(explain(&node).await["action"]["failed"], false);
    }
    assert_eq!(
        run(&node, 62).await,
        step("attempt_close", "timed_out", "Action timed out")
    );
    assert_eq!(explain(&node).await["action"]["failed"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_index_cannot_be_put_under_a_policy() {
    let node = managed(state(&json!([]))).await;
    node.server.put("/shut").await.assert_status_ok();
    node.server.post("/shut/_close").await.assert_status_ok();

    let added: Value = node
        .server
        .post("/_plugins/_ism/add/shut")
        .json(&json!({"policy_id": "p"}))
        .await
        .json();

    assert_eq!(added["updated_indices"], 0, "{added}");
    assert_eq!(added["failed_indices"][0]["reason"], "This index is closed");
}
