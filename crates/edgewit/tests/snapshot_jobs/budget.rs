//! The disk budget of a policy (ADR 0165): the oldest indices go, and the one that is written to stays.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{Node, ism::tick, node};

const NOW: i64 = 1_700_000_000_000;

/// A policy that deletes an index on `condition`, for the indices `day-*`.
fn policy(condition: &Value) -> Value {
    json!({"policy": {
        "description": "d", "default_state": "kept",
        "states": [
            {"name": "kept", "transitions": [{"state_name": "gone", "conditions": condition}]},
            {"name": "gone", "actions": [{"delete": {}}]},
        ],
        "ism_template": {"index_patterns": ["day-*"]},
    }})
}

/// Four daily indices of a document each, and the bytes of the largest.
async fn four_days(node: &Node, condition: &Value) -> u64 {
    let stored = node.server.put("/_plugins/_ism/policies/days");
    let stored = stored.json(&policy(condition)).await;
    stored.assert_status_success();
    for day in 1..=4 {
        let path = format!("/day-{day}/_doc/1?refresh=true");
        let written = node.server.put(&path).json(&json!({"day": day})).await;
        written.assert_status_success();
    }
    node.parts().0.sizes().into_values().max().unwrap_or(0)
}

/// The indices `day-*` that are left.
async fn left(node: &Node) -> Vec<String> {
    let shown: Value = node.server.get("/day-*").await.json();
    shown.as_object().unwrap().keys().cloned().collect()
}

async fn explained(node: &Node, index: &str) -> Value {
    let path = format!("/_plugins/_ism/explain/{index}");
    let explained: Value = node.server.get(&path).await.json();
    explained[index].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_oldest_indices_go_once_all_of_them_take_too_much() {
    let node = node().await;
    let sizes = four_days(&node, &json!({"max_total_size": "1tb"})).await;
    tick(&node, NOW).await;
    tick(&node, NOW + 1).await;
    let kept = explained(&node, "day-1").await;
    let shown = &kept["info"]["conditions"]["max_total_size"];
    assert_eq!(shown["condition"], "1tb", "{kept}");
    assert!(shown["current"].as_str().unwrap().ends_with('b'), "{kept}");
    assert_eq!(kept["step"]["step_status"], "condition_not_met", "{kept}");

    // Room for two and a half.
    let node = super::node().await;
    four_days(
        &node,
        &json!({"max_total_size": format!("{}b", sizes * 5 / 2)}),
    )
    .await;
    for step in 0..6 {
        tick(&node, NOW + step).await;
    }
    assert_eq!(left(&node).await, ["day-3", "day-4"]);
}

#[rstest]
#[case::enough("1gb", 1 << 30, &["day-1", "day-2", "day-3", "day-4"])]
#[case::a_byte_short("1gb", (1 << 30) - 1, &["day-2", "day-3", "day-4"])]
#[case::far_too_little("10%", 1, &["day-4"])]
#[tokio::test(flavor = "multi_thread")]
async fn the_oldest_indices_go_until_the_disk_has_space(
    #[case] least: &str,
    #[case] free: u64,
    #[case] expected: &[&str],
) {
    let mut node = node().await;
    node.free = Some(free);
    four_days(&node, &json!({"min_free_disk": least})).await;
    // The policy, the transition, the deletion.
    for step in 0..3 {
        tick(&node, NOW + step).await;
    }
    assert_eq!(left(&node).await, expected);
}

/// The stream's generations are one budget, and the newest takes the writes.
#[tokio::test(flavor = "multi_thread")]
async fn a_data_stream_keeps_its_write_index() {
    let mut node = node().await;
    node.free = Some(1);
    let mut policy = policy(&json!({"min_free_disk": "50%"}));
    policy["policy"]["ism_template"]["index_patterns"] = json!(["web*"]);
    let template = json!({"index_patterns": ["web*"], "data_stream": {}});
    for (path, body) in [
        ("/_plugins/_ism/policies/web", policy),
        ("/_index_template/web", template),
        ("/web/_create/1", json!({"@timestamp": 1})),
        ("/web-late/_create/1", json!({"@timestamp": 1})),
    ] {
        let answer = node.server.put(path).json(&body).await;
        answer.assert_status_success();
    }
    let rolled = node.server.post("/web/_rollover").await;
    rolled.assert_status_success();
    for step in 0..4 {
        tick(&node, NOW + step).await;
    }
    let shown: Value = node.server.get("/_data_stream").await.json();
    let generations: Vec<&Value> = shown["data_streams"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|stream| stream["indices"].as_array().unwrap())
        .map(|index| &index["index_name"])
        .collect();
    assert_eq!(generations, [".ds-web-000002", ".ds-web-late-000001"]);
}
