//! ISM on a data stream (ADR 0130): each backing index rolls the stream over and is deleted in its turn. The states and
//! messages are those the plugin of OpenSearch 3.10.1 showed for the same policies.

use serde_json::{Value, json};

use crate::{Node, ism::tick, node};

const NOW: i64 = 1_700_000_000_000;

/// The stream `web-a` with one document, and a policy `web` with `states` for the streams `web-*`.
async fn managed(states: Value) -> Node {
    let node = node().await;
    let policy = json!({"policy": {
        "description": "d", "default_state": "first", "states": states,
        "ism_template": {"index_patterns": ["web-*"]},
    }});
    let template = json!({"index_patterns": ["web-*"], "data_stream": {}});
    for (path, body) in [
        ("/_plugins/_ism/policies/web", policy),
        ("/_index_template/web", template),
        ("/web-a/_create/1?refresh=true", json!({"@timestamp": 1})),
    ] {
        let answer = node.server.put(path).json(&body).await;
        answer.assert_status_success();
    }
    node
}

/// What the plugin explains of generation `number`.
async fn explained(node: &Node, number: u32) -> Value {
    let index = format!(".ds-web-a-{number:06}");
    let path = format!("/_plugins/_ism/explain/{index}");
    let explained: Value = node.server.get(&path).await.json();
    explained[&index].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_rolls_a_stream_over_and_deletes_its_old_backing_indices() {
    let node = managed(json!([
        {"name": "first", "actions": [{"rollover": {"min_doc_count": 1}}],
         "transitions": [{"state_name": "gone", "conditions": {"min_rollover_age": "1s"}}]},
        {"name": "gone", "actions": [{"delete": {}}]},
    ]))
    .await;

    tick(&node, NOW).await;
    tick(&node, NOW + 1000).await;
    let rolled = explained(&node, 1).await;
    assert_eq!(rolled["policy_id"], "web");
    assert_eq!(rolled["rolled_over"], true, "{rolled}");
    assert_eq!(rolled["rolled_over_index_name"], ".ds-web-a-000002");
    assert_eq!(
        rolled["info"],
        json!({
            "message": "Successfully rolled over data stream [data_stream=web-a index=.ds-web-a-000001]",
            "conditions": {"min_doc_count": {"condition": 1, "current": 1}},
        })
    );

    tick(&node, NOW + 3000).await;
    assert_eq!(explained(&node, 1).await["transition_to"], "gone");
    tick(&node, NOW + 4000).await;

    let shown: Value = node.server.get("/_data_stream/web-a").await.json();
    let stream = &shown["data_streams"][0];
    assert_eq!(stream["generation"], 2);
    assert_eq!(stream["indices"][0]["index_name"], ".ds-web-a-000002");
    let next = explained(&node, 2).await;
    assert_eq!(next["state"]["name"], "first");
    assert_eq!(
        next["info"]["message"],
        "Pending rollover of index [index=.ds-web-a-000002]"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_cannot_delete_the_index_that_takes_the_writes() {
    let node = managed(json!([
        {"name": "first", "actions": [{"retry": {"count": 1, "delay": "1s"}, "delete": {}}]},
    ]))
    .await;

    tick(&node, NOW).await;
    tick(&node, NOW + 1000).await;

    let failed = explained(&node, 1).await;
    assert_eq!(failed["step"]["name"], "attempt_delete", "{failed}");
    assert_eq!(failed["step"]["step_status"], "failed");
    assert_eq!(failed["action"]["consumed_retries"], 1);
    assert_eq!(
        failed["info"],
        json!({
            "message": "Failed to delete index [index=.ds-web-a-000001]",
            "cause": "index [.ds-web-a-000001] is the write index for data stream [web-a] and cannot be deleted",
        })
    );
}
