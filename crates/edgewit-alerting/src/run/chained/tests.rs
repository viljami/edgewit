use super::*;
use crate::run::{Fate, Message};

const NOW: i64 = 1_798_315_505_206;

/// With the triggers `both`, for `a` and `b`, and `one`, for `a`, which says `text`.
fn workflow(text: &str) -> Workflow {
    let trigger = |id: &str, condition: &str, actions: Value| {
        json!({"chained_alert_trigger": {
            "id": id, "name": id, "severity": "2", "actions": actions,
            "condition": {"script": {"source": condition}},
        }})
    };
    let action = json!([{"id": "x", "name": "tell", "destination_id": "c", "message_template": {"source": text},
        "throttle_enabled": true, "throttle": {"value": 10, "unit": "MINUTES"}}]);
    let body = json!({
        "name": "wf",
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"composite_input": {"sequence": {"delegates": [
            {"order": 1, "monitor_id": "a"},
            {"order": 2, "monitor_id": "b"},
        ]}}}],
        "triggers": [
            trigger("both", "monitor[id=a] && monitor[id=b]", json!([])),
            trigger("one", "monitor[id=a]", action),
        ],
    });
    Workflow::parse(&body, NOW, &mut String::new).unwrap()
}

fn ran(monitor: &str, alerts: &[&str]) -> Ran {
    let trigger =
        json!({"name": "t", "triggered": !alerts.is_empty(), "action_results": {}, "error": null});
    Ran {
        monitor: monitor.to_owned(),
        answer: json!({
            "monitor_name": format!("name of {monitor}"),
            "period_start": NOW - 60_000,
            "period_end": NOW,
            "error": null,
            "input_results": {"results": [{"hits": 3}], "ppl_query_results": [], "error": null},
            "trigger_results": {"t": trigger},
        }),
        alerts: alerts.iter().map(|id| (*id).to_owned()).collect(),
    }
}

fn chain<'a>(workflow: &'a Workflow, ran: &'a [Ran], now: i64) -> Chain<'a> {
    Chain {
        workflow,
        id: "w1",
        version: 2,
        execution: "w1_x",
        ran,
        start: now,
        now,
    }
}

fn judge(chain: &Chain<'_>, open: &[Alert]) -> Vec<Outcome> {
    let mut made = 0;
    chain.judge(open, &mut || {
        made += 1;
        format!("new{made}")
    })
}

#[test]
fn a_trigger_fires_when_its_monitors_found_something() {
    let workflow = workflow("x");
    let ran = [ran("a", &["a1", "a2"]), ran("b", &[])];
    let outcomes = judge(&chain(&workflow, &ran, NOW), &[]);
    assert_eq!(outcomes[0].alerts, []);
    let [alert] = outcomes[1].alerts.as_slice() else {
        panic!("one alert");
    };
    let expected = json!({
        "id": "new1",
        "monitor_id": "",
        "workflow_id": "w1",
        "workflow_name": "wf",
        "associated_alert_ids": ["a1", "a2"],
        "schema_version": 6,
        "monitor_version": -1,
        "monitor_name": "",
        "execution_id": "w1_x",
        "trigger_id": "one",
        "trigger_name": "one",
        "finding_ids": [],
        "related_doc_ids": [],
        "state": "ACTIVE",
        "error_message": null,
        "alert_history": [],
        "severity": "2",
        "action_execution_results": [],
        "start_time": NOW,
        "last_notification_time": NOW,
        "end_time": null,
        "acknowledged_time": null,
    });
    assert_eq!(serde_json::to_value(alert).unwrap(), expected);
    let answer = chain(&workflow, &ran, NOW).answer(&outcomes, NOW + 7);
    let time = |millis: &str| format!("2026-12-26T20:05:05.{millis}Z");
    let mut message = outcomes[1].messages[0].render(&mut 100);
    message["executionTime"] = json!(null);
    let expected = json!({
        "execution_id": "w1_x",
        "workflow_name": "wf",
        "workflow_id": "w1",
        "trigger_results": {
            "both": {"name": "both", "triggered": false, "action_results": {}, "error": null},
            "one": {"name": "one", "triggered": true, "action_results": {"x": message}, "error": null},
        },
        "monitor_run_results": [ran[0].answer, ran[1].answer],
        "execution_start_time": time("206"),
        "execution_end_time": time("213"),
        "error": null,
    });
    assert_eq!(answer, expected);
}

#[test]
fn an_alert_goes_on_and_ends() {
    let workflow = workflow("x");
    let (found, nothing) = ([ran("a", &["a1"])], [ran("a", &[])]);
    let mut first = judge(&chain(&workflow, &found, NOW), &[]);
    first[1].messages[0].fate = Fate::Sent(NOW, None);
    first[1].settle();
    let open = first[1].alerts.clone();

    let later = NOW + 60_000;
    let second = judge(&chain(&workflow, &[ran("a", &["a9"])], later), &open);
    let mut expected = open[0].clone();
    expected.last_notification_time = Some(later);
    assert_eq!(second[1].alerts, [expected]);
    assert_eq!(second[1].messages[0].fate, Fate::Waits);

    let third = judge(&chain(&workflow, &nothing, later), &open);
    let ended = &third[1].alerts[0];
    assert_eq!(
        (ended.state, ended.end_time),
        (State::Completed, Some(later))
    );
    assert_eq!(third[1].messages, []);
}

#[test]
fn an_acknowledged_alert_is_quiet() {
    let workflow = workflow("x");
    let ran = [ran("a", &["a1"])];
    let mut open = judge(&chain(&workflow, &ran, NOW), &[])[1].alerts.clone();
    open[0].acknowledge(NOW + 1).unwrap();
    let outcomes = judge(&chain(&workflow, &ran, NOW + 60_000), &open);
    assert_eq!(outcomes[1].alerts, open);
    assert_eq!(outcomes[1].messages, []);
}

/// By the names that messages have on OpenSearch 3.10.1.
#[test]
fn a_message_can_name_the_monitors_and_their_results() {
    let workflow = workflow(
        "{{ctx.monitor.name}} {{ctx.results.workflowName}} \
         {{#ctx.results.monitorRunResults}}{{monitorName}}:{{error}}:{{triggerResults.t.triggered}}:\
         {{inputResults.results.0.hits}} {{/ctx.results.monitorRunResults}}\
         {{#ctx.alertGeneratingMonitors}}[{{.}}]{{/ctx.alertGeneratingMonitors}} {{ctx.periodStart}} \
         {{ctx.monitorIdToAlertIdsMap.a.0}} {{ctx.results.triggerResults.one.triggered}} \
         {{ctx.results.triggerResults.both.triggered}} {{ctx.results.executionId}}",
    );
    let ran = [ran("a", &["a1"]), ran("b", &[])];
    let outcomes = judge(&chain(&workflow, &ran, NOW), &[]);
    let said: Vec<&Message> = outcomes
        .iter()
        .flat_map(|outcome| &outcome.messages)
        .collect();
    let expected = "wf wf name of a::true:3 name of b::false:3 [a] 2026-12-26T20:05:05.206Z a1 true false w1_x";
    assert_eq!(said[0].text, expected);
}
