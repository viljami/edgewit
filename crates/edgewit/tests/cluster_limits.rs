//! The cluster settings that say how indices are made and how much one request may ask for (ADR 0444). OpenSearch 3.10.1
//! gave the expected answers; there they would stop the tests that run beside this one. The settings hold for the whole
//! process, so this file runs alone in its own, one test at a time.

mod common;

use axum::http::Method;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};
use tokio::sync::{Mutex, MutexGuard};

static TURN: Mutex<()> = Mutex::const_new(());

/// A server of its own with the indices `one` (a shard) and `two` (two shards).
async fn alone(settings: Value) -> (MutexGuard<'static, ()>, AppServer) {
    let turn = TURN.lock().await;
    let server = server();
    for (name, shards) in [("one", 1), ("two", 2)] {
        let body = json!({"settings": {"number_of_shards": shards, "number_of_replicas": 0}});
        ok(&server, "PUT", &format!("/{name}"), body).await;
    }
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
    ok(
        server,
        "PUT",
        "/_cluster/settings",
        json!({"transient": settings}),
    )
    .await;
}

/// The status and the reason of a refused request, and those of the shard that refused it.
async fn refused(server: &AppServer, method: &str, path: &str, body: Value) -> (u16, String) {
    let (status, answer) = send(server, method, path, body).await;
    let error = &answer["error"];
    let cause = &error["root_cause"][0];
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let mut told = format!("{}: {}", text(&cause["type"]), text(&cause["reason"]));
    if error["type"] != cause["type"] {
        let phase = text(&error["phase"]);
        told = format!("{} [{phase}] {told}", text(&error["reason"]));
    }
    (status, told)
}

async fn setting(server: &AppServer, index: &str, name: &str) -> Value {
    let path = format!("/{index}/_settings?flat_settings=true");
    ok(server, "GET", &path, Value::Null).await[index]["settings"][name].clone()
}

#[tokio::test]
async fn blocked_creation_stops_only_the_request_that_creates_an_index() {
    let (_turn, server) = alone(json!({"cluster.blocks.create_index": true})).await;
    let blocked = "index_create_block_exception: blocked by: [FORBIDDEN/10/cluster create-index blocked (api)];";
    for path in ["/new", "/one", "/Bad"] {
        let answer = refused(&server, "PUT", path, Value::Null).await;
        assert_eq!(answer, (403, blocked.to_owned()), "{path}");
    }
    let state = ok(&server, "GET", "/_cluster/state/blocks", Value::Null).await;
    assert_eq!(
        state["blocks"],
        json!({"global": {"10": {
            "description": "cluster create-index blocked (api)",
            "retryable": false,
            "levels": ["create_index"],
        }}})
    );

    ok(&server, "PUT", "/written/_doc/1", json!({"a": 1})).await;
    ok(
        &server,
        "PUT",
        "/one/_settings",
        json!({"index.blocks.write": true}),
    )
    .await;
    ok(&server, "PUT", "/one/_clone/copy", Value::Null).await;
    ok(&server, "PUT", "/one/_alias/first", Value::Null).await;
    ok(&server, "DELETE", "/two", Value::Null).await;

    set(&server, json!({"cluster.blocks.create_index": false})).await;
    ok(&server, "PUT", "/new", Value::Null).await;
}

#[tokio::test]
async fn closing_indices_can_be_disabled() {
    let (_turn, server) = alone(json!({"cluster.indices.close.enable": false})).await;
    let disabled = "illegal_state_exception: closing indices is disabled - set [cluster.indices.close.enable: true] \
                    to enable it. NOTE: closed indices still consume a significant amount of diskspace";
    for index in ["one", "missing", "_all"] {
        let answer = refused(&server, "POST", &format!("/{index}/_close"), Value::Null).await;
        assert_eq!(answer, (500, disabled.to_owned()), "{index}");
    }
    ok(&server, "POST", "/one/_open", Value::Null).await;

    set(&server, json!({"cluster.indices.close.enable": true})).await;
    ok(&server, "POST", "/one/_close", Value::Null).await;
}

#[tokio::test]
async fn an_index_that_does_not_say_its_replicas_gets_the_default() {
    let (_turn, server) = alone(json!({"cluster.default_number_of_replicas": 3})).await;
    let replicas = "index.number_of_replicas";
    ok(
        &server,
        "PUT",
        "/asked",
        json!({"settings": {"number_of_replicas": 2}}),
    )
    .await;
    ok(&server, "PUT", "/silent", Value::Null).await;
    ok(&server, "PUT", "/written/_doc/1", json!({"a": 1})).await;
    ok(&server, "PUT", "/one/_settings", json!({replicas: null})).await;
    for (index, expected) in [
        ("asked", "2"),
        ("silent", "3"),
        ("written", "3"),
        ("one", "3"),
    ] {
        assert_eq!(setting(&server, index, replicas).await, expected, "{index}");
    }

    set(&server, json!({"cluster.default_number_of_replicas": -1})).await;
    let reason = "illegal_argument_exception: Failed to parse value [-1] for setting [index.number_of_replicas] must \
                  be >= 0";
    let answer = refused(&server, "PUT", "/none", Value::Null).await;
    assert_eq!(answer, (400, reason.to_owned()));
}

#[tokio::test]
async fn an_index_may_not_refresh_more_often_than_the_cluster_allows() {
    let (_turn, server) = alone(json!({
        "cluster.default.index.refresh_interval": "5s",
        "cluster.minimum.index.refresh_interval": "3s",
    }))
    .await;
    let every = |time: &str| json!({"settings": {"index": {"refresh_interval": time}}});
    let template = |time: &str| json!({"index_patterns": ["t*"], "template": every(time)});
    let legacy =
        |time: &str| json!({"index_patterns": ["t*"], "settings": {"refresh_interval": time}});
    let refusals = [
        ("PUT", "/new", every("2s"), "2s"),
        ("PUT", "/new", every("0"), "0s"),
        ("PUT", "/new", every("2999ms"), "2.9s"),
        (
            "PUT",
            "/one/_settings",
            json!({"refresh_interval": "1s"}),
            "1s",
        ),
        ("PUT", "/_index_template/t", template("1s"), "1s"),
        (
            "PUT",
            "/_component_template/t",
            json!({"template": every("1s")}),
            "1s",
        ),
        ("PUT", "/_template/t", legacy("1s"), "1s"),
    ];
    for (method, path, body, shown) in refusals {
        let reason = format!(
            "illegal_argument_exception: invalid index.refresh_interval [{shown}]: cannot be smaller than \
             cluster.minimum.index.refresh_interval [3s]"
        );
        let answer = refused(&server, method, path, body).await;
        assert_eq!(answer, (400, reason), "{method} {path}");
    }
    ok(&server, "PUT", "/three", every("3s")).await;
    ok(&server, "PUT", "/never", every("-1")).await;
    ok(
        &server,
        "PUT",
        "/one/_settings",
        json!({"refresh_interval": "-1"}),
    )
    .await;
    ok(&server, "PUT", "/_index_template/t", template("4s")).await;
}

#[tokio::test]
async fn an_index_whose_name_starts_with_a_dot_can_be_left_out_of_the_shard_limit() {
    let (_turn, server) = alone(json!({"cluster.max_shards_per_node": 1})).await;
    let full = "validation_exception: Validation Failed: 1: this action would add [2] total LOCAL_ONLY shards, but \
                this cluster currently has [3]/[1] maximum LOCAL_ONLY shards open;";
    let answer = refused(&server, "PUT", "/.hidden", Value::Null).await;
    assert_eq!(answer, (400, full.to_owned()));

    set(&server, json!({"cluster.ignore_dot_indexes": true})).await;
    ok(&server, "PUT", "/.hidden", Value::Null).await;
    let answer = refused(&server, "PUT", "/plain", Value::Null).await;
    assert_eq!(answer, (400, full.replace("[3]/", "[5]/")));
}

#[tokio::test]
async fn the_cluster_has_a_shard_limit_of_its_own() {
    let settings = json!({"cluster.max_shards_per_node": 4, "cluster.routing.allocation.total_shards_limit": 4});
    let (_turn, server) = alone(settings).await;
    let answer = refused(&server, "PUT", "/more", Value::Null).await;
    let full = "validation_exception: Validation Failed: 1: this action would add [2] total LOCAL_ONLY shards, but \
                this cluster currently has [3]/[4] maximum LOCAL_ONLY shards open;";
    assert_eq!(answer, (400, full.to_owned()));
    let less = json!({"transient": {"cluster.routing.allocation.total_shards_limit": 3}});
    let reason = "illegal_argument_exception: MaxShardPerCluster 3 should be greater than or equal to \
                  MaxShardPerNode 4";
    let answer = refused(&server, "PUT", "/_cluster/settings", less).await;
    assert_eq!(answer, (400, reason.to_owned()));
}

#[tokio::test]
async fn a_pipeline_has_no_more_processors_than_allowed() {
    let (_turn, server) = alone(json!({"cluster.ingest.max_number_processors": 2})).await;
    let set_field = json!({"set": {"field": "a", "value": 1}});
    let of = |processors: usize| json!({"processors": vec![set_field.clone(); processors]});
    let reason = "illegal_state_exception: Cannot use more than the maximum processors allowed. Number of processors \
                  being configured is [3] which exceeds the maximum allowed configuration of [2] processors.";
    ok(&server, "PUT", "/_ingest/pipeline/two", of(2)).await;
    let simulated = json!({"pipeline": of(3), "docs": [{"_source": {}}]});
    for (method, path, body) in [
        ("PUT", "/_ingest/pipeline/three", of(3)),
        ("POST", "/_ingest/pipeline/_simulate", simulated),
    ] {
        let answer = refused(&server, method, path, body).await;
        assert_eq!(answer, (500, reason.to_owned()), "{path}");
    }
}

#[rstest]
#[case::indices("cat.indices.response.limit.number_of_indices", "Too many indices requested.", "INDICES", &[
    ("/_cat/indices", false), ("/_cat/indices/o*,t*", false), ("/_cat/indices/two", true), ("/_list/indices", true),
])]
#[case::segments(
    "cat.segments.response.limit.number_of_indices", "Segments from too many indices requested.", "INDICES",
    &[("/_cat/segments", false), ("/_cat/segments/*", false), ("/_cat/segments/two", true)]
)]
#[case::shards("cat.shards.response.limit.number_of_shards", "Too many shards requested.", "SHARDS", &[
    ("/_cat/shards", false), ("/_cat/shards/two", false), ("/_list/shards", false), ("/_cat/shards/one", true),
])]
#[tokio::test]
async fn a_table_shows_no_more_than_allowed(
    #[case] name: &str,
    #[case] reason: &str,
    #[case] entity: &str,
    #[case] requests: &[(&str, bool)],
) {
    let (_turn, server) = alone(json!({name: 1})).await;
    let error = json!({
        "type": "response_limit_breached_exception",
        "reason": reason,
        "response_limit": 1,
        "limit_entity": entity,
    });
    for (path, fits) in requests {
        let (status, answer) = send(&server, "GET", path, Value::Null).await;
        if *fits {
            assert_eq!(status, 200, "{path}");
            continue;
        }
        let mut expected = json!({"error": error, "status": 429});
        expected["error"]["root_cause"] = json!([error]);
        assert_eq!((status, &answer), (429, &expected), "{path}");
    }
    set(&server, json!({name: 0})).await;
    for (path, _) in requests {
        assert_eq!(
            send(&server, "GET", path, Value::Null).await.0,
            200,
            "{path}"
        );
    }
}
