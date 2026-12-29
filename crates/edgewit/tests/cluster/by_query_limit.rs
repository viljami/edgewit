//! `max_docs` of `_delete_by_query`, `_update_by_query` and `_reindex` in a cluster (ADR 0479): the limit is that of
//! the whole request, and with a sort its first documents are taken wherever their shards are.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, REPLICATED};

/// The `n` of every document of `index`, in order.
async fn numbers(cluster: &Cluster, at: usize, index: &str) -> Vec<u64> {
    let path = format!("/{index}/_search?sort=n&size=100");
    let found = cluster.get(at, &path).await;
    let hits = found["hits"]["hits"].as_array().unwrap();
    let numbers = hits.iter().map(|hit| hit["_source"]["n"].as_u64().unwrap());
    numbers.collect()
}

async fn post(cluster: &Cluster, at: usize, path: &str, body: Value) -> Value {
    let body = body.to_string();
    let (status, answer) = cluster.call(at, Method::POST, path, Some(&body)).await;
    assert_eq!(status, StatusCode::OK, "{path}: {answer}");
    answer
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_counts_for_the_whole_request() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    let all = json!({"query": {"match_all": {}}});
    let newest = json!({"query": {"match_all": {}}, "sort": [{"n": "desc"}], "max_docs": 3});

    let updated = post(
        &cluster,
        at,
        "/logs/_update_by_query?max_docs=4&refresh=true",
        all,
    )
    .await;
    assert_eq!(
        (&updated["total"], &updated["updated"]),
        (&json!(4), &json!(4))
    );

    let copy = json!({
        "source": {"index": "logs", "sort": [{"n": "desc"}]}, "dest": {"index": "copy"}, "max_docs": 4,
    });
    let copied = post(&cluster, at, "/_reindex?refresh=true", copy).await;
    assert_eq!(copied["created"], 4, "{copied}");
    assert_eq!(numbers(&cluster, at, "copy").await, [6, 7, 8, 9]);

    let deleted = post(
        &cluster,
        at,
        "/logs/_delete_by_query?refresh=true",
        newest.clone(),
    )
    .await;
    assert_eq!(
        (&deleted["total"], &deleted["deleted"]),
        (&json!(3), &json!(3))
    );
    assert_eq!(numbers(&cluster, at, "logs").await, [0, 1, 2, 3, 4, 5, 6]);

    // As a task in the background, and with a rate that its parts share.
    let path =
        "/logs/_delete_by_query?refresh=true&requests_per_second=1000&wait_for_completion=false";
    let started = post(&cluster, at, path, newest).await;
    let task = format!("/_tasks/{}", started["task"].as_str().unwrap());
    let done = cluster
        .wait(at, &task, |task| task["completed"] == true)
        .await;
    assert_eq!(done["response"]["deleted"], 3, "{done}");
    assert_eq!(numbers(&cluster, at, "logs").await, [0, 1, 2, 3]);
}

/// The coordinating node asks first, so nothing is written when a node refuses the search.
#[tokio::test(flavor = "multi_thread")]
async fn a_limited_request_that_is_refused_changes_nothing() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    let body = r#"{"query":{"match_all":{}},"sort":"nope","max_docs":3}"#;

    for path in [
        "/logs/_delete_by_query",
        "/logs/_delete_by_query?wait_for_completion=false",
    ] {
        let (status, answer) = cluster.call(at, Method::POST, path, Some(body)).await;
        let reason = "No mapping found for [nope] in order to sort on";
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        assert_eq!(
            answer["error"]["root_cause"][0]["reason"], reason,
            "{answer}"
        );
    }

    assert_eq!(numbers(&cluster, at, "logs").await.len(), 10);
}
