//! Indexing pressure: the memory of the document writes in flight, its limit and what `_nodes/stats` shows of it. The
//! 429 itself needs a node with a tiny limit: `tests/edgewit/overload.rs` compares it with a real OpenSearch.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// `indexing_pressure.memory` of the one node.
async fn memory() -> Value {
    let answer = ok("GET", "/_nodes/stats/indexing_pressure", None).await;
    let node = answer["nodes"]
        .as_object()
        .and_then(|nodes| nodes.values().next());
    node.unwrap_or_else(|| panic!("{answer}"))["indexing_pressure"]["memory"].clone()
}

fn keys(section: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = section
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

#[tokio::test]
async fn nodes_stats_count_the_bytes_of_document_writes() {
    let index = unique_name("pressure");
    put_index(&index, None).await;
    let before = memory().await;
    let body = json!({"text": "x".repeat(10_000)}).to_string();
    let (status, answer) = call("PUT", &format!("/{index}/_doc/1"), Some(&body)).await;
    assert_eq!(status.as_u16(), 201, "{answer}");
    let after = memory().await;
    delete_index_quietly(&index).await;

    let sizes = [
        "all_in_bytes",
        "combined_coordinating_and_primary_in_bytes",
        "coordinating_in_bytes",
        "primary_in_bytes",
        "replica_in_bytes",
    ];
    assert_eq!(keys(&after), ["current", "limit_in_bytes", "total"]);
    assert_eq!(keys(&after["current"]), sizes);
    let rejections = [
        "all_in_bytes",
        "combined_coordinating_and_primary_in_bytes",
        "coordinating_in_bytes",
        "coordinating_rejections",
        "primary_in_bytes",
        "primary_rejections",
        "replica_in_bytes",
        "replica_rejections",
    ];
    assert_eq!(keys(&after["total"]), rejections);
    assert!(after["limit_in_bytes"].as_u64() > Some(1 << 20), "{after}");
    for size in [
        "all_in_bytes",
        "combined_coordinating_and_primary_in_bytes",
        "coordinating_in_bytes",
    ] {
        let count = |stats: &Value| stats["total"][size].as_u64().expect("a count");
        assert!(
            count(&after) >= count(&before) + 10_000,
            "{size}: {before} {after}"
        );
    }
}

#[tokio::test]
async fn the_limit_is_among_the_default_settings() {
    let path = "/_cluster/settings?include_defaults=true&flat_settings=true";
    let settings = ok("GET", path, None).await;
    assert_eq!(
        settings["defaults"]["indexing_pressure.memory.limit"],
        "10%"
    );
}

#[rstest]
#[case::a_size("persistent", json!("20%"))]
#[case::transient("transient", json!("20%"))]
#[case::a_reset("persistent", Value::Null)]
#[case::nonsense("persistent", json!("lots"))]
#[tokio::test]
async fn the_limit_of_a_running_node_cannot_be_changed(
    #[case] section: &str,
    #[case] value: Value,
) {
    let body = json!({section: {"indexing_pressure.memory.limit": value}}).to_string();
    let (status, answer) = call("PUT", "/_cluster/settings", Some(&body)).await;

    let error = json!({
        "type": "settings_exception",
        "reason": format!("{section} setting [indexing_pressure.memory.limit], not dynamically updateable"),
    });
    let mut expected = json!({"error": error, "status": 400});
    expected["error"]["root_cause"] = json!([error]);
    assert_eq!(status.as_u16(), 400);
    assert_eq!(answer, expected);
}
