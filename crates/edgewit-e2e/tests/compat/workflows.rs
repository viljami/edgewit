//! Alerting workflows, also called composite monitors: monitors that run in order, and alerts about what they found
//! together (ADR 0354).
//! <https://docs.opensearch.org/3.10/observing-your-data/alerting/composite-monitors/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const MONITORS: &str = "/_plugins/_alerting/monitors";
const WORKFLOWS: &str = "/_plugins/_alerting/workflows";

async fn created(method: &str, path: &str, body: &Value) -> Value {
    let (status, answer) = call(method, path, Some(&body.to_string())).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    answer
}

fn id(made: &Value) -> String {
    made["_id"].as_str().unwrap().to_owned()
}

/// A new index, and a monitor for each of `queries` that tells about its new documents that match.
async fn watched<const N: usize>(queries: [&str; N]) -> (String, [String; N]) {
    let index = unique_name("composed");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"region": {"type": "keyword"}, "status": {"type": "long"}}},
    });
    assert!(put_index(&index, Some(&body)).await.status().is_success());
    let mut monitors = std::array::from_fn(|_| String::new());
    for (made, query) in monitors.iter_mut().zip(queries) {
        let monitor = json!({
            "type": "monitor",
            "name": query,
            "monitor_type": "doc_level_monitor",
            "enabled": false,
            "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
            "inputs": [{"doc_level_input": {"indices": [index], "queries": [
                {"id": "q", "name": "q", "query": query, "tags": []},
            ]}}],
            "triggers": [{"document_level_trigger": {
                "id": "t",
                "name": "found",
                "severity": "1",
                "condition": {"script": {"source": "query[name=q]", "lang": "painless"}},
                "actions": [],
            }}],
        });
        *made = id(&created("POST", MONITORS, &monitor).await);
    }
    (index, monitors)
}

async fn write(index: &str, id: &str, region: &str, status: u32) {
    let document = json!({"region": region, "status": status});
    let path = format!("/{index}/_doc/{id}?refresh=true");
    created("PUT", &path, &document).await;
}

fn trigger(id: &str, condition: &str) -> Value {
    json!({"chained_alert_trigger": {
        "id": id,
        "name": id,
        "severity": "2",
        "condition": {"script": {"source": condition, "lang": "painless"}},
        "actions": [],
    }})
}

/// Runs `monitors` in order. It is off, so only `_execute` runs it.
fn workflow(monitors: &[String], triggers: &Value) -> Value {
    let steps = monitors.iter().zip(1..);
    let delegates = steps.map(|(id, order)| json!({"order": order, "monitor_id": id}));
    json!({
        "type": "workflow",
        "schema_version": 0,
        "name": "composed",
        "workflow_type": "composite",
        "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"composite_input": {"sequence": {"delegates": delegates.collect::<Vec<_>>()}}}],
        "triggers": triggers,
    })
}

/// Which triggers of a run fired.
fn fired(run: &Value) -> Vec<&str> {
    let results = run["trigger_results"].as_object().unwrap();
    let fired = results
        .iter()
        .filter(|(_, result)| result["triggered"] == true);
    fired.map(|(id, _)| id.as_str()).collect()
}

async fn alerts(id: &str) -> Value {
    let path = format!("{WORKFLOWS}/alerts?workflowIds={id}&getAssociatedAlerts=true");
    ok("GET", &path, None).await
}

#[tokio::test]
async fn an_alert_goes_from_active_to_completed() {
    let (index, monitors) = watched(["region:west", "status:>400"]).await;
    let [west, err] = &monitors;
    let triggers = json!([
        trigger("both", &format!("monitor[id={west}] && monitor[id={err}]")),
        trigger(
            "either",
            &format!("monitor[id={west}] || monitor[id={err}]")
        ),
        trigger("only", &format!("monitor[id={west}] && !monitor[id={err}]")),
    ]);
    let made = created("POST", WORKFLOWS, &workflow(&monitors, &triggers)).await;
    let workflow_id = id(&made);
    let execute = format!("{WORKFLOWS}/{workflow_id}/_execute");

    let nothing = ok("POST", &execute, None).await;
    write(&index, "1", "west", 1).await;
    let west_only = ok("POST", &execute, None).await;
    write(&index, "2", "west", 500).await;
    let both = ok("POST", &execute, None).await;
    let open = alerts(&workflow_id).await;
    let of_monitor = ok("GET", &format!("{MONITORS}/alerts?monitorId={west}"), None).await;
    let last = ok("POST", &execute, None).await;
    let over = alerts(&workflow_id).await;
    ok(
        "DELETE",
        &format!("{WORKFLOWS}/{workflow_id}?deleteDelegateMonitors=true"),
        None,
    )
    .await;
    delete_index_quietly(&index).await;

    assert_eq!(fired(&nothing), [""; 0]);
    assert_eq!(fired(&west_only), ["either", "only"]);
    assert_eq!(fired(&both), ["both", "either"]);
    assert_eq!(fired(&last), [""; 0]);
    assert_eq!(
        (&both["workflow_name"], &both["workflow_id"], &both["error"]),
        (&json!("composed"), &json!(workflow_id), &Value::Null)
    );
    let names: Vec<&Value> = both["monitor_run_results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|run| &run["monitor_name"])
        .collect();
    assert_eq!(names, ["region:west", "status:>400"]);

    // `only` is over, `both` is new, and `either` goes on.
    let states = |found: &Value| {
        let alerts = found["alerts"].as_array().unwrap().iter();
        let mut states: Vec<String> = alerts
            .map(|alert| format!("{} {}", alert["trigger_id"], alert["state"]).replace('"', ""))
            .collect();
        states.sort();
        states
    };
    assert_eq!(
        states(&open),
        ["both ACTIVE", "either ACTIVE", "only COMPLETED"]
    );
    assert_eq!(
        states(&over),
        ["both COMPLETED", "either COMPLETED", "only COMPLETED"]
    );
    let of_two = open["alerts"].as_array().unwrap().iter();
    let alert = of_two
        .clone()
        .find(|alert| alert["trigger_id"] == "both")
        .unwrap();
    let about = [
        "monitor_id",
        "monitor_version",
        "monitor_name",
        "workflow_id",
        "workflow_name",
        "severity",
        "finding_ids",
        "related_doc_ids",
    ]
    .map(|name| alert[name].clone());
    let expected = json!(["", -1, "", workflow_id, "composed", "2", [], []]);
    assert_eq!(json!(about), expected);
    let associated = open["associatedAlerts"].as_array().unwrap();
    let ids = alert["associated_alert_ids"].as_array().unwrap();
    let of_both: Vec<&Value> = associated
        .iter()
        .filter(|one| ids.contains(&one["id"]))
        .collect();
    assert_eq!(of_both.len(), 2);
    for one in of_both {
        assert_eq!(
            (&one["state"], &one["workflow_id"]),
            (&json!("AUDIT"), &json!(workflow_id))
        );
        assert_eq!(one["related_doc_ids"], json!([format!("2|{index}")]));
    }
    assert_eq!(of_monitor["totalAlerts"], 0);
}

#[tokio::test]
async fn a_workflow_is_made_shown_changed_and_deleted() {
    let (index, monitors) = watched(["region:west", "status:>400"]).await;
    let [west, _] = &monitors;
    let mut body = workflow(
        &monitors,
        &json!([trigger("t", &format!("monitor[id={west}]"))]),
    );
    let made = created("POST", WORKFLOWS, &body).await;
    let other = id(&created("POST", WORKFLOWS, &body).await);
    let id = id(&made);
    let one = format!("{WORKFLOWS}/{id}");
    let shown = ok("GET", &one, None).await;
    let used = call("DELETE", &format!("{MONITORS}/{west}"), None).await;
    let monitor = ok("GET", &format!("{MONITORS}/{west}"), None).await;
    body["name"] = json!("changed");
    let changed = ok("PUT", &one, Some(&body.to_string())).await;
    let shared = call(
        "DELETE",
        &format!("{one}?deleteDelegateMonitors=true"),
        None,
    )
    .await;
    let gone = ok("DELETE", &one, None).await;
    let missing = call("GET", &one, None).await;
    let all = ok(
        "DELETE",
        &format!("{WORKFLOWS}/{other}?deleteDelegateMonitors=true"),
        None,
    )
    .await;
    let no_monitor = call("GET", &format!("{MONITORS}/{west}"), None).await;
    delete_index_quietly(&index).await;

    let mut fields = made["workflow"].clone();
    for name in ["last_update_time", "schema_version"] {
        assert!(fields[name].take().is_i64());
    }
    let mut expected = workflow(
        &monitors,
        &json!([trigger("t", &format!("monitor[id={west}]"))]),
    );
    let more = json!({"enabled_time": null, "last_update_time": null, "schema_version": null, "owner": "alerting",
        "audit_delegate_monitor_alerts": true});
    for (name, value) in more.as_object().unwrap() {
        expected[name] = value.clone();
    }
    assert_eq!(fields, expected);
    assert_eq!(
        (&made["_version"], &shown["workflow"]),
        (&json!(1), &made["workflow"])
    );
    let mut used_by = monitor["associated_workflows"].as_array().unwrap().clone();
    used_by.sort_by_key(|workflow| workflow["id"] != json!(id));
    let expected = [
        json!({"id": id, "name": "composed"}),
        json!({"id": other, "name": "composed"}),
    ];
    assert_eq!(used_by, expected);
    assert_eq!(
        (&changed["_version"], &changed["workflow"]["name"]),
        (&json!(2), &json!("changed"))
    );
    assert_eq!(
        gone,
        json!({"_id": id, "_version": 3, "NON_DELETED_MONITORS": null})
    );
    assert_eq!(
        all,
        json!({"_id": other, "_version": 2, "NON_DELETED_MONITORS": []})
    );
    let not_found = refusal(
        404,
        "Workflow not found.",
        "org.opensearch.OpenSearchStatusException",
    );
    assert_eq!(missing, (StatusCode::NOT_FOUND, not_found));
    assert_eq!(no_monitor.0, StatusCode::NOT_FOUND);
    let reason = &used.1["error"]["reason"];
    assert_eq!(
        reason,
        "Monitor can't be deleted because it is a part of workflow(s)"
    );
    let expected = json!({"type": "illegal_state_exception", "reason": null});
    for (status, answer) in [used, shared] {
        assert_eq!(
            (status, &answer["error"]["caused_by"]),
            (StatusCode::FORBIDDEN, &expected)
        );
    }
}

fn refusal(status: u16, reason: &str, cause: &str) -> Value {
    json!({
        "error": {
            "root_cause": [{"type": "alerting_exception", "reason": reason}],
            "type": "alerting_exception",
            "reason": reason,
            "caused_by": {"type": "exception", "reason": format!("{cause}: {reason}")},
        },
        "status": status,
    })
}

fn plain(kind: &str, reason: &str) -> Value {
    json!({
        "error": {"root_cause": [{"type": kind, "reason": reason}], "type": kind, "reason": reason},
        "status": 400,
    })
}

const REQUEST: &str = "action_request_validation_exception";
const ARGUMENT: &str = "illegal_argument_exception";

/// What replaces a part of the workflow, by its place.
#[rstest]
#[case::no_input("/inputs", &json!([]), REQUEST, "Validation Failed: 1: Input list can not be empty.;")]
#[case::no_monitor(
    "/inputs/0/composite_input/sequence/delegates",
    &json!([]),
    REQUEST,
    "Validation Failed: 1: Delegates list can not be empty.;"
)]
#[case::twice(
    "/inputs/0/composite_input/sequence/delegates/1/monitor_id",
    &json!("a"),
    REQUEST,
    "Validation Failed: 1: Duplicate delegates not allowed;"
)]
#[case::order(
    "/inputs/0/composite_input/sequence/delegates/1/order",
    &json!(1),
    REQUEST,
    "Validation Failed: 1: Sequence ordering of delegate monitor shouldn't contain duplicate order values;"
)]
#[case::findings_of_a_later_one(
    "/inputs/0/composite_input/sequence/delegates/0",
    &json!({"order": 1, "monitor_id": "a", "chained_monitor_findings": {"monitor_id": "b"}}),
    REQUEST,
    "Validation Failed: 1: Chained Findings Monitor b should be executed before monitor a;"
)]
#[case::findings_of_none(
    "/inputs/0/composite_input/sequence/delegates/0",
    &json!({"order": 1, "monitor_id": "a", "chained_monitor_findings": {"monitor_id": "c"}}),
    REQUEST,
    "Validation Failed: 1: Chained Findings Monitor c doesn't exist in sequence;"
)]
#[tokio::test]
async fn a_bad_workflow_is_refused(
    #[case] place: &str,
    #[case] value: &Value,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let mut body = workflow(&["a".to_owned(), "b".to_owned()], &json!([]));
    body.pointer_mut(place).unwrap().clone_from(value);
    let answer = call("POST", WORKFLOWS, Some(&body.to_string())).await;
    assert_eq!(answer, (StatusCode::BAD_REQUEST, plain(kind, reason)));
}

#[tokio::test]
async fn a_workflow_needs_a_name() {
    let mut body = workflow(&["a".to_owned()], &json!([]));
    body.as_object_mut().unwrap().remove("name");
    let answer = call("POST", WORKFLOWS, Some(&body.to_string())).await;
    let expected = plain(ARGUMENT, "Workflow name is null");
    assert_eq!(answer, (StatusCode::BAD_REQUEST, expected));
}

#[tokio::test]
async fn what_is_not_there_is_refused() {
    let nope = unique_name("nope");
    let status = "org.opensearch.OpenSearchStatusException";
    let one = format!("{WORKFLOWS}/{nope}");
    let body = |alerts: Value| Some(json!({"alerts": alerts}).to_string());
    for (method, path, body, expected) in [
        (
            "GET",
            one.clone(),
            None,
            refusal(404, "Workflow not found.", status),
        ),
        (
            "DELETE",
            one.clone(),
            None,
            refusal(404, "Workflow not found.", status),
        ),
        (
            "POST",
            format!("{one}/_execute"),
            None,
            refusal(404, &format!("Can't find workflow with id: {nope}"), status),
        ),
        (
            "POST",
            format!("{one}/_acknowledge/alerts"),
            body(json!(["a"])),
            refusal(
                500,
                &format!("No workflow found with id [{nope}]"),
                "org.opensearch.ResourceNotFoundException",
            ),
        ),
        (
            "POST",
            format!("{one}/_acknowledge/alerts"),
            body(json!([])),
            plain(ARGUMENT, "You must provide at least one alert id."),
        ),
    ] {
        let (_, answer) = call(method, &path, body.as_deref()).await;
        assert_eq!(answer, expected, "{method} {path}");
    }
}
