//! `plugins.alerting.*`.

use edgewit_alerting::limits::{MESSAGES, MONITORS, PATIENCE, THROTTLE, TRIGGERS};
use serde_json::{Value, json};

use crate::{App, alone, slow};

const PATH: &str = "/_plugins/_alerting/monitors";

pub fn trigger(name: &str) -> Value {
    json!({"query_level_trigger": {
        "name": name, "severity": "1",
        "condition": {"script": {"source": "ctx.results[0].hits.total.value > 0", "lang": "painless"}},
        "actions": [],
    }})
}

/// A monitor of `logs` with `triggers`; it is off, so only `_execute` runs it.
pub fn monitor(triggers: &[Value]) -> Value {
    json!({
        "name": "m", "monitor_type": "query_level_monitor", "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"search": {"indices": ["logs"], "query": {"query": {"match_all": {}}}}}],
        "triggers": triggers,
    })
}

/// Four documents, each with a host of its own.
pub async fn logs(app: &App) {
    for id in 0..4 {
        let document = json!({"host": format!("h{id}")});
        app.ok(&format!("PUT /logs/_doc/{id}?refresh=true"), Some(document))
            .await;
    }
}

pub async fn create(app: &App, monitor: Value) -> String {
    let made = app.ok(&format!("POST {PATH}"), Some(monitor)).await;
    made["_id"].as_str().expect("an id").to_owned()
}

#[tokio::test]
async fn there_are_as_many_monitors_as_the_setting_says() {
    let app = alone(json!({MONITORS: 1})).await;
    app.ok("PUT /logs", None).await;
    let id = create(&app, monitor(&[])).await;
    let reason = app.refused(&format!("POST {PATH}"), monitor(&[])).await;
    assert_eq!(
        reason,
        "This request would create more than the allowed monitors [1]."
    );
    // A change makes none.
    app.ok(&format!("PUT {PATH}/{id}"), Some(monitor(&[])))
        .await;
}

#[tokio::test]
async fn a_monitor_has_as_many_triggers_as_the_setting_says() {
    let app = alone(json!({TRIGGERS: 1})).await;
    app.ok("PUT /logs", None).await;
    let (one, two) = (
        monitor(&[trigger("a")]),
        monitor(&[trigger("a"), trigger("b")]),
    );
    let id = create(&app, one).await;
    let why = "The current cluster settings only allow up to 1 triggers per monitor.";
    for request in [format!("POST {PATH}"), format!("PUT {PATH}/{id}")] {
        assert_eq!(app.refused(&request, two.clone()).await, why);
    }
    // One that is not stored may have more.
    app.ok(&format!("POST {PATH}/_execute"), Some(two)).await;
}

#[tokio::test]
async fn an_action_waits_for_as_long_as_the_setting_says() {
    let app = alone(json!({THROTTLE: "1h"})).await;
    app.ok("PUT /logs", None).await;
    let waits = |minutes: u32| {
        let mut trigger = trigger("a");
        trigger["query_level_trigger"]["actions"] = json!([{
            "name": "tell", "destination_id": "hook", "message_template": {"source": "x"},
            "throttle_enabled": true, "throttle": {"value": minutes, "unit": "MINUTES"},
        }]);
        monitor(&[trigger])
    };
    create(&app, waits(60)).await;
    let reason = app.refused(&format!("POST {PATH}"), waits(61)).await;
    assert_eq!(
        reason,
        "Can only set throttle period less than or equal to 1h"
    );
}

/// Four buckets make four alerts.
#[tokio::test]
async fn many_alerts_share_a_message() {
    let app = alone(json!({MESSAGES: 4})).await;
    logs(&app).await;
    app.channel("hook").await;
    let per_alert =
        json!({"action_execution_scope": {"per_alert": {"actionable_alerts": ["NEW", "DEDUPED"]}}});
    let mut hosts = monitor(&[json!({"bucket_level_trigger": {
        "name": "any", "severity": "2",
        "condition": {"buckets_path": {"n": "_count"}, "parent_bucket_path": "hosts",
            "script": {"source": "params.n > 0"}},
        "actions": [{"name": "tell", "destination_id": "hook", "message_template": {"source": "x"},
            "action_execution_policy": per_alert}],
    }})]);
    hosts["monitor_type"] = json!("bucket_level_monitor");
    hosts["inputs"][0]["search"]["query"] = json!({"size": 0, "aggs": {"hosts": {
        "composite": {"sources": [{"host": {"terms": {"field": "host.keyword"}}}]},
    }}});
    let id = create(&app, hosts).await;
    let run = format!("POST {PATH}/{id}/_execute");
    app.ok(&run, None).await;
    assert_eq!(app.heard(), 4);
    app.set(json!({MESSAGES: 3})).await;
    app.ok(&run, None).await;
    assert_eq!(app.heard(), 5);
}

/// The search is a slow one: a quick one may be done before anyone looks at the clock.
#[tokio::test]
async fn a_run_waits_for_its_search_for_as_long_as_the_setting_says() {
    let app = alone(json!({PATIENCE: "100ms"})).await;
    let documents = app.server.post("/logs/_bulk?refresh=true");
    let documents = documents.content_type("application/x-ndjson");
    let written = documents.bytes(slow::documents().into()).await;
    written.assert_status_ok();
    let mut patient = monitor(&[trigger("a")]);
    patient["inputs"][0]["search"]["query"] =
        serde_json::from_str(&slow::search(&json!({}))).expect("JSON");
    let id = create(&app, patient).await;
    let answer = app.ok(&format!("POST {PATH}/{id}/_execute"), None).await;
    let error = answer["input_results"]["error"].to_string();
    assert!(error.contains("no answer within 100ms"), "{answer}");
}

/// OpenSearch 3.10.1 keeps an acknowledged alert among the open ones until it is over, too.
#[tokio::test]
async fn without_a_history_an_alert_that_is_over_is_gone() {
    let app = alone(json!({"plugins.alerting.alert_history_enabled": false})).await;
    logs(&app).await;
    let id = create(&app, monitor(&[trigger("a")])).await;
    let run = format!("POST {PATH}/{id}/_execute");
    let alerts = format!("GET {PATH}/alerts?monitorId={id}");
    app.ok(&run, None).await;
    let found = app.ok(&alerts, None).await;
    assert_eq!(found["alerts"][0]["state"], "ACTIVE", "{found}");
    app.ok(
        "POST /logs/_delete_by_query?refresh=true",
        Some(json!({"query": {"match_all": {}}})),
    )
    .await;
    app.ok(&run, None).await;
    let found = app.ok(&alerts, None).await;
    assert_eq!(found["totalAlerts"], 0, "{found}");
}
