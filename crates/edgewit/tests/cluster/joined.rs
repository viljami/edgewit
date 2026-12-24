//! Parents and children on the shards of three nodes (ADR 0232): each shard joins its own, and the coordinating node
//! searches for the hits inside `children` and `parent`.

use http::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use super::Cluster;

/// 12 questions with 0 to 2 answers each on three shards, and the alias `even` for the questions with an even number.
async fn posts(cluster: &Cluster) {
    let body = json!({
        "settings": {"number_of_shards": 3, "number_of_replicas": 0},
        "mappings": {"properties": {
            "j": {"type": "join", "relations": {"q": "a"}}, "n": {"type": "integer"}, "tag": {"type": "keyword"},
        }},
        "aliases": {"even": {"filter": {"term": {"tag": "even"}}}},
    });
    let (status, created) = cluster
        .call(0, Method::PUT, "/posts", Some(&body.to_string()))
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let mut lines = Vec::new();
    for n in 0..12 {
        let question = format!("q{n}");
        let tag = ["even", "odd"][n % 2];
        lines.push(json!({"index": {"_id": question}}).to_string());
        lines.push(json!({"j": "q", "n": n, "tag": tag}).to_string());
        for place in 0..n % 3 {
            let id = format!("a{n}.{place}");
            let family = json!({"name": "a", "parent": question});
            lines.push(json!({"index": {"_id": id, "routing": question}}).to_string());
            lines.push(json!({"j": family, "n": 10 * n + place}).to_string());
        }
    }
    let lines = lines.join("\n") + "\n";
    let (_, written) = cluster
        .call(0, Method::POST, "/posts/_bulk?refresh=true", Some(&lines))
        .await;
    assert_eq!(written["errors"], false, "{written}");
}

fn ids(hits: &Value) -> Vec<&str> {
    let hits = hits["hits"]["hits"].as_array().expect("hits");
    hits.iter()
        .map(|hit| hit["_id"].as_str().expect("an id"))
        .collect()
}

#[rstest]
#[case::every("posts/_search", json!({}), 12, &["a11.1", "a11.0", "a10.0"])]
#[case::of_a_query("posts/_search", json!({"query": {"range": {"n": {"lte": 5}}}}), 6, &["a5.1", "a5.0", "a4.0"])]
#[case::over_a_score(
    "posts/_search",
    json!({"query": {"function_score": {"field_value_factor": {"field": "n"}}}, "min_score": 11}),
    2,
    &["a11.1", "a11.0"],
)]
#[case::of_an_alias("even/_search", json!({}), 6, &["a10.0", "a8.1", "a8.0"])]
#[case::of_one_shard("posts/_search?routing=q5", json!({"query": {"ids": {"values": ["q5", "q2"]}}}), 2, &["a5.1", "a5.0"])]
#[case::of_an_alias_on_one_shard("even/_search?routing=q4", json!({"query": {"term": {"_id": "q4"}}}), 1, &["a4.0"])]
#[tokio::test(flavor = "multi_thread")]
async fn hits_of_children_come_from_every_node(
    #[case] path: &str,
    #[case] mut body: Value,
    #[case] count: u64,
    #[case] expected: &[&str],
) {
    let cluster = Cluster::start().await;
    posts(&cluster).await;
    let best = json!({"best": {"top_hits": {"size": 3, "sort": [{"n": "desc"}]}}});
    body["size"] = 0.into();
    body["aggs"] = json!({"answers": {"children": {"type": "a"}, "aggs": best}});

    let (status, found) = cluster
        .call(
            0,
            Method::POST,
            &format!("/{path}"),
            Some(&body.to_string()),
        )
        .await;

    assert_eq!(status, StatusCode::OK, "{found}");
    let answers = &found["aggregations"]["answers"];
    assert_eq!(
        answers["best"]["hits"]["total"]["value"],
        answers["doc_count"]
    );
    assert_eq!(answers["doc_count"], count, "{found}");
    assert_eq!(ids(&answers["best"]), expected);
}

#[tokio::test(flavor = "multi_thread")]
async fn buckets_lead_to_relatives_on_every_node() {
    let cluster = Cluster::start().await;
    posts(&cluster).await;
    let best = json!({"best": {"top_hits": {"size": 1, "sort": [{"n": "desc"}]}}});
    let children = json!({"children": {"type": "a"}, "aggs": best});
    let body = json!({
        "query": {"has_child": {"type": "a", "query": {"range": {"n": {"gte": 80}}}, "inner_hits": {"sort": ["n"]}}},
        "sort": ["n"],
        "aggs": {
            "tags": {"terms": {"field": "tag"}, "aggs": {"answers": children}},
            "answers": {"children": {"type": "a"}, "aggs": {"up": {"parent": {"type": "a"}, "aggs": best}}},
        },
    });

    let (status, found) = cluster
        .call(1, Method::POST, "/posts/_search", Some(&body.to_string()))
        .await;

    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(ids(&found), ["q8", "q10", "q11"]);
    let inner = &found["hits"]["hits"][0]["inner_hits"]["a"];
    assert_eq!(ids(inner), ["a8.0", "a8.1"]);
    let up = &found["aggregations"]["answers"]["up"];
    assert_eq!(
        (up["doc_count"].as_u64(), ids(&up["best"])),
        (Some(3), vec!["q11"])
    );
    let buckets = found["aggregations"]["tags"]["buckets"].as_array();
    let rows = buckets.expect("buckets").iter().map(|bucket| {
        let answers = &bucket["answers"];
        json!([bucket["key"], answers["doc_count"], ids(&answers["best"])])
    });
    assert_eq!(
        rows.collect::<Vec<Value>>(),
        [json!(["even", 3, ["a10.0"]]), json!(["odd", 2, ["a11.1"]])]
    );
}
