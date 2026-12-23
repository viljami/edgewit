//! Writes to a shard without an active primary: they wait for one up to their `timeout`, as in OpenSearch.

use std::time::{Duration, Instant};

use http::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use super::Cluster;

const FILTER: &str = "index.routing.allocation.require._name";

/// A cluster whose index `held` has a shard that may be on no node, and a node to ask.
async fn without_primary() -> (Cluster, usize) {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    let body = json!({"settings": {"number_of_replicas": 0, FILTER: "nowhere"}}).to_string();
    let path = "/held?wait_for_active_shards=0";
    let (status, created) = cluster.call(at, Method::PUT, path, Some(&body)).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    (cluster, at)
}

/// Lets the shard of `held` go to any node after a second.
async fn allow_later(cluster: &Cluster, at: usize) {
    tokio::time::sleep(Duration::from_secs(1)).await;
    let body = json!({ FILTER: "*" }).to_string();
    let (status, answer) = cluster
        .call(at, Method::PUT, "/held/_settings", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

const BULK: &str = "{\"index\":{\"_index\":\"held\",\"_id\":\"a\"}}\n{\"n\":1}\n";

#[rstest]
#[case::a_document(Method::PUT, "/held/_doc/a", r#"{"n":1}"#)]
#[case::an_update(
    Method::POST,
    "/held/_update/a",
    r#"{"doc":{"n":1},"doc_as_upsert":true}"#
)]
#[case::a_bulk(Method::POST, "/_bulk", BULK)]
#[tokio::test(flavor = "multi_thread")]
async fn a_write_goes_ahead_once_its_primary_is_active(
    #[case] method: Method,
    #[case] path: &str,
    #[case] body: &str,
) {
    let (cluster, at) = without_primary().await;

    let write = cluster.call(at, method, path, Some(body));
    let ((status, answer), ()) = tokio::join!(write, allow_later(&cluster, at));

    assert!(status.is_success(), "{status} {answer}");
    let held = cluster.get(at, "/held/_doc/a").await;
    assert_eq!(held["_source"], json!({"n": 1}), "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_gives_up_after_its_timeout_and_a_read_at_once() {
    let (cluster, at) = without_primary().await;
    let inactive = "[held][0] primary shard is not active Timeout: [1s]";
    let update = "[held][0] [1] shardIt, [0] active : Timeout waiting for [1s], request: indices:data/write/update";
    for (method, path, body, reason) in [
        (Method::PUT, "_doc", Some(r#"{"n":1}"#), inactive),
        (Method::DELETE, "_doc", None, inactive),
        (Method::POST, "_update", Some(r#"{"doc":{"n":1}}"#), update),
    ] {
        let path = format!("/held/{path}/a?timeout=1s");
        let sent = Instant::now();
        let (status, answer) = cluster.call(at, method, &path, body).await;
        let took = sent.elapsed();
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{answer}");
        let error = json!({"type": "unavailable_shards_exception", "reason": reason});
        assert_eq!(answer["error"]["root_cause"][0], error, "{answer}");
        assert!(
            took >= Duration::from_secs(1) && took < Duration::from_secs(5),
            "{took:?}"
        );
    }

    let (status, answer) = cluster
        .call(at, Method::POST, "/_bulk?timeout=1s", Some(BULK))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let error: &Value = &answer["items"][0]["index"]["error"];
    assert_eq!(error["type"], "unavailable_shards_exception", "{answer}");
    assert_eq!(error["reason"], inactive, "{answer}");

    let sent = Instant::now();
    let read = cluster.call(at, Method::GET, "/held/_doc/a", None);
    assert_eq!(read.await.0, StatusCode::SERVICE_UNAVAILABLE);
    let took = sent.elapsed();
    assert!(took < Duration::from_secs(1), "a read waited {took:?}");
}
