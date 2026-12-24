//! `typed_keys` and the index options of a `_msearch` header, for searches over three nodes.

use http::{Method, StatusCode};
use serde_json::{Value, json};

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

/// Each shard sorts by the objects, the distances and the terms of its documents, and asks the others about corrections.
#[tokio::test(flavor = "multi_thread")]
async fn sorts_and_corrections_reach_every_node() {
    let cluster = Cluster::start().await;
    let mapping = json!({
        "settings": {"number_of_shards": 3, "number_of_replicas": 0},
        "mappings": {"properties": {
            "at": {"type": "geo_point"},
            "tags": {"type": "keyword"},
            "needs": {"type": "integer"},
            "name": {"type": "text"},
            "offers": {"type": "nested", "properties": {
                "shop": {"type": "keyword"}, "price": {"type": "long"},
            }},
        }},
    })
    .to_string();
    let (status, created) = cluster.call(0, Method::PUT, "/shops", Some(&mapping)).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let mut lines = String::new();
    for n in 0..12 {
        let shop = json!({
            "at": {"lat": n, "lon": 0}, "tags": ["a", "b"], "needs": n % 4,
            "name": if n == 7 { "golden coffee" } else { "coffee house" },
            "offers": [{"shop": "x", "price": 100 - n}, {"shop": "y", "price": n}],
        });
        let action = json!({"index": {"_id": n.to_string()}});
        lines += &[action, shop].map(|line| line.to_string() + "\n").concat();
    }
    let path = "/shops/_bulk?refresh=true";
    let (_, written) = cluster.call(0, Method::POST, path, Some(&lines)).await;
    assert_eq!(written["errors"], false, "{written}");
    let ask = async |node: usize, body: Value| {
        let body = body.to_string();
        let (status, found) = cluster
            .call(node, Method::POST, "/shops/_search", Some(&body))
            .await;
        assert_eq!(status, StatusCode::OK, "{found}");
        found
    };
    let ids = |found: &Value| -> Vec<String> {
        let hits = found["hits"]["hits"].as_array().unwrap().iter();
        hits.map(|hit| hit["_id"].as_str().unwrap().to_owned())
            .collect()
    };
    for node in 0..3 {
        let nested = json!({"path": "offers", "filter": {"term": {"offers.shop": "x"}}});
        let sort = json!([{"offers.price": {"nested": nested}}]);
        let found = ask(node, json!({"size": 3, "sort": sort})).await;
        assert_eq!(ids(&found), ["11", "10", "9"], "{found}");
        assert_eq!(found["hits"]["hits"][0]["sort"], json!([89]));

        let sort = json!([{"_geo_distance": {"at": "5.1,0"}}]);
        let found = ask(node, json!({"size": 3, "sort": sort})).await;
        assert_eq!(ids(&found), ["5", "6", "4"], "{found}");

        let terms = json!({"terms": ["a", "b"], "minimum_should_match_field": "needs"});
        let found = ask(node, json!({"query": {"terms_set": {"tags": terms}}})).await;
        assert_eq!(found["hits"]["total"]["value"], 9, "{found}");

        let query = json!({"source": {"match_phrase": {"name": "{{suggestion}}"}}});
        let phrase = json!({"field": "name", "size": 5, "max_errors": 2, "confidence": 0,
            "direct_generator": [{"field": "name", "suggest_mode": "always"}],
            "collate": {"query": query, "prune": true}});
        let suggest = json!({"s": {"text": "goldn cofee", "phrase": phrase}});
        let found = ask(node, json!({"suggest": suggest})).await;
        let options = found["suggest"]["s"][0]["options"].as_array().unwrap();
        let matching = |option: &&Value| option["text"] == "golden coffee";
        let option = options.iter().find(matching);
        assert_eq!(option.unwrap()["collate_match"], true, "{found}");
        assert!(
            options
                .iter()
                .any(|option| option["collate_match"] == false),
            "{found}"
        );
    }
}
