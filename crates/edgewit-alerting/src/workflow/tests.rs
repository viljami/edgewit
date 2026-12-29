use rstest::rstest;

use super::*;

const NOW: i64 = 1_798_315_505_206;

/// Runs `a` and then `b`, with the fields of `more` in place of its own.
fn body(more: &Value) -> Value {
    let mut body = json!({
        "type": "workflow",
        "name": "both",
        "workflow_type": "composite",
        "enabled": true,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": inputs(&json!([{"order": 1, "monitor_id": "a"}, {"order": 2, "monitor_id": "b"}])),
        "triggers": [chained("t1", "monitor[id=a] && monitor[id=b]")],
    });
    for (name, value) in more.as_object().unwrap() {
        body[name] = value.clone();
    }
    body
}

fn inputs(delegates: &Value) -> Value {
    json!([{"composite_input": {"sequence": {"delegates": delegates}}}])
}

fn chained(id: &str, condition: &str) -> Value {
    json!({"chained_alert_trigger": {
        "id": id,
        "name": "found",
        "severity": "2",
        "condition": {"script": {"source": condition, "lang": "painless"}},
        "actions": [],
    }})
}

fn parse(body: &Value) -> Result<Workflow, Refused> {
    Workflow::parse(body, NOW, &mut || "made".to_owned())
}

/// `b` with the findings of the monitors in `findings`, after `a`.
fn after(findings: &Value) -> Value {
    json!({"inputs": inputs(&json!([
        {"order": 1, "monitor_id": "a"},
        {"order": 2, "monitor_id": "b", "chained_monitor_findings": findings},
    ]))})
}

#[test]
fn a_workflow_is_shown_and_read_as_it_was_given() {
    let delegates = json!([
        {"order": 5, "monitor_id": "b", "chained_monitor_findings": {"monitor_id": null, "monitor_ids": ["a"]}},
        {"order": 2, "monitor_id": "a"},
    ]);
    let given =
        body(&json!({"inputs": inputs(&delegates), "audit_delegate_monitor_alerts": false}));
    let workflow = parse(&given).unwrap();
    let shown = json!({
        "type": "workflow",
        "schema_version": 9,
        "name": "both",
        "workflow_type": "composite",
        "enabled": true,
        "enabled_time": NOW,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": inputs(&delegates),
        "triggers": given["triggers"],
        "last_update_time": NOW,
        "owner": "alerting",
        "audit_delegate_monitor_alerts": false,
    });
    assert_eq!(workflow.render(), shown);
    assert_eq!(Workflow::read(&shown), Ok(workflow.clone()));
    let sequence = workflow.sequence();
    let sequence: Vec<&str> = sequence.iter().map(|one| one.monitor.as_str()).collect();
    assert_eq!(sequence, ["a", "b"]);
    assert!(workflow.runs("a") && !workflow.runs("c"));
}

#[test]
fn a_workflow_has_defaults() {
    let given = json!({
        "name": "",
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": inputs(&json!([
            {"order": 1, "monitor_id": "a"},
            {"order": 2, "monitor_id": "b", "chained_monitor_findings": {"monitor_id": "a"}},
        ])),
    });
    let shown = parse(&given).unwrap().render();
    assert_eq!(shown["enabled_time"], NOW);
    assert_eq!(shown["audit_delegate_monitor_alerts"], true);
    assert_eq!(shown["triggers"], json!([]));
    let findings = &shown["inputs"][0]["composite_input"]["sequence"]["delegates"][1];
    let expected = json!({"monitor_id": "a", "monitor_ids": []});
    assert_eq!(findings["chained_monitor_findings"], expected);
}

#[rstest]
#[case::stays_on(true, true, Some(NOW - 5))]
#[case::is_turned_on(false, true, Some(NOW))]
#[case::is_turned_off(true, false, None)]
fn a_workflow_keeps_the_time_it_was_turned_on(
    #[case] before: bool,
    #[case] after: bool,
    #[case] expected: Option<i64>,
) {
    let mut old = parse(&body(&json!({"enabled": before}))).unwrap();
    old.enabled = old.enabled.map(|now| now - 5);
    let new = parse(&body(&json!({"enabled": after}))).unwrap();
    assert_eq!(new.replacing(&old).enabled, expected);
}

// The texts are those of OpenSearch 3.10.1.
#[rstest]
#[case::no_name(json!({"name": null}), "Workflow name is null")]
#[case::no_schedule(json!({"schedule": null}), "Workflow schedule is null")]
#[case::two_inputs(
    json!({"inputs": [inputs(&json!([]))[0], inputs(&json!([]))[0]]}),
    "Workflows can only have 1 search input."
)]
#[case::order(json!({"inputs": inputs(&json!([{"order": 0, "monitor_id": "a"}]))}), "Invalid delgate order")]
#[case::no_order(json!({"inputs": inputs(&json!([{"monitor_id": "a"}]))}), "Invalid delgate order")]
#[case::no_source(
    after(&json!({})),
    "at least one of fields, 'monitorIds' and 'monitorId' should be provided"
)]
#[case::other_trigger(
    json!({"triggers": [{"query_level_trigger": {"id": "q", "name": "qt",
        "condition": {"script": {"source": "return true"}}}}]}),
    "Incompatible trigger [qt] for workflow. "
)]
fn an_argument_is_refused(#[case] more: Value, #[case] reason: &str) {
    assert_eq!(
        parse(&body(&more)),
        Err(Refused::Argument(reason.to_owned()))
    );
}

#[rstest]
#[case::no_input(json!({"inputs": []}), "Input list can not be empty.")]
#[case::no_delegates(json!({"inputs": inputs(&json!([]))}), "Delegates list can not be empty.")]
#[case::a_monitor_twice(
    json!({"inputs": inputs(&json!([{"order": 1, "monitor_id": "a"}, {"order": 2, "monitor_id": "a"}]))}),
    "Duplicate delegates not allowed"
)]
#[case::an_order_twice(
    json!({"inputs": inputs(&json!([{"order": 1, "monitor_id": "a"}, {"order": 1, "monitor_id": "b"}]))}),
    "Sequence ordering of delegate monitor shouldn't contain duplicate order values"
)]
#[case::its_own_findings(
    after(&json!({"monitor_id": "b"})),
    "Chained Findings Monitor b should be executed before monitor b"
)]
#[case::unknown_findings(
    after(&json!({"monitor_ids": ["a", "c"]})),
    "Chained Findings Monitor c doesn't exist in sequence"
)]
fn a_sequence_is_refused(#[case] more: Value, #[case] reason: &str) {
    assert_eq!(
        parse(&body(&more)),
        Err(Refused::Validation(reason.to_owned()))
    );
}

#[rstest]
#[case::type_(
    json!({"workflow_type": "x"}),
    "Workflow type should be one of [composite], not [x]"
)]
#[case::input(json!({"inputs": [{"search": {}}]}), "A workflow needs a [composite_input] input")]
#[case::no_monitor(json!({"inputs": inputs(&json!([{"order": 1}]))}), "[monitor_id] is missing")]
#[case::trigger_twice(
    json!({"triggers": [chained("t", "monitor[id=a]"), chained("t", "monitor[id=b]")]}),
    "Duplicate trigger ids are not allowed"
)]
#[case::condition(
    json!({"triggers": [chained("t", "return true")]}),
    "The condition [return true] of the trigger [found] is not supported by Edgewit: it may ask for monitor[id=…], \
     with && || ! and parentheses"
)]
fn a_part_is_refused(#[case] more: Value, #[case] reason: &str) {
    assert_eq!(
        parse(&body(&more)),
        Err(Refused::Alerting(Refusal::bad(reason)))
    );
}

fn monitor(kind: &str, indices: &[&str]) -> Monitor {
    let input = if kind == "doc_level_monitor" {
        json!({"doc_level_input": {"indices": indices, "queries": []}})
    } else {
        json!({"search": {"indices": indices, "query": {}}})
    };
    let monitor = json!({
        "name": "m",
        "monitor_type": kind,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [input],
    });
    Monitor::parse(&monitor, NOW, &mut String::new).unwrap()
}

#[rstest]
#[case::plain(json!({}), &["a", "b"], None)]
#[case::one_is_missing(json!({}), &["a"], Some((400, "b are not valid monitor ids")))]
#[case::all_are_missing(
    json!({}),
    &[],
    Some((403, "User doesn't have read permissions for one or more configured monitors a, b"))
)]
#[case::findings(after(&json!({"monitor_id": "a"})), &["a", "b"], None)]
fn a_workflow_needs_its_monitors(
    #[case] more: Value,
    #[case] there: &[&str],
    #[case] refused: Option<(u16, &str)>,
) {
    let monitors = there
        .iter()
        .map(|id| ((*id).to_owned(), monitor("doc_level_monitor", &["logs"])));
    let checked = parse(&body(&more)).unwrap().check(&monitors.collect());
    let refusal = checked
        .err()
        .map(|refusal| (refusal.status, refusal.reason));
    assert_eq!(
        refusal,
        refused.map(|(status, reason)| (status, reason.to_owned()))
    );
}

#[rstest]
#[case::of_a_query(
    monitor("query_level_monitor", &["logs"]),
    "Query level monitor can't be part of chained findings"
)]
#[case::of_buckets(
    monitor("bucket_level_monitor", &["logs"]),
    "A bucket_level_monitor has no findings in Edgewit: chain a doc_level_monitor"
)]
#[case::of_other_indices(
    monitor("doc_level_monitor", &["logs", "more"]),
    "Delegate monitor indices logs doesn't query all of chained findings monitor's indices logs, more}"
)]
fn findings_of_another_monitor_are_refused(#[case] source: Monitor, #[case] reason: &str) {
    let workflow = parse(&body(&after(&json!({"monitor_id": "a"})))).unwrap();
    let ours = monitor("query_level_monitor", &["logs"]);
    let monitors = BTreeMap::from([("a".to_owned(), source), ("b".to_owned(), ours)]);
    assert_eq!(workflow.check(&monitors), Err(Refusal::bad(reason)));
}

#[test]
fn a_monitor_that_asks_with_ppl_cannot_be_a_part() {
    let ppl = json!({
        "name": "m",
        "monitor_type": "ppl_monitor",
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"ppl_input": {"query": "source=logs"}}],
        "triggers": [{"ppl_trigger": {
            "name": "t", "severity": "1", "type": "custom", "custom_condition": "where n > 1",
        }}],
    });
    let ppl = Monitor::parse(&ppl, NOW, &mut String::new).unwrap();
    let other = monitor("doc_level_monitor", &["logs"]);
    let monitors = BTreeMap::from([("a".to_owned(), other), ("b".to_owned(), ppl)]);
    let checked = parse(&body(&json!({}))).unwrap().check(&monitors);
    let reason = "Unsupported monitor type ppl_monitor";
    assert_eq!(checked, Err(Refusal::bad(reason)));
}

#[test]
fn messages_can_name_the_workflow() {
    let workflow = parse(&body(&json!({"enabled": false}))).unwrap();
    let expected = json!({"_id": "w", "_version": 3, "name": "both", "enabled": false});
    assert_eq!(workflow.model("w", 3), expected);
}
