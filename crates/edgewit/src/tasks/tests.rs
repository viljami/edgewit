//! Tasks: the registry, and the API through the router with real by-query and reindex requests.

use std::sync::Arc;

use axum::http::StatusCode;
use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{Detail, KEPT, Tasks};

#[test]
fn a_finished_task_keeps_its_result_or_is_forgotten() {
    let tasks = Tasks::new("node-a");
    let kept = tasks.start("indices:data/write/reindex", "reindex".to_owned(), true);
    let forgotten = tasks.start("indices:data/write/reindex", "reindex".to_owned(), true);

    tasks.finish(kept.id, Some(Ok(json!({"total": 1}))));
    tasks.finish(forgotten.id, None);

    let found = tasks.get(kept.id).expect("kept");
    assert_eq!(found["completed"], true);
    assert_eq!(found["response"], json!({"total": 1}));
    assert_eq!(found["task"]["node"], "node-a");
    assert!(!tasks.contains(forgotten.id));
    assert!(tasks.running(|_, _| true, Detail::Brief).is_empty());
}

#[test]
fn only_the_newest_results_are_kept() {
    let tasks = Tasks::new("node-a");
    let first = tasks.start("a", String::new(), true).id;
    tasks.finish(first, Some(Ok(json!({}))));
    for _ in 0..KEPT {
        let id = tasks.start("a", String::new(), true).id;
        tasks.finish(id, Some(Err(json!({"type": "x"}))));
    }

    assert!(!tasks.contains(first));
    assert!(tasks.contains(first + 1));
}

#[test]
fn a_cancel_reaches_only_running_cancellable_tasks_it_selects() {
    let tasks = Tasks::new("node-a");
    let work = tasks.start("indices:data/write/delete/byquery", String::new(), true);
    let other = tasks.start("indices:data/write/reindex", String::new(), true);
    let listing = tasks.start("cluster:monitor/tasks/lists", String::new(), false);

    let cancelled = tasks.cancel(None, |action, _| {
        action.ends_with("byquery") || action.contains("lists")
    });

    assert_eq!(cancelled.keys().copied().collect::<Vec<_>>(), [work.id]);
    assert_eq!(cancelled[&work.id]["cancelled"], true);
    assert!(work.progress.expect("progress").is_cancelled());
    assert!(!other.progress.expect("progress").is_cancelled());
    assert_eq!(listing.progress.map(|_| ()), None);
}

#[test]
fn a_cancel_by_number_reaches_that_task_alone() {
    let tasks = Tasks::new("node-a");
    let one = tasks.start("indices:data/write/reindex", String::new(), true);
    let other = tasks.start("indices:data/write/reindex", String::new(), true);

    let cancelled = tasks.cancel(Some(one.id), |_, _| true);

    assert_eq!(cancelled.keys().copied().collect::<Vec<_>>(), [one.id]);
    assert!(!other.progress.expect("progress").is_cancelled());
}

#[test]
fn a_part_shows_its_parent_and_a_cancel_selects_by_parent() {
    let tasks = Tasks::new("node-b");
    let part = tasks.start_under(
        "indices:data/write/reindex",
        String::new(),
        true,
        Some("node-a:7".to_owned()),
    );
    let alone = tasks.start("indices:data/write/reindex", String::new(), true);

    let cancelled = tasks.cancel(None, |_, parent| parent == Some("node-a:7"));

    assert_eq!(cancelled.keys().copied().collect::<Vec<_>>(), [part.id]);
    assert_eq!(cancelled[&part.id]["parent_task_id"], "node-a:7");
    assert!(!alone.progress.expect("progress").is_cancelled());
    let listed = tasks.running(|_, _| true, Detail::Brief);
    assert_eq!(listed[&alone.id].get("parent_task_id"), None);
}

#[test]
fn a_description_can_be_set_once_known() {
    let tasks = Tasks::new("node-a");
    let parent = tasks.start("indices:data/write/reindex", String::new(), true);

    tasks.describe(parent.id, "reindex from [a] to [b]".to_owned());

    let found = tasks.get(parent.id).expect("task");
    assert_eq!(found["task"]["description"], "reindex from [a] to [b]");
}

/// Tasks by node: a parent on `node-a` with a child on `node-a` and one on `node-b`, and an orphan part on `node-b`.
fn two_nodes() -> Value {
    json!({"nodes": {
        "node-a": {"name": "a", "tasks": {
            "node-a:1": {"node": "node-a", "id": 1},
            "node-a:2": {"node": "node-a", "id": 2, "parent_task_id": "node-a:1"},
        }},
        "node-b": {"name": "b", "tasks": {
            "node-b:5": {"node": "node-b", "id": 5, "parent_task_id": "node-a:1"},
            "node-b:6": {"node": "node-b", "id": 6, "parent_task_id": "node-c:9"},
        }},
    }})
}

#[test]
fn grouping_by_parents_puts_the_parts_of_every_node_under_their_parent() {
    let grouped = super::api::grouped(two_nodes(), "parents");

    assert_eq!(
        grouped,
        json!({"tasks": {
            "node-a:1": {"node": "node-a", "id": 1, "children": [
                {"node": "node-a", "id": 2, "parent_task_id": "node-a:1"},
                {"node": "node-b", "id": 5, "parent_task_id": "node-a:1"},
            ]},
            "node-b:6": {"node": "node-b", "id": 6, "parent_task_id": "node-c:9"},
        }})
    );
}

#[test]
fn grouping_by_none_lists_every_task_and_by_nodes_changes_nothing() {
    let none = super::api::grouped(two_nodes(), "none");
    let nodes = super::api::grouped(two_nodes(), "nodes");

    let ids: Vec<&Value> = none["tasks"]
        .as_array()
        .expect("list")
        .iter()
        .map(|task| &task["id"])
        .collect();
    assert_eq!(ids, [1, 2, 5, 6]);
    assert_eq!(nodes, two_nodes());
}

/// A server with index `items` holding three refreshed documents.
async fn server() -> (TestServer, TempDir) {
    let dir = tempfile::tempdir().expect("data dir");
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).expect("catalog")),
        dir.path(),
        15 << 20,
    );
    engine.recover().expect("recover");
    let server = TestServer::new(crate::app(Arc::new(engine)));
    server.put("/items").await.assert_status_ok();
    for id in ["1", "2", "3"] {
        server
            .put(&format!("/items/_doc/{id}?refresh=true"))
            .json(&json!({"k": format!("v{id}")}))
            .await
            .assert_status(StatusCode::CREATED);
    }
    (server, dir)
}

/// Starts `path` without waiting and answers the task once it is done.
async fn finished(server: &TestServer, path: &str, body: Value) -> Value {
    let started: Value = server.post(path).json(&body).await.json();
    let id = started["task"].as_str().expect("task id").to_owned();
    server
        .get(&format!(
            "/_tasks/{id}?wait_for_completion=true&timeout=10s"
        ))
        .await
        .json()
}

#[rstest]
#[case::delete("/items/_delete_by_query?wait_for_completion=false", json!({"query": {"match_all": {}}}), "indices:data/write/delete/byquery", "delete-by-query [items]", "deleted")]
#[case::update("/items/_update_by_query?wait_for_completion=false", json!({}), "indices:data/write/update/byquery", "update-by-query [items]", "updated")]
#[case::reindex("/_reindex?wait_for_completion=false", json!({"source": {"index": "items"}, "dest": {"index": "copy"}}), "indices:data/write/reindex", "reindex from [items] to [copy]", "created")]
#[tokio::test]
async fn a_background_request_keeps_its_response(
    #[case] path: &str,
    #[case] body: Value,
    #[case] action: &str,
    #[case] description: &str,
    #[case] counter: &str,
) {
    let (server, _dir) = server().await;

    let task = finished(&server, path, body).await;

    assert_eq!(task["completed"], true);
    assert_eq!(task["task"]["action"], action);
    assert_eq!(task["task"]["description"], description);
    assert_eq!(task["task"]["cancellable"], true);
    assert_eq!(task["task"]["cancelled"], false);
    assert_eq!(task["task"]["status"]["total"], 3);
    assert_eq!(task["task"]["status"][counter], 3);
    assert_eq!(task["response"]["total"], 3);
    assert_eq!(task["response"][counter], 3);
    assert_eq!(task["response"]["throttled"], "0s");
    assert_eq!(task["response"]["failures"], json!([]));
}

#[tokio::test]
async fn a_background_request_that_fails_keeps_its_error() {
    let (server, _dir) = server().await;

    let task = finished(
        &server,
        "/missing/_delete_by_query?wait_for_completion=false",
        json!({"query": {"match_all": {}}}),
    )
    .await;

    assert_eq!(task["completed"], true);
    assert_eq!(task["error"]["type"], "index_not_found_exception");
    assert_eq!(task["error"]["reason"], "no such index [missing]");
}

#[rstest]
#[case::malformed("abc", 400, "malformed task id abc")]
#[case::no_number("node:", 400, "malformed task id node:")]
#[case::other_node(
    "nope:1",
    404,
    "task [nope:1] belongs to the node [nope] which isn't part of the cluster and there is no record of the task"
)]
#[tokio::test]
async fn a_task_this_node_does_not_know_is_an_error(
    #[case] id: &str,
    #[case] status: u16,
    #[case] reason: &str,
) {
    let (server, _dir) = server().await;

    let response = server.get(&format!("/_tasks/{id}")).await;

    assert_eq!(response.status_code().as_u16(), status);
    assert_eq!(response.json::<Value>()["error"]["reason"], reason);
}

#[tokio::test]
async fn an_unknown_number_on_this_node_is_not_found_and_cannot_be_cancelled() {
    let (server, _dir) = server().await;
    let listed: Value = server
        .get("/_tasks?actions=cluster:monitor/tasks/lists")
        .await
        .json();
    let node = listed["nodes"]
        .as_object()
        .expect("nodes")
        .keys()
        .next()
        .expect("node")
        .clone();
    let id = format!("{node}:999999");

    let got = server.get(&format!("/_tasks/{id}")).await;
    let cancelled: Value = server.post(&format!("/_tasks/{id}/_cancel")).await.json();

    got.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(
        got.json::<Value>()["error"]["reason"],
        format!("task [{id}] isn't running and hasn't stored its results")
    );
    assert_eq!(cancelled["nodes"], json!({}));
    assert_eq!(
        cancelled["node_failures"][0]["caused_by"]["reason"],
        format!("task [{id}] is not found")
    );
}

#[rstest]
#[case::nodes("nodes")]
#[case::parents("parents")]
#[case::none("none")]
#[tokio::test]
async fn the_list_shows_itself_in_each_grouping(#[case] group: &str) {
    let (server, _dir) = server().await;

    let listed: Value = server
        .get(&format!("/_tasks?actions=*lists&detailed&group_by={group}"))
        .await
        .json();
    let filtered: Value = server.get("/_tasks?actions=indices:*").await.json();

    let task = match group {
        "nodes" => {
            let node = listed["nodes"]
                .as_object()
                .expect("nodes")
                .values()
                .next()
                .expect("node");
            assert!(node["name"].is_string(), "{node}");
            node["tasks"]
                .as_object()
                .expect("tasks")
                .values()
                .next()
                .expect("task")
                .clone()
        }
        "parents" => listed["tasks"]
            .as_object()
            .expect("tasks")
            .values()
            .next()
            .expect("task")
            .clone(),
        _ => listed["tasks"][0].clone(),
    };
    assert_eq!(task["action"], "cluster:monitor/tasks/lists");
    assert_eq!(task["description"], "");
    assert_eq!(task["cancellable"], false);
    assert_eq!(filtered, json!({"nodes": {}}));
}

#[tokio::test]
async fn an_unknown_grouping_is_refused() {
    let (server, _dir) = server().await;

    let response = server.get("/_tasks?group_by=x").await;

    response.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(
        response.json::<Value>()["error"]["reason"],
        "[group_by] must be one of [nodes], [parents] or [none] but was [x]"
    );
}

#[tokio::test]
async fn a_request_that_waits_leaves_no_task_behind() {
    let (server, _dir) = server().await;

    let answer: Value = server
        .post("/items/_delete_by_query")
        .json(&json!({"query": {"match_all": {}}}))
        .await
        .json();
    let listed: Value = server.get("/_tasks?actions=indices:*").await.json();

    assert_eq!(answer["deleted"], 3);
    assert_eq!(listed, json!({"nodes": {}}));
}
