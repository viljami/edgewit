//! Scroll over the nodes of a cluster (ADR 0094): each node holds a context over its own shards, and any node can
//! continue or free a scroll. The coordinating node `c1` holds no shards of `logs`.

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
    assert_eq!(freed["num_freed"], 3, "{freed}");
}
