//! The queue of searches: its settings and what `_nodes/stats` shows of it. The 429 itself needs a node with a tiny
//! queue: `tests/edgewit/overload.rs` compares it with a real OpenSearch.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/thread-pool-settings/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const QUEUE_SIZE: &str = "thread_pool.search.queue_size";

const DEFAULTS: &str = "/_cluster/settings?include_defaults=true&flat_settings=true";

/// `thread_pool.search` of the one node.
async fn pool() -> Value {
    let answer = ok("GET", "/_nodes/stats/thread_pool", None).await;
    let node = answer["nodes"]
        .as_object()
        .and_then(|nodes| nodes.values().next());
    node.unwrap_or_else(|| panic!("{answer}"))["thread_pool"]["search"].clone()
}

#[tokio::test]
async fn nodes_stats_count_the_searches() {
    let index = unique_name("queue");
    put_index(&index, None).await;
    let before = pool().await;
    for _ in 0..3 {
        ok("GET", &format!("/{index}/_search"), None).await;
    }
    let after = pool().await;
    delete_index_quietly(&index).await;

    let mut keys: Vec<&str> = after
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    let expected = [
        "active",
        "completed",
        "largest",
        "queue",
        "rejected",
        "threads",
        "total_wait_time_in_nanos",
    ];
    assert_eq!(keys, expected);
    let count = |stats: &Value, key: &str| stats[key].as_u64().expect("a count");
    assert!(
        count(&after, "completed") >= count(&before, "completed") + 3,
        "{before} {after}"
    );
    assert!(count(&after, "largest") >= 1, "{after}");
    assert!(count(&after, "threads") >= 1, "{after}");
}

#[tokio::test]
async fn the_pool_size_is_among_the_default_settings() {
    let defaults = ok("GET", DEFAULTS, None).await["defaults"].clone();
    let size = defaults["thread_pool.search.size"].as_str();
    assert!(
        size.and_then(|size| size.parse::<usize>().ok()) >= Some(2),
        "{size:?}"
    );
}

#[tokio::test]
async fn the_queue_size_is_changed_and_reset() {
    let set = |value: Value| json!({"transient": {QUEUE_SIZE: value}}).to_string();
    let put = "/_cluster/settings?flat_settings=true";
    let changed = ok("PUT", put, Some(&set(json!(900)))).await;
    let shown = ok("GET", put, None).await;
    let reset = ok("PUT", put, Some(&set(Value::Null))).await;
    // A setting that is set is not among the defaults, so this belongs here and not in a test that runs beside it.
    let defaults = ok("GET", DEFAULTS, None).await["defaults"].clone();

    let answer =
        |transient: Value| json!({"acknowledged": true, "persistent": {}, "transient": transient});
    assert_eq!(changed, answer(json!({QUEUE_SIZE: "900"})));
    assert_eq!(shown["transient"][QUEUE_SIZE], "900");
    assert_eq!(reset, answer(json!({})));
    assert!(defaults[QUEUE_SIZE].is_string(), "{defaults}");
}

#[rstest]
#[case::text("many")]
#[case::fraction("1.5")]
#[case::past_an_int("99999999999")]
#[tokio::test]
async fn a_queue_size_that_is_no_int_is_refused(#[case] value: &str) {
    let body = json!({"persistent": {QUEUE_SIZE: value}}).to_string();
    let (status, answer) = call("PUT", "/_cluster/settings", Some(&body)).await;

    let reason = format!("Failed to parse value [{value}] for setting [{QUEUE_SIZE}]");
    let expected = json!({
        "error": {
            "root_cause": [{"type": "illegal_argument_exception", "reason": reason}],
            "type": "illegal_argument_exception",
            "reason": reason,
            "caused_by": {
                "type": "number_format_exception",
                "reason": format!("For input string: \"{value}\""),
            },
        },
        "status": 400,
    });
    assert_eq!(status.as_u16(), 400);
    assert_eq!(answer, expected);
}

#[rstest]
#[case::persistent("persistent", json!(3))]
#[case::transient("transient", json!(3))]
#[case::a_reset("persistent", Value::Null)]
#[tokio::test]
async fn the_size_of_a_running_pool_cannot_be_changed(#[case] section: &str, #[case] value: Value) {
    let body = json!({section: {"thread_pool.search.size": value}}).to_string();
    let (status, answer) = call("PUT", "/_cluster/settings", Some(&body)).await;

    let error = json!({
        "type": "settings_exception",
        "reason": format!("{section} setting [thread_pool.search.size], not dynamically updateable"),
    });
    let mut expected = json!({"error": error, "status": 400});
    expected["error"]["root_cause"] = json!([error]);
    assert_eq!(status.as_u16(), 400);
    assert_eq!(answer, expected);
}
