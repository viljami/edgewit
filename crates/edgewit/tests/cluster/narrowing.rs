//! `post_filter`, `min_score`, `terminate_after` and `indices_boost` over the shards of three nodes (ADR 0145).

use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::{Cluster, LOGS};

/// The answer to `body` on `path` of a cluster that holds ten documents in `logs`.
async fn asked(path: &str, body: &Value) -> Value {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let (status, answer) = cluster
        .call(at, Method::POST, path, Some(&body.to_string()))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer
}

fn ids(answer: &Value) -> Vec<&str> {
    let hits = answer["hits"]["hits"].as_array().expect("hits");
    hits.iter()
        .map(|hit| hit["_id"].as_str().expect("an id"))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_aggregations_see_what_post_filter_leaves_out() {
    let body = json!({
        "sort": ["n"], "post_filter": {"range": {"n": {"gte": 3}}}, "query": {"range": {"n": {"lt": 6}}},
        "min_score": 2, "indices_boost": [{"lo*": 2}],
        "aggs": {"tags": {"terms": {"field": "tag"}, "aggs": {"best": {"top_hits": {"size": 1}}}}},
        "collapse": {"field": "tag", "inner_hits": {"name": "same"}},
    });
    let mut plain = body.clone();
    plain.as_object_mut().expect("an object").remove("collapse");

    let found = asked("/logs/_search", &plain).await;
    let collapsed = asked("/logs/_search", &body).await;

    assert_eq!(ids(&found), ["3", "4", "5"]);
    let tag = &found["aggregations"]["tags"]["buckets"][0];
    assert_eq!(tag["doc_count"], 2, "{found}");
    assert_eq!(tag["best"]["hits"]["max_score"], 2.0, "{found}");
    assert_eq!(tag["best"]["hits"]["total"]["value"], 2, "{found}");
    assert_eq!(ids(&collapsed), ["3", "4", "5"]);
    let same = &collapsed["hits"]["hits"][0]["inner_hits"]["same"];
    assert_eq!(ids(same), ["3"], "{collapsed}");
}

/// Each shard stops by itself, and the answer says so when one did.
#[tokio::test(flavor = "multi_thread")]
async fn every_shard_stops_by_itself() {
    let stopped = asked("/logs/_search", &json!({"terminate_after": 1})).await;
    let whole = asked("/logs/_search", &json!({"terminate_after": 10})).await;
    let counted = asked("/logs/_count?terminate_after=1&min_score=1", &json!({})).await;

    let shards = whole["_shards"]["total"].as_u64().expect("shards");
    assert_eq!(stopped["terminated_early"], true, "{stopped}");
    assert_eq!(stopped["hits"]["total"]["value"], shards, "{stopped}");
    assert_eq!(whole["terminated_early"], false, "{whole}");
    assert_eq!(whole["hits"]["total"]["value"], 10, "{whole}");
    assert_eq!(counted["count"], shards, "{counted}");
    assert_eq!(counted["terminated_early"], true, "{counted}");
    assert_eq!(counted["_shards"], whole["_shards"]);
}
