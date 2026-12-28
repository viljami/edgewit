//! The top searches of a node (ADR 0412). The answers are those of OpenSearch 3.10.1.

mod common;

use axum::http::{Method, StatusCode};
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

const TOP: &str = "/_insights/top_queries";

async fn set(server: &AppServer, name: &str, value: Value) {
    let name = format!("search.insights.top_queries.{name}");
    let body = json!({"persistent": {name: value}});
    let set = server.put("/_cluster/settings").json(&body).await;
    set.assert_status_ok();
}

/// A node with one document in the index `i`.
async fn indexed() -> AppServer {
    let server = server();
    let put = server.put("/i/_doc/1?refresh=true");
    put.json(&json!({"n": 1, "t": "x"}))
        .await
        .assert_status_success();
    server
}

/// The records that `GET /_insights/top_queries` shows with `query`.
async fn top(server: &AppServer, query: &str) -> Vec<Value> {
    let shown = server.get(&format!("{TOP}?{query}")).await;
    shown.assert_status_ok();
    let shown = shown.json::<Value>()["top_queries"].take();
    serde_json::from_value(shown).expect("a list")
}

/// The sources of all records, sorted.
async fn sources(server: &AppServer) -> Vec<String> {
    let records = top(server, "").await;
    let sources = records.iter().map(|one| one["source"].as_str());
    let mut sources: Vec<String> = sources
        .map(|one| one.expect("a source").to_owned())
        .collect();
    sources.sort_unstable();
    sources
}

#[tokio::test]
async fn a_search_is_shown_with_what_it_cost() {
    let server = indexed().await;
    assert_eq!(top(&server, "").await, Vec::<Value>::new());
    let search = server.post("/i/_search").add_header("X-Opaque-Id", "me");
    search.json(&json!({"size": 1})).await.assert_status_ok();

    let records = top(&server, "").await;
    let [record] = records.as_slice() else {
        panic!("{records:?}");
    };
    let expected = json!({
        "source": "{\"size\":1}", "indices": ["i"], "failed": false, "total_shards": 1, "group_by": "NONE",
        "search_type": "query_then_fetch", "labels": {"X-Opaque-Id": "me"}, "wlm_group_id": "DEFAULT_WORKLOAD_GROUP",
        "source_truncated": false,
    });
    for (key, value) in expected.as_object().expect("an object") {
        assert_eq!(record[key], *value, "{key}");
    }
    let usages = record["task_resource_usages"].as_array().expect("a list");
    assert_eq!(usages.len(), 1);
    let usage = &usages[0]["taskResourceUsage"];
    assert_eq!(usages[0]["nodeId"], record["node_id"]);
    for (metric, used) in [("cpu", "cpu_time_in_nanos"), ("memory", "memory_in_bytes")] {
        let whole = &record["measurements"][metric]["number"];
        assert_eq!(*whole, usage[used]);
        assert!(whole.as_u64().is_some_and(|whole| whole > 0), "{metric}");
        assert_eq!(top(&server, &format!("type={metric}")).await, records);
    }

    let id = record["id"].as_str().expect("an id");
    let node = record["node_id"].as_str().expect("a node");
    let same = "from=2020-01-01T00:00:00Z&to=2999-01-01T00:00:00Z";
    assert_eq!(top(&server, &format!("id={id}&{same}")).await, records);
    for other in ["id=x", "from=2020-01-01T00:00:00Z&to=2020-01-02T00:00:00Z"] {
        assert_eq!(top(&server, other).await, Vec::<Value>::new(), "{other}");
    }
    let of_node = server.get(&format!("{TOP}/{node}")).await.json::<Value>();
    assert_eq!(of_node["top_queries"], json!(records));
    let elsewhere = server.get(&format!("{TOP}/x")).await.json::<Value>();
    assert_eq!(elsewhere, json!({"top_queries": []}));

    let short = top(&server, "verbose=false&recommendations=true").await;
    for key in ["source", "task_resource_usages", "phase_latency_map"] {
        assert_eq!(short[0].get(key), None, "{key}");
    }
    assert_eq!(short[0]["recommendations"], json!([]));
}

#[tokio::test]
async fn each_kind_of_search_counts() {
    let server = indexed().await;
    let several = "{}\n{\"size\":2}\n{\"index\":\"i\"}\n{\"size\":3}\n";
    let several = server.post("/i/_msearch").text(several);
    let several = several.content_type("application/json");
    several.await.assert_status_ok();
    server.get("/i/_count?q=n:1").await.assert_status_ok();
    server.get("/_search").await.assert_status_ok();
    let started = server
        .post("/i/_search?scroll=1m")
        .json(&json!({"size": 4}));
    let started = started.await.json::<Value>();
    let page = json!({"scroll_id": started["_scroll_id"]});
    server
        .post("/_search/scroll")
        .json(&page)
        .await
        .assert_status_ok();
    let sql = server
        .post("/_plugins/_sql")
        .json(&json!({"query": "SELECT n FROM i"}));
    sql.await.assert_status_ok();

    let sources = sources(&server).await;
    assert_eq!(sources.len(), 6, "{sources:?}");
    for size in 2..=4 {
        let start = format!("{{\"size\":{size}");
        assert!(
            sources.iter().any(|one| one.starts_with(&start)),
            "{sources:?}"
        );
    }
    let count = |one: &&String| one.contains("\"track_total_hits\":2147483647");
    let count = sources.iter().find(count).expect("the count");
    assert!(
        count.contains("n:1") && count.contains("\"size\":0"),
        "{count}"
    );
}

/// The searches of a `_msearch` run one after another on one thread, and each has its own cost.
#[tokio::test]
async fn a_search_of_several_costs_what_it_would_alone() {
    let server = indexed().await;
    for _ in 0..2 {
        let alone = server.post("/i/_search").json(&json!({"size": 1}));
        alone.await.assert_status_ok();
    }
    let several = "{}\n{\"size\":2}\n{}\n{\"size\":1}\n";
    let several = server.post("/i/_msearch").text(several);
    let several = several.content_type("application/json");
    several.await.assert_status_ok();

    let mut records = top(&server, "").await;
    records.retain(|record| record["source"] == "{\"size\":1}");
    assert_eq!(records.len(), 3);
    let cost = |record: &Value, metric: &str| record["measurements"][metric]["number"].as_u64();
    let bytes: Vec<Option<u64>> = records.iter().map(|one| cost(one, "memory")).collect();
    assert_eq!(bytes, [bytes[0]; 3]);
    for record in &records {
        assert!(cost(record, "cpu") > Some(1000), "{record}");
    }
}

#[tokio::test]
async fn a_search_that_finds_no_index_or_shows_its_times_does_not_count() {
    let server = indexed().await;
    let missing = server.get("/x/_search").await;
    missing.assert_status(StatusCode::NOT_FOUND);
    server
        .get("/x/_count")
        .await
        .assert_status(StatusCode::NOT_FOUND);
    let profiled = server.post("/i/_search").json(&json!({"profile": true}));
    profiled.await.assert_status_ok();
    let several = "{\"index\":\"x\"}\n{}\n{\"index\":\"i\"}\n{\"profile\":true}\n";
    let several = server.post("/_msearch").text(several);
    several
        .content_type("application/json")
        .await
        .assert_status_ok();
    assert_eq!(sources(&server).await, Vec::<String>::new());
}

#[rstest]
#[case::by_name("/i/_search", 0)]
#[case::by_alias("/a/_search", 0)]
#[case::among_all("/_search", 0)]
#[case::of_another("/other/_search", 1)]
#[tokio::test]
async fn searches_of_an_excluded_index_do_not_count(#[case] path: &str, #[case] count: usize) {
    let server = indexed().await;
    server.put("/i/_alias/a").await.assert_status_ok();
    server.put("/other").await.assert_status_ok();
    set(&server, "excluded_indices", json!(["i*"])).await;
    server.get(path).await.assert_status_ok();
    assert_eq!(top(&server, "").await.len(), count);
}

#[tokio::test]
async fn a_search_that_fails_counts_as_failed() {
    let server = indexed().await;
    // Text has no values to count.
    let body = json!({"aggs": {"a": {"terms": {"field": "t"}}}});
    let failed = server.post("/i/_search").json(&body).await;
    assert!(!failed.status_code().is_success());
    let several = server.post("/i/_msearch").text(format!("{{}}\n{body}\n"));
    several
        .content_type("application/json")
        .await
        .assert_status_ok();
    let records = top(&server, "").await;
    assert_eq!(records.len(), 2);
    for record in records {
        assert_eq!(
            (&record["failed"], &record["total_shards"]),
            (&json!(true), &json!(0))
        );
    }
}

#[tokio::test]
async fn the_settings_say_how_many_are_kept_and_how_much_of_each() {
    let server = indexed().await;
    set(&server, "latency.top_n_size", json!(2)).await;
    set(&server, "memory.enabled", json!(false)).await;
    set(&server, "max_source_length", json!(3)).await;
    for _ in 0..3 {
        server.get("/i/_search").await.assert_status_ok();
        let search = server.post("/i/_search").json(&json!({"size": 1}));
        search.await.assert_status_ok();
    }
    assert_eq!(top(&server, "").await.len(), 2);
    assert_eq!(top(&server, "type=memory").await.len(), 0);
    let by_cpu = top(&server, "type=cpu").await;
    assert_eq!(by_cpu.len(), 6);
    let cost = |one: &Value| one["measurements"]["cpu"]["number"].as_u64();
    assert!(by_cpu.is_sorted_by(|one, other| cost(one) >= cost(other)));
    let cut: Vec<&Value> = by_cpu
        .iter()
        .filter(|one| one["source_truncated"] == true)
        .collect();
    assert_eq!(cut.len(), 3);
    assert!(cut.iter().all(|one| one["source"] == "{\"s"));

    set(&server, "latency.enabled", json!(false)).await;
    assert_eq!(top(&server, "").await.len(), 0);
}

#[rstest]
#[case::window("latency.window_size", json!("2m"))]
#[case::count("cpu.top_n_size", json!(101))]
#[case::none("memory.top_n_size", json!(0))]
#[case::source("max_source_length", json!(-1))]
#[case::switch("memory.enabled", json!("x"))]
#[tokio::test]
async fn a_setting_cannot_be(#[case] name: &str, #[case] value: Value) {
    let name = format!("search.insights.top_queries.{name}");
    let body = json!({"transient": {name: value}});
    let refused = server().put("/_cluster/settings").json(&body).await;
    refused.assert_status(StatusCode::BAD_REQUEST);
}

#[rstest]
#[case::metric(
    Method::GET,
    "type=x&zz=1",
    StatusCode::BAD_REQUEST,
    "contains invalid metric type [x]"
)]
#[case::parameter(
    Method::GET,
    "zz=1",
    StatusCode::BAD_REQUEST,
    "contains unrecognized parameter: [zz]"
)]
#[tokio::test]
async fn a_request_is_refused(
    #[case] method: Method,
    #[case] query: &str,
    #[case] status: StatusCode,
    #[case] reason: &str,
) {
    let refused = server().method(method, &format!("{TOP}?{query}")).await;
    refused.assert_status(status);
    let body = refused.json::<Value>();
    let reason = format!("request [{TOP}] {reason}");
    assert_eq!(body["error"]["reason"], reason);
    assert_eq!(body["error"]["type"], "illegal_argument_exception");
}
