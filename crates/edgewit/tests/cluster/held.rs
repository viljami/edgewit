//! Scroll and point in time over the nodes of a cluster (ADR 0094, ADR 0095): each node holds a context over its own
//! shards, and any node can use or free one. The coordinating node `c1` holds no shards of `logs`.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, LOGS};

fn ids(page: &Value) -> Vec<String> {
    page["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| hit["_id"].as_str().expect("an id").to_owned())
        .collect()
}

/// The next page of `id` through `node`.
async fn next(cluster: &Cluster, node: usize, id: &str) -> Value {
    let body = json!({"scroll": "1m", "scroll_id": id}).to_string();
    let (status, page) = cluster
        .call(node, Method::POST, "/_search/scroll", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scroll_pages_every_node_through_any_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let (status, first) = cluster
        .call(
            at,
            Method::POST,
            "/logs/_search?scroll=1m",
            Some(r#"{"size":4,"sort":[{"n":"desc"}]}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(ids(&first), ["9", "8", "7", "6"]);
    assert_eq!(first["hits"]["hits"][0]["sort"], json!([9]), "{first}");
    assert_eq!(first["hits"]["total"]["value"], 10, "{first}");
    let sorted = first["_scroll_id"]
        .as_str()
        .expect("a scroll id")
        .to_owned();
    let mut pages = Vec::new();
    for name in ["n1", "n2", "n3"] {
        pages.push(ids(&next(&cluster, cluster.node(name), &sorted).await));
    }
    assert_eq!(pages, [vec!["5", "4", "3", "2"], vec!["1", "0"], vec![]]);

    // Without a sort, by score: every document once.
    let (status, page) = cluster
        .call(
            at,
            Method::POST,
            "/logs/_search?scroll=1m",
            Some(r#"{"size":3}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let scored = page["_scroll_id"].as_str().expect("a scroll id").to_owned();
    let mut seen = ids(&page);
    loop {
        let more = ids(&next(&cluster, cluster.node("n2"), &scored).await);
        if more.is_empty() {
            break;
        }
        seen.extend(more);
    }
    seen.sort_by_key(|id| id.parse::<u32>().unwrap_or_default());
    assert_eq!(seen, (0..10).map(|n| n.to_string()).collect::<Vec<_>>());

    // Two slices hold every document once between them (ADR 0096).
    let mut sliced = Vec::new();
    for id in 0..2 {
        let body = json!({"size": 10, "slice": {"id": id, "max": 2}}).to_string();
        let (status, page) = cluster
            .call(at, Method::POST, "/logs/_search?scroll=1m", Some(&body))
            .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        sliced.extend(ids(&page));
    }
    sliced.sort_by_key(|id| id.parse::<u32>().unwrap_or_default());
    assert_eq!(sliced, (0..10).map(|n| n.to_string()).collect::<Vec<_>>());

    // Freeing through another node frees the shard contexts of every node.
    let body = json!({"scroll_id": sorted}).to_string();
    let (status, freed) = cluster
        .call(
            cluster.node("n2"),
            Method::DELETE,
            "/_search/scroll",
            Some(&body),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{freed}");
    assert_eq!(freed, json!({"succeeded": true, "num_freed": 3}));
    let body = json!({"scroll_id": sorted}).to_string();
    let (status, gone) = cluster
        .call(
            cluster.node("n1"),
            Method::POST,
            "/_search/scroll",
            Some(&body),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{gone}");
    let (status, freed) = cluster
        .call(
            cluster.node("n3"),
            Method::DELETE,
            "/_search/scroll/_all",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{freed}");
    // The scored scroll and the two sliced ones, three shards each.
    assert_eq!(freed["num_freed"], 9, "{freed}");
}

/// A search of `pit` through `node`, with `more` in the body.
async fn in_pit(cluster: &Cluster, node: usize, pit: &str, more: &Value) -> Value {
    let mut body = json!({"size": 4, "pit": {"id": pit, "keep_alive": "1m"},
        "sort": [{"n": "desc"}, {"_shard_doc": "asc"}]});
    if let (Value::Object(body), Value::Object(more)) = (&mut body, more) {
        body.extend(more.clone());
    }
    let (status, found) = cluster
        .call(node, Method::POST, "/_search", Some(&body.to_string()))
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn a_point_in_time_searches_every_node_as_it_was() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let (status, opened) = cluster
        .call(
            at,
            Method::POST,
            "/logs/_search/point_in_time?keep_alive=1m",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    assert_eq!(opened["_shards"]["total"], 3, "{opened}");
    let pit = opened["pit_id"].as_str().expect("a pit id").to_owned();
    let (status, written) = cluster
        .call(
            at,
            Method::PUT,
            "/logs/_doc/10?refresh=true",
            Some(r#"{"n":10,"tag":"t1"}"#),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{written}");

    let first = in_pit(&cluster, cluster.node("n1"), &pit, &json!({})).await;
    assert_eq!(ids(&first), ["9", "8", "7", "6"]);
    assert_eq!(first["hits"]["total"]["value"], 10, "{first}");
    assert_eq!(first["pit_id"], json!(pit));
    let after = json!({"search_after": first["hits"]["hits"][3]["sort"]});
    let second = in_pit(&cluster, cluster.node("n2"), &pit, &after).await;
    assert_eq!(ids(&second), ["5", "4", "3", "2"]);
    let high = json!([{"range": {"n": {"gte": 7}}}]);
    let split = json!({"aggs": {"split": {"filters": {"filters": high, "other_bucket": true}}}});
    let counted = in_pit(&cluster, cluster.node("n2"), &pit, &split).await;
    let buckets = json!([{"doc_count": 3}, {"doc_count": 7}]);
    assert_eq!(counted["aggregations"]["split"]["buckets"], buckets);

    for refused in [
        json!({"aggs": {"top": {"top_hits": {}}}}),
        json!({"collapse": {"field": "tag", "inner_hits": {"name": "all"}}}),
    ] {
        let mut body = refused;
        body["pit"] = json!({"id": pit});
        let body = body.to_string();
        let asked = cluster.call(at, Method::POST, "/_search", Some(&body));
        let (status, answer) = asked.await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        assert_eq!(
            answer["error"]["reason"],
            "top_hits and collapse inner_hits are not available in a point in time search in a cluster yet"
        );
    }

    let (status, listed) = cluster
        .call(
            cluster.node("n3"),
            Method::GET,
            "/_search/point_in_time/_all",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let pits: Vec<&Value> = listed["pits"]
        .as_array()
        .expect("pits")
        .iter()
        .map(|pit| &pit["pit_id"])
        .collect();
    assert_eq!(pits, [&json!(pit)]);

    let body = json!({"pit_id": [pit]}).to_string();
    let (status, freed) = cluster
        .call(
            cluster.node("n2"),
            Method::DELETE,
            "/_search/point_in_time",
            Some(&body),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{freed}");
    assert_eq!(
        freed,
        json!({"pits": [{"successful": true, "pit_id": pit}]})
    );
    let body = json!({"pit": {"id": pit}}).to_string();
    let (status, gone) = cluster
        .call(cluster.node("n1"), Method::POST, "/_search", Some(&body))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{gone}");
}

/// A scroll and a point in time read only the shards and copies their `preference` asks for (ADR 0024).
#[tokio::test(flavor = "multi_thread")]
async fn a_scroll_and_a_point_in_time_follow_their_preference() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let nodes = cluster.get(at, "/_nodes/_local").await;
    let empty = nodes["nodes"].as_object().expect("nodes").keys().next();
    let empty = empty.expect("this node");
    let nowhere = format!("_only_nodes:{empty}");
    let reason = format!("no data nodes with criteria [{empty}] found for shard: [logs][0]");

    let scroll = |preference: &str| format!("/logs/_search?scroll=1m&preference={preference}");
    let (status, one) = cluster
        .call(at, Method::POST, &scroll("_shards:1"), None)
        .await;
    assert_eq!(
        (status, &one["_shards"]["total"]),
        (StatusCode::OK, &json!(1)),
        "{one}"
    );
    // The coordinating node holds none of the shards.
    let (status, none) = cluster
        .call(at, Method::POST, &scroll(&nowhere), None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{none}");
    assert_eq!(none["error"]["reason"], reason);

    let pit = |preference: &str| {
        format!("/logs/_search/point_in_time?keep_alive=1m&preference={preference}")
    };
    let (status, one) = cluster
        .call(at, Method::POST, &pit("_shards:1"), None)
        .await;
    assert_eq!(
        (status, &one["_shards"]["total"]),
        (StatusCode::OK, &json!(1)),
        "{one}"
    );
    let (status, none) = cluster.call(at, Method::POST, &pit(&nowhere), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{none}");
    assert_eq!(none["error"]["reason"], reason);
}
