//! `GET /_nodes/stats`: the one node's statistics. The numbers are the machine's and the process's, so the checks are
//! on the shape clients and exporters read, not on values; both servers answer every check.
//! <https://docs.opensearch.org/3.10/api-reference/nodes-apis/nodes-stats/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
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
