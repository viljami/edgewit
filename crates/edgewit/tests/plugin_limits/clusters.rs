//! What cluster metrics monitors look at (ADR 0464), as OpenSearch 3.10.1 answers it.

use axum::http::StatusCode;
use edgewit_alerting::limits::CLUSTERS;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{App, alerts::logs, alone};

const EXECUTE: &str = "POST /_plugins/_alerting/monitors/_execute";
const INDEXES: &str = "GET /_plugins/_alerting/remote/indexes";

fn watches(uri: &Value, condition: &str) -> Value {
    json!({
        "name": "clusters", "monitor_type": "cluster_metrics_monitor", "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"uri": uri}],
        "triggers": [{"query_level_trigger": {
            "id": "T", "name": "bad", "severity": "1", "actions": [],
            "condition": {"script": {"source": condition, "lang": "painless"}},
        }}],
    })
}

/// What `condition` says to the answer for `uri`, or why there is none.
async fn judged(app: &App, uri: &Value, condition: &str) -> Result<Value, Value> {
    let mut ran = app.ok(EXECUTE, Some(watches(uri, condition))).await;
    let why = ran["input_results"]["error"].take();
    if why.is_null() {
        let mut result = ran["trigger_results"]["T"].take();
        assert_eq!(result["error"], Value::Null, "{ran}");
        Ok(result["triggered"].take())
    } else {
        Err(why)
    }
}

#[rstest]
#[case::health(json!({"path": "_cluster/health"}), "return ctx.results[0].number_of_nodes == 1")]
#[case::health_of_an_index(
    json!({"path": "_cluster/health", "path_params": "logs"}),
    "return ctx.results[0].active_primary_shards == 1"
)]
#[case::stats(json!({"path": "_cluster/stats"}), "return ctx.results[0].indices.count == 1")]
#[case::settings(
    json!({"path": "_cluster/settings"}),
    "return ctx.results[0].transient.plugins.rollup.enabled == 'true'"
)]
#[case::nodes(
    json!({"path": "_nodes/stats"}),
    "for (node in ctx.results[0].nodes.values()) { if (node.indices.docs.count == 4) { return true } }"
)]
#[case::indices(
    json!({"path": "_cat/indices"}),
    "for (row in ctx.results[0].indices) { if (row.index == 'logs' && row.health == 'green') { return true } }"
)]
#[case::missing_index(
    json!({"path": "_cat/indices", "path_params": "nope"}),
    "return ctx.results[0].indices.size() == 0"
)]
#[case::shards(
    json!({"path": "_cat/shards", "path_params": "logs"}),
    "return ctx.results[0].shards[0].primaryOrReplica == 'p' && ctx.results[0].shards[0].state == 'STARTED'"
)]
#[case::recovery(
    json!({"path": "_cat/recovery", "path_params": "logs"}),
    "return ctx.results[0].logs.shards.size() == 1"
)]
#[case::tasks(json!({"path": "_cat/tasks"}), "return ctx.results[0].tasks != null")]
#[case::pending(json!({"path": "_cat/pending_tasks"}), "return ctx.results[0].tasks.size() == 0")]
#[case::by_the_name_of_the_cluster(
    json!({"path": "_cluster/health", "clusters": ["edgewit"]}),
    "return ctx.results[0].edgewit.number_of_nodes == 1"
)]
#[tokio::test]
async fn a_condition_sees_the_answer(#[case] uri: Value, #[case] condition: &str) {
    let app = alone(json!({})).await;
    let mapped = json!({"settings": {"number_of_replicas": 0}});
    app.ok("PUT /logs", Some(mapped)).await;
    logs(&app).await;
    assert_eq!(judged(&app, &uri, condition).await, Ok(json!(true)));
}

#[rstest]
#[case::shards(
    json!({"path": "_cat/shards", "path_params": "nope"}),
    "no such index [nope]"
)]
#[case::repository(json!({"path": "_cat/snapshots", "path_params": "norepo"}), "[norepo] missing")]
#[case::params(
    json!({"path": "_nodes/stats", "path_params": "jvm"}),
    "The API does not use path parameters."
)]
#[case::cluster(
    json!({"path": "_cluster/health", "clusters": ["west"]}),
    "no such remote cluster: [west]"
)]
#[tokio::test]
async fn an_input_without_an_answer_says_why(#[case] uri: Value, #[case] why: &str) {
    let app = alone(json!({})).await;
    assert_eq!(judged(&app, &uri, "return true").await, Err(json!(why)));
}

#[tokio::test]
async fn while_it_is_off_monitors_look_at_their_own_cluster() {
    let app = alone(json!({CLUSTERS: false})).await;
    let uri = json!({"path": "_cluster/health", "clusters": ["west"]});
    let condition = "return ctx.results[0].number_of_nodes == 1";
    assert_eq!(judged(&app, &uri, condition).await, Ok(json!(true)));

    let (status, answer) = app.call(&format!("{INDEXES}?indexes=logs"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        answer["error"]["reason"],
        json!("Remote monitoring is not enabled.")
    );
}

#[tokio::test]
async fn indices_are_listed_with_their_health() {
    let app = alone(json!({})).await;
    let mapped = json!({
        "settings": {"number_of_replicas": 0}, "aliases": {"all": {}},
        "mappings": {"properties": {"n": {"type": "long"}}},
    });
    app.ok("PUT /logs", Some(mapped)).await;
    let mut found = app
        .ok(&format!("{INDEXES}?indexes=logs,all,nope*,west:logs"), None)
        .await;
    assert!(found["edgewit"]["latency"].take().is_u64());
    let index =
        |name: &str, health: Option<&str>| json!({"name": name, "health": health, "mappings": {}});
    let expected = json!({"edgewit": {
        "cluster": "edgewit", "health": "GREEN", "hub_cluster": true, "latency": null,
        "indexes": {"logs": index("logs", Some("GREEN")), "all": index("all", None)},
    }});
    assert_eq!(found, expected);

    let found = app
        .ok(
            &format!("{INDEXES}?indexes=logs&include_mappings=true"),
            None,
        )
        .await;
    assert_eq!(
        found["edgewit"]["indexes"]["logs"]["mappings"],
        json!({"properties": {"n": {"type": "long"}}})
    );
    for nothing in ["nope", "nope*", "west:logs"] {
        let request = format!("{INDEXES}?indexes={nothing}");
        assert_eq!(app.ok(&request, None).await, json!({}), "{nothing}");
    }
}

#[rstest]
#[case::none("")]
#[case::empty("?indexes=")]
#[case::upper_case("?indexes=logs,Logs")]
#[tokio::test]
async fn names_that_no_index_can_have_are_refused(#[case] query: &str) {
    let app = alone(json!({})).await;
    let (status, answer) = app.call(&format!("{INDEXES}{query}"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(answer["error"]["type"], json!("alerting_exception"));
    assert_eq!(
        answer["error"]["reason"],
        json!("Indexes includes an invalid pattern.")
    );
}
