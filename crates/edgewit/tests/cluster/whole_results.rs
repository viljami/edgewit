//! `allow_partial_search_results=false` with a shard that no node has: the search fails with OpenSearch's error, also
//! when it opens a scroll, and an open scroll does not go on without it.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

const INDEX: &str = r#"{"settings":{"number_of_shards":3,"number_of_replicas":0}}"#;

fn assert_refused(status: StatusCode, answer: &Value, lost: u64) {
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{answer}");
    assert_eq!(answer["error"]["type"], "search_phase_execution_exception");
    assert_eq!(
        answer["error"]["caused_by"]["reason"],
        format!(
            "Search rejected due to missing shards [[logs][{lost}]]. Consider using `allow_partial_search_results` \
             setting to bypass this error."
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_that_wants_every_shard_fails_without_one() {
    let mut cluster = Cluster::start().await;
    let at = cluster.logs(INDEX).await;
    let whole = "allow_partial_search_results=false";
    let search = format!("/logs/_search?{whole}");
    assert_eq!(cluster.get(at, &search).await["hits"]["total"]["value"], 10);
    let scroll = format!("{search}&scroll=1m&size=1");
    let page = cluster.get(at, &scroll).await;
    let next = json!({"scroll_id": page["_scroll_id"], "scroll": "1m"}).to_string();

    let lost = cluster.follower().await;
    let name = cluster.nodes[lost].name.clone();
    let shards = cluster.get(at, "/_cat/shards/logs?format=json").await;
    let shard = shards
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["node"] == name.as_str())
        .and_then(|row| row["shard"].as_str()?.parse().ok())
        .expect("a shard on every data node");
    cluster.stop(lost).await;
    cluster
        .wait(at, "/logs/_search", |found| found["_shards"]["failed"] == 1)
        .await;

    for path in [&search, &scroll] {
        let (status, refused) = cluster.call(at, Method::GET, path, None).await;
        assert_refused(status, &refused, shard);
    }
    // Until the node has left the cluster, a page fails with a 503 because it does not answer.
    cluster.wait_for_nodes(at, 3).await;
    let (status, refused) = cluster
        .call(at, Method::POST, "/_search/scroll", Some(&next))
        .await;
    // Its shard's context is gone with the node.
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
}
