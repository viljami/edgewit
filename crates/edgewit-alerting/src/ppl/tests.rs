use rstest::rstest;

use super::*;
use crate::{limits, monitor::Monitor};

mod runs;

const NOW: i64 = 1_798_048_667_000;

/// A trigger with these fields beside its names; `null` takes one away.
fn trigger(more: &Value) -> Value {
    let mut trigger = json!({"id": "t1", "name": "many", "severity": "1", "actions": []});
    change(&mut trigger, more);
    json!({"ppl_trigger": trigger})
}

fn count(sign: &str, value: i64) -> Value {
    trigger(&json!({
        "type": "number_of_results",
        "num_results_condition": sign,
        "num_results_value": value,
    }))
}

fn custom(id: &str, condition: &str) -> Value {
    trigger(&json!({"id": id, "type": "custom", "custom_condition": condition}))
}

fn change(fields: &mut Value, more: &Value) {
    for (name, value) in more.as_object().unwrap() {
        if value.is_null() {
            fields.as_object_mut().unwrap().remove(name);
        } else {
            fields[name] = value.clone();
        }
    }
}

fn parse(more: &Value) -> Result<Monitor, Refusal> {
    let mut monitor = json!({
        "name": "errors",
        "monitor_type": "ppl_monitor",
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"ppl_input": {"query": "source=logs", "query_language": "ppl"}}],
        "triggers": [count(">", 0)],
    });
    change(&mut monitor, more);
    Monitor::parse(&monitor, NOW, &mut String::new)
}

fn with(triggers: &[Value]) -> Monitor {
    parse(&json!({"triggers": triggers})).unwrap()
}

/// An action whose name, channel, subject and message have these lengths.
fn action(name: usize, channel: usize, subject: usize, message: usize) -> Value {
    json!({
        "id": "a1",
        "name": "n".repeat(name),
        "destination_id": "c".repeat(channel),
        "subject_template": {"source": "s".repeat(subject)},
        "message_template": {"source": "m".repeat(message)},
    })
}

#[rstest]
#[case::count(json!({"triggers": [count("!=", 3)]}))]
#[case::custom(json!({"triggers": [custom("a", "where n > 1")]}))]
#[case::names_as_long_as_they_may_be(json!({"triggers": [trigger(&json!({
    "id": "i".repeat(20), "name": "n".repeat(100),
    "type": "custom", "custom_condition": "where n > 1", "actions": [action(100, 512, 1, 1)],
}))]}))]
fn a_monitor_is_shown_as_it_was_written(#[case] more: Value) {
    let monitor = parse(&more).unwrap();
    let shown = monitor.render();
    assert_eq!(shown["monitor_type"], "ppl_monitor");
    assert_eq!(
        shown["inputs"],
        json!([{"ppl_input": {"query": "source=logs", "query_language": "ppl"}}])
    );
    let (shown, written) = (
        &shown["triggers"][0][TRIGGER],
        &more["triggers"][0][TRIGGER],
    );
    for (name, value) in written.as_object().unwrap() {
        if name != "actions" {
            assert_eq!(&shown[name], value, "{name}");
        }
    }
    assert_eq!(
        shown.as_object().unwrap().len(),
        written.as_object().unwrap().len()
    );
    assert_eq!(Monitor::read(&monitor.render()).unwrap(), monitor);
}

#[rstest]
#[case::text(json!("3"), 3)]
#[case::fraction(json!(2.5), 2)]
#[case::nothing(json!(0), 0)]
fn a_number_of_rows_may_be_written_as(#[case] written: Value, #[case] value: i64) {
    let trigger = trigger(&json!({
        "type": "number_of_results", "num_results_condition": "<=", "num_results_value": written,
    }));
    let expected = Condition::Count {
        sign: Sign::LessOrEqual,
        value,
    };
    assert_eq!(with(&[trigger]).triggers[0].when, When::Ppl(expected));
}

fn input(more: &Value) -> Value {
    let mut input = json!({"query": "source=logs", "query_language": "ppl"});
    change(&mut input, more);
    json!({"inputs": [{"ppl_input": input}]})
}

/// Unlike [`change`] it keeps `null` for [`trigger`].
fn extend(fields: &mut Value, more: &Value) {
    let more = more.as_object().unwrap().clone();
    fields.as_object_mut().unwrap().extend(more);
}

fn one(more: &Value) -> Value {
    let mut of_count = json!({
        "type": "number_of_results", "num_results_condition": ">", "num_results_value": 0,
    });
    extend(&mut of_count, more);
    json!({"triggers": [trigger(&of_count)]})
}

fn of_custom(more: &Value) -> Value {
    let mut of_custom = json!({"type": "custom", "custom_condition": "where n > 1"});
    extend(&mut of_custom, more);
    json!({"triggers": [trigger(&of_custom)]})
}

#[rstest]
#[case::no_trigger(json!({"triggers": []}), "PPL Monitor must include at least 1 trigger.")]
#[case::sql(
    input(&json!({"query_language": "sql"})),
    "SQL queries are not supported. Please use a PPL query."
)]
#[case::no_query(input(&json!({"query": null})), "Required value was null.")]
#[case::no_input(
    json!({"inputs": []}),
    "Exactly 1 PPL query must be specified for PPL Monitor"
)]
#[case::other_input(
    json!({"inputs": [{"search": {"indices": ["logs"], "query": {}}}]}),
    "Unsupported input [search] for PPL Monitor"
)]
#[case::other_trigger(
    json!({"triggers": [{"query_level_trigger": {
        "id": "q", "name": "q", "severity": "1", "condition": {"script": {"source": "return true"}}, "actions": [],
    }}]}),
    "Incompatible trigger [q] for monitor type [ppl_monitor]"
)]
#[case::same_id(
    json!({"triggers": [count(">", 0), count(">", 1)]}),
    "Duplicate trigger id: t1. Trigger ids must be unique."
)]
#[case::sign(
    one(&json!({"num_results_condition": "="})),
    "Invalid value for num_results_condition: =. Supported values are [>, >=, <, <=, ==, !=]"
)]
#[case::negative(
    one(&json!({"num_results_value": -1})),
    "Number of results to check for cannot be negative."
)]
#[case::no_number(one(&json!({"num_results_value": "x"})), "For input string: \"x\"")]
#[case::half_a_number(one(&json!({"num_results_value": "3."})), "For input string: \"3.\"")]
#[case::unknown_type(
    one(&json!({"type": "Custom"})),
    "Invalid value for type: Custom. Supported values are [number_of_results, custom]"
)]
#[case::no_type(one(&json!({"type": null})), "Trigger condition type must be included")]
#[case::no_name(one(&json!({"name": null})), "Trigger name must be included")]
#[case::no_severity(one(&json!({"severity": null})), "Trigger severity must be included")]
#[case::no_sign(
    one(&json!({"num_results_condition": null})),
    "if trigger condition is of type number_of_results, num_results_condition must be included."
)]
#[case::no_value(
    one(&json!({"num_results_value": null})),
    "if trigger condition is of type number_of_results, num_results_value must be included."
)]
#[case::count_with_a_condition(
    one(&json!({"custom_condition": "where n > 1"})),
    "if trigger condition is of type number_of_results, custom_condition must not be included."
)]
#[case::no_condition(
    of_custom(&json!({"custom_condition": null})),
    "if trigger condition is of type custom, custom_condition must be included."
)]
#[case::custom_with_a_sign(
    of_custom(&json!({"num_results_condition": ">"})),
    "if trigger condition is of type custom, num_results_condition must not be included."
)]
#[case::custom_with_a_value(
    of_custom(&json!({"num_results_value": 1})),
    "if trigger condition is of type custom, num_results_value must not be included."
)]
#[case::long_id(
    one(&json!({"id": "i".repeat(21)})),
    "Trigger ID too long, length must be less than 20."
)]
#[case::long_name(
    one(&json!({"name": "n".repeat(101)})),
    "Trigger name too long, length must be less than 100."
)]
#[case::unknown_field(one(&json!({"zz": 1})), "Unexpected field when parsing PPL Trigger: zz")]
#[case::no_channel(
    one(&json!({"actions": [action(1, 0, 1, 1)]})),
    "Channel ID should not be empty."
)]
#[case::long_action(
    one(&json!({"actions": [action(101, 1, 1, 1)]})),
    "Name of action with ID a1 too long, length must be less than 100."
)]
#[case::long_channel(
    one(&json!({"actions": [action(1, 513, 1, 1)]})),
    "Channel ID of action with ID a1 too long, length must be less than 512."
)]
fn a_monitor_that_cannot_be_used_is_refused(#[case] more: Value, #[case] reason: &str) {
    assert_eq!(parse(&more), Err(Refusal::bad(reason)));
}

#[test]
fn another_language_is_an_error_of_the_server_as_in_opensearch() {
    let refusal = parse(&input(&json!({"query_language": "PPL"}))).unwrap_err();
    assert_eq!(refusal.status, 500);
    assert_eq!(
        refusal.cause,
        "org.opensearch.commons.alerting.util.AlertingException"
    );
    assert_eq!(
        refusal.reason,
        "Invalid value for query_language: PPL. Supported values are [ppl, sql]"
    );
}

#[test]
fn what_a_monitor_asks_has_the_rows_that_the_settings_allow() {
    let monitor = with(&[count(">", 5), custom("a", " where\tn > 1 | sort n")]);
    assert_eq!(
        queries("source=logs", &monitor.triggers, 5),
        Ok(vec![
            "source=logs | head 5".to_owned(),
            "source=logs |  where\tn > 1 | sort n | head 5".to_owned(),
        ])
    );
}

#[rstest]
#[case::other_command("stats count()")]
#[case::capitals("WHERE n > 1")]
#[case::where_alone("where ")]
#[case::longer_word("wheren > 1")]
#[case::two_lines("where n > 1\n| head 1")]
fn a_condition_is_a_where_command(#[case] condition: &str) {
    let reason = "Custom condition for trigger many is invalid, custom condition must be a valid PPL where statement.";
    assert_eq!(
        queries("source=logs", &with(&[custom("a", condition)]).triggers, 5),
        Err(Refusal::bad(reason))
    );
}

/// The limits of the tests, all smaller than those of OpenSearch.
fn small() -> Limits {
    Limits {
        ppl_rows: 5,
        ppl_triggers: 2,
        ppl_subject: 100,
        ppl_message: 1000,
        ppl_query: 11,
        ..limits::get()
    }
}

fn saying(subject: usize, message: usize) -> Vec<Value> {
    vec![trigger(&json!({
        "type": "custom", "custom_condition": "where n > 1", "actions": [action(1, 1, subject, message)],
    }))]
}

fn customs(ids: &[&str]) -> Vec<Value> {
    ids.iter().map(|id| custom(id, "where n > 1")).collect()
}

#[rstest]
#[case::as_many_rows(vec![count(">", 5)], None)]
#[case::too_many_rows(
    vec![count(">", 6)],
    Some("Trigger t1 checks for number of results threshold of 6, but PPL Alerting is configured only to retrieve 5 \
          query results maximum. Please lower the number of results value to one below this maximum value, or adjust the \
          cluster setting: plugins.alerting.ppl_query_results_max_datarows")
)]
#[case::as_many_triggers(customs(&["a", "b"]), None)]
#[case::too_many_triggers(
    customs(&["a", "b", "c"]),
    Some("PPL Monitor  has too many triggers. Max allowed triggers is 2.")
)]
#[case::as_long_messages(saying(100, 1000), None)]
#[case::long_subject(
    saying(101, 1),
    Some("Notification subject source cannot exceed length: 100")
)]
#[case::long_message(
    saying(100, 1001),
    Some("Notification message source cannot exceed length: 1000")
)]
fn what_the_settings_do_not_allow_is_refused(
    #[case] triggers: Vec<Value>,
    #[case] reason: Option<&str>,
) {
    let checked = allowed("source=logs", &with(&triggers).triggers, &small());
    assert_eq!(checked.err(), reason.map(Refusal::bad));
}

#[test]
fn a_query_has_a_longest_length() {
    let checked = allowed("source=logs1", &with(&[count(">", 0)]).triggers, &small());
    let reason = "PPL Query length must be at most 11 but was 12";
    assert_eq!(checked, Err(Refusal::bad(reason)));
}
