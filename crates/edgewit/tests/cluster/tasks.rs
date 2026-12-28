//! Background tasks in a cluster: a by-query or `_reindex` with `wait_for_completion=false` answers a task on the
//! coordinating node, every data node runs its part, and any node shows the merged result. The tasks API lists every
//! node's tasks.

use std::collections::BTreeSet;

use http::{HeaderMap, HeaderValue, Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use super::{Cluster, REPLICATED, SETTLE, slow};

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

#[rstest]
#[case::by_its_id(true)]
#[case::by_its_action(false)]
#[tokio::test(flavor = "multi_thread")]
async fn a_search_is_seen_and_stopped_from_any_node(#[case] by_id: bool) {
    let cluster = Cluster::start().await;
    let [at, n1, n2] = ["c1", "n1", "n2"].map(|name| cluster.node(name));
    let index = r#"{"settings":{"number_of_shards":3,"number_of_replicas":0}}"#;
    let (status, _) = cluster.call(at, Method::PUT, "/slow", Some(index)).await;
    assert_eq!(status, StatusCode::OK);
    let bulk = "/slow/_bulk?refresh=true";
    let documents = slow::documents();
    let written = cluster.call(at, Method::POST, bulk, Some(&documents));
    assert_eq!(written.await.1["errors"], false);

    let body = slow::search(&json!({}));
    let search = cluster.call(at, Method::POST, "/slow/_search", Some(&body));
    let stop = async {
        let parts = |shown: &Value| {
            let parts = shown["live_queries"][0]["shard_tasks"].as_array();
            let nodes = parts
                .into_iter()
                .flatten()
                .map(|part| part["node_id"].to_string());
            nodes.collect::<BTreeSet<String>>().len()
        };
        let path = "/_insights/live_queries";
        let shown = cluster.wait(n1, path, |shown| parts(shown) == 3).await;
        let live = &shown["live_queries"][0];
        for part in live["shard_tasks"].as_array().expect("a list") {
            assert_eq!(part["description"], "indices[slow]");
        }
        let id = live["id"].as_str().expect("an id");
        let cancel = if by_id {
            format!("/_tasks/{id}/_cancel")
        } else {
            "/_tasks/_cancel?actions=*search".to_owned()
        };
        let (status, stopped) = cluster.call(n2, Method::POST, &cancel, None).await;
        assert_eq!(status, StatusCode::OK);
        let (node, _) = id.split_once(':').expect("a node and a number");
        assert!(stopped["nodes"][node]["tasks"][id].is_object(), "{stopped}");
    };
    let ((status, answer), ()) = tokio::join!(search, stop);
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let reason = &answer["error"]["root_cause"][0]["reason"];
    assert_eq!(reason, "cancelled task with reason: by user request");
    // The parts end on the other nodes as well.
    let path = "/_tasks?actions=*search*&group_by=none";
    cluster
        .wait(n1, path, |shown| shown["tasks"] == json!([]))
        .await;
}

/// The list of tasks is a task on each of the four nodes, and a slow update has one on the node that was asked and one on
/// each of the three that hold data. All have the names of the request that started them.
#[rstest]
#[case::at_once("cluster:monitor/tasks/lists", 4)]
#[case::in_the_background("indices:data/write/update/byquery", 4)]
#[tokio::test(flavor = "multi_thread")]
async fn the_names_of_a_request_reach_every_node(#[case] action: &str, #[case] count: usize) {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    let node = cluster.nodes[at].http.to_string();
    let mut names = HeaderMap::new();
    names.insert("x-opaque-id", HeaderValue::from_static("shop"));
    names.insert("x-request-id", HeaderValue::from_static("7"));
    let call = async |method: Method, path: &str| {
        let body = Vec::new().into();
        let sent = cluster
            .client
            .send(&node, method, path, &names, body, SETTLE);
        let reply = sent.await.map_err(|error| error.message).expect("answer");
        assert_eq!(reply.status, StatusCode::OK, "{path}");
        serde_json::from_slice::<Value>(&reply.body).expect("JSON")
    };
    let update =
        "/logs/_update_by_query?scroll_size=1&requests_per_second=0.75&wait_for_completion=false";
    call(Method::POST, update).await;

    let list = format!("/_tasks?actions={action}&group_by=none");
    let expected = json!({"X-Opaque-Id": "shop", "X-Request-Id": "7"});
    let deadline = tokio::time::Instant::now() + SETTLE;
    loop {
        let body = call(Method::GET, &list).await;
        let tasks = body["tasks"].as_array().expect("tasks");
        let headers = tasks.iter().map(|task| &task["headers"]);
        assert!(
            headers.clone().all(|headers| *headers == expected),
            "{body}"
        );
        if headers.count() == count {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "{body}");
    }
}
