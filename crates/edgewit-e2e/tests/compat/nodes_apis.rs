//! `_nodes/usage`, `_nodes/hot_threads`, `_nodes/reload_secure_settings` and `_nodes/{node_id}/info/{metric}`. The numbers are
//! the server's own, so the checks are on what one test can cause and on the shape of an answer.
//! <https://docs.opensearch.org/3.10/api-reference/nodes-apis/index/>

use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
    refused_definitions::told,
};

/// What the one node of the server answers to `path`.
async fn node(method: &str, path: &str, body: Option<&str>) -> Map<String, Value> {
    let answer = ok(method, path, body).await;
    let counted = json!({"total": 1, "successful": 1, "failed": 0});
    assert_eq!(answer["_nodes"], counted, "{path}: {answer}");
    let nodes = answer["nodes"].as_object().unwrap();
    nodes.values().next().unwrap().as_object().unwrap().clone()
}

/// How often the server counted `pointer`.
async fn count(pointer: &str) -> u64 {
    let usage = Value::Object(node("GET", "/_nodes/usage", None).await);
    let count = usage.pointer(pointer).and_then(Value::as_u64);
    count.unwrap_or_default()
}

#[tokio::test]
async fn usage_counts_requests_and_aggregations() {
    let index = unique_name("usage");
    let mapping = json!({"mappings": {"properties": {"kind": {"type": "keyword"}}}});
    put_index(&index, Some(&mapping)).await;
    let rare = "/aggregations/rare_terms/bytes";
    let validated = "/rest_actions/validate_query_action";
    let (aggregations, requests) = (count(rare).await, count(validated).await);

    let body = r#"{"size": 0, "aggs": {"kinds": {"rare_terms": {"field": "kind"}}}}"#;
    ok("POST", &format!("/{index}/_search"), Some(body)).await;
    ok("GET", &format!("/{index}/_validate/query"), None).await;

    assert!(count(rare).await > aggregations);
    assert!(count(validated).await > requests);
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::every("/_nodes/usage", &["aggregations", "rest_actions", "since", "timestamp"])]
#[case::requests("/_nodes/usage/rest_actions", &["rest_actions", "since", "timestamp"])]
#[case::aggregations("/_nodes/usage/aggregations", &["aggregations", "since", "timestamp"])]
#[case::one_unknown("/_nodes/_local/usage/rest_actions,x", &["rest_actions", "since", "timestamp"])]
#[case::unknown("/_nodes/_local/usage/x", &["since", "timestamp"])]
#[case::reload("/_nodes/_local/usage/_all", &["aggregations", "rest_actions", "since", "timestamp"])]
#[tokio::test]
async fn usage_shows_what_the_path_names(#[case] path: &str, #[case] names: &[&str]) {
    let node = node("GET", path, None).await;
    assert_eq!(node.keys().collect::<Vec<_>>(), names);
}

#[rstest]
#[case::data("data:true", 1)]
#[case::no_value("ingest:", 1)]
#[case::manager("x,cluster_manager:true", 1)]
#[case::older_name("master:true", 1)]
#[case::taken_away("_all,data:false", 0)]
#[case::added_again("data:false,_all", 1)]
#[case::coordinating_only("coordinating_only:true", 0)]
#[case::attribute("no:such", 0)]
#[tokio::test]
async fn a_path_names_nodes_by_what_they_do(#[case] filter: &str, #[case] nodes: u64) {
    let answer = ok("GET", &format!("/_nodes/{filter}/usage"), None).await;
    assert_eq!(answer["_nodes"]["total"], nodes, "{answer}");
}

#[tokio::test]
async fn a_path_names_nodes_by_address() {
    let answer = ok("GET", "/_nodes/_local/transport", None).await;
    let mut nodes = answer["nodes"].as_object().unwrap().values();
    let address = nodes.next().unwrap()["ip"].as_str().unwrap();
    let (network, _) = address.rsplit_once('.').unwrap();

    let answer = ok("GET", &format!("/_nodes/{network}.*/usage"), None).await;
    assert_eq!(answer["_nodes"]["total"], 1, "{answer}");
}

#[rstest]
#[case::usage("GET", "/_nodes/nothing/usage")]
#[case::info("GET", "/_nodes/nothing/info/http")]
#[case::reload("POST", "/_nodes/nothing/reload_secure_settings")]
#[tokio::test]
async fn no_node_of_a_name_is_no_answer(#[case] method: &str, #[case] path: &str) {
    let answer = ok(method, path, None).await;
    let counted = json!({"total": 0, "successful": 0, "failed": 0});
    assert_eq!(
        (&answer["_nodes"], &answer["nodes"]),
        (&counted, &json!({}))
    );
}

#[rstest]
#[case::one("http", true)]
#[case::two("os,http", true)]
#[case::every("_all", true)]
#[case::unknown("x", false)]
#[tokio::test]
async fn info_shows_the_metrics_named(#[case] metric: &str, #[case] http: bool) {
    let node = node("GET", &format!("/_nodes/_local/info/{metric}"), None).await;
    assert_eq!(node.contains_key("http"), http);
    assert!(node.contains_key("version"));
}

#[rstest]
#[case::every("/_nodes/hot_threads?interval=20ms", "20ms", 3, true)]
#[case::chosen(
    "/_nodes/_local/hot_threads?interval=10ms&threads=9&ignore_idle_threads=false&snapshots=2",
    "10ms",
    9,
    false
)]
#[case::of_the_cluster("/_cluster/nodes/hot_threads?interval=10ms&type=cpu", "10ms", 3, true)]
#[case::of_the_clusters_node("/_cluster/nodes/_local/hot_threads?interval=10ms", "10ms", 3, true)]
#[case::older_name("/_nodes/hotthreads?interval=10ms", "10ms", 3, true)]
#[tokio::test]
async fn hot_threads_start_with_the_node_and_what_was_asked(
    #[case] path: &str,
    #[case] interval: &str,
    #[case] threads: u32,
    #[case] ignores_idle: bool,
) {
    let (_, text) = call("GET", path, None).await;
    let text = text.as_str().unwrap();
    let mut lines = text.lines();
    assert!(lines.next().unwrap().starts_with("::: {"), "{text}");
    let asked = format!(
        "Z, interval={interval}, busiestThreads={threads}, ignoreIdleThreads={ignores_idle}:"
    );
    let line = lines.next().unwrap();
    assert!(line.starts_with("   Hot threads at 20"), "{text}");
    assert!(line.ends_with(&asked), "{text}");
}

#[rstest]
#[case::no_node("/_nodes/nothing/hot_threads")]
#[case::unknown_type("/_nodes/hot_threads?type=x")]
#[case::below_zero("/_nodes/hot_threads?threads=-1")]
#[tokio::test]
async fn hot_threads_of_nothing_are_an_empty_text(#[case] path: &str) {
    let (status, text) = call("GET", path, None).await;
    assert_eq!((status.as_u16(), text), (200, Value::Null));
}

#[rstest]
#[case::usage(
    "GET",
    "/_nodes/usage?x=1",
    "request [/_nodes/usage] contains unrecognized parameter: [x]"
)]
#[case::usage_timeout(
    "GET",
    "/_nodes/usage?timeout=x",
    "failed to parse setting [NodesUsageRequest.timeout] with value [x] as a time value: unit is missing or unrecognized"
)]
#[case::threads(
    "GET",
    "/_nodes/hot_threads?threads=x",
    "Failed to parse int parameter [threads] with value [x]"
)]
#[case::interval(
    "GET",
    "/_nodes/hot_threads?interval=x",
    "failed to parse setting [interval] with value [x] as a time value: unit is missing or unrecognized"
)]
#[case::idle(
    "GET",
    "/_nodes/hot_threads?ignore_idle_threads=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::no_snapshots(
    "GET",
    "/_nodes/hot_threads?snapshots=0",
    "[0] is not a valid value for [snapshots], it must be between 1 and [500] (configurable via \
     [monitor.jvm.hot_threads.max_snapshots])"
)]
#[case::many_snapshots(
    "GET",
    "/_nodes/hot_threads?snapshots=501",
    "[501] is not a valid value for [snapshots], it must be between 1 and [500] (configurable via \
     [monitor.jvm.hot_threads.max_snapshots])"
)]
#[case::threads_timeout(
    "GET",
    "/_nodes/hot_threads?timeout=x",
    "failed to parse setting [NodesHotThreadsRequest.timeout] with value [x] as a time value: unit is missing or \
     unrecognized"
)]
#[case::reload_timeout(
    "POST",
    "/_nodes/reload_secure_settings?timeout=x",
    "failed to parse setting [NodesReloadSecureSettingsRequest.timeout] with value [x] as a time value: unit is missing \
     or unrecognized"
)]
#[case::info(
    "GET",
    "/_nodes/_local/info/http?x=1",
    "request [/_nodes/_local/info/http] contains unrecognized parameter: [x]"
)]
#[tokio::test]
async fn a_bad_parameter_is_refused(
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
#[case::nothing(None, false)]
#[case::empty_object(Some("{}"), false)]
#[case::empty_password(Some(r#"{"secure_settings_password": ""}"#), false)]
#[case::password_of_no_keystore(Some(r#"{"secure_settings_password": "changeme"}"#), true)]
#[tokio::test]
async fn secure_settings_are_read_again(#[case] body: Option<&str>, #[case] fails: bool) {
    let node = node("POST", "/_nodes/reload_secure_settings", body).await;
    let failure = node.get("reload_exception");
    assert_eq!(failure.is_some(), fails, "{node:?}");
    if let Some(failure) = failure {
        let expected = json!([
            "security_exception",
            "Provided keystore password was incorrect"
        ]);
        assert_eq!(json!([failure["type"], failure["reason"]]), expected);
    }
}

#[tokio::test]
async fn a_body_that_reload_cannot_read_is_refused() {
    let mut answers = Vec::new();
    for body in [
        "[]",
        r#""a""#,
        r#"{"x": 1}"#,
        r#"{"secure_settings_passwort": ""}"#,
        r#"{"secure_settings_password": 1}"#,
        r#"{"secure_settings_password": null}"#,
        r#"{"secure_settings_password": {}}"#,
    ] {
        let (status, answer) = call("POST", "/_nodes/reload_secure_settings", Some(body)).await;
        answers.push(json!([body, status.as_u16(), told(&answer["error"])]));
    }
    insta::assert_json_snapshot!("unreadable_reload_bodies", answers);
}
