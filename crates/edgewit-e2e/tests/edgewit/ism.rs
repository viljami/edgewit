//! ISM policies running over time (ADR 0016), on a container of its own that steps managed indices every second:
//! the rollover action, a transition on the rolled-over index's age, and the delete action.

use std::time::Duration;

use reqwest::{Client, StatusCode};
use serde_json::{Value, json};

use crate::container::Container;

async fn send(
    client: &Client,
    method: &str,
    url: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = client.request(method.parse().unwrap(), url);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn ism_policy_rolls_over_and_then_deletes_the_old_index() {
    let container = Container::start(
        &[
            "-e",
            "EDGEWIT_ISM__JOB_INTERVAL_SECS=1",
            "-p",
            "127.0.0.1::9200",
        ],
        &[],
    )
    .await;
    assert_eq!(container.wait_for_root(9200).await, 200);
    let base = format!("http://127.0.0.1:{}", container.host_port(9200).await);
    let client = Client::new();
    let policy = json!({"policy": {
        "description": "roll over at one document, delete one second after",
        "default_state": "hot",
        "states": [
            {
                "name": "hot",
                "actions": [{"rollover": {"min_doc_count": 1}}],
                "transitions": [{"state_name": "gone", "conditions": {"min_rollover_age": "1s"}}],
            },
            {"name": "gone", "actions": [{"delete": {}}]},
        ],
        "ism_template": {"index_patterns": ["logs-*"], "priority": 1},
    }});
    let (status, body) = send(
        &client,
        "PUT",
        &format!("{base}/_plugins/_ism/policies/logs"),
        Some(policy),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let template = json!({
        "index_patterns": ["logs-*"],
        "template": {
            "settings": {"plugins.index_state_management.rollover_alias": "logs"},
            "mappings": {"properties": {"x": {"type": "long"}}},
        },
    });
    let (status, body) = send(
        &client,
        "PUT",
        &format!("{base}/_index_template/logs"),
        Some(template),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let first = json!({"aliases": {"logs": {"is_write_index": true}}});
    let (status, body) = send(&client, "PUT", &format!("{base}/logs-000001"), Some(first)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send(
        &client,
        "PUT",
        &format!("{base}/logs/_doc/1?refresh=true"),
        Some(json!({"x": 1})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let mut gone = false;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let (status, _) = send(&client, "GET", &format!("{base}/logs-000001"), None).await;
        if status == StatusCode::NOT_FOUND {
            gone = true;
            break;
        }
    }
    assert!(gone, "the rolled-over index is deleted");
    let (status, aliases) = send(&client, "GET", &format!("{base}/_alias/logs"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        aliases,
        json!({"logs-000002": {"aliases": {"logs": {"is_write_index": true}}}})
    );
    let (_, explained) = send(
        &client,
        "GET",
        &format!("{base}/_plugins/_ism/explain"),
        None,
    )
    .await;
    assert_eq!(explained["total_managed_indices"], 1, "{explained}");
    assert_eq!(explained["logs-000002"]["policy_id"], "logs", "{explained}");
    assert_eq!(
        explained["logs-000002"]["state"]["name"], "hot",
        "{explained}"
    );
}
