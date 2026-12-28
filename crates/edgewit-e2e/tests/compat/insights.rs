//! `GET /_insights/top_queries`: the searches that cost most.
//! <https://docs.opensearch.org/3.10/observing-your-data/query-insights/top-n-queries/>

use std::time::Duration;

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    index::changing_cluster,
};

const TOP: &str = "/_insights/top_queries";
const LIVE: &str = "/_insights/live_queries";

/// The records with `query` as soon as there are any: OpenSearch takes a few seconds.
async fn records(query: &str) -> Vec<Value> {
    for _ in 0..60 {
        let mut shown = ok("GET", &format!("{TOP}?{query}"), None).await;
        let records: Vec<Value> =
            serde_json::from_value(shown["top_queries"].take()).expect("a list");
        if !records.is_empty() {
            return records;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("no records with {query}");
}

/// The fields of `record`, without those that only a server with users has.
fn fields(record: &Value) -> Vec<&str> {
    let names = record.as_object().expect("an object").keys();
    let of_users = ["username", "user_roles", "backend_roles"];
    names
        .map(String::as_str)
        .filter(|name| !of_users.contains(name))
        .collect()
}

#[rstest]
#[case::latency("latency")]
#[case::cpu("cpu")]
#[case::memory("memory")]
#[tokio::test]
async fn the_highest_searches_come_first(#[case] metric: &str) {
    ok("GET", "/_search?size=1", None).await;
    let whole = records(&format!("type={metric}")).await;
    let short = [
        "failed",
        "group_by",
        "id",
        "indices",
        "labels",
        "measurements",
        "node_id",
        "search_type",
        "source_truncated",
        "timestamp",
        "total_shards",
        "wlm_group_id",
    ];
    let mut all = [
        &short[..],
        &["phase_latency_map", "source", "task_resource_usages"],
    ]
    .concat();
    all.sort_unstable();
    assert_eq!(fields(&whole[0]), all);
    let number = |record: &Value| record["measurements"][metric]["number"].as_f64();
    assert!(whole.is_sorted_by(|one, other| number(one) >= number(other)));

    let records = records(&format!("type={metric}&verbose=false&recommendations=true")).await;
    let mut shown = records[0].clone();
    let recommended = shown
        .as_object_mut()
        .and_then(|shown| shown.remove("recommendations"));
    assert_eq!(recommended, Some(json!([])));
    assert_eq!(fields(&shown), short);
}

#[rstest]
#[case::node("/nope")]
#[case::id("?id=nope")]
#[tokio::test]
async fn nothing_fits(#[case] rest: &str) {
    let shown = ok("GET", &format!("{TOP}{rest}"), None).await;
    assert_eq!(shown, json!({"top_queries": []}));
}

#[rstest]
#[case::metric(
    "type=x&zz=1",
    "request [/_insights/top_queries] contains invalid metric type [x]"
)]
#[case::one_time(
    "from=2026-01-01T00:00:00.000Z",
    "request [/_insights/top_queries] is missing one of the time parameters. Both must be provided"
)]
#[case::from(
    "from=2026-01-01&to=x",
    "request [/_insights/top_queries] contains invalid 'from' date format. Expected ISO8601 format string \
     (YYYY-MM-DD'T'HH:mm:ss.SSSZ): [2026-01-01]"
)]
#[case::order(
    "from=2026-01-02T00:00:00.000Z&to=2026-01-01T00:00:00.000Z",
    "request [/_insights/top_queries] contains invalid time range. 'from' date [2026-01-02T00:00:00.000Z] must be \
     before 'to' date [2026-01-01T00:00:00.000Z]"
)]
#[case::verbose(
    "verbose=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::unknown(
    "zz=1",
    "request [/_insights/top_queries] contains unrecognized parameter: [zz]"
)]
#[tokio::test]
async fn a_parameter_cannot_be(#[case] query: &str, #[case] reason: &str) {
    let expected = (
        400,
        "illegal_argument_exception".to_owned(),
        reason.to_owned(),
    );
    let path = format!("{TOP}?{query}");
    assert_eq!(refused("GET", &path, None).await, expected);
}

#[rstest]
#[case::short(
    "latency.window_size",
    "30s",
    "failed to parse value [30s] for setting [search.insights.top_queries.latency.window_size], must be >= [1m]"
)]
#[case::long(
    "cpu.window_size",
    "25h",
    "Window size setting should be between [1m, 1d], was (1d)"
)]
#[case::odd(
    "memory.window_size",
    "2m",
    "Window size should be a multiple of 1 hour, or one of [1m, 5m, 10m, 30m], was (2m)"
)]
#[case::many(
    "latency.top_n_size",
    "101",
    "Failed to parse value [101] for setting [search.insights.top_queries.latency.top_n_size] must be <= 100"
)]
#[case::length(
    "max_source_length",
    "-1",
    "Failed to parse value [-1] for setting [search.insights.top_queries.max_source_length] must be >= 0"
)]
#[tokio::test]
async fn a_setting_cannot_be(#[case] name: &str, #[case] value: &str, #[case] reason: &str) {
    let name = format!("search.insights.top_queries.{name}");
    let body = json!({"transient": {name: value}}).to_string();
    let expected = (
        400,
        "illegal_argument_exception".to_owned(),
        reason.to_owned(),
    );
    let refused = refused("PUT", "/_cluster/settings", Some(&body)).await;
    assert_eq!(refused, expected);
}

#[rstest]
#[case::metric(
    "sort=x",
    "request [/_insights/live_queries] contains invalid sort metric type [x]"
)]
#[case::no_size(
    "size=0",
    "request [/_insights/live_queries] contains invalid size parameter [0]. size must be positive"
)]
#[case::flag(
    "verbose=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::unknown(
    "zz=1",
    "request [/_insights/live_queries] contains unrecognized parameter: [zz]"
)]
#[tokio::test]
async fn live_queries_cannot_be_asked_for(#[case] query: &str, #[case] reason: &str) {
    let path = format!("{LIVE}?{query}");
    let expected = "illegal_argument_exception".to_owned();
    let expected = (400, expected, reason.to_owned());
    assert_eq!(refused("GET", &path, None).await, expected);
}

#[tokio::test]
async fn searches_that_ended_are_kept_once_somebody_asked() {
    let path = format!("{LIVE}?use_finished_cache=true");
    let first = ok("GET", &path, None).await;
    assert!(first["live_queries"].is_array() && first["finished_queries"].is_array());
    let size = json!({"size": 3, "query": {"term": {"ended_and_kept": 1}}});
    ok("POST", "/_search", Some(&size.to_string())).await;
    for _ in 0..60 {
        let shown = ok("GET", &path, None).await;
        let ended = shown["finished_queries"].as_array().expect("a list");
        let source = |one: &&Value| one["source"].to_string().contains("ended_and_kept");
        if let Some(one) = ended.iter().find(source) {
            let told = (&one["status"], &one["failed"]);
            assert_eq!(told, (&json!("completed"), &json!(false)));
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("the search is not kept");
}

#[tokio::test]
async fn insights_have_settings_with_short_names() {
    let _changing = changing_cluster().await;
    let body = json!({"memory": {"enabled": true, "top_n_size": 9, "window_size": "10m"}});
    let set = ok("PUT", "/_insights/settings", Some(&body.to_string())).await;
    let shown = ok("GET", "/_insights/settings/MEMORY", None).await;
    let whole = ok("GET", "/_insights/settings", None).await;
    let nothing = ok("GET", "/_insights/settings/x", None).await;
    let none = json!({"search.insights.top_queries.memory.*": null});
    let reset = json!({"persistent": none, "transient": none}).to_string();
    ok("PUT", "/_cluster/settings", Some(&reset)).await;

    assert_eq!(set, json!({"acknowledged": true}));
    assert_eq!(shown, json!({"persistent": body}));
    assert_eq!(whole["persistent"]["memory"], body["memory"]);
    assert_eq!(whole["persistent"]["grouping"], json!({"group_by": "none"}));
    assert_eq!(nothing, json!({"persistent": {}}));
}

const MINUTES: &str =
    "Live queries cache idle timeout must be 0 (disabled) or between 2 and 10 minutes";

#[rstest]
#[case::short("1m", MINUTES)]
#[case::long("11m", MINUTES)]
#[case::negative(
    "-1",
    "failed to parse value [-1] for setting [search.insights.live_queries.cache.idle_timeout], must be >= [0ms]"
)]
#[tokio::test]
async fn searches_that_ended_cannot_be_kept_for(#[case] time: &str, #[case] reason: &str) {
    let body = json!({"transient": {"search.insights.live_queries.cache.idle_timeout": time}});
    let refused = refused("PUT", "/_cluster/settings", Some(&body.to_string())).await;
    let expected = "illegal_argument_exception".to_owned();
    assert_eq!(refused, (400, expected, reason.to_owned()));
}

#[tokio::test]
async fn health_counts_the_searches_of_each_node() {
    let shown = ok("GET", "/_insights/health_stats", None).await;
    let nodes = shown.as_object().expect("an object");
    let node = nodes.values().next().expect("a node");
    let kept = &node["TopQueriesHealthStats"]["latency"];
    let counts = [
        "TopQueriesHeapSize",
        "QueryGroupCount_Total",
        "QueryGroupCount_MaxHeap",
    ];
    assert!(counts.iter().all(|name| kept[name].is_u64()), "{node}");
    assert!(node["QueryRecordsQueueSize"].is_u64() && node["ThreadPoolInfo"].is_object());
}
