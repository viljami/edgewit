//! `plugins.alerting.*` of monitors that ask with PPL (ADR 0459).

use edgewit_alerting::limits::{
    PPL_MESSAGE, PPL_PATIENCE, PPL_QUERY, PPL_ROWS, PPL_SHOWN, PPL_SUBJECT, PPL_TRIGGERS,
};
use rstest::rstest;
use serde_json::{Value, json};

use crate::{alone, slow};

const PATH: &str = "/_plugins/_alerting/monitors";

/// A trigger with an action whose subject and message have these lengths.
fn trigger(id: &str, subject: usize, message: usize) -> Value {
    json!({"ppl_trigger": {
        "id": id, "name": id, "severity": "1",
        "type": "number_of_results", "num_results_condition": ">", "num_results_value": 2,
        "actions": [{
            "id": "a", "name": "a", "destination_id": "d",
            "subject_template": {"source": "s".repeat(subject)},
            "message_template": {"source": "m".repeat(message)},
        }],
    }})
}

/// A monitor of `logs`; it is off, so only `_execute` runs it.
fn monitor(triggers: &[Value]) -> Value {
    json!({
        "name": "m", "monitor_type": "ppl_monitor", "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"ppl_input": {"query": "source=logs"}}],
        "triggers": triggers,
    })
}

#[rstest]
#[case::triggers(
    json!({PPL_TRIGGERS: 1}),
    "PPL Monitor  has too many triggers. Max allowed triggers is 1."
)]
#[case::rows(
    json!({PPL_ROWS: 1}),
    "Trigger x checks for number of results threshold of 2, but PPL Alerting is configured only to retrieve 1 query \
     results maximum. Please lower the number of results value to one below this maximum value, or adjust the cluster \
     setting: plugins.alerting.ppl_query_results_max_datarows"
)]
#[case::query(json!({PPL_QUERY: 10}), "PPL Query length must be at most 10 but was 11")]
#[case::subject(
    json!({PPL_SUBJECT: 100}),
    "Notification subject source cannot exceed length: 100"
)]
#[case::message(
    json!({PPL_MESSAGE: 1000}),
    "Notification message source cannot exceed length: 1000"
)]
#[tokio::test]
async fn a_monitor_past_a_setting_is_refused(#[case] settings: Value, #[case] reason: &str) {
    let app = alone(settings).await;
    app.ok("PUT /logs", None).await;
    let monitor = monitor(&[trigger("x", 101, 1001), trigger("y", 1, 1)]);
    let refused = app.refused(&format!("POST {PATH}"), monitor).await;
    assert_eq!(refused, reason);
}

#[tokio::test]
async fn a_run_looks_at_as_many_rows_as_the_settings_say() {
    let app = alone(json!({PPL_ROWS: 3, PPL_SHOWN: 10})).await;
    for id in 0..5 {
        let request = format!("PUT /logs/_doc/{id}?refresh=true");
        app.ok(&request, Some(json!({"n": id}))).await;
    }
    let request = format!("POST {PATH}/_execute?dryrun=true");
    let run = app.ok(&request, Some(monitor(&[trigger("x", 1, 1)]))).await;
    let found = &run["input_results"];
    assert_eq!(found["ppl_num_results"], 3);
    let instead = "The PPL Query results were too large and thus excluded.";
    assert_eq!(found["ppl_query_results"], json!([{"message": instead}]));
    assert_eq!(run["trigger_results"]["x"]["triggered"], true);
}

/// The query reads thousands of rows: a quick one may be done before anyone looks at the clock.
#[tokio::test]
async fn a_run_waits_for_its_query_for_as_long_as_the_setting_says() {
    let app = alone(json!({PPL_PATIENCE: "5ms"})).await;
    let documents = app.server.post("/logs/_bulk?refresh=true");
    let documents = documents.content_type("application/x-ndjson");
    let written = documents.bytes(slow::documents().into()).await;
    written.assert_status_ok();
    let request = format!("POST {PATH}/_execute?dryrun=true");
    let run = app.ok(&request, Some(monitor(&[trigger("x", 1, 1)]))).await;
    assert_eq!(run["input_results"]["error"], "no answer within 5ms");
}
