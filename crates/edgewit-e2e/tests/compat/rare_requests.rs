//! Requests that a server without the thing they are about still answers: dangling indices, the cache of `warm` nodes, the
//! status of a snapshot's indices, and the statistics of vector searches.

use std::time::Duration;

use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

#[tokio::test]
async fn there_are_no_dangling_indices() {
    // OpenSearch lists an index for a moment that another test has just deleted.
    let mut answer = ok("GET", "/_dangling", None).await;
    for _ in 0..50 {
        if answer["dangling_indices"] == json!([]) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        answer = ok("GET", "/_dangling", None).await;
    }
    assert!(answer["cluster_name"].take().is_string());
    let nodes = json!({"total": 1, "successful": 1, "failed": 0});
    let expected = json!({"_nodes": nodes, "cluster_name": null, "dangling_indices": []});
    assert_eq!(answer, expected);
}

#[tokio::test]
async fn only_warm_nodes_have_a_cache_to_empty() {
    let summary = json!({
        "total_nodes_targeted": 0,
        "successful_nodes": 0,
        "failed_nodes": 0,
        "total_cache_capacity": 0,
    });
    let expected =
        json!({"acknowledged": true, "total_pruned_bytes": 0, "summary": summary, "nodes": {}});
    assert_eq!(ok("POST", "/_filecache/prune", None).await, expected);
}

#[rstest]
#[case::import(
    "POST",
    "/_dangling/abc?accept_data_loss=true",
    "No dangling index found for UUID [abc]"
)]
#[case::delete(
    "DELETE",
    "/_dangling/abc?timeout=1s",
    "No dangling index found for UUID [abc]"
)]
#[case::no_flag(
    "POST",
    "/_dangling/abc?accept_data_loss=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::dangling_parameter(
    "GET",
    "/_dangling?x=1",
    "request [/_dangling] contains unrecognized parameter: [x]"
)]
#[case::cache_of_nodes(
    "POST",
    "/_filecache/prune?nodes=_all",
    "No warm nodes found matching the specified criteria. FileCache operations can only target warm nodes."
)]
#[case::cache_of_a_node(
    "POST",
    "/_filecache/prune?node=abc",
    "No warm nodes found matching the specified criteria. FileCache operations can only target warm nodes."
)]
#[case::one_unknown_stat(
    "GET",
    "/_plugins/_knn/stats/hit_count,abc",
    "request [/_plugins/_knn/stats/hit_count,abc] contains unrecognized stat: [abc]"
)]
#[case::unknown_stats(
    "GET",
    "/_plugins/_knn/_local/stats/abc,abd",
    "request [/_plugins/_knn/_local/stats/abc,abd] contains unrecognized stats: [abc], [abd]"
)]
#[case::all_and_one(
    "GET",
    "/_plugins/_knn/stats/hit_count,_all",
    "Request /_plugins/_knn/stats/hit_count,_all contains _all and individual stats"
)]
#[case::stats_timeout(
    "GET",
    "/_plugins/_knn/stats?timeout=x",
    "failed to parse setting [KNNStatsRequest.timeout] with value [x] as a time value: unit is missing or unrecognized"
)]
#[tokio::test]
async fn what_is_not_there_is_refused(
    #[case] method: &str,
    #[case] path: &str,
    #[case] reason: &str,
) {
    let expected = (
        400,
        "illegal_argument_exception".to_owned(),
        reason.to_owned(),
    );
    assert_eq!(refused(method, path, None).await, expected);
}

#[rstest]
#[case::snapshots(
    "/_snapshot/none/a,b/i/_status",
    "Validation Failed: 1: index list filter is supported only when a single 'snapshot' is passed, but found \
     'snapshot' param = [[a, b]];"
)]
#[case::everything(
    "/_snapshot/_all/_all/i/_status",
    "Validation Failed: 1: index list filter is supported only when a single 'repository' is passed, but found \
     'repository' param = [_all];2: index list filter is supported only when a single 'snapshot' is passed, but found \
     'snapshot' param = [_all];"
)]
#[tokio::test]
async fn the_indices_of_one_snapshot_have_a_status(#[case] path: &str, #[case] reason: &str) {
    let kind = "action_request_validation_exception".to_owned();
    assert_eq!(
        refused("GET", path, None).await,
        (400, kind, reason.to_owned())
    );
}

/// The statistics of the one node, without their numbers.
async fn stats(path: &str) -> (Value, Map<String, Value>) {
    let mut answer = ok("GET", path, None).await;
    let nodes = answer["nodes"].take();
    let node = nodes.as_object().unwrap().values().next().unwrap().clone();
    answer.as_object_mut().unwrap().remove("nodes");
    answer.as_object_mut().unwrap().remove("cluster_name");
    let Value::Object(node) = node else {
        panic!("{node}")
    };
    (answer, node)
}

/// The names at every depth.
fn names(stats: &Map<String, Value>) -> Vec<String> {
    let mut names = Vec::new();
    for (name, value) in stats {
        names.push(name.clone());
        if let Value::Object(inner) = value {
            names.extend(
                self::names(inner)
                    .iter()
                    .map(|inner| format!("{name}.{inner}")),
            );
        }
    }
    names
}

#[tokio::test]
async fn vector_statistics_have_opensearchs_names() {
    let (mut cluster, node) = stats("/_plugins/_knn/stats").await;
    // Models of other tests may be there, or not.
    assert!(
        cluster
            .as_object_mut()
            .unwrap()
            .remove("model_index_status")
            .is_some()
    );
    let nodes = json!({"total": 1, "successful": 1, "failed": 0});
    let expected = json!({"_nodes": nodes, "circuit_breaker_triggered": false});
    assert_eq!(cluster, expected);
    // A cache of another test's vectors has the names of its indices.
    let names = names(&node).into_iter();
    let names: Vec<_> = names
        .filter(|name| !name.starts_with("indices_in_cache."))
        .collect();
    insta::assert_snapshot!("vector_statistics", names.join("\n"));
}

#[rstest]
#[case::of_the_node("hit_count", None, &["hit_count"])]
#[case::of_the_cluster("circuit_breaker_triggered", Some("circuit_breaker_triggered"), &[])]
#[case::both("model_index_status,miss_count", Some("model_index_status"), &["miss_count"])]
#[tokio::test]
async fn one_statistic_is_asked_by_name(
    #[case] asked: &str,
    #[case] cluster: Option<&str>,
    #[case] node: &[&str],
) {
    let (mut whole, of_node) = stats(&format!("/_plugins/_knn/_local/stats/{asked}")).await;
    whole.as_object_mut().unwrap().remove("_nodes");
    let shown: Vec<_> = whole.as_object().unwrap().keys().cloned().collect();
    assert_eq!(shown, Vec::from_iter(cluster));
    assert_eq!(of_node.keys().collect::<Vec<_>>(), node);
}

/// OpenSearch counts most searches twice for each shard, Edgewit once.
#[rstest]
#[case::nearest(json!({"k": 1}), "knn_query_requests", "knn_query_with_filter_requests")]
#[case::distance(json!({"max_distance": 1}), "max_distance_query_requests", "max_distance_query_with_filter_requests")]
#[case::score(json!({"min_score": 0.5}), "min_score_query_requests", "min_score_query_with_filter_requests")]
#[tokio::test]
async fn searches_of_vectors_are_counted(
    #[case] mut query: Value,
    #[case] all: &str,
    #[case] filtered: &str,
) {
    let index = unique_name("counted");
    let method = json!({"name": "hnsw", "engine": "lucene", "space_type": "l2"});
    let vector = json!({"type": "knn_vector", "dimension": 1, "method": method});
    let body = json!({"settings": {"index.knn": true}, "mappings": {"properties": {"v": vector}}});
    put_index(&index, Some(&body)).await;
    let count = async |name: &str| {
        let (_, node) = stats(&format!("/_plugins/_knn/stats/{name}")).await;
        node[name].as_u64().unwrap()
    };
    let before = (count(all).await, count(filtered).await);
    query["vector"] = json!([1]);
    query["filter"] = json!({"match_all": {}});
    let search = json!({"query": {"knn": {"v": query}}}).to_string();
    ok("POST", &format!("/{index}/_search"), Some(&search)).await;
    assert!(count(all).await > before.0);
    assert!(count(filtered).await > before.1);
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn an_unknown_node_has_no_statistics() {
    let (_, answer) = call("GET", "/_plugins/_knn/none/stats/hit_count", None).await;
    let nodes = json!({"total": 0, "successful": 0, "failed": 0});
    assert_eq!(answer["_nodes"], nodes);
    assert_eq!(answer["nodes"], json!({}));
}
