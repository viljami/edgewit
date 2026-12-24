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

/// Every node knows a document by its `_id`, and its index by each of its names.
#[tokio::test(flavor = "multi_thread")]
async fn metadata_fields_are_searched_on_every_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let all = json!({"size": 10, "sort": ["_id"], "docvalue_fields": ["_index"]}).to_string();
    let (_, answer) = cluster
        .call(at, Method::POST, "/logs/_search", Some(&all))
        .await;
    let hits = answer["hits"]["hits"].as_array().unwrap();
    let ids: Vec<&str> = hits
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 10, "{answer}");
    assert!(ids.is_sorted(), "{ids:?}");
    assert!(
        hits.iter()
            .all(|hit| hit["fields"]["_index"] == json!(["logs"]))
    );

    let query = json!({"bool": {
        "filter": [{"term": {"_index": "logs"}}],
        "must_not": [{"terms": {"_id": &ids[..3]}}],
    }});
    let body = json!({"size": 0, "query": query, "aggs": {
        "index": {"terms": {"field": "_index"}},
        "id": {"terms": {"field": "_id", "order": {"_key": "asc"}, "size": 1}},
    }})
    .to_string();
    let (_, answer) = cluster
        .call(at, Method::POST, "/logs/_search", Some(&body))
        .await;
    let found = &answer["aggregations"];
    assert_eq!(
        found["index"]["buckets"],
        json!([{"key": "logs", "doc_count": 7}])
    );
    assert_eq!(
        found["id"]["buckets"],
        json!([{"key": ids[3], "doc_count": 1}])
    );

    let but_three = json!({"query": query}).to_string();
    let path = "/logs/_delete_by_query?refresh=true";
    let (status, answer) = cluster.call(at, Method::POST, path, Some(&but_three)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["deleted"], 7, "{answer}");
    let (_, answer) = cluster.call(at, Method::GET, "/logs/_count", None).await;
    assert_eq!(answer["count"], 3, "{answer}");
}
