//! The cluster settings that say how much a search may ask for (ADR 0444). OpenSearch 3.10.1 gave the expected answers;
//! there they would stop the searches of the tests that run beside this one. The settings hold for the whole process, so
//! this file runs alone in its own, one test at a time.

mod common;

use axum::http::Method;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};
use tokio::sync::{Mutex, MutexGuard};

static TURN: Mutex<()> = Mutex::const_new(());

/// A server of its own with the indices `one` (a shard, a document) and `two` (two shards).
async fn alone(settings: Value) -> (MutexGuard<'static, ()>, AppServer) {
    let turn = TURN.lock().await;
    let server = server();
    ok(
        &server,
        "PUT",
        "/one/_doc/1?refresh=true",
        json!({"t": "a b"}),
    )
    .await;
    ok(
        &server,
        "PUT",
        "/two",
        json!({"settings": {"number_of_shards": 2}}),
    )
    .await;
    set(&server, settings).await;
    (turn, server)
}

async fn send(server: &AppServer, method: &str, path: &str, body: Value) -> (u16, Value) {
    let method = Method::from_bytes(method.as_bytes()).unwrap();
    let mut request = server.method(method, path);
    if !body.is_null() {
        request = request.json(&body);
    }
    let response = request.await;
    let answer = serde_json::from_slice(response.as_bytes()).unwrap_or_default();
    (response.status_code().as_u16(), answer)
}

async fn ok(server: &AppServer, method: &str, path: &str, body: Value) -> Value {
    let (status, answer) = send(server, method, path, body).await;
    assert!(status < 300, "{method} {path}: {answer}");
    answer
}

async fn set(server: &AppServer, settings: Value) {
    let body = json!({"transient": settings});
    ok(server, "PUT", "/_cluster/settings", body).await;
}

/// The status and the reason of a refused request, after the phase whose shards all refused it.
async fn refused(server: &AppServer, path: &str, body: Value) -> (u16, String) {
    let (status, answer) = send(server, "POST", path, body).await;
    (status, told(&answer["error"]))
}

fn told(error: &Value) -> String {
    let cause = &error["root_cause"][0];
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let told = format!("{}: {}", text(&cause["type"]), text(&cause["reason"]));
    if error["type"] == cause["type"] {
        return told;
    }
    let (reason, phase) = (text(&error["reason"]), text(&error["phase"]));
    format!("{reason} [{phase}] {told}")
}

fn too_long(asked: &str, most: &str, setting: &str) -> String {
    format!(
        "illegal_argument_exception: Keep alive for request ({asked}) is too large. It must be less than ({most}). This \
         limit can be set by changing the [{setting}] cluster level setting."
    )
}

#[tokio::test]
async fn a_scroll_is_kept_no_longer_than_allowed() {
    let (_turn, server) =
        alone(json!({"search.default_keep_alive": "2m", "search.max_keep_alive": "4m"})).await;
    let long = |asked| {
        let reason = too_long(asked, "4m", "search.max_keep_alive");
        (400, format!("all shards failed [query] {reason}"))
    };
    let first = refused(&server, "/one/_search?scroll=5m", json!({})).await;
    assert_eq!(first, long("5m"));
    let opened = ok(&server, "POST", "/one/_search?scroll=4m", json!({})).await;
    let next = json!({"scroll": "6m", "scroll_id": opened["_scroll_id"]});
    assert_eq!(refused(&server, "/_search/scroll", next).await, long("6m"));
}

#[tokio::test]
async fn a_point_in_time_is_kept_no_longer_than_allowed() {
    let (_turn, server) = alone(json!({
        "search.default_keep_alive": "1m",
        "point_in_time.max_keep_alive": "1m",
    }))
    .await;
    let reason = too_long("2m", "1m", "point_in_time.max_keep_alive");
    let opening = "/one/_search/point_in_time?keep_alive";
    let answer = refused(&server, &format!("{opening}=2m"), Value::Null).await;
    assert_eq!(answer, (400, reason.clone()));
    let opened = ok(&server, "POST", &format!("{opening}=1m"), Value::Null).await;
    let search = json!({"pit": {"id": opened["pit_id"], "keep_alive": "2m"}});
    let answer = refused(&server, "/_search", search).await;
    assert_eq!(answer, (400, format!("all shards failed [query] {reason}")));
}

#[rstest]
#[case::scrolls(
    "search.max_open_scroll_context",
    "/one/_search?scroll=1m",
    "query",
    "scroll"
)]
#[case::points_in_time(
    "search.max_open_pit_context",
    "/one/_search/point_in_time?keep_alive=1m",
    "create_pit",
    "Point In Time"
)]
#[tokio::test]
async fn no_more_contexts_are_open_than_allowed(
    #[case] setting: &str,
    #[case] path: &str,
    #[case] phase: &str,
    #[case] kind: &str,
) {
    let (_turn, server) = alone(json!({setting: 1})).await;
    ok(&server, "POST", path, Value::Null).await;
    let reason = format!(
        "all shards failed [{phase}] rejected_execution_exception: Trying to create too many {kind} contexts. Must be \
         less than or equal to: [1]. This limit can be set by changing the [{setting}] setting."
    );
    assert_eq!(refused(&server, path, Value::Null).await, (429, reason));
    set(&server, json!({setting: 2})).await;
    ok(&server, "POST", path, Value::Null).await;
}

#[tokio::test]
async fn a_request_searches_no_more_shards_than_allowed() {
    let (_turn, server) = alone(json!({"action.search.shard_count.limit": 2})).await;
    let reason = "illegal_argument_exception: Trying to query 3 shards, which is over the limit of 2. This limit \
                  exists because querying many shards at the same time can make the job of the coordinating node \
                  very CPU and/or memory intensive. It is usually a better idea to have a smaller number of larger \
                  shards. Update [action.search.shard_count.limit] to a greater value if you really want to query \
                  that many shards at the same time.";
    for (path, body) in [
        ("/one,two/_search", json!({})),
        ("/one,two/_search?scroll=1m", json!({})),
        ("/one,two/_count", json!({})),
        ("/one,two/_search/point_in_time?keep_alive=1m", Value::Null),
        (
            "/one,two/_delete_by_query",
            json!({"query": {"match_none": {}}}),
        ),
    ] {
        let answer = refused(&server, path, body).await;
        assert_eq!(answer, (400, reason.to_owned()), "{path}");
    }
    let lines = "{\"index\":\"one,two\"}\n{}\n{\"index\":\"two\"}\n{}\n";
    let answer = server
        .post("/_msearch")
        .content_type("application/x-ndjson")
        .bytes(lines.into())
        .await
        .json::<Value>();
    assert_eq!(told(&answer["responses"][0]["error"]), reason);
    assert_eq!(answer["responses"][1]["status"], 200);
    for path in [
        "/two/_search",
        "/one,two/_search?routing=1",
        "/one,two/_search?preference=_shards:0",
    ] {
        ok(&server, "POST", path, json!({})).await;
    }
}

#[tokio::test]
async fn a_query_string_is_no_longer_and_no_deeper_than_allowed() {
    let settings = json!({
        "search.query.max_query_string_length": 7,
        "search.query.max_query_nesting_depth": 2,
    });
    let (_turn, server) = alone(settings).await;
    let search = |text: &str| json!({"query": {"query_string": {"query": text}}});
    let cause = async |body: Value| {
        let (status, answer) = send(&server, "POST", "/one/_search", body).await;
        let reason = &answer["error"]["failed_shards"][0]["reason"];
        let texts = [&reason["reason"], &reason["caused_by"]["reason"]];
        (
            status,
            texts.map(|text| text.as_str().unwrap_or_default().to_owned()),
        )
    };
    let (status, [failed, why]) = cause(search("a b c d e")).await;
    assert_eq!(
        (status, failed.as_str()),
        (400, "Failed to parse query [a b c d e]")
    );
    assert_eq!(
        why,
        "Query string length exceeds max allowed length 7 (search.query.max_query_string_length); actual length: 9"
    );
    let (_, [_, why]) = cause(search("(((a)))")).await;
    assert!(why.contains("max allowed depth 2"), "{why}");
    ok(&server, "POST", "/one/_search", search("((a)) b")).await;
    let simple = json!({"query": {"simple_query_string": {"query": "a b c d e"}}});
    ok(&server, "POST", "/one/_search", simple).await;

    set(
        &server,
        json!({"search.query.max_query_string_length_monitor_only": true}),
    )
    .await;
    ok(&server, "POST", "/one/_search", search("a b c d e")).await;
}
