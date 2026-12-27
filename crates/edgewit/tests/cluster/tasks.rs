//! Background tasks in a cluster: a by-query or `_reindex` with `wait_for_completion=false` answers a task on the
//! coordinating node, every data node runs its part, and any node shows the merged result. The tasks API lists every
//! node's tasks.

use http::{Method, StatusCode};
use serde_json::Value;

use super::{Cluster, REPLICATED};

/// The task `path` started without waiting, read on node `at` once it is done.
async fn finished(cluster: &Cluster, start: usize, at: usize, path: &str, body: &str) -> Value {
    let (status, started) = cluster.call(start, Method::POST, path, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let id = started["task"].as_str().expect("task id").to_owned();
    let (status, task) = cluster
        .call(
            at,
            Method::GET,
            &format!("/_tasks/{id}?wait_for_completion=true&timeout=30s"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{task}");
    task
}

#[tokio::test(flavor = "multi_thread")]
async fn a_background_request_runs_on_every_node_and_any_node_reads_its_result() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(REPLICATED).await;
    let other = (coordinator + 1) % 3;

    let updated = finished(
        &cluster,
        coordinator,
        other,
        "/logs/_update_by_query?wait_for_completion=false&refresh=true",
        r#"{"query":{"range":{"n":{"gte":5}}}}"#,
    )
    .await;
    let copied = finished(
        &cluster,
        coordinator,
        coordinator,
        "/_reindex?wait_for_completion=false&refresh=true",
        r#"{"source":{"index":"logs","query":{"term":{"tag":"t0"}}},"dest":{"index":"copy"}}"#,
    )
    .await;
    let missing = finished(
        &cluster,
        coordinator,
        other,
        "/missing/_delete_by_query?wait_for_completion=false",
        r#"{"query":{"match_all":{}}}"#,
    )
    .await;

    assert_eq!(updated["completed"], true, "{updated}");
    assert_eq!(
        updated["task"]["action"], "indices:data/write/update/byquery",
        "{updated}"
    );
    assert_eq!(
        updated["task"]["description"], "update-by-query [logs]",
        "{updated}"
    );
    assert_eq!(
        (
            updated["response"]["total"].as_u64(),
            updated["response"]["updated"].as_u64()
        ),
        (Some(5), Some(5)),
        "{updated}"
    );
    let status = &updated["task"]["status"];
    assert_eq!(status["updated"], 5, "{updated}");
    assert_eq!(
        status["batches"], updated["response"]["batches"],
        "{updated}"
    );
    assert_eq!(
        (
            copied["response"]["total"].as_u64(),
            copied["response"]["created"].as_u64()
        ),
        (Some(4), Some(4)),
        "{copied}"
    );
    assert_eq!(
        copied["task"]["description"], "reindex from [logs] to [copy]",
        "{copied}"
    );
    for at in 0..3 {
        let count = cluster.get(at, "/copy/_count").await;
        assert_eq!(count["count"], 4, "node {at}: {count}");
    }
    assert_eq!(
        missing["error"]["type"], "index_not_found_exception",
        "{missing}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_background_request_is_refused_at_once() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(REPLICATED).await;

    let (status, refused) = cluster
        .call(
            coordinator,
            Method::POST,
            "/logs/_delete_by_query?wait_for_completion=false",
            Some(r#"{"query":{"bogus":{}}}"#),
        )
        .await;
    let listed = cluster.get(coordinator, "/_tasks?actions=indices:*").await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(listed["nodes"], serde_json::json!({}), "{listed}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_task_list_shows_every_node() {
    let cluster = Cluster::start().await;

    let listed = cluster
        .get(0, "/_tasks?actions=cluster:monitor/tasks/lists")
        .await;
    let local = cluster
        .get(
            0,
            "/_tasks?actions=cluster:monitor/tasks/lists&nodes=_local",
        )
        .await;
    let flat = cluster
        .get(
            1,
            "/_tasks?actions=cluster:monitor/tasks/lists&group_by=none",
        )
        .await;

    let nodes = cluster.nodes.len();
    assert_eq!(
        listed["nodes"].as_object().map(serde_json::Map::len),
        Some(nodes),
        "{listed}"
    );
    assert_eq!(
        local["nodes"].as_object().map(serde_json::Map::len),
        Some(1),
        "{local}"
    );
    assert_eq!(
        flat["tasks"].as_array().map(Vec::len),
        Some(nodes),
        "{flat}"
    );
}

/// The nodes that run a job share its rate, and a new one reaches all of them through any node.
#[tokio::test(flavor = "multi_thread")]
async fn a_rate_is_shared_by_the_nodes_and_changed_through_any() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(REPLICATED).await;
    let other = (coordinator + 1) % 3;
    let path =
        "/logs/_update_by_query?scroll_size=1&requests_per_second=0.75&wait_for_completion=false";
    let (_, started) = cluster.call(coordinator, Method::POST, path, None).await;
    let id = started["task"].as_str().expect("task id").to_owned();

    let parts = format!("/_tasks?parent_task_id={id}&detailed&group_by=none");
    let rates = |rate: f64| {
        move |listed: &Value| {
            let tasks = listed["tasks"].as_array().expect("tasks");
            let mut rates = tasks
                .iter()
                .map(|task| &task["status"]["requests_per_second"]);
            !tasks.is_empty() && rates.all(|found| *found == rate)
        }
    };
    cluster.wait(other, &parts, rates(0.25)).await;
    let rethrottle = |rate: &str| format!("/_reindex/{id}/_rethrottle?requests_per_second={rate}");
    let (status, answer) = cluster
        .call(other, Method::POST, &rethrottle("1.5"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    cluster.wait(other, &parts, rates(0.5)).await;
    cluster
        .call(other, Method::POST, &rethrottle("-1"), None)
        .await;

    let path = format!("/_tasks/{id}?wait_for_completion=true&timeout=30s");
    let done = cluster.get(other, &path).await;
    assert_eq!(done["response"]["updated"], 10, "{done}");
    assert_eq!(done["response"]["requests_per_second"], -1.0, "{done}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_waits_answers_with_the_rate_of_the_whole() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(REPLICATED).await;
    let path = "/logs/_update_by_query?requests_per_second=60";
    let (status, done) = cluster.call(coordinator, Method::POST, path, None).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["updated"], 10, "{done}");
    assert_eq!(done["requests_per_second"], 60.0, "{done}");
    // Ten documents at 20 a second for each of the three nodes.
    let throttled = done["throttled_millis"].as_u64().expect("millis");
    assert!((490..=500).contains(&throttled), "{done}");
}
