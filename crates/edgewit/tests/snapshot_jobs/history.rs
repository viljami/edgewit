//! The history of what policies did (ADR 0461). The steps are those that OpenSearch 3.10.1 keeps for the same policies.

use serde_json::{Value, json};

use crate::{
    Node,
    ism::{NOW, tick},
    node,
};

const HISTORY: &str = ".opendistro-ism-managed-index-history-";
const DAY: i64 = 86_400_000;

/// What it has about `index`, from the first step.
async fn steps(node: &Node, index: &str) -> Vec<Value> {
    let path = format!("/{HISTORY}*/_refresh?expand_wildcards=all");
    node.server.post(&path).await.assert_status_ok();
    let path = format!("/{HISTORY}*/_search?expand_wildcards=all");
    let body = json!({
        "size": 100,
        "sort": "managed_index_meta_data.history_timestamp",
        "query": {"term": {"managed_index_meta_data.index.raw": index}},
    });
    let found: Value = node.server.post(&path).json(&body).await.json();
    let hits = found["hits"]["hits"].as_array().unwrap().iter();
    hits.map(|hit| hit["_source"]["managed_index_meta_data"].clone())
        .collect()
}

/// `step` without what differs from run to run.
fn alike(mut step: Value) -> Value {
    for name in [
        "index",
        "index_uuid",
        "index_creation_date",
        "policy_id",
        "policy_seq_no",
        "policy_primary_term",
        "history_timestamp",
    ] {
        assert!(step.as_object_mut().unwrap().remove(name).is_some());
    }
    for name in ["state", "action", "step"] {
        if let Some(part) = step.get_mut(name).and_then(Value::as_object_mut) {
            assert!(part.remove("start_time").is_some());
        }
    }
    if let Some(at) = step.pointer_mut("/action/last_retry_time") {
        *at = json!(at.as_i64().unwrap().min(1));
    }
    step
}

/// Gives the index `name` a policy of its own, whose first state has these `actions` and `transitions`; `more` states
/// follow.
async fn managed(node: &Node, name: &str, (actions, transitions): (Value, Value), more: &[Value]) {
    let first = json!({"name": "a", "actions": actions, "transitions": transitions});
    let mut states = vec![first];
    states.extend_from_slice(more);
    let policy = json!({"policy": {"description": "d", "default_state": "a", "states": states}});
    let path = format!("/_plugins/_ism/policies/{name}");
    let made = node.server.put(&path).json(&policy).await;
    made.assert_status(axum::http::StatusCode::CREATED);
    node.server
        .put(&format!("/{name}"))
        .await
        .assert_status_ok();
    let path = format!("/_plugins/_ism/add/{name}");
    let body = json!({"policy_id": name});
    node.server.post(&path).json(&body).await.assert_status_ok();
}

fn no_retry() -> Value {
    json!({"consumed_retries": 0, "failed": false})
}

fn initialized(policy: &str) -> Value {
    json!({
        "info": {"message": format!("Successfully initialized policy: {policy}")},
        "retry_info": no_retry(), "state": {"name": "a"},
    })
}

/// A step that ended well.
fn done((state, action, step): (&str, &str, &str), message: &str) -> Value {
    json!({
        "action": {"consumed_retries": 0, "failed": false, "index": 0, "last_retry_time": 0, "name": action},
        "info": {"message": message}, "retry_info": no_retry(), "state": {"name": state},
        "step": {"name": step, "step_status": "completed"},
    })
}

/// Runs ISM `count` times after `from`.
async fn run(node: &Node, from: i64, count: i64) {
    for second in 1..=count {
        tick(node, from + second * 1000).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_step_is_kept_up_to_the_end_of_the_index() {
    let node = node().await;
    let last = json!({"name": "b", "actions": [{"delete": {}}], "transitions": []});
    let first = (
        json!([{"replica_count": {"number_of_replicas": 0}}]),
        json!([{"state_name": "b"}]),
    );
    managed(&node, "hd", first, &[last]).await;
    run(&node, NOW, 8).await;

    assert_eq!(node.server.get("/hd").await.status_code(), 404);
    let steps = steps(&node, "hd").await;
    assert_eq!(steps[0]["history_timestamp"], NOW + 1000);
    assert_eq!(steps[0]["policy_id"], "hd");
    let steps: Vec<Value> = steps.into_iter().map(alike).collect();
    let set = ("a", "replica_count", "attempt_set_replica_count");
    let deleted = ("b", "delete", "attempt_delete");
    let expected = [
        initialized("hd"),
        done(set, "Successfully set number_of_replicas to 0 [index=hd]"),
        json!({"info": {"message": "Transitioning to b [index=hd]"}, "retry_info": no_retry(), "transition_to": "b"}),
        done(deleted, "Successfully deleted index [index=hd]"),
    ];
    assert_eq!(steps, expected);
}

#[tokio::test(flavor = "multi_thread")]
async fn waiting_for_a_condition_is_no_news() {
    let node = node().await;
    let last = json!({"name": "b", "actions": [{"read_only": {}}], "transitions": []});
    let first = (
        json!([]),
        json!([{"state_name": "b", "conditions": {"min_doc_count": 2}}]),
    );
    managed(&node, "hw", first, &[last]).await;
    run(&node, NOW, 5).await;
    let waiting: Vec<Value> = steps(&node, "hw").await.into_iter().map(alike).collect();
    assert_eq!(waiting, [initialized("hw")]);

    let path = "/hw/_bulk?refresh=true";
    let lines = "{\"index\":{}}\n{\"a\":1}\n{\"index\":{}}\n{\"a\":2}\n";
    let sent = node.server.post(path).text(lines);
    let sent = sent.content_type("application/x-ndjson").await;
    sent.assert_status_ok();
    run(&node, NOW + DAY / 24, 8).await;
    let steps: Vec<Value> = steps(&node, "hw").await.into_iter().map(alike).collect();
    let read_only = ("b", "read_only", "set_read_only");
    let expected = [
        initialized("hw"),
        json!({"info": {"message": "Transitioning to b [index=hw]"}, "retry_info": no_retry(), "transition_to": "b"}),
        done(read_only, "Successfully set index to read-only [index=hw]"),
        json!({"policy_completed": true}),
    ];
    assert_eq!(steps, expected);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_is_kept_once_for_each_try() {
    let node = node().await;
    let retry = json!({"count": 1, "backoff": "constant", "delay": "1m"});
    let rollover = json!([{"retry": retry, "rollover": {"min_doc_count": 1}}]);
    managed(&node, "hf", (rollover, json!([])), &[]).await;
    for minute in 1..6 {
        run(&node, NOW + minute * 60_000, 2).await;
    }
    let steps: Vec<Value> = steps(&node, "hf").await.into_iter().map(alike).collect();
    let failed = |has_failed: bool| {
        json!({
            "action": {"consumed_retries": 1, "failed": has_failed, "index": 0, "last_retry_time": 1, "name": "rollover"},
            "info": {"message": "Missing rollover_alias index setting [index=hf]"},
            "retry_info": no_retry(), "rolled_over": false, "state": {"name": "a"},
            "step": {"name": "attempt_rollover", "step_status": "failed"},
        })
    };
    assert_eq!(steps, [initialized("hf"), failed(false), failed(true)]);
}
