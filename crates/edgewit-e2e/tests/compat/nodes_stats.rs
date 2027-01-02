//! `GET /_nodes/stats`: the one node's statistics. The numbers are the machine's and the process's, so the checks are
//! on the shape clients and exporters read, not on values; both servers answer every check.
//! <https://docs.opensearch.org/3.10/api-reference/nodes-apis/nodes-stats/>

use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, created, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// The one node of a `_nodes/stats` answer, after checking the header.
fn only_node(answer: &Value) -> &Value {
    assert_eq!(
        answer["_nodes"],
        json!({"total": 1, "successful": 1, "failed": 0}),
        "{answer}"
    );
    let nodes = answer["nodes"].as_object().expect("nodes");
    assert_eq!(nodes.len(), 1, "{answer}");
    nodes.values().next().unwrap()
}

fn number(node: &Value, pointer: &str) -> u64 {
    node.pointer(pointer)
        .and_then(Value::as_u64)
        .unwrap_or_else(|| panic!("{pointer} in {node}"))
}

#[tokio::test]
async fn nodes_stats_report_memory_cpu_disk_and_the_process() {
    let node = only_node(&ok("GET", "/_nodes/stats", None).await).clone();
    for field in [
        "timestamp",
        "name",
        "transport_address",
        "host",
        "ip",
        "roles",
        "attributes",
    ] {
        assert!(!node[field].is_null(), "{field} in {node}");
    }
    let total = number(&node, "/os/mem/total_in_bytes");
    assert!(total > 0, "{node}");
    assert_eq!(
        number(&node, "/os/mem/free_in_bytes") + number(&node, "/os/mem/used_in_bytes"),
        total
    );
    assert!(number(&node, "/os/mem/used_percent") <= 100);
    assert!(
        node.pointer("/os/cpu/percent").is_some_and(Value::is_i64),
        "{node}"
    );
    assert!(number(&node, "/os/swap/total_in_bytes") >= number(&node, "/os/swap/free_in_bytes"));

    assert!(number(&node, "/process/open_file_descriptors") > 0);
    assert!(
        number(&node, "/process/max_file_descriptors")
            >= number(&node, "/process/open_file_descriptors")
    );
    assert!(number(&node, "/process/mem/total_virtual_in_bytes") > 0);
    number(&node, "/process/cpu/total_in_millis");

    let disk = number(&node, "/fs/total/total_in_bytes");
    assert!(disk > 0, "{node}");
    assert!(number(&node, "/fs/total/free_in_bytes") <= disk);
    assert!(
        number(&node, "/fs/total/available_in_bytes") <= number(&node, "/fs/total/free_in_bytes")
    );
    let data = node["fs"]["data"].as_array().expect("fs.data");
    assert!(!data.is_empty() && data[0]["path"].is_string(), "{node}");

    number(&node, "/indices/docs/count");
    number(&node, "/indices/store/size_in_bytes");
    number(&node, "/indices/indexing/index_total");
    number(&node, "/indices/search/query_total");
}

#[tokio::test]
async fn nodes_stats_count_the_documents_written() {
    let name = unique_name("nodes-stats");
    let body = json!({
        "settings": {"number_of_replicas": 0},
        "mappings": {"properties": {"n": {"type": "integer"}}},
    });
    put_index(&name, Some(&body)).await;
    let docs = |answer: &Value| number(only_node(answer), "/indices/docs/count");
    let line = format!("{{\"index\":{{\"_index\":\"{name}\"}}}}\n{{\"n\":1}}\n");
    let bulk = line.repeat(5);
    let written = ok("POST", "/_bulk?refresh=true", Some(&bulk)).await;
    assert_eq!(written["errors"], false, "{written}");
    let after = ok("GET", "/_nodes/_local/stats/indices/docs", None).await;
    delete_index_quietly(&name).await;

    // Other tests write and delete at the same time: the node holds at least these five.
    assert!(docs(&after) >= 5, "{after}");
    let indices = &only_node(&after)["indices"];
    assert!(
        indices.get("store").is_none(),
        "only docs asked for: {indices}"
    );
}

#[tokio::test]
async fn nodes_stats_answer_only_the_metrics_named() {
    let node = only_node(&ok("GET", "/_nodes/stats/os,fs", None).await).clone();
    assert!(node["os"].is_object() && node["fs"].is_object(), "{node}");
    let selection = ok("GET", "/_nodes/stats/adaptive_selection", None).await;
    let section = &only_node(&selection)["adaptive_selection"];
    assert!(section.is_object(), "{selection}");
    for absent in ["indices", "process"] {
        assert!(node.get(absent).is_none(), "{absent} in {node}");
    }
    let nobody = ok(
        "GET",
        &format!("/_nodes/{}/stats", unique_name("nobody")),
        None,
    )
    .await;
    assert_eq!(
        nobody["_nodes"],
        json!({"total": 0, "successful": 0, "failed": 0})
    );
    assert_eq!(nobody["nodes"], json!({}));
}

#[rstest]
#[case::unknown_metric(
    "/_nodes/stats/foo",
    "request [/_nodes/stats/foo] contains unrecognized metric: [foo]"
)]
#[case::unknown_metrics(
    "/_nodes/stats/os,foo,bar",
    "request [/_nodes/stats/os,foo,bar] contains unrecognized metrics: [bar], [foo]"
)]
#[case::all_and_others(
    "/_nodes/stats/os,_all",
    "request [/_nodes/stats/os,_all] contains _all and individual metrics [os,_all]"
)]
#[case::index_metric_without_indices(
    "/_nodes/stats/os/docs",
    "request [/_nodes/stats/os/docs] contains index metrics [docs] but indices stats not requested"
)]
#[case::index_metric_with_all(
    "/_nodes/stats/_all/docs",
    "request [/_nodes/stats/_all/docs] contains index metrics [docs] but all stats requested"
)]
#[case::unknown_index_metric(
    "/_nodes/stats/indices/foo",
    "request [/_nodes/stats/indices/foo] contains unrecognized index metric: [foo]"
)]
#[case::unknown_parameter(
    "/_nodes/stats?bogus=1",
    "request [/_nodes/stats] contains unrecognized parameter: [bogus]"
)]
#[tokio::test]
async fn nodes_stats_refuse_what_opensearch_refuses(#[case] path: &str, #[case] reason: &str) {
    assert_eq!(
        refused("GET", path, None).await,
        (
            400,
            "illegal_argument_exception".to_owned(),
            reason.to_owned()
        )
    );
}

#[tokio::test]
async fn nodes_stats_accept_opensearchs_parameters_and_other_metrics() {
    for path in [
        "/_nodes/stats?level=node&timeout=5s&include_segment_file_sizes=true",
        "/_nodes/stats/jvm,thread_pool,breaker",
        "/_nodes/_all/stats/indices/_all",
    ] {
        let (status, answer) = call("GET", path, None).await;
        assert_eq!(status.as_u16(), 200, "{path} -> {answer}");
    }
}

/// The keys of `value` and of the objects in it, with the kinds of the other values.
fn shape(value: &Value) -> Value {
    match value {
        Value::Object(fields) => fields
            .iter()
            .map(|(name, value)| (name.clone(), shape(value)))
            .collect(),
        Value::Number(_) => json!("number"),
        other => other.clone(),
    }
}

#[rstest]
#[case::transport("transport", json!({
    "server_open": "number",
    "total_outbound_connections": "number",
    "rx_count": "number",
    "rx_size_in_bytes": "number",
    "tx_count": "number",
    "tx_size_in_bytes": "number",
}))]
#[case::discovery("discovery", json!({
    "cluster_state_queue": {"total": "number", "pending": "number", "committed": "number"},
    "published_cluster_states": {
        "full_states": "number", "incompatible_diffs": "number", "compatible_diffs": "number"
    },
    "cluster_state_stats": {
        "overall": {"update_count": "number", "total_time_in_millis": "number", "failed_count": "number"}
    },
}))]
#[case::task_cancellation("task_cancellation", json!({
    "search_task": {"current_count_post_cancel": "number", "total_count_post_cancel": "number"},
    "search_shard_task": {"current_count_post_cancel": "number", "total_count_post_cancel": "number"},
}))]
#[case::shard_indexing_pressure("shard_indexing_pressure", json!({
    "stats": {},
    "total_rejections_breakup_shadow_mode": {
        "node_limits": "number",
        "no_successful_request_limits": "number",
        "throughput_degradation_limits": "number",
    },
    "enabled": false,
    "enforced": false,
}))]
#[case::segment_replication_backpressure(
    "segment_replication_backpressure",
    json!({"total_rejected_requests": "number"})
)]
#[case::repositories("repositories", json!([]))]
#[case::caches("caches", json!({
    "request_cache": {
        "size_in_bytes": "number",
        "evictions": "number",
        "hit_count": "number",
        "miss_count": "number",
        "item_count": "number",
        "store_name": "opensearch_onheap",
    },
}))]
#[case::remote_store("remote_store", json!({"last_successful_fetch_of_pinned_timestamps": "number"}))]
#[tokio::test]
async fn a_section_has_opensearchs_shape(#[case] metric: &str, #[case] expected: Value) {
    let answer = ok("GET", &format!("/_nodes/stats/{metric}"), None).await;
    let node = only_node(&answer);

    assert_eq!(shape(&node[metric]), expected);
    // Every answer has it, whatever was asked for.
    assert!(number(node, "/native_memory/total_estimated_bytes") > 0);
}

#[tokio::test]
async fn an_answer_that_is_kept_is_in_the_caches() {
    let name = unique_name("nodes-caches");
    put_index(&name, None).await;
    let path = format!("/{name}/_doc/1?refresh=true");
    created("PUT", &path, r#"{"n": 1}"#).await;
    let counted = async || {
        let answer = ok("GET", "/_nodes/stats/caches", None).await;
        number(only_node(&answer), "/caches/request_cache/hit_count")
    };
    let before = counted().await;

    for _ in 0..3 {
        let path = format!("/{name}/_search?size=0&request_cache=true");
        ok("POST", &path, Some(r#"{"query": {"match_all": {}}}"#)).await;
    }
    let after = counted().await;
    delete_index_quietly(&name).await;

    assert!(after >= before + 2, "{before} {after}");
}

#[tokio::test]
async fn a_level_shows_each_index_or_shard() {
    let name = unique_name("nodes-levels");
    let body = json!({"settings": {"number_of_shards": 2, "number_of_replicas": 0}});
    put_index(&name, Some(&body)).await;
    let path = format!("/{name}/_doc/1?refresh=true");
    created("PUT", &path, r#"{"n": 1}"#).await;

    let indices = ok("GET", "/_nodes/stats/indices/docs?level=indices", None).await;
    let shards = ok("GET", "/_nodes/stats/indices/docs?level=shards", None).await;
    let node = ok("GET", "/_nodes/stats/indices/docs?level=node", None).await;
    delete_index_quietly(&name).await;

    let indices = &only_node(&indices)["indices"];
    assert!(indices["docs"].is_object() && indices.get("shards").is_none());
    assert_eq!(
        indices["indices"][&name],
        json!({"docs": {"count": 1, "deleted": 0}})
    );

    let shards = &only_node(&shards)["indices"];
    assert!(shards["docs"].is_object() && shards.get("indices").is_none());
    let copies = shards["shards"][&name].as_array().expect("shards");
    let mut count = 0;
    for (number, copy) in copies.iter().enumerate() {
        assert_eq!(copy.as_object().map(Map::len), Some(1), "{copy}");
        let shard = &copy[number.to_string()];
        assert_eq!(shard["routing"]["state"], "STARTED", "{copy}");
        assert_eq!(shard["routing"]["primary"], true, "{copy}");
        assert!(shard.get("store").is_none(), "{copy}");
        count += shard["docs"]["count"].as_u64().unwrap();
    }
    assert_eq!((copies.len(), count), (2, 1));

    let node = &only_node(&node)["indices"];
    assert!(node.get("indices").is_none() && node.get("shards").is_none());
}

/// Only the statistics of indices have levels.
#[tokio::test]
async fn a_level_matters_only_to_indices() {
    ok("GET", "/_nodes/stats/os?level=zz", None).await;
}

#[tokio::test]
async fn what_counts_as_a_search_that_runs_on_is_set_in_milliseconds() {
    let path = "/_cluster/settings?include_defaults=true&flat_settings=true";
    let defaults = &ok("GET", path, None).await["defaults"];
    assert_eq!(defaults["task_cancellation.duration_millis"], "10000");
    assert_eq!(defaults["task_cancellation.enabled"], "true");

    for (name, value, kind, reason) in [
        (
            "duration_millis",
            "5s",
            "illegal_argument_exception",
            "Failed to parse value [5s] for setting [task_cancellation.duration_millis]",
        ),
        (
            "enabled",
            "maybe",
            "illegal_argument_exception",
            "Failed to parse value [maybe] as only [true] or [false] are allowed.",
        ),
        (
            "interval_millis",
            "100",
            "settings_exception",
            "persistent setting [task_cancellation.interval_millis], not recognized",
        ),
    ] {
        let body = format!(r#"{{"persistent": {{"task_cancellation.{name}": "{value}"}}}}"#);
        assert_eq!(
            refused("PUT", "/_cluster/settings", Some(&body)).await,
            (400, kind.to_owned(), reason.to_owned())
        );
    }
}
