//! Search backpressure (ADR 0449) on a node that searches: what the client of a stopped search hears, and what the node
//! counts. The limits are so low that the first look stops the search. The answers are those of OpenSearch 3.10.1.

mod common;
#[path = "common/slow.rs"]
mod slow;

use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

/// A node with the documents of the slow search, which stops what runs when it looks: the whole search or its part.
async fn filled(limited: &str, mode: &str) -> AppServer {
    let server = server();
    let documents = server
        .post("/slow/_bulk?refresh=true")
        .content_type("application/x-ndjson");
    documents
        .bytes(slow::documents().into())
        .await
        .assert_status_ok();
    let settings = json!({"transient": {"search_backpressure": {
        "mode": mode,
        "node_duress": {"cpu_threshold": 0, "num_successive_breaches": 1},
        limited: {"total_heap_percent_threshold": 0, "elapsed_time_millis_threshold": 100},
    }}});
    let set = server.put("/_cluster/settings").json(&settings).await;
    set.assert_status_ok();
    server
}

/// The section of `kind` in the node's statistics.
async fn counted(server: &AppServer, kind: &str) -> Value {
    let stats: Value = server.get("/_nodes/stats/search_backpressure").await.json();
    let nodes = stats["nodes"].as_object().expect("nodes");
    let node = nodes.values().next().expect("a node");
    node["search_backpressure"][kind].clone()
}

#[rstest]
#[case::search("search_task", "/slow/_search", "")]
#[case::part("search_shard_task", "/slow/_search", "")]
#[case::one_of_several("search_task", "/slow/_msearch", "{}\n")]
#[tokio::test]
async fn a_search_that_takes_too_long_is_stopped(
    #[case] kind: &str,
    #[case] path: &str,
    #[case] header: &str,
) {
    let server = filled(kind, "enforced").await;
    let before = counted(&server, kind).await["completion_count"].clone();
    let body = format!("{header}{}\n", slow::search(&json!({})));
    let sent = server.post(path).content_type("application/x-ndjson");
    let answer: Value = sent.bytes(body.into()).await.json();
    let answer = if header.is_empty() {
        &answer
    } else {
        &answer["responses"][0]
    };
    assert_eq!(answer["status"], 500);
    let cause = &answer["error"]["root_cause"][0];
    assert_eq!(cause["type"], "task_cancelled_exception");
    let reason = cause["reason"].as_str().expect("a reason");
    let start = "cancelled task with reason: elapsed time exceeded [";
    assert!(
        reason.starts_with(start) && reason.ends_with(" >= 100ms]"),
        "{reason}"
    );
    let counted = counted(&server, kind).await;
    let stats = json!({"cancellation_count": 1, "cancellation_limit_reached_count": 0});
    assert_eq!(counted["cancellation_stats"], stats);
    let trackers = &counted["resource_tracker_stats"];
    assert_eq!(trackers["elapsed_time_tracker"]["cancellation_count"], 1);
    assert_eq!(counted["completion_count"], before, "it did not complete");
}

#[tokio::test]
async fn the_searches_that_ran_are_counted() {
    let server = filled("search_task", "monitor_only").await;
    for _ in 0..3 {
        let search = server.get("/slow/_search?request_cache=false").await;
        search.assert_status_ok();
    }
    for kind in ["search_task", "search_shard_task"] {
        assert_eq!(
            counted(&server, kind).await["completion_count"],
            3,
            "{kind}"
        );
    }
}
