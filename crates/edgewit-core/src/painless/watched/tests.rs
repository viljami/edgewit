use rstest::rstest;
use serde_json::json;

use super::*;
use crate::painless::{node, read};

fn condition(script: &serde_json::Value) -> Definition {
    read(&node(&script.to_string()).unwrap()).ok().unwrap()
}

fn meets(script: &serde_json::Value, change: impl Fn(&mut Watched<'_>)) -> Result<bool, String> {
    let results = [json!({
        "hits": {"total": {"value": 4}, "hits": [{"_source": {"n": 1}}, {"_source": {"n": 2}}]},
    })];
    let mut watched = Watched {
        monitor: Monitor {
            id: "m1",
            version: 4,
            name: "errors",
            enabled: true,
        },
        trigger: Trigger {
            id: "t1",
            name: "many",
            severity: "3",
            actions: 2,
        },
        results: &results,
        period: (1_000, 61_000),
        alert: Some(Alert {
            id: "a1",
            acknowledged: true,
        }),
        error: None,
    };
    change(&mut watched);
    watched.meets(&condition(script)).map_err(|error| {
        let detail = error.detail.and_then(|detail| detail.caused_by);
        detail.map_or(error.reason, |cause| cause.reason)
    })
}

#[rstest]
#[case::results("ctx.results[0].hits.total.value > 3")]
#[case::streams("ctx.results.stream().anyMatch(r -> r.hits.hits.length == 2)")]
#[case::a_loop("int n = 0; for (h in ctx.results[0].hits.hits) { n += h._source.n } return n == 3")]
#[case::monitor(
    "ctx.monitor.id == 'm1' && ctx.monitor.version == 4 && ctx.monitor.getName() == 'errors' && ctx.monitor.enabled"
)]
#[case::trigger(
    "ctx.trigger.id == 't1' && ctx.trigger.name == 'many' && ctx.trigger.severity == '3' && ctx.trigger.actions.size() == 2"
)]
#[case::period("ctx.periodEnd.toEpochMilli() - ctx.periodStart.toEpochMilli() == 60000")]
#[case::order("ctx.periodStart.isBefore(ctx.periodEnd)")]
#[case::alert(
    "ctx.alert.alert.id == 'a1' && ctx.alert.alert.acknowledged && ctx.alert.alert.version == -1"
)]
#[case::no_error("ctx.error == null")]
#[case::by_def("def of = ctx.trigger; of.name == 'many'")]
#[case::named_classes("Monitor of = ctx.monitor; of.name == 'errors'")]
#[case::a_result_can_be_changed("ctx.results[0].put('a', 1) == null && ctx.results[0].a == 1")]
fn a_condition_sees(#[case] source: &str) {
    assert_eq!(meets(&json!(source), |_| {}), Ok(true));
}

#[test]
fn a_condition_has_params() {
    let script = json!({
        "source": "ctx.results[0].hits.total.value > params.most",
        "params": {"most": 4},
    });
    assert_eq!(meets(&script, |_| {}), Ok(false));
}

#[test]
fn a_new_trigger_has_no_alert() {
    let none = |of: &mut Watched<'_>| of.alert = None;
    assert_eq!(meets(&json!("ctx.alert == null"), none), Ok(true));
}

#[test]
fn a_condition_sees_why_there_are_no_results() {
    let source = "ctx.error.getMessage() == 'gone' && ctx.results.isEmpty()";
    let failed = |of: &mut Watched<'_>| {
        of.error = Some("gone");
        of.results = &[];
    };
    assert_eq!(meets(&json!(source), failed), Ok(true));
}

#[rstest]
#[case::field(
    "ctx.foo == 1",
    "field [org.opensearch.alerting.script.QueryLevelTriggerExecutionContext, foo] not found"
)]
#[case::name(
    "ctx.monitor.name = 'x'",
    "Illegal shortcut on field [name] for type [org.opensearch.commons.alerting.model.Monitor]."
)]
#[case::entry("ctx.results[5] == null", "Index 5 out of bounds for length 1")]
#[case::action(
    "ctx.trigger.actions[0].id == 'x'",
    "dynamic getter [org.opensearch.commons.alerting.model.action.Action, id] not found"
)]
fn a_condition_that_cannot_tell_says_why(#[case] source: &str, #[case] why: &str) {
    assert_eq!(meets(&json!(source), |_| {}), Err(why.to_owned()));
}

#[test]
fn only_conditions_know_the_classes() {
    let other = condition(&json!("Monitor of = null; return true"));
    assert!(other.ready(For::Trigger).is_ok());
    assert!(other.ready(For::Test).is_err());
}
