//! Monitors that ask with PPL (ADR 0459).

use super::*;

const SAYS: &str = "{{#ctx.ppl_query_results}}{{host}} {{/ctx.ppl_query_results}}";

/// Tells about each host with errors; it is off, so only `_execute` runs it.
fn hosts(condition: &str) -> Value {
    json!({
        "type": "monitor",
        "name": "hosts",
        "monitor_type": "ppl_monitor",
        "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "SECONDS"}},
        "inputs": [{"ppl_input": {"query": "source=logs | sort host", "query_language": "ppl"}}],
        "triggers": [{"ppl_trigger": {
            "id": "T",
            "name": "errors",
            "severity": "1",
            "type": "custom",
            "custom_condition": condition,
            "actions": [{
                "id": "A", "name": "tell", "destination_id": "hook",
                "message_template": {"source": SAYS}, "throttle_enabled": false,
            }],
        }}],
    })
}

const ERRORS: &str = "where level = 'error' | fields host";

fn hosts_of(alert: &Value) -> Vec<&str> {
    let rows = alert["query_results"].as_array().expect("rows").iter();
    rows.map(|row| row["host"].as_str().expect("a host"))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_that_is_on_tells_about_its_rows_by_itself() {
    let app = App::start().await;
    let mut monitor = hosts(ERRORS);
    monitor["enabled"] = json!(true);
    let id = app.create(monitor).await;
    let query = format!("?monitorId={id}");
    let since = Instant::now();
    while app.states(&query).await != ["ACTIVE"] {
        assert!(since.elapsed() < PATIENCE, "no alert");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(app.heard()[0], "h0 h2 ");
    let (alerts, _) = app.alerts(&query).await;
    assert_eq!(hosts_of(&alerts[0]), ["h0", "h2"]);
    assert_eq!(alerts[0]["query"], "source=logs | sort host");
}

#[tokio::test]
async fn an_alert_follows_the_rows_until_there_are_none() {
    let app = App::start().await;
    let id = app.create(hosts(ERRORS)).await;
    let query = format!("?monitorId={id}");
    app.run(&id).await;
    app.log("0", "ok").await;
    app.run(&id).await;
    let (alerts, _) = app.alerts(&query).await;
    assert_eq!((alerts.len(), hosts_of(&alerts[0])), (1, vec!["h2"]));
    app.log("2", "ok").await;
    app.run(&id).await;
    assert_eq!(app.states(&query).await, ["COMPLETED"]);
    assert_eq!(app.heard(), ["h0 h2 ", "h2 "]);
}

#[tokio::test]
async fn a_query_that_no_longer_works_is_an_alert() {
    let app = App::start().await;
    let id = app.create(hosts(ERRORS)).await;
    app.ok("DELETE /logs", None).await;
    let run = app.run(&id).await;
    let why = "no such index [logs]";
    assert_eq!(run["trigger_results"]["T"]["error"], why);
    let (alerts, _) = app.alerts(&format!("?monitorId={id}")).await;
    assert_eq!(alerts[0]["state"], "ERROR");
    assert_eq!(
        alerts[0]["error_message"],
        format!("Failed evaluating trigger:\n{why}")
    );
    assert_eq!(alerts[0].get("query_results"), None);
}

/// Alerts of before are in indices that do not know the rows, and rows of two monitors may have the same name for different
/// things.
#[tokio::test]
async fn alert_indices_take_any_rows() {
    let app = App::start().await;
    let old = json!({"mappings": {"dynamic": false, "properties": {
        "workflow_id": {"type": "keyword"}, "monitor_id": {"type": "keyword"},
    }}});
    app.ok("PUT /.opendistro-alerting-alerts", Some(old)).await;
    for value in ["1", "'a'", "timestamp('2026-01-01 00:00:00')"] {
        let condition = format!("where level = 'error' | eval x = {value} | fields host, x");
        let id = app.create(hosts(&condition)).await;
        app.run(&id).await;
        let states = app.states(&format!("?monitorId={id}")).await;
        assert_eq!(states, ["ACTIVE"], "{value}");
    }
    let mapping = "GET /.opendistro-alerting-alerts/_mapping";
    let mapping = app.ok(mapping, None).await;
    let fields = &mapping[".opendistro-alerting-alerts"]["mappings"]["properties"];
    assert_eq!(fields["query"]["type"], "text");
    assert_eq!(fields["query_results"]["enabled"], false);
}

#[tokio::test]
async fn a_workflow_cannot_run_one() {
    let app = App::start().await;
    let id = app.create(hosts(ERRORS)).await;
    let workflow = json!({
        "type": "workflow",
        "name": "both",
        "workflow_type": "composite",
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"composite_input": {"sequence": {"delegates": [{"order": 1, "monitor_id": id}]}}}],
        "triggers": [],
    });
    let (status, answer) = app
        .call("POST /_plugins/_alerting/workflows", Some(workflow))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        answer["error"]["reason"],
        "Unsupported monitor type ppl_monitor"
    );
}
