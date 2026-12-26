//! Workflows: monitors that run in order, and alerts about what they found together (ADR 0354).

use rstest::rstest;
use serde_json::{Value, json};

use super::{
    App, MONITORS,
    documents::{by_query, each_error},
    many_errors, wait, with,
};

const WORKFLOWS: &str = "/_plugins/_alerting/workflows";

/// Runs `delegates` in order, and tells when `condition` holds. It is off, so only `_execute` runs it.
fn workflow(delegates: &Value, condition: &str) -> Value {
    json!({
        "type": "workflow",
        "name": "both",
        "workflow_type": "composite",
        "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"composite_input": {"sequence": {"delegates": delegates}}}],
        "triggers": [{"chained_alert_trigger": {
            "id": "c1",
            "name": "together",
            "severity": "1",
            "condition": {"script": {"source": condition, "lang": "painless"}},
            "actions": [{
                "id": "a1",
                "name": "tell",
                "destination_id": "hook",
                "message_template": {"source": "{{ctx.monitor.name}}: {{ctx.results.triggerResults.c1.triggerName}}"},
            }],
        }}],
    })
}

/// `monitors` one after the other.
fn in_order(monitors: &[&str]) -> Value {
    let steps = monitors.iter().zip(1..);
    steps
        .map(|(id, order)| json!({"order": order, "monitor_id": id}))
        .collect()
}

impl App {
    async fn compose(&self, workflow: Value) -> String {
        let made = self.ok(&format!("POST {WORKFLOWS}"), Some(workflow)).await;
        made["_id"].as_str().expect("an id").to_owned()
    }

    async fn execute(&self, id: &str) -> Value {
        let run = self
            .ok(&format!("POST {WORKFLOWS}/{id}/_execute"), None)
            .await;
        assert_eq!(run["error"], Value::Null, "{run}");
        run
    }

    /// The alerts of the workflow `id`, and those of its monitors.
    async fn chained(&self, id: &str) -> (Vec<Value>, Vec<Value>) {
        let path = format!("GET {WORKFLOWS}/alerts?workflowIds={id}&getAssociatedAlerts=true");
        let found = self.ok(&path, None).await;
        let list = |name: &str| found[name].as_array().expect("alerts").clone();
        (list("alerts"), list("associatedAlerts"))
    }

    async fn chained_states(&self, id: &str) -> Vec<Value> {
        let (alerts, _) = self.chained(id).await;
        let mut states: Vec<Value> = alerts.iter().map(|alert| alert["state"].clone()).collect();
        states.sort_by_key(Value::to_string);
        states
    }
}

#[tokio::test]
async fn one_alert_tells_what_the_monitors_found_together() {
    let app = App::start().await;
    let many = app.create(many_errors()).await;
    let each = app.create(each_error(&json!(["logs"]))).await;
    let condition = format!("monitor[id={many}] && monitor[id={each}]");
    let id = app
        .compose(workflow(&in_order(&[&many, &each]), &condition))
        .await;

    let run = app.execute(&id).await;
    assert_eq!(
        run["trigger_results"]["c1"]["triggered"], false,
        "only one found something"
    );
    assert_eq!(app.chained(&id).await, (vec![], vec![]));

    app.log("7", "error").await;
    let run = app.execute(&id).await;
    assert_eq!(run["trigger_results"]["c1"]["triggered"], true);
    assert_eq!(
        app.heard(),
        ["both: together"],
        "the monitors themselves are quiet"
    );
    let (alerts, associated) = app.chained(&id).await;
    let [alert] = alerts.as_slice() else {
        panic!("one alert, not {alerts:?}");
    };
    assert_eq!(
        (
            &alert["state"],
            &alert["workflow_name"],
            &alert["monitor_id"]
        ),
        (&json!("ACTIVE"), &json!("both"), &json!(""))
    );
    let mut of: Vec<&Value> = associated
        .iter()
        .map(|alert| &alert["monitor_id"])
        .collect();
    of.sort_by_key(|id| **id != many);
    assert_eq!(of, [&many, &each]);
    assert!(associated.iter().all(|alert| alert["state"] == "AUDIT"));
    assert_eq!(
        app.alerts("").await.1,
        0,
        "those of the monitors are the workflow's"
    );

    // Nothing new for the second monitor.
    app.execute(&id).await;
    assert_eq!(app.chained_states(&id).await, ["COMPLETED"]);
    assert_eq!(app.heard().len(), 1);
}

/// A workflow has its own place in the documents, beside that of the monitor alone.
#[tokio::test]
async fn a_monitor_goes_on_by_itself_too() {
    let app = App::start().await;
    let each = app.create(each_error(&json!(["logs"]))).await;
    let id = app
        .compose(workflow(
            &in_order(&[&each]),
            &format!("monitor[id={each}]"),
        ))
        .await;
    app.log("7", "error").await;
    let found = json!({"q1": ["7|logs"]});
    assert_eq!(
        by_query(&app.execute(&id).await["monitor_run_results"][0]),
        &found
    );
    assert_eq!(by_query(&app.run(&each).await), &found);
    assert_eq!(
        by_query(&app.execute(&id).await["monitor_run_results"][0]),
        &json!({})
    );
}

/// The second monitor sees only the documents that the first found.
#[tokio::test]
async fn a_monitor_looks_at_what_another_found() {
    let app = App::start().await;
    let errors = app.create(each_error(&json!(["logs"]))).await;
    let mut on_nine = each_error(&json!(["logs"]));
    on_nine["inputs"][0]["doc_level_input"]["queries"] =
        json!([{"id": "all", "name": "all", "query": "host:*", "tags": ["bad"]}]);
    let every = app.create(on_nine).await;
    let counts = app.create(many_errors()).await;
    let chained = json!({"monitor_id": errors});
    let delegates = json!([
        {"order": 1, "monitor_id": errors},
        {"order": 2, "monitor_id": every, "chained_monitor_findings": chained},
        {"order": 3, "monitor_id": counts, "chained_monitor_findings": chained},
    ]);
    let id = app
        .compose(workflow(&delegates, &format!("monitor[id={counts}]")))
        .await;
    for (document, level) in [("7", "error"), ("8", "ok")] {
        app.log(document, level).await;
    }
    let run = app.execute(&id).await;
    let results = &run["monitor_run_results"];
    assert_eq!(by_query(&results[1]), &json!({"all": ["7|logs"]}));
    let hits = |run: &Value| {
        run["monitor_run_results"][2]["input_results"]["results"][0]["hits"]["total"]["value"]
            .clone()
    };
    assert_eq!(hits(&run), 1, "of three errors, one is new");
    let run = app.execute(&id).await;
    assert_eq!(by_query(&run["monitor_run_results"][1]), &json!({}));
    assert_eq!(hits(&run), 0, "nothing was found, so nothing is looked at");
}

#[tokio::test]
async fn monitors_keep_their_own_alerts_when_the_workflow_does_not_audit() {
    let app = App::start().await;
    let many = app.create(many_errors()).await;
    let mut both = workflow(&in_order(&[&many]), &format!("monitor[id={many}]"));
    both["audit_delegate_monitor_alerts"] = json!(false);
    let id = app.compose(both).await;
    let run = app.execute(&id).await;
    assert_eq!(run["trigger_results"]["c1"]["triggered"], false);
    assert_eq!(app.heard(), ["errors: 2"]);
    assert_eq!(app.states(&format!("?monitorId={many}")).await, ["ACTIVE"]);
    assert_eq!(app.chained(&id).await, (vec![], vec![]));
}

#[tokio::test]
async fn a_dry_run_keeps_and_sends_nothing() {
    let app = App::start().await;
    let many = app.create(many_errors()).await;
    let id = app
        .compose(workflow(
            &in_order(&[&many]),
            &format!("!monitor[id={many}]"),
        ))
        .await;
    let path = format!("POST {WORKFLOWS}/{id}/_execute?dryrun=true");
    let run = app.ok(&path, None).await;
    let monitor = &run["monitor_run_results"][0]["trigger_results"]["T"];
    assert_eq!(monitor["triggered"], true, "{run}");
    assert_eq!(app.heard(), [""; 0]);
    assert_eq!(app.chained(&id).await, (vec![], vec![]));
}

#[tokio::test]
async fn an_acknowledged_alert_is_quiet_until_it_is_over() {
    let app = App::start().await;
    let many = app.create(many_errors()).await;
    let id = app
        .compose(workflow(
            &in_order(&[&many]),
            &format!("monitor[id={many}]"),
        ))
        .await;
    app.execute(&id).await;
    let (alerts, _) = app.chained(&id).await;
    let alert = alerts[0]["id"].as_str().expect("an id");
    let request = format!("POST {WORKFLOWS}/{id}/_acknowledge/alerts");
    let answer = app
        .ok(&request, Some(json!({"alerts": [alert, "zz"]})))
        .await;
    let expected = json!({"success": [alert], "failed": [
        {"zz": {"failed_reason": "Alert: zz does not exist (it may have already completed)."}}
    ]});
    assert_eq!(answer, expected);
    app.execute(&id).await;
    assert_eq!(app.chained_states(&id).await, ["ACKNOWLEDGED"]);
    assert_eq!(app.heard().len(), 1);
    app.ok("DELETE /logs/_doc/0?refresh=true", None).await;
    app.execute(&id).await;
    assert_eq!(app.chained_states(&id).await, ["COMPLETED"]);
}

#[tokio::test]
async fn a_workflow_is_made_changed_found_and_removed() {
    let app = App::start().await;
    let many = app.create(many_errors()).await;
    let each = app.create(each_error(&json!(["logs"]))).await;
    let body = workflow(&in_order(&[&many, &each]), &format!("monitor[id={many}]"));
    let (status, made) = app
        .call(&format!("POST {WORKFLOWS}"), Some(body.clone()))
        .await;
    assert_eq!(
        (status.as_u16(), &made["_version"]),
        (201, &json!(1)),
        "{made}"
    );
    let id = made["_id"].as_str().expect("an id");
    let one = format!("{WORKFLOWS}/{id}");
    assert_eq!(app.ok(&format!("GET {one}"), None).await, made);
    let shown = app.ok(&format!("GET {MONITORS}/{many}"), None).await;
    assert_eq!(
        shown["associated_workflows"],
        json!([{"id": id, "name": "both"}])
    );
    let query = json!({"query": {"term": {"workflow.workflow_type": "composite"}}});
    let found = app
        .ok(&format!("POST {MONITORS}/_search"), Some(query))
        .await;
    assert_eq!(found["hits"]["total"]["value"], 1, "{found}");
    assert_eq!(found["hits"]["hits"][0]["_source"], made["workflow"]);

    app.execute(id).await;
    let mut changed = body;
    changed["triggers"] = json!([]);
    changed["name"] = json!("new name");
    let path = format!("PUT {one}?if_seq_no={}&if_primary_term=1", made["_seq_no"]);
    let after = app.ok(&path, Some(changed.clone())).await;
    assert_eq!(
        (&after["_version"], &after["workflow"]["name"]),
        (&json!(2), &json!("new name"))
    );
    let (status, _) = app.call(&path, Some(changed)).await;
    assert_eq!(status.as_u16(), 409);
    app.execute(id).await;
    assert_eq!(
        app.chained_states(id).await,
        ["DELETED"],
        "its trigger is gone"
    );

    let positions = "GET /.opendistro-alerting-config/_count";
    assert_eq!(app.ok(positions, None).await["count"], 2);
    let gone = app.ok(&format!("DELETE {one}"), None).await;
    let expected = json!({"_id": id, "_version": 3, "NON_DELETED_MONITORS": null});
    assert_eq!(gone, expected);
    assert_eq!(app.ok(positions, None).await["count"], 1);
    assert_eq!(app.call(&format!("GET {one}"), None).await.0.as_u16(), 404);
    app.ok(&format!("DELETE {MONITORS}/{many}"), None).await;
}

#[tokio::test]
async fn monitors_stay_while_a_workflow_runs_them() {
    let app = App::start().await;
    let many = app.create(many_errors()).await;
    let body = workflow(&in_order(&[&many]), &format!("monitor[id={many}]"));
    let (first, second) = (app.compose(body.clone()).await, app.compose(body).await);
    let with_monitors = |id: &str| format!("DELETE {WORKFLOWS}/{id}?deleteDelegateMonitors=true");
    for (request, reason) in [
        (
            format!("DELETE {MONITORS}/{many}"),
            "Monitor can't be deleted because it is a part of workflow(s)".to_owned(),
        ),
        (
            with_monitors(&first),
            format!("Not allowed to delete {many} monitors"),
        ),
    ] {
        let (status, answer) = app.call(&request, None).await;
        assert_eq!(
            (status.as_u16(), &answer["error"]["reason"]),
            (403, &json!(reason))
        );
        let cause = json!({"type": "illegal_state_exception", "reason": null});
        assert_eq!(answer["error"]["caused_by"], cause);
    }
    app.ok(&format!("DELETE {WORKFLOWS}/{first}"), None).await;
    let gone = app.ok(&with_monitors(&second), None).await;
    assert_eq!(gone["NON_DELETED_MONITORS"], json!([]));
    let (status, _) = app.call(&format!("GET {MONITORS}/{many}"), None).await;
    assert_eq!(status.as_u16(), 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_that_is_on_runs_by_itself_until_it_is_removed() {
    let app = App::start().await;
    let many = app.create(many_errors()).await;
    let mut body = workflow(&in_order(&[&many]), &format!("monitor[id={many}]"));
    body["enabled"] = json!(true);
    body["schedule"]["period"]["unit"] = json!("SECONDS");
    let id = app.compose(body).await;
    let until = async |state: &str| {
        for _ in 0..200 {
            if app.chained_states(&id).await == [state] {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        panic!("no alert is {state}");
    };
    until("ACTIVE").await;
    app.ok(&format!("DELETE {WORKFLOWS}/{id}"), None).await;
    until("DELETED").await;
}

/// Alerts from before there were workflows are in indices that do not know them.
#[tokio::test]
async fn old_alert_indices_learn_about_workflows() {
    let app = App::start().await;
    let old = json!({"mappings": {"dynamic": false, "properties": {
        "monitor_id": {"type": "keyword"}, "state": {"type": "keyword"}, "id": {"type": "keyword"},
        "monitor_name": {"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}},
    }}});
    app.ok("PUT /.opendistro-alerting-alerts", Some(old)).await;
    let many = app.create(many_errors()).await;
    let id = app
        .compose(workflow(
            &in_order(&[&many]),
            &format!("monitor[id={many}]"),
        ))
        .await;
    app.execute(&id).await;
    let (alerts, associated) = app.chained(&id).await;
    assert_eq!((alerts.len(), associated.len()), (1, 1));
}

#[tokio::test]
async fn an_open_alert_of_a_monitor_is_not_touched() {
    let app = App::start().await;
    let many = app
        .create(with(|monitor| {
            monitor["triggers"][0]["query_level_trigger"]["actions"] = json!([]);
        }))
        .await;
    app.run(&many).await;
    let id = app
        .compose(workflow(
            &in_order(&[&many]),
            &format!("monitor[id={many}]"),
        ))
        .await;
    app.execute(&id).await;
    app.ok("DELETE /logs/_doc/0?refresh=true", None).await;
    app.execute(&id).await;
    wait(&app, &format!("?monitorId={many}"), "ACTIVE").await;
}

#[rstest]
#[case::run(
    "POST /_plugins/_alerting/workflows/nope/_execute",
    None,
    404,
    "Can't find workflow with id: nope"
)]
#[case::get(
    "GET /_plugins/_alerting/workflows/nope",
    None,
    404,
    "Workflow not found."
)]
#[case::delete(
    "DELETE /_plugins/_alerting/workflows/nope",
    None,
    404,
    "Workflow not found."
)]
#[case::acknowledge(
    "POST /_plugins/_alerting/workflows/nope/_acknowledge/alerts",
    Some(json!({"alerts": ["a"]})),
    500,
    "No workflow found with id [nope]"
)]
#[case::no_alert(
    "POST /_plugins/_alerting/workflows/nope/_acknowledge/alerts",
    Some(json!({"alerts": []})),
    400,
    "You must provide at least one alert id."
)]
#[case::no_monitor_is_there(
    "POST /_plugins/_alerting/workflows",
    Some(workflow(&in_order(&["x1", "x2"]), "monitor[id=x1]")),
    403,
    "User doesn't have read permissions for one or more configured monitors x1, x2"
)]
#[tokio::test]
async fn what_is_not_there_is_refused(
    #[case] request: &str,
    #[case] body: Option<Value>,
    #[case] status: u16,
    #[case] reason: &str,
) {
    let app = App::start().await;
    let (_, answer) = app.call(request, body).await;
    assert_eq!(
        (&answer["status"], &answer["error"]["reason"]),
        (&json!(status), &json!(reason))
    );
}
