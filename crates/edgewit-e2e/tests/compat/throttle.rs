//! `requests_per_second` and `scroll_size` of the bulk jobs, `_rethrottle`, and `DELETE /_tasks/{id}`, as
//! OpenSearch 3.10.1 has them.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/reindex/>

use std::time::Duration;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::json;

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    ism_listed::told,
};

const TOO_SLOW: &str =
    "[requests_per_second] must be a float greater than 0. Use -1 to disable throttling.";

/// An index of ten documents.
async fn ten(name: &str) -> String {
    let index = unique_name(name);
    let settings = json!({"settings": {"number_of_shards": 1, "number_of_replicas": 0}});
    put_index(&index, Some(&settings)).await;
    let lines: Vec<String> = (0..10)
        .map(|n| format!("{{\"index\":{{\"_id\":\"{n}\"}}}}\n{{\"n\":{n}}}\n"))
        .collect();
    let path = format!("/{index}/_bulk?refresh=true");
    ok("POST", &path, Some(&lines.concat())).await;
    index
}

/// `INDEX` in `text` as `index`.
fn of(index: &str, text: &str) -> String {
    text.replace("INDEX", index)
}

const REINDEX: &str =
    r#"{"source": {"index": "INDEX", "size": 5}, "dest": {"index": "INDEX-copy"}}"#;
const ALL: &str = r#"{"query": {"match_all": {}}}"#;

#[rstest]
#[case::small_batches("/INDEX/_update_by_query?scroll_size=4", ALL, 3, 250)]
#[case::one_batch("/INDEX/_delete_by_query?scroll_size=10", ALL, 1, 250)]
#[case::enough_documents("/INDEX/_update_by_query?scroll_size=5&max_docs=5", ALL, 1, 0)]
#[case::reindex("/_reindex?refresh=false", REINDEX, 2, 250)]
#[tokio::test]
async fn a_job_waits_after_its_batches(
    #[case] path: &str,
    #[case] body: &str,
    #[case] batches: u64,
    #[case] waited: u64,
) {
    let index = ten("throttle").await;
    let path = format!("{}&requests_per_second=40", of(&index, path));
    let answer = ok("POST", &path, Some(&of(&index, body))).await;
    assert_eq!(answer["batches"], batches, "{answer}");
    assert_eq!(answer["requests_per_second"], 40.0);
    assert_eq!(answer["throttled_until_millis"], 0);
    // OpenSearch rounds each wait down by itself.
    let throttled = answer["throttled_millis"].as_u64().unwrap();
    assert!(
        (waited.saturating_sub(5)..=waited).contains(&throttled),
        "{answer}"
    );
    delete_index_quietly(&index).await;
    delete_index_quietly(&format!("{index}-copy")).await;
}

#[rstest]
#[case::no_number("requests_per_second=x", TOO_SLOW, Some("For input string: \"x\""))]
#[case::empty("requests_per_second=", TOO_SLOW, Some("empty String"))]
#[case::zero("requests_per_second=0", TOO_SLOW, None)]
#[case::negative("requests_per_second=-2", TOO_SLOW, None)]
#[case::size_no_number(
    "scroll_size=x",
    "Failed to parse int parameter [scroll_size] with value [x]",
    Some("For input string: \"x\"")
)]
#[case::size_zero(
    "scroll_size=0",
    "Validation Failed: 1: [size] cannot be [0] in a scroll context;",
    None
)]
#[case::size_negative(
    "scroll_size=-1",
    "[size] parameter cannot be negative, found [-1]",
    None
)]
#[tokio::test]
async fn a_rate_or_a_size_that_cannot_be_is_refused(
    #[case] parameter: &str,
    #[case] reason: &str,
    #[case] cause: Option<&str>,
    #[values("_update_by_query", "_delete_by_query")] endpoint: &str,
) {
    let index = ten("throttle-refused").await;
    let path = format!("/{index}/{endpoint}?{parameter}");
    let (status, answer) = call("POST", &path, Some(ALL)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let told = told(&answer["error"]);
    assert_eq!(told["reason"], reason);
    assert_eq!(told["cause"].as_str(), cause);
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn a_batch_is_no_larger_than_a_search_may_find() {
    let index = ten("throttle-large").await;
    let path = format!("/{index}/_update_by_query?scroll_size=10001");
    let (status, answer) = call("POST", &path, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["error"]["reason"], "all shards failed");
    assert_eq!(
        answer["error"]["root_cause"][0]["reason"],
        "Batch size is too large, size must be less than or equal to: [10000] but was [10001]. Scroll batch sizes cost \
         as much memory as result windows so they are controlled by the [index.max_result_window] index level setting."
    );
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::malformed("abc", "requests_per_second=5", "malformed task id abc", None)]
#[case::no_number(
    "abc:x",
    "requests_per_second=5",
    "malformed task id abc:x",
    Some("For input string: \"x\"")
)]
#[case::no_rate(
    "abc:1",
    "group_by=none",
    "requests_per_second is a required parameter",
    None
)]
#[case::bad_rate(
    "abc:1",
    "requests_per_second=x",
    TOO_SLOW,
    Some("For input string: \"x\"")
)]
#[case::bad_group(
    "abc:1",
    "requests_per_second=5&group_by=x",
    "[group_by] must be one of [nodes], [parents] or [none] but was [x]",
    None
)]
#[case::unknown(
    "abc:1",
    "requests_per_second=5&nope=1",
    "request [/PATH/abc:1/_rethrottle] contains unrecognized parameter: [nope]",
    None
)]
#[tokio::test]
async fn a_bad_rethrottle_is_refused(
    #[case] task: &str,
    #[case] query: &str,
    #[case] reason: &str,
    #[case] cause: Option<&str>,
    #[values("_reindex", "_update_by_query", "_delete_by_query")] endpoint: &str,
) {
    let path = format!("/{endpoint}/{task}/_rethrottle?{query}");
    let (status, answer) = call("POST", &path, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let told = told(&answer["error"]);
    assert_eq!(told["reason"], reason.replace("PATH", endpoint));
    assert_eq!(told["cause"].as_str(), cause);
}

/// Starts a job of five batches that would take 20 seconds, and waits until it waits.
async fn slow(index: &str) -> String {
    let path = format!(
        "/{index}/_update_by_query?scroll_size=2&requests_per_second=0.5&wait_for_completion=false"
    );
    let started = ok("POST", &path, None).await;
    let id = started["task"].as_str().unwrap().to_owned();
    for _ in 0..300 {
        let task = ok("GET", &format!("/_tasks/{id}"), None).await;
        let status = &task["task"]["status"];
        if status["throttled_until_millis"].as_u64() > Some(0) {
            assert_eq!(status["requests_per_second"], 0.5);
            assert_eq!(status["batches"], 1);
            return id;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the job does not wait");
}

#[tokio::test]
async fn a_running_job_gets_another_rate() {
    let index = ten("rethrottle").await;
    let id = slow(&index).await;
    let ask = async |query: &str| {
        let path = format!("/_update_by_query/{id}/_rethrottle?{query}");
        ok("POST", &path, None).await
    };

    let slower = ask("requests_per_second=0.25&group_by=none").await;
    let task = &slower["tasks"][0];
    assert_eq!(task["status"]["requests_per_second"], 0.25, "{slower}");
    assert_eq!(task["description"], format!("update-by-query [{index}]"));
    let free = ask("requests_per_second=-1").await;
    let node = id.split(':').next().unwrap();
    let task = &free["nodes"][node]["tasks"][&id];
    assert_eq!(task["status"]["requests_per_second"], -1.0, "{free}");

    let path = format!("/_tasks/{id}?wait_for_completion=true&timeout=10s");
    let done = ok("GET", &path, None).await;
    let response = &done["response"];
    let counts = [&response["updated"], &response["batches"]];
    assert_eq!(counts, [&json!(10), &json!(5)], "{done}");
    assert_eq!(response["requests_per_second"], -1.0);

    let gone = ask("requests_per_second=5").await;
    let missing = json!({"nodes": {}, "node_failures": [{
        "type": "failed_node_exception", "reason": format!("Failed node [{node}]"), "node_id": node,
        "caused_by": {
            "type": "resource_not_found_exception", "reason": format!("task [{id}] is missing"),
        },
    }]});
    assert_eq!(gone, missing);
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::rethrottle("/_reindex/no-such-node:1/_rethrottle?requests_per_second=5")]
#[case::cancel("/_tasks/no-such-node:1/_cancel")]
#[tokio::test]
async fn a_task_of_a_node_that_is_not_there(#[case] path: &str) {
    let answer = ok("POST", path, None).await;
    let expected = json!({"nodes": {}, "node_failures": [{
        "type": "failed_node_exception", "reason": "Failed node [no-such-node]", "node_id": "no-such-node",
        "caused_by": {
            "type": "no_such_node_exception", "reason": "No such node [no-such-node]", "node_id": "no-such-node",
        },
    }]});
    assert_eq!(answer, expected);
}

#[tokio::test]
async fn the_result_of_a_task_is_deleted_once_it_is_done() {
    let index = ten("task-deleted").await;
    let id = slow(&index).await;
    let path = format!("/_tasks/{id}");

    let (status, running) = call("DELETE", &path, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let reason = format!(
        "task [{id}] is still running and cannot be deleted; use the cancel tasks API to cancel running tasks"
    );
    let expected = json!({"type": "status_exception", "reason": reason});
    assert_eq!(told(&running["error"]), expected);

    ok("POST", &format!("/_tasks/{id}/_cancel"), None).await;
    let waited = format!("{path}?wait_for_completion=true&timeout=10s");
    let done = ok("GET", &waited, None).await;
    assert_eq!(done["response"]["canceled"], "by user request", "{done}");
    assert_eq!(done["response"]["batches"], 1);
    // OpenSearch stores the result a moment after it shows it.
    let mut deleted = call("DELETE", &path, None).await;
    for _ in 0..50 {
        if deleted.0 == StatusCode::OK {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        deleted = call("DELETE", &path, None).await;
    }
    assert_eq!(deleted, (StatusCode::OK, json!({"acknowledged": true})));

    let (status, missing) = call("DELETE", &path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let reason = format!("task [{id}] isn't running and hasn't stored its results");
    let expected = json!({"type": "resource_not_found_exception", "reason": reason});
    assert_eq!(told(&missing["error"]), expected);
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::get("GET")]
#[case::delete("DELETE")]
#[tokio::test]
async fn no_task_of_a_node_that_is_not_there(#[case] method: &str) {
    let (status, answer) = call(method, "/_tasks/no-such-node:1", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let expected = json!({
        "type": "resource_not_found_exception",
        "reason": "task [no-such-node:1] belongs to the node [no-such-node] which isn't part of the cluster and there \
                   is no record of the task",
        "cause": "task [no-such-node:1] isn't running and hasn't stored its results",
    });
    assert_eq!(told(&answer["error"]), expected);
}
