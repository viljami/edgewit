//! The tasks API with `wait_for_completion=false`, as OpenSearch 3.10.1 answers it.
//! <https://docs.opensearch.org/3.10/api-reference/tasks/>

use edgewit_e2e::{base_url, client};
use reqwest::Method;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    delete_by_query::index_with_documents,
};

/// The keys of a task, sorted.
fn keys(task: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = task
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

#[tokio::test]
async fn a_background_update_by_query_keeps_its_task_and_response() {
    let index = index_with_documents("tasks").await;

    let started = ok(
        "POST",
        &format!("/{index}/_update_by_query?wait_for_completion=false"),
        Some(r#"{"query":{"term":{"s":"a"}}}"#),
    )
    .await;
    let id = started["task"].as_str().unwrap().to_owned();
    let done = ok(
        "GET",
        &format!("/_tasks/{id}?wait_for_completion=true&timeout=30s"),
        None,
    )
    .await;

    assert_eq!(keys(&started), ["task"]);
    assert_eq!(done["completed"], true);
    let task = &done["task"];
    assert_eq!(
        keys(task),
        [
            "action",
            "cancellable",
            "cancelled",
            "description",
            "headers",
            "id",
            "node",
            "running_time_in_nanos",
            "start_time_in_millis",
            "status",
            "type"
        ]
    );
    assert_eq!(
        format!("{}:{}", task["node"].as_str().unwrap(), task["id"]),
        id
    );
    assert_eq!(task["type"], "transport");
    assert_eq!(task["action"], "indices:data/write/update/byquery");
    assert_eq!(task["description"], format!("update-by-query [{index}]"));
    assert_eq!(
        (&task["cancellable"], &task["cancelled"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(task["headers"], json!({}));
    assert_eq!(
        task["status"],
        json!({
            "total": 3, "updated": 3, "created": 0, "deleted": 0, "batches": 1, "version_conflicts": 0,
            "noops": 0, "retries": {"bulk": 0, "search": 0}, "throttled_millis": 0,
            "requests_per_second": -1.0, "throttled_until_millis": 0,
        })
    );
    let mut response = done["response"].clone();
    assert!(response["took"].is_u64(), "{response}");
    response.as_object_mut().unwrap().remove("took");
    assert_eq!(
        response,
        json!({
            "timed_out": false, "total": 3, "updated": 3, "created": 0, "deleted": 0, "batches": 1,
            "version_conflicts": 0, "noops": 0, "retries": {"bulk": 0, "search": 0}, "throttled": "0s",
            "throttled_millis": 0, "requests_per_second": -1.0, "throttled_until": "0s",
            "throttled_until_millis": 0, "failures": [],
        })
    );
}

#[tokio::test]
async fn a_background_request_on_a_missing_index_keeps_its_error() {
    let started = ok(
        "POST",
        "/tasks-missing-index/_delete_by_query?wait_for_completion=false",
        Some(r#"{"query":{"match_all":{}}}"#),
    )
    .await;
    let id = started["task"].as_str().unwrap();
    let done = ok(
        "GET",
        &format!("/_tasks/{id}?wait_for_completion=true"),
        None,
    )
    .await;

    assert_eq!(done["completed"], true);
    assert_eq!(done["error"]["type"], "index_not_found_exception");
    assert_eq!(
        done["error"]["reason"],
        "no such index [tasks-missing-index]"
    );
    assert!(done.get("response").is_none(), "{done}");
}

#[tokio::test]
async fn the_list_filters_by_action_and_shows_itself() {
    let none = ok("GET", "/_tasks?actions=indices:data/write/nothing*", None).await;
    let flat = ok(
        "GET",
        "/_tasks?actions=cluster:monitor/tasks/lists&group_by=none",
        None,
    )
    .await;

    assert_eq!(none, json!({"nodes": {}}));
    let tasks = flat["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 1, "{flat}");
    assert_eq!(tasks[0]["action"], "cluster:monitor/tasks/lists");
    assert_eq!(tasks[0]["cancellable"], false);
    assert!(tasks[0].get("description").is_none(), "{flat}");
}

#[tokio::test]
async fn task_ids_are_checked() {
    let malformed = refused("GET", "/_tasks/abc", None).await;
    let grouping = refused("GET", "/_tasks?group_by=x", None).await;

    assert_eq!(
        malformed,
        (
            400,
            "illegal_argument_exception".to_owned(),
            "malformed task id abc".to_owned()
        )
    );
    assert_eq!(
        grouping.2,
        "[group_by] must be one of [nodes], [parents] or [none] but was [x]"
    );
}

#[tokio::test]
async fn a_request_keeps_the_name_that_its_client_gave_it() {
    let index = index_with_documents("tasks-named").await;
    let named = |method, path: String| {
        client()
            .request(method, format!("{}{path}", base_url()))
            .header("X-Opaque-Id", "nightly-7")
    };

    let path = format!("/{index}/_update_by_query?wait_for_completion=false");
    let started = named(Method::POST, path).send().await.unwrap();
    let missing = named(Method::GET, "/no-such-index".to_owned());
    let missing = missing.send().await.unwrap();

    assert_eq!(started.headers()["X-Opaque-Id"], "nightly-7");
    assert_eq!(missing.headers()["X-Opaque-Id"], "nightly-7");
    let started: Value = started.json().await.unwrap();
    let id = started["task"].as_str().unwrap();
    let path = format!("/_tasks/{id}?wait_for_completion=true&timeout=30s");
    let done = ok("GET", &path, None).await;
    assert_eq!(done["task"]["headers"], json!({"X-Opaque-Id": "nightly-7"}));
}
