//! Reads that used to be refused in a cluster (ADR 0091): `_validate/query` validates on the shards' nodes, and
//! `_explain` reaches the node holding the document. The coordinating node `c1` holds no shards of `logs`.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, LOGS};

#[tokio::test(flavor = "multi_thread")]
async fn validate_and_explain_reach_the_shards() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;

    let (status, valid) = cluster
        .call(
            at,
            Method::POST,
            "/logs/_validate/query?explain=true",
            Some(r#"{"query":{"term":{"tag":"t1"}}}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{valid}");
    assert_eq!(valid["valid"], true, "{valid}");
    let explained = &valid["explanations"][0];
    assert_eq!(
        (&explained["index"], &explained["valid"]),
        (&json!("logs"), &json!(true))
    );
    let text = explained["explanation"].as_str().unwrap_or_default();
    assert!(text.contains("tag:t1"), "{valid}");

    let (status, every) = cluster
        .call(
            at,
            Method::POST,
            "/logs/_validate/query?all_shards=true&explain=true",
            Some(r#"{"query":{"term":{"tag":"t1"}}}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{every}");
    assert_eq!(every["_shards"]["total"], 3, "{every}");
    let shards: Vec<&Value> = every["explanations"]
        .as_array()
        .expect("explanations")
        .iter()
        .map(|entry| &entry["shard"])
        .collect();
    assert_eq!(shards, [&json!(0), &json!(1), &json!(2)]);

    let (status, invalid) = cluster
        .call(
            at,
            Method::POST,
            "/logs/_validate/query",
            Some(r#"{"query":{"term":{"n":"not-a-number"}}}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{invalid}");
    assert_eq!(invalid["valid"], false, "{invalid}");

    for id in ["0", "4", "8"] {
        let (status, explained) = cluster
            .call(
                at,
                Method::POST,
                &format!("/logs/_explain/{id}"),
                Some(&json!({"query": {"term": {"n": id.parse::<u64>().unwrap()}}}).to_string()),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{explained}");
        assert_eq!(
            (&explained["_id"], &explained["matched"]),
            (&json!(id), &json!(true)),
            "{explained}"
        );
    }
}

/// A collapsed search over shards on three nodes keeps the best hit of each value over all of them, and fills each
/// group's `inner_hits` with a search of the group (ADR 0092).
#[tokio::test(flavor = "multi_thread")]
async fn collapse_keeps_the_best_hit_of_each_value_over_every_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let body = r#"{"sort":[{"n":"desc"}],"collapse":{"field":"tag",
        "inner_hits":{"name":"top","size":2,"sort":[{"n":"desc"}]}}}"#;
    let (status, found) = cluster
        .call(at, Method::POST, "/logs/_search", Some(body))
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["hits"]["total"]["value"], 10, "{found}");
    let heads: Vec<(&Value, &Value)> = found["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| (&hit["_id"], &hit["fields"]["tag"][0]))
        .collect();
    assert_eq!(
        heads,
        [
            (&json!("9"), &json!("t0")),
            (&json!("8"), &json!("t2")),
            (&json!("7"), &json!("t1"))
        ]
    );
    let top = &found["hits"]["hits"][0]["inner_hits"]["top"]["hits"];
    assert_eq!(top["total"]["value"], 4, "{found}");
    let inner: Vec<&Value> = top["hits"]
        .as_array()
        .expect("inner hits")
        .iter()
        .map(|hit| &hit["_id"])
        .collect();
    assert_eq!(inner, [&json!("9"), &json!("6")]);
}

/// `top_hits` and `filters` over shards on three nodes run as searches of each bucket over the cluster (ADR 0093).
#[tokio::test(flavor = "multi_thread")]
async fn top_hits_and_filters_search_every_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let best = r#"{"top_hits":{"size":1,"sort":[{"n":"desc"}],"_source":false}}"#;
    let body = format!(
        r#"{{"size":0,"aggs":{{
            "tags":{{"terms":{{"field":"tag"}},"aggs":{{"best":{best}}}}},
            "parts":{{"filters":{{"filters":{{"high":{{"range":{{"n":{{"gte":5}}}}}},
                "low":{{"range":{{"n":{{"lt":5}}}}}}}}}},"aggs":{{"best":{best}}}}}}}}}"#
    );
    let (status, found) = cluster
        .call(at, Method::POST, "/logs/_search", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    let tags: Vec<(&Value, &Value, &Value)> = found["aggregations"]["tags"]["buckets"]
        .as_array()
        .expect("buckets")
        .iter()
        .map(|bucket| {
            let best = &bucket["best"]["hits"];
            (
                &bucket["key"],
                &best["total"]["value"],
                &best["hits"][0]["_id"],
            )
        })
        .collect();
    assert_eq!(
        tags,
        [
            (&json!("t0"), &json!(4), &json!("9")),
            (&json!("t1"), &json!(3), &json!("7")),
            (&json!("t2"), &json!(3), &json!("8"))
        ],
        "{found}"
    );
    let parts = &found["aggregations"]["parts"]["buckets"];
    for (key, count, id) in [("high", 5, "9"), ("low", 5, "4")] {
        assert_eq!(parts[key]["doc_count"], count, "{found}");
        assert_eq!(parts[key]["best"]["hits"]["hits"][0]["_id"], id, "{found}");
    }
}

/// Every node counts the documents of its shards for the buckets a query, a missing value or `min_doc_count: 0` makes,
/// and the coordinating node adds them up.
#[tokio::test(flavor = "multi_thread")]
async fn buckets_of_queries_add_up_over_the_nodes() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let high = json!({"range": {"n": {"gte": 5}}});
    let best =
        json!({"best": {"top_hits": {"size": 1, "sort": [{"n": "desc"}], "_source": false}}});
    let body = json!({
        "size": 0,
        "query": {"term": {"tag": "t0"}},
        "aggs": {
            "high": {"filter": high, "aggs": best},
            "all": {"global": {}, "aggs": {"high": {"filter": high, "aggs": best}, "sum": {"sum": {"field": "n"}}}},
            "without": {"missing": {"field": "nothing"}, "aggs": best},
            "tags": {"terms": {"field": "tag", "min_doc_count": 0, "exclude": "t1"}},
        },
    })
    .to_string();
    let (status, found) = cluster
        .call(at, Method::POST, "/logs/_search", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    let aggs = &found["aggregations"];
    let bucket = |path: &str| {
        let bucket = aggs.pointer(path).unwrap();
        let hits = &bucket["best"]["hits"];
        json!([
            bucket["doc_count"],
            hits["total"]["value"],
            hits["hits"][0]["_id"]
        ])
    };
    assert_eq!(bucket("/high"), json!([2, 2, "9"]), "{found}");
    assert_eq!(bucket("/all/high"), json!([5, 5, "9"]), "{found}");
    assert_eq!(bucket("/without"), json!([4, 4, "9"]), "{found}");
    assert_eq!(aggs["all"]["doc_count"], 10, "{found}");
    assert_eq!(aggs["all"]["sum"]["value"], 45.0, "{found}");
    let tags = json!([{"key": "t0", "doc_count": 4}, {"key": "t2", "doc_count": 0}]);
    assert_eq!(aggs["tags"]["buckets"], tags, "{found}");
}

/// The shards read the objects of their documents, and the coordinating node adds up what they found (ADR 0117).
#[tokio::test(flavor = "multi_thread")]
async fn nested_queries_and_aggregations_reach_the_objects_on_every_node() {
    let cluster = Cluster::start().await;
    let mapping = r#"{"settings":{"number_of_shards":3,"number_of_replicas":0},"mappings":{"properties":{
        "items":{"type":"nested","properties":{"k":{"type":"keyword"},"p":{"type":"long"}}}}}}"#;
    let (status, created) = cluster.call(0, Method::PUT, "/orders", Some(mapping)).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let mut lines = String::new();
    for n in 0..30 {
        let order = json!({"items": [{"k": "a", "p": n}, {"k": "a", "p": 1}, {"k": "b", "p": 2}]});
        lines.push_str(&json!({"index": {"_id": n.to_string()}}).to_string());
        lines.push('\n');
        lines.push_str(&order.to_string());
        lines.push('\n');
    }
    let (_, written) = cluster
        .call(0, Method::POST, "/orders/_bulk?refresh=true", Some(&lines))
        .await;
    assert_eq!(written["errors"], false, "{written}");
    let body = json!({
        "query": {"nested": {
            "path": "items", "inner_hits": {},
            "query": {"bool": {"must": [{"term": {"items.k": "a"}}, {"range": {"items.p": {"gte": 25}}}]}},
        }},
        "aggs": {"in": {"nested": {"path": "items"}, "aggs": {
            "k": {"terms": {"field": "items.k"}, "aggs": {"p": {"sum": {"field": "items.p"}}, "out": {"reverse_nested": {}}}},
        }}},
    });

    let (status, found) = cluster
        .call(0, Method::POST, "/orders/_search", Some(&body.to_string()))
        .await;

    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["hits"]["total"]["value"], 5, "{found}");
    for hit in found["hits"]["hits"].as_array().expect("hits") {
        let inner = &hit["inner_hits"]["items"]["hits"];
        assert_eq!(inner["total"]["value"], 1, "{hit}");
        assert_eq!(inner["hits"][0]["_nested"]["offset"], 0, "{hit}");
    }
    assert_eq!(
        found["aggregations"]["in"],
        json!({"doc_count": 15, "k": {
            "doc_count_error_upper_bound": 0, "sum_other_doc_count": 0,
            "buckets": [
                {"key": "a", "doc_count": 10, "p": {"value": 140.0}, "out": {"doc_count": 5}},
                {"key": "b", "doc_count": 5, "p": {"value": 10.0}, "out": {"doc_count": 5}},
            ],
        }})
    );
}

/// Pipelines read the buckets of the whole cluster, also when `top_hits` fills those buckets in later searches.
#[tokio::test(flavor = "multi_thread")]
async fn pipelines_read_the_buckets_of_every_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let sort = json!({"bucket_sort": {"sort": [{"sum": "desc"}], "size": 2}});
    for with_hits in [false, true] {
        let mut subs = json!({"sum": {"sum": {"field": "n"}}, "order": sort});
        if with_hits {
            subs["best"] =
                json!({"top_hits": {"size": 1, "sort": [{"n": "desc"}], "_source": false}});
        }
        let body = json!({"size": 0, "aggs": {
            "tags": {"terms": {"field": "tag"}, "aggs": subs},
            "most": {"max_bucket": {"buckets_path": "tags>sum"}},
        }})
        .to_string();
        let (status, found) = cluster
            .call(at, Method::POST, "/logs/_search", Some(&body))
            .await;
        assert_eq!(status, StatusCode::OK, "{found}");
        let aggs = &found["aggregations"];
        let tags: Vec<Value> = aggs["tags"]["buckets"]
            .as_array()
            .expect("buckets")
            .iter()
            .map(|tag| {
                json!([
                    tag["key"],
                    tag["sum"]["value"],
                    tag["best"]["hits"]["hits"][0]["_id"]
                ])
            })
            .collect();
        let best = |id: &str| if with_hits { json!(id) } else { Value::Null };
        assert_eq!(
            tags,
            [
                json!(["t0", 18.0, best("9")]),
                json!(["t2", 15.0, best("8")])
            ],
            "{found}"
        );
        assert_eq!(
            aggs["most"],
            json!({"value": 18.0, "keys": ["t0"]}),
            "{found}"
        );
    }
}

/// Ranks, deviations, weighted means and points add up over the nodes: the ten documents have `n` from 0 to 9.
#[tokio::test(flavor = "multi_thread")]
async fn metrics_add_up_over_the_nodes() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let place = json!({"field": "place", "missing": "60,25"});
    let body = json!({"size": 0, "aggs": {
        "rank": {"percentile_ranks": {"field": "n", "values": [4.5]}},
        "spread": {"median_absolute_deviation": {"field": "n"}},
        "mean": {"weighted_avg": {"value": {"field": "n"}, "weight": {"field": "n"}}},
        "box": {"geo_bounds": place},
        "centre": {"geo_centroid": place},
    }})
    .to_string();
    let (status, found) = cluster
        .call(at, Method::POST, "/logs/_search", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    let aggs = &found["aggregations"];
    assert_eq!(aggs["rank"]["values"]["4.5"], 50.0, "{aggs}");
    // OpenSearch answers 3.0 too: a t-digest reads the median of the ten distances between two of them.
    assert_eq!(aggs["spread"]["value"], 3.0, "{aggs}");
    assert_eq!(aggs["mean"]["value"], 285.0 / 45.0, "{aggs}");
    let near = |point: &Value| {
        let off = |key: &str, at: f64| (point[key].as_f64().expect("a number") - at).abs();
        off("lat", 60.0) < 1e-6 && off("lon", 25.0) < 1e-6
    };
    let bounds = &aggs["box"]["bounds"];
    assert!(
        near(&bounds["top_left"]) && near(&bounds["bottom_right"]),
        "{aggs}"
    );
    assert_eq!(aggs["centre"]["count"], 10, "{aggs}");
    assert!(near(&aggs["centre"]["location"]), "{aggs}");
}

/// Each shard scores its own best hits again and says which queries found them, wherever it is.
#[tokio::test(flavor = "multi_thread")]
async fn hits_are_scored_again_on_every_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let by_n = json!({"function_score": {"field_value_factor": {"field": "n"}}});
    let body = json!({
        "size": 2,
        "explain": true,
        "query": {"term": {"tag": {"value": "t0", "_name": "tag"}}},
        "rescore": {"query": {"rescore_query": by_n}},
    })
    .to_string();

    let (status, found) = cluster
        .call(at, Method::POST, "/logs/_search", Some(&body))
        .await;

    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["hits"]["max_score"], 10.0, "{found}");
    let hits = found["hits"]["hits"].as_array().expect("hits");
    let shown: Vec<Value> = hits
        .iter()
        .map(|hit| {
            json!([
                hit["_id"],
                hit["_score"],
                hit["matched_queries"],
                hit["_explanation"]["value"]
            ])
        })
        .collect();
    assert_eq!(
        shown,
        [
            json!(["9", 10.0, ["tag"], 10.0]),
            json!(["6", 7.0, ["tag"], 7.0])
        ],
        "{found}"
    );
}

/// Each shard suggests words of its own documents, and the answer counts the documents of all.
#[tokio::test(flavor = "multi_thread")]
async fn suggestions_come_from_every_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let suggest = json!({"s": {"text": "t9", "term": {
        "field": "tag", "min_word_length": 1, "max_term_freq": 10, "sort": "frequency"
    }}});
    let by_tag = json!({"field": "tag"});
    let body = json!({"suggest": suggest, "aggs": {"tags": {"terms": by_tag}}});
    let collapsed =
        json!({"suggest": suggest, "query": {"match_all": {}}, "collapse": by_tag, "size": 1});

    for (body, hits) in [(&body, 10), (&collapsed, 1)] {
        let (status, found) = cluster
            .call(at, Method::POST, "/logs/_search", Some(&body.to_string()))
            .await;

        assert_eq!(status, StatusCode::OK, "{found}");
        let options = found["suggest"]["s"][0]["options"]
            .as_array()
            .expect("options");
        let shown: Vec<Value> = options
            .iter()
            .map(|option| json!([option["text"], option["freq"]]))
            .collect();
        assert_eq!(
            shown,
            [json!(["t0", 4]), json!(["t1", 3]), json!(["t2", 3])],
            "{found}"
        );
        let shown = found["hits"]["hits"].as_array().map(Vec::len);
        assert_eq!(shown, Some(hits), "{found}");
    }
}

/// Each node completes the texts of its shards, and the answer has the best of all with their documents.
#[tokio::test(flavor = "multi_thread")]
async fn completions_come_from_every_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let mappings = json!({"properties": {"seek": {"type": "completion"}}}).to_string();
    let (status, answer) = cluster
        .call(at, Method::PUT, "/logs/_mapping", Some(&mappings))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    for id in 20..32 {
        let doc = json!({"seek": {"input": format!("text {id}"), "weight": id}}).to_string();
        let path = format!("/logs/_doc/{id}?refresh=true");
        let (status, answer) = cluster.call(at, Method::PUT, &path, Some(&doc)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let body = json!({"suggest": {
        "s": {"prefix": "te", "completion": {"field": "seek"}},
        "t": {"text": "t9", "term": {"field": "tag", "min_word_length": 1, "max_term_freq": 10}},
    }});

    let (status, found) = cluster
        .call(at, Method::POST, "/logs/_search", Some(&body.to_string()))
        .await;

    assert_eq!(status, StatusCode::OK, "{found}");
    let options = found["suggest"]["s"][0]["options"].as_array();
    let shown: Vec<Value> = options
        .expect("options")
        .iter()
        .map(|option| {
            json!([
                option["text"],
                option["_id"],
                option["_source"]["seek"]["weight"]
            ])
        })
        .collect();
    let expected: Vec<Value> = (27..32)
        .rev()
        .map(|id| json!([format!("text {id}"), id.to_string(), id]))
        .collect();
    assert_eq!(shown, expected, "{found}");
    let words = found["suggest"]["t"][0]["options"].as_array();
    assert_eq!(words.map(Vec::len), Some(3), "{found}");
}

/// Each shard says what its part took, on whatever node it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_profile_has_every_shard() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let suggest = json!({"s": {"text": "t9", "term": {"field": "tag"}}});
    let by_tag = json!({"field": "tag"});
    for body in [
        json!({"profile": true, "suggest": suggest, "aggs": {"tags": {"terms": by_tag}}}),
        json!({"profile": true, "collapse": by_tag}),
    ] {
        let (status, found) = cluster
            .call(at, Method::POST, "/logs/_search", Some(&body.to_string()))
            .await;

        assert_eq!(status, StatusCode::OK, "{found}");
        let shards = found["profile"]["shards"].as_array().expect("shards");
        let ids: Vec<Value> = shards.iter().map(|shard| shard["id"].clone()).collect();
        let count = found["_shards"]["total"].as_u64().expect("shards");
        let all: Vec<String> = (0..count)
            .map(|n| format!("[edgewit][logs][{n}]"))
            .collect();
        assert_eq!(ids, all, "{found}");
        let query = &shards[0]["searches"][0]["query"][0];
        assert!(query["time_in_nanos"].as_u64() > Some(0), "{query}");
    }
}
