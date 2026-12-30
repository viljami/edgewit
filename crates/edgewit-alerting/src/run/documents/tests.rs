use rstest::rstest;

use super::*;
use crate::{
    alert::State,
    monitor::{Input, Monitor},
    run::Fate,
};

const NOW: i64 = 1_798_048_667_000;

const SAYS: &str = "{{#ctx.alerts}}{{related_doc_ids}} {{finding_ids}} \
    [{{#associated_queries}}{{name}}{{/associated_queries}}] \
    {{#sample_documents}}{{_source.host}}{{/sample_documents}};{{/ctx.alerts}}{{^ctx.results}}none{{/ctx.results}}";

/// A monitor of `logs` with the queries `west` and `err`, whose trigger has the condition `source` and one action.
fn monitor(source: &str, action: &Value) -> Monitor {
    let mut says = json!({"id": "a1", "name": "tell", "destination_id": "c1",
        "message_template": {"source": SAYS}});
    for (name, value) in action.as_object().unwrap() {
        says[name] = value.clone();
    }
    let monitor = json!({
        "name": "docs",
        "monitor_type": "doc_level_monitor",
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"doc_level_input": {"indices": ["logs"], "queries": [
            {"id": "q1", "name": "west", "query": "region:west", "tags": ["a"]},
            {"id": "q2", "name": "err", "query": "status:>400"},
        ]}}],
        "triggers": [{"document_level_trigger": {"id": "t1", "name": "both", "severity": "2",
            "condition": {"script": {"source": source}}, "actions": [says]}}],
    });
    Monitor::parse(&monitor, NOW, &mut String::new).unwrap()
}

fn input(monitor: &Monitor) -> &Documents {
    match &monitor.input {
        Some(Input::Documents(input)) => input,
        other => panic!("{other:?}"),
    }
}

fn seen(id: &str, queries: &[usize]) -> Seen {
    Seen {
        index: "logs".to_owned(),
        id: id.to_owned(),
        queries: queries.to_vec(),
        sample: json!({"_id": id, "_source": {"host": format!("h{id}")}}),
    }
}

/// Document 0 matches both queries, 1 `west` and 2 `err`.
fn three() -> Vec<Seen> {
    vec![seen("0", &[0, 1]), seen("1", &[0]), seen("2", &[1])]
}

fn found<'a>(monitor: &'a Monitor, seen: &[Seen]) -> Found<'a> {
    Found {
        scripts: crate::run::Scripts::default(),
        cluster: None,
        ppl: crate::ppl::Answers::default(),
        monitor,
        id: "m1",
        version: 4,
        execution: "m1_x",
        start: NOW - 60_000,
        end: NOW,
        result: Ok(by_query(input(monitor), seen)),
        now: NOW,
    }
}

/// What the run finds; what it names is counted.
fn judge(monitor: &Monitor, seen: &[Seen]) -> (Outcome, Vec<Finding>) {
    let mut made = 0;
    let (mut outcomes, findings) =
        found(monitor, seen).judge_documents(input(monitor), seen, &mut || {
            made += 1;
            format!("n{made}")
        });
    assert_eq!(outcomes.len(), 1);
    (outcomes.remove(0), findings)
}

fn texts(outcome: &Outcome) -> Vec<&str> {
    let messages = outcome.messages.iter();
    messages.map(|message| message.text.as_str()).collect()
}

#[test]
fn each_document_is_a_finding_and_each_that_a_trigger_picks_an_alert() {
    let monitor = monitor("query[name=west]", &json!({}));
    let (outcome, findings) = judge(&monitor, &three());
    let first = json!({
        "id": "n1",
        "related_doc_ids": ["0"],
        "correlated_doc_ids": ["0"],
        "monitor_id": "m1",
        "monitor_name": "docs",
        "index": "logs",
        "queries": input(&monitor).queries.iter().map(Query::render).collect::<Vec<_>>(),
        "timestamp": NOW,
        "execution_id": "m1_x",
    });
    assert_eq!(findings.len(), 3);
    assert_eq!((findings[0].id.as_str(), &findings[0].body), ("n1", &first));
    let alerts: Vec<_> = outcome.alerts.iter().collect();
    let about = |alert: &&Alert| {
        (
            alert.id.clone(),
            alert.finding_ids.join(","),
            alert.related_doc_ids.join(","),
            alert.trigger_id.clone(),
            alert.severity.clone(),
        )
    };
    let alert = |id: &str, finding: &str, document: &str| {
        let [id, finding, document] = [id, finding, document].map(str::to_owned);
        (id, finding, document, "t1".to_owned(), "2".to_owned())
    };
    assert_eq!(
        alerts.iter().map(about).collect::<Vec<_>>(),
        [alert("n4", "n1", "0|logs"), alert("n5", "n2", "1|logs")]
    );
    assert!(alerts.iter().all(|alert| alert.state == State::Active));
}

#[rstest]
#[case::by_default(json!({}))]
#[case::per_alert(json!({"action_execution_policy": {"action_execution_scope": {"per_alert": {"actionable_alerts": ["DEDUPED"]}}}}))]
fn each_alert_has_a_message(#[case] action: Value) {
    let (outcome, _) = judge(&monitor("query[name=west]", &action), &three());
    assert_eq!(
        texts(&outcome),
        ["0|logs n1 [westerr] h0;none", "1|logs n2 [west] h1;none"]
    );
    assert_eq!(outcome.messages[1].about, [1]);
}

#[test]
fn an_action_can_tell_about_all_at_once() {
    let once =
        json!({"action_execution_policy": {"action_execution_scope": {"per_execution": {}}}});
    let (outcome, _) = judge(&monitor("return true", &once), &three());
    assert_eq!(
        texts(&outcome),
        ["0|logs n1 [westerr] h0;1|logs n2 [west] h1;2|logs n3 [err] h2;none"]
    );
    assert_eq!(outcome.messages[0].about, [0, 1, 2]);
    let (outcome, findings) = judge(&monitor("query[id=zz]", &once), &three());
    assert!(outcome.messages.is_empty() && outcome.alerts.is_empty());
    assert_eq!(findings.len(), 3);
}

#[test]
fn more_than_fifty_alerts_make_one_message() {
    let monitor = monitor("return true", &json!({}));
    let many = |count: usize| {
        let seen: Vec<Seen> = (0..count).map(|id| seen(&id.to_string(), &[0])).collect();
        judge(&monitor, &seen).0.messages.len()
    };
    assert_eq!((many(50), many(51)), (50, 1));
}

#[test]
fn a_run_makes_no_more_alerts_than_a_monitor_may_have() {
    assert_eq!([0, 1, 3].map(most_documents), [10_000, 10_000, 3333]);
}

/// As OpenSearch 3.10.1 answers `_execute`.
#[test]
fn the_answer_shows_documents_by_query_and_messages_by_alert() {
    let monitor = monitor("query[name=west] && query[name=err]", &json!({}));
    let seen = three();
    let (mut outcome, _) = judge(&monitor, &seen);
    outcome.messages[0].fate = Fate::Sent(NOW, None);
    outcome.settle();
    let found = found(&monitor, &seen);
    let answer = found.answer(std::slice::from_ref(&outcome));
    assert_eq!(answer["error"], Value::Null);
    let by_query = json!({"q1": ["0|logs", "1|logs"], "q2": ["0|logs", "2|logs"]});
    assert_eq!(answer["input_results"]["results"], json!([by_query]));
    let expected = json!({"t1": {
        "name": "both",
        "triggeredDocs": ["0|logs"],
        "action_results": {"n4": {"a1": {
            "id": "a1",
            "name": "tell",
            "output": {"subject": "", "message": "0|logs n1 [westerr] h0;none"},
            "throttled": false,
            "executionTime": NOW,
            "error": null,
        }}},
        "error": null,
    }});
    assert_eq!(answer["trigger_results"], expected);
}

#[test]
fn a_run_that_fails_is_an_alert_that_goes_on() {
    let monitor = monitor("return true", &json!({}));
    let mut found = found(&monitor, &[]);
    let first = found.failure(None, "no such index [logs]", &mut || "e1".to_owned());
    assert_eq!(
        (
            first.id.as_str(),
            first.trigger_id.as_str(),
            first.trigger_name.as_str(),
            first.state
        ),
        ("e1", "", "NoOp trigger", State::Error)
    );
    assert_eq!(first.error_message.as_deref(), Some("no such index [logs]"));
    let again = found.failure(Some(&first), "closed", &mut || "e2".to_owned());
    assert_eq!((again.id.as_str(), again.alert_history.len()), ("e1", 2));
    found.result = Err("closed".to_owned());
    let answer = found.answer(&[]);
    assert_eq!(answer["error"], "closed");
    assert_eq!(answer["input_results"]["results"], json!([]));
    assert_eq!(answer["trigger_results"], json!({}));
}

/// Not even an action that sends one message about all alerts.
#[rstest]
#[case::for_each(json!({}))]
#[case::for_all(json!({"action_execution_policy": {"action_execution_scope": {"per_execution": {}}}}))]
fn a_trigger_that_picks_nothing_says_nothing(#[case] action: Value) {
    let monitor = monitor("query[name=west]", &action);
    let (outcome, findings) = judge(&monitor, &[seen("2", &[1])]);
    assert_eq!((outcome.fired, findings.len()), (false, 1));
    assert_eq!(texts(&outcome), [""; 0]);
}
