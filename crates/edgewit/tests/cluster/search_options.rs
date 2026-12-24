//! `typed_keys` and the index options of a `_msearch` header, for searches over three nodes.

use http::{Method, StatusCode};
use serde_json::json;

use super::{Cluster, LOGS};

/// The coordinating node names the types: of what the nodes counted, and of the searches it ran for each bucket.
#[tokio::test(flavor = "multi_thread")]
async fn typed_keys_name_the_results_of_every_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let body = json!({"size": 0, "aggs": {
        "tags": {"terms": {"field": "tag"}, "aggs": {
            "best": {"top_hits": {"size": 1}},
            "most": {"max": {"field": "n"}},
        }},
        "high": {"max_bucket": {"buckets_path": "tags>most"}},
    }})
    .to_string();
    let search = ("/logs/_search?typed_keys=true", body.clone(), "");
    let many = (
        "/logs/_msearch?typed_keys=true",
        format!("{{}}\n{body}\n"),
        "/responses/0",
    );
    for (path, body, place) in [search, many] {
        let (status, answer) = cluster.call(at, Method::POST, path, Some(&body)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let found = &answer.pointer(place).unwrap()["aggregations"];
        assert_eq!(found["bucket_metric_value#high"]["value"], 9.0, "{found}");
        for bucket in found["sterms#tags"]["buckets"].as_array().unwrap() {
            assert!(bucket["top_hits#best"]["hits"]["hits"][0]["_id"].is_string());
            assert!(bucket["max#most"]["value"].is_number(), "{bucket}");
        }
    }
}

/// A `_msearch` on several nodes leaves out the indices that its headers say may be missing.
#[tokio::test(flavor = "multi_thread")]
async fn a_msearch_header_lets_indices_be_missing() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let headers = [
        json!({"index": "logs,none", "ignore_unavailable": true}),
        json!({"index": "none", "ignore_unavailable": true}),
        json!({"index": "none*", "allow_no_indices": false}),
    ];
    let lines = headers.iter().fold(String::new(), |lines, header| {
        format!("{lines}{header}\n{{\"size\":0}}\n")
    });
    let (status, answer) = cluster
        .call(at, Method::POST, "/_msearch", Some(&lines))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let found = &answer["responses"];
    assert_eq!(found[0]["hits"]["total"]["value"], 10, "{found}");
    assert_eq!(found[1]["hits"]["total"]["value"], 0, "{found}");
    assert_eq!(found[2]["error"]["type"], "index_not_found_exception");
}
