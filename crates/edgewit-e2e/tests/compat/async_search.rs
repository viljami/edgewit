//! `_plugins/_asynchronous_search`: a search that goes on without its client, and the result that is kept of it.
//! <https://docs.opensearch.org/3.10/search-plugins/async/index/>

use std::time::Duration;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    cluster_settings,
    index::{delete_index_quietly, put_index, unique_name},
};

const API: &str = "/_plugins/_asynchronous_search";
const HOUR: i64 = 3_600_000;

/// A fresh index holding documents `1` to `4`, each with `n` its number, refreshed.
async fn numbered(prefix: &str) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"n": {"type": "long"}, "t": {"type": "text"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    for n in 1..=4 {
        let source = json!({"n": n}).to_string();
        let (status, answer) = call("PUT", &format!("/{name}/_doc/{n}"), Some(&source)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    ok("POST", &format!("/{name}/_refresh"), None).await;
    name
}

/// The path of the search `answer` is about.
fn path(answer: &Value) -> String {
    format!("{API}/{}", answer["id"].as_str().expect("an id"))
}

/// The search at `path` once its result is kept.
async fn kept(path: &str) -> Value {
    for _ in 0..100 {
        let answer = ok("GET", path, None).await;
        if answer["state"] == "STORE_RESIDENT" {
            return answer;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the result of {path} is not kept");
}

/// The refusal of a search that is not there. OpenSearch looks for it in an index that the first kept result creates,
/// and answers 503 until that has a shard.
async fn gone(method: &str, path: &str) -> (u16, String, String) {
    for _ in 0..100 {
        let refusal = refused(method, path, None).await;
        if refusal.0 != 503 {
            return refusal;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{method} {path} is unavailable");
}

/// How long `answer`'s search is kept after its start, in milliseconds.
fn lifetime(answer: &Value) -> i64 {
    let time = |name: &str| answer[name].as_i64().expect("a time");
    time("expiration_time_in_millis") - time("start_time_in_millis")
}

/// `response` without the time it took and how it was put together.
fn stable(answer: &Value) -> Value {
    let mut response = answer["response"].clone();
    let fields = response.as_object_mut().expect("a response");
    fields.remove("took");
    fields.remove("num_reduce_phases");
    response
}

#[tokio::test]
async fn a_quick_search_answers_at_once_and_is_gone() {
    let name = numbered("async-quick").await;

    let answer = ok(
        "POST",
        &format!("/{name}{API}?wait_for_completion_timeout=10s"),
        Some(r#"{"size":1,"sort":["n"]}"#),
    )
    .await;

    assert_eq!(answer["state"], "CLOSED", "{answer}");
    assert_eq!(lifetime(&answer), 24 * HOUR, "{answer}");
    assert_eq!(
        stable(&answer),
        json!({
            "timed_out": false,
            "_shards": {"total": 1, "successful": 1, "skipped": 0, "failed": 0},
            "hits": {
                "total": {"value": 4, "relation": "eq"},
                "max_score": null,
                "hits": [{"_index": name, "_id": "1", "_score": null, "_source": {"n": 1}, "sort": [1]}],
            },
        })
    );
    let id = answer["id"].as_str().expect("an id");
    assert_eq!(
        gone("GET", &path(&answer)).await,
        (
            404,
            "resource_not_found_exception".to_owned(),
            format!("Either the resource [{id}] does not exist or you do not have access"),
        )
    );
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn a_kept_result_is_read_extended_and_deleted() {
    let name = numbered("async-kept").await;
    let body = r#"{"size":0,"aggs":{"t":{"terms":{"field":"n","size":1},"aggs":{"m":{"max":{"field":"n"}}}}}}"#;

    let answer = ok(
        "POST",
        &format!(
            "/{name}{API}?keep_on_completion=true&keep_alive=1h&wait_for_completion_timeout=10s&typed_keys=true\
             &rest_total_hits_as_int=true"
        ),
        Some(body),
    )
    .await;

    assert_eq!(answer["state"], "PERSISTING", "{answer}");
    assert_eq!(lifetime(&answer), HOUR, "{answer}");
    assert_eq!(answer["response"]["hits"]["total"], 4, "{answer}");
    let bucket = json!({"key": 1, "doc_count": 1, "max#m": {"value": 1.0}});
    let buckets = &answer["response"]["aggregations"]["lterms#t"]["buckets"];
    assert_eq!(buckets, &json!([bucket]), "{answer}");

    let read = kept(&path(&answer)).await;
    assert_eq!(read["id"], answer["id"]);
    assert_eq!(lifetime(&read), HOUR, "{read}");
    let total = &read["response"]["hits"]["total"];
    assert_eq!(total, &json!({"value": 4, "relation": "eq"}), "{read}");
    let bucket = json!({"key": 1, "doc_count": 1, "m": {"value": 1.0}});
    let buckets = &read["response"]["aggregations"]["t"]["buckets"];
    assert_eq!(buckets, &json!([bucket]), "{read}");

    let extended = ok("GET", &format!("{}?keep_alive=2h", path(&answer)), None).await;
    assert!(lifetime(&extended) >= 2 * HOUR, "{extended}");
    let again = ok("GET", &path(&answer), None).await;
    assert_eq!(lifetime(&again), lifetime(&extended), "{again}");

    let deleted = ok("DELETE", &path(&answer), None).await;
    assert_eq!(deleted, json!({"acknowledged": true}));
    for method in ["GET", "DELETE"] {
        let (status, _, _) = gone(method, &path(&answer)).await;
        assert_eq!(status, 404, "{method}");
    }
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn a_search_goes_on_when_its_client_stops_waiting() {
    let name = numbered("async-later").await;

    let answer = ok(
        "POST",
        &format!("/{name}{API}?keep_on_completion=true&wait_for_completion_timeout=0ms"),
        Some(r#"{"size":0}"#),
    )
    .await;

    // A fast node may be done already, and OpenSearch says `SUCCEEDED` for the moment before it keeps the result.
    let state = answer["state"].as_str().expect("a state");
    assert!(
        ["RUNNING", "SUCCEEDED", "PERSISTING"].contains(&state),
        "{answer}"
    );
    let waited = ok(
        "GET",
        &format!("{}?wait_for_completion_timeout=10s", path(&answer)),
        None,
    )
    .await;
    assert_ne!(waited["state"], "RUNNING", "{waited}");
    assert_eq!(waited["response"]["hits"]["total"]["value"], 4, "{waited}");
    ok("DELETE", &path(&answer), None).await;
    delete_index_quietly(&name).await;
}

#[rstest]
#[case::missing_index("async-missing", "", "{}", "index_not_found_exception")]
#[case::a_text_field(
    "",
    "",
    r#"{"aggs":{"a":{"avg":{"field":"t"}}}}"#,
    "search_phase_execution_exception"
)]
#[case::a_bad_value(
    "",
    "keep_on_completion=true",
    r#"{"query":{"range":{"n":{"gte":"x"}}}}"#,
    "search_phase_execution_exception"
)]
#[tokio::test]
async fn an_error_of_the_search_is_in_the_answer(
    #[case] index: &str,
    #[case] query: &str,
    #[case] body: &str,
    #[case] kind: &str,
) {
    // Another test keeps errors for a while.
    let _lock = cluster_settings::lock().await;
    let name = numbered("async-error").await;
    let index = if index.is_empty() { &name } else { index };

    let answer = ok(
        "POST",
        &format!("/{index}{API}?wait_for_completion_timeout=10s&{query}"),
        Some(body),
    )
    .await;

    assert_eq!(answer["state"], "CLOSED", "{answer}");
    assert_eq!(answer["error"]["type"], kind, "{answer}");
    assert!(answer["error"].get("root_cause").is_none(), "{answer}");
    assert!(answer.get("response").is_none(), "{answer}");
    let (status, _, _) = gone("GET", &path(&answer)).await;
    assert_eq!(status, 404);
    delete_index_quietly(&name).await;
}

#[rstest]
#[case::short(
    "keep_alive=59s",
    "{}",
    "action_request_validation_exception",
    "Validation Failed: 1: [keep_alive] must be greater than 1 minute, got: 59s;"
)]
#[case::endless(
    "keep_alive=-1",
    "{}",
    "action_request_validation_exception",
    "Validation Failed: 1: [keep_alive] must be greater than 1 minute, got: -1;"
)]
#[case::scroll_and_short(
    "keep_alive=10s&scroll=1m",
    "{}",
    "action_request_validation_exception",
    "Validation Failed: 1: scrolls are not supported;2: [keep_alive] must be greater than 1 minute, got: 10s;"
)]
#[case::suggest_only(
    "",
    r#"{"suggest":{"s":{"text":"wrod","term":{"field":"t"}}}}"#,
    "action_request_validation_exception",
    "Validation Failed: 1: suggest-only queries are not supported;"
)]
#[case::endless_wait(
    "wait_for_completion_timeout=-1",
    "{}",
    "action_request_validation_exception",
    "Validation Failed: 1: [wait_for_completion_timeout] must be greater than 0 milliseconds, got: -1;"
)]
#[case::long(
    "keep_alive=6d",
    "{}",
    "illegal_argument_exception",
    "Keep alive for asynchronous search (518400000) is too large. It must be less than (5d).This limit can be set by \
     changing the [plugins.asynchronous_search.max_keep_alive] cluster level setting."
)]
#[case::long_wait(
    "wait_for_completion_timeout=61s",
    "{}",
    "illegal_argument_exception",
    "Wait for completion timeout for asynchronous search (61000) is too large. It must be less than (1m).This limit \
     can be set by changing the [plugins.asynchronous_search.max_wait_for_completion_timeout] cluster level setting."
)]
#[case::not_a_time(
    "keep_alive=x",
    "{}",
    "illegal_argument_exception",
    "failed to parse setting [keep_alive] with value [x] as a time value: unit is missing or unrecognized"
)]
#[case::not_a_boolean(
    "keep_on_completion=maybe",
    "{}",
    "illegal_argument_exception",
    "Failed to parse value [maybe] as only [true] or [false] are allowed."
)]
#[tokio::test]
async fn a_request_that_makes_no_sense_is_refused(
    #[case] query: &str,
    #[case] body: &str,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let name = numbered("async-refused").await;

    let refusal = refused("POST", &format!("/{name}{API}?{query}"), Some(body)).await;

    assert_eq!(refusal, (400, kind.to_owned(), reason.to_owned()));
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn reading_checks_only_the_longest_keep_alive() {
    let name = numbered("async-read").await;
    let answer = ok(
        "POST",
        &format!("/{name}{API}?keep_on_completion=true&wait_for_completion_timeout=10s"),
        Some(r#"{"size":0}"#),
    )
    .await;
    let path = path(&answer);

    let (status, kind, _) = refused("GET", &format!("{path}?keep_alive=6d"), None).await;
    assert_eq!((status, kind.as_str()), (400, "illegal_argument_exception"));
    let (_, _, reason) = refused("GET", &format!("{path}?typed_keys=true"), None).await;
    assert!(
        reason.ends_with("contains unrecognized parameter: [typed_keys]"),
        "{reason}"
    );
    ok("GET", &format!("{path}?keep_alive=5s"), None).await;
    ok(
        "GET",
        &format!("{path}?keep_alive=1h&wait_for_completion_timeout=2h"),
        None,
    )
    .await;

    ok("DELETE", &path, None).await;
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn a_point_in_time_is_searched_without_an_index() {
    let name = numbered("async-pit").await;
    let created = ok(
        "POST",
        &format!("/{name}/_search/point_in_time?keep_alive=1m"),
        None,
    )
    .await;
    let body = json!({"size": 0, "pit": {"id": created["pit_id"]}}).to_string();

    let answer = ok(
        "POST",
        &format!("{API}?wait_for_completion_timeout=10s"),
        Some(&body),
    )
    .await;

    assert_eq!(answer["response"]["hits"]["total"]["value"], 4, "{answer}");
    let (status, _, _) = refused("POST", &format!("/{name}{API}"), Some(&body)).await;
    assert_eq!(status, 400);
    let pit = json!({"pit_id": created["pit_id"]}).to_string();
    ok("DELETE", "/_search/point_in_time", Some(&pit)).await;
    delete_index_quietly(&name).await;
}

/// The body can be in the URL, and wildcards reach the indices that `expand_wildcards` names.
#[tokio::test]
async fn a_search_of_every_index_takes_what_a_search_takes() {
    let body = "source=%7B%22size%22%3A0%7D&source_content_type=application/json";

    let answer = ok(
        "POST",
        &format!("{API}?expand_wildcards=none&{body}&wait_for_completion_timeout=10s"),
        None,
    )
    .await;

    assert_eq!(answer["response"]["_shards"]["total"], 0, "{answer}");
}

#[tokio::test]
async fn a_query_reads_its_values_from_a_document() {
    let name = numbered("async-lookup").await;
    let body = json!({"query": {"terms": {"n": {"index": name, "id": "3", "path": "n"}}}});

    let answer = ok(
        "POST",
        &format!("/{name}{API}?wait_for_completion_timeout=10s"),
        Some(&body.to_string()),
    )
    .await;

    let hits = answer["response"]["hits"]["hits"].as_array().expect("hits");
    let ids: Vec<_> = hits.iter().map(|hit| &hit["_id"]).collect();
    assert_eq!(ids, ["3"], "{answer}");
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn the_stats_count_every_search() {
    let name = numbered("async-stats").await;
    let count = |stats: &Value, name: &str| {
        let nodes = stats["nodes"].as_object().expect("nodes");
        let node = nodes.values().next().expect("a node");
        node["asynchronous_search_stats"][name]
            .as_u64()
            .expect("a count")
    };
    let before = ok("GET", &format!("{API}/stats"), None).await;

    ok(
        "POST",
        &format!("/{name}{API}?wait_for_completion_timeout=10s"),
        Some("{}"),
    )
    .await;

    let after = ok("GET", &format!("{API}/_nodes/_local/stats"), None).await;
    assert_eq!(
        after["_nodes"],
        json!({"total": 1, "successful": 1, "failed": 0})
    );
    for counter in ["submitted", "initialized", "search_completed"] {
        assert!(
            count(&after, counter) > count(&before, counter),
            "{counter}: {after}"
        );
    }
    let none = ok("GET", &format!("{API}/_nodes/nope/stats"), None).await;
    assert_eq!(none["nodes"], json!({}), "{none}");
    delete_index_quietly(&name).await;
}

#[rstest]
#[case::a_length("max_keep_alive", json!("x"))]
#[case::a_negative_length("max_keep_alive", json!("-1"))]
#[case::a_negative_count("node_concurrent_running_searches", json!(-1))]
#[case::a_flag("persist_search_failures", json!("maybe"))]
#[tokio::test]
async fn a_bad_setting_is_refused(#[case] name: &str, #[case] value: Value) {
    let setting = format!("plugins.asynchronous_search.{name}");
    let body = json!({"persistent": {setting: value}}).to_string();

    let (status, kind, _) = refused("PUT", "/_cluster/settings", Some(&body)).await;

    assert_eq!((status, kind.as_str()), (400, "illegal_argument_exception"));
}

#[tokio::test]
async fn the_error_of_a_search_is_kept_when_the_setting_says_so() {
    let _lock = cluster_settings::lock().await;
    let setting = "plugins.asynchronous_search.persist_search_failures";
    cluster_settings::set(setting, &json!(true)).await;

    let answer = ok(
        "POST",
        &format!("/async-missing{API}?keep_on_completion=true&wait_for_completion_timeout=10s"),
        Some("{}"),
    )
    .await;

    let read = kept(&path(&answer)).await;
    cluster_settings::set(setting, &Value::Null).await;
    assert_eq!(read["error"]["type"], "index_not_found_exception", "{read}");
    ok("DELETE", &path(&answer), None).await;
}
