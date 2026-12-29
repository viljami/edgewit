//! Searches as tasks, and query insights' live queries (ADR 0413). The answers are those of OpenSearch 3.10.1.

mod common;
#[path = "common/slow.rs"]
mod slow;

use std::{cmp::Reverse, time::Duration};

use axum::http::{Method, StatusCode};
use common::{AppServer, server};
use futures_util::join;
use rstest::rstest;
use serde_json::{Value, json};

const LIVE: &str = "/_insights/live_queries";
const WHOLE: &str = "indices:data/read/search";
const PART: &str = "indices:data/read/search[phase/query]";

/// A node with the documents of the slow search in `slow`.
async fn filled() -> AppServer {
    let server = server();
    let documents = server
        .post("/slow/_bulk?refresh=true")
        .content_type("application/x-ndjson");
    let written = documents.bytes(slow::documents().into()).await;
    written.assert_status_ok();
    server
}

async fn get(server: &AppServer, path: &str) -> Value {
    let shown = server.get(path).await;
    shown.assert_status_ok();
    shown.json()
}

/// The answer of `path` once `is_there` accepts it.
async fn once(server: &AppServer, path: &str, is_there: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..500 {
        let shown = get(server, path).await;
        if is_there(&shown) {
            return shown;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{path} never shows it");
}

/// The one task or search in `list`, an object by id.
fn only(list: &Value) -> (String, Value) {
    let list = list.as_object().expect("an object");
    assert_eq!(list.len(), 1, "{list:?}");
    let (id, one) = list.iter().next().expect("one");
    (id.clone(), one.clone())
}

fn send<'a>(server: &'a AppServer, path: &str, body: String) -> impl Future<Output = Value> + 'a {
    let request = server.post(path).content_type("application/x-ndjson");
    let request = request.add_header("X-Opaque-Id", "me").bytes(body.into());
    async move { request.await.json::<Value>() }
}

/// What a search answers that somebody stopped.
fn stopped() -> Value {
    let cause = json!({"type": "task_cancelled_exception", "reason": "cancelled task with reason: by user request"});
    json!([500, [cause]])
}

fn told(answer: &Value) -> Value {
    json!([answer["status"], answer["error"]["root_cause"]])
}

#[rstest]
#[case::search("/slow/_search", None)]
#[case::scroll("/slow/_search?scroll=1m", Some("1m"))]
#[tokio::test]
async fn a_search_is_a_task_until_somebody_stops_it(
    #[case] path: &str,
    #[case] keep: Option<&str>,
) {
    let server = filled().await;
    // A scroll without hits is refused, and one always counts all.
    let body = slow::search(&json!({"size": 1, "track_total_hits": true}));
    let source: Value = serde_json::from_str(&body).expect("JSON");
    let search = send(&server, path, body);
    let look = async {
        let path = "/_tasks?actions=*search*&detailed&group_by=parents";
        let has_part = |shown: &Value| {
            let mut tasks = shown["tasks"].as_object().into_iter().flatten();
            tasks.any(|(_, task)| {
                task["children"][0]["resource_stats"]["total"]["cpu_time_in_nanos"] != 0
            })
        };
        let shown = once(&server, path, |shown| {
            shown["tasks"] != json!({}) && has_part(shown)
        })
        .await;
        let (id, whole) = only(&shown["tasks"]);
        let scroll = keep.map_or_else(String::new, |keep| format!("scroll[{keep}], "));
        let described =
            format!("indices[slow], search_type[QUERY_THEN_FETCH], {scroll}source[{source}]");
        let expected = json!({
            "action": WHOLE, "type": "transport", "description": described, "cancellable": true,
            "cancelled": false, "headers": {"X-Opaque-Id": "me"},
        });
        for (key, value) in expected.as_object().expect("an object") {
            assert_eq!(&whole[key], value, "{key}");
        }
        let idle = json!({"thread_executions": 0, "active_threads": 0});
        assert_eq!(whole["resource_stats"]["thread_info"], idle);
        let part = &whole["children"][0];
        let expected = json!({
            "action": PART, "type": "direct", "description": "indices[slow]", "parent_task_id": id,
        });
        for (key, value) in expected.as_object().expect("an object") {
            assert_eq!(&part[key], value, "{key}");
        }
        let busy = json!({"thread_executions": 1, "active_threads": 1});
        assert_eq!(part["resource_stats"]["thread_info"], busy);

        let cancelled = server.post(&format!("/_tasks/{id}/_cancel")).await;
        let cancelled = cancelled.json::<Value>();
        let (_, node) = only(&cancelled["nodes"]);
        let (_, task) = only(&node["tasks"]);
        assert_eq!(task["cancelled"], true);
        assert!(task["cancellation_time_millis"].is_u64(), "{task}");
        assert_eq!(task.get("description"), None);
    };
    let (answer, ()) = join!(search, look);
    assert_eq!(told(&answer), stopped());
    let none = |shown: &Value| shown["tasks"] == json!({});
    once(&server, "/_tasks?actions=*search*&group_by=parents", none).await;
}

#[tokio::test]
async fn a_part_can_be_stopped_and_the_search_fails() {
    let server = filled().await;
    let search = send(&server, "/slow/_search", slow::search(&json!({})));
    let stop = async {
        let path = format!(
            "/_tasks/_cancel?actions={}",
            PART.replace('[', "%5B").replace(']', "%5D")
        );
        loop {
            let asked = server.post(&path).await.json::<Value>();
            if asked["nodes"] != json!({}) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let (answer, ()) = join!(search, stop);
    assert_eq!(told(&answer), stopped());
}

#[tokio::test]
async fn one_search_of_several_can_be_stopped() {
    let server = filled().await;
    let (long, quick) = (slow::search(&json!({})), r#"{"size":0}"#);
    let line = r#"{"index":"slow"}"#;
    let body = format!("{line}\n{long}\n{line}\n{quick}\n");
    let search = send(&server, "/_msearch", body);
    let stop = async {
        let path = "/_tasks?actions=indices:data/read/search&group_by=none";
        let shown = once(&server, path, |shown| shown["tasks"] != json!([])).await;
        let id = format!(
            "{}:{}",
            shown["tasks"][0]["node"].as_str().expect("a node"),
            shown["tasks"][0]["id"]
        );
        let asked = server.post(&format!("/_tasks/{id}/_cancel")).await;
        asked.assert_status_ok();
    };
    let (answer, ()) = join!(search, stop);
    assert_eq!(told(&answer["responses"][0]), stopped());
    let found = &answer["responses"][1]["hits"]["total"]["value"];
    assert_eq!(*found, slow::DOCS.min(10_000));
}

#[tokio::test]
async fn live_queries_show_what_runs_and_what_ended() {
    let server = filled().await;
    let first = get(&server, &format!("{LIVE}?use_finished_cache=true")).await;
    assert_eq!(first, json!({"live_queries": [], "finished_queries": []}));

    let search = send(&server, "/slow/_search", slow::search(&json!({})));
    let look = async {
        let used = |shown: &Value| {
            let used = shown["live_queries"][0]["total_cpu_nanos"].as_u64();
            used.is_some_and(|used| used > 0)
        };
        let shown = once(&server, LIVE, used).await;
        let live = &shown["live_queries"][0];
        let keys: Vec<&String> = live.as_object().expect("an object").keys().collect();
        let expected = [
            "coordinator_task",
            "id",
            "shard_tasks",
            "start_time",
            "status",
            "total_cpu_nanos",
            "total_latency_millis",
            "total_memory_bytes",
            "wlm_group_id",
        ];
        assert_eq!(keys, expected);
        assert_eq!(live["status"], "running");
        assert_eq!(live["wlm_group_id"], "DEFAULT_WORKLOAD_GROUP");
        let whole = &live["coordinator_task"];
        assert_eq!(whole["task_id"], live["id"]);
        assert_eq!(
            (&whole["action"], &whole["cpu_nanos"]),
            (&json!(WHOLE), &json!(0))
        );
        let part = &live["shard_tasks"][0];
        assert_eq!(
            (&part["action"], &part["description"]),
            (&json!(PART), &json!("indices[slow]"))
        );
        assert_eq!(part["cpu_nanos"], live["total_cpu_nanos"]);

        let brief = get(
            &server,
            &format!("{LIVE}?verbose=false&wlmGroupId=DEFAULT_WORKLOAD_GROUP"),
        )
        .await;
        let brief = &brief["live_queries"][0];
        assert_eq!(brief["total_cpu_nanos"], 0);
        assert_eq!(brief["coordinator_task"].get("description"), None);
        for other in ["wlmGroupId=g", "nodeId=other"] {
            let none = get(&server, &format!("{LIVE}?{other}")).await;
            assert_eq!(none, json!({"live_queries": []}), "{other}");
        }
        let id = live["id"].as_str().expect("an id").to_owned();
        server
            .post(&format!("/_tasks/{id}/_cancel"))
            .await
            .assert_status_ok();
        id
    };
    let (_, id) = join!(search, look);
    server.post("/slow/_search?size=1").await.assert_status_ok();
    server
        .post("/slow/_search")
        .json(&json!({"query": {"range": {"n": {"gte": "x"}}}}))
        .await;

    let ended = get(&server, &format!("{LIVE}?use_finished_cache=true")).await;
    let ended = ended["finished_queries"].as_array().expect("a list");
    // The slowest first, which on a busy machine need not be the one that was stopped.
    let took = |one: &Value| one["measurements"]["latency"]["number"].as_u64();
    assert!(ended.is_sorted_by_key(|one| Reverse(took(one).expect("a number"))));
    let stopped = ended.iter().find(|one| one["id"] == id);
    assert_eq!(stopped.expect("one")["status"], "cancelled");
    let mut states: Vec<(&str, Value)> = ended
        .iter()
        .map(|one| {
            (
                one["status"].as_str().expect("a status"),
                one["failed"].clone(),
            )
        })
        .collect();
    states.sort_by_key(|(status, _)| *status);
    let expected = [
        ("cancelled", json!(true)),
        ("completed", json!(false)),
        ("failed", json!(true)),
    ];
    assert_eq!(states, expected);
    let done = ended
        .iter()
        .find(|one| one["status"] == "completed")
        .expect("one");
    assert_eq!(done["source"], json!({"size": 1}));
    assert_eq!(
        done["task_resource_usages"][0]["parentTaskId"].to_string(),
        done["id"]
            .as_str()
            .and_then(|id| id.rsplit(':').next())
            .expect("a number")
    );
    let one = get(&server, &format!("{LIVE}?use_finished_cache=true&size=1")).await;
    assert_eq!(one["finished_queries"].as_array().map(Vec::len), Some(1));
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
#[case::size("size=x", "Failed to parse int parameter [size] with value [x]")]
#[case::verbose(
    "verbose=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::finished(
    "use_finished_cache=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::other(
    "x=1",
    "request [/_insights/live_queries] contains unrecognized parameter: [x]"
)]
#[tokio::test]
async fn live_queries_refuse(#[case] query: &str, #[case] reason: &str) {
    let answer = server().get(&format!("{LIVE}?{query}")).await;
    answer.assert_status_bad_request();
    assert_eq!(answer.json::<Value>()["error"]["reason"], reason);
}

#[tokio::test]
async fn the_settings_of_insights_have_shorter_names() {
    let server = server();
    let settings = "/_insights/settings";
    let default = json!({"enabled": true, "top_n_size": 10, "window_size": "5m"});
    let all = json!({"persistent": {
        "latency": default, "cpu": default, "memory": default, "grouping": {"group_by": "none"},
        "exporter": {"type": "none", "delete_after_days": 7},
    }});
    assert_eq!(get(&server, settings).await, all);

    let body = json!({"cpu": {"top_n_size": 7, "enabled": false}, "memory": {"window_size": "1h"}, "x": 1});
    let set = server.put(settings).json(&body).await;
    assert_eq!(set.json::<Value>(), json!({"acknowledged": true}));
    let cpu =
        json!({"persistent": {"cpu": {"enabled": false, "top_n_size": 7, "window_size": "5m"}}});
    for name in ["cpu", "CPU"] {
        assert_eq!(get(&server, &format!("{settings}/{name}")).await, cpu);
    }
    assert_eq!(
        get(&server, &format!("{settings}/x")).await,
        json!({"persistent": {}})
    );
    let kept = get(&server, "/_cluster/settings?flat_settings=true").await;
    let expected = json!({
        "search.insights.top_queries.cpu.enabled": "false",
        "search.insights.top_queries.cpu.top_n_size": "7",
        "search.insights.top_queries.memory.window_size": "1h",
    });
    assert_eq!(kept, json!({"persistent": expected, "transient": expected}));
}

const NOTHING: &str = "Validation Failed: 1: no settings to update;";

#[rstest]
#[case::none(json!({}), NOTHING)]
#[case::list(json!([]), NOTHING)]
#[case::other(json!({"x": 1}), NOTHING)]
#[case::number(json!({"cpu": 5}), "[cpu] must be an object, but was [5]")]
#[case::null(json!({"cpu": {"enabled": null}}), "[cpu.enabled] must have a value")]
#[case::flag(json!({"cpu": {"enabled": "maybe"}}), "Failed to parse value [maybe] as only [true] or [false] are allowed.")]
#[case::window(json!({"latency": {"window_size": "7m"}}), "Window size should be a multiple of 1 hour, or one of [1m, 5m, 10m, 30m], was (7m)")]
#[case::size(json!({"latency": {"top_n_size": 0}}), "Failed to parse value [0] for setting [search.insights.top_queries.latency.top_n_size] must be >= 1")]
#[case::grouping(json!({"grouping": {"group_by": "x"}}), "Invalid grouping type [x], type should be one of [NONE, SIMILARITY]")]
#[case::exporter(json!({"exporter": {"delete_after_days": 181}}), "Failed to parse value [181] for setting [search.insights.top_queries.exporter.delete_after_days] must be <= 180")]
#[tokio::test]
async fn settings_of_insights_refuse(#[case] body: Value, #[case] reason: &str) {
    let server = server();
    let answer = server.put("/_insights/settings").json(&body).await;
    answer.assert_status_bad_request();
    assert_eq!(answer.json::<Value>()["error"]["reason"], reason);
    let kept = get(&server, "/_cluster/settings").await;
    assert_eq!(kept, json!({"persistent": {}, "transient": {}}));
}

#[rstest]
#[case::off("0", None)]
#[case::shortest("2m", None)]
#[case::longest("10m", None)]
#[case::short(
    "1m",
    Some("Live queries cache idle timeout must be 0 (disabled) or between 2 and 10 minutes")
)]
#[case::long(
    "11m",
    Some("Live queries cache idle timeout must be 0 (disabled) or between 2 and 10 minutes")
)]
#[case::negative(
    "-1",
    Some(
        "failed to parse value [-1] for setting [search.insights.live_queries.cache.idle_timeout], must be >= [0ms]"
    )
)]
#[tokio::test]
async fn searches_that_ended_are_kept_for_minutes(
    #[case] text: &str,
    #[case] refused: Option<&str>,
) {
    let server = server();
    let body = json!({"persistent": {"search.insights.live_queries.cache.idle_timeout": text}});
    let answer = server
        .put("/_cluster/settings")
        .json(&body)
        .await
        .json::<Value>();
    assert_eq!(answer["error"]["reason"].as_str(), refused);
}

#[tokio::test]
async fn health_tells_how_many_searches_are_kept() {
    let server = server();
    server.put("/a").await.assert_status_ok();
    server.post("/a/_search").await.assert_status_ok();
    let stats = get(&server, "/_insights/health_stats?timeout=1s").await;
    let (_, stats) = only(&stats);
    let kept =
        json!({"TopQueriesHeapSize": 1, "QueryGroupCount_Total": 0, "QueryGroupCount_MaxHeap": 0});
    let none = json!({"size_in_bytes": 0, "entry_count": 0, "evictions": 0, "hit_count": 0, "miss_count": 0});
    let expected = json!({
        "ThreadPoolInfo": {}, "QueryRecordsQueueSize": 0, "FieldTypeCacheStats": none,
        "TopQueriesHealthStats": {"latency": kept, "cpu": kept, "memory": kept},
    });
    assert_eq!(stats, expected);
    assert_eq!(
        get(&server, "/_insights/health_stats?nodeId=other").await,
        json!({})
    );
    let refused = server
        .method(Method::GET, "/_insights/health_stats?timeout=x")
        .await;
    assert_eq!(refused.status_code(), StatusCode::BAD_REQUEST);
    let reason = "failed to parse setting [HealthStatsRequest.timeout] with value [x] as a time value: unit is missing or \
                  unrecognized";
    assert_eq!(refused.json::<Value>()["error"]["reason"], reason);
}
