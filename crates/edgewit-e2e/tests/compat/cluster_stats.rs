//! `GET /_cluster/stats`, one node's part of it, and one metric.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-stats/>
//!
//! Other tests' indices may exist on the shared server, so their number is not asserted.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

fn number(stats: &Value, pointer: &str) -> u64 {
    stats
        .pointer(pointer)
        .and_then(Value::as_u64)
        .unwrap_or_else(|| panic!("{pointer} in {stats}"))
}

/// The entry of `list` (at `pointer`) named `name`.
fn named<'a>(stats: &'a Value, pointer: &str, name: &str) -> &'a Value {
    let list = stats.pointer(pointer).and_then(Value::as_array);
    list.and_then(|list| list.iter().find(|entry| entry["name"] == name))
        .unwrap_or_else(|| panic!("[{name}] of {pointer} in {stats}"))
}

#[tokio::test]
async fn the_whole_cluster_is_summed_up() {
    let index = unique_name("cluster-stats");
    let body = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 0},
        "mappings": {"properties": {
            "title": {"type": "text", "analyzer": "english", "fields": {"raw": {"type": "keyword"}}},
            "place": {"properties": {"at": {"type": "geo_point"}}},
        }},
    });
    assert_eq!(put_index(&index, Some(&body)).await.status(), 200);
    let doc = "{\"index\":{\"_id\":\"1\"}}\n{\"title\":\"one\"}\n";
    let bulk = format!("/{index}/_bulk?refresh=true");
    ok("POST", &bulk, Some(doc)).await;

    let stats = ok("GET", "/_cluster/stats", None).await;

    delete_index_quietly(&index).await;
    assert_eq!(
        stats["_nodes"],
        json!({"total": 1, "successful": 1, "failed": 0})
    );
    for field in ["cluster_name", "cluster_uuid", "status"] {
        assert!(stats[field].is_string(), "{field} in {stats}");
    }
    assert!(number(&stats, "/timestamp") > 0);
    assert!(number(&stats, "/indices/count") >= 1);
    assert!(number(&stats, "/indices/shards/total") >= 2);
    assert!(number(&stats, "/indices/shards/primaries") >= 2);
    assert!(number(&stats, "/indices/shards/index/shards/max") >= 2);
    assert!(stats["indices"]["shards"]["index"]["replication"]["avg"].is_f64());
    assert!(number(&stats, "/indices/docs/count") >= 1);
    assert!(number(&stats, "/indices/store/size_in_bytes") > 0);
    assert!(number(&stats, "/indices/segments/count") >= 1);
    for kind in ["text", "keyword", "geo_point", "object"] {
        let used = named(&stats, "/indices/mappings/field_types", kind);
        assert!(used["count"].as_u64() >= Some(1), "{used}");
        assert!(used["index_count"].as_u64() >= Some(1), "{used}");
    }
    named(&stats, "/indices/analysis/built_in_analyzers", "english");

    assert_eq!(stats["nodes"]["count"]["total"], 1);
    assert_eq!(stats["nodes"]["count"]["data"], 1);
    assert_eq!(stats["nodes"]["count"]["cluster_manager"], 1);
    assert_eq!(stats["nodes"]["count"]["coordinating_only"], 0);
    assert_eq!(stats["nodes"]["versions"], json!(["3.10.1"]));
    assert!(number(&stats, "/nodes/os/available_processors") > 0);
    assert_eq!(
        stats["nodes"]["os"]["names"],
        json!([{"name": "Linux", "count": 1}])
    );
    assert!(number(&stats, "/nodes/os/mem/total_in_bytes") > 0);
    assert!(number(&stats, "/nodes/process/open_file_descriptors/avg") > 0);
    assert!(number(&stats, "/nodes/fs/total_in_bytes") > 0);
    assert!(stats["nodes"]["ingest"]["number_of_pipelines"].is_u64());
    assert!(stats["nodes"]["plugins"].is_array());
}

#[tokio::test]
async fn a_metric_shows_its_part_alone() {
    let os = ok("GET", "/_cluster/stats/os/nodes/_all", None).await;
    let docs = ok("GET", "/_cluster/stats/indices/docs/nodes/_all", None).await;

    let keys = |value: &Value| {
        let object = value.as_object().expect("an object");
        let mut keys: Vec<String> = object.keys().cloned().collect();
        keys.sort_unstable();
        keys
    };
    assert!(os.get("indices").is_none(), "{os}");
    assert_eq!(keys(&os["nodes"]), ["count", "os", "versions"]);
    assert!(docs.get("nodes").is_none(), "{docs}");
    assert_eq!(keys(&docs["indices"]), ["count", "docs"]);
}

#[tokio::test]
async fn no_node_matching_leaves_nothing_to_count() {
    let stats = ok("GET", "/_cluster/stats/nodes/no-such-node", None).await;

    assert_eq!(
        stats["_nodes"],
        json!({"total": 0, "successful": 0, "failed": 0})
    );
    assert!(stats.get("status").is_none(), "{stats}");
    assert_eq!(stats["indices"]["count"], 0);
    assert_eq!(stats["indices"]["shards"], json!({}));
    assert_eq!(stats["nodes"]["versions"], json!([]));
}

#[rstest]
#[case::unknown_metric(
    "/_cluster/stats/os,bogus/nodes/_all",
    "request [/_cluster/stats/os,bogus/nodes/_all] contains unrecognized metric: [bogus]"
)]
#[case::index_metric_alone(
    "/_cluster/stats/os/docs/nodes/_all",
    "request [/_cluster/stats/os/docs/nodes/_all] contains index metrics [docs] but indices stats not requested"
)]
#[case::bad_timeout(
    "/_cluster/stats?timeout=1x",
    "failed to parse setting [ClusterStatsRequest.timeout] with value [1x] as a time value: unit is missing or unrecognized"
)]
#[case::unknown_parameter(
    "/_cluster/stats?bogus=1",
    "request [/_cluster/stats] contains unrecognized parameter: [bogus]"
)]
#[tokio::test]
async fn a_bad_request_is_refused(#[case] path: &str, #[case] reason: &str) {
    let answer = refused("GET", path, None).await;

    let kind = "illegal_argument_exception".to_owned();
    assert_eq!(answer, (400, kind, reason.to_owned()));
}
