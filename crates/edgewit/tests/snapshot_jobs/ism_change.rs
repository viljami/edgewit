//! An index that changes its policy and one that is tried again, over the API (ADR 0307).

use serde_json::{Value, json};

use crate::{
    Node,
    ism::{NOW, explain, tick},
    node,
};

async fn put(node: &Node, id: &str, states: Value) {
    let first = states[0]["name"].clone();
    let policy = json!({"description": "d", "default_state": first, "states": states});
    let path = format!("/_plugins/_ism/policies/{id}");
    let answer = node
        .server
        .put(&path)
        .json(&json!({"policy": policy}))
        .await;
    answer.assert_status(axum::http::StatusCode::CREATED);
}

/// `POST _plugins/_ism/{path}/logs`, which changes the index.
async fn post(node: &Node, path: &str, body: &Value) {
    let path = format!("/_plugins/_ism/{path}/logs");
    let answer: Value = node.server.post(&path).json(body).await.json();
    assert_eq!(
        answer,
        json!({"updated_indices": 1, "failures": false, "failed_indices": []})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_index_goes_on_under_another_policy_and_after_a_failure() {
    let node = node().await;
    let waits = json!([{"state_name": "b", "conditions": {"min_state_age": "9d"}}]);
    put(
        &node,
        "slow",
        json!([{"name": "a", "transitions": waits}, {"name": "b"}]),
    )
    .await;
    let change = json!({"remove": {"alias": "nope", "must_exist": true}});
    let fails = json!([{"retry": {"count": 0}, "alias": {"actions": [change]}}]);
    let goes = json!([{"state_name": "b", "conditions": {"no_alias": true}}]);
    let states = json!([{"name": "a", "transitions": goes}, {"name": "b", "actions": fails}]);
    put(&node, "quick", states).await;
    post(&node, "add", &json!({"policy_id": "slow"})).await;
    tick(&node, NOW).await;
    tick(&node, NOW + 1000).await;
    let shown = explain(&node).await;
    assert_eq!(
        shown["info"]["message"],
        "Evaluating transition conditions [index=logs]"
    );

    post(&node, "change_policy", &json!({"policy_id": "quick"})).await;
    for run in 2..5 {
        tick(&node, NOW + run * 1000).await;
    }
    let shown = explain(&node).await;
    assert_eq!(
        (&shown["policy_id"], &shown["state"]["name"]),
        (&json!("quick"), &json!("b"))
    );
    assert_eq!(shown["action"]["failed"], true, "{shown}");

    post(&node, "retry", &json!({})).await;
    let shown = explain(&node).await;
    assert_eq!(shown["action"]["failed"], false, "{shown}");
    assert_eq!(
        shown["info"]["message"],
        "Pending retry of failed managed index"
    );
}
