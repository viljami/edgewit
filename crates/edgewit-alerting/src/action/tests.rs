use rstest::rstest;

use super::*;

fn action(more: &Value) -> Value {
    let mut action = json!({
        "id": "a1",
        "name": "tell",
        "destination_id": "c1",
        "message_template": {"source": "m", "lang": "mustache"},
        "throttle_enabled": false,
    });
    for (name, value) in more.as_object().unwrap() {
        action[name] = value.clone();
    }
    action
}

fn parse(value: &Value) -> Result<Action, Refusal> {
    Action::parse(value, &mut || "made".to_owned())
}

#[rstest]
#[case::plain(json!({}))]
#[case::subject(json!({"subject_template": {"source": "s", "lang": "mustache"}}))]
#[case::throttle(json!({"throttle_enabled": true, "throttle": {"value": 1440, "unit": "MINUTES"}}))]
#[case::for_all(json!({"action_execution_policy": {"action_execution_scope": {"per_execution": {}}}}))]
#[case::for_each(json!({"action_execution_policy": {"action_execution_scope": {
    "per_alert": {"actionable_alerts": ["NEW", "DEDUPED", "COMPLETED"]}
}}}))]
fn an_action_is_shown_as_it_was_given(#[case] more: Value) {
    let value = action(&more);
    assert_eq!(parse(&value).unwrap().render(), value);
}

#[rstest]
#[case::none(json!({"id": null}))]
#[case::empty(json!({"id": ""}))]
fn an_action_without_an_id_gets_one(#[case] more: Value) {
    assert_eq!(parse(&action(&more)).unwrap().id, "made");
}

#[rstest]
#[case::name(json!({"name": null}), "[name] is missing")]
#[case::channel(json!({"destination_id": null}), "[destination_id] is missing")]
#[case::message(json!({"message_template": null}), "[message_template] is missing")]
#[case::language(
    json!({"message_template": {"source": "x", "lang": "painless"}}),
    "Invalid script language. Allowed languages are [mustache]"
)]
#[case::throttle_without_a_value(
    json!({"throttle_enabled": true}),
    "Action throttle enabled but not set throttle value"
)]
#[case::throttle_unit(
    json!({"throttle": {"value": 1, "unit": "HOURS"}}),
    "Only support MINUTES throttle unit currently"
)]
#[case::throttle_of_nothing(
    json!({"throttle": {"value": 0, "unit": "MINUTES"}}),
    "Can only set positive throttle period"
)]
#[case::throttle_of_more_than_a_day(
    json!({"throttle": {"value": 1441, "unit": "MINUTES"}}),
    "The current throttle value must be at most 1440 minutes"
)]
#[case::scope(
    json!({"action_execution_policy": {"action_execution_scope": {"x": {}}}}),
    "Invalid action execution scope"
)]
#[case::category(
    json!({"action_execution_policy": {"action_execution_scope": {"per_alert": {"actionable_alerts": ["OLD"]}}}}),
    "Actionable alert category \"OLD\" is not known"
)]
fn an_action_that_cannot_be_used_is_refused(#[case] more: Value, #[case] reason: &str) {
    assert_eq!(parse(&action(&more)), Err(Refusal::bad(reason)));
}

#[rstest]
#[case::never_told(true, None, 0, false)]
#[case::just_told(true, Some(1000), 1000, true)]
#[case::almost(true, Some(1000), 120_999, true)]
#[case::long_ago(true, Some(1000), 121_000, false)]
#[case::not_throttled(false, Some(1000), 1000, false)]
fn a_throttled_action_waits(
    #[case] throttled: bool,
    #[case] last: Option<i64>,
    #[case] now: i64,
    #[case] waits: bool,
) {
    let throttle = json!({"value": 2, "unit": "MINUTES"});
    let value = action(&json!({"throttle_enabled": throttled, "throttle": throttle}));
    assert_eq!(parse(&value).unwrap().waits(last, now), waits);
}
